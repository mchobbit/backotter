//! Puts the report together: every block device with what's on it, how the
//! devices stack (md, device-mapper, LVM, LUKS, ZFS, btrfs), what's mounted
//! where and what fstab/crypttab expect, and the boot setup.

use crate::blockdev::{self, BlockDev, Kind, Udev};
use crate::bootcode;
use crate::bytes::ByteSource;
use crate::json::{Obj, Value};
use crate::mounts::{self, Mount};
use crate::osrel::OsRelease;
use crate::parttable::{self, Table};
use crate::probe::{self, Content};
use crate::sys::Sys;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub(crate) mod btrfs;
mod sources;
mod zfs;
mod zfs_rules;

use btrfs::{btrfs_json, built_on_seeds, warn_seeds};
pub(crate) use btrfs::{COMPRESSION_UNREAD, Record, btrfs_allocation, some_of, top_level_json};
pub use btrfs::{btrfs_reachable_path, parse_btrfs_qgroups, parse_btrfs_subvol_line};
pub(crate) use sources::runtime_keystores;
pub use sources::{
    BackupSource, MountHint, backup_sources, kylin_backup, not_backed_up, unmatched_fstab,
    zfs_mounted_twice,
};
pub(crate) use zfs::idle_pool_warnings;
use zfs::zfs_json;
pub(crate) use zfs::{Now, holds_none, other_be, pool_device_taken, unmounted_data};
pub(crate) use zfs_rules::add as add_zfs_rules;
pub(crate) use zfs::add_sizes as add_zfs_sizes;
pub use zfs::{parse_zpool_status_text, warns_of_unimported_pool, zfs_section, zfs_tools_json};

pub const FORMAT: &str = "bko-holt";
/// Earlier dumps, made before bko-laydump became bko-holt dump: the same
/// schema under the old name.
pub const FORMAT_OLD: &str = "bko-laydump";
pub const SCHEMA: u32 = 1;

/// One block device and what we learned about it.
#[derive(Clone)]
pub(crate) struct Dev {
    pub(crate) b: BlockDev,
    pub(crate) table: Option<Table>,
    pub(crate) contents: Vec<Content>,
    pub(crate) boot_code: Option<bootcode::BootCode>,
    partition_boot_code: Option<&'static str>,
    pub(crate) first_partition_lba: Option<u64>,
    read_ok: bool,
    /// Its table is only a FAT's first sector (`wholedisk::is_fat`).
    pub(crate) fat_itself: bool,
    /// It has an MBR's boot code and nothing else (`wholedisk::settle`).
    pub(crate) code_only: bool,
    /// The types of what it holds itself beside a GPT whose partitions the
    /// kernel doesn't show, in use by nothing (`wholedisk::settle`).
    pub(crate) beside: Vec<String>,
    /// What it holds itself, in use, where the dump has the older table under
    /// that all the same (`wholedisk::settle`).
    pub(crate) hidden: Option<Content>,
}

impl Dev {
    pub(crate) fn ss(&self) -> u64 {
        self.b.logical_block_size.max(512)
    }
    // What's on the device: from its superblocks when we read it, from
    // udev's records only when we couldn't (udev's blkid can be wrong: it
    // calls a disk whose last partition is a ZFS vdev a zfs_member).
    fn fs_uuid(&self) -> Option<String> {
        if self.read_ok {
            return self.contents.first().and_then(|c| c.uuid.clone());
        }
        self.b.udev.get("ID_FS_UUID").map(str::to_string)
    }
    fn fs_label(&self) -> Option<String> {
        if self.read_ok {
            return self.contents.first().and_then(|c| c.label.clone());
        }
        self.b.udev.get("ID_FS_LABEL_ENC").map(udev_decode)
    }
    fn fs_type(&self) -> Option<String> {
        if self.read_ok {
            return self.contents.first().map(|c| c.kind.clone());
        }
        self.b.udev.get("ID_FS_TYPE").map(str::to_string)
    }
    /// blkid's USAGE: filesystem, raid, crypto, other.
    fn fs_usage(&self) -> Option<String> {
        if self.read_ok {
            return self.contents.first().map(|c| c.usage.to_string());
        }
        self.b.udev.get("ID_FS_USAGE").map(str::to_string)
    }
    /// Which member of a multi-device filesystem D is (`member_id`); udev's
    /// `ID_FS_UUID_SUB` unread.
    fn member_id(&self) -> Option<String> {
        if !self.read_ok {
            return self.b.udev.get("ID_FS_UUID_SUB").map(str::to_string);
        }
        member_id(self.contents.first()?)
    }
}

/// Which member of a multi-device filesystem C is: btrfs's device UUID,
/// bcachefs's device index, a ZFS vdev's GUID, an md member's UUID (0.90:
/// its number).
pub(crate) fn member_id(c: &Content) -> Option<String> {
    let get = |k: &str| c.details.0.iter().find(|(x, _)| x == k).map(|(_, v)| v);
    let v = match c.kind.as_str() {
        "btrfs" => get("device").and_then(|d| d.get("uuid")),
        "bcachefs" => get("dev_idx"),
        "zfs_member" => get("vdev_guid"),
        _ => get("device_uuid").or_else(|| get("device_number")),
    }?;
    (!matches!(v, Value::Null)).then(|| v.compact())
}

/// udev's \xNN escapes (`ID_FS_LABEL_ENC`, `ID_PART_ENTRY_NAME`).
pub fn udev_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && b.get(i + 1) == Some(&b'x')
            && i + 4 <= b.len()
            && b[i + 2..i + 4].iter().all(u8::is_ascii_hexdigit)
        {
            if let Ok(byte) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                out.push(byte);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A name as udev puts it in a /dev/disk/by-label or by-partlabel link:
/// libblkid's `blkid_encode_string`, which makes `ID_FS_LABEL_ENC` and
/// `ID_PART_ENTRY_NAME`, the names udev's rules make those links of.
/// ASCII letters, digits and "#+-.:=@_" as they are, a non-ASCII character
/// too unless libblkid takes it for no character (U+FDD0..U+FDEF, U+xFFFF),
/// every other byte as \xNN, lower case.
pub(crate) fn udev_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let u = c as u32;
        let kept = c.is_ascii_alphanumeric()
            || "#+-.:=@_".contains(c)
            || (!c.is_ascii() && !(0xfdd0..=0xfdef).contains(&u) && u & 0xffff != 0xffff);
        if kept {
            out.push(c);
        } else {
            let mut b = [0; 4];
            for byte in c.encode_utf8(&mut b).bytes() {
                let _ = write!(out, "\\x{byte:02x}");
            }
        }
    }
    out
}

/// Why an fstab or crypttab tag that more than one filesystem or partition
/// holds named the device it did (OG4 cnames-2): the dump's `ambiguous`
/// beside `resolves_to`, which load's plan turns into a `duplicate_name`
/// Note.
#[derive(Debug, Clone, PartialEq)]
struct Ambiguous {
    /// Every device holding the name, in the dump's order (a layer under
    /// another of them left out).
    devices: Vec<String>,
    /// `mounted`: the one mounted (at the entry's own mount point, where
    /// more than one is); `in_use`: the one the kernel had something over
    /// (opened, assembled), none mounted; `udev_link`: udev's link of the
    /// name pointed to it; `first`: the first found, as the dump has no
    /// link to say.
    picked_by: &'static str,
    /// The udev link of the name looked for, as udev encodes it; none where
    /// udev makes none (a LUKS header's label: by-label links are of
    /// filesystems and swap only).
    link: Option<String>,
}

impl Ambiguous {
    fn to_json(&self) -> Value {
        Obj::new()
            .set("devices", self.devices.clone())
            .set("picked_by", self.picked_by)
            .set("link", self.link.as_deref())
            .build()
    }
}

/// ENTRY (an fstab or crypttab entry's JSON) with `ambiguous` after its
/// `resolves_to`, where WHY says it is.
fn with_ambiguous(mut entry: Value, why: Option<&Ambiguous>) -> Value {
    if let (Some(a), Value::Obj(o)) = (why, &mut entry) {
        o.push(("ambiguous".into(), a.to_json()));
    }
    entry
}

/// 1536 -> "1.5 KiB".
pub fn human(bytes: u64) -> String {
    const U: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else if v >= 100.0 || (v - v.round()).abs() < 0.05 {
        format!("{} {}", v.round() as u64, U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// Seconds since the epoch as RFC 3339 UTC.
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn examine(sys: &Sys, b: BlockDev) -> Dev {
    let mut d = Dev {
        b,
        table: None,
        contents: vec![],
        boot_code: None,
        partition_boot_code: None,
        first_partition_lba: None,
        read_ok: false,
        fat_itself: false,
        code_only: false,
        beside: vec![],
        hidden: None,
    };
    // Removable-media drives: often empty (reads fail with ENXIO), and
    // never part of the system's layout.
    if matches!(d.b.kind, Kind::Rom | Kind::Floppy) {
        return d;
    }
    // No /dev node to open: nothing is wrong with it.
    if d.b.kind == Kind::Disk && blockdev::hidden(|p| sys.read(p), &d.b.name) {
        return d;
    }
    let Some(src) = sys.open_dev(&d.b.dev_path()) else {
        return d;
    };
    d.read_ok = true;
    let whole = d.b.kind != Kind::Partition;
    if whole {
        d.table = parttable::read_table(&src, d.ss());
        if let Some(t) = &d.table {
            d.first_partition_lba = t.extents().iter().map(|e| e.1).filter(|&s| s > 0).min();
        }
        if d.table.is_some() || d.b.kind == Kind::Disk {
            d.boot_code = Some(bootcode::identify(&src.read_at(0, 512)));
        }
    } else {
        d.partition_boot_code = bootcode::partition_boot_code(&src);
    }
    // A GPT disk's sector 0 is its protective MBR, not a filesystem: only
    // probe a whole device's content when it has no partition table (or the
    // table is an isohybrid's MBR on top of an ISO).
    if !whole || d.table.is_none() || matches!(d.table, Some(Table::Mbr(_))) {
        d.contents = probe::probe_all(&src);
    }
    // The scan for an XFS external log's records reads the device's first
    // 256 KiB, which on a whole disk reaches into a partition that starts
    // below that (an MBR's first at sector 63): a record at or past the
    // first partition's start is that partition's log, not the disk's.
    if let Some(first) = d.first_partition_lba {
        let start = first.saturating_mul(d.ss());
        d.contents.retain(|c| {
            let at = c.details.0.iter().find(|(k, _)| k == "record_offset");
            c.kind != "xfs_external_log"
                || !at.and_then(|(_, v)| v.as_u64()).is_some_and(|o| o >= start)
        });
    }
    // Nothing found where a read failed: udev's word, as for a device that
    // can't be opened.
    if sys.warn_unread(&d.b.dev_path(), &src) {
        d.read_ok = d.table.is_some() || !d.contents.is_empty();
    }
    d
}

fn udev_content(u: &Udev) -> Value {
    let Some(t) = u.get("ID_FS_TYPE") else {
        return Value::Null;
    };
    Obj::new()
        .set("type", t)
        .set("usage", u.get("ID_FS_USAGE"))
        .set("uuid", u.get("ID_FS_UUID"))
        .set("label", u.get("ID_FS_LABEL_ENC").map(udev_decode))
        .set("version", u.get("ID_FS_VERSION"))
        .set("source", "udev")
        .build()
}

fn content_json(d: &Dev) -> Value {
    if !d.read_ok {
        return udev_content(&d.b.udev);
    }
    let mut v = probe::content_json(&d.contents);
    // What only udev knows (BitLocker) over an old pool's labels: load asks
    // whether there is something else (`pool_device_taken`).
    let zfs = d.contents.iter().any(|c| c.kind == "zfs_member");
    let by_udev = probe::only_udevs(d.b.udev.get("ID_FS_TYPE")).filter(|_| zfs);
    if let Some(ty) = by_udev {
        let mut others = v.arr_at(&["other_signatures"]).to_vec();
        others.push(ty.into());
        v.put("other_signatures", others);
    }
    v
}

/// Partition table fields udev recorded, for when the disk can't be read.
fn udev_partition(u: &Udev) -> Obj {
    let mut o = Obj::new();
    o.put_some("scheme", u.get("ID_PART_ENTRY_SCHEME"));
    o.put_some("type", u.get("ID_PART_ENTRY_TYPE"));
    if let Some(t) = u.get("ID_PART_ENTRY_TYPE") {
        let name = if let Some(hex) = t.strip_prefix("0x") {
            u8::from_str_radix(hex, 16)
                .ok()
                .and_then(parttable::mbr_type_name)
        } else {
            parttable::gpt_type_name(t)
        };
        o.put("type_name", name);
    }
    o.put_some("uuid", u.get("ID_PART_ENTRY_UUID"));
    o.put_some("partlabel", u.get("ID_PART_ENTRY_NAME").map(udev_decode));
    o.put_some("flags", u.get("ID_PART_ENTRY_FLAGS"));
    o.put("source", "udev");
    o
}

/// Which devices a tag names (`Ctx::tag`).
type Want<'a> = Box<dyn Fn(&Dev) -> bool + 'a>;

struct Ctx<'a> {
    devs: &'a [Dev],
    mounts: &'a [Mount],
}

impl Ctx<'_> {
    fn dev(&self, name: &str) -> Option<&Dev> {
        self.devs.iter().find(|d| d.b.name == name)
    }
    fn by_devno(&self, devno: &str) -> Option<&Dev> {
        self.devs.iter().find(|d| d.b.devno == devno)
    }
    /// The device-mapper device named NAME, as /dev/mapper/NAME is.
    /// Without udev (Alpine's mdev; libdevmapper makes its own nodes),
    /// /dev/mapper/root is a block node of its own, not a link to ../dm-0,
    /// so following links never reaches the kernel's name.
    fn dm_named(&self, name: &str) -> Option<&Dev> {
        self.devs
            .iter()
            .find(|d| d.b.dm_name.as_deref() == Some(name))
    }
    fn partition_uuid(&self, d: &Dev) -> Option<String> {
        if let (Some(parent), Some(n)) = (&d.b.parent, d.b.partition_number) {
            if let Some(t) = self.dev(parent).and_then(|p| p.table.as_ref()) {
                return t.partition_json(n, 512).and_then(|o| {
                    o.build()
                        .get("uuid")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            }
        }
        d.b.udev.get("ID_PART_ENTRY_UUID").map(str::to_string)
    }
    /// Whether `d` is a partition of the ESP's type (GPT's, or MBR's 0xef).
    fn is_esp_partition(&self, d: &Dev) -> bool {
        d.b.parent
            .as_ref()
            .and_then(|p| self.dev(p))
            .and_then(|p| p.table.as_ref())
            .is_some_and(|t| {
                let n = d.b.partition_number.unwrap_or(0);
                match t {
                    Table::Gpt { gpt, .. } => gpt
                        .parts
                        .iter()
                        .any(|p| p.number == n && p.type_guid == parttable::ESP),
                    Table::Mbr(mb) => mb.parts.iter().any(|p| p.number == n && p.ptype == 0xef),
                }
            })
            || d.b
                .udev
                .get("ID_PART_ENTRY_TYPE")
                .is_some_and(|t| t == parttable::ESP || t == "0xef")
    }
    /// Whether D is a GPT partition typed XBOOTLDR (Linux extended boot).
    fn is_xbootldr_partition(&self, d: &Dev) -> bool {
        d.b.parent
            .as_ref()
            .and_then(|p| self.dev(p))
            .and_then(|p| p.table.as_ref())
            .is_some_and(|t| {
                let n = d.b.partition_number.unwrap_or(0);
                matches!(t, Table::Gpt { gpt, .. } if gpt
                    .parts
                    .iter()
                    .any(|p| p.number == n && p.type_guid == parttable::XBOOTLDR))
            })
            || d.b
                .udev
                .get("ID_PART_ENTRY_TYPE")
                .is_some_and(|t| t == parttable::XBOOTLDR)
    }
    fn partition_label(&self, d: &Dev) -> Option<String> {
        if let (Some(parent), Some(n)) = (&d.b.parent, d.b.partition_number) {
            if let Some(Table::Gpt { gpt, .. }) = self.dev(parent).and_then(|p| p.table.as_ref()) {
                return gpt
                    .parts
                    .iter()
                    .find(|p| p.number == n)
                    .map(|p| p.name.clone());
            }
        }
        d.b.udev.get("ID_PART_ENTRY_NAME").map(udev_decode)
    }

    /// The kernel name of the device an fstab/crypttab spec or a mount
    /// source names.
    fn resolve(&self, sys: &Sys, spec: &str) -> Option<String> {
        // A device path first: udev keeps '=' in link names
        // (/dev/disk/by-label/data=1), so it mustn't be split as a tag.
        let path = spec.trim_matches('"');
        if path.starts_with("/dev/") {
            // Follow /dev/mapper/x, /dev/disk/by-*/x, /dev/vg/lv links.
            let canon = std::fs::canonicalize(sys.p(path)).ok();
            let name = canon
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            let name = name.unwrap_or_else(|| path.trim_start_matches("/dev/").to_string());
            let mapper = match &canon {
                Some(c) => c
                    .parent()
                    .and_then(|p| p.file_name())
                    .is_some_and(|d| d == "mapper")
                    .then_some(name.as_str()),
                None => path.strip_prefix("/dev/mapper/"),
            };
            return self
                .dev(&name)
                .or_else(|| self.dm_named(mapper?))
                .map(|d| d.b.name.clone())
                .or_else(|| {
                    // A link udev knows of, though not on this root's /dev.
                    self.devs
                        .iter()
                        .find(|d| d.b.udev.links.iter().any(|l| l == path))
                        .map(|d| d.b.name.clone())
                });
        }
        let (key, val) = spec.split_once('=')?;
        self.resolve_tag(sys, key, val, None)
            .0
            .map(|d| d.b.name.clone())
    }

    /// `resolve`, and why it named the device it did when the spec names
    /// something more than one filesystem or partition holds
    /// (`Ambiguous`): a tag, or udev's link of one (/dev/disk/by-label/X,
    /// as NixOS's fstab has them).  AT: the fstab entry's mount point.
    fn resolve_noted(
        &self,
        sys: &Sys,
        spec: &str,
        at: Option<&str>,
    ) -> (Option<String>, Option<Ambiguous>) {
        if spec.trim_matches('"').starts_with("/dev/") {
            if let Some((key, name)) = link_tag(spec) {
                if let Some((d, Some(why))) = self.tag(sys, key, &name, at) {
                    return (Some(d.b.name.clone()), Some(why));
                }
            }
            return (self.resolve(sys, spec), None);
        }
        let Some((key, val)) = spec.split_once('=') else {
            return (None, None);
        };
        let (d, why) = self.resolve_tag(sys, key, val, at);
        (d.map(|d| d.b.name.clone()), why)
    }

    /// The device the tag KEY=VAL names (VAL as fstab has it, quotes and
    /// all), and why, if more than one holds it (`tag`).  The value as
    /// libmount takes it, then as systemd does (`tag_value`): where they
    /// differ and both name a device, the one mounted, else libmount's.
    fn resolve_tag(
        &self,
        sys: &Sys,
        key: &str,
        val: &str,
        at: Option<&str>,
    ) -> (Option<&Dev>, Option<Ambiguous>) {
        let mounted = |d: &Dev| self.mounts.iter().any(|m| self.mount_of(sys, m, d));
        let (blkid, systemd) = tag_value(val);
        let a = blkid.and_then(|v| self.tag(sys, key, v, at));
        let b = (blkid != Some(systemd))
            .then(|| self.tag(sys, key, systemd, at))
            .flatten();
        let found = match (a, b) {
            (Some(a), Some(b)) if !mounted(a.0) && mounted(b.0) => Some(b),
            (a, b) => a.or(b),
        };
        match found {
            Some((d, why)) => (Some(d), why),
            None => (None, None),
        }
    }

    /// The device an fstab UUID= or LABEL= names when no probe's superblock
    /// holds it: one read with nothing recognised on it (`ReiserFS`, UDF,
    /// GEFS), by udev's record of it.  For load/unrecognised.rs, which
    /// refuses such a mount.  None where two have it, or udev runs none.
    fn resolve_unprobed(&self, spec: &str) -> Option<String> {
        let (key, val) = spec.split_once('=')?;
        let (blkid, systemd) = tag_value(val);
        let holds = |d: &Dev| {
            let have = match key {
                "UUID" => d.b.udev.get("ID_FS_UUID").map(str::to_string),
                "LABEL" => d.b.udev.get("ID_FS_LABEL_ENC").map(udev_decode),
                _ => None,
            };
            have.is_some_and(|h| {
                [blkid, Some(systemd)]
                    .into_iter()
                    .flatten()
                    .any(|v| h == v || key == "UUID" && h.eq_ignore_ascii_case(v))
            })
        };
        let mut found = self.devs.iter().filter(|d| {
            d.read_ok
                && d.contents.is_empty()
                && d.table.is_none()
                && d.b.holders.is_empty()
                && holds(d)
        });
        let first = found.next()?;
        found.next().is_none().then(|| first.b.name.clone())
    }

    /// The device that SPEC, a mount's source or fstab's name of it, means of
    /// those whose content the dump lacks (`Dev::hidden`) that is on several
    /// devices: the first one it names, as `A:B`, or that has its UUID or label.
    /// For load/unrecognised.rs, as `resolve_unprobed`'s.  (With one device a
    /// mount names it, and fstab's UUID of it is none that the dump knows, as
    /// ever: load goes on, and dump warns.)
    fn resolve_hidden(&self, sys: &Sys, spec: &str) -> Option<String> {
        let several = |d: &&Dev| {
            let on = d.hidden.as_ref();
            on.is_some_and(crate::wholedisk::on_several)
        };
        let of = |n: &str| self.dev(n).filter(several);
        let mut parts = spec.split(':').filter(|p| p.starts_with("/dev/"));
        let by_path = parts.find_map(|p| of(&self.resolve(sys, p)?));
        let tagged = |d: &&Dev| {
            let on = d.hidden.as_slice();
            several(d) && crate::wholedisk::by_tag(on, spec).is_some()
        };
        let d = by_path.or_else(|| self.devs.iter().find(tagged))?;
        Some(d.b.name.clone())
    }

    /// The device the tag KEY=VAL (its value unquoted) names, and why, if
    /// more than one holds it.  AT: the fstab entry's mount point.
    ///
    /// Two devices can hold one filesystem UUID or label (a thin snapshot
    /// of an LV, docs/design/qubes.md): the one mounted wins.  (Only over
    /// an unmounted LV found first: elsewhere the first, as before.)
    ///
    /// Two filesystems of one label, or partitions of one GPT name (OG4
    /// cnames-2), or of one UUID (a cloned disk): the one the source had
    /// mounted (at AT, where more than one is), else the one it had
    /// something over (opened, assembled), else the device udev gave
    /// /dev/disk/by-label/NAME (by-partlabel, by-uuid, by-partuuid), which
    /// libmount (blkid's udev evaluation) and systemd's generators take,
    /// when the dump can tell; else the first, as before.  One filesystem
    /// on several devices (a multi-device btrfs, a ZFS pool, an md array's
    /// members, each a member of its own), a layer under another of them
    /// (an LVM origin's -real, an array's member) and a classic LVM
    /// snapshot beside its origin (lvm2 has udev give the origin the
    /// links) aren't two.  A thin pool's own devices hold nothing a tag
    /// names: what they show is the thin LV written first into the pool.
    /// A btrfs is mounted by its mount's source (`mount_of`).
    fn tag(
        &self,
        sys: &Sys,
        key: &str,
        val: &str,
        at: Option<&str>,
    ) -> Option<(&Dev, Option<Ambiguous>)> {
        let mounted = |d: &&Dev| self.mounts.iter().any(|m| self.mount_of(sys, m, d));
        let pick = |want: &dyn Fn(&Dev) -> bool| {
            let first = self.devs.iter().find(|d| want(d));
            match first {
                Some(f)
                    if f.b
                        .dm_uuid
                        .as_deref()
                        .is_some_and(|u| u.starts_with("LVM-"))
                        && !mounted(&f) =>
                {
                    self.devs.iter().filter(|d| want(d)).find(mounted).or(first)
                }
                _ => first,
            }
        };
        let (dir, want): (&str, Want<'_>) = match key {
            "UUID" => (
                "by-uuid",
                Box::new(|d: &Dev| d.fs_uuid().is_some_and(|u| u.eq_ignore_ascii_case(val))),
            ),
            "LABEL" => (
                "by-label",
                Box::new(|d: &Dev| d.fs_label().as_deref() == Some(val)),
            ),
            "PARTUUID" => (
                "by-partuuid",
                Box::new(|d: &Dev| {
                    self.partition_uuid(d)
                        .is_some_and(|u| u.eq_ignore_ascii_case(val))
                }),
            ),
            "PARTLABEL" => (
                "by-partlabel",
                Box::new(|d: &Dev| self.partition_label(d).as_deref() == Some(val)),
            ),
            _ => return None,
        };
        // A thin pool's own devices show the superblock of the thin LV
        // written first into the pool, and hold nothing of their own.
        let want = |d: &Dev| want(d) && !btrfs::thin_pool_own(self, d);
        let picked = pick(&want)?;
        let all: Vec<&Dev> = self.devs.iter().filter(|d| want(d)).collect();
        let top: Vec<&Dev> = all
            .iter()
            .copied()
            .filter(|d| !all.iter().any(|m| m.b.name != d.b.name && self.under(d, m)))
            .collect();
        // A classic snapshot over the same match (the origin's -real) as
        // another of them: lvm2 marks its links low priority.
        let top: Vec<&Dev> = top
            .iter()
            .copied()
            .filter(|d| {
                !(self.cow_snapshot(d)
                    && top.iter().any(|e| {
                        e.b.name != d.b.name
                            && all.iter().any(|m| self.under(m, d) && self.under(m, e))
                    }))
            })
            .collect();
        if Self::filesystems(&top) < 2 {
            return Some((picked, None));
        }
        // udev's link name: the value as the device has it (a UUID's case).
        // by-label is of filesystems and swap only, by-uuid of LUKS headers
        // too (60-persistent-storage.rules).
        let usage = top[0].fs_usage();
        let linked = match (key, usage.as_deref()) {
            (_, None) | ("PARTLABEL" | "PARTUUID", _) => true,
            ("LABEL", Some(u)) => matches!(u, "filesystem" | "other"),
            (_, Some(u)) => matches!(u, "filesystem" | "other" | "crypto"),
        };
        let name = match key {
            "UUID" => top[0].fs_uuid(),
            "PARTUUID" => self.partition_uuid(top[0]),
            _ => Some(val.to_string()),
        };
        let link = name
            .filter(|_| linked)
            .map(|n| format!("/dev/disk/{dir}/{}", udev_encode(&n)));
        let mounted_at = |d: &&Dev| {
            at.is_some_and(|a| {
                self.mounts
                    .iter()
                    .any(|m| m.target == a && self.mount_of(sys, m, d))
            })
        };
        let in_use = |d: &&Dev| !d.b.holders.is_empty();
        let one = |f: &dyn Fn(&&Dev) -> bool| {
            let v: Vec<&Dev> = top.iter().copied().filter(|d| f(d)).collect();
            (v.len() == 1).then(|| v[0])
        };
        let (dev, picked_by) = if let Some(d) = one(&mounted_at).or_else(|| one(&mounted)) {
            (d, "mounted")
        } else if let Some(d) = one(&in_use).filter(|_| !top.iter().any(mounted)) {
            (d, "in_use")
        } else if let Some(d) = link.as_deref().and_then(|l| self.link_target(sys, l, &top)) {
            (d, "udev_link")
        } else if picked.b.name != all[0].b.name {
            (picked, "mounted")
        } else {
            (picked, "first")
        };
        let mut devices: Vec<String> = top.iter().map(|d| d.b.name.clone()).collect();
        if !devices.contains(&dev.b.name) {
            devices.insert(0, dev.b.name.clone());
        }
        Some((
            dev,
            Some(Ambiguous {
                devices,
                picked_by,
                link,
            }),
        ))
    }

    /// Whether mount M is of D.  A btrfs mount's device number is the
    /// filesystem's anonymous one (0:N), never its device's: its source
    /// (the device it was mounted from) says.  Without that, a mounted
    /// btrfs beside an idle thin snapshot of its LV (one UUID and label),
    /// or beside the seed device it is built on (its label), was no mounted
    /// one, and `tag` took udev's link, which the snapshot's activation (the
    /// dump's own) moves to the snapshot: a raw volume load writes back
    /// unmounted, so nothing was restored into the mount point (audit b1
    /// btrfs-thin rerun).
    fn mount_of(&self, sys: &Sys, m: &Mount, d: &Dev) -> bool {
        m.devno == d.b.devno
            || (m.fstype == "btrfs"
                && m.source.starts_with("/dev/")
                && self.resolve(sys, &m.source).as_deref() == Some(d.b.name.as_str()))
    }

    /// Whether LOWER is under UPPER: one of its holders, theirs, and so on.
    fn under(&self, lower: &Dev, upper: &Dev) -> bool {
        let mut seen: Vec<&str> = Vec::new();
        let mut todo: Vec<&str> = lower.b.holders.iter().map(String::as_str).collect();
        while let Some(h) = todo.pop() {
            if h == upper.b.name {
                return true;
            }
            if seen.contains(&h) || seen.len() > 64 {
                continue;
            }
            seen.push(h);
            if let Some(d) = self.dev(h) {
                todo.extend(d.b.holders.iter().map(String::as_str));
            }
        }
        false
    }

    /// Whether D is a classic (copy-on-write) LVM snapshot: a
    /// device-mapper device over its -cow.
    fn cow_snapshot(&self, d: &Dev) -> bool {
        d.b.dm_uuid
            .as_deref()
            .is_some_and(|u| u.starts_with("LVM-"))
            && d.b.slaves.iter().any(|s| {
                self.dev(s)
                    .and_then(|x| x.b.dm_name.as_deref())
                    .is_some_and(|n| n.ends_with("-cow"))
            })
    }

    /// How many filesystems DEVS hold: a multi-device one's members count
    /// once (its filesystem UUID), each its own member (btrfs's device
    /// UUID, a ZFS vdev's GUID, an md member's UUID); a copy of a member
    /// (a cloned disk: the same filesystem and member) is another.  Any
    /// other device once.
    fn filesystems(devs: &[&Dev]) -> usize {
        const MULTI: [&str; 6] = [
            "btrfs",
            "bcachefs",
            "zfs_member",
            "linux_raid_member",
            "ddf_raid_member",
            "isw_raid_member",
        ];
        let mut multi: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut n = 0;
        for d in devs {
            match (d.fs_type(), d.fs_uuid()) {
                (Some(t), Some(u)) if MULTI.contains(&t.as_str()) => {
                    let ids = multi.entry(u.to_ascii_lowercase()).or_default();
                    ids.extend(d.member_id());
                }
                _ => n += 1,
            }
        }
        n + multi
            .values()
            .map(|ids| {
                ids.iter()
                    .map(|i| ids.iter().filter(|j| *j == i).count())
                    .max()
                    .unwrap_or(1)
            })
            .sum::<usize>()
    }

    /// Of AMONG, the device udev's link LINK is: the node the link on this
    /// root's /dev points to (or one of AMONG that sits over it), else the
    /// one device of AMONG whose udev record claims it at the highest link
    /// priority ("L:", lvm2's -100 for a snapshot).  Several claim a link
    /// they hold a name for, though only one gets it, so claims of one
    /// priority settle nothing.
    fn link_target<'d>(&self, sys: &Sys, link: &str, among: &[&'d Dev]) -> Option<&'d Dev> {
        let p = sys.p(link);
        let node = std::fs::canonicalize(&p)
            .ok()
            .or_else(|| std::fs::read_link(&p).ok())
            .and_then(|t| t.file_name().map(|n| n.to_string_lossy().into_owned()));
        if let Some(n) = node {
            return among
                .iter()
                .copied()
                .find(|d| d.b.name == n || self.dev(&n).is_some_and(|lower| self.under(lower, d)));
        }
        let claim: Vec<&'d Dev> = among
            .iter()
            .copied()
            .filter(|d| d.b.udev.links.iter().any(|l| l == link))
            .collect();
        let prio = |d: &Dev| d.b.udev.link_priority.unwrap_or(0);
        let best = claim.iter().map(|d| prio(d)).max()?;
        let claim: Vec<&'d Dev> = claim.into_iter().filter(|d| prio(d) == best).collect();
        (claim.len() == 1).then(|| claim[0])
    }

    fn mounts_of(&self, sys: &Sys, d: &Dev) -> Vec<&Mount> {
        self.mounts
            .iter()
            .filter(|m| mounts::is_layout_mount(m))
            .filter(|m| {
                m.devno == d.b.devno
                    || (m.source.starts_with("/dev/")
                        && self.resolve(sys, &m.source).as_deref() == Some(d.b.name.as_str()))
            })
            .collect()
    }
}

/// Where udev has its links of a tag, in /dev/disk, and the tag's key.
const TAG_LINKS: [(&str, &str); 4] = [
    ("by-label", "LABEL"),
    ("by-partlabel", "PARTLABEL"),
    ("by-uuid", "UUID"),
    ("by-partuuid", "PARTUUID"),
];

/// The tag (its key and value) that the fstab spec SPEC, a path, is udev's
/// link of: /dev/disk/by-label/X.
pub(crate) fn link_tag(spec: &str) -> Option<(&'static str, String)> {
    let link = spec.trim_matches('"').strip_prefix("/dev/disk/")?;
    let (dir, name) = link.split_once('/')?;
    let (_, key) = TAG_LINKS.iter().find(|(d, _)| *d == dir)?;
    (!name.is_empty() && !name.contains('/')).then(|| (*key, udev_decode(name)))
}

/// The kernel name of the device that the fstab spec SPEC names, for
/// `wholedisk::settle`, in whose time a disk with a GPT has no `contents`
/// yet: the one udev's link of a tag is on this root's /dev, which systemd
/// mounts, else `Ctx::resolve`'s of DEVS.
pub(crate) fn resolve_early(
    sys: &Sys,
    devs: &[Dev],
    mounts: &[Mount],
    spec: &str,
) -> Option<String> {
    let linked = || {
        let (key, val) = spec.split_once('=')?;
        let (dir, _) = TAG_LINKS.iter().find(|(_, k)| *k == key)?;
        let link = format!("/dev/disk/{dir}/{}", udev_encode(tag_value(val).1));
        let node = std::fs::canonicalize(sys.p(&link)).ok()?;
        Some(node.file_name()?.to_string_lossy().into_owned())
    };
    linked().or_else(|| Ctx { devs, mounts }.resolve(sys, spec))
}

/// The value of an fstab/crypttab tag (what follows `LABEL=`, `UUID=`,
/// `PARTUUID=`, `PARTLABEL=`), unquoted as the restored system's two readers
/// of it do (OG4 H-2, cnames-1): first libmount's (libblkid
/// `blkid_parse_tag_string`: a value that starts with `"` or `'` is what
/// lies between it and the last of that same quote, anything after it
/// dropped; none: no tag, so `None`), then systemd's (fstab-generator and
/// cryptsetup-generator, fstab-util.c `tag_to_udev_node` -> `unquote(v,
/// "\"'")`: one matching pair around the whole value dropped, else the
/// value as it is).  Neither knows an escape, and a quote inside the value,
/// or at its end only, is the name's own.  The two differ only for a value
/// that starts with a quote and doesn't end with it.
pub(crate) fn tag_value(val: &str) -> (Option<&str>, &str) {
    let b = val.as_bytes();
    match b.first() {
        Some(&q @ (b'"' | b'\'')) => {
            let rest = &val[1..];
            let blkid = rest.rfind(char::from(q)).map(|i| &rest[..i]);
            let systemd = if b.len() >= 2 && b[b.len() - 1] == q {
                &val[1..val.len() - 1]
            } else {
                val
            };
            (blkid, systemd)
        }
        _ => (Some(val), val),
    }
}

fn partition_json(ctx: &Ctx<'_>, sys: &Sys, disk: &Dev, p: &Dev) -> Value {
    let mut o = Obj::new()
        .set("name", p.b.name.as_str())
        .set("path", p.b.dev_path())
        .set("devno", p.b.devno.as_str());
    let n = p.b.partition_number.unwrap_or(0);
    let from_table = disk
        .table
        .as_ref()
        .and_then(|t| t.partition_json(n, disk.ss()));
    match from_table {
        Some(t) => {
            let start =
                t.0.iter()
                    .find(|(k, _)| k == "start_bytes")
                    .and_then(|(_, v)| v.as_u64());
            let size =
                t.0.iter()
                    .find(|(k, _)| k == "size_bytes")
                    .and_then(|(_, v)| v.as_u64());
            for (k, v) in t.0 {
                o.put(&k, v);
            }
            let kstart = p.b.start_sectors.map(|s| s * 512);
            // The kernel's view of an extended partition is a 1 KiB stub.
            let is_ext =
                o.0.iter()
                    .any(|(k, v)| k == "extended" && *v == Value::Bool(true));
            o.put(
                "matches_kernel",
                kstart == start && (is_ext || size == Some(p.b.size_bytes)),
            );
        }
        None => {
            o.put("number", n);
            o.put("start_bytes", p.b.start_sectors.map(|s| s * 512));
            o.put("size_bytes", p.b.size_bytes);
            for (k, v) in udev_partition(&p.b.udev).0 {
                o.put(&k, v);
            }
        }
    }
    o.put("links", p.b.udev.links.clone());
    o.put("holders", p.b.holders.clone());
    o.put("content", content_json(p));
    o.put_some("boot_code", p.partition_boot_code);
    o.put("mounted_at", {
        let mut t: Vec<String> = ctx
            .mounts_of(sys, p)
            .iter()
            .map(|m| m.target.clone())
            .collect();
        t.sort();
        t
    });
    o.build()
}

fn whole_json(ctx: &Ctx<'_>, sys: &Sys, d: &Dev, src: Option<&dyn ByteSource>) -> Obj {
    let b = &d.b;
    let mut o = Obj::new()
        .set("name", b.name.as_str())
        .set("path", b.dev_path())
        .set("kind", b.kind.name())
        .set("devno", b.devno.as_str())
        .set("size_bytes", b.size_bytes)
        .set("size", human(b.size_bytes))
        .set("logical_sector_size", b.logical_block_size)
        .set("physical_sector_size", b.physical_block_size);
    if b.kind == Kind::Disk {
        o.put("model", b.model.clone());
        o.put("vendor", b.vendor.clone());
        o.put("serial", b.serial.clone());
        o.put("wwid", b.wwid.clone());
        o.put("firmware_revision", b.firmware.clone());
        o.put("transport", b.transport());
        o.put("rotational", b.rotational);
        o.put("removable", b.removable);
    }
    o.put("read_only", b.read_only);
    o.put("discard", b.discard_max_bytes.map(|n| n > 0));
    o.put("links", b.udev.links.clone());
    o.put("holders", b.holders.clone());
    o.put("slaves", b.slaves.clone());
    let total_sectors = b.size_bytes / d.ss();
    let table = match &d.table {
        Some(t) => {
            let mut j = t.header_json(d.ss(), total_sectors);
            if d.fat_itself {
                crate::wholedisk::fat_mark(&mut j, t, d.ss());
            }
            j
        }
        None if !d.read_ok => match b.udev.get("ID_PART_TABLE_TYPE") {
            Some(t) => Obj::new()
                .set("type", t)
                .set("uuid", b.udev.get("ID_PART_TABLE_UUID"))
                .set("source", "udev")
                .build(),
            None => Value::Null,
        },
        None => Value::Null,
    };
    o.put("partition_table", table);
    let parts: Vec<Value> = ctx
        .devs
        .iter()
        .filter(|p| p.b.parent.as_deref() == Some(b.name.as_str()))
        .map(|p| partition_json(ctx, sys, d, p))
        .collect();
    if let Some(Table::Gpt { gpt, .. }) = &d.table {
        // Entries the kernel didn't create a device for.
        let known: Vec<u32> = ctx
            .devs
            .iter()
            .filter(|p| p.b.parent.as_deref() == Some(b.name.as_str()))
            .filter_map(|p| p.b.partition_number)
            .collect();
        let missing: Vec<u32> = gpt
            .parts
            .iter()
            .map(|p| p.number)
            .filter(|n| !known.contains(n))
            .collect();
        if !missing.is_empty() {
            o.put("partitions_without_device", missing);
        }
    }
    o.put("partitions", parts);
    if let Some(bc) = &d.boot_code {
        let mut bc = bc.to_json(src, d.ss(), d.first_partition_lba);
        if let Some(t) = d.table.as_ref().filter(|_| d.code_only) {
            bc.put("code_b64", crate::bytes::base64(t.boot_code()));
        }
        o.put("boot_code", bc);
    }
    o.put("content", content_json(d));
    o.put("mounted_at", {
        let mut t: Vec<String> = ctx
            .mounts_of(sys, d)
            .iter()
            .map(|m| m.target.clone())
            .collect();
        t.sort();
        t
    });
    o
}

fn dm_json(d: &Dev) -> Value {
    let uuid = d.b.dm_uuid.clone().unwrap_or_default();
    let name = d.b.dm_name.clone().unwrap_or_default();
    let mut o = Obj::new()
        .set("dm_name", name.as_str())
        .set("dm_uuid", uuid.as_str())
        .set("mapper_path", format!("/dev/mapper/{name}"));
    if let Some(rest) = uuid.strip_prefix("LVM-") {
        o.put("target", "lvm");
        if let Some((vg, lv)) = blockdev::split_lvm_dm_name(&name) {
            o.put("vg", vg);
            o.put("lv", lv);
        }
        // `get`, not indexing: the uuid comes from sysfs through a lossy
        // UTF-8 read, so a cut can land inside a multi-byte char.  A uuid
        // that doesn't split cleanly leaves the fields out.
        if let (true, Some(vg_uuid), Some(lv_uuid)) =
            (rest.len() >= 64, rest.get(..32), rest.get(32..64))
        {
            o.put("vg_uuid", probe::lvm::format_uuid(vg_uuid));
            o.put("lv_uuid", probe::lvm::format_uuid(lv_uuid));
            o.put_some(
                "lv_layer",
                rest.get(64..)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.trim_start_matches('-').to_string()),
            );
        }
    } else if uuid.starts_with("CRYPT-VERITY-") {
        // libcryptsetup names a dm-verity device CRYPT-VERITY-<the hash
        // device's superblock UUID>-<name> (GNOME OS's /usr, seen on
        // gnomeos51 in GN2): not a crypt mapping, nothing load opens or
        // makes; its data and hash devices are `verity_roles`'.
        o.put("target", "verity");
        o.put("crypt_type", "VERITY");
    } else if let Some(rest) = uuid.strip_prefix("CRYPT-") {
        o.put("target", "crypt");
        let (kind, tail) = rest.split_once('-').unwrap_or((rest, ""));
        o.put("crypt_type", kind);
        if kind.starts_with("LUKS") {
            o.put_some("luks_uuid", luks_uuid_from_dm(tail));
        }
    } else if uuid.starts_with("mpath-") {
        o.put("target", "multipath");
    } else if uuid.starts_with("part") && uuid.contains('-') {
        o.put("target", "partition");
    } else if uuid.starts_with("INTEGRITY-") {
        o.put("target", "integrity");
    } else {
        o.put("target", if uuid.is_empty() { "unknown" } else { "other" });
    }
    o.build()
}

/// Each dm-verity device's (`dm_json`'s target `verity`) data and hash
/// devices, by what its two slaves hold: the hash device has the
/// `DM_verity_hash` superblock (GNOME OS's usr-verity partition, the data
/// device its usr partition holding the erofs).  SECTIONS: the disks (their
/// partitions too), md arrays and dm devices, where the slaves are.
fn verity_roles(dm: &mut [Value], sections: &[&[Value]]) {
    let mut kinds: Vec<(String, Option<String>)> = Vec::new();
    for v in sections.iter().flat_map(|s| s.iter()) {
        let parts = v.get("partitions").and_then(Value::as_array);
        for x in std::iter::once(v).chain(parts.into_iter().flatten()) {
            if let Some(n) = x.get("name").and_then(Value::as_str) {
                kinds.push((
                    n.to_string(),
                    x.str_at(&["content", "type"]).map(str::to_string),
                ));
            }
        }
    }
    let kind = |n: &str| {
        kinds
            .iter()
            .find(|(x, _)| x == n)
            .and_then(|(_, k)| k.clone())
    };
    for d in dm.iter_mut() {
        if d.str_at(&["dm", "target"]) != Some("verity") {
            continue;
        }
        let slaves: Vec<String> = d
            .get("slaves")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let hash = slaves
            .iter()
            .find(|s| kind(s).as_deref() == Some("DM_verity_hash"))
            .cloned();
        let data = slaves
            .iter()
            .find(|s| Some(*s) != hash.as_ref())
            .filter(|_| slaves.len() == 2 && hash.is_some())
            .cloned();
        if let Some(o) = d.get_mut("dm") {
            o.put("data_device", data);
            o.put("hash_device", hash);
        }
    }
}

/// The LUKS uuid, dashed, from the hex that follows `CRYPT-LUKSn-` in a dm
/// uuid; `None` when there are fewer than 32 bytes or a cut would land
/// inside a multi-byte char (sysfs is input, read lossily).
pub fn luks_uuid_from_dm(tail: &str) -> Option<String> {
    let h = tail.get(..32)?;
    Some(format!(
        "{}-{}-{}-{}-{}",
        h.get(0..8)?,
        h.get(8..12)?,
        h.get(12..16)?,
        h.get(16..20)?,
        h.get(20..32)?
    ))
}

fn md_json(sys: &Sys, d: &Dev) -> Value {
    let base = format!("/sys/block/{}/md", d.b.name);
    let r = |f: &str| sys.read_trim(&format!("{base}/{f}"));
    // A member source open assembled the array from a snapshot of (E1):
    // the member itself.
    let mut members: Vec<(String, String)> = sys
        .list(&base)
        .into_iter()
        .filter_map(|e| e.strip_prefix("dev-").map(str::to_string))
        .map(|m| (blockdev::md_snapshot_origin(sys, &m).unwrap_or_else(|| m.clone()), m))
        .collect();
    members.sort_by(|a, b| crate::sys::natural_cmp(&a.0, &b.0));
    let members: Vec<Value> = members
        .iter()
        .map(|(name, m)| {
            Obj::new()
                .set("device", name.as_str())
                .set("slot", sys.read_trim(&format!("{base}/dev-{m}/slot")))
                .set("state", sys.read_trim(&format!("{base}/dev-{m}/state")))
                .build()
        })
        .collect();
    Obj::new()
        .set("level", r("level"))
        .set(
            "raid_disks",
            r("raid_disks").and_then(|v| v.parse::<u32>().ok()),
        )
        .set("metadata_version", r("metadata_version"))
        .set(
            "chunk_size",
            r("chunk_size").and_then(|v| v.parse::<u64>().ok()),
        )
        .set("layout", r("layout"))
        .set("array_state", r("array_state"))
        .set(
            "degraded",
            r("degraded").and_then(|v| v.parse::<u32>().ok()),
        )
        .set("sync_action", r("sync_action"))
        .set("uuid", d.b.udev.get("MD_UUID"))
        .set("name", d.b.udev.get("MD_NAME"))
        .set("devname", d.b.udev.get("MD_DEVNAME"))
        .set("members", members)
        .build()
}

fn lvm_json(ctx: &Ctx<'_>) -> Value {
    // Each VG from the PV with the newest metadata.
    let mut vgs: BTreeMap<String, (u64, Value)> = BTreeMap::new();
    let mut pv_dev: BTreeMap<String, String> = BTreeMap::new();
    // The PVs recorded on a device that is no md member.  With md metadata
    // 1.0 or 0.90 an array's data starts at its members' start, so each
    // member shows the array's PV label too: the array is the PV
    // (`r2stacks-1`), whichever order the scan gives.
    let mut not_member: BTreeSet<String> = BTreeSet::new();
    for d in ctx.devs {
        let member = d.contents.iter().any(|c| c.kind == "linux_raid_member");
        for c in &d.contents {
            if c.kind != "LVM2_member" {
                continue;
            }
            // A thin LV's own pool and the pool's data device can show the
            // first thin LV's label too: the LV's device is the one.
            let layer =
                d.b.dm_uuid
                    .as_deref()
                    .is_some_and(|u| u.starts_with("LVM-") && u[4..].contains('-'));
            if let Some(u) = &c.uuid {
                if (!layer || !pv_dev.contains_key(u)) && !(member && not_member.contains(u)) {
                    pv_dev.insert(u.clone(), d.b.name.clone());
                    if member {
                        not_member.remove(u);
                    } else {
                        not_member.insert(u.clone());
                    }
                }
            }
            if let Some(vg) = &c.extra {
                let id = vg
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let seq = vg.get("seqno").and_then(Value::as_u64).unwrap_or(0);
                if vgs.get(&id).is_none_or(|(s, _)| *s < seq) {
                    vgs.insert(id, (seq, vg.clone()));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (_, (_, mut vg)) in vgs {
        // Tie PVs to devices and LVs to their dm devices.
        if let Value::Obj(o) = &mut vg {
            for (k, v) in o.iter_mut() {
                if k == "physical_volumes" {
                    if let Value::Arr(pvs) = v {
                        for pv in pvs.iter_mut() {
                            let dev = pv
                                .get("id")
                                .and_then(Value::as_str)
                                .and_then(|id| pv_dev.get(id))
                                .cloned();
                            if let Value::Obj(p) = pv {
                                p.push(("device".into(), Value::from(dev)));
                            }
                        }
                    }
                }
            }
            let vgid: String = o
                .iter()
                .find(|(k, _)| k == "id")
                .and_then(|(_, v)| v.as_str())
                .unwrap_or("")
                .replace('-', "");
            for (k, v) in o.iter_mut() {
                if k == "logical_volumes" {
                    if let Value::Arr(lvs) = v {
                        for lv in lvs.iter_mut() {
                            let lvid = lv
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .replace('-', "");
                            let want = format!("LVM-{vgid}{lvid}");
                            let dev = ctx
                                .devs
                                .iter()
                                .find(|d| d.b.dm_uuid.as_deref() == Some(want.as_str()))
                                .map(|d| d.b.name.clone());
                            if let Value::Obj(l) = lv {
                                l.push(("active_device".into(), Value::from(dev)));
                            }
                        }
                    }
                }
            }
        }
        out.push(vg);
    }
    Obj::new().set("volume_groups", out).build()
}

/// Each XFS filesystem with an external log, and the device holding that
/// log: by the filesystem UUID in the log's record headers, or the logdev=
/// mount option when the log device couldn't be read.  A device under the
/// log's can show its records too (an md 1.0 member; a PV whose first
/// extent, the log LV's, starts in its first 256 KiB; a disk whose partition
/// holding the log does): of the devices that show them, the log's is the
/// one logdev= names, else the first that none of the others is on.
fn xfs_external_logs(sys: &Sys, ctx: &Ctx<'_>) -> Value {
    let mut out = Vec::new();
    for d in ctx.devs {
        let Some(c) = d.contents.first().filter(|c| c.kind == "xfs") else {
            continue;
        };
        let internal = c
            .details
            .0
            .iter()
            .find(|(k, _)| k == "log_internal")
            .and_then(|(_, v)| v.as_bool());
        if internal != Some(false) {
            continue;
        }
        let uuid = c.uuid.clone().unwrap_or_default();
        let shown: Vec<&Dev> = ctx
            .devs
            .iter()
            .filter(|l| {
                l.contents.iter().any(|lc| {
                    lc.kind == "xfs_external_log"
                        && lc.details.0.iter().any(|(k, v)| {
                            k == "filesystem_uuid"
                                && v.as_str().is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
                        })
                })
            })
            .collect();
        // UPPER is on LOWER: a partition of that disk, or a device made of
        // it (an md array of its member, an LV of its PV).
        let on = |upper: &Dev, lower: &Dev| {
            upper.b.parent.as_deref() == Some(lower.b.name.as_str())
                || upper.b.slaves.contains(&lower.b.name)
        };
        let by_uuid = shown
            .iter()
            .copied()
            .find(|&l| !shown.iter().any(|&o| on(o, l)))
            .map(|l| l.b.name.clone());
        let option = ctx
            .mounts_of(sys, d)
            .iter()
            .flat_map(|m| m.options.split(',').chain(m.super_options.split(',')))
            .find_map(|o| o.strip_prefix("logdev="))
            .map(str::to_string);
        let by_option = option.as_deref().and_then(|o| ctx.resolve(sys, o));
        // The device the kernel opened for the log, where it shows them.
        let opened = by_option
            .clone()
            .filter(|o| shown.iter().any(|l| l.b.name == *o));
        out.push(
            Obj::new()
                .set("filesystem_uuid", uuid.as_str())
                .set("filesystem_device", d.b.name.as_str())
                .set("log_device", opened.or(by_uuid).or(by_option))
                .set("logdev_option", option)
                .build(),
        );
    }
    Value::Arr(out)
}

/// The ESPs of the disks that hold a vdev of `TrueNAS`'s boot-pool (a
/// partition of GPT type EF00 on such a disk: `TrueNAS`'s installer makes it
/// partition 2), as (partition, disk, volume ID, label), disk by disk.
fn truenas_esps(ctx: &Ctx<'_>) -> Vec<(String, String, Option<String>, Option<String>)> {
    let mut disks: Vec<String> = Vec::new();
    for d in ctx.devs.iter().filter(|d| {
        d.b.kind == Kind::Partition
            && d.fs_type().as_deref() == Some("zfs_member")
            && d.fs_label().as_deref() == Some(crate::zfs_be::TRUENAS_POOL)
    }) {
        if let Some(p) = &d.b.parent {
            if !disks.contains(p) {
                disks.push(p.clone());
            }
        }
    }
    disks.sort();
    let mut out = Vec::new();
    for disk in &disks {
        let table = ctx.dev(disk).and_then(|p| p.table.as_ref());
        let mut parts: Vec<&Dev> = ctx
            .devs
            .iter()
            .filter(|p| p.b.parent.as_deref() == Some(disk.as_str()) && p.b.kind == Kind::Partition)
            .collect();
        parts.sort_by_key(|p| p.b.partition_number.unwrap_or(0));
        for p in parts {
            let n = p.b.partition_number.unwrap_or(0);
            let esp = match table {
                Some(Table::Gpt { gpt, .. }) => gpt
                    .parts
                    .iter()
                    .any(|x| x.number == n && x.type_guid == parttable::ESP),
                _ => p.b.udev.get("ID_PART_ENTRY_TYPE") == Some(parttable::ESP),
            };
            if esp {
                out.push((p.b.name.clone(), disk.clone(), p.fs_uuid(), p.fs_label()));
            }
        }
    }
    out
}

/// The stacking of devices as a tree, for a person to read: keys describe a
/// device, values hold what sits on it.
fn topology(ctx: &Ctx<'_>, sys: &Sys) -> Value {
    fn describe(ctx: &Ctx<'_>, sys: &Sys, d: &Dev) -> String {
        let mut s = format!(
            "{} ({}, {}",
            d.b.name,
            d.b.kind.name(),
            human(d.b.size_bytes)
        );
        if let Some(t) = &d.table {
            s.push_str(match t {
                Table::Gpt { .. } => ", gpt",
                Table::Mbr(_) => ", dos",
            });
        }
        if let Some(n) = &d.b.dm_name {
            s.push_str(&format!(", {n}"));
        }
        s.push(')');
        if let Some(t) = d.fs_type() {
            s.push_str(&format!(" {t}"));
            if let Some(l) = d.fs_label() {
                s.push_str(&format!(" \"{l}\""));
            }
        }
        let m: Vec<String> = ctx
            .mounts_of(sys, d)
            .iter()
            .map(|m| m.target.clone())
            .collect();
        if !m.is_empty() {
            s.push_str(&format!(" on {}", m.join(", ")));
        }
        s
    }
    fn node(ctx: &Ctx<'_>, sys: &Sys, d: &Dev, depth: usize) -> Value {
        let mut o = Obj::new();
        if depth > 16 {
            return o.build();
        }
        let mut kids: Vec<&Dev> = ctx
            .devs
            .iter()
            .filter(|p| p.b.parent.as_deref() == Some(d.b.name.as_str()))
            .collect();
        kids.extend(d.b.holders.iter().filter_map(|h| ctx.dev(h)));
        for k in kids {
            o.put(&describe(ctx, sys, k), node(ctx, sys, k, depth + 1));
        }
        o.build()
    }
    let mut o = Obj::new();
    for d in ctx.devs.iter().filter(|d| {
        d.b.slaves.is_empty()
            && !matches!(
                d.b.kind,
                Kind::Partition | Kind::Zram | Kind::Rom | Kind::Floppy
            )
    }) {
        o.put(&describe(ctx, sys, d), node(ctx, sys, d, 0));
    }
    o.build()
}

fn host_json(sys: &Sys) -> Value {
    let dmi = |f: &str| sys.read_trim(&format!("/sys/class/dmi/id/{f}"));
    // The running kernel's; in a source the stick opened, the kernel's is
    // the stick's own ("backotter"), so the one the system sets at boot.
    let hostname = if sys.offline_source() {
        installed_hostname(sys)
    } else {
        sys.read_trim("/proc/sys/kernel/hostname")
    };
    Obj::new()
        .set("hostname", hostname)
        .set("machine_id", sys.read_trim("/etc/machine-id"))
        .set(
            "dmi",
            Obj::new()
                .set("sys_vendor", dmi("sys_vendor"))
                .set("product_name", dmi("product_name"))
                .set("product_version", dmi("product_version"))
                .set("board_vendor", dmi("board_vendor"))
                .set("board_name", dmi("board_name"))
                .set("bios_vendor", dmi("bios_vendor"))
                .set("bios_version", dmi("bios_version"))
                .set("bios_date", dmi("bios_date"))
                .set("product_uuid", dmi("product_uuid"))
                .set("chassis_type", dmi("chassis_type")),
        )
        .set(
            "virtualization",
            sys.run("systemd-detect-virt", &[])
                .map(|s| s.trim().to_string()),
        )
        .build()
}

/// The hostname the installed system gives its kernel at boot, from its
/// files: /etc/hostname's first word (systemd, and most init systems
/// since), else Slackware's /etc/HOSTNAME up to its first dot (rc.M sets
/// that), else `hostname=` in `OpenRC`'s /etc/conf.d/hostname.  None when
/// none of them names one.
pub(crate) fn installed_hostname(sys: &Sys) -> Option<String> {
    let first_word = |t: &str| {
        t.lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .find(|l| !l.is_empty())
            .and_then(|l| l.split_whitespace().next())
            .map(str::to_string)
    };
    if let Some(h) = sys.read("/etc/hostname").and_then(|t| first_word(&t)) {
        return Some(h);
    }
    if let Some(h) = sys.read("/etc/HOSTNAME").and_then(|t| first_word(&t)) {
        return h
            .split('.')
            .next()
            .filter(|h| !h.is_empty())
            .map(str::to_string);
    }
    let conf = sys.read("/etc/conf.d/hostname")?;
    crate::boot::parse_shell_assignments(&conf)
        .into_iter()
        .rev()
        .find(|(k, v)| k == "hostname" && !v.is_empty())
        .map(|(_, v)| v)
}

fn is_whole_disk(b: &BlockDev) -> bool {
    matches!(b.kind, Kind::Disk | Kind::Nbd | Kind::Ram)
}

/// The pool of a ZFS volume, by udev's /dev/zvol/POOL/... link (load finds
/// zvols the same way: commands.rs `zvols_of`); None for any other device.
fn zvol_pool(b: &BlockDev) -> Option<String> {
    b.udev.links.iter().find_map(|l| {
        crate::load::commands::zvol_of(l)?
            .split('/')
            .next()
            .filter(|p| !p.is_empty())
            .map(str::to_string)
    })
}

/// The pool a ZFS vdev belongs to: its label's, or udev's when the device
/// couldn't be read.
fn member_pool(d: &Dev) -> Option<String> {
    if d.read_ok {
        return d
            .contents
            .iter()
            .filter(|c| c.kind == "zfs_member")
            .find_map(|c| c.extra.as_ref()?.get("name")?.as_str().map(str::to_string));
    }
    (d.b.udev.get("ID_FS_TYPE") == Some("zfs_member"))
        .then(|| d.b.udev.get("ID_FS_LABEL").map(str::to_string))
        .flatten()
}

/// The first of `only` that isn't a whole disk here.
pub fn unknown_disk(sys: &Sys, only: &[String]) -> Option<String> {
    if only.is_empty() {
        return None;
    }
    // FreeBSD's whole disks are kern.disks' (other::freebsd::disks); the
    // other non-Linux systems refuse --only-disk (crate::dump_with).
    match crate::other::Family::current() {
        Some(crate::other::Family::FreeBsd) => return unknown_freebsd_disk(sys, only),
        Some(_) => return None,
        None => {}
    }
    let found = blockdev::scan(sys);
    only.iter()
        .find(|n| !found.iter().any(|b| is_whole_disk(b) && b.name == **n))
        .cloned()
}

/// `unknown_disk` on FreeBSD: the first of `only` kern.disks doesn't list
/// (a CD drive or memory disk neither).
pub fn unknown_freebsd_disk(sys: &Sys, only: &[String]) -> Option<String> {
    let found = crate::other::freebsd::disks(sys);
    only.iter()
        .find(|n| !found.iter().any(|d| d.name == **n))
        .cloned()
}

/// The mount points of the file systems a system needs to start and run:
/// dump refuses to leave out a disk one of them is on (--exclude-disk, or a
/// disk --only-disk doesn't name).  A mount anywhere else (/mnt/backup,
/// /srv/data, /run/media/...) is its disk's own business.
pub const SYSTEM_MOUNTS: [&str; 12] = [
    "/", "/boot", "/efi", "/usr", "/var", "/home", "/root", "/opt", "/etc", "/nix", "/gnu",
    "/sysroot",
];

/// Whether a mount at T is one the system needs (`SYSTEM_MOUNTS`, and
/// anything under /boot: the ESP at /boot/efi).
pub fn system_mount(t: &str) -> bool {
    SYSTEM_MOUNTS.contains(&t) || t.starts_with("/boot/")
}

/// The disks a Linux dump keeps for --only-disk ONLY and --exclude-disk
/// EXCLUDE (`crate::disksel`): every form resolved to the kernel name, the
/// exclusion made the complement (the ZFS volumes left to the pools, as
/// --only-disk leaves them), and refused when the system needs a disk left
/// out (`needed_by_system`).  With them, the kernel names --exclude-disk
/// gave, for `build_with`, which leaves out a ZFS volume among them even
/// when its pool is kept.
///
/// # Errors
///
/// A spec that names no whole disk here, or a disk left out that the
/// system needs, and why (`crate::disksel`).
pub fn choose_disks(
    sys: &Sys,
    only: &[String],
    exclude: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let all = blockdev::scan(sys);
    let whole: Vec<&BlockDev> = all.iter().filter(|b| is_whole_disk(b)).collect();
    let here: Vec<crate::disksel::Here<'_>> = whole
        .iter()
        .map(|b| crate::disksel::Here {
            name: &b.name,
            serials: crate::disksel::linux_serials(sys, b),
            parts: all
                .iter()
                .filter(|p| p.parent.as_deref() == Some(b.name.as_str()))
                .map(|p| p.name.as_str())
                .collect(),
        })
        .collect();
    let (only, exclude) = crate::disksel::resolve_lists(sys, only, exclude, &here)?;
    let disks: Vec<String> = whole
        .iter()
        .filter(|b| zvol_pool(b).is_none())
        .map(|b| b.name.clone())
        .collect();
    let kept = crate::disksel::choose(&only, &exclude, &disks, |d, swap| {
        needed_by_system(sys, d, swap)
    })?;
    Ok((kept, exclude))
}

/// The whole disks here, by kernel name, each with every serial
/// --only-disk takes it by, the dump's first (`disksel::linux_serials`):
/// what bko-backup's setup records a disk by.
pub fn whole_disks(sys: &Sys) -> Vec<(String, Vec<String>)> {
    blockdev::scan(sys)
        .iter()
        .filter(|b| is_whole_disk(b))
        .map(|b| (b.name.clone(), crate::disksel::linux_serials(sys, b)))
        .collect()
}

/// Why the running system needs each of DISKS (whole disks, kernel names),
/// as (disk, why), once each: a file system it mounts at a `system_mount`
/// is on it, through partitions, md arrays and device-mapper, or (ZFS) a
/// vdev of that file system's imported pool is; it holds a PV of a volume
/// group with an active LV; with SWAP, active swap is on it.
pub fn needed_by_system(sys: &Sys, disks: &[String], swap: bool) -> Vec<(String, String)> {
    if disks.is_empty() {
        return Vec::new();
    }
    let all = blockdev::scan(sys);
    let on = |name: &str| -> Vec<String> {
        crate::load::release::bases(&all, name)
            .into_iter()
            .filter(|b| disks.contains(b))
            .collect()
    };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |ds: Vec<String>, why: &str| {
        for d in ds {
            if !out.iter().any(|(x, _)| *x == d) {
                out.push((d, why.to_string()));
            }
        }
    };
    let mounts = sys
        .read("/proc/self/mountinfo")
        .map(|t| mounts::parse_mountinfo(&t))
        .unwrap_or_default();
    let mut zfs: Vec<(String, String)> = Vec::new();
    for m in mounts.iter().filter(|m| system_mount(&m.target)) {
        if m.fstype == "zfs" {
            if let Some(p) = m.source.split('/').next().filter(|p| !p.is_empty()) {
                zfs.push((p.to_string(), m.target.clone()));
            }
            continue;
        }
        let dev = device_of(sys, &all, m);
        if let Some(d) = &dev {
            add(on(d), &format!("{} is mounted from {d}", m.target));
        }
        for d in multi_device(sys, m, dev) {
            add(
                on(&d),
                &format!("{} is on a {} file system with its device {d} there", m.target, m.fstype),
            );
        }
    }
    if !zfs.is_empty() {
        let pools = crate::load::target::imported_pools(None, sys).unwrap_or_else(|why| {
            // No answer isn't "not there": the pool may be on any of them.
            add(disks.to_vec(), &format!("{} is on ZFS pool {}, and {why}", zfs[0].1, zfs[0].0));
            Vec::new()
        });
        for (pool, at) in &zfs {
            for dev in pools
                .iter()
                .filter(|p| p.name == *pool)
                .flat_map(|p| p.devices.iter())
            {
                add(
                    on(dev),
                    &format!("{at} is on ZFS pool {pool}, which has its vdev {dev} there"),
                );
            }
        }
    }
    if swap {
        for s in sys
            .read("/proc/swaps")
            .map(|t| mounts::parse_swaps(&t))
            .unwrap_or_default()
            .iter()
            .filter(|s| s.kind == "partition")
        {
            let d = crate::load::target::resolve_name(sys, &s.file);
            add(on(&d), &format!("swap on {d} is active"));
        }
    }
    let lvm = |b: &BlockDev| {
        b.dm_uuid
            .as_deref()
            .and_then(|u| u.strip_prefix("LVM-"))
            .map(str::to_string)
    };
    if all.iter().any(|b| lvm(b).is_some()) {
        for pv in crate::load::target::host_pvs(sys, &all) {
            let vg = pv.vg_uuid.replace('-', "");
            if vg.is_empty() || !all.iter().any(|b| lvm(b).is_some_and(|u| u.starts_with(&vg))) {
                continue;
            }
            add(
                pv.disks.iter().filter(|d| disks.contains(d)).cloned().collect(),
                &format!(
                    "{} is a PV of volume group {}, which has active LVs",
                    pv.dev, pv.vg
                ),
            );
        }
    }
    out
}

/// The device (kernel name) of mount M among ALL the block devices: by its
/// device number; a btrfs mount's is anonymous (0:N), so by its source.
fn device_of(sys: &Sys, all: &[BlockDev], m: &Mount) -> Option<String> {
    let b = all.iter().find(|b| b.devno == m.devno);
    b.map(|b| b.name.clone()).or_else(|| {
        // bcachefs names every device: /dev/sda2:/dev/sdb2.
        (m.source.starts_with("/dev/") && !(m.fstype == "bcachefs" && m.source.contains(':')))
            .then(|| crate::load::target::resolve_name(sys, &m.source))
    })
}

/// `device_of`, and the others of a filesystem on several (`multi_device`).
pub(crate) fn devices_of(sys: &Sys, all: &[BlockDev], m: &Mount) -> Vec<String> {
    let dev = device_of(sys, all, m);
    let several = multi_device(sys, m, dev.clone());
    if several.is_empty() {
        dev.into_iter().collect()
    } else {
        several
    }
}

/// Every device (kernel name) of mount M when it is a btrfs or a bcachefs,
/// which may have more than one: DEV, the one the mount is known by, those
/// a bcachefs source names (/dev/sda2:/dev/sdb2), and the others sysfs
/// lists (`fs_members`).  Nothing for any other file system.
fn multi_device(sys: &Sys, m: &Mount, dev: Option<String>) -> Vec<String> {
    if !matches!(m.fstype.as_str(), "btrfs" | "bcachefs") {
        return Vec::new();
    }
    let mut named: Vec<String> = dev
        .into_iter()
        .chain(
            m.source
                .split(':')
                .filter(|p| m.fstype == "bcachefs" && p.starts_with("/dev/"))
                .map(|p| crate::load::target::resolve_name(sys, p)),
        )
        .collect();
    for d in fs_members(sys, &m.fstype, &named) {
        if !named.contains(&d) {
            named.push(d);
        }
    }
    named
}

/// Every device (kernel name) of the mounted btrfs or bcachefs (FSTYPE)
/// that has one of NAMES as a device, as sysfs lists them:
/// /sys/fs/btrfs/FSID/devices/NAME, /sys/fs/bcachefs/UUID/dev-N/block (a
/// link to the device).
pub(crate) fn fs_members(sys: &Sys, fstype: &str, names: &[String]) -> Vec<String> {
    let top = format!("/sys/fs/{fstype}");
    for fs in sys.list(&top) {
        let devs: Vec<String> = if fstype == "btrfs" {
            sys.list(&format!("{top}/{fs}/devices"))
        } else {
            sys.list(&format!("{top}/{fs}"))
                .iter()
                .filter(|d| d.starts_with("dev-"))
                .filter_map(|d| sys.readlink(&format!("{top}/{fs}/{d}/block")))
                .filter_map(|l| l.rsplit('/').next().map(str::to_string))
                .collect()
        };
        if devs.iter().any(|d| names.contains(d)) {
            return devs;
        }
    }
    Vec::new()
}

/// Solus's ESP (docs/design/solus.md, decision 3): clr-boot-manager mounts
/// it at /boot only for as long as an update takes, and the installer
/// leaves it out of fstab.  With clr-boot-manager installed, each of
/// boot.esps says whether fstab mounts it (`in_fstab`), and with nothing
/// mounted at /boot, `boot.cbm_esp_unmounted` names the partition
/// clr-boot-manager would mount, found as it finds it: by
/// `LoaderDevicePartUUID`, then by the partition name ESP, then by the ESP
/// type on the root file system's disk (device null if none is).  dump
/// refuses such a report (refusal): the backup would have none of the
/// kernels, the loader or its entries.
fn cbm_esps(
    mut boot: Value,
    ctx: &Ctx<'_>,
    sys: &Sys,
    packages: &[crate::boot::Package],
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) -> Value {
    if !crate::boot::has_package(packages, crate::boot::CBM) {
        return boot;
    }
    let unmounted = (!ctx.mounts.iter().any(|m| m.target == "/boot")).then(|| {
        let partuuid = boot
            .at(&["efi", "loader_interface", "loader_device_partuuid"])
            .and_then(Value::as_str)
            .map(str::to_string);
        let by_uuid = partuuid.and_then(|u| {
            ctx.resolve(sys, &format!("PARTUUID={u}"))
                .map(|d| (d, format!("LoaderDevicePartUUID ({u})")))
        });
        let by_label = || {
            ctx.resolve(sys, "PARTLABEL=ESP")
                .map(|d| (d, "its partition name, ESP".to_string()))
        };
        let by_type = || {
            let root = ctx.mounts.iter().rev().find(|m| m.target == "/")?;
            let disk = ctx.by_devno(&root.devno)?.b.parent.clone()?;
            let d = ctx.devs.iter().find(|d| {
                d.b.parent.as_deref() == Some(disk.as_str()) && ctx.is_esp_partition(d)
            })?;
            Some((
                d.b.name.clone(),
                format!("the ESP type, on the root file system's disk {disk}"),
            ))
        };
        by_uuid.or_else(by_label).or_else(by_type)
    });
    let in_fstab: Vec<bool> = boot
        .get("esps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|e| {
            let (dev, at) = (
                e.get("device").and_then(Value::as_str),
                e.get("mounted_at").and_then(Value::as_str),
            );
            fstab.iter().any(|(f, r)| {
                f.vfstype != "swap"
                    && (dev.is_some() && r.as_deref() == dev || at == Some(f.file.as_str()))
            })
        })
        .collect();
    if let Value::Obj(o) = &mut boot {
        for (k, v) in o.iter_mut() {
            if let (true, Value::Arr(esps)) = (k == "esps", v) {
                for (e, f) in esps.iter_mut().zip(&in_fstab) {
                    if let Value::Obj(eo) = e {
                        eo.push(("in_fstab".into(), Value::Bool(*f)));
                    }
                }
            }
        }
        if let Some(found) = unmounted {
            let (dev, how) = found.map_or((None, None), |(d, h)| (Some(d), Some(h)));
            o.push((
                "cbm_esp_unmounted".into(),
                Obj::new().set("device", dev).set("found_by", how).build(),
            ));
        }
    }
    boot
}

/// Why `bko-holt dump` refuses this report, if it does: Solus's ESP, which
/// nothing has mounted at /boot (`cbm_esps`).
pub fn refusal(v: &Value) -> Option<String> {
    let u = v.at(&["boot", "cbm_esp_unmounted"])?;
    let mount = match u.get("device").and_then(Value::as_str) {
        Some(d) => format!("`mount /dev/{d} /boot`"),
        None => "mount the ESP at /boot".to_string(),
    };
    Some(format!(
        "Solus keeps its ESP out of fstab, and nothing is mounted at /boot: run `clr-boot-manager mount-boot` (or {mount}) and dump again"
    ))
}

/// Why `bko-holt dump`, chrooted into a source the stick opened (SRC),
/// refuses report V, if it does (F6): a dataset of an inactive ZFS boot
/// environment that source open mounted for the backup (the state's
/// `tree_bes`, which the backup holds at each one's path under
/// `crate::zfs_be::BE_DIR`) that V's `storage.backup_sources` doesn't list
/// at that very path as a zfs backup source of its own (no `from`, fstype
/// zfs, that dataset its device), which is how load finds a BE's mount
/// (`load::zfs_be::find_be_mounts`).  Source open works the places out
/// from the pools it imported, the dump from every imported pool: one
/// imported beside those can change them (`crate::zfs_be::build`'s whole
/// names) on one side only.  A restore would then put the backup's files
/// in the target's /run/bko-be, beside the restored datasets, and give the
/// boot environments back empty.
///
/// The message names each boot environment once (its root dataset, with
/// a count of the datasets under it that are off too), at most
/// `TREE_BES_NAMED` of them and then "and N more", so it stays one line on
/// the stick's screen.  What it blames: the dump's ZFS tools when they
/// failed (`storage.zfs.tools.error`), else the pools imported beside the
/// opener's, else nothing it can see (a bug to report).
pub fn tree_bes_refusal(src: &crate::sys::SourceChroot, v: &Value) -> Option<String> {
    // At most this many boot environments named, and the list of them cut
    // short past about this many characters (one is always named).
    const TREE_BES_NAMED: usize = 3;
    const TREE_BES_CHARS: usize = 280;
    const POOLS_NAMED: usize = 4;
    // A backup source's dataset, where it is a zfs mount of its own: no
    // `from`, fstype zfs; its device is the dataset (what
    // load::zfs_be::find_be_mounts reads).
    fn zfs_at(b: &Value) -> Option<&str> {
        (b.get("from").is_none_or(Value::is_null)
            && b.at(&["mount", "fstype"]).and_then(Value::as_str) == Some("zfs"))
        .then(|| b.at(&["mount", "device"]).and_then(Value::as_str))
        .flatten()
    }
    // NAMES joined, the first MAX of them, then "and N more".
    fn capped(names: &[String], max: usize) -> String {
        let mut s = names.iter().take(max).cloned().collect::<Vec<_>>().join(", ");
        if names.len() > max {
            s.push_str(&format!(" and {} more", names.len() - max));
        }
        s
    }
    let sources = v
        .at(&["storage", "backup_sources"])
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let off: Vec<&crate::sys::TreeBe> = src
        .tree_bes
        .iter()
        .filter(|t| {
            !sources
                .iter()
                .any(|b| b.get_str("path") == Some(t.path.as_str()) && zfs_at(b) == Some(t.dataset.as_str()))
        })
        .collect();
    if off.is_empty() {
        return None;
    }
    let under = |t: &crate::sys::TreeBe, r: &crate::sys::TreeBe| {
        t.dataset.strip_prefix(r.dataset.as_str()).is_some_and(|x| x.starts_with('/'))
    };
    // The roots among them: no other one off is above it.
    let named: Vec<String> = off
        .iter()
        .filter(|t| !off.iter().any(|r| under(t, r)))
        .map(|t| {
            let listed = sources
                .iter()
                .find(|b| zfs_at(b) == Some(t.dataset.as_str()))
                .and_then(|b| b.get_str("path"))
                .map_or_else(|| "no backup source".to_string(), |p| format!("at {p}"));
            let kids = match off.iter().filter(|k| under(k, t)).count() {
                0 => String::new(),
                1 => ", and 1 dataset under it".to_string(),
                n => format!(", and {n} datasets under it"),
            };
            format!("{} at {} (the dump: {listed}{kids})", t.dataset, t.path)
        })
        .collect();
    let mut fit = 1;
    while fit < named.len().min(TREE_BES_NAMED)
        && named[..=fit].iter().map(|s| s.len() + 2).sum::<usize>() <= TREE_BES_CHARS
    {
        fit += 1;
    }
    let list = capped(&named, fit);
    let tools = v.at(&["storage", "zfs", "tools"]);
    let why = if let Some(e) = tools.and_then(|t| t.get_str("error")) {
        // One line, and not the whole of a long tool's output.
        let e: String = e.split_whitespace().collect::<Vec<_>>().join(" ");
        let e = if e.chars().count() > 120 {
            format!("{}...", e.chars().take(120).collect::<String>())
        } else {
            e
        };
        format!("the dump's ZFS tools failed ({e}), so it couldn't list them: back up again once they work")
    } else {
        let alt = src.altroot.trim_end_matches('/');
        let others: Vec<String> = tools
            .and_then(|t| t.get("imported_pools"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| {
                p.at(&["properties", "altroot"])
                    .and_then(Value::as_str)
                    .is_none_or(|a| a.trim_end_matches('/') != alt)
            })
            .filter_map(|p| p.get_str("name").map(str::to_string))
            .collect();
        if others.is_empty() {
            "source open and the dump place them differently, and no other pool is imported to explain it: report this bko-holt bug".to_string()
        } else {
            format!(
                "the dump also counts the pools imported beside them ({}), which changes their places: export those and back up again",
                capped(&others, POOLS_NAMED)
            )
        }
    };
    Some(format!(
        "source open mounted ZFS boot environments for the backup at places this dump doesn't list them at: {list}; a restore would leave their files beside them, not in them; {why}"
    ))
}

/// Every block device, examined, in the kernel's order: less the whole
/// disks not in `only` (--only-disk), their partitions and what sits on
/// them alone, when `only` isn't empty, but with the ZFS volumes of the
/// kept disks' pools and what's on them, save those in `exclude`
/// (--exclude-disk zd0).  ID: the system's os-release's.  `out_pools`:
/// `pools_left_out`'s.
fn devices(
    sys: &Sys,
    id: Option<&str>,
    only: &[String],
    exclude: &[String],
    out_pools: &[String],
) -> Vec<Dev> {
    let mut scanned = blockdev::scan(sys);
    let all = scanned.clone();
    // What sits on left-out disks alone (an md array and its partitions,
    // an opened LUKS container) is theirs: load would find nothing to make
    // it on, and refuse the layout.
    let on_out = |b: &BlockDev, out: &[String]| {
        // DECISION(only-disk-leaves-out-stacks): --only-disk also leaves out the RAID, LUKS and
        // pools that are on left-out disks alone. Alternative: keep them, and load refuses the
        // layout. User, 2026-12-25.
        crate::load::release::bases(&all, &b.name)
            .iter()
            .all(|d| out.contains(d))
    };
    let mut left_out: Vec<String> = Vec::new();
    // A ZFS volume (zdN) is a whole disk too; --only-disk keeps those of the
    // pools with a vdev on a kept disk, and what's on them (Ubuntu's
    // keystore: LUKS on rpool/keystore), once the kept disks' labels say
    // which pools those are (only_disk_zvols).
    let mut zvols: Vec<BlockDev> = Vec::new();
    if !only.is_empty() {
        left_out = scanned
            .iter()
            .filter(|b| is_whole_disk(b) && !only.contains(&b.name))
            .map(|b| b.name.clone())
            .collect();
        let (kept, out): (Vec<BlockDev>, Vec<BlockDev>) = scanned.into_iter().partition(|b| {
            !left_out.contains(&b.name) && !b.parent.as_ref().is_some_and(|p| left_out.contains(p))
        });
        // (On a ZFS volume: below, once those kept are known.)
        let disks: Vec<String> = out
            .iter()
            .filter(|b| b.parent.is_none() && zvol_pool(b).is_none())
            .map(|b| b.name.clone())
            .collect();
        scanned = kept.into_iter().filter(|b| !on_out(b, &disks)).collect();
        zvols = out
            .into_iter()
            .filter(|b| zvol_pool(b).is_some() || b.parent.is_some())
            .collect();
    }
    let mut devs: Vec<Dev> = scanned.into_iter().map(|b| examine(sys, b)).collect();
    if !zvols.is_empty() {
        // (A kept disk may have the label of another pool of a left-out
        // one's name: the volumes are the imported pool's.)
        let pools: Vec<String> = devs
            .iter()
            .filter_map(member_pool)
            .filter(|p| !out_pools.contains(p))
            .collect();
        let keep: Vec<String> = zvols
            .iter()
            .filter(|b| {
                b.parent.is_none()
                    && !exclude.contains(&b.name)
                    && zvol_pool(b).is_some_and(|p| pools.contains(&p))
            })
            .map(|b| b.name.clone())
            .collect();
        let order: Vec<String> = blockdev::scan(sys).into_iter().map(|b| b.name).collect();
        devs.extend(
            zvols
                .into_iter()
                .filter(|b| {
                    keep.contains(&b.name) || b.parent.as_ref().is_some_and(|p| keep.contains(p))
                })
                .map(|b| examine(sys, b)),
        );
        // In the kernel's order, as without --only-disk.
        devs.sort_by_key(|d| {
            order
                .iter()
                .position(|n| *n == d.b.name)
                .unwrap_or(usize::MAX)
        });
        left_out.retain(|n| !keep.contains(n));
        devs.retain(|d| !on_out(&d.b, &left_out));
    }
    let own_tree = crate::load::unbacked::own_tree_id(id);
    crate::wholedisk::settle(sys, &mut devs, own_tree);
    devs
}

/// The imported pools with every vdev that is there on disks `only`
/// (--only-disk) leaves out: left out with them, their datasets and mounts
/// too.  One on a ZFS volume stays, as its pool may be kept.
fn pools_left_out(sys: &Sys, only: &[String]) -> Vec<String> {
    if only.is_empty() {
        return Vec::new();
    }
    let all = blockdev::scan(sys);
    let out = |b: &BlockDev| is_whole_disk(b) && !only.contains(&b.name) && zvol_pool(b).is_none();
    // (None where zpool gives no answer: `zfs_json` says that.)
    crate::load::target::imported_pools(None, sys)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            let on: Vec<String> = p
                .devices
                .iter()
                .flat_map(|d| crate::load::release::bases(&all, d))
                .collect();
            let mut disks = all.iter().filter(|b| on.contains(&b.name)).peekable();
            disks.peek().is_some() && disks.all(out)
        })
        .map(|p| p.name)
        .collect()
}

/// The end of `warn_left_out`'s warning.
const ON_LEFT_OUT: &str = " on disks left out: not in the backup";

/// Whether TEXT is the dump's warning of the mounts on disks that
/// --only-disk or --exclude-disk left out.  bko-backup asks, which says each
/// of those itself, with its disk.
pub fn warns_of_disks_left_out(text: &str) -> bool {
    text.ends_with(ON_LEFT_OUT)
}

/// Where those of SOURCES are mounted (MOUNTS) that are on whole disks not in
/// `only` alone, or of the pools OUT_POOLS (`pools_left_out`): the dump says
/// it, as else nothing would before the restore.
fn on_left_out(
    sys: &Sys,
    only: &[String],
    out_pools: &[String],
    sources: &[BackupSource],
    mounts: &[Mount],
) -> Vec<String> {
    if only.is_empty() {
        return Vec::new();
    }
    let all = blockdev::scan(sys);
    let out = |b: &BlockDev| is_whole_disk(b) && !only.contains(&b.name) && zvol_pool(b).is_none();
    let on = |s: &BackupSource| {
        if s.fstype == "zfs" {
            return crate::other::freebsd::in_pools(&s.source, out_pools);
        }
        let m = mounts.iter().rev().find(|m| m.target == s.path);
        let by_devno = m.and_then(|m| all.iter().find(|b| b.devno == m.devno));
        // (A btrfs has a device number of its own.)
        let Some(dev) = by_devno.or_else(|| {
            let real = std::fs::canonicalize(sys.p(&s.source)).ok();
            let name = real.as_deref().and_then(|p| p.file_name()?.to_str());
            let name = name.or_else(|| s.source.strip_prefix("/dev/"))?;
            let mapper = s.source.strip_prefix("/dev/mapper/");
            all.iter()
                .find(|b| b.name == name)
                .or_else(|| all.iter().find(|b| mapper.is_some() && b.dm_name.as_deref() == mapper))
        }) else {
            return false;
        };
        // A ZFS volume goes with its pool.
        let bases = crate::load::release::bases(&all, &dev.name);
        let mut disks = all.iter().filter(|b| bases.contains(&b.name)).peekable();
        disks.peek().is_some()
            && disks.all(|b| out(b) || zvol_pool(b).is_some_and(|p| out_pools.contains(&p)))
    };
    let gone = sources.iter().filter(|s| s.device.is_none() && on(s));
    gone.map(|s| s.path.clone()).collect()
}

/// Warns of the mounts AT, which are on disks left out.  (FreeBSD's dump
/// leaves no trace of those disks: BackShot1's own drives.)
fn warn_left_out(sys: &Sys, at: &[String]) {
    if at.is_empty() {
        return;
    }
    let are = if at.len() == 1 { "is" } else { "are" };
    let at: Vec<String> = at.iter().map(|p| zfs::shown(p)).collect();
    sys.warn(format!("{} {are}{ON_LEFT_OUT}", at.join(", ")));
}

/// The report's `storage` of DEVS, as far as it says what load makes of what
/// they hold, for `wholedisk::settle` to ask load: each disk, volume and volume
/// group and each XFS's log, the mounts and fstab; and ZFS's section and
/// btrfs's, for which their tools run, where the KINDS of what they hold have
/// one.  An md array is a disk here, whose members hold one: what load makes of
/// what is on it is no matter of theirs.
pub(crate) fn storage_alone(sys: &Sys, devs: &[Dev], kinds: &[String]) -> Value {
    let mountinfo = sys.read("/proc/self/mountinfo").unwrap_or_default();
    let mounted = mounts::parse_mountinfo(&mountinfo);
    let ctx = Ctx {
        devs,
        mounts: &mounted,
    };
    let of = |m: &&Mount| mounts::is_layout_mount(m);
    let mounted = mounted.iter().filter(of).map(|m| {
        let on = ctx.by_devno(&m.devno).map(|d| d.b.name.clone());
        let on = on.or_else(|| ctx.resolve(sys, &m.source));
        m.to_json(on.as_deref(), None)
    });
    let fstab = sys.read("/etc/fstab").unwrap_or_default();
    let fstab = mounts::parse_fstab(&fstab);
    let fstab = fstab.iter().map(|e| {
        let (on, _) = ctx.resolve_noted(sys, &e.spec, Some(&e.file));
        e.to_json(on.as_deref())
    });
    let whole = |d: &Dev| {
        let mut o = whole_json(&ctx, sys, d, None);
        if d.b.kind == Kind::Dm {
            o.put("dm", dm_json(d));
        }
        let mut v = o.build();
        if d.b.kind == Kind::Md {
            v.put("kind", Kind::Disk.name());
            v.put("slaves", Vec::<Value>::new());
            // (An MBR on one is no table to load.)
            if matches!(d.table, Some(Table::Mbr(_))) {
                v.put("partition_table", Value::Null);
            }
        }
        v
    };
    let all = |kinds: &[Kind]| -> Vec<Value> {
        let of = devs.iter().filter(|d| kinds.contains(&d.b.kind));
        of.map(whole).collect()
    };
    let mut o = Obj::new()
        .set("disks", all(&[Kind::Disk, Kind::Md]))
        .set("dm_devices", all(&[Kind::Dm]))
        .set("lvm", lvm_json(&ctx))
        .set("xfs_external_logs", xfs_external_logs(sys, &ctx))
        .set("mounts", mounted.collect::<Vec<_>>())
        .set("fstab", fstab.collect::<Vec<_>>());
    let any = |kind: &str| kinds.iter().any(|k| k == kind);
    if any("zfs_member") {
        o.put("zfs", zfs_json(sys, &ctx, &[]));
    }
    if any("btrfs") {
        let seeds = built_on_seeds(sys, &ctx);
        o.put("btrfs", btrfs_json(sys, &ctx, &seeds, &[], &[], false));
    }
    o.build()
}

/// A warning for each disk or md array (firmware RAID's too) whose partitions
/// the kernel doesn't show, so that the dump lacks them and a restore makes a
/// table with none; and for a GPT whose primary copy is damaged though they
/// are shown.  Not for one that is used or holds something as a whole (a
/// filesystem or a RAID, LVM or pool member may keep an older table; a
/// multipath map has the partitions of its paths), nor a ZFS volume
/// (`volmode=dev`) or an LV: the kernel shows none of a guest's disk.
/// But for one that holds something in no use (`Dev::beside`), with that:
/// either may be what is wanted, and the dump has neither.  Returns the names
/// of those.
fn warn_unshown(sys: &Sys, ctx: &Ctx<'_>) -> Vec<String> {
    let mut both = Vec::new();
    if !sys.privileged {
        return both;
    }
    for d in ctx
        .devs
        .iter()
        .filter(|d| matches!(d.b.kind, Kind::Disk | Kind::Md) && zvol_pool(&d.b).is_none())
    {
        let name = &d.b.name;
        if ctx.devs.iter().any(|p| p.b.parent.as_ref() == Some(name)) {
            if matches!(&d.table, Some(Table::Gpt { gpt, .. }) if !gpt.primary_ok) {
                sys.warn(format!("{name}: the primary copy of its GPT is damaged and the backup copy is good: the kernel may show none of its partitions at the next boot; repair the table"));
            }
            continue;
        }
        // (No size: a card reader with no card, an array that isn't started.)
        if d.b.size_bytes == 0
            || !d.b.holders.is_empty()
            || !ctx.mounts_of(sys, d).is_empty()
            || blockdev::hidden(|p| sys.read(p), name)
        {
            continue;
        }
        let path = d.b.dev_path();
        let src = sys.open_dev(&path);
        // (What a GPT left of an older FAT is no filesystem.)
        let holds = |t: &str| {
            !d.beside.iter().any(|b| b == t)
                && !src.as_ref().is_some_and(|s| parttable::under_gpt(s, t))
        };
        if d.b.udev.get("ID_FS_TYPE").is_some_and(holds)
            || d.contents.iter().any(|c| holds(&c.kind))
        {
            continue;
        }
        let why = match &src {
            None => Some((parttable::Unshown::Unreadable, 0)),
            Some(src) => parttable::unshown(src, d.ss(), d.b.size_bytes).filter(|_| {
                let on = crate::wholedisk::signatures(src);
                on.iter().all(|c| d.beside.contains(&c.kind))
            }),
        };
        if let Some((why, n)) = why {
            let (what, way) = why.says(n, &[&path]);
            // (`unmakeable`'s, a disk's MBR with none of them: it says so.)
            let made = if d.b.kind == Kind::Disk && matches!(d.table, Some(Table::Mbr(_))) {
                String::new()
            } else {
                format!(", and a restore would make {name} without them")
            };
            let mut too = String::new();
            if !d.beside.is_empty() {
                let on = src.as_ref().map(|s| crate::wholedisk::signatures(s));
                let on = on.unwrap_or_default();
                let of_running = crate::wholedisk::of_running(sys, ctx.devs, d, &on);
                let in_use = "if that is what is wanted, and not the partitions, dump again with it in use (mounted, opened, or its array started)";
                let way = crate::wholedisk::way(sys, ctx.devs, d, &on);
                let then = way.unwrap_or_else(|| in_use.into());
                too = format!(
                    ". {} is on {name} itself too, in use by nothing here, and isn't in this dump either: {}",
                    d.beside.join(" and "),
                    of_running.unwrap_or(then)
                );
                both.push(name.clone());
            }
            sys.warn(format!("{name}: {what}: this dump has none of its partitions, nothing on them is backed up{made}; {way}, and dump again{too}"));
        }
    }
    both
}

/// A warning for each disk or md array that holds something as a whole under
/// a GPT with no partition, an older one's remains most likely: OUT, the
/// report, has that table alone (`examine`).  By udev's name where no probe
/// here knows it (`ReiserFS`), but for a member of firmware RAID, whose GPT is
/// the array's.  What is mounted from such a one is
/// `unrecognised::named`'s to say, and a volume group's PV
/// `unmakeable::lost_pvs`'.  (Not of an md member: its array is in
/// the report and is made again, or `wholedisk` says that it isn't.  Nor of
/// what an array that isn't started holds: started, it explains what is there.
/// Nor of SAID, which `warn_unshown` has: what is in no use beside partitions
/// that aren't shown, but for a pool's, `wholedisk::beside`.)
fn warn_over_gpt(sys: &Sys, ctx: &Ctx<'_>, out: &Value, said: &[String]) {
    let named = crate::load::unrecognised::named(out);
    let pvs = crate::load::unmakeable::disks_of_lost_pvs(out);
    for d in ctx
        .devs
        .iter()
        .filter(|d| matches!(d.b.kind, Kind::Disk | Kind::Md))
    {
        let name = &d.b.name;
        if !matches!(d.table, Some(Table::Gpt { .. }))
            || ctx.devs.iter().any(|p| p.b.parent.as_ref() == Some(name))
            || named.iter().any(|n| n.dev == *name)
            || pvs.contains(name)
            || said.contains(name)
            || crate::wholedisk::unstarted(sys, ctx.devs, d).is_some()
        {
            continue;
        }
        let Some(src) = sys.open_dev(&d.b.dev_path()) else {
            continue;
        };
        let found = crate::wholedisk::signatures(&src);
        let by_udev = probe::only_udevs(d.b.udev.get("ID_FS_TYPE"))
            .filter(|t| found.is_empty() && !t.ends_with("_raid_member"));
        let on: Vec<&str> = found
            .iter()
            .map(|c| c.kind.as_str())
            .filter(|k| *k != "linux_raid_member")
            .chain(by_udev)
            .collect();
        if on.is_empty() {
            continue;
        }
        let pool = crate::wholedisk::in_pool(sys, d, &found);
        let thing = crate::wholedisk::thing(d);
        let at = ctx.mounts_of(sys, d);
        let at: Vec<&str> = at.iter().map(|m| m.target.as_str()).collect();
        let swap = out.at(&["storage", "swaps"]).and_then(Value::as_array);
        let swap = swap.is_some_and(|a| a.iter().any(|e| e.get_str("device") == Some(name)));
        let used = if !at.is_empty() {
            format!("mounted at {}", at.join(", "))
        } else if swap {
            "in use as swap".to_string()
        } else if !d.b.holders.is_empty() {
            format!("in use by {}", d.b.holders.join(", "))
        } else if let Some(c) = &d.hidden {
            let with = " with other devices of its filesystem";
            let several = crate::wholedisk::on_several(c);
            format!("in use{}", if several { with } else { "" })
        } else {
            match pool {
                Ok(Some(pool)) => format!("in use by the ZFS pool {pool}"),
                Err(why) => format!("in use by a ZFS pool perhaps: {why}"),
                Ok(None) => "not mounted".to_string(),
            }
        };
        let (what, way) = if let Some(ty) = by_udev {
            let what = format!("{ty}, which bko-holt doesn't recognise,");
            (what, "; if it holds data, back it up another way".into())
        } else {
            let then = crate::wholedisk::way(sys, ctx.devs, d, &found).unwrap_or_else(|| {
                let clear = crate::load::unmakeable::clear_table(name, thing);
                format!("if that is wanted, {clear}")
            });
            let way = format!(" as it is; {then}, and dump again");
            (on.join(" and "), way)
        };
        sys.warn(format!(
            "{name}: {what} is on the {thing} itself ({used}), over a GPT with no partition here, an older one's remains most likely: this dump has only that table, so a restore can't bring back what is on the {thing}{way}"
        ));
    }
}

/// Each whole disk with something on it that udev has a name for and no probe
/// here knows (`ReiserFS` straight on the disk) gets that name in OUT, the report
/// (`unrecognised`), and a warning where nothing had it in use: no backup has
/// it.  A restore needs no target for such a disk, so it erases none but as
/// another disk's target, which load refuses (`apart::found_whole`).  (What is
/// mounted from one is in the warning of what has no known filesystem, or of
/// what is outside an own tree.  One that reads as a table too, `BitLocker`, is
/// `warn_unbuildable`'s.)
fn warn_unknown_disks(sys: &Sys, ctx: &Ctx<'_>, out: &mut Value) {
    let named = crate::load::unrecognised::named(out);
    let Some(Value::Arr(disks)) = out.at_mut(&["storage", "disks"]) else {
        return;
    };
    for d in disks {
        let name = d.get_str("name").unwrap_or_default().to_string();
        let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
        let it = ctx.devs.iter().find(|x| x.b.name == name);
        let Some(it) = it.filter(|x| x.b.kind == Kind::Disk) else {
            continue;
        };
        let ty = it.b.udev.get("ID_FS_TYPE");
        let ty = ty.filter(|t| *t != "mpath_member" && !crate::load::apart::no_files(t));
        let Some(ty) = ty else {
            continue;
        };
        if set("content") || set("partition_table") || crate::rawpart::unmapped_kind(d) {
            continue;
        }
        d.put("unrecognised", Obj::new().set("type", ty).build());
        if it.b.holders.is_empty()
            && ctx.mounts_of(sys, it).is_empty()
            && !named.iter().any(|n| n.dev == name)
        {
            sys.warn(format!(
                "{name} holds {ty}, which bko-holt doesn't recognise and nothing had mounted: no backup of files has what is on it, and a restore puts nothing of it back; if it holds data, back it up another way"
            ));
        }
    }
}

/// The same of each partition, LV and md array, and of what is in an open LUKS
/// container, on a system whose backup isn't its own tree (load/apart.rs has what
/// is beside one): load refuses to erase it in place by that name
/// (`apart::named`).  Not of a blank one, whose record in udev is an old one.
fn warn_unknown(sys: &Sys, ctx: &Ctx<'_>, out: &mut Value) {
    use crate::load::{apart, layout::Layout, unbacked};
    if crate::covered::tree_of(out).is_some() {
        return;
    }
    let mut named: Vec<String> = Vec::new();
    let mut name = |d: &mut Value| {
        let n = d.get_str("name").unwrap_or_default().to_string();
        let set = |k: &str| d.get(k).is_some_and(|x| !x.is_null());
        let it = ctx.devs.iter().find(|x| x.b.name == n);
        let ty = it.and_then(|x| probe::only_udevs(x.b.udev.get("ID_FS_TYPE")));
        let ty = ty.filter(|t| !apart::no_files(t));
        let (Some(it), Some(ty)) = (it, ty) else {
            return;
        };
        if set("content") || set("partition_table") || apart::is_blank(sys, &it.b.dev_path()) {
            return;
        }
        d.put("unrecognised", Obj::new().set("type", ty).build());
        named.push(n);
    };
    for list in ["disks", "md_arrays", "dm_devices"] {
        let Some(Value::Arr(devs)) = out.at_mut(&["storage", list]) else {
            continue;
        };
        for d in devs {
            if let Some(Value::Arr(parts)) = d.at_mut(&["partitions"]) {
                parts.iter_mut().for_each(&mut name);
            }
            // (`warn_unknown_disks` has a whole one.)
            if list != "disks" {
                name(d);
            }
        }
    }
    let layout = (!named.is_empty()).then(|| Layout::from_json(out.clone()).ok());
    let Some(l) = layout.flatten() else {
        return;
    };
    for n in &named {
        if let Some(ty) = apart::named(&l, n) {
            sys.warn(format!(
                "{} holds {ty}, which bko-holt doesn't recognise and nothing had mounted: no backup of files has what is on it, and {}; if it holds data, back it up another way",
                apart::shown(&l, n),
                unbacked::left(&l, n)
            ));
        }
    }
}

/// A warning for each NTFS and exFAT in OUT, the report, that nothing had mounted, as
/// load refuses to erase it in place (`unbacked::idle_left_empty`).  Not of what
/// `warn_unmounted` has said, beside an own tree.
fn warn_idle_left_empty(sys: &Sys, out: &Value) {
    use crate::load::{apart, layout::Layout, unbacked};
    let lists = ["disks", "md_arrays", "dm_devices"].into_iter();
    let devs = lists.flat_map(|k| out.arr_at(&["storage", k]));
    let devs = devs.flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"])));
    let of = |d: &Value, k: &str| d.str_at(&["content", k]).map(str::to_string);
    let is = |d: &&Value| of(d, "type").is_some_and(|t| unbacked::LEFT_EMPTY.contains(&&*t));
    let all: Vec<&Value> = devs.filter(is).collect();
    let layout = (!all.is_empty()).then(|| Layout::from_json(out.clone()).ok());
    let Some(l) = layout.flatten() else {
        return;
    };
    for d in all {
        let n = d.get_str("name").unwrap_or_default();
        if !unbacked::idle_left_empty(&l, n) || unbacked::extra_unmounted(&l, n).is_some() {
            continue;
        }
        let label = of(d, "label").map(|l| format!(" \"{l}\""));
        sys.warn(format!(
            "{} holds {}{} that nothing had mounted: no backup of files has what is on it, and {}; if it holds data, back it up another way",
            apart::shown(&l, n),
            of(d, "type").unwrap_or_default(),
            label.unwrap_or_default(),
            unbacked::left(&l, n)
        ));
    }
}

/// A warning for the disks that have one WWN: one disk by two paths (and no
/// multipath map over them), a copy, or two that were given one.  Nothing
/// tells these apart for sure, so the dump has them all: a disk left out of
/// a backup is the worst it could do.  Nor does anything here tell which
/// path is unused (an external journal, another mount namespace and a guest
/// don't show), so it never says which to take away.  And one for a disk
/// ONLY (`devices`) leaves out that has the WWN of one it keeps.
fn warn_one_wwn(sys: &Sys, devs: &[Dev], only: &[String]) {
    let mpath = |d: &Dev| {
        d.b.udev.get("ID_FS_TYPE") == Some("mpath_member")
            || d.b.holders.iter().any(|h| {
                let map = devs.iter().find(|x| x.b.name == *h);
                map.and_then(|x| x.b.dm_uuid.as_deref())
                    .is_some_and(|u| u.contains("mpath-"))
            })
    };
    let wwn = |name: &str| blockdev::wwn(|p| sys.read(p), name);
    let mut groups: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for d in devs.iter().filter(|d| d.b.kind == Kind::Disk) {
        let name = d.b.name.as_str();
        if !devs
            .iter()
            .any(|p| (p.b.name == name || p.b.parent.as_deref() == Some(name)) && mpath(p))
        {
            if let Some(w) = wwn(name) {
                groups.entry(w).or_default().push(name);
            }
        }
    }
    if !only.is_empty() {
        for out in sys.list("/sys/block") {
            let twin = wwn(&out).and_then(|w| groups.get(&w));
            if let Some(kept) = twin.filter(|_| !devs.iter().any(|d| d.b.name == out)) {
                sys.warn(format!(
                    "{out}, left out of this dump, has the WWN of {}: if it is that disk by another path, nothing is missing; if it is a copy, what was changed on it isn't in the backup",
                    kept.join(" and ")
                ));
            }
        }
    }
    for (wwn, names) in groups.iter().filter(|(_, g)| g.len() > 1) {
        let tell = match names[..] {
            [a, b] => format!(
                " (`cmp /dev/{a} /dev/{b}` tells, while neither is in use: a difference means a copy)"
            ),
            _ => String::new(),
        };
        sys.warn(format!(
            "{} have one WWN ({wwn}): they may be one disk by two paths, or one is a copy of the other{tell}. Each is in this dump, and a restore asks for a target for each; if they are one disk, shut the machine down, disconnect one path and dump again",
            names.join(" and ")
        ));
    }
}

/// openKylin (docs/design/openkylin.md, "bko-holt support", "Mount points
/// the physical root lacks"): its fstab is the deployment's, and
/// kylin-os-installer makes /data's mount point in the deployment only, so
/// the physical root (PHYS, the root LV at /sysroot), which load mounts
/// fstab's tree on, has none.  The backup SOURCES' paths whose mount point
/// is on the physical root (no other source but / holds it) and that PHYS
/// has no directory at: load makes them to mount on and takes them away
/// after the restore, so the restored root holds what the source's did; a
/// backup's tree (`BackShot1`'s make_tree) makes them likewise for its binds.
fn mount_points_absent(sys: &Sys, phys: &str, sources: &[BackupSource]) -> Vec<String> {
    let paths: Vec<&str> = sources
        .iter()
        .filter(|s| s.fstype != "raw")
        .map(|s| s.path.trim_end_matches('/'))
        .filter(|p| p.starts_with('/'))
        .collect();
    let base = phys.trim_end_matches('/');
    let mut out: Vec<String> = paths
        .iter()
        .filter(|p| !paths.iter().any(|q| q != *p && p.starts_with(&format!("{q}/"))))
        .filter(|p| !sys.is_dir(&format!("{base}{p}")))
        .map(|p| (*p).to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether device NAME sits on ONLY's disks alone (--only-disk's, kernel
/// names; every device when ONLY is empty): a whole disk among them, a
/// partition of one, or a stacked device (dm, md) whose slaves all do.  A
/// slave DEVS doesn't have (a partition of a disk --only-disk left out)
/// doesn't.
fn on_kept_disks(devs: &[Dev], name: &str, only: &[String]) -> bool {
    fn walk(devs: &[Dev], name: &str, only: &[String], depth: usize) -> bool {
        let Some(d) = devs.iter().find(|d| d.b.name == name) else {
            return false;
        };
        if !d.b.slaves.is_empty() {
            return depth < 16 && d.b.slaves.iter().all(|s| walk(devs, s, only, depth + 1));
        }
        only.contains(d.b.parent.as_ref().unwrap_or(&d.b.name))
    }
    only.is_empty() || walk(devs, name, only, 0)
}

/// storage.swaps: /proc/swaps, with each swap partition's device.
fn swaps_json(sys: &Sys, ctx: &Ctx<'_>) -> Vec<Value> {
    sys.read("/proc/swaps")
        .map(|t| mounts::parse_swaps(&t))
        .unwrap_or_default()
        .iter()
        .map(|s| {
            Obj::new()
                .set("file", s.file.as_str())
                .set("type", s.kind.as_str())
                .set("size_bytes", s.size_kib * 1024)
                .set("used_bytes", s.used_kib * 1024)
                .set("priority", s.priority)
                .set(
                    "device",
                    if s.kind == "partition" {
                        ctx.resolve(sys, &s.file)
                    } else {
                        None
                    },
                )
                .build()
        })
        .collect()
}

/// The mount table, after the ESP's automount is triggered: gpt-auto
/// mounts the ESP at /boot (KDE Linux) or /efi (GNOME OS) through an
/// automount with an idle timeout, and once it expires mountinfo shows only
/// the autofs, which is pseudo, so the dump would have no ESP and a backup
/// none of its files (docs/design/kde-linux.md, "dump").  Listing the
/// directory mounts it again; a mount point still only autofs after that is
/// warned about.  Only while some ESP or XBOOTLDR partition is present and
/// mounted nowhere: an automount whose device is absent (an fstab
/// `x-systemd.automount` line for a disk not plugged in) would block the
/// listing until systemd's device timeout, 90 s by default.
///
/// Likewise an fstab `x-systemd.automount` line whose device is here and
/// mounted nowhere (a data filesystem, idle at dump time: audit
/// r2bugreport-5): listed, so that it is mounted and backed up as the
/// running system uses it; one that stays only autofs is warned about.  A
/// spec that names no device here (a network share, a disk not plugged
/// in) is never listed.
fn trigger_automounts(sys: &Sys, devs: &[Dev]) -> Vec<Mount> {
    let read = || {
        sys.read("/proc/self/mountinfo")
            .map(|t| mounts::parse_mountinfo(&t))
            .unwrap_or_default()
    };
    let first = read();
    let probe = Ctx {
        devs,
        mounts: &first,
    };
    let unmounted = |d: &Dev| !first.iter().any(|m| m.devno == d.b.devno);
    let unmounted_boot_part = devs
        .iter()
        .any(|d| (probe.is_esp_partition(d) || probe.is_xbootldr_partition(d)) && unmounted(d));
    // (SteamOS's /esp too, crate::steamos.)
    let mut waiting: Vec<String> = if unmounted_boot_part {
        crate::sysupdate::checks::AUTOMOUNT_POINTS
            .into_iter()
            .chain(crate::steamos::AUTOMOUNTS)
            .filter(|at| mounts::only_autofs(&first, at))
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    // fstab's automounts of a device here that nothing mounts: (point, spec, device).
    let fstab = sys
        .read("/etc/fstab")
        .map(|t| mounts::parse_fstab(&t))
        .unwrap_or_default();
    let local: Vec<(String, String, String)> = fstab
        .iter()
        .filter_map(|e| {
            let at = e.waiting_at(&first)?;
            let name = probe.resolve(sys, &e.spec)?;
            let d = devs.iter().find(|d| d.b.name == name)?;
            unmounted(d).then(|| (at.to_string(), e.spec.clone(), name))
        })
        .collect();
    for (at, ..) in &local {
        if !waiting.contains(at) {
            waiting.push(at.clone());
        }
    }
    if waiting.is_empty() {
        return first;
    }
    for at in &waiting {
        let _ = sys.list(at);
    }
    let again = read();
    for at in waiting
        .iter()
        .filter(|at| mounts::only_autofs(&again, at))
    {
        match local.iter().find(|(x, ..)| x == at) {
            Some((_, spec, dev)) => sys.warn(format!(
                "{at} is an automount of {spec} ({dev}) that listing it didn't mount: this dump has none of its files, and a restore would make it anew, empty; mount it (ls {at}/) and dump again"
            )),
            None => sys.warn(format!(
                "{at} is an automount that listing it didn't mount: if the ESP belongs there, this dump has none of its files; mount it (ls {at}/) and dump again"
            )),
        }
    }
    again
}

/// The warning of an ESP that fstab's line E mounts and nothing mounted.
fn no_esp(e: &mounts::FstabEntry) -> String {
    format!(
        "fstab mounts a vfat {} ({}), but nothing is mounted there: this dump has no ESP and a backup would have none of its files; mount {} and dump again",
        e.file, e.spec, e.file
    )
}

/// Each filesystem the dump saw that nothing had mounted and no backup
/// source has (a second system's root, a data partition or array, a
/// `noauto` /boot left unmounted: audit r2stacks-3,
/// docs/design/clonezilla-lessons.md CL1b): no backup of files has what is
/// on it, and a restore makes it anew, empty (load says so too:
/// load/unbacked.rs), or doesn't make it: an md array's partition (load's
/// `md_partitions`), and a whole disk's filesystem under an MBR table with
/// partitions, which load takes for a leftover under that table when no
/// fstab line, mount or backup source names the whole disk (probe-1:
/// load's `leftover_under_table`).  The first of SECTIONS is the disks,
/// the second the md arrays.
/// Not a device something sits on (an md member, a PV,
/// a LUKS container: what is inside it is the one to say), a raw partition
/// (backed up as its image), nor one device of a btrfs mounted by another,
/// or of a bcachefs that MOUNTS has.
/// An fstab vfat /efi or /boot/efi was said already, above, and so was an
/// ESP at /boot, with the kernels on it, unless something else is mounted
/// there or the backup is the system's own tree; any other ESP that nothing
/// mounts is the rule on Proxmox, `TrueNAS` and a mirror's other ESPs, and
/// load's boot stage puts the boot loader back into it.  The LVs among them
/// are given, for a warning of their own (`crate::qubes::warn_unmounted_lvs`),
/// but for those of BESIDE.
/// BESIDE (`beside_own_tree`): a partition or LV of the user's own there is
/// said whatever it holds, NTFS, exFAT or another system's ESP too, and
/// mounting it doesn't get it into the backup.  What load makes nothing of
/// there is load/apart.rs's (`dumped`).  On another disk of such a system
/// mounting it doesn't help either (`apart`); it does for what is on the
/// tree's own disk and isn't BESIDE it, the system's ESP.
/// SEEDS (`built_on_seeds`): a mounted btrfs shows the files on its seeds.
fn warn_unmounted<'a>(
    sys: &Sys,
    sections: &[&'a [Value]],
    sources: &[BackupSource],
    fstab: &[(&mounts::FstabEntry, Option<String>)],
    mounts: &[Mount],
    beside: Option<&crate::load::layout::Layout>,
    seeds: &BTreeMap<String, Vec<btrfs::Seed>>,
) -> Vec<&'a Value> {
    use crate::load::unbacked::{ANOTHER_WAY, FILLED, on_the_trees_disk};
    let st = |v: &Value, path: &[&str]| v.at(path).and_then(Value::as_str).map(str::to_string);
    let own_tree = has_own_tree(sys);
    // Whether `no_esp` is said of an ESP that fstab has at /boot.
    let no_esp_said = !own_tree && !mounts.iter().any(|m| m.target == "/boot");
    let mut lvs: Vec<&Value> = Vec::new();
    let mut all: Vec<&Value> = Vec::new();
    // The partitions of an md array (the second section): load makes none.
    let mut in_md: Vec<&Value> = Vec::new();
    // The whole disks (the first section) with partitions under an MBR
    // table: load takes a filesystem on one for a leftover under that
    // table, unless something names the whole disk (probe-1).
    let mut under_mbr: Vec<&Value> = Vec::new();
    for (i, sec) in sections.iter().enumerate() {
        for x in *sec {
            all.push(x);
            let parts = x
                .get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            if i == 1 {
                in_md.extend(parts.clone());
            }
            if i == 0
                && parts.clone().next().is_some()
                && matches!(
                    st(x, &["partition_table", "type"]).as_deref(),
                    Some("dos" | "mbr")
                )
            {
                under_mbr.push(x);
            }
            all.extend(parts);
        }
    }
    let source_devs: Vec<&str> = sources.iter().filter_map(|s| s.device.as_deref()).collect();
    let mounted = |x: &Value| {
        x.get("mounted_at")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    };
    let name = |x: &Value| st(x, &["name"]).unwrap_or_default();
    // A FAT that is a disk itself, and the partition from sector 0 its own
    // entry makes: one filesystem, said once, as the disk's.
    let fat = |x: &Value| -> Option<Vec<String>> {
        let parts = x.get("partitions").and_then(Value::as_array)?;
        crate::wholedisk::marked_fat(x).then(|| parts.iter().map(name).collect())
    };
    let fat_parts: Vec<String> = all.iter().filter_map(|x| fat(x)).flatten().collect();
    let used_as = |n: &str| {
        let mut of = all.iter().filter(|x| name(x) == n);
        source_devs.contains(&n) || of.any(|x| mounted(x))
    };
    // The filesystems a mounted (or backed-up) device has: a btrfs of
    // several devices is mounted by one of them, and shows the files on the
    // seeds it is built on.
    let mut covered: Vec<String> = all
        .iter()
        .filter(|x| mounted(x) || source_devs.contains(&name(x).as_str()))
        .filter_map(|x| st(x, &["content", "uuid"]))
        .collect();
    let under: Vec<String> = covered
        .iter()
        .filter_map(|u| seeds.get(u))
        .flat_map(|l| l.iter().map(|s| s.uuid.clone()))
        .collect();
    covered.extend(under);
    // (A bcachefs's mount names them all, and is no one device's.)
    let bcachefs: Vec<String> = mounts
        .iter()
        .filter(|m| m.fstype == "bcachefs")
        .flat_map(|m| multi_device(sys, m, None))
        .collect();
    for x in all.iter().copied() {
        let n = name(x);
        let extra = beside.and_then(|l| crate::load::unbacked::extra_unmounted(l, &n));
        let lvm = st(x, &["dm", "target"]).as_deref() == Some("lvm");
        let Some(ty) =
            st(x, &["content", "type"]).filter(|t| extra.is_some() || FILLED.contains(&t.as_str()))
        else {
            continue;
        };
        let held = x
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        let as_part = fat(x).unwrap_or_default();
        if held
            || fat_parts.contains(&n)
            || as_part.iter().any(|p| used_as(p))
            || mounted(x)
            || source_devs.contains(&n.as_str())
            || x.get("raw_partition").is_some()
            || (ty == "btrfs" && st(x, &["content", "uuid"]).is_some_and(|u| covered.contains(&u)))
            || bcachefs.contains(&n)
        {
            continue;
        }
        let line = fstab
            .iter()
            .find(|(_, r)| r.as_ref().is_some_and(|r| *r == n || as_part.contains(r)))
            .map(|(e, _)| (e.file.as_str(), e.options.split(',').collect::<Vec<_>>()));
        let at = line.as_ref().map(|(f, _)| f.trim_end_matches('/'));
        let esp = crate::load::unbacked::is_esp(x);
        if esp && extra.is_none() && at != Some("/boot") {
            continue;
        }
        let automount = |o: &[&str]| o.contains(&"x-systemd.automount");
        if lvm && extra.is_none() && !line.as_ref().is_some_and(|(_, o)| automount(o)) {
            lvs.push(x);
            continue;
        }
        if line
            .as_ref()
            .is_some_and(|(f, o)| said(sys, &ty, esp && no_esp_said, f, o))
        {
            continue;
        }
        let how = match &line {
            Some((f, o)) if o.contains(&"noauto") => format!(" (fstab's line for {f}, noauto)"),
            Some((f, _)) => format!(" (fstab's line for {f})"),
            None => String::new(),
        };
        let label = st(x, &["content", "label"])
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let n = match st(x, &["dm", "dm_name"]) {
            _ if lvm => crate::load::unrecognised::called(x, &n),
            Some(m) if m != n => format!("{n} ({m})"),
            _ => n,
        };
        let anew = if in_md.iter().any(|p| std::ptr::eq(*p, x)) {
            "a restore doesn't make it (bko-holt load makes no partitions inside an md array)"
        } else if let Some((anew, _)) = extra {
            anew
        } else if line.is_none()
            && !crate::wholedisk::marked_fat(x)
            && under_mbr.iter().any(|d| std::ptr::eq(*d, x))
        {
            // Mounted, a backup source or held, it was passed over above.
            "a restore doesn't make it (bko-holt load takes a signature on the whole disk for a leftover under its partition table when nothing mounts the whole disk, and makes its partitions)"
        } else {
            "a restore makes it anew, empty"
        };
        let apart = own_tree && !beside.is_some_and(|l| on_the_trees_disk(l, name(x).as_str()));
        let todo = match extra {
            Some((_, todo)) => todo,
            None if apart => format!("if it holds data, {ANOTHER_WAY}"),
            None => "if it holds data, mount it and dump and back up again, or back it up another way".into(),
        };
        sys.warn(format!(
            "{n} holds {ty}{label} that nothing had mounted{how}: no backup of files has what is on it, and {anew}; {todo}"
        ));
    }
    lvs
}

/// Whether the dump says elsewhere that an unmounted filesystem of type TY,
/// for which fstab has a line (FILE, OPTIONS), isn't in the backup.  ESP: it
/// is one by its partition's type, and at /boot `no_esp` says so.
fn said(sys: &Sys, ty: &str, esp: bool, file: &str, options: &[&str]) -> bool {
    // mount takes `/boot/` for /boot.
    let at = file.trim_end_matches('/');
    // An automount: trigger_automounts listed it, and said so if it stayed
    // unmounted.
    options.contains(&"x-systemd.automount")
        || (ty == "vfat"
            && (matches!(at, "/efi" | "/boot/efi")
                || (at == "/boot" && (esp || crate::boot::is_gentoo(sys)))))
}

/// Whether the backup of this system is its own tree, by its os-release: for
/// `EasyOS` and Puppy the one that the dump makes, as theirs is another's.
pub(crate) fn has_own_tree(sys: &Sys) -> bool {
    let os = crate::easyos::live_os(sys)
        .or_else(|| crate::puppy::live_os(sys))
        .or_else(|| crate::osrel::read(sys));
    crate::load::unbacked::own_tree_id(os.as_ref().and_then(|o| o.get("ID")))
}

/// What a dump has so far of a system whose disk may have partitions of the
/// user's own beside its tree (KDE Linux, Tiny Hat, Ubuntu Core, `SteamOS`;
/// BOOT is its part of `boot`), with its STORAGE, for load to tell those by.
/// None where load doesn't take such a dump.
fn beside_own_tree(
    sys: &Sys,
    os: Option<&OsRelease>,
    boot: Value,
    storage: Obj,
) -> Option<crate::load::layout::Layout> {
    let mut boot = boot;
    let from = Obj::new().set(
        "loader_device_partuuid",
        crate::efi::loader_device_partuuid(sys),
    );
    boot.put("efi", Obj::new().set("loader_interface", from).build());
    let v = Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("os", crate::osrel::to_json(sys, os))
        .set("storage", storage)
        .set("boot", boot)
        .build();
    crate::load::layout::Layout::from_json(v).ok()
}

/// Each stack the dump records that bko-holt load can't make, and so
/// refuses at plan time (audit probe-4, r2stacks-4, probe-5; load's
/// `unsupported` problems `md_external_metadata`, `bcache`, `xfs_realtime`,
/// `xfs_short_last_group`): an md array of firmware RAID (`external:`
/// metadata: Intel IMSM or DDF), a bcache backing or cache device, an XFS
/// with a realtime section, an XFS of one whole allocation group and a
/// last one mkfs.xfs leaves out, refusing the one left (commands.rs
/// `xfs_one_group_left`; one whose log or geometry it won't make is said by
/// load/sizes.rs `warn`).  The
/// files are backed up as usual; it is the restore of the layout that
/// can't be done.  A firmware RAID container is said through its volumes.
/// Also a LUKS2 container whose metadata can't be read (load's
/// `luks_unread`), unless its header is one of KEPT (`storage.luks_headers`)
/// that can be read from its file, which load writes back whole.  One that
/// isn't open load doesn't make at all, and nothing in it is backed up.
/// FSTAB: its lines with the device each resolves to.
fn warn_unbuildable(
    sys: &Sys,
    sections: &[&[Value]],
    kept: &[Value],
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) {
    let st = |v: &Value, path: &[&str]| v.at(path).and_then(Value::as_str).map(str::to_string);
    let mut all: Vec<&Value> = Vec::new();
    // What load doesn't make (load/sizes.rs `unmade`): what a ZFS volume and
    // its partitions hold, which come back empty, and what a raw volume and
    // its partitions do, whose bytes come back as they are.
    let set = |x: &Value, k: &str| x.get(k).is_some_and(|r| !r.is_null());
    let mut unmade: Vec<&Value> = Vec::new();
    for sec in sections {
        for x in *sec {
            let at = all.len();
            all.push(x);
            all.extend(
                x.get("partitions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            );
            if crate::rawpart::unmapped_kind(x) || set(x, "raw_volume") {
                unmade.extend(&all[at..]);
            }
        }
    }
    let metas: Vec<String> = all
        .iter()
        .filter_map(|x| st(x, &["md", "metadata_version"]))
        .collect();
    // What is on a whole disk under an MBR table that nothing uses is a
    // leftover, which load doesn't make (`leftover_under_table`).  A bcache
    // device in use isn't one, whatever load takes it for.
    let unused = |x: &Value| {
        ["holders", "mounted_at"].iter().all(|k| {
            x.get(k)
                .and_then(Value::as_array)
                .is_none_or(|a| a.is_empty())
        }) && !fstab
            .iter()
            .any(|(_, to)| to.is_some() && to.as_deref() == x.get_str("name"))
    };
    let leftover = |x: &Value| {
        x.get("partitions")
            .and_then(Value::as_array)
            .is_some_and(|p| !p.is_empty())
            && matches!(
                st(x, &["partition_table", "type"]).as_deref(),
                Some("dos" | "mbr")
            )
            && unused(x)
    };
    // Nor a raw partition's, bytes too, and what a thin pool's own devices
    // show is a thin LV's.
    let named = |n: &str| all.iter().copied().find(|d| d.get_str("name") == Some(n));
    unmade.extend(all.iter().copied().filter(|x| {
        set(x, "raw_partition") || probe::lvm::thin_pool_own_in(x, &named)
    }));
    let unmade = |x: &Value| unmade.iter().any(|u| std::ptr::eq(*u, x));
    for x in all.iter().copied() {
        let n = st(x, &["name"]).unwrap_or_default();
        if let Some(meta) =
            st(x, &["md", "metadata_version"]).filter(|m| m.starts_with("external:"))
        {
            let container = !meta.starts_with("external:/");
            if container
                && metas
                    .iter()
                    .any(|m| m.starts_with(&format!("external:/{n}/")))
            {
                continue;
            }
            sys.warn_refused(
                format!(
                    "{n} is firmware RAID (md metadata {meta}: Intel Matrix Storage/IMSM or DDF, which the machine's firmware sets up), not a native md array: bko-holt load can't make it, and refuses to restore this layout; the files on it are backed up as usual"
                ),
                None,
            );
        }
        match st(x, &["content", "type"]).as_deref() {
            Some("bcache" | "xfs") if leftover(x) || unmade(x) => {}
            Some("bcache") => sys.warn_refused(
                format!(
                    "{n} is a bcache {} device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, and refuses to restore this layout; the files on it are backed up as usual",
                    st(x, &["content", "role"]).unwrap_or_else(|| "member".into())
                ),
                None,
            ),
            Some("xfs") => {
                let rt = x
                    .at(&["content", "realtime_blocks"])
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if rt > 0 {
                    sys.warn_refused(
                        format!(
                            "{n} holds an XFS with a realtime section ({rt} blocks, on a realtime device of its own): bko-holt load can't make an XFS realtime section, and refuses to restore this filesystem; its files are backed up as usual"
                        ),
                        None,
                    );
                }
                // One whole allocation group and a last one mkfs.xfs
                // leaves out, the one left refused by mkfs.xfs (load's
                // `xfs_short_last_group`); its log external or internal as
                // the dump says.
                let c = x.get("content").unwrap_or(&Value::Null);
                let external = c.get("log_internal").and_then(Value::as_bool) == Some(false);
                if let Some(m) = crate::load::commands::xfs_one_group_left(c, external.then_some("")) {
                    let all = c.get("blocks").and_then(Value::as_u64).unwrap_or(0);
                    let b = c.get("block_size").and_then(Value::as_u64).unwrap_or(0);
                    let why = format!(
                        "{n} holds an XFS of one allocation group of {} ({} blocks) and a last one of {} ({} blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place): mkfs.xfs leaves that group out and refuses the one left, so bko-holt load refuses to restore this filesystem; its files are backed up as usual",
                        human(m.blocks.saturating_mul(b)),
                        m.blocks,
                        human((all - m.blocks).saturating_mul(b)),
                        all - m.blocks
                    );
                    sys.warn_refused(why, None);
                }
            }
            Some("crypto_LUKS") => {
                let Some(e) = st(x, &["content", "json_error"]) else {
                    continue;
                };
                // (Read as load reads it: `luksunread::completed`.)
                let copy = kept
                    .iter()
                    .find(|h| h.str_at(&["device"]) == Some(n.as_str()));
                if copy.is_some_and(|h| {
                    h.get_str("written_to").is_none_or(|p| {
                        let p = sys.p(p).to_string_lossy().into_owned();
                        let uuid = st(x, &["content", "uuid"]);
                        crate::luksheader::read_kept(&p, uuid.as_deref()).is_ok()
                    })
                }) {
                    continue;
                }
                let node = st(x, &["path"]).unwrap_or_else(|| format!("/dev/{n}"));
                let hands_off = crate::lukscopy::hands_off(sys, &node);
                let dev = n;
                let n = crate::load::unrecognised::called(x, &dev);
                let open = x
                    .get("holders")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty());
                if open {
                    // Load takes the option only where it can tell these.
                    let mut storage = Obj::new();
                    for (k, sec) in ["disks", "md_arrays", "dm_devices"].iter().zip(sections) {
                        storage.put(k, sec.to_vec());
                    }
                    let v = Obj::new().set("storage", storage).build();
                    let accept = crate::load::luksunread::geometry(&v, &dev)
                        .is_ok()
                        .then_some("--accept-luks-defaults");
                    // (What is to be done, as warn_bad_copies says it.)
                    let keep = |why: &String| {
                        format!("{why}: keep the container open and don't reboot, and copy its data to another disk before any cryptsetup command on it")
                    };
                    if copy.is_some() {
                        let then = hands_off.as_ref().map_or_else(
                            || "put a good backup of that header back (cryptsetup luksHeaderRestore) or make the container anew, then dump and back up again".to_string(),
                            |(why, _)| keep(why),
                        );
                        sys.warn_refused(format!(
                            "{n}: its LUKS2 header's metadata can't be read ({e}), nor can that of the header file the dump kept, so a restore can't write it back: bko-holt load refuses this layout; {then}; load's --accept-luks-defaults {n} can make it with cryptsetup's defaults only where its data offset and sector size can be worked out from the opened container's; the files mounted from it are backed up as usual"
                        ), accept);
                        continue;
                    }
                    let then = hands_off.as_ref().map_or_else(
                        || format!("check that header (cryptsetup luksDump), then dump (with --keep-luks-header {n} its own header is written back) and back up again"),
                        |(why, _)| keep(why),
                    );
                    sys.warn_refused(format!(
                        "{n}: its LUKS2 header's metadata can't be read ({e}), so what the container was made with (its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards)) isn't in the dump: bko-holt load refuses this layout; {then}; load's --accept-luks-defaults {n} can make it with cryptsetup's defaults only where its data offset and sector size can be worked out from the opened container's; the files mounted from it are backed up as usual"
                    ), accept);
                } else {
                    let then = match hands_off {
                        None => "check that header (cryptsetup luksDump)".to_string(),
                        Some((why, false)) => why,
                        Some((why, true)) => format!("{why}, so it doesn't open without a backup of its header: copy what can still be read of it (the start of {node}) before anything is tried on it"),
                    };
                    sys.warn(format!(
                        "{n}: its LUKS2 header's metadata can't be read ({e}), and the container isn't open: nothing in it is backed up; {then}"
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Each PV whose LVM metadata can't be read, where no other PV gave its
/// volume group (LVM, `storage.lvm`): the group is missing from the dump, so
/// load can't make it, and refuses the layout once something in it was
/// mounted.  One that nothing here has open (a guest's, in an LV) loses what
/// is on it, as a closed LUKS container does.
fn warn_unread_vgs(sys: &Sys, sections: &[&[Value]], lvm: &Value) {
    let devs = sections.iter().copied().flatten().flat_map(|x| {
        std::iter::once(x).chain(
            x.get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
    });
    let vgs = lvm
        .get("volume_groups")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for (d, why) in probe::lvm::unread_pvs(devs, vgs) {
        let n = crate::load::unrecognised::called(d, d.str_at(&["name"]).unwrap_or_default());
        let open = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if open {
            sys.warn_refused(
                format!(
                    "{n}: its LVM metadata can't be read ({why}), so the volume group on it isn't in the dump: bko-holt load can't make that group, and refuses this layout if a filesystem in it was in use; check it (vgs, pvck), then dump and back up again; the files mounted from it are backed up as usual"
                ),
                None,
            );
        } else {
            sys.warn(format!(
                "{n}: its LVM metadata can't be read ({why}), and nothing on it is open here: nothing on it is backed up, and a restore doesn't bring it back; check it (vgs, pvck)"
            ));
        }
    }
}

/// BIOS boot code bko-holt load doesn't write back (audit B5; load's
/// WARNING notes, load/biosboot.rs and load/puppy.rs): a hybrid MBR's
/// extended partition and its logical ones beside the GPT (load writes the
/// MBR's other entries back, but no EBRs), and on a machine that boots by
/// BIOS (UEFI false), an MBR whose code isn't GRUB's starting GRUB in a
/// partition (the dump doesn't keep the MBR's code), or a Puppy (load
/// restores Puppy's UEFI boot only).
/// The files are backed up as usual.
fn warn_boot_code(sys: &Sys, disks: &[Value], uefi: bool, puppy: bool) {
    let st = |v: &Value, path: &[&str]| v.at(path).and_then(Value::as_str).map(str::to_string);
    for d in disks {
        let n = st(d, &["name"]).unwrap_or_default();
        let pm = d.at(&["partition_table", "protective_mbr"]);
        // A hybrid MBR's entries go back with the table, but for an
        // extended one and its logical partitions: load writes no EBRs.
        let chained: Vec<String> = pm
            .and_then(|m| m.get("entries"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| {
                ["logical", "extended"]
                    .iter()
                    .any(|k| e.get(k).and_then(Value::as_bool) == Some(true))
            })
            .filter_map(|e| e.get("type").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        if !chained.is_empty() {
            sys.warn(format!(
                "{n} has a hybrid MBR with an extended partition (beside the GPT, its MBR lists partitions of type {}): bko-holt load writes the MBR's other entries back but not the extended partition and its logical ones, so what reads only the MBR (BIOS-booted Windows, Boot Camp, some boot ROMs) won't find them on a restored disk until they are made again (gdisk's recovery menu: r, then h)",
                chained.join(", ")
            ));
        }
        if uefi {
            continue;
        }
        let kind = st(d, &["boot_code", "kind"]).unwrap_or_else(|| "none".into());
        if matches!(kind.as_str(), "none" | "grub2" | "grub-legacy") {
            continue;
        }
        let in_part = d
            .get("partitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find_map(|p| {
                st(p, &["boot_code"])
                    .filter(|c| c.starts_with("grub"))
                    .map(|_| st(p, &["name"]).unwrap_or_default())
            });
        if let Some(part) = in_part {
            sys.warn(format!(
                "{n}'s MBR holds {}, not GRUB's, which starts the GRUB installed in its partition {part}: the dump doesn't record the MBR's code, so a restore by bko-holt load writes none, and the restored disk won't start by BIOS until boot code is put in its MBR again by hand",
                crate::load::biosboot::mbr_code_words(&kind)
            ));
        }
    }
    if puppy && !uefi {
        sys.warn("Puppy booted by BIOS: bko-holt load restores Puppy's UEFI boot only (FrugalPup's shim and GRUB on the ESP) and writes no BIOS boot code, so a restored disk won't start by BIOS until its BIOS boot loader is installed again by hand");
    }
}

/// The image file a file-backed erofs mount M reads (Linux 6.12's
/// `CONFIG_EROFS_FS_BACKED_BY_FILE`: no block device at all; KDE Linux's
/// /usr), as a path on the running system.  The mount's source is the path
/// given to mount(8), of the mounter's root: an initrd's /sysroot/system/X
/// is the running /system/X.  The path as given is tried first (an ostree
/// system has a real /sysroot), then with /sysroot taken off.  It is only a
/// string, so it counts only when it is absolute, has no `.`, `..` or empty
/// component, no part of it is a symlink, and the file there is a regular
/// one with the erofs magic.
fn erofs_image_file(sys: &Sys, ctx: &Ctx<'_>, m: &Mount) -> Option<String> {
    // Anonymous device numbers (major 0) have no block device.
    if m.fstype != "erofs" || !m.devno.starts_with("0:") || ctx.by_devno(&m.devno).is_some() {
        return None;
    }
    let is_image = |path: &str| {
        let Some(rel) = path.strip_prefix('/') else {
            return false;
        };
        let mut at = String::new();
        for c in rel.split('/') {
            if c.is_empty() || c == "." || c == ".." {
                return false;
            }
            at.push('/');
            at.push_str(c);
            if sys.readlink(&at).is_some() {
                return false;
            }
        }
        sys.is_file(path) && erofs_magic(sys, path)
    };
    [Some(m.source.as_str()), m.source.strip_prefix("/sysroot")]
        .into_iter()
        .flatten()
        .find(|p| is_image(p))
        .map(str::to_string)
}

/// Whether the file at ABS has erofs's superblock magic (at 1024).
fn erofs_magic(sys: &Sys, abs: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut b = [0u8; 4];
    std::fs::File::open(sys.p(abs))
        .and_then(|mut f| {
            f.seek(SeekFrom::Start(1024))?;
            f.read_exact(&mut b)
        })
        .is_ok_and(|()| u32::from_le_bytes(b) == 0xe0f5_e1e2)
}

/// The image file the mount M reads: its loop device's backing file (the
/// kernel's `d_path`, with `" (deleted)"` on one deleted since), or a
/// file-backed erofs mount's own (`erofs_image_file`).
fn image_file(sys: &Sys, ctx: &Ctx<'_>, m: &Mount) -> Option<String> {
    match ctx.by_devno(&m.devno) {
        Some(d) if d.b.kind == Kind::Loop => d.b.loop_backing_file.clone(),
        Some(_) => None,
        None => erofs_image_file(sys, ctx, m),
    }
}

/// The mount that M, the mount of an image file (`image_file`), is a view
/// of, with that file: the deepest of the whole mount table holding it,
/// when it is one of LAYOUT (a filesystem the backup reads).  None for a
/// mount of no image file, an image deleted since `losetup`
/// (`" (deleted)"`: no backup has its bytes), or one on a mount that isn't
/// backed up (a tmpfs such as /dev/shm, which is pseudo): those mounts stay
/// sources of their own.  The path has no symlinks; of several mounts at
/// one target, the later (the one on top) holds it.
fn image_holder<'a>(
    sys: &Sys,
    ctx: &Ctx<'_>,
    m: &Mount,
    layout: &[&'a Mount],
) -> Option<(&'a Mount, String)> {
    let file = image_file(sys, ctx, m)?;
    if file.ends_with(" (deleted)") || !file.starts_with('/') {
        return None;
    }
    let under = |dir: &str| {
        let d = dir.trim_end_matches('/');
        d.is_empty() || file == d || file.starts_with(&format!("{d}/"))
    };
    let deepest = ctx
        .mounts
        .iter()
        .filter(|o| o.id != m.id && o.devno != m.devno && under(&o.target))
        .max_by_key(|o| o.target.trim_end_matches('/').len())?;
    let holder = layout.iter().copied().find(|o| o.id == deepest.id)?;
    Some((holder, file))
}

/// The mounts of MOUNTS that are loop devices whose backing file is on
/// another of them (`image_holder`), with that mount: a filesystem image
/// kept as a file, whose bytes a backup of the filesystem holding it
/// already has.  (An erofs view, KDE Linux's /usr, isn't a layout mount
/// anyway, `erofs_view`.)
fn loop_aliases<'a>(
    sys: &Sys,
    ctx: &Ctx<'_>,
    mounts: &[&'a Mount],
) -> Vec<(&'a Mount, &'a Mount, String)> {
    mounts
        .iter()
        .filter_map(|m| {
            let (holder, file) = image_holder(sys, ctx, m, mounts)?;
            (!std::ptr::eq(holder, *m)).then_some((*m, holder, file))
        })
        .collect()
}

/// Whether the erofs mount M is a read-only view, never a filesystem load
/// makes: the mount of an image file a backed-up filesystem holds, by a loop
/// device or file-backed (KDE Linux's /usr, of /system/kde-linux_V.erofs;
/// docs/design/kde-linux.md), or an erofs on dm-verity (GNOME OS's /usr,
/// whose partitions are taken raw, crate::rawpart).  LAYOUT is the non-erofs layout mounts.  Any other
/// erofs (on a disk partition, or an image on a tmpfs) stays a layout mount,
/// as before erofs views were known, and is warned about.
fn erofs_view(sys: &Sys, ctx: &Ctx<'_>, m: &Mount, layout: &[&Mount]) -> bool {
    m.fstype == "erofs"
        && (image_holder(sys, ctx, m, layout).is_some()
            || ctx
                .by_devno(&m.devno)
                .and_then(|d| d.b.dm_uuid.as_deref())
                .is_some_and(|u| u.starts_with("CRYPT-VERITY-")))
}

/// The mounted ESPs, as (device, mount point): vfat mounts of an ESP
/// partition, or at /boot/efi or /efi.
/// MOUNTINFO without the ESP copies of an opened source (D9): mounted on
/// the stick, outside the tree, at each one's `at` (under a tmpfs of the
/// opener's, E2), which the stick's /run, bound into the tree for the
/// dump, shows; or, from an older opener, in the tree under
/// `crate::boot::TREE_ESP_DIR`.  None of them is a mount of the installed
/// system: `tree_esps` lists them from the state file instead.
/// The same for the inactive ZFS boot environments' datasets (F6): mounted
/// on the stick under one directory of the opener's (each one's `at`, less
/// its path below `crate::zfs_be::BE_DIR`), none of them the installed
/// system's mount.
fn without_tree_esps(sys: &Sys, mountinfo: Vec<Mount>) -> Vec<Mount> {
    let Some(src) = sys
        .source()
        .filter(|s| !s.tree_esps.is_empty() || !s.tree_bes.is_empty())
    else {
        return mountinfo;
    };
    let be_dirs: Vec<String> = src
        .tree_bes
        .iter()
        .filter_map(|b| {
            let rel = b.path.strip_prefix(crate::zfs_be::BE_DIR)?;
            b.at.strip_suffix(rel)
                .filter(|d| d.starts_with('/') && d.len() > 1)
                .map(str::to_string)
        })
        .collect();
    let under_be = |t: &str| {
        be_dirs
            .iter()
            .any(|d| t == d || t.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('/')))
    };
    let dir = format!("{}/", crate::boot::TREE_ESP_DIR);
    let ours: Vec<&str> = src
        .tree_esps
        .iter()
        .filter(|e| !e.at.is_empty())
        .flat_map(|e| [e.at.as_str(), e.at.rsplit_once('/').map_or("", |p| p.0)])
        .filter(|p| !p.is_empty())
        .collect();
    mountinfo
        .into_iter()
        .filter(|m| {
            !m.target.starts_with(&dir) && !ours.contains(&m.target.as_str()) && !under_be(&m.target)
        })
        .collect()
}

/// The ESPs source open mounted in the tree (D9) that are partitions of
/// this dump's disks, of the ESP type, holding vfat.
fn tree_esps(sys: &Sys, ctx: &Ctx<'_>) -> Vec<crate::sys::TreeEsp> {
    let Some(src) = sys.source() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in &src.tree_esps {
        match ctx.dev(&e.dev) {
            Some(d) if ctx.is_esp_partition(d) => out.push(e.clone()),
            _ => sys.warn(format!(
                "source open mounted {} at {} as an ESP the installed system never mounts, but this dump has no ESP partition {}: left out",
                e.dev, e.path, e.dev
            )),
        }
    }
    out
}

/// An ESP of `tree_esps` as a backup source: nothing in the installed
/// system mounts it, so a backup mounts it read-only at its path.
fn tree_esp_source(e: &crate::sys::TreeEsp) -> BackupSource {
    let dev = format!("/dev/{}", e.dev);
    BackupSource {
        path: e.path.clone(),
        from: None,
        device: Some(e.dev.clone()),
        fstype: "vfat".into(),
        source: dev.clone(),
        subvol: None,
        // The options source open read it with (fstab's ESP's, the
        // installed kernel's FAT defaults: D11), read-only; load mounts the
        // restored one with them.
        mount: Some(MountHint {
            device: dev,
            fstype: "vfat".into(),
            options: tree_esp_options(&e.options),
            command: None,
        }),
        note: Some(format!(
            "an ESP the installed system never mounts (a RAID's ESP copy, proxmox-boot-tool's): in the backup's tree at {}, which load mounts it at for the restore and removes after (docs/design/stick-stacks.md, D9)",
            crate::boot::TREE_ESP_DIR
        )),
    }
}

/// The tree ESPs whose devices aren't among LISTED (boot.esps entries
/// proxmox-boot-tool's or `TrueNAS`'s reading made already), by kernel name.
fn tree_esps_unlisted<'a>(
    tree: &'a [crate::sys::TreeEsp],
    listed: &[String],
) -> Vec<&'a crate::sys::TreeEsp> {
    let kname = |d: &str| d.trim_start_matches("/dev/").to_string();
    let listed: Vec<String> = listed.iter().map(|d| kname(d)).collect();
    tree.iter()
        .filter(|e| !listed.contains(&kname(&e.dev)))
        .collect()
}

/// A tree ESP's mount options for its backup source: source open's, with
/// `ro` first and no `rw`.
fn tree_esp_options(opts: &str) -> String {
    let rest: Vec<&str> = opts
        .split(',')
        .filter(|o| !o.is_empty() && *o != "ro" && *o != "rw")
        .collect();
    std::iter::once("ro")
        .chain(rest)
        .collect::<Vec<_>>()
        .join(",")
}

/// In a dump made in a source the stick opened, the ESPs at /efi or /boot
/// that no fstab line mounts: source open mounted each there as systemd's
/// gpt-auto would (D9's `esp_gpt_auto`), and boot.esps marks it
/// `"gpt_auto": true`, so load mounts it there for the restore.  A running
/// dump's are left as they were (load restores their files as before), and
/// so is clr-boot-manager's ESP at /boot (Solus: load mounts it itself).
fn mark_gpt_auto_esps(
    mut boot: Value,
    sys: &Sys,
    packages: &[crate::boot::Package],
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) -> Value {
    if !sys.offline_source() || crate::boot::has_package(packages, crate::boot::CBM) {
        return boot;
    }
    let in_fstab = |at: &str| {
        fstab
            .iter()
            .any(|(e, _)| e.vfstype != "swap" && e.file.trim_end_matches('/') == at)
    };
    if let Some(esps) = boot.get_mut("esps").and_then(Value::as_array_mut) {
        for e in esps.iter_mut() {
            let at = e.get("mounted_at").and_then(Value::as_str).map(str::to_string);
            if let (Some(at), Value::Obj(o)) = (at, e) {
                if matches!(at.as_str(), "/efi" | "/boot") && !in_fstab(&at) {
                    o.push(("gpt_auto".into(), Value::Bool(true)));
                }
            }
        }
    }
    boot
}

fn mounted_esps(ctx: &Ctx<'_>) -> Vec<(String, String)> {
    ctx.mounts
        .iter()
        .filter(|m| m.fstype == "vfat")
        .filter_map(|m| {
            let name = ctx.by_devno(&m.devno).map(|d| d.b.name.clone())?;
            let d = ctx.dev(&name)?;
            (ctx.is_esp_partition(d) || matches!(m.target.as_str(), "/boot/efi" | "/efi"))
                .then(|| (name, m.target.clone()))
        })
        .collect()
}

/// The mounted ESPs in the dump's order (docs/design/stick-stacks.md, D10,
/// the user 2026-12-08), not the mount order the boot happened to take:
/// first the one fstab mounts at /boot/efi, else at /efi, else at /boot
/// (where that is an ESP), then the rest by mount point, then by device.
/// load installs GRUB on the one at /boot/efi and reads `esps[0]` as the
/// ESP elsewhere; two ESPs at /boot/efi and /boot/efi2 (debian13-stack's)
/// came in whichever order systemd mounted them.
pub(crate) fn order_esps(
    mut esps: Vec<(String, String)>,
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) -> Vec<(String, String)> {
    let trim = |p: &str| {
        if p.len() > 1 {
            p.trim_end_matches('/').to_string()
        } else {
            p.to_string()
        }
    };
    let primary = ["/boot/efi", "/efi", "/boot"].into_iter().find_map(|want| {
        fstab
            .iter()
            .filter(|(e, _)| e.vfstype != "swap" && trim(&e.file) == want)
            .find_map(|(_, to)| {
                esps.iter().position(|(dev, at)| {
                    trim(at) == want && to.as_deref().is_none_or(|t| t == dev)
                })
            })
    });
    let first = primary.map(|i| esps.remove(i));
    esps.sort_by(|a, b| {
        crate::sys::natural_cmp(&a.1, &b.1).then_with(|| crate::sys::natural_cmp(&a.0, &b.0))
    });
    first.into_iter().chain(esps).collect()
}

/// The dump's os: os-release's, with the product Proxmox VE's packages,
/// `TrueNAS` (TRUENAS: it was detected) or Qubes name, the later winning.
fn os_json(
    sys: &Sys,
    os: Option<&OsRelease>,
    packages: &[crate::boot::Package],
    truenas: Option<&crate::truenas::TrueNas>,
) -> Value {
    let mut os_json = crate::osrel::to_json(sys, os);
    if let (Some(p), Value::Obj(o)) = (crate::boot::proxmox_product(packages), &mut os_json) {
        o.push(("product".into(), Value::from(p)));
    }
    if let (Some(p), Value::Obj(o)) = (
        truenas.and_then(|_| crate::truenas::product(sys)),
        &mut os_json,
    ) {
        o.retain(|(k, _)| k != "product");
        o.push(("product".into(), Value::from(p)));
    }
    if let (Some(p), Value::Obj(o)) = (
        crate::qubes::product(
            os.and_then(|o| o.get("ID")),
            os.and_then(|o| o.get("VERSION_ID")),
        ),
        &mut os_json,
    ) {
        o.retain(|(k, _)| k != "product");
        o.push(("product".into(), Value::from(p)));
    }
    os_json
}

pub fn build(sys: &Sys, os: Option<&OsRelease>, generated: &str) -> Value {
    build_only(sys, os, generated, &[])
}

/// `build`, leaving out the whole disks not in `only`, their partitions, and
/// the md arrays, device-mapper devices and ZFS pools on them alone;
/// everything else stays.  An empty `only` leaves nothing out.
pub fn build_only(sys: &Sys, os: Option<&OsRelease>, generated: &str, only: &[String]) -> Value {
    build_with(
        sys,
        os,
        generated,
        only,
        &[],
        &crate::luksheader::Options::default(),
    )
    .unwrap_or(Value::Null)
}

/// `build_only`, keeping the LUKS2 headers LUKS asks for (dump's
/// --keep-luks-header and --luks-header-dir: `crate::luksheader`), and
/// leaving out the ZFS volumes in `exclude` (--exclude-disk's, as
/// `choose_disks` gives them) that `only` would keep with their pool.
///
/// # Errors
///
/// A stop signal ended it while inactive LVs were active for it: they are
/// let go, and this says so (`crate::qubes::Activated`).
pub fn build_with(
    sys: &Sys,
    os: Option<&OsRelease>,
    generated: &str,
    only: &[String],
    exclude: &[String],
    luks: &crate::luksheader::Options,
) -> Result<Value, String> {
    if !sys.privileged {
        sys.warn_refused("not running as root: partition tables, superblocks and LVM/ZFS labels were not read; device contents come from udev's database", None);
    }
    // Puppy (crate::puppy): its os-release is made from DISTRO_SPECS
    // whatever the caller read (the merged root's is bdrv's ID=debian).
    let puppy_os = crate::puppy::live_os(sys);
    // EasyOS (crate::easyos): likewise, never easy.sfs's Devuan one.
    let easyos_os = crate::easyos::live_os(sys);
    let os = easyos_os.as_ref().or(puppy_os.as_ref()).or(os);
    // Inactive LVs (stopped guests', those with activation skip), active
    // read-only while the dump reads them (crate::qubes).
    let dom0 = os.and_then(|o| o.get("ID")) == Some(crate::qubes::OS_ID);
    let qubes = crate::qubes::read(sys, os.and_then(|o| o.get("ID")));
    let mut activated = crate::qubes::activate_inactive(sys, only, qubes.as_ref(), dom0);
    activated.go_on()?;
    let out_pools = pools_left_out(sys, only);
    let devs = devices(sys, os.and_then(|o| o.get("ID")), only, exclude, &out_pools);
    let mountinfo = without_tree_esps(sys, trigger_automounts(sys, &devs));
    activated.go_on()?;
    let ctx = Ctx {
        devs: &devs,
        mounts: &mountinfo,
    };
    let unshown = warn_unshown(sys, &ctx);
    warn_one_wwn(sys, &devs, only);

    let section = |kinds: &[Kind],
                   extra: &dyn Fn(&Dev) -> Option<(&'static str, Value)>|
     -> Vec<Value> {
        devs.iter()
            .filter(|d| kinds.contains(&d.b.kind))
            .take_while(|_| sys.stopped().is_none())
            .map(|d| {
                let src = if d.read_ok {
                    sys.open_dev(&d.b.dev_path())
                } else {
                    None
                };
                let mut o = whole_json(&ctx, sys, d, src.as_ref().map(|s| s as &dyn ByteSource));
                if let Some((k, v)) = extra(d) {
                    o.put(k, v);
                }
                o.build()
            })
            .collect()
    };
    let mut disks = section(&[Kind::Disk, Kind::Nbd, Kind::Ram], &|_| None);
    let mut md = section(&[Kind::Md], &|d| Some(("md", md_json(sys, d))));
    let mut dm = section(&[Kind::Dm], &|d| Some(("dm", dm_json(d))));
    {
        let others = dm.clone();
        verity_roles(&mut dm, &[&disks, &md, &others]);
    }
    activated.go_on()?;
    // Thin usage, Qubes's volumes and the raw volumes (crate::qubes).
    let mut lvm = lvm_json(&ctx);
    crate::qubes::thin_usage(sys, &mut lvm, &dm);
    let in_use = crate::qubes::stacked_in_use(sys, &dm, &md);
    let mut raw_sources =
        crate::qubes::raw_volumes(&mut dm, &lvm, qubes.as_ref(), &activated.names(), &in_use);
    let inactive = crate::qubes::inactive_lvs(&lvm, &dm, qubes.as_ref(), dom0);
    crate::qubes::warn_inactive(sys, &inactive, &activated);
    let mount_dev = |m: &Mount| {
        ctx.by_devno(&m.devno)
            .map(|d| d.b.name.clone())
            .or_else(|| ctx.resolve(sys, &m.source))
            .or_else(|| ctx.resolve_hidden(sys, &m.source))
    };
    // Whether another disk is over a partition that the backup of a system of
    // its own tree reads (crate::covered): that system's module refuses it.
    let label = |name: &str| ctx.dev(name).and_then(Dev::fs_label);
    let own_places = crate::covered::OwnPlaces::new(sys, &mountinfo, &mount_dev, &label);
    // ZimaOS (crate::zimaos): its refusals, all made before its raw
    // partitions are marked; None for any other system.
    let zimaos_pre = crate::zimaos::live_pre(
        sys,
        os.and_then(|o| o.get("ID")),
        &disks,
        &mountinfo,
        &own_places,
    );
    // Raw GPT partitions (crate::rawpart, docs/design/gnome-os.md GN3): by
    // the rule the system's detection chooses.
    raw_sources.extend(match os.and_then(|o| o.get("ID")) {
        // ZimaOS: p1-p6 by name, type and fixed PARTUUID, marked (and read
        // for their SHA-256) only when nothing is refused.
        Some(crate::zimaos::OS_ID) => match &zimaos_pre {
            Some(z) if !z.refused() => crate::zimaos::mark(sys, &mut disks, &mountinfo, false),
            _ => Vec::new(),
        },
        id => crate::rawpart::mark(sys, &mut disks, &mountinfo, &crate::rawpart::rule_for(id)),
    });
    let loops = section(&[Kind::Loop], &|d| {
        Some(("backing_file", Value::from(d.b.loop_backing_file.clone())))
    });
    let other = section(&[Kind::Zram, Kind::Rom, Kind::Floppy], &|_| None);
    activated.go_on()?;

    // A raw partition mounted itself (read-only, or it wouldn't be one) is
    // backed up as its image, not as its files: no layout mount.
    let raw_parts: Vec<&str> = disks
        .iter()
        .filter_map(|d| d.get("partitions").and_then(Value::as_array))
        .flatten()
        .filter(|p| p.get("raw_partition").is_some())
        .filter_map(|p| p.get("name").and_then(Value::as_str))
        .collect();
    let of_raw = |m: &Mount| {
        !raw_parts.is_empty() && mount_dev(m).is_some_and(|d| raw_parts.contains(&d.as_str()))
    };
    // erofs is a layout mount unless it is a view (erofs_view).
    let non_erofs: Vec<&Mount> = mountinfo
        .iter()
        .filter(|m| mounts::is_layout_mount(m) && m.fstype != "erofs")
        .collect();
    let layout_mounts: Vec<&Mount> = mountinfo
        .iter()
        .filter(|m| mounts::is_layout_mount(m))
        .filter(|m| !erofs_view(sys, &ctx, m, &non_erofs))
        .filter(|m| !of_raw(m))
        .collect();
    for m in layout_mounts.iter().filter(|m| m.fstype == "erofs") {
        let text = format!(
            "{} is an erofs ({}) that isn't a view of an image file the backup has, nor dm-verity: bko-holt load can't make an erofs; back up its files another way",
            m.target, m.source
        );
        // Load refuses one on a device of the layout; an image's is no part
        // of it.
        if ctx
            .by_devno(&m.devno)
            .is_some_and(|d| !d.b.name.starts_with("loop"))
        {
            sys.warn_refused(text, None);
        } else {
            sys.warn(text);
        }
    }
    if mountinfo.iter().any(mounts::is_pmxcfs) {
        sys.warn("/etc/pve is Proxmox VE's pmxcfs (FUSE), not a file system to back up: its data is /var/lib/pve-cluster/config.db, a file on /, and comes back with /");
    }
    let loop_mounts = loop_aliases(sys, &ctx, &layout_mounts);
    let mounts_json: Vec<Value> = layout_mounts
        .iter()
        .map(|m| {
            let mut v = m.to_json(mount_dev(m).as_deref(), sys.statvfs(&m.target));
            if let (Some(a), Value::Obj(o)) = (mounts::alias_of(m, &layout_mounts), &mut v) {
                o.push(("alias_of".into(), Value::from(a.target.as_str())));
            } else if let (Some((_, holder, file)), Value::Obj(o)) = (
                loop_mounts.iter().find(|(x, ..)| std::ptr::eq(*x, *m)),
                &mut v,
            ) {
                o.push(("alias_of".into(), Value::from(holder.target.as_str())));
                o.push(("backing_file".into(), Value::from(file.as_str())));
            }
            v
        })
        .collect();
    // Nitrux under NX Overlayroot (crate::nitrux): /etc/fstab is
    // overlayroot's rewrite; the installer's, crypttab and dmcrypt are the
    // real root's, at /media/root-ro.
    let real_etc = |p: &str| crate::nitrux::real_path(os, &mountinfo, p);
    let fstab_entries = sys
        .read_or_warn(&real_etc("/etc/fstab"), mounts::FSTAB_SAYS)
        .map(|t| mounts::parse_fstab(&t));
    // Each entry's device, and why where more than one holds its name: the
    // one `resolves_to` and the backup sources both go by.
    let fstab_noted: Vec<(&mounts::FstabEntry, Option<String>, Option<Ambiguous>)> = fstab_entries
        .iter()
        .flatten()
        .map(|e| {
            let (to, why) = ctx.resolve_noted(sys, &e.spec, Some(&e.file));
            let to = to.or_else(|| ctx.resolve_unprobed(&e.spec));
            let to = to.or_else(|| ctx.resolve_hidden(sys, &e.spec));
            (e, to, why)
        })
        .collect();
    let fstab: Value = match &fstab_entries {
        Some(_) => Value::Arr(
            fstab_noted
                .iter()
                .map(|(e, to, why)| with_ambiguous(e.to_json(to.as_deref()), why.as_ref()))
                .collect(),
        ),
        None => Value::Null,
    };
    // An ESP that fstab mounts but that isn't mounted (Gentoo's /efi, after
    // a boot that didn't mount it, or a /boot that is one by its partition's
    // type, the kernels on it, or on Gentoo any vfat /boot,
    // gentoo-systemd's; elsewhere a vfat /boot may be no ESP, as on a BIOS
    // machine): the dump would have no ESP, a backup none of its files, and
    // load nowhere to put the loader.  Said now.
    // (Beside an own tree `warn_unmounted` says such a /boot: that may be
    // another system's, and its files are in no backup, mounted or not.)
    let gentoo = crate::boot::is_gentoo(sys);
    let own_tree = has_own_tree(sys);
    let idle_esp = |d: &Dev| {
        ctx.is_esp_partition(d)
            && d.fs_type().as_deref() == Some("vfat")
            && ctx.mounts_of(sys, d).is_empty()
    };
    for (e, to, _) in &fstab_noted {
        // mount takes `/boot/` for /boot.
        let at = e.file.trim_end_matches('/');
        if (e.vfstype == "vfat"
            && (matches!(at, "/efi" | "/boot/efi") || (gentoo && at == "/boot"))
            || at == "/boot"
                && !own_tree
                && to.as_deref().and_then(|n| ctx.dev(n)).is_some_and(idle_esp))
            && !mountinfo.iter().any(|m| m.target == at)
        {
            sys.warn(no_esp(e));
        }
    }
    // deepin (crate::deepin) is laid out by ostree but isn't booted or
    // backed up as Fedora's atomic desktops are: told first.
    let ostree = !crate::deepin::is_deepin(os) && crate::ostree::detect(sys, &mountinfo);
    let fstab_resolved: Vec<(&mounts::FstabEntry, Option<String>)> = fstab_noted
        .iter()
        .map(|(e, to, _)| (*e, to.clone()))
        .collect();
    // A loop mount of a file on another mount is that file's (loop_aliases).
    let source_mounts: Vec<&Mount> = layout_mounts
        .iter()
        .copied()
        .filter(|m| !loop_mounts.iter().any(|(x, ..)| std::ptr::eq(*x, *m)))
        .collect();
    // Those that another mount hides are none: what is read there isn't
    // theirs (crate::covered).
    let read_mounts: Vec<&Mount> = source_mounts
        .iter()
        .copied()
        .filter(|m| {
            mounts::alias_of(m, &source_mounts).is_none()
                && crate::covered::is_source(&mountinfo, m)
        })
        .collect();
    let mut sources = backup_sources(&read_mounts, &mount_dev, &fstab_resolved, ostree);
    zfs_mounted_twice(&mut sources);
    // ZFS boot environments the running system doesn't mount
    // (crate::zfs_be: ZFSBootMenu's, TrueNAS's): each joins backup_sources
    // with the read-only mount a backup makes for it.  On Linux only.
    activated.go_on()?;
    let mut zfs = crate::other::freebsd::drop_pools(zfs_json(sys, &ctx, &out_pools), &out_pools);
    let with_btrfs = mountinfo.iter().any(|m| m.fstype == "btrfs");
    add_zfs_sizes(sys, &mut zfs, with_btrfs);
    let zfs_tools = zfs.get("tools").cloned().unwrap_or(Value::Null);
    // (From the mounts as the dump has them, where load looks for it.)
    let zfs_root =
        crate::zfs_be::mounted_root(&Obj::new().set("mounts", mounts_json.clone()).build());
    let (bes, be_sources, be_warnings) = crate::zfs_be::dump_sources(
        crate::other::Family::current(),
        &zfs_tools,
        zfs_root.as_deref(),
    );
    for w in crate::zfs_be::bootfs_refusals(&bes) {
        sys.warn_refused(w, None);
    }
    for w in be_warnings {
        sys.warn(w);
    }
    warn_left_out(
        sys,
        &on_left_out(sys, only, &out_pools, &sources, &mountinfo),
    );
    if !out_pools.is_empty() {
        sources.retain(|s| {
            s.fstype != "zfs" || !crate::other::freebsd::in_pools(&s.source, &out_pools)
        });
    }
    not_backed_up(&mut sources, !only.is_empty(), &zfs_tools, &fstab_resolved);
    let be_sources: Vec<BackupSource> = be_sources
        .into_iter()
        .filter(|x| !sources.iter().any(|s| s.path == x.path))
        .collect();
    if !be_sources.is_empty() {
        sources.extend(be_sources);
        sources.sort_by(|a, b| a.path.cmp(&b.path));
    }
    // A bootfs that isn't the booted root and has no source: load makes
    // the booted root the bootfs (audit zfs-1).
    if crate::other::Family::current().is_none() {
        if let Some(w) =
            zfs_root.and_then(|r| crate::zfs_be::bootfs_warning(&zfs_tools, &r, &sources))
        {
            sys.warn(w);
        }
    }
    // The ESPs the installed system never mounts, which source open
    // mounted in the tree (D9): sources with the mount a backup makes.
    let tree_esps = tree_esps(sys, &ctx);
    let tree_sources: Vec<BackupSource> = tree_esps
        .iter()
        .map(tree_esp_source)
        .filter(|x| !sources.iter().any(|s| s.path == x.path))
        .collect();
    if !tree_sources.is_empty() {
        sources.extend(tree_sources);
        sources.sort_by(|a, b| a.path.cmp(&b.path));
    }
    // openKylin's noauto /backup (report/sources.rs `kylin_backup`): with
    // the read-only mount a backup makes for it, as ABRoot's init LV.  Under
    // --only-disk, only a device whose whole disks are all ONLY's
    // (`on_kept_disks`).
    let unmounted_fs = |kname: &str| {
        let d = devs.iter().find(|d| d.b.name == kname)?;
        if !ctx.mounts_of(sys, d).is_empty()
            || d.fs_usage().as_deref() != Some("filesystem")
            || !on_kept_disks(&devs, kname, only)
        {
            return None;
        }
        let ty = d.fs_type().filter(|t| !t.is_empty() && t != "swap")?;
        let node =
            d.b.dm_name
                .as_ref()
                .map_or_else(|| d.b.dev_path(), |n| format!("/dev/mapper/{n}"));
        Some((node, ty))
    };
    if let Some(kb) = kylin_backup(
        os.and_then(|o| o.get("ID")),
        &fstab_resolved,
        &sources,
        &unmounted_fs,
    ) {
        sources.push(kb);
        sources.sort_by(|a, b| a.path.cmp(&b.path));
    }
    // ABRoot (crate::abroot): its filesystems by label, as ABRoot finds
    // them (an LV's pool layers, which can show a thin LV's superblock,
    // left out); its init LV and other root join backup_sources.
    let abroot = crate::abroot::config(sys).map(|cfg| {
        let fss: Vec<crate::abroot::Fs> = devs
            .iter()
            .filter(|d| {
                !d.b.dm_uuid
                    .as_deref()
                    .and_then(|u| u.strip_prefix("LVM-"))
                    .is_some_and(|r| r.len() > 64)
            })
            .filter_map(|d| {
                let label = d.fs_label()?;
                let at: Vec<String> = ctx
                    .mounts_of(sys, d)
                    .iter()
                    .map(|m| m.target.clone())
                    .collect();
                let mounted_at = at.iter().find(|t| *t == "/").or(at.first()).cloned();
                Some(crate::abroot::Fs {
                    dev: d.b.name.clone(),
                    label,
                    uuid: d.fs_uuid(),
                    fstype: d.fs_type(),
                    dm_name: d.b.dm_name.clone(),
                    mounted_at,
                })
            })
            .collect();
        crate::abroot::read(sys, &cfg, &fss)
    });
    if let Some(a) = &abroot {
        for s in sources.iter_mut().filter(|s| s.path == "/") {
            s.note = Some(a.root_note.clone());
        }
        let more: Vec<BackupSource> = a
            .sources
            .iter()
            .filter(|x| !sources.iter().any(|s| s.path == x.path))
            .cloned()
            .collect();
        sources.extend(more);
        sources.sort_by(|a, b| a.path.cmp(&b.path));
        let theirs: Vec<String> = a.sources.iter().filter_map(|x| x.device.clone()).collect();
        crate::qubes::unmark(&mut dm, &mut raw_sources, &theirs);
    }
    crate::qubes::warn_activated(sys, &dm, &activated);
    // SteamOS (crate::steamos): the backup's tree is its eight partitions at
    // post-install's paths, the other slot's three with the read-only mount
    // a backup makes for them; nothing else (an SD card's mount is said).
    let steamos = crate::steamos::read(sys, os.and_then(|o| o.get("ID")), &disks, &own_places);
    if let Some(st) = &steamos {
        for s in sources.iter().filter(|s| {
            s.device.as_ref().is_none_or(|d| !st.devices.contains(d)) && !own_places.hides(&s.path)
        }) {
            sys.warn(format!(
                "SteamOS: {} ({}) is not in the backup tree, which is the eight SteamOS partitions only (docs/design/steamos.md); its files are not backed up",
                s.path,
                s.device.as_deref().unwrap_or(&s.source)
            ));
        }
        sources = st.sources.clone();
    }
    // Ubuntu Core (crate::snapcore): the backup's tree is the gadget's four
    // partitions at snap-bootstrap's mount points, nothing else (not the
    // base snap at `/`, nor its bind mounts); its LUKS2 headers are kept.
    let mut snapcore = (os.and_then(|o| o.get("ID")) == Some(crate::snapcore::OS_ID))
        .then(|| crate::snapcore::read(sys, &disks, &dm, &own_places));
    if let Some(sc) = &snapcore {
        // Every other filesystem on a block device (a data disk, a .mount
        // unit's), as the other own-tree systems say it: not the base and
        // gadget snaps (loop devices), nor the binds of the four's.
        let tree: Vec<&str> = sc
            .sources
            .iter()
            .filter_map(|s| s.device.as_deref())
            .collect();
        let mut said: Vec<&str> = Vec::new();
        for s in &sources {
            let Some(d) = s.device.as_deref() else {
                continue;
            };
            if tree.contains(&d)
                || d.starts_with("loop")
                || said.contains(&d)
                || own_places.hides(&s.path)
            {
                continue;
            }
            said.push(d);
            sys.warn(format!(
                "Ubuntu Core: {} ({d}) is not in the backup tree, which is the gadget's four partitions only (docs/design/ubuntu-core.md); its files are not backed up, and a restore would make it anew, empty",
                s.path
            ));
        }
        sources = sc.sources.clone();
    }
    // Tiny Hat (crate::tinyhat): the backup's tree is its three partitions
    // (TINYHAT, the ESP, THDATA at /persist), nothing under the overlay `/`.
    let tinyhat = crate::tinyhat::live(
        sys,
        &crate::tinyhat::LiveInput {
            os_id: os.and_then(|o| o.get("ID")),
            disks: &disks,
            loops: &loops,
            mounts: &mountinfo,
            sources: &sources,
            own: &own_places,
        },
    );
    if let Some(th) = &tinyhat {
        sources = th.sources.clone();
    }
    // Puppy (crate::puppy): the backup's tree is the frugal install's
    // partition at /initrd/mnt/dev_save and the ESP, never the merged
    // overlay `/` (which mounts.rs leaves out as pseudo anyway).
    let puppy = crate::puppy::live(
        sys,
        &crate::puppy::LiveInput {
            disks: &disks,
            sources: &sources,
            own: &own_places,
        },
    );
    if let Some(p) = &puppy {
        sources = p.sources.clone();
    }
    // ZimaOS (crate::zimaos): the backup's tree is p7 at /mnt/overlay and
    // p8 at /var/lib/casaos_data (not /DATA, its alias), beside the raw
    // partitions; never the squashfs `/`.
    let zimaos = zimaos_pre.map(|z| {
        crate::zimaos::live_with(
            sys,
            z,
            &crate::zimaos::LiveInput {
                os_id: os.and_then(|o| o.get("ID")),
                disks: &disks,
                mounts: &mountinfo,
                sources: &sources,
                own: &own_places,
            },
        )
    });
    if let Some(z) = &zimaos {
        sources.clone_from(&z.sources);
    }
    // EasyOS (crate::easyos): the working partition at /mnt/<dev> and the
    // FAT, never the merged overlay `/`.
    let easyos = crate::easyos::live(
        sys,
        &crate::easyos::LiveInput {
            disks: &disks,
            mounts: &mountinfo,
            sources: &sources,
            own: &own_places,
        },
    );
    if let Some(e) = &easyos {
        sources = e.sources.clone();
    }
    // systemd-sysupdate (crate::sysupdate): its transfers, versions and
    // UKIs; on KDE Linux the backup tree is the btrfs top level and the
    // ESP, replacing the generic sources.
    let mut sysupdate = {
        let parts = crate::sysupdate::partitions(&disks);
        let xbootldr = mountinfo
            .iter()
            .filter(|m| mounts::is_layout_mount(m))
            .find(|m| {
                mount_dev(m).is_some_and(|d| {
                    parts
                        .iter()
                        .any(|p| p.device == d && p.type_guid == parttable::XBOOTLDR)
                })
            })
            .map(|m| m.target.clone());
        let image = |m: &Mount| {
            image_file(sys, &ctx, m).map(|f| f.trim_end_matches(" (deleted)").to_string())
        };
        let arch = crate::arch::machine(sys);
        let started = crate::efi::loader_device_partuuid(sys).and_then(|u| {
            let is_it = |id: &String| id.eq_ignore_ascii_case(&u);
            let mut parts = parts.iter();
            parts.find(|p| p.partuuid.as_ref().is_some_and(is_it))
        });
        let started = started.map(|p| p.device.as_str());
        let esps_now = own_places.own_first(mounted_esps(&ctx), started);
        crate::sysupdate::read(
            sys,
            &crate::sysupdate::Input {
                os,
                arch: &arch,
                mounts: &mountinfo,
                esps: &esps_now,
                xbootldr,
                parts,
                device: &mount_dev,
                own: Some(&own_places),
                image_file: &image,
                entry_selected: crate::efi::loader_entry_selected(sys),
                gnome: crate::sysupdate::gnomeos::Facts {
                    disks: &disks,
                    dm: &dm,
                    loops: &loops,
                },
            },
        )
    };
    if let Some(k) = sysupdate.as_ref().and_then(|d| d.kdelinux.as_ref()) {
        for w in &k.load_refuses {
            sys.warn_refused(w.clone(), None);
        }
        for w in &k.warnings {
            sys.warn(w.clone());
        }
        if let Some(tree) = &k.sources {
            // Every other filesystem: not in v1's tree, said now.
            for s in sources.iter().filter(|s| {
                s.device
                    .as_ref()
                    .is_none_or(|d| !k.tree_devices.contains(d))
                    && !own_places.hides(&s.path)
            }) {
                sys.warn(format!(
                    "KDE Linux: {} ({}) is not in the backup tree, which is the btrfs top level and the ESP only (docs/design/kde-linux.md); its files are not backed up",
                    s.path,
                    s.device.as_deref().unwrap_or(&s.source)
                ));
            }
            sources = tree.clone();
        }
    }
    // GNOME OS (crate::sysupdate::gnomeos): the physical btrfs root, its
    // LUKS2 header kept by default.
    let mut gnomeos = sysupdate.as_mut().and_then(|d| d.gnomeos.take());
    if let Some(g) = &gnomeos {
        for w in &g.warnings {
            sys.warn(w.clone());
        }
        for s in sources.iter_mut().filter(|s| s.path == "/") {
            s.note = Some(crate::sysupdate::gnomeos::ROOT_NOTE.to_string());
        }
    }
    // deepin (crate::deepin): the generic sources, /'s own note, and its
    // deployments.
    let deepin = crate::deepin::read(sys, os, &mut sources, &|name| {
        devs.iter()
            .find(|d| d.b.name == name)
            .and_then(Dev::fs_uuid)
    });
    // Nitrux (crate::nitrux): NX_ROOT read at /media/root-ro as `/`, the
    // binds at /Users and /System left out.
    let nitrux = crate::nitrux::read(sys, os, &mountinfo, &mut sources, &|name| {
        let d = devs.iter().find(|d| d.b.name == name);
        // The LUKS container it's opened from, if it is.
        let under = d
            .filter(|d| d.b.slaves.len() == 1)
            .and_then(|d| devs.iter().find(|u| u.b.name == d.b.slaves[0]))
            .filter(|u| u.fs_type().as_deref() == Some("crypto_LUKS"));
        crate::nitrux::Fs {
            uuid: d.and_then(Dev::fs_uuid),
            label: d.and_then(Dev::fs_label),
            fstype: d.and_then(Dev::fs_type),
            luks: under.and_then(Dev::fs_uuid),
        }
    });
    let want_luks: Vec<String> = snapcore
        .as_ref()
        .map(|sc| sc.luks.clone())
        .unwrap_or_default()
        .into_iter()
        .chain(gnomeos.iter().flat_map(|g| g.luks.clone()))
        .collect();
    activated.go_on()?;
    let luks_headers = crate::luksheader::capture(sys, &[&disks, &md, &dm], &want_luks, luks);
    if deepin.is_some() {
        let kept: Vec<String> = luks_headers
            .iter()
            .filter_map(|h| h.str_at(&["device"]).map(str::to_string))
            .collect();
        let luks2 = crate::luksheader::luks2_names(&[&disks, &md, &dm]);
        crate::deepin::header_note(sys, &luks2, &kept);
    }
    if nitrux.is_some() {
        let kept: Vec<String> = luks_headers
            .iter()
            .filter_map(|h| h.str_at(&["device"]).map(str::to_string))
            .collect();
        let luks2 = crate::luksheader::luks2_names(&[&disks, &md, &dm]);
        crate::nitrux::header_note(sys, &luks2, &kept);
    }
    if let Some(g) = gnomeos.as_mut() {
        g.require_headers(
            sys,
            &luks_headers,
            luks.dir
                .as_deref()
                .unwrap_or(crate::luksheader::DEFAULT_DIR),
        );
    }
    if let (Some(d), Some(g)) = (sysupdate.as_mut(), gnomeos) {
        if let Some(j) = d.json.get_mut("gnomeos") {
            *j = g.json.clone();
        }
        d.gnomeos = Some(g);
    }
    if let Some(sc) = snapcore.as_mut() {
        sc.require_headers(
            sys,
            &luks_headers,
            luks.dir
                .as_deref()
                .unwrap_or(crate::luksheader::DEFAULT_DIR),
        );
    }
    let physical_root = sources
        .iter()
        .find(|s| s.path == "/")
        .and_then(|s| s.from.clone());
    if ostree {
        // The backup tree is fstab's only where every mount matched its entry
        // (docs/design/bazzite.md, "One tree convention"); say where not, now
        // rather than at restore.
        // (A hidden mount matches its entry too: crate::covered says it.)
        let mut matched = backup_sources(&source_mounts, &mount_dev, &fstab_resolved, ostree);
        matched.extend(sources.iter().cloned());
        let unmatched = unmatched_fstab(&matched, &fstab_resolved);
        if !unmatched.is_empty() {
            sys.warn(format!(
                "ostree: no running mount matched these fstab entries by device and subvol=: {}; backup_sources keeps such mounts at their running paths, which is not the tree load restores from fstab",
                unmatched.join(", ")
            ));
        }
        if physical_root.is_none() {
            let why = match &fstab_entries {
                None => "/etc/fstab could not be read",
                Some(f) if !f.iter().any(|e| e.file == "/") => "/etc/fstab has no `/`",
                Some(_) => "no running mount matched fstab's `/`",
            };
            let text = format!(
                "ostree: {why}, so backup_sources has no `/`, storage.physical_root is null and boot.ostree read {}",
                crate::ostree::SYSROOT
            );
            // load/ostree.rs refuses one whose fstab has no `/`.
            if fstab_entries.iter().flatten().any(|e| e.file == "/") {
                sys.warn(text);
            } else {
                sys.warn_refused(format!("{text}: bko-holt load refuses this layout"), None);
            }
        }
    }
    let encrypted = "which encrypted devices the system opens when it starts";
    let crypttab_text = sys.read_or_warn(&real_etc("/etc/crypttab"), encrypted);
    let kdelinux = sysupdate.as_ref().filter(|d| d.kdelinux.is_some());
    let extra = kdelinux.is_some() || tinyhat.is_some() || snapcore.is_some() || steamos.is_some();
    let beside = extra.then(|| {
        let boot = crate::snapcore::add_to_boot(Obj::new().build(), snapcore.as_ref());
        let boot = crate::tinyhat::add_to_boot(boot, tinyhat.as_ref());
        let boot = crate::sysupdate::add_to_boot(boot, kdelinux);
        let boot = crate::steamos::add_to_boot(boot, steamos.as_ref());
        let from: Vec<Value> = sources.iter().map(BackupSource::to_json).collect();
        let lines = fstab_resolved.iter();
        let lines: Vec<Value> = lines.map(|(e, d)| e.to_json(d.as_deref())).collect();
        let tab = mounts::parse_crypttab(crypttab_text.as_deref().unwrap_or_default());
        let tab = tab.iter();
        let tab: Vec<Value> = tab
            .map(|e| e.to_json(ctx.resolve(sys, &e.device).as_deref()))
            .collect();
        let storage = Obj::new()
            .set("disks", disks.clone())
            .set("md_arrays", md.clone())
            .set("dm_devices", dm.clone())
            .set("lvm", lvm.clone())
            .set("mounts", mounts_json.clone())
            .set("fstab", lines)
            .set("crypttab", tab)
            .set("backup_sources", from);
        beside_own_tree(sys, os, boot, storage)
    });
    let beside = beside.flatten();
    // What load makes nothing of beside an own tree, each device with what to
    // say of it.
    let apart = beside.as_ref().map_or_else(Vec::new, |l| {
        let dev = |n: &str| {
            let d = ctx.devs.iter().find(|d| d.b.name == n)?;
            let by_udev = d.b.udev.get("ID_FS_TYPE").map(str::to_string);
            Some((d.b.dev_path(), by_udev))
        };
        let lists = &mut [&mut disks, &mut md, &mut dm];
        crate::load::apart::dumped(sys, l, lists, &dev, &fstab_resolved)
    });
    let seeds = built_on_seeds(sys, &ctx);
    warn_seeds(sys, &ctx, &seeds, &dm, &sources);
    let mut lvs = warn_unmounted(
        sys,
        &[&disks, &md, &dm],
        &sources,
        &fstab_resolved,
        &mountinfo,
        beside.as_ref(),
        &seeds,
    );
    let unopened = crate::qubes::unopened(&dm, &md, &lvm, &zfs, &activated.taken());
    lvs.extend(unopened.into_iter().filter(|d| {
        let n = d.get_str("name");
        !apart.iter().any(|(a, _)| Some(a.as_str()) == n)
    }));
    for (_, w) in &apart {
        sys.warn(w.as_str());
    }
    // (`wholedisk::settle` has said it of any other system.)
    if crate::load::unbacked::own_tree_id(os.and_then(|o| o.get("ID"))) {
        let is_said = |d: &str| apart.iter().any(|(a, _)| a == d);
        crate::wholedisk::warn_unstarted(sys, ctx.devs, is_said);
    }
    crate::qubes::warn_unmounted_lvs(sys, &lvm, &dm, &lvs, only, qubes.as_ref(), dom0);
    warn_unbuildable(sys, &[&disks, &md, &dm], &luks_headers, &fstab_resolved);
    warn_unread_vgs(sys, &[&disks, &md, &dm], &lvm);
    let crypttab: Value = match crypttab_text {
        Some(t) => Value::Arr(
            mounts::parse_crypttab(&t)
                .iter()
                .map(|e| {
                    let (to, why) = ctx.resolve_noted(sys, &e.device, None);
                    let j = e.to_json(to.as_deref());
                    // A key file with a link on its path: where it leads,
                    // read as a chroot at the root would (crate::keylink),
                    // for load to refuse one the restored boot can't read.
                    let j = match crate::keylink::of(sys, &e.key) {
                        Some(l) => l.into_entry(j),
                        None => j,
                    };
                    with_ambiguous(j, why.as_ref())
                })
                .collect(),
        ),
        None => Value::Null,
    };
    // OpenRC's dmcrypt (gentoo-finish.md GF6a): its entries resolved as
    // crypttab's are, each key file's presence (one on remdev='s
    // removable device, or under a key mode dmcrypt refuses, isn't looked
    // for), and what wasn't a plain setting.  Left out when
    // the file has nothing but comments (the package's stock file).
    let dmcrypt: Option<Value> = sys.read_or_warn(&real_etc("/etc/conf.d/dmcrypt"), encrypted).and_then(|t| {
        let (entries, other) = mounts::parse_dmcrypt(&t);
        if entries.is_empty() && other.is_empty() {
            return None;
        }
        let entries: Vec<Value> = entries
            .iter()
            .map(|e| {
                let (to, why) = e
                    .source
                    .as_deref()
                    .map_or((None, None), |d| ctx.resolve_noted(sys, d, None));
                let present = e
                    .key_path_mode()
                    .filter(|(p, _)| {
                        e.key_mode_known() && e.remdev.is_none() && p.starts_with('/')
                    })
                    .map(|(p, _)| sys.is_file(p));
                with_ambiguous(e.to_json(to.as_deref(), present), why.as_ref())
            })
            .collect();
        Some(
            Obj::new()
                .set("entries", entries)
                .set("other_lines", other)
                .build(),
        )
    });
    // Key files that open a LUKS container crypttab gives no key
    // (Calamares's /crypto_keyfile.bin beside a `none`), each tried on a
    // copy of the header and recorded with its key slot (crate::lukskeys);
    // and the slot of the one crypttab, or dmcrypt, gives it.
    {
        // The initramfs's own key files: mkinitcpio's encrypt hook's, and
        // dracut's `install_items` one (an `rd.luks.key=` path: the
        // record must hold it with its slot, load's `untabbed_key` takes
        // it over /crypto_keyfile.bin).
        let keys: Vec<String> = crate::keyboard::encrypt_hook_key(sys)
            .filter(|k| k.get("present").and_then(Value::as_bool) == Some(true))
            .and_then(|k| k.get("file").and_then(Value::as_str).map(str::to_string))
            .into_iter()
            .chain(crate::keyboard::dracut_key_file(sys))
            .collect();
        crate::lukskeys::record(sys, &mut [&mut disks, &mut md, &mut dm], &crypttab, dmcrypt.as_ref().unwrap_or(&Value::Null), &keys);
    }
    let swaps = swaps_json(sys, &ctx);
    {
        // What each uses, but for crypttab's (dmcrypt's) LUKS containers.
        let on = |v: &[Value], key: &str, all: bool| -> Vec<String> {
            v.iter()
                .filter(|e| all || crate::lukscopy::opens_otherwise(e))
                .filter_map(|e| e.get_str(key).map(str::to_string))
                .collect()
        };
        let list = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
        let mounted = mounts_json.iter().filter_map(|m| m.get_str("device").map(str::to_string));
        let in_use: Vec<String> = mounted
            .chain(on(&swaps, "device", true))
            .chain(fstab_resolved.iter().filter_map(|(_, d)| d.clone()))
            .chain(on(&list(Some(&crypttab)), "resolves_to", false))
            .chain(dmcrypt.iter().flat_map(|d| on(&list(d.get("entries")), "resolves_to", false)))
            .collect();
        let in_use: Vec<&str> = in_use.iter().map(String::as_str).collect();
        let mut elsewhere: Vec<(String, String)> =
            list(Some(&crypttab)).iter().filter_map(crate::lukscopy::header_elsewhere).collect();
        for d in &dmcrypt {
            elsewhere.extend(list(d.get("entries")).iter().filter_map(crate::lukscopy::header_elsewhere));
        }
        crate::lukscopy::warn_bad_copies(sys, &[&disks, &md, &dm], &in_use, &elsewhere);
    }
    let mdadm_conf = sys
        .read("/etc/mdadm/mdadm.conf")
        .or_else(|| sys.read("/etc/mdadm.conf"))
        .map(|t| mounts::parse_mdadm_conf(&t));

    activated.go_on()?;
    // Where the list couldn't be read, what stands in for it, and why.
    // These image systems have no package database `package_database`
    // knows, and load remakes no initramfs there: a directory rpm left when
    // it was used as a tool is none, and no word of it.
    let image = snapcore.is_some()
        || puppy.is_some()
        || zimaos.is_some()
        || easyos.is_some()
        || sysupdate
            .as_ref()
            .is_some_and(|d| d.kdelinux.is_some() || d.gnomeos.is_some());
    let (package_db, packages, packages_error) = match crate::boot::package_database(sys) {
        (db, Ok(p)) => {
            crate::boot::warn_empty_package_list(sys, db, &p);
            (db, p, None)
        }
        (_, Err(_)) if image => (None, Vec::new(), None),
        (db, Err(u)) => (db, u.found, Some(u.why)),
    };
    let partuuid_to_dev = |u: &str| ctx.resolve(sys, &format!("PARTUUID={u}"));
    let efi_boot = crate::efi::boot_json(sys, &partuuid_to_dev);
    let esps = order_esps(mounted_esps(&ctx), &fstab_resolved);
    let mbr_codes: Vec<(String, String)> = devs
        .iter()
        .filter_map(|d| {
            d.boot_code
                .as_ref()
                .map(|bc| (d.b.name.clone(), bc.kind.to_string()))
        })
        .collect();
    let boot_disks = {
        let all: Vec<BlockDev> = devs.iter().map(|d| d.b.clone()).collect();
        let mut out: Vec<String> = Vec::new();
        for at in ["/", "/boot"] {
            // The mount on top, where there are more.
            let Some(m) = layout_mounts.iter().rev().find(|m| m.target == at) else {
                continue;
            };
            let on = devices_of(sys, &all, m);
            for disk in on.iter().flat_map(|d| crate::load::release::bases(&all, d)) {
                if !out.contains(&disk) {
                    out.push(disk);
                }
            }
        }
        out
    };
    // How the machine boots: on the running system, how it booted; in a
    // source the stick opened, what its disks say (efi::machine_is_uefi),
    // and a BIOS machine's dump then has no boot entries, the stick's.
    let esp_devs: Vec<String> = esps.iter().map(|(d, _)| d.clone()).collect();
    let uefi = crate::efi::machine_is_uefi(sys, &efi_boot, &mbr_codes, &esp_devs);
    warn_boot_code(sys, &disks, uefi, puppy.is_some());
    // And a UEFI machine's keeps NVRAM's, not what the stick's boot set
    // (efi::offline_boot).
    let efi_boot = if uefi {
        crate::efi::offline_boot(sys, efi_boot)
    } else {
        Value::Null
    };

    let known: Vec<Record> = abroot
        .iter()
        .flat_map(|a| a.btrfs_profiles.iter())
        .chain(steamos.iter().flat_map(|s| s.btrfs_profiles.iter()))
        .cloned()
        .collect();
    activated.go_on()?;
    let btrfs = btrfs_json(
        sys,
        &ctx,
        &seeds,
        &known,
        steamos
            .as_ref()
            .map_or(&[], |s| s.btrfs_top_levels.as_slice()),
        true,
    );
    if let Some(st) = &steamos {
        let unread = |fs: &Value| {
            fs.at(&["top_level", "readonly"]) == Some(&Value::Null)
                && crate::load::steamos::is_rootfs_of(&st.json, fs)
        };
        if btrfs.as_array().into_iter().flatten().any(unread) {
            sys.warn_refused("SteamOS: whether its rootfs is read-only couldn't be read: bko-holt load refuses this dump; dump again", None);
        }
    }
    // transactional-update (crate::transactional): from fstab's / and the
    // btrfs it's on.
    let transactional = crate::transactional::read(sys, &fstab, &btrfs);
    let storage = Obj::new()
        .set("topology", topology(&ctx, sys))
        .set("disks", disks)
        .set("md_arrays", md)
        .set("dm_devices", dm)
        .set("loop_devices", loops)
        .set("other_devices", other)
        .set("lvm", lvm)
        .set("zfs", zfs)
        .set("btrfs", btrfs)
        .set("xfs_external_logs", xfs_external_logs(sys, &ctx))
        .set("mounts", mounts_json)
        .set("physical_root", physical_root.clone())
        .set("backup_sources", {
            let mut all: Vec<Value> = sources.iter().map(BackupSource::to_json).collect();
            // (Ubuntu Core's are in the gadget's order: left as they are
            // where there's no raw volume.)
            if !raw_sources.is_empty() {
                all.extend(raw_sources);
                all.sort_by(|a, b| {
                    a.get("path")
                        .and_then(Value::as_str)
                        .cmp(&b.get("path").and_then(Value::as_str))
                });
            }
            all
        })
        .set("swaps", swaps)
        .set("fstab", fstab)
        .set("crypttab", crypttab)
        .set_some("dmcrypt", dmcrypt)
        .set("mdadm_conf", mdadm_conf)
        // The kernel's sys_tz, which the source's vfat mounts without tz=
        // or time_offset= read and wrote FAT's local-time stamps through:
        // load mounts the restored FAT filesystems with it
        // (load::commands::fat_time_option).
        .set_some("sys_tz_minuteswest", sys.sys_tz_minuteswest())
        .set_some(
            "luks_headers",
            (!luks_headers.is_empty()).then_some(luks_headers),
        )
        .set_some("qubes", qubes);
    let ostree_json = ostree.then(|| {
        let phys = physical_root.as_deref().unwrap_or(crate::ostree::SYSROOT);
        let mut v = crate::ostree::json(sys, phys);
        // openKylin: the mount points the physical root lacks
        // (`mount_points_absent`), which load removes again after the
        // restore.  Only there, so no other dump changes.
        if os.and_then(|o| o.get("ID")) == Some("openkylin") {
            if let Value::Obj(o) = &mut v {
                o.push((
                    "mount_points_absent".into(),
                    Value::Arr(
                        mount_points_absent(sys, phys, &sources)
                            .into_iter()
                            .map(Value::from)
                            .collect(),
                    ),
                ));
            }
        }
        v
    });
    let proxmox =
        crate::boot::proxmox_boot_json(sys, &packages, &|spec: &str| ctx.resolve(sys, spec), &esps);
    // TrueNAS (crate::truenas): its BEs and the ESPs of its boot-pool
    // disks, which nothing mounts, each read as Proxmox's are.
    let truenas = crate::truenas::detect(sys).then(|| {
        let read_esp = |dev: &str| -> Option<Value> {
            if !sys.privileged || dev.is_empty() || !dev.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                return None;
            }
            crate::boot::read_unmounted_esp(
                sys,
                dev,
                dev,
                &format!("{}/esp-{dev}", crate::boot::UNMOUNTED_ESP_MOUNTS),
                "its files",
                |at| crate::boot::esp_inventory(sys, at),
            )
        };
        crate::truenas::read(sys, &zfs_tools, &bes, truenas_esps(&ctx), &read_esp)
    });
    let mut unmounted: Vec<(String, Option<String>, Value)> = truenas
        .iter()
        .flat_map(|t| &t.esps)
        .map(|e| (e.device.clone(), None, e.contents.clone()))
        .collect();
    // D9's ESPs in the tree, each read on a private mount (the tree's
    // copy is under the stick's /run, bound over the tree's for the dump).
    // Those proxmox-boot-tool's or TrueNAS's list already are left to them
    // (boot.esps has each device once).
    let listed: Vec<String> = unmounted
        .iter()
        .map(|(d, _, _)| d.clone())
        .chain(
            proxmox
                .iter()
                .flat_map(|p| &p.esps)
                .filter_map(|e| e.device.clone()),
        )
        .collect();
    for e in tree_esps_unlisted(&tree_esps, &listed) {
        let inv = crate::boot::read_unmounted_esp(
            sys,
            &e.dev,
            &e.dev,
            &format!("{}/esp-{}", crate::boot::UNMOUNTED_ESP_MOUNTS, e.dev),
            "its files",
            |at| crate::boot::esp_inventory(sys, at),
        )
        .unwrap_or(Value::Null);
        unmounted.push((e.dev.clone(), Some(e.path.clone()), inv));
    }
    let xbootldr = mountinfo.iter().any(|m| {
        m.target == "/boot"
            && ctx
                .by_devno(&m.devno)
                .is_some_and(|d| ctx.is_xbootldr_partition(d))
    });
    activated.go_on()?;
    let boot = crate::boot::boot_json(
        sys,
        &packages,
        packages_error.as_deref(),
        &esps,
        efi_boot,
        mbr_codes,
        boot_disks,
        ostree_json,
        transactional.is_some(),
        xbootldr,
        proxmox,
        &unmounted,
        &zfs_tools,
    );
    // Which database boot.packages came from (r2bugreport-4): a dump
    // without it is older than the choice by os-release, and load guards it
    // (load::commands, `foreign_package_list`).
    let mut boot = boot;
    if let Value::Obj(o) = &mut boot {
        let at = o
            .iter()
            .position(|(k, _)| k == "packages")
            .map_or(o.len(), |i| i + 1);
        o.insert(
            at,
            (
                "package_db".into(),
                Value::from(package_db.map(crate::boot::PackageDb::name)),
            ),
        );
    }
    let os_json = os_json(sys, os, &packages, truenas.as_ref());
    let boot = crate::abroot::add_to_boot(boot, abroot.as_ref());
    let boot = crate::steamos::add_to_boot(boot, steamos.as_ref());
    let boot = crate::truenas::add_to_boot(boot, truenas.as_ref());
    let boot = crate::transactional::add_to_boot(boot, transactional);
    let boot = crate::snapcore::add_to_boot(boot, snapcore.as_ref());
    let boot = crate::tinyhat::add_to_boot(boot, tinyhat.as_ref());
    let boot = crate::puppy::add_to_boot(boot, puppy.as_ref());
    let boot = crate::zimaos::add_to_boot(boot, zimaos.as_ref());
    let boot = crate::easyos::add_to_boot(boot, easyos.as_ref());
    let boot = crate::qubes::add_to_boot(boot, crate::qubes::xen_json(sys));
    let boot = crate::sysupdate::add_to_boot(boot, sysupdate.as_ref());
    let boot = crate::deepin::add_to_boot(boot, deepin.as_ref());
    let boot = crate::nitrux::add_to_boot(boot, nitrux.as_ref());
    let boot = cbm_esps(boot, &ctx, sys, &packages, &fstab_resolved);
    let boot = mark_gpt_auto_esps(boot, sys, &packages, &fstab_resolved);
    // The keyboard and the time zone (crate::keyboard, crate::tz; RT10l).
    let storage = Value::from(storage);
    let keyboard = crate::keyboard::json(
        sys,
        &crate::keyboard::Input {
            fam: None,
            generator: boot.str_at(&["initramfs", "generator"]),
            storage: &storage,
        },
    );
    let time = crate::tz::json(sys, None, generated);

    let out = Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set(
            "tool",
            Obj::new()
                .set("name", "bko-holt")
                .set("version", env!("CARGO_PKG_VERSION"))
                .set("features", vec![crate::wholedisk::FEATURE]),
        )
        .set("generated", generated)
        .set("privileged", sys.privileged)
        .set("host", host_json(sys))
        .set("os", os_json)
        .set("firmware", crate::efi::firmware_json_as(sys, uefi))
        .set("storage", storage)
        .set("boot", boot)
        .set("keyboard", keyboard)
        .set("time", time);
    activated.let_go()?; // before the warnings are taken
    let mut out = out.build();
    warn_over_gpt(sys, &ctx, &out, &unshown);
    warn_unknown_disks(sys, &ctx, &mut out);
    warn_unknown(sys, &ctx, &mut out);
    warn_idle_left_empty(sys, &out);
    // Gentoo's grub-install would go to the wrong place without the ESP: load
    // refuses it (commands.rs `boot_stage`, GF1; not its grub2 arm), so that
    // warning is a refusal's.  An ESP copy under TREE_ESP_DIR is none.
    let esps = || {
        out.at(&["boot", "esps"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e, e.get("mounted_at").and_then(Value::as_str)?)))
    };
    let no_grub_esp = out.str_at(&["boot", "loader", "name"]) == Some("grub")
        && out.str_at(&["boot", "grub", "dir"]) != Some("/boot/grub2")
        && !esps().any(|(_, m)| !crate::load::espdir::is_tree_esp_path(m));
    // So too installkernel's bls and uki layouts, when no kernel of theirs
    // was found on any ESP (or, for bls, on /boot), whatever fstab says
    // (load/gentoo_bls.rs).
    let uki = |f: &Value| {
        f.get("path").and_then(Value::as_str).is_some_and(|p| {
            p.to_ascii_lowercase()
                .strip_prefix("efi/linux/")
                .is_some_and(|n| n.ends_with(".efi") && !n.contains('/'))
        })
    };
    let no_kernels = out
        .str_at(&["boot", "initramfs", "installkernel", "layout"])
        .filter(|l| match *l {
            "bls" => out
                .at(&["boot", "gentoo", "bls"])
                .is_none_or(Value::is_null),
            "uki" => !esps()
                .filter_map(|(e, _)| e.at(&["contents", "files"]).and_then(Value::as_array))
                .flatten()
                .any(uki),
            _ => false,
        });
    if uefi
        && os.and_then(|o| o.get("ID")) == Some("gentoo")
        && (no_grub_esp || no_kernels.is_some())
    {
        // (An automount whose mount failed is no mount.)
        let mounted = |e: &mounts::FstabEntry| {
            mountinfo
                .iter()
                .any(|m| m.target == e.file && m.fstype != "autofs")
        };
        let mut lines = fstab_entries.iter().flatten().filter(|e| {
            e.vfstype == "vfat" && matches!(e.file.as_str(), "/efi" | "/boot/efi" | "/boot")
        });
        if let Some(e) = lines.clone().find(|e| !mounted(e)) {
            sys.warn_refused(no_esp(e), None);
        } else if let Some(l) = no_kernels {
            // load keeps UKIs from an ESP alone.
            let or_boot = if l == "bls" {
                " or an XBOOTLDR partition at /boot"
            } else {
                ""
            };
            sys.warn_refused(
                format!(
                    "Gentoo: installkernel's layout={l} keeps the kernels on the ESP{or_boot}, but this dump found none there: bko-holt load refuses this layout; mount the ESP{or_boot} if it isn't mounted, then dump and back up again"
                ),
                None,
            );
        } else if let Some(e) = lines.next() {
            sys.warn_refused(
                format!(
                    "fstab's vfat {} ({}) is mounted, but its partition isn't of the ESP type, so this dump has no ESP: bko-holt load refuses this layout; give that partition the EFI System type, then dump and back up again",
                    e.file, e.spec
                ),
                None,
            );
        }
    }
    for w in crate::load::unrecognised::dump_notes(&out) {
        sys.warn(w);
    }
    crate::load::bootarea::warn(sys, &out);
    crate::load::sizes::warn(sys, &out);
    for w in crate::load::layout::default_unread_warnings(&out)
        .into_iter()
        .chain(crate::load::layout::name_problems(&out))
        .chain(crate::load::rawvol::dump_warnings(&out))
    {
        sys.warn_refused(w, None);
    }
    for w in crate::load::unrecognised::dump_warnings(&out)
        .into_iter()
        .chain(crate::load::steamos::dump_warnings(&out))
        .chain(crate::load::unbacked::dump_warning(&out))
        .chain(crate::load::unbacked::pool_warnings(&out))
    {
        sys.warn_refused(w.0, w.1);
    }
    // A size load refuses the layout for (a virtual device past 64 PiB, a
    // misread): the layout is written all the same.
    if let Some(w) = crate::load::layout::impossible_numbers(&out) {
        sys.warn_refused(format!("{w}; bko-holt load refuses this layout"), None);
    }
    idle_pool_warnings(sys, None, &out);
    crate::covered::warn(sys, &mountinfo, &layout_mounts, &own_places, &mut out);
    for w in crate::covered::part_warnings(&out) {
        sys.warn(w);
    }
    for w in crate::covered::subvolume_warnings(&out) {
        sys.warn(w);
    }
    out.put("warnings", sys.warnings());
    if let Some(r) = sys.restore_refused() {
        out.put("restore_refused", r);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {

    #[test]
    fn zpool_status_text() {
        let t = "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME                     STATE     READ WRITE CKSUM\n\trpool                    ONLINE       0     0     0\n\t  mirror-0               ONLINE       0     0     0\n\t    /dev/vda4            ONLINE       0     0     0\n\t    /dev/vdb4            ONLINE       0     0     0\n\tlogs\t\n\t  /dev/vdc1              ONLINE       0     0     0\n\ncache\n\nerrors: No known data errors\n";
        let v = parse_zpool_status_text(t, "rpool").unwrap();
        let m = v.at(&["vdevs", "rpool", "vdevs", "mirror-0"]).unwrap();
        assert_eq!(m.get("vdev_type").and_then(Value::as_str), Some("mirror"));
        assert_eq!(
            m.at(&["vdevs", "/dev/vdb4", "path"])
                .and_then(Value::as_str),
            Some("/dev/vdb4")
        );
        assert_eq!(
            v.at(&["logs", "/dev/vdc1", "vdev_type"])
                .and_then(Value::as_str),
            Some("disk")
        );
        assert!(v.get("l2cache").is_some_and(Value::is_null));
        let single = "config:\n\n\tNAME        STATE     READ WRITE CKSUM\n\trpool       ONLINE       0     0     0\n\t  /dev/vda3  ONLINE       0     0     0\n";
        let v = parse_zpool_status_text(single, "rpool").unwrap();
        assert_eq!(
            v.at(&["vdevs", "rpool", "vdevs", "/dev/vda3", "path"])
                .and_then(Value::as_str),
            Some("/dev/vda3")
        );
        // A device that isn't there keeps its state: load asks (`vdev_gone`).
        let pulled = "config:\n\n\tNAME  STATE  READ WRITE CKSUM\n\trpool  DEGRADED  0 0 0\n\t  mirror-0  DEGRADED  0 0 0\n\t    /dev/da0p3  ONLINE  0 0 0\n\t    /dev/da1p3  REMOVED  0 0 0\n\nerrors: No known data errors\n";
        let v = parse_zpool_status_text(pulled, "rpool").unwrap();
        let kids = v.at(&["vdevs", "rpool", "vdevs", "mirror-0", "vdevs"]).unwrap();
        let state = |d: &str| kids.get(d).unwrap().get_str("state");
        assert_eq!((state("/dev/da0p3"), state("/dev/da1p3")), (None, Some("REMOVED")));
        assert!(parse_zpool_status_text("no config here", "rpool").is_none());
    }

    use super::*;

    /// F6's review: source open places the inactive BEs by the pools it
    /// imported (rpool, under its altroot), the dump by every imported one.
    /// A pool `tank` imported beside it with a BE `old` makes rpool's `tank`
    /// (/run/bko-be/tank) and tank's `old` (/run/bko-be/tank/old) nest, so
    /// the dump has every BE at its whole name while the backup holds them
    /// at the short places: refused, naming both places and the other pool.
    /// With the same pools on both sides, or no BE mounted, it isn't.
    #[test]
    fn tree_bes_at_places_the_dump_doesnt_list_refused() {
        let ds = |name: &str, mp: &str, mounted: &str| {
            Obj::new()
                .set("name", name)
                .set("type", "filesystem")
                .set("mountpoint", mp)
                .set("canmount", "noauto")
                .set("mounted", mounted)
                .set("properties", Obj::new().build())
                .build()
        };
        let pool = |n: &str, b: &str, alt: &str| {
            Obj::new()
                .set("name", n)
                .set("properties", Obj::new().set("bootfs", b).set("altroot", alt))
                .build()
        };
        let rpool = || {
            vec![
                ds("rpool/ROOT/new", "/", "yes"),
                ds("rpool/ROOT/old", "/", "no"),
                ds("rpool/ROOT/old/var", "/var", "no"),
                ds("rpool/ROOT/tank", "/", "no"),
            ]
        };
        let opener = Obj::new()
            .set("imported_pools", vec![pool("rpool", "rpool/ROOT/new", "/mnt/bko-src")])
            .set("datasets", rpool())
            .build();
        // What source open mounted: every inactive dataset, at its place.
        let tree_bes: Vec<crate::sys::TreeBe> = crate::zfs_be::list(&opener)
            .into_iter()
            .filter(crate::zfs_be::BootEnv::inactive)
            .flat_map(|b| {
                let kids: Vec<(String, String)> = b
                    .children
                    .iter()
                    .filter_map(|c| Some((c.dataset.clone(), c.path.clone()?)))
                    .collect();
                std::iter::once((b.dataset.clone(), b.path.clone())).chain(kids)
            })
            .map(|(dataset, path)| crate::sys::TreeBe {
                at: path.replace("/run/bko-be", "/run/bko-holt/source/be"),
                dataset,
                path,
                options: "ro,zfsutil".into(),
            })
            .collect();
        assert_eq!(
            tree_bes.iter().map(|t| t.path.as_str()).collect::<Vec<_>>(),
            ["/run/bko-be/old", "/run/bko-be/old/var", "/run/bko-be/tank"]
        );
        let src = crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            tree_bes,
            ..Default::default()
        };
        let dump = |tools: Value| {
            let (_, bs, _) = crate::zfs_be::dump_sources(None, &tools, None);
            Obj::new()
                .set(
                    "storage",
                    Obj::new()
                        .set("backup_sources", bs.iter().map(BackupSource::to_json).collect::<Vec<_>>())
                        .set("zfs", Obj::new().set("tools", tools)),
                )
                .build()
        };
        // The same pools: the same places.
        assert_eq!(tree_bes_refusal(&src, &dump(opener.clone())), None);
        // tank beside rpool.
        let mut all = rpool();
        all.push(ds("tank/ROOT/old", "/", "no"));
        let both = Obj::new()
            .set(
                "imported_pools",
                vec![pool("rpool", "rpool/ROOT/new", "/mnt/bko-src"), pool("tank", "-", "-")],
            )
            .set("datasets", all)
            .build();
        let why = tree_bes_refusal(&src, &dump(both.clone())).expect("refused");
        // Each BE once, by its root, with what is under it counted.
        assert!(
            why.contains(": rpool/ROOT/old at /run/bko-be/old (the dump: at /run/bko-be/rpool/ROOT/old, and 1 dataset under it), rpool/ROOT/tank at /run/bko-be/tank (the dump: at /run/bko-be/rpool/ROOT/tank);"),
            "{why}"
        );
        assert!(!why.contains("old/var"), "{why}");
        assert!(
            why.ends_with("; the dump also counts the pools imported beside them (tank), which changes their places: export those and back up again"),
            "{why}"
        );
        // A dump with no backup source for one: named so.
        let mut none = dump(both);
        if let Some(Value::Arr(a)) = none.get_mut("storage").and_then(|s| s.get_mut("backup_sources")) {
            a.clear();
        }
        let why = tree_bes_refusal(&src, &none).expect("refused");
        assert!(why.contains("rpool/ROOT/tank at /run/bko-be/tank (the dump: no backup source)"), "{why}");
        // No other pool to blame: the places differ, and that's a bug.
        let mut alone = dump(opener.clone());
        if let Some(Value::Arr(a)) = alone.get_mut("storage").and_then(|s| s.get_mut("backup_sources")) {
            a.clear();
        }
        let why = tree_bes_refusal(&src, &alone).expect("refused");
        assert!(
            why.ends_with("; source open and the dump place them differently, and no other pool is imported to explain it: report this bko-holt bug"),
            "{why}"
        );
        assert!(!why.contains("export"), "{why}");
        // The dump's ZFS tools failed: that, on one line, not the pools.
        let failed = Obj::new()
            .set(
                "storage",
                Obj::new().set("backup_sources", Vec::<Value>::new()).set(
                    "zfs",
                    Obj::new().set(
                        "tools",
                        Obj::new()
                            .set("error", "`zfs list` failed:\n  cannot open 'rpool'")
                            .set("imported_pools", vec![pool("tank", "-", "-")]),
                    ),
                ),
            )
            .build();
        let why = tree_bes_refusal(&src, &failed).expect("refused");
        assert!(
            why.ends_with("; the dump's ZFS tools failed (`zfs list` failed: cannot open 'rpool'), so it couldn't list them: back up again once they work"),
            "{why}"
        );
        assert!(!why.contains("export") && !why.contains('\n'), "{why}");
        // Nothing mounted (no /run in the root, say): nothing to compare.
        let empty = crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            ..Default::default()
        };
        assert_eq!(tree_bes_refusal(&empty, &none), None);
    }

    /// F6's review: many boot environments off, each with datasets under
    /// it, and many pools beside: the message names a few and counts the
    /// rest, one line the stick's screen can show.
    #[test]
    fn tree_bes_refusal_stays_short() {
        let be = |name: String| crate::sys::TreeBe {
            at: format!("/run/bko-holt/source/be/{name}"),
            path: format!("/run/bko-be/{name}"),
            dataset: format!("rpool/ROOT/{name}"),
            options: "ro,zfsutil".into(),
        };
        let tree_bes: Vec<crate::sys::TreeBe> = (0..12)
            .flat_map(|i| {
                let n = format!("ubuntu-2026-12-{i:02}-before-the-upgrade");
                ["", "/var", "/var/log", "/usr", "/home"].map(|k| be(format!("{n}{k}")))
            })
            .collect();
        let src = crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            tree_bes,
            ..Default::default()
        };
        let pools: Vec<Value> = std::iter::once("rpool")
            .chain(["tank", "data", "backup", "scratch", "media", "vm"])
            .map(|n| {
                let alt = if n == "rpool" { "/mnt/bko-src" } else { "-" };
                Obj::new()
                    .set("name", n)
                    .set("properties", Obj::new().set("altroot", alt))
                    .build()
            })
            .collect();
        let v = Obj::new()
            .set(
                "storage",
                Obj::new()
                    .set("backup_sources", Vec::<Value>::new())
                    .set("zfs", Obj::new().set("tools", Obj::new().set("imported_pools", pools))),
            )
            .build();
        let why = tree_bes_refusal(&src, &v).expect("refused");
        assert!(why.len() < 600, "{} chars: {why}", why.len());
        assert!(!why.contains("/var"), "{why}");
        assert!(why.contains(", and 4 datasets under it)"), "{why}");
        assert!(why.contains(" more; "), "{why}");
        assert!(why.contains("(tank, data, backup, scratch and 2 more)"), "{why}");
        assert!(!why.contains("rpool,") && !why.contains("(rpool"), "{why}");
    }

    /// D9's tree ESPs that proxmox-boot-tool's or `TrueNAS`'s reading lists
    /// already aren't listed again; the options a backup reads one with
    /// are source open's, read-only.
    #[test]
    fn tree_esps_once_and_their_options() {
        let te = |d: &str| crate::sys::TreeEsp {
            dev: d.into(),
            path: format!("/run/bko-esp/{d}"),
            options: "ro,umask=0077,utf8".into(),
            at: format!("/run/bko-holt/source/esp/{d}"),
        };
        let tree = [te("vda2"), te("vdb2"), te("vdc1")];
        let got: Vec<&str> = tree_esps_unlisted(&tree, &["/dev/vda2".into(), "vdb2".into()])
            .iter()
            .map(|e| e.dev.as_str())
            .collect();
        assert_eq!(got, ["vdc1"]);
        assert_eq!(tree_esps_unlisted(&tree, &[]).len(), 3);
        assert_eq!(tree_esp_options("ro,umask=0077,utf8"), "ro,umask=0077,utf8");
        assert_eq!(tree_esp_options("rw,codepage=437,ro"), "ro,codepage=437");
        assert_eq!(tree_esp_options(""), "ro");
    }

    /// F6: the opener's mounts of the inactive boot environments (under its
    /// one directory on the stick, which the stick's /run shows in the
    /// chroot) and of the ESP copies are no mounts of the installed system;
    /// the others, and anything when the dump runs on the running system,
    /// are kept.
    #[test]
    fn the_openers_stick_mounts_left_out() {
        let t = crate::testutil::Tree::new("report-tree-bes");
        let m = |target: &str| Mount {
            target: target.into(),
            ..Mount::default()
        };
        let mi = || {
            ["/", "/home", "/run", "/run/bko-holt/source/be", "/run/bko-holt/source/be/old",
             "/run/bko-holt/source/be/old/var", "/run/bko-holt/source/bex", "/run/bko-holt/source/esp",
             "/run/bko-holt/source/esp/e1"]
                .map(m)
                .to_vec()
        };
        let src = crate::sys::SourceChroot {
            altroot: "/mnt/bko-src".into(),
            tree_esps: vec![crate::sys::TreeEsp {
                dev: "vdb1".into(),
                path: "/run/bko-esp/e1".into(),
                options: "ro".into(),
                at: "/run/bko-holt/source/esp/e1".into(),
            }],
            tree_bes: vec![crate::sys::TreeBe {
                dataset: "rpool/ROOT/old".into(),
                path: "/run/bko-be/old".into(),
                options: "ro,zfsutil".into(),
                at: "/run/bko-holt/source/be/old".into(),
            }],
            ..Default::default()
        };
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
            .with_source(Some(src));
        let left: Vec<String> = without_tree_esps(&sys, mi()).into_iter().map(|x| x.target).collect();
        assert_eq!(left, ["/", "/home", "/run", "/run/bko-holt/source/bex"]);
        let running = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        assert_eq!(without_tree_esps(&running, mi()).len(), 9);
    }

    /// In a source the stick opened, the hostname is the installed
    /// system's, from its files; on the running system the kernel's, as
    /// before (stick-stacks S3: every offline dump said "backotter").
    #[test]
    fn hostname_offline_from_the_installed_system() {
        let src = || {
            Some(crate::sys::SourceChroot {
                altroot: "/mnt/bko-src".into(),
                etc_upper: None,
                ..Default::default()
            })
        };
        let host = |t: &crate::testutil::Tree, off: bool| {
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
                .with_source(if off { src() } else { None });
            host_json(&s).get_str("hostname").map(str::to_string)
        };
        let t = crate::testutil::Tree::new("hostname-etc");
        t.file("/proc/sys/kernel/hostname", "backotter\n")
            .file("/etc/hostname", "# set by the installer\n\nrocky10-lvm\n");
        assert_eq!(host(&t, false).as_deref(), Some("backotter"));
        assert_eq!(host(&t, true).as_deref(), Some("rocky10-lvm"));
        // Slackware: /etc/HOSTNAME's first label, as rc.M sets it.
        let t = crate::testutil::Tree::new("hostname-slack");
        t.file("/proc/sys/kernel/hostname", "backotter\n")
            .file("/etc/HOSTNAME", "darkstar.example.net\n");
        assert_eq!(host(&t, false).as_deref(), Some("backotter"));
        // (On a file system that ignores case, /etc/hostname is this file.)
        if !t.p("/etc/hostname").exists() {
            assert_eq!(host(&t, true).as_deref(), Some("darkstar"));
        }
        // OpenRC's conf.d.
        let t = crate::testutil::Tree::new("hostname-openrc");
        t.file("/proc/sys/kernel/hostname", "backotter\n").file(
            "/etc/conf.d/hostname",
            "# hostname\nhostname=\"gentoo-a\"\n",
        );
        assert_eq!(host(&t, true).as_deref(), Some("gentoo-a"));
        // None of them: no name, never the stick's.
        let t = crate::testutil::Tree::new("hostname-none");
        t.file("/proc/sys/kernel/hostname", "backotter\n");
        assert_eq!(host(&t, true), None);
        assert_eq!(host(&t, false).as_deref(), Some("backotter"));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1024), "1 KiB");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(16 << 30), "16 GiB");
        assert_eq!(human(2_000_398_934_016), "1.8 TiB");
        assert_eq!(human(500 << 20), "500 MiB");
        assert_eq!(human(u64::MAX), "16 EiB");
    }

    #[test]
    fn timestamps() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_793_828_645), "2026-11-04T21:44:05Z");
        assert_eq!(rfc3339(4_107_542_399), "2100-02-28T23:59:59Z");
    }

    #[test]
    fn udev_escapes() {
        assert_eq!(
            udev_decode("EFI\\x20System\\x20Partition"),
            "EFI System Partition"
        );
        assert_eq!(udev_decode("a\\x2fb"), "a/b");
        assert_eq!(udev_decode("bad\\xzz"), "bad\\xzz");
        assert_eq!(udev_decode("end\\x2"), "end\\x2");
        assert_eq!(udev_decode("Data\\x20"), "Data ");
        assert_eq!(udev_decode("\\x20\\x2f\\x5c"), " /\\");
        assert_eq!(udev_decode("end\\x"), "end\\x");
        assert_eq!(udev_decode("odd\\xaé"), "odd\\xaé");
        assert_eq!(udev_decode("sign\\x+f"), "sign\\x+f");
    }

    /// OG4 C-NAMES: udev's encoding of a hostile GPT name or label
    /// (`blkid_encode_string`: \xNN, lower case, for all but ASCII letters,
    /// digits, "#+-.:=@_" and valid UTF-8) decodes to the name; so does
    /// upper-case hex.  A disk that can't be read takes its partitions'
    /// names and its filesystems' labels from udev's records so.
    #[test]
    fn udev_escapes_of_hostile_names() {
        assert_eq!(
            udev_decode("my\\x20\\x22disk\\x22\\x2c\\x201"),
            "my \"disk\", 1"
        );
        assert_eq!(udev_decode("\\x22q"), "\"q");
        assert_eq!(udev_decode("x\\x22"), "x\"");
        assert_eq!(udev_decode("\\x24HOME\\x20x"), "$HOME x");
        assert_eq!(udev_decode("na\\xc3\\xafve\\x20☃"), "naïve ☃");
        assert_eq!(udev_decode("a\\x2C\\x22b\\x22c"), "a,\"b\"c");
        assert_eq!(udev_decode("it\\x27s\\x60x\\x60"), "it's`x`");
        let t = crate::testutil::Tree::new("udev-hostile");
        t.disk("sda", "8:0", &[0u8; 4096], 512).partition(
            "sda",
            "sda1",
            "8:1",
            1,
            2048,
            2048,
            &[0u8; 512],
        );
        std::fs::remove_file(t.p("/dev/sda")).unwrap();
        std::fs::remove_file(t.p("/dev/sda1")).unwrap();
        t.file("/run/udev/data/b8:0", "E:ID_PART_TABLE_TYPE=gpt\n")
            .file(
                "/run/udev/data/b8:1",
                "S:disk/by-partlabel/my\\x20\\x22disk\\x22\\x2c\\x201\nE:ID_PART_ENTRY_SCHEME=gpt\nE:ID_PART_ENTRY_NAME=my\\x20\\x22disk\\x22\\x2c\\x201\nE:ID_PART_ENTRY_NUMBER=1\nE:ID_FS_TYPE=ext4\nE:ID_FS_LABEL=my__d__\nE:ID_FS_LABEL_ENC=my\\x20\\x22d\\x22\\x2c\\x20\\x241\n",
            )
            .file(
                "/etc/fstab",
                "PARTLABEL=my\\040\"disk\",\\0401 /a ext4 noauto 0 0\nLABEL=my\\040\"d\",\\040$1 /b ext4 noauto 0 0\n",
            )
            .file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        let p = |k: &[&str]| {
            let mut path = vec!["storage", "disks", "0", "partitions", "0"];
            path.extend_from_slice(k);
            v.at(&path).and_then(Value::as_str).map(str::to_string)
        };
        assert_eq!(p(&["partlabel"]).as_deref(), Some("my \"disk\", 1"));
        assert_eq!(p(&["content", "label"]).as_deref(), Some("my \"d\", $1"));
        for i in ["0", "1"] {
            assert_eq!(
                v.at(&["storage", "fstab", i, "resolves_to"])
                    .and_then(Value::as_str),
                Some("sda1"),
                "fstab line {i}"
            );
        }
    }

    #[test]
    fn btrfs_subvol_lines() {
        let v = parse_btrfs_subvol_line("ID 256 gen 1234 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs").unwrap();
        assert_eq!(v.get("id").and_then(Value::as_u64), Some(256));
        assert_eq!(v.get("gen").and_then(Value::as_u64), Some(1234));
        assert_eq!(v.get("top_level").and_then(Value::as_u64), Some(5));
        assert!(v.get("parent_uuid").unwrap().is_null());
        assert_eq!(v.get("path").and_then(Value::as_str), Some("@rootfs"));
        let v = parse_btrfs_subvol_line("ID 5 (FS_TREE)").unwrap();
        assert_eq!(v.get("id").and_then(Value::as_u64), Some(5));
        let v = parse_btrfs_subvol_line("ID 300 gen 9 top level 256 path <FS_TREE>/@/with space")
            .unwrap();
        assert_eq!(
            v.get("path").and_then(Value::as_str),
            Some("<FS_TREE>/@/with space")
        );
        assert!(parse_btrfs_subvol_line("garbage").is_none());
    }

    #[test]
    fn btrfs_qgroup_table() {
        // btrfs-progs 6.x, with the path column.
        let out = "Qgroupid    Referenced    Exclusive Max referenced Max exclusive   Parent     Path \n--------    ----------    --------- -------------- -------------   ------     ---- \n0/5              16384        16384           none          none   -          <toplevel>\n0/256        1073741824     4096      2147483648          none   1/100      @home\n1/100        1073741824     4096            none          none   -          <0 member qgroups>\n";
        let q = parse_btrfs_qgroups(out);
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].get("qgroupid").and_then(Value::as_str), Some("0/5"));
        assert!(q[0].get("max_referenced").unwrap().is_null());
        assert_eq!(
            q[1].get("max_referenced").and_then(Value::as_u64),
            Some(2_147_483_648)
        );
        assert_eq!(q[1].get("parents"), Some(&Value::from(vec!["1/100"])));
        assert_eq!(q[1].get("path").and_then(Value::as_str), Some("@home"));
        assert_eq!(
            q[2].get("path").and_then(Value::as_str),
            Some("<0 member qgroups>")
        );
        // Older btrfs-progs: no path column.
        let q = parse_btrfs_qgroups(
            "qgroupid rfer excl max_rfer max_excl parent\n-------- ---- ---- -------- -------- ------\n0/5 16384 16384 none none ---\n",
        );
        assert_eq!(q.len(), 1);
        assert!(q[0].get("path").unwrap().is_null());
        assert_eq!(q[0].get("parents"), Some(&Value::Arr(vec![])));
        assert!(parse_btrfs_qgroups("ERROR: can't list qgroups: quotas not enabled\n").is_empty());
    }

    #[test]
    fn btrfs_paths_through_mounts() {
        let m = |target: &str, subvol: &str| Mount {
            id: 1,
            parent: 0,
            devno: "0:30".into(),
            root: subvol.into(),
            target: target.into(),
            options: "rw".into(),
            fstype: "btrfs".into(),
            source: "/dev/vda2".into(),
            super_options: format!("rw,subvolid=256,subvol={subvol}"),
        };
        let (root, home, top) = (m("/", "/@"), m("/home", "/@home"), m("/mnt/top", "/"));
        let only_root = [&root, &home];
        assert_eq!(btrfs_reachable_path(&only_root, "@").as_deref(), Some("/"));
        assert_eq!(
            btrfs_reachable_path(&only_root, "<FS_TREE>/@home").as_deref(),
            Some("/home")
        );
        assert_eq!(
            btrfs_reachable_path(&only_root, "@/var/lib/machines").as_deref(),
            Some("/var/lib/machines")
        );
        assert_eq!(
            btrfs_reachable_path(&only_root, "@home/user/snap").as_deref(),
            Some("/home/user/snap")
        );
        assert_eq!(btrfs_reachable_path(&only_root, "@snapshots"), None);
        // "@home" isn't under "@" just because it starts with it.
        assert_eq!(btrfs_reachable_path(&[&root], "@home"), None);
        assert_eq!(
            btrfs_reachable_path(&[&top], "@snapshots/1").as_deref(),
            Some("/mnt/top/@snapshots/1")
        );
        // ostree's /etc: a directory of subvolume root, with root's subvol=,
        // mounted before the physical root at /sysroot.  It doesn't count.
        let mut etc = m("/etc", "/root");
        etc.root = "/root/ostree/deploy/default/deploy/c.1/etc".into();
        let sysroot = m("/sysroot", "/root");
        assert_eq!(
            btrfs_reachable_path(&[&etc, &sysroot], "root").as_deref(),
            Some("/sysroot")
        );
        assert_eq!(btrfs_reachable_path(&[&etc], "root"), None);
        // One whose name the kernel escapes.
        let mut data = m("/srv/d", "/my\\040data");
        data.root = "/my data".into();
        assert_eq!(
            btrfs_reachable_path(&[&data], "my data/x").as_deref(),
            Some("/srv/d/x")
        );
    }

    /// D10: fstab's ESP first (/boot/efi, else /efi, else /boot), the
    /// rest by mount point then device, whatever the mount order.
    #[test]
    fn esps_fstab_first_then_stable() {
        let e = |spec: &str, file: &str, ty: &str| mounts::FstabEntry {
            spec: spec.into(),
            file: file.into(),
            vfstype: ty.into(),
            options: "defaults".into(),
            freq: 0,
            passno: 0,
        };
        let pair = |d: &str, m: &str| (d.to_string(), m.to_string());
        // debian13-stack: systemd mounted /boot/efi2 first.
        let f1 = e("UUID=A", "/boot/efi", "vfat");
        let f2 = e("UUID=B", "/boot/efi2", "vfat");
        let fstab = vec![(&f1, Some("vda1".to_string())), (&f2, Some("vdb1".to_string()))];
        let got = order_esps(vec![pair("vdb1", "/boot/efi2"), pair("vda1", "/boot/efi")], &fstab);
        assert_eq!(got, vec![pair("vda1", "/boot/efi"), pair("vdb1", "/boot/efi2")]);
        // The same either way round.
        let got = order_esps(vec![pair("vda1", "/boot/efi"), pair("vdb1", "/boot/efi2")], &fstab);
        assert_eq!(got[0], pair("vda1", "/boot/efi"));
        // /efi when fstab has no /boot/efi; one fstab doesn't mount (a
        // hand mount) is no primary, and sorts by its path.
        let fe = e("UUID=C", "/efi", "vfat");
        let fstab = vec![(&fe, Some("sdb1".to_string()))];
        let got = order_esps(
            vec![pair("sda1", "/boot/efi"), pair("sdc1", "/mnt/esp"), pair("sdb1", "/efi")],
            &fstab,
        );
        assert_eq!(
            got,
            vec![pair("sdb1", "/efi"), pair("sda1", "/boot/efi"), pair("sdc1", "/mnt/esp")]
        );
        // /boot only when fstab's /boot is the ESP itself.
        let fb = e("UUID=D", "/boot", "ext4");
        let fstab = vec![(&fb, Some("sda2".to_string()))];
        let got = order_esps(vec![pair("sdb1", "/boot/efi2"), pair("sda1", "/boot")], &fstab);
        assert_eq!(got, vec![pair("sda1", "/boot"), pair("sdb1", "/boot/efi2")]);
        let fb = e("UUID=E", "/boot", "vfat");
        let fstab = vec![(&fb, Some("sda1".to_string()))];
        let got = order_esps(vec![pair("sdb1", "/boot/efi2"), pair("sda1", "/boot")], &fstab);
        assert_eq!(got[0], pair("sda1", "/boot"));
        // No fstab at all: by mount point, then device (natural order).
        let got = order_esps(
            vec![pair("nvme1n1p1", "/boot/efi2"), pair("nvme10n1p1", "/boot/efi"), pair("nvme2n1p1", "/boot/efi")],
            &[],
        );
        assert_eq!(
            got,
            vec![pair("nvme2n1p1", "/boot/efi"), pair("nvme10n1p1", "/boot/efi"), pair("nvme1n1p1", "/boot/efi2")]
        );
    }

    #[test]
    fn backup_sources_fstab_tree() {
        let table = "51 1 0:42 / / ro - overlay composefs ro\n48 51 0:37 /root/ostree/deploy/default/deploy/c.1/etc /etc rw - btrfs /dev/vda3 rw,subvolid=258,subvol=/root\n52 51 0:37 /root /sysroot ro - btrfs /dev/vda3 rw,subvolid=258,subvol=/root\n53 52 0:37 /root/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw - btrfs /dev/vda3 rw,subvolid=258,subvol=/root\n125 51 0:37 /var /var rw - btrfs /dev/vda3 rw,subvolid=256,subvol=/var\n82 125 0:37 /home /var/home rw - btrfs /dev/vda3 rw,subvolid=257,subvol=/home\n120 51 253:2 / /boot rw - ext4 /dev/vda2 rw\n220 120 253:1 / /boot/efi rw - vfat /dev/vda1 rw\n300 51 253:9 / /var/mnt/usb rw - ext4 /dev/sdb1 rw\n";
        let mi = mounts::parse_mountinfo(table);
        let all: Vec<&Mount> = mi.iter().filter(|m| mounts::is_layout_mount(m)).collect();
        let fstab = mounts::parse_fstab(
            "UUID=b / btrfs subvol=root,compress=zstd:1,ro 0 0\nUUID=x /boot ext4 defaults 1 2\nUUID=E /boot/efi vfat umask=077 0 2\nUUID=b /home btrfs subvol=home,compress=zstd:1 0 0\nUUID=b /var btrfs subvol=var,compress=zstd:1 0 0\n",
        );
        let dev = |m: &Mount| Some(m.source.trim_start_matches("/dev/").to_string());
        let res = |e: &mounts::FstabEntry| {
            Some(
                match e.spec.as_str() {
                    "UUID=b" => "vda3",
                    "UUID=x" => "vda2",
                    _ => "vda1",
                }
                .to_string(),
            )
        };
        let f: Vec<(&mounts::FstabEntry, Option<String>)> =
            fstab.iter().map(|e| (e, res(e))).collect();
        let pairs = |v: Vec<BackupSource>| {
            v.into_iter()
                .map(|s| (s.path, s.from.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        let ostree = backup_sources(&all, &dev, &f, true);
        assert_eq!(ostree[0].subvol.as_deref(), Some("/root"));
        assert_eq!(ostree[0].device.as_deref(), Some("vda3"));
        assert_eq!(
            pairs(ostree),
            vec![
                p("/", "/sysroot"),
                p("/boot", "/boot"),
                p("/boot/efi", "/boot/efi"),
                p("/home", "/var/home"),
                p("/var", "/var"),
                p("/var/mnt/usb", "/var/mnt/usb")
            ]
        );
        // Not ostree: each mount where it is, aliases still left out.
        assert_eq!(
            pairs(backup_sources(&all, &dev, &f, false)),
            vec![
                p("/boot", "/boot"),
                p("/boot/efi", "/boot/efi"),
                p("/sysroot", "/sysroot"),
                p("/var", "/var"),
                p("/var/home", "/var/home"),
                p("/var/mnt/usb", "/var/mnt/usb")
            ]
        );
        // By the name that fstab and the kernel escape, each its own way.
        let odd = table.replace("0:37 /home ", "0:37 /my\\040home,2 ");
        let odd = odd.replace("subvol=/home", "subvol=/my\\040home,2");
        let odd = mounts::parse_mountinfo(&odd);
        let odd: Vec<&Mount> = odd.iter().filter(|m| mounts::is_layout_mount(m)).collect();
        let fstab =
            mounts::parse_fstab("UUID=b /home btrfs x-a=\"b,c\",subvol=\"my\\040home,2\" 0 0\n");
        let f: Vec<(&mounts::FstabEntry, Option<String>)> =
            fstab.iter().map(|e| (e, res(e))).collect();
        assert!(pairs(backup_sources(&odd, &dev, &f, true)).contains(&p("/home", "/var/home")));
        // subvolid= in fstab matches too.
        let fstab = mounts::parse_fstab("UUID=b / btrfs subvolid=258 0 0\n");
        let f: Vec<(&mounts::FstabEntry, Option<String>)> =
            fstab.iter().map(|e| (e, res(e))).collect();
        assert_eq!(
            backup_sources(&all, &dev, &f, true)[0].from.as_deref(),
            Some("/sysroot")
        );
    }

    #[test]
    fn only_disk_leaves_out_other_disks_and_their_partitions() {
        let t = crate::testutil::Tree::new("only-disk");
        t.disk("nvme0n1", "259:0", &[0u8; 4096], 512)
            .disk("sda", "8:0", &[0u8; 4096], 512)
            .partition("sda", "sda1", "8:1", 1, 2048, 2048, &[0u8; 512]);
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let names = |only: &[String]| -> Vec<String> {
            let v = build_only(&s, None, "2026-11-08T00:00:00Z", only);
            v.at(&["storage", "disks"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert_eq!(names(&[]).len(), 2);
        assert_eq!(names(&["nvme0n1".to_string()]), vec!["nvme0n1".to_string()]);
        assert_eq!(unknown_disk(&s, &["nvme0n1".to_string()]), None);
        // A partition isn't a whole disk.
        assert_eq!(
            unknown_disk(&s, &["sda1".to_string()]).as_deref(),
            Some("sda1")
        );
    }

    /// A device path with '=' in it (udev keeps it in by-label links) is a
    /// path, not a TAG=value spec: fstab's /dev/disk/by-label/data=1
    /// resolves through the link on /dev, or through udev's own links
    /// when /dev hasn't it (`RustAudit1` H3-01).
    #[test]
    fn resolve_device_path_with_equals() {
        let t = crate::testutil::Tree::new("resolve-eq");
        t.disk("sda", "8:0", &[0u8; 4096], 512)
            .partition("sda", "sda1", "8:1", 1, 2, 2, &[0u8; 4096])
            .partition("sda", "sda2", "8:2", 2, 4, 2, &[0u8; 4096]);
        t.symlink("/dev/disk/by-label/data=1", "../../sda1")
            .file("/run/udev/data/b8:2", "S:disk/by-label/home=2\n");
        t.file("/etc/fstab", "/dev/disk/by-label/data=1 /data ext4 defaults 0 2\n/dev/disk/by-label/home=2 /home ext4 defaults 0 2\n/dev/sda1 /x ext4 defaults 0 2\nLABEL=a=b /y ext4 defaults 0 2\n");
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-11-21T00:00:00Z", &[]);
        let to = |i: &str| {
            v.at(&["storage", "fstab", i, "resolves_to"])
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(to("0").as_deref(), Some("sda1"));
        assert_eq!(to("1").as_deref(), Some("sda2"));
        assert_eq!(to("2").as_deref(), Some("sda1"));
        assert_eq!(to("3"), None);
    }

    /// Alpine's mdev (the Thinkpad, 2026-11-21): /dev/mapper/root is a block
    /// node of its own, not a link to ../dm-0, and LVM's /dev/VG/LV links
    /// end at such a node.  Each resolves by its device-mapper name; a
    /// /dev/mapper path with no node on this /dev too; another node named
    /// like a dm device, outside /dev/mapper, doesn't.
    #[test]
    fn resolve_mdev_mapper_nodes() {
        let t = crate::testutil::Tree::new("resolve-mdev");
        for (dm, devno, name) in [
            ("dm-0", "253:0", "root"),
            ("dm-1", "253:1", "vg0-swap"),
            ("dm-2", "253:2", "late"),
        ] {
            t.disk(dm, devno, &[0u8; 4096], 512)
                .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"));
        }
        t.file("/dev/mapper/root", "")
            .file("/dev/mapper/vg0-swap", "")
            .symlink("/dev/vg0/swap", "../mapper/vg0-swap")
            .file("/dev/root", "");
        t.file("/etc/fstab", "/dev/mapper/root / btrfs defaults 0 1\n/dev/vg0/swap none swap sw 0 0\n/dev/mapper/late /late ext4 defaults 0 2\n/dev/root /x ext4 defaults 0 2\n/dev/mapper/none /y ext4 defaults 0 2\n");
        // btrfs's anonymous devno: the mount's device is its source's.
        t.file(
            "/proc/self/mountinfo",
            "30 1 0:40 /@ / rw - btrfs /dev/mapper/root rw,subvolid=256,subvol=/@\n",
        );
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-11-21T00:00:00Z", &[]);
        let to = |i: &str| {
            v.at(&["storage", "fstab", i, "resolves_to"])
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(to("0").as_deref(), Some("dm-0"));
        assert_eq!(to("1").as_deref(), Some("dm-1"));
        assert_eq!(to("2").as_deref(), Some("dm-2"));
        assert_eq!(to("3"), None);
        assert_eq!(to("4"), None);
        assert_eq!(
            v.at(&["storage", "mounts", "0", "device"])
                .and_then(Value::as_str),
            Some("dm-0")
        );
    }

    /// A GPT disk of `sectors` 512-byte sectors whose partitions, one per
    /// name, are 256 sectors each from sector 2048 (Linux filesystem type),
    /// with `fill`'s bytes at the start of partition N (1-based).
    fn named_gpt(sectors: usize, names: &[&str], fill: &[(usize, Vec<u8>)]) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let uuids: Vec<String> = (1..=names.len())
            .map(|i| format!("cafe0000-0000-4000-8000-{i:012}"))
            .collect();
        let mut img = vec![0u8; sectors * 512];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
                parts: names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        let first = 2048 + 256 * i as u64;
                        (
                            "0fc63daf-8483-4772-8e79-3d69d8477de4",
                            uuids[i].as_str(),
                            first,
                            first + 255,
                            0,
                            *n,
                        )
                    })
                    .collect(),
            },
        );
        for (n, bytes) in fill {
            let at = (2048 + 256 * (n - 1)) * 512;
            img[at..at + bytes.len()].copy_from_slice(bytes);
        }
        img
    }

    /// A tree with disk NAME (devno MAJ:0) holding `img`, a partition
    /// NAMEi (MAJ:i) per GPT entry of `count`.
    fn named_disk(t: &crate::testutil::Tree, name: &str, maj: u32, img: &[u8], count: usize) {
        t.disk(name, &format!("{maj}:0"), img, 512);
        for i in 1..=count {
            t.partition(
                name,
                &format!("{name}{i}"),
                &format!("{maj}:{i}"),
                i as u32,
                2048 + 256 * (i as u64 - 1),
                256,
                img,
            );
        }
    }

    fn ext4_labelled(label: &str) -> Vec<u8> {
        probe::ext::sample::image(0x4, 0x2 | 0x40, 0x1, label)
    }

    /// OG4 C-NAMES: GPT names and filesystem labels with a double quote,
    /// ", ", a space, '$' and non-ASCII (the names HoltTest2's
    /// holt:debian13-hostile guest carries).  Each is recorded as it is,
    /// the dump's JSON round-trips, and every spec that names one the way
    /// libmount and systemd read it resolves to it: PARTLABEL= with fstab's
    /// \040 for a space, the value in a pair of double quotes, and the
    /// /dev/disk/by-partlabel and by-label links, whose names udev encodes
    /// (\x20, \x22, \x2c; UTF-8 as it is), through /dev or through udev's
    /// own records.
    #[test]
    fn hostile_partlabels_and_labels_resolve() {
        let names = ["my \"disk\", 1", "$HOME x", "naïve ☃", "a,\"b\"c", "fs"];
        let img = named_gpt(8192, &names, &[(5, ext4_labelled("my \"d\", $1 é"))]);
        let t = crate::testutil::Tree::new("hostile-names");
        named_disk(&t, "sda", 8, &img, names.len());
        t.symlink(
            "/dev/disk/by-partlabel/my\\x20\\x22disk\\x22\\x2c\\x201",
            "../../sda1",
        )
        .file("/run/udev/data/b8:3", "S:disk/by-partlabel/naïve\\x20☃\n")
        .file(
            "/run/udev/data/b8:5",
            "S:disk/by-label/my\\x20\\x22d\\x22\\x2c\\x20\\x241\\x20é\n",
        );
        t.file(
            "/etc/fstab",
            [
                "PARTLABEL=my\\040\"disk\",\\0401 /a ext4 noauto 0 0",
                "PARTLABEL=\"my\\040\"disk\",\\0401\" /b ext4 noauto 0 0",
                "PARTLABEL=$HOME\\040x /c ext4 noauto 0 0",
                "PARTLABEL=naïve\\040☃ /d ext4 noauto 0 0",
                "PARTLABEL=a,\"b\"c /e ext4 noauto 0 0",
                "/dev/disk/by-partlabel/my\\x20\\x22disk\\x22\\x2c\\x201 /f ext4 noauto 0 0",
                "/dev/disk/by-partlabel/naïve\\x20☃ /g ext4 noauto 0 0",
                "LABEL=my\\040\"d\",\\040$1\\040é /h ext4 noauto 0 0",
                "/dev/disk/by-label/my\\x20\\x22d\\x22\\x2c\\x20\\x241\\x20é /i ext4 noauto 0 0",
                "PARTLABEL=my /j ext4 noauto 0 0",
                "",
            ]
            .join("\n"),
        )
        .file(
            "/etc/crypttab",
            "c1 PARTLABEL=a,\"b\"c none luks\nc2 /dev/disk/by-partlabel/my\\x20\\x22disk\\x22\\x2c\\x201 none luks\n",
        );
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        let to = |sec: &str, i: usize| {
            v.at(&["storage", sec, &i.to_string(), "resolves_to"])
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let want = [
            Some("sda1"),
            Some("sda1"),
            Some("sda2"),
            Some("sda3"),
            Some("sda4"),
            Some("sda1"),
            Some("sda3"),
            Some("sda5"),
            Some("sda5"),
            None,
        ];
        for (i, w) in want.iter().enumerate() {
            assert_eq!(to("fstab", i).as_deref(), *w, "fstab line {}", i + 1);
        }
        assert_eq!(to("crypttab", 0).as_deref(), Some("sda4"));
        assert_eq!(to("crypttab", 1).as_deref(), Some("sda1"));
        // Recorded as they are, in JSON that reads back the same.
        for (i, n) in names.iter().enumerate() {
            assert_eq!(
                v.at(&[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    &i.to_string(),
                    "partlabel"
                ])
                .and_then(Value::as_str),
                Some(*n)
            );
        }
        assert_eq!(
            v.at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                "4",
                "content",
                "label"
            ])
            .and_then(Value::as_str),
            Some("my \"d\", $1 é")
        );
        let back = crate::json::parse(&v.pretty()).unwrap();
        assert_eq!(back.compact(), v.compact());
    }

    /// OG4 C-NAMES, user item cnames-1 = OG4 H-2: libmount
    /// (`blkid_parse_tag_string`) takes a tag's value in quotes as what is
    /// between its first character (" or ') and the last of that same quote,
    /// and a value that doesn't start with one as it is; systemd's
    /// fstab-generator (`unquote`) drops one matching pair.  `resolve` used
    /// to trim every " from both ends and none of ', so a name that starts
    /// or ends with " resolved to another partition (x" to x, debian13-hostile's
    /// `data, "x"` to none) and one in single quotes to none.  Where the two
    /// readers differ, the one that names a device is taken.
    #[test]
    fn tag_values_unquote_as_libmount_does() {
        let names = ["x", "x\"", "\"q", "fs", "it's", "a\\b", "'y", "data, \"x\""];
        let img = named_gpt(8192, &names, &[(4, ext4_labelled("d\""))]);
        let t = crate::testutil::Tree::new("tag-quotes");
        named_disk(&t, "sda", 8, &img, names.len());
        let lines: [(&str, Option<&str>); 17] = [
            ("PARTLABEL=x\"", Some("sda2")),
            ("PARTLABEL=\"x\"\"", Some("sda2")),
            ("PARTLABEL=\"\"q\"", Some("sda3")),
            ("PARTLABEL='x'", Some("sda1")),
            ("PARTLABEL=\"x\"", Some("sda1")),
            ("LABEL=d\"", Some("sda4")),
            ("LABEL='d\"'", Some("sda4")),
            // A single quote inside, unquoted or in double quotes.
            ("PARTLABEL=it's", Some("sda5")),
            ("PARTLABEL=\"it's\"", Some("sda5")),
            // A backslash is itself (no escapes), quoted either way.
            ("PARTLABEL=a\\b", Some("sda6")),
            ("PARTLABEL='a\\b'", Some("sda6")),
            ("PARTLABEL=\"a\\b\"", Some("sda6")),
            // libmount: no closing ' (no tag); systemd: as it is.
            ("PARTLABEL='y", Some("sda7")),
            // libmount: x (after its last " dropped); systemd: as it is.
            ("PARTLABEL=\"x\"y", Some("sda1")),
            // debian13-hostile's /data, bare (fstab's \040) and quoted.
            ("PARTLABEL=data,\\040\"x\"", Some("sda8")),
            ("PARTLABEL=\"data,\\040\"x\"\"", Some("sda8")),
            // A lone quote names nothing.
            ("PARTLABEL=\"", None),
        ];
        let fstab: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, (spec, _))| format!("{spec} /m{i} ext4 noauto 0 0\n"))
            .collect();
        let fstab = fstab.concat();
        t.file("/etc/fstab", &fstab);
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        for (i, (spec, want)) in lines.iter().enumerate() {
            let got = v
                .at(&["storage", "fstab", &i.to_string(), "resolves_to"])
                .and_then(Value::as_str);
            assert_eq!(got, *want, "{spec}");
        }
    }

    /// The two readers' values of a tag (`tag_value`).
    #[test]
    fn tag_value_is_libmounts_and_systemds() {
        for (val, blkid, systemd) in [
            ("x", Some("x"), "x"),
            ("x\"", Some("x\""), "x\""),
            ("\"x\"", Some("x"), "x"),
            ("'x'", Some("x"), "x"),
            ("\"x'", None, "\"x'"),
            ("\"a\"b\"", Some("a\"b"), "a\"b"),
            ("\"a\"b", Some("a"), "\"a\"b"),
            ("'it's'", Some("it's"), "it's"),
            ("\"\"", Some(""), ""),
            ("\"", None, "\""),
            ("'", None, "'"),
            ("", Some(""), ""),
            ("\"é\"", Some("é"), "é"),
            ("a\\\"", Some("a\\\""), "a\\\""),
        ] {
            assert_eq!(tag_value(val), (blkid, systemd), "{val:?}");
        }
    }

    /// An fstab (`fstab`) or crypttab (`crypttab`) entry's `resolves_to`
    /// and `ambiguous` (compact JSON, "" without one).
    fn resolved(v: &Value, sec: &str, i: usize) -> (Option<String>, String) {
        let e = |k: &str| v.at(&["storage", sec, &i.to_string(), k]);
        (
            e("resolves_to").and_then(Value::as_str).map(str::to_string),
            e("ambiguous").map(Value::compact).unwrap_or_default(),
        )
    }

    /// OG4 C-NAMES: two GPT partitions of one name and two filesystems of
    /// one LABEL, on two disks, unmounted (noauto).  With no link to say
    /// which the system takes, the first device found is named, as always,
    /// and `ambiguous` says so (cnames-2): both devices, `first`, and the
    /// link looked for.
    #[test]
    fn duplicate_partlabels_and_labels_take_the_first_without_a_link() {
        let t = duplicate_names_tree(Links::None);
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        let first = |dev: &str, link: &str| {
            (
                Some(dev.to_string()),
                format!(
                    r#"{{"devices":["sda{n}","sdb{n}"],"picked_by":"first","link":"{link}"}}"#,
                    n = &dev[3..]
                ),
            )
        };
        assert_eq!(
            resolved(&v, "fstab", 0),
            first("sda1", "/dev/disk/by-partlabel/dup")
        );
        assert_eq!(
            resolved(&v, "fstab", 1),
            first("sda2", "/dev/disk/by-label/data")
        );
        assert_eq!(
            resolved(&v, "crypttab", 0),
            first("sda1", "/dev/disk/by-partlabel/dup")
        );
        // An entry of a name one device holds: no `ambiguous`.
        assert_eq!(
            resolved(&v, "fstab", 2),
            (Some("sdb3".to_string()), String::new())
        );
    }

    /// What `duplicate_names_tree` has of udev's links of `dup` and `data`.
    #[derive(Clone, Copy)]
    enum Links {
        /// None at all.
        None,
        /// The links on /dev, to sdb's, and sdb's udev records claiming them.
        Dev,
        /// No link on /dev; sdb's udev records claim them, sda's don't.
        SdbClaims,
        /// No link on /dev; both disks' udev records claim them.
        BothClaim,
    }

    /// Two disks, each with a partition named `dup` (1) and an ext4
    /// labelled `data` (2), and sdb's 3 named `three`; fstab names them by
    /// PARTLABEL=, LABEL= and crypttab by PARTLABEL=.  LINKS says what of
    /// udev's by-partlabel and by-label links there is (`Links`).
    fn duplicate_names_tree(links: Links) -> crate::testutil::Tree {
        let t = crate::testutil::Tree::new("dup-names");
        for (disk, maj) in [("sda", 8), ("sdb", 65)] {
            let img = named_gpt(
                8192,
                &["dup", "two", "three"],
                &[(2, ext4_labelled("data"))],
            );
            named_disk(&t, disk, maj, &img, if disk == "sda" { 2 } else { 3 });
        }
        let claims = |t: &crate::testutil::Tree, maj: u32| {
            t.file(
                &format!("/run/udev/data/b{maj}:1"),
                "S:disk/by-partlabel/dup\n",
            )
            .file(
                &format!("/run/udev/data/b{maj}:2"),
                "S:disk/by-label/data\n",
            );
        };
        match links {
            Links::None => {}
            Links::Dev => {
                t.symlink("/dev/disk/by-partlabel/dup", "../../sdb1")
                    .symlink("/dev/disk/by-label/data", "../../sdb2");
                claims(&t, 65);
            }
            Links::SdbClaims => claims(&t, 65),
            Links::BothClaim => {
                claims(&t, 8);
                claims(&t, 65);
            }
        }
        t.file(
            "/etc/fstab",
            "PARTLABEL=dup /a ext4 noauto 0 0\nLABEL=data /b ext4 noauto 0 0\nPARTLABEL=three /c ext4 noauto 0 0\n",
        )
        .file("/etc/crypttab", "c PARTLABEL=dup none luks,noauto\n")
        .file("/proc/self/mountinfo", "");
        t
    }

    /// OG4 C-NAMES, user item (cnames-2): with two partitions of one GPT
    /// name or two filesystems of one LABEL, libmount (blkid's udev
    /// evaluation) and systemd's generators go through
    /// /dev/disk/by-partlabel/NAME and by-label/NAME: the device udev gave
    /// the link.  `resolve` names that device, here sdb's, where the first
    /// found is sda's, and `ambiguous` says it took the link.  With no link
    /// on /dev, a udev record that alone claims it settles it too; two
    /// that claim it (each device's rules ask for the link, one gets it)
    /// settle nothing: the first.
    #[test]
    fn duplicate_partlabels_and_labels_follow_the_systems_link() {
        for (links, dev, by) in [
            (Links::Dev, "sdb", "udev_link"),
            (Links::SdbClaims, "sdb", "udev_link"),
            (Links::BothClaim, "sda", "first"),
        ] {
            let t = duplicate_names_tree(links);
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
            let want = |n: u32, link: &str| {
                (
                    Some(format!("{dev}{n}")),
                    format!(
                        r#"{{"devices":["sda{n}","sdb{n}"],"picked_by":"{by}","link":"{link}"}}"#
                    ),
                )
            };
            assert_eq!(
                (
                    resolved(&v, "fstab", 0),
                    resolved(&v, "fstab", 1),
                    resolved(&v, "crypttab", 0)
                ),
                (
                    want(1, "/dev/disk/by-partlabel/dup"),
                    want(2, "/dev/disk/by-label/data"),
                    want(1, "/dev/disk/by-partlabel/dup")
                ),
                "{by}"
            );
        }
    }

    /// cnames-2: three disks with a partition of one GPT name that needs
    /// udev's \xNN encoding in its link (a space, a double quote, a comma)
    /// and an ext4 of one such label; the links on /dev point at sdc's and
    /// sdb's.  Each resolves to the link's device; `ambiguous` lists the
    /// three and the link as udev names it.  A name with no link of its
    /// own on /dev (UTF-8 kept as it is, so a link spelt with \xNN escapes
    /// of its bytes isn't it) takes the first.
    #[test]
    fn duplicate_names_follow_encoded_links_among_three() {
        let t = crate::testutil::Tree::new("dup-names-3");
        let names = ["EFI \"sys\", 1", "naïve", "x"];
        for (disk, maj) in [("sda", 8), ("sdb", 65), ("sdc", 66)] {
            let img = named_gpt(8192, &names, &[(3, ext4_labelled("my data"))]);
            named_disk(&t, disk, maj, &img, 3);
        }
        t.symlink(
            "/dev/disk/by-partlabel/EFI\\x20\\x22sys\\x22\\x2c\\x201",
            "../../sdc1",
        )
        .symlink("/dev/disk/by-label/my\\x20data", "../../sdb3")
        .symlink("/dev/disk/by-partlabel/na\\xc3\\xafve", "../../sdc2");
        t.file(
            "/etc/fstab",
            "PARTLABEL=\"EFI\\040\"sys\",\\0401\" /a vfat noauto 0 0\nLABEL=my\\040data /b ext4 noauto 0 0\nPARTLABEL=naïve /c ext4 noauto 0 0\n",
        )
        .file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        let want = |dev: &str, n: u32, by: &str, link: &str| {
            (
                Some(dev.to_string()),
                format!(
                    r#"{{"devices":["sda{n}","sdb{n}","sdc{n}"],"picked_by":"{by}","link":{}}}"#,
                    Value::from(link).compact()
                ),
            )
        };
        assert_eq!(
            resolved(&v, "fstab", 0),
            want(
                "sdc1",
                1,
                "udev_link",
                "/dev/disk/by-partlabel/EFI\\x20\\x22sys\\x22\\x2c\\x201"
            )
        );
        assert_eq!(
            resolved(&v, "fstab", 1),
            want("sdb3", 3, "udev_link", "/dev/disk/by-label/my\\x20data")
        );
        assert_eq!(
            resolved(&v, "fstab", 2),
            want("sda2", 2, "first", "/dev/disk/by-partlabel/naïve")
        );
        assert_eq!(
            udev_encode("EFI \"sys\", 1"),
            "EFI\\x20\\x22sys\\x22\\x2c\\x201"
        );
        assert_eq!(udev_encode("a\\b/c'é"), "a\\x5cb\\x2fc\\x27é");
        // What libblkid takes for no character, byte by byte.
        assert_eq!(
            udev_encode("a\u{fdd0}\u{ffff}\u{1ffff}\u{fffe}"),
            "a\\xef\\xb7\\x90\\xef\\xbf\\xbf\\xf0\\x9f\\xbf\\xbf\u{fffe}"
        );
        assert_eq!(
            udev_decode(&udev_encode("my \"d\", $1 é")),
            "my \"d\", $1 é"
        );
    }

    /// cnames-2: what isn't two.  A multi-device btrfs (one filesystem UUID
    /// on two partitions, each its own device UUID) of one label is one
    /// filesystem, so LABEL= takes
    /// the first, as before, whatever udev's link says, with no
    /// `ambiguous`; an ext4 under a device-mapper device holding the same
    /// filesystem (an LVM origin's -real) is a layer of it, not another.
    #[test]
    fn one_filesystem_on_several_devices_is_not_a_duplicate() {
        let t = crate::testutil::Tree::new("dup-names-one-fs");
        for (disk, maj, dev_uuid) in [("sda", 8, 0xdd), ("sdb", 65, 0xde)] {
            // One filesystem, two members: btrfs's device UUIDs differ.
            let mut fs = probe::btrfs::sample::image("pool", 0);
            fs[0x10000 + 0x10b] = dev_uuid;
            let img = named_gpt(8192, &["p1", "p2"], &[(1, fs)]);
            named_disk(&t, disk, maj, &img, 2);
        }
        t.symlink("/dev/disk/by-label/pool", "../../sdb1");
        // sda2's ext4 "root", and dm-0 over it with the same.
        let img = named_gpt(8192, &["p1", "p2"], &[(2, ext4_labelled("root"))]);
        named_disk(&t, "sdc", 66, &img, 2);
        t.disk("dm-0", "253:0", &ext4_labelled("root"), 512)
            .file("/sys/block/dm-0/dm/name", "vg-root\n")
            .file("/sys/block/sdc/sdc2/holders/dm-0", "")
            .file("/sys/block/dm-0/slaves/sdc2", "")
            .symlink("/dev/disk/by-label/root", "../../dm-0");
        t.file(
            "/etc/fstab",
            "LABEL=pool /a btrfs noauto 0 0\nLABEL=root /b ext4 noauto 0 0\n",
        )
        .file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        assert_eq!(
            resolved(&v, "fstab", 0),
            (Some("sda1".to_string()), String::new())
        );
        let (dev, amb) = resolved(&v, "fstab", 1);
        assert!(dev.is_some(), "{}", v.pretty());
        assert_eq!(amb, "");
    }

    /// cnames-2: a cloned disk's btrfs (one filesystem UUID and one device
    /// UUID on two disks) is two filesystems: `ambiguous`, and udev's link
    /// settles it.
    #[test]
    fn a_cloned_btrfs_is_a_duplicate() {
        let t = crate::testutil::Tree::new("dup-names-clone");
        for (disk, maj) in [("sda", 8), ("sdb", 65)] {
            let img = named_gpt(
                8192,
                &["p1"],
                &[(1, probe::btrfs::sample::image("pool", 0))],
            );
            named_disk(&t, disk, maj, &img, 1);
        }
        t.symlink("/dev/disk/by-label/pool", "../../sdb1")
            .file("/etc/fstab", "LABEL=pool /a btrfs noauto 0 0\n")
            .file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        assert_eq!(
            resolved(&v, "fstab", 0),
            (
                Some("sdb1".to_string()),
                r#"{"devices":["sda1","sdb1"],"picked_by":"udev_link","link":"/dev/disk/by-label/pool"}"#
                    .to_string()
            )
        );
    }

    /// cnames-2: what the source had mounted or open beats udev's link,
    /// which a disk plugged in later can take: LABEL=data mounted from
    /// sda2 at /b, sda1 under a device-mapper device (opened), while the
    /// links point at sdb's.  A spec that is udev's link itself
    /// (/dev/disk/by-label/data, as NixOS writes them) is `ambiguous` the
    /// same.  With nothing mounted or open, of two udev records that claim
    /// a link, the one of the higher link priority ("L:") gets it.
    #[test]
    fn mounted_and_open_beat_the_link() {
        let t = duplicate_names_tree(Links::Dev);
        t.file("/sys/block/sda/sda1/holders/dm-0", "").file(
            "/proc/self/mountinfo",
            "36 1 8:2 / /b rw,relatime shared:1 - ext4 /dev/sda2 rw\n",
        )
        .file(
            "/etc/fstab",
            "PARTLABEL=dup /a ext4 noauto 0 0\nLABEL=data /b ext4 noauto 0 0\nPARTLABEL=three /c ext4 noauto 0 0\n/dev/disk/by-label/data /d ext4 noauto 0 0\n",
        );
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        let want = |dev: &str, by: &str, link: &str| {
            let n = &dev[3..];
            (
                Some(dev.to_string()),
                format!(r#"{{"devices":["sda{n}","sdb{n}"],"picked_by":"{by}","link":"{link}"}}"#),
            )
        };
        assert_eq!(
            resolved(&v, "fstab", 0),
            want("sda1", "in_use", "/dev/disk/by-partlabel/dup")
        );
        assert_eq!(
            resolved(&v, "fstab", 1),
            want("sda2", "mounted", "/dev/disk/by-label/data")
        );
        assert_eq!(
            resolved(&v, "fstab", 3),
            want("sda2", "mounted", "/dev/disk/by-label/data")
        );
        assert_eq!(
            resolved(&v, "crypttab", 0),
            want("sda1", "in_use", "/dev/disk/by-partlabel/dup")
        );
        // Offline, both records claim the links; sda's at lvm2's -100.
        let t = duplicate_names_tree(Links::BothClaim);
        t.file("/run/udev/data/b8:1", "S:disk/by-partlabel/dup\nL:-100\n")
            .file("/run/udev/data/b8:2", "S:disk/by-label/data\nL:-100\n");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        assert_eq!(
            resolved(&v, "fstab", 1),
            want("sdb2", "udev_link", "/dev/disk/by-label/data")
        );
    }

    /// cnames-2 review: a dd clone of the system disk plugged in after
    /// boot (sdb: the same filesystem UUID, label and PARTUUID) takes
    /// udev's links, but the device mounted at the entry's own mount point
    /// is the one it names, and else the only mounted one; only with
    /// several mounted and none at the entry's mount point does the link
    /// settle it.
    #[test]
    fn a_hot_plugged_clone_does_not_take_the_mounted_device() {
        const UUID: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
        const PARTUUID: &str = "cafe0000-0000-4000-8000-000000000001";
        let tree = |both_mounted: bool| {
            let t = crate::testutil::Tree::new("dup-names-clone-plugged");
            for (disk, maj) in [("sda", 8), ("sdb", 65)] {
                let img = named_gpt(8192, &["root"], &[(1, ext4_labelled("root"))]);
                named_disk(&t, disk, maj, &img, 1);
            }
            t.symlink(&format!("/dev/disk/by-uuid/{UUID}"), "../../sdb1")
                .symlink("/dev/disk/by-label/root", "../../sdb1")
                .symlink(&format!("/dev/disk/by-partuuid/{PARTUUID}"), "../../sdb1")
                .symlink("/dev/disk/by-partlabel/root", "../../sdb1")
                .file(
                    "/etc/fstab",
                    format!(
                        "UUID={UUID} / ext4 defaults 0 1\nLABEL=root /alt ext4 noauto 0 0\nPARTUUID={PARTUUID} /p ext4 noauto 0 0\n/dev/disk/by-partlabel/root /q ext4 noauto 0 0\nLABEL=root /mnt/clone ext4 noauto 0 0\n"
                    ),
                )
                .file(
                    "/proc/self/mountinfo",
                    if both_mounted {
                        "36 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n37 36 65:1 / /mnt/clone rw,relatime shared:2 - ext4 /dev/sdb1 rw\n"
                    } else {
                        "36 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n"
                    },
                );
            t
        };
        let want = |dev: &str, by: &str, link: &str| {
            (
                Some(dev.to_string()),
                format!(r#"{{"devices":["sda1","sdb1"],"picked_by":"{by}","link":"{link}"}}"#),
            )
        };
        let by_uuid = format!("/dev/disk/by-uuid/{UUID}");
        let by_partuuid = format!("/dev/disk/by-partuuid/{PARTUUID}");
        // Only sda1 mounted (at /): every entry names it.
        let t = tree(false);
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        assert_eq!(
            [0, 1, 2, 3, 4].map(|i| resolved(&v, "fstab", i)),
            [
                want("sda1", "mounted", &by_uuid),
                want("sda1", "mounted", "/dev/disk/by-label/root"),
                want("sda1", "mounted", &by_partuuid),
                want("sda1", "mounted", "/dev/disk/by-partlabel/root"),
                want("sda1", "mounted", "/dev/disk/by-label/root"),
            ],
            "{}",
            v.pretty()
        );
        // The backup sources go by the same device: / is sda1's.
        assert!(
            !v.pretty().contains("\"resolves_to\": \"sdb1\""),
            "{}",
            v.pretty()
        );
        // Both mounted: each at its own entry's mount point wins; elsewhere
        // udev's link.
        let t = tree(true);
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
        assert_eq!(
            [0, 1, 4].map(|i| resolved(&v, "fstab", i)),
            [
                want("sda1", "mounted", &by_uuid),
                want("sdb1", "udev_link", "/dev/disk/by-label/root"),
                want("sdb1", "mounted", "/dev/disk/by-label/root"),
            ],
            "{}",
            v.pretty()
        );
    }

    /// cnames-2 review, docs/design/qubes.md's rule: a thin snapshot of
    /// dom0's root LV (another LVM device-mapper device holding the same
    /// ext4, activated after it) takes udev's by-uuid link, but fstab's
    /// UUID= names the mounted origin, whichever the dump finds first.
    #[test]
    fn a_thin_snapshot_does_not_take_the_mounted_origin() {
        const UUID: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
        for (origin, snap) in [("dm-0", "dm-1"), ("dm-1", "dm-0")] {
            let t = crate::testutil::Tree::new("dup-names-qubes-snap");
            let fs = ext4_labelled("root");
            t.disk("dm-2", "253:2", &vec![0u8; 65536], 512)
                .file("/sys/block/dm-2/dm/name", "qubes_dom0-root--pool-tpool\n")
                .file("/sys/block/dm-2/dm/uuid", "LVM-poolpoolpoolpool-tpool\n");
            for (dm, name, uuid) in [
                (origin, "qubes_dom0-root", "LVM-originoriginorigin"),
                (snap, "qubes_dom0-root--back", "LVM-snapsnapsnapsnap"),
            ] {
                let minor = &dm[3..];
                t.disk(dm, &format!("253:{minor}"), &fs, 512)
                    .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
                    .file(&format!("/sys/block/{dm}/dm/uuid"), format!("{uuid}\n"))
                    .file(&format!("/sys/block/{dm}/slaves/dm-2"), "")
                    .file(&format!("/sys/block/dm-2/holders/{dm}"), "");
            }
            let minor = &origin[3..];
            t.symlink(
                &format!("/dev/disk/by-uuid/{UUID}"),
                &format!("../../{snap}"),
            )
            .file("/etc/fstab", format!("UUID={UUID} / ext4 defaults 0 1\n"))
            .file(
                "/proc/self/mountinfo",
                format!("36 1 253:{minor} / / rw,relatime shared:1 - ext4 /dev/mapper/qubes_dom0-root rw\n"),
            );
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let v = build_only(&s, None, "2026-12-04T00:00:00Z", &[]);
            assert_eq!(
                resolved(&v, "fstab", 0),
                (
                    Some(origin.to_string()),
                    format!(
                        r#"{{"devices":["dm-0","dm-1"],"picked_by":"mounted","link":"/dev/disk/by-uuid/{UUID}"}}"#
                    )
                ),
                "origin {origin}: {}",
                v.pretty()
            );
        }
    }

    /// An fstab, crypttab or dmcrypt that is there but can't be read (here a
    /// folder) is warned of by name, with the reason; a missing one isn't.
    #[test]
    fn a_table_that_cant_be_read_is_warned_of() {
        let warnings = |unreadable: Option<&str>| {
            let t = crate::testutil::Tree::new("unreadable-tab");
            t.file("/etc/issue", "");
            if let Some(f) = unreadable {
                t.dir(f);
            }
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let v = build_only(&s, None, "2026-12-28T00:00:00Z", &[]);
            let w = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
            w.filter_map(Value::as_str)
                .filter(|w| w.starts_with("/etc/") && w.contains(" can't be read ("))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(warnings(None), [""; 0]);
        for (file, says) in [
            ("/etc/fstab", "which file systems the system mounts"),
            ("/etc/crypttab", "which encrypted devices the system opens"),
            ("/etc/conf.d/dmcrypt", "which encrypted devices the system opens"),
        ] {
            let w = warnings(Some(file));
            assert_eq!(w.len(), 1, "{w:?}");
            assert!(w[0].starts_with(&format!("{file} can't be read (Is a directory")), "{w:?}");
            assert!(w[0].contains(&format!("so this dump doesn't say {says} when it starts: a restore can't check")), "{w:?}");
        }
    }

    /// A LUKS2 header whose JSON area can't be read: the dump has none of
    /// what it says, so it warns (only `json_error` said it).
    #[test]
    fn a_leftover_luks2_copy_on_a_used_device_is_not_warned_of() {
        // A partition that was LUKS2, its first copy written over since.
        let said = |files: &[(&str, &str)], what: &str| {
            let mut img = vec![0u8; 8 * 512];
            img.extend_from_slice(&crate::luksheader::sample::backup(
                "a3a3a3a3-0000-4000-8000-000000000003",
                &crate::luksheader::sample::json(1 << 20, 256 << 10),
                true,
            ));
            img[8 * 512..8 * 512 + 4096].fill(0x5a);
            let sectors = img.len() as u64 / 512 - 8;
            let t = crate::testutil::Tree::new("luks2-leftover");
            t.disk("sda", "8:0", &img, 512)
                .partition("sda", "sda1", "8:1", 1, 8, sectors, &img);
            for (file, text) in files {
                t.file(file, *text);
            }
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            build_only(&s, None, "2026-12-22T00:00:00Z", &[])
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|w| w.contains(what))
                .count()
        };
        let warned = |file: &str, text: &str| said(&[(file, text)], "old LUKS2 header copy");
        assert_eq!(warned("/etc/issue", ""), 1);
        assert_eq!(warned("/etc/crypttab", "swap /dev/sda1 /dev/urandom swap\n"), 0);
        assert_eq!(warned("/etc/crypttab", "data /dev/sda1 none luks\n"), 1);
        assert_eq!(warned("/etc/conf.d/dmcrypt", "swap=swap\nsource='/dev/sda1'\n"), 0);
        assert_eq!(warned("/etc/fstab", "/dev/sda1 /x ext4 noauto 0 0\n"), 0);
        assert_eq!(warned("/proc/swaps", "Filename Type Size Used Priority\n/dev/sda1 partition 1024 0 -2\n"), 0);
        assert_eq!(warned("/sys/block/sda/sda1/holders/dm-0", ""), 0);
        // Its open LUKS2 mapping, by the dm uuid: the container.
        for (uuid, n) in [
            ("CRYPT-LUKS2-a3a3a3a3000040008000000000000003-data", 1),
            ("CRYPT-LUKS2-b3a3a3a3000040008000000000000003-data", 0),
            ("CRYPT-PLAIN-data", 0),
        ] {
            let files = [
                ("/sys/block/sda/sda1/holders/dm-0", ""),
                ("/sys/block/dm-0/dev", "253:0"),
                ("/sys/block/dm-0/size", "1024"),
                ("/sys/block/dm-0/slaves/sda1", ""),
                ("/sys/block/dm-0/dm/name", "data"),
                ("/sys/block/dm-0/dm/uuid", uuid),
            ];
            assert_eq!(said(&files, "sda1: the first copy of its LUKS2 header is gone"), n, "{uuid}");
            assert_eq!(said(&files, "old LUKS2 header copy"), 0, "{uuid}");
            let lost = "sda1: a LUKS2 mapping (dm-0) is open on it, but this dump doesn't know sda1 for a LUKS container";
            assert_eq!(said(&files, lost), usize::from(uuid.starts_with("CRYPT-LUKS2-b")), "{uuid}");
            // Its header elsewhere, by crypttab or dmcrypt: said so, with no
            // word of a repair or of a mapping that may not open again.
            for (file, text) in [
                ("/etc/crypttab", "data /dev/sda1 none luks,header=/boot/h.img\n"),
                ("/etc/conf.d/dmcrypt", "target=data\nsource='/dev/sda1'\nheader='/boot/h.img'\n"),
            ] {
                let files: Vec<(&str, &str)> = files.iter().copied().chain([(file, text)]).collect();
                let luks = usize::from(uuid.starts_with("CRYPT-LUKS2"));
                assert_eq!(said(&files, "sda1: the container on it (data, open) has its LUKS header elsewhere (header=/boot/h.img)"), luks, "{uuid} {file}");
                assert_eq!(said(&files, "may not open again") + said(&files, "the first copy of"), 0, "{uuid} {file}");
            }
            // A name device-mapper escapes, which crypttab has as it is.
            let named = [
                ("/sys/block/dm-0/dm/name", r"donn\xc3\xa9es"),
                (
                    "/etc/crypttab",
                    "donn\u{e9}es /dev/sda1 none luks,header=/boot/h.img\n",
                ),
            ];
            let files: Vec<(&str, &str)> = files.into_iter().chain(named).collect();
            let luks = usize::from(uuid.starts_with("CRYPT-LUKS2"));
            assert_eq!(
                said(
                    &files,
                    "sda1: the container on it (donn\u{e9}es, open) has its LUKS header elsewhere (header=/boot/h.img)"
                ),
                luks,
                "{uuid}"
            );
        }
    }

    #[test]
    fn unreadable_luks2_metadata_is_warned_of() {
        let warned_of = |bad: &[usize], open: bool| {
            let mut luks = crate::luksheader::sample::backup(
                "a3a3a3a3-0000-4000-8000-000000000003",
                &crate::luksheader::sample::json(1 << 20, 256 << 10),
                true,
            );
            for &at in bad {
                luks[at] = b'x';
            }
            let mut img = vec![0u8; 8 * 512];
            img.extend_from_slice(&luks);
            img.resize(img.len().next_multiple_of(512), 0);
            let sectors = img.len() as u64 / 512 - 8;
            let t = crate::testutil::Tree::new("luks2-unreadable");
            t.disk("sda", "8:0", &img, 512)
                .partition("sda", "sda1", "8:1", 1, 8, sectors, &img);
            if open {
                t.file("/sys/block/sda/sda1/holders/dm-0", "");
            }
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            build_only(&s, None, "2026-12-22T00:00:00Z", &[])
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|w| w.contains("LUKS2 header's metadata"))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let warned = |bad: bool, open: bool| warned_of(if bad { &[4096] } else { &[] }, open);
        assert!(warned(false, true).is_empty());
        let w = warned(true, true);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with(
                "sda1: its LUKS2 header's metadata can't be read (unexpected character at 0)"
            ) && w[0].contains("(its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards))")
                && w[0].contains("refuses this layout;")
                // Where the sizes can't be told, load takes no flag.
                && w[0].contains("--accept-luks-defaults sda1 can make it with cryptsetup's defaults only where")
                && w[0].contains("--keep-luks-header sda1")
                && w[0].contains("check that header (cryptsetup luksDump)")
                && w[0].contains("backed up as usual"),
            "{w:?}"
        );
        // Not open: load makes no container, and no file of it is there.
        let w = warned(true, false);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].contains("nothing in it is backed up")
                && !w[0].contains("--accept-luks-defaults")
                && !w[0].contains("as usual"),
            "{w:?}"
        );
        // The second copy damaged too: no cryptsetup command, open or not.
        let second = 16384 + 4096;
        for (open, want) in [(true, "neither copy of that header is whole: keep the container open and don't reboot"), (false, "neither copy of that header is whole, so it doesn't open without a backup")] {
            let w = warned_of(&[4096, second], open);
            assert_eq!(w.len(), 1, "{w:?}");
            assert!(w[0].contains(want) && !w[0].contains("luksDump") && !w[0].contains("--keep-luks-header"), "{w:?}");
        }
        // A kept header is written back whole: nothing to say.
        let dev = crate::json::parse(
            r#"{"name":"sda1","holders":["dm-0"],"content":{"type":"crypto_LUKS","version":"2","json_error":"x"}}"#,
        )
        .unwrap();
        let kept = crate::json::parse(r#"{"device":"sda1","file":"f"}"#).unwrap();
        let t = crate::testutil::Tree::new("luks2-kept");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        warn_unbuildable(&s, &[std::slice::from_ref(&dev)], &[kept], &[]);
        assert_eq!(s.warnings(), Vec::<String>::new());
        warn_unbuildable(&s, &[&[dev]], &[], &[]);
        assert_eq!(s.warnings().len(), 1);
    }

    /// What `warn_unbuildable` marks as refused by load, with the option
    /// that answers it only where load takes it.
    #[test]
    fn unbuildable_marks() {
        let fstab = mounts::parse_fstab("/dev/sdz /rt xfs noauto 0 0\n");
        let named = [(&fstab[0], Some("sdz".to_string()))];
        const UUID: &str = "11111111-2222-3333-4444-555555555555";
        // The files of kept headers: one that can be read, one that can't.
        let t = crate::testutil::Tree::new("unbuildable-marks");
        let good = crate::luksheader::sample::backup(
            UUID,
            &crate::luksheader::sample::json(16 << 20, 16 << 20),
            false,
        );
        t.file("/run/k/good", &good)
            .file("/run/k/bad", &good[..4096]);
        let marks_kept = |disk: &str, dm: &str, file: Option<&str>| {
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let kept: Vec<Value> = file
                .map(|f| {
                    let h =
                        format!(r#"{{"device":"sda1","file":"{f}","written_to":"/run/k/{f}"}}"#);
                    crate::json::parse(&h).unwrap()
                })
                .into_iter()
                .collect();
            let [disk, dm] = [disk, dm].map(|x| crate::json::parse(x).unwrap());
            let sec = |v: &Value| v.as_array().unwrap().to_vec();
            warn_unbuildable(&s, &[&sec(&disk), &[], &sec(&dm)], &kept, &named);
            s.restore_refused()
                .unwrap_or_default()
                .iter()
                .map(|r| r.get_str("accept").map(str::to_string))
                .collect::<Vec<_>>()
        };
        let marks = |disk: &str, dm: &str| marks_kept(disk, dm, None);
        // An unread LUKS2 header: the opened container's size tells where
        // its data begins, or it doesn't.
        let luks = r#"[{"name":"sda","partitions":[{"name":"sda1","size_bytes":1073741824,"holders":["dm-0"],
            "content":{"type":"crypto_LUKS","version":"2","uuid":"11111111-2222-3333-4444-555555555555","json_error":"x"}}]}]"#;
        let dm = |size: u64| {
            format!(
                r#"[{{"name":"dm-0","size_bytes":{size},"logical_sector_size":512,"slaves":["sda1"],
                "dm":{{"target":"crypt","crypt_type":"LUKS2","luks_uuid":"{UUID}"}}}}]"#
            )
        };
        assert_eq!(
            marks(luks, &dm((1 << 30) - (16 << 20))),
            [Some("--accept-luks-defaults".to_string())]
        );
        assert_eq!(marks(luks, &dm(1 << 30)), [None]);
        // Its header kept: refused all the same when the file can't be read.
        let open = dm((1 << 30) - (16 << 20));
        assert_eq!(marks_kept(luks, &open, Some("good")), []);
        assert_eq!(
            marks_kept(luks, &open, Some("bad")),
            [Some("--accept-luks-defaults".to_string())]
        );
        // bcache and an XFS with a realtime section, but not as a leftover
        // under an MBR table, which load doesn't make.
        for content in [
            r#"{"type":"bcache"}"#,
            r#"{"type":"xfs","realtime_blocks":5}"#,
        ] {
            let disk = |table: &str, holders: &str| {
                format!(
                    r#"[{{"name":"sda","holders":{holders},"partition_table":{{"type":"{table}"}},
                    "content":{content},"partitions":[{{"name":"sda1"}}]}}]"#
                )
            };
            assert_eq!(marks(&disk("dos", "[]"), "[]"), [], "{content}");
            assert_eq!(
                marks(&disk("dos", r#"["bcache0"]"#), "[]"),
                [None],
                "{content}"
            );
            let part = format!(
                r#"[{{"name":"sda","partitions":[{{"name":"sda1","content":{content}}}]}}]"#
            );
            assert_eq!(marks(&part, "[]"), [None], "{content}");
            // fstab names the whole disk, so load doesn't take it for a
            // leftover.
            let by_fstab = disk("dos", "[]").replacen("\"sda\"", "\"sdz\"", 1);
            assert_eq!(marks(&by_fstab, "[]"), [None], "{content}");
            // An LV, and one that is a raw volume.
            let lv = |raw: &str| format!(r#"[{{"name":"dm-3","content":{content}{raw}}}]"#);
            assert_eq!(marks("[]", &lv("")), [None], "{content}");
            assert_eq!(
                marks("[]", &lv(r#","raw_volume":{"why":"x"}"#)),
                [],
                "{content}"
            );
            // Nor on a partition of the raw volume, a guest's disk.
            let guest = |raw: &str| {
                format!(r#"[{{"name":"dm-3"{raw},"partitions":[{{"name":"dm-4","content":{content}}}]}}]"#)
            };
            assert_eq!(marks("[]", &guest("")), [None], "{content}");
            assert_eq!(marks("[]", &guest(r#","raw_volume":{"why":"x"}"#)), [], "{content}");
            // Nor is one marked on the other devices load makes nothing on:
            // a raw partition, a ZFS volume, its partition, a thin pool's
            // own device.
            let raw = part.replacen("\"content\"", r#""raw_partition":{"image":"x"},"content""#, 1);
            assert_eq!(marks(&raw, "[]"), [], "{content}");
            let zvol = r#""name":"zd0","links":["/dev/zvol/tank/vm"]"#;
            for d in [
                part.replacen(r#""name":"sda""#, zvol, 1),
                format!(r#"[{{{zvol},"content":{content}}}]"#),
            ] {
                assert_eq!(marks(&d, "[]"), [], "{d}");
            }
            for (layer, want) in [("tdata", vec![]), ("real", vec![None])] {
                let d = lv(&format!(r#","dm":{{"target":"linear","vg":"g","lv_layer":"{layer}"}}"#));
                assert_eq!(marks("[]", &d), want, "{d}");
            }
        }
    }

    /// An XFS of one whole allocation group of 1 GiB and a last one of 10
    /// MiB, as `xfs_growfs` leaves it: mkfs.xfs leaves the last out and
    /// refuses the one left, unless fstests' variables are set for its size
    /// or log (load's `xfs_short_last_group`; commands.rs
    /// `xfs_one_group_left`).  The dump says load refuses it; two whole
    /// groups and the stub, or a log under 64 MiB, it doesn't.  Nor a last
    /// group of 16 MiB, which mkfs.xfs makes, but a log that doesn't fit it
    /// (F4 of 904f1d11's review: silent; load/sizes.rs `warn`).
    #[test]
    fn an_xfs_of_one_group_and_a_short_last_one_is_warned_of() {
        let warned = |blocks: u64, log: u64, internal: bool| {
            let dev = crate::json::parse(&format!(
                r#"{{"name":"sda1","content":{{"type":"xfs","block_size":4096,"blocks":{blocks},"ag_count":{},"ag_blocks":262144,"log_blocks":{log},"log_internal":{internal}}}}}"#,
                blocks.div_ceil(262_144)
            ))
            .unwrap();
            let t = crate::testutil::Tree::new("xfs-short-group");
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            warn_unbuildable(&s, &[std::slice::from_ref(&dev)], &[], &[]);
            let layout = Obj::new().set("storage", Obj::new().set("disks", vec![dev])).build();
            crate::load::sizes::warn(&s, &layout);
            // Each one marked as what a restore refuses, no option past it.
            let marks = s.restore_refused().unwrap_or_default();
            assert_eq!(marks.len(), s.warnings().len());
            assert!(marks.iter().all(|r| r.get_str("accept").is_none()), "{marks:?}");
            s.warnings()
        };
        assert_eq!(
            warned(262_144 + 2560, 16384, true),
            ["sda1 holds an XFS of one allocation group of 1 GiB (262144 blocks) and a last one of 10 MiB (2560 blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place): mkfs.xfs leaves that group out and refuses the one left, so bko-holt load refuses to restore this filesystem; its files are backed up as usual"]
        );
        // An external log of any size is no reason for the variables.
        assert_eq!(warned(262_144 + 2560, 2560, false).len(), 1);
        for (blocks, log) in [(262_144 + 2560, 2560), (2 * 262_144 + 2560, 16384), (262_144 + 4096, 2560)] {
            assert_eq!(warned(blocks, log, true), Vec::<String>::new(), "{blocks}, log {log}");
        }
        let w = warned(262_144 + 4096, 16384, true);
        assert!(
            w.len() == 1
                && w[0].starts_with("sda1: the dump's xfs has an internal log of log_blocks 16384, more than the ")
                && w[0].contains("blocks past the headers of group 1 of 2")
                && w[0].ends_with("; bko-holt load refuses this layout; its files are backed up as usual"),
            "{w:?}"
        );
    }

    /// The whole dump marks an XFS whose internal log load refuses
    /// (load/sizes.rs `warn`), and one with mkfs.xfs's own log not; and each,
    /// here of 1 GiB on a disk of a few KiB, for its size.
    #[test]
    fn a_dump_marks_an_xfs_whose_log_load_refuses() {
        for (log, n) in [(16384u32, 0), (65530, 1)] {
            let mut img = probe::xfs::sample::image("data");
            img[96..100].copy_from_slice(&log.to_be_bytes());
            let t = crate::testutil::Tree::new("xfs-log-mark");
            t.disk("vdb", "253:16", &img, 512).file("/proc/self/mountinfo", "");
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let v = build_only(&s, None, "2026-12-24T00:00:00Z", &[]);
            let marks = |starts: &str| {
                let m = v.arr_at(&["restore_refused"]).iter().filter_map(|m| m.get_str("text"));
                m.filter(|m| m.starts_with(starts)).count()
            };
            let got = (
                marks("vdb: the dump's xfs has an internal log of log_blocks 65530, more than the "),
                marks("vdb: the dump's xfs is 1 GiB (1073741824 bytes), bigger than vdb itself, "),
            );
            assert_eq!(got, (n, 1), "{log}: {}", v.at(&["warnings"]).unwrap().compact());
        }
    }

    /// fstab's UUID= and LABEL= of a filesystem no probe knows (`ReiserFS`
    /// here) resolve by udev's record, mounted or not, so the dump warns of
    /// them as fstab's (load/unrecognised.rs).  Two with one name: neither.
    #[test]
    fn unprobed_tags_resolve_by_udev() {
        let t = crate::testutil::Tree::new("unprobed-tags");
        t.disk("sda", "8:0", &[0u8; 8192], 512)
            .partition("sda", "sda1", "8:1", 1, 2, 8, &[0u8; 8192])
            .partition("sda", "sda2", "8:2", 2, 10, 8, &[0u8; 8192])
            .partition("sda", "sda3", "8:3", 3, 18, 8, &[0u8; 8192])
            .partition("sda", "sda4", "8:4", 4, 26, 8, &[0u8; 8192])
            .file("/run/udev/data/b8:1", "E:ID_FS_TYPE=reiserfs\nE:ID_FS_UUID=aaaa-01\n")
            .file("/run/udev/data/b8:2", "E:ID_FS_TYPE=udf\nE:ID_FS_LABEL_ENC=old\\x20data\n")
            .file("/run/udev/data/b8:3", "E:ID_FS_UUID=bbbb-02\n")
            .file("/run/udev/data/b8:4", "E:ID_FS_UUID=bbbb-02\n")
            .file(
                "/etc/fstab",
                "UUID=AAAA-01 /data reiserfs noauto 0 0\nLABEL=old\\040data /old udf noauto 0 0\nUUID=bbbb-02 /two reiserfs noauto 0 0\n",
            );
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build_only(&s, None, "2026-12-07T00:00:00Z", &[]);
        assert_eq!(
            [0, 1, 2].map(|i| resolved(&v, "fstab", i).0),
            [Some("sda1".to_string()), Some("sda2".to_string()), None],
            "{}",
            v.pretty()
        );
        let w: Vec<&str> = v
            .get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|w| w.contains("nothing bko-holt recognises"))
            .collect();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            w[0].starts_with("sda1: ") && w[0].contains("fstab mounts /data (reiserfs)"),
            "{w:?}"
        );
    }

    /// A laptop dumped from itself with a backup drive (sda, mounted at
    /// /mnt/backup) and a stick (sdb, serial STICK1, active swap on it)
    /// plugged in.  --exclude-disk of either, by any form of its name, is
    /// --only-disk of the rest: the same disks chosen, the same report.  A
    /// disk the system needs is refused, by either flag; swap only by
    /// --exclude-disk.
    #[test]
    fn exclude_disk_is_only_disk_of_the_rest() {
        let t = crate::testutil::Tree::new("exclude-disk");
        t.disk("nvme0n1", "259:0", &[0u8; 8192], 512)
            .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2, 8, &[0u8; 8192])
            .disk("sda", "8:0", &[0u8; 8192], 512)
            .partition("sda", "sda1", "8:1", 1, 2, 8, &[0u8; 8192])
            .disk("sdb", "8:16", &[0u8; 8192], 512)
            .file("/sys/block/sdb/device/serial", "STICK1\n")
            .symlink("/dev/disk/by-id/usb-Backup_Drive-0:0", "../../sda");
        t.file(
            "/proc/self/mountinfo",
            "26 1 259:1 / / rw - ext4 /dev/nvme0n1p1 rw\n27 26 8:1 / /mnt/backup rw - ext4 /dev/sda1 rw\n",
        )
        .file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb\tpartition\t4\t0\t-2\n",
        );
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let choose = |only: &[&str], exclude: &[&str]| choose_disks(&s, &v(only), &v(exclude)).map(|c| c.0);
        assert_eq!(
            whole_disks(&s),
            [
                ("nvme0n1".to_string(), v(&[])),
                ("sda".to_string(), v(&[])),
                ("sdb".to_string(), v(&["STICK1"])),
            ]
        );
        // The backup drive by kernel name, /dev path and by-id link.
        for sda in ["sda", "/dev/sda", "/dev/disk/by-id/usb-Backup_Drive-0:0"] {
            assert_eq!(choose(&["nvme0n1", "sdb"], &[]), choose(&[], &[sda]), "{sda}");
            assert_eq!(choose(&[], &[sda]), Ok(v(&["nvme0n1", "sdb"])));
        }
        // Both flags: --only-disk's less --exclude-disk's.
        assert_eq!(choose(&["nvme0n1", "sda"], &["sda"]).unwrap_err(), "sda is named by both --only-disk and --exclude-disk; give it to one of them");
        // The report of the one is the report of the other, without the
        // backup drive among the disks, or its mount among what's backed up.
        let report = |only: &[String]| build_only(&s, None, "2026-12-05T00:00:00Z", only);
        let by_only = report(&v(&["nvme0n1", "sdb"]));
        // (Not the whole report: its mounts carry the live usage of the
        // host's own /, which moves between two reads.)
        let by_exclude = report(&choose(&[], &["sda"]).unwrap());
        for sect in ["topology", "disks", "backup_sources", "swaps"] {
            let at = |v: &Value| v.at(&["storage", sect]).map(Value::pretty);
            assert_eq!(at(&by_exclude), at(&by_only), "{sect}");
        }
        let names = |v: &Value, sect: &str, key: &str| -> Vec<String> {
            v.at(&["storage", sect])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get(key).and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert_eq!(names(&by_only, "disks", "name"), ["nvme0n1", "sdb"]);
        assert!(!names(&by_only, "backup_sources", "path").contains(&"/mnt/backup".to_string()));
        let all = report(&[]);
        assert_eq!(names(&all, "disks", "name"), ["nvme0n1", "sda", "sdb"]);
        assert!(names(&all, "backup_sources", "path").contains(&"/mnt/backup".to_string()));
        // These partitions hold nothing: each mounted one is warned of, by
        // the report that has its disk (load/unrecognised.rs).
        let warns = |v: &Value, dev: &str| {
            let start = format!("{dev}: nothing bko-holt recognises is on it");
            v.get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|w| w.starts_with(&start))
        };
        assert!(warns(&all, "sda1") && warns(&all, "nvme0n1p1"));
        assert!(!warns(&by_only, "sda1") && warns(&by_only, "nvme0n1p1"));
        // The swap is the stick's: --exclude-disk refuses it, --only-disk
        // leaves it out without a word, as before.
        assert_eq!(
            choose(&[], &["STICK1"]).unwrap_err(),
            "--exclude-disk sdb: the system being dumped needs this disk (swap on sdb is active), so it can't be left out"
        );
        assert_eq!(choose(&["nvme0n1"], &[]), Ok(v(&["nvme0n1"])));
        // / is on nvme0n1: refused by either flag.
        assert_eq!(
            choose(&[], &["nvme0n1"]).unwrap_err(),
            "--exclude-disk nvme0n1: the system being dumped needs this disk (/ is mounted from nvme0n1p1), so it can't be left out"
        );
        assert_eq!(
            choose(&["sda"], &[]).unwrap_err(),
            "--only-disk leaves out nvme0n1, which the system being dumped needs (/ is mounted from nvme0n1p1): name it too"
        );
        // Every disk left out.
        assert_eq!(
            choose(&[], &["nvme0n1", "sda", "sdb"]).unwrap_err(),
            "--exclude-disk leaves no disk here to dump"
        );
        // Names that are no whole disk here.
        assert!(choose(&[], &["sda1"]).unwrap_err().contains("names partition sda1; give its disk, sda"));
        assert!(choose(&["sdz"], &[]).unwrap_err().starts_with("--only-disk sdz: no whole disk here"));
    }

    /// An `NVMe` drive the kernel drives by native multipath: its path is a
    /// whole disk too (nvme0c0n1), hidden, with the drive's serial, which
    /// names the disk the kernel shows.
    #[test]
    fn a_hidden_nvme_path_is_no_second_disk() {
        let t = crate::testutil::Tree::new("hidden-path");
        t.disk("nvme0c0n1", "259:0", &[0u8; 8192], 512)
            .file("/sys/block/nvme0c0n1/hidden", "1\n")
            .file("/sys/block/nvme0c0n1/device/serial", "NV1\n")
            .disk("nvme0n1", "259:1", &[0u8; 8192], 512)
            .file("/sys/block/nvme0n1/hidden", "0\n")
            .file("/sys/block/nvme0n1/device/serial", "NV1\n");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        assert_eq!(
            choose_disks(&s, &["NV1".to_string()], &[]).map(|c| c.0),
            Ok(vec!["nvme0n1".to_string()])
        );
    }

    /// A PV of a volume group with an active LV, and / on an md array with
    /// a member on the disk: needed, through the stack.
    #[test]
    fn needed_through_lvm_and_md() {
        let t = crate::testutil::Tree::new("needed-stack");
        let pv = probe::lvm::sample::pv(512, 1 << 20);
        let vgid = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
        t.disk("sda", "8:0", &[0u8; 8192], 512)
            .partition("sda", "sda1", "8:1", 1, 2, 8, &[0u8; 8192])
            .file("/sys/block/sda/sda1/holders/md0", "")
            .disk("sdb", "8:16", &[0u8; 8192], 512)
            .partition("sdb", "sdb1", "8:17", 1, 2, 8, &[0u8; 8192])
            .file("/sys/block/sdb/sdb1/holders/md0", "")
            .disk("md0", "9:0", &[0u8; 8192], 512)
            .file("/sys/block/md0/slaves/sda1", "")
            .file("/sys/block/md0/slaves/sdb1", "")
            .disk("sdc", "8:32", &pv, 512)
            .file("/sys/block/sdc/holders/dm-1", "")
            .disk("dm-1", "253:1", &[0u8; 8192], 512)
            .file("/sys/block/dm-1/dm/name", "vg0-data\n")
            .file("/sys/block/dm-1/dm/uuid", format!("LVM-{vgid}d4t400aaaabbbbccccddddeeeeffffff\n"))
            .file("/sys/block/dm-1/slaves/sdc", "")
            .disk("sdd", "8:48", &[0u8; 8192], 512);
        t.file("/proc/self/mountinfo", "26 1 9:0 / / rw - ext4 /dev/md0 rw\n");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let why = needed_by_system(&s, &v(&["sdb", "sdc", "sdd"]), true);
        assert_eq!(
            why,
            vec![
                ("sdb".to_string(), "/ is mounted from md0".to_string()),
                (
                    "sdc".to_string(),
                    "sdc is a PV of volume group vg0, which has active LVs".to_string()
                ),
            ]
        );
    }

    /// An md array `source open` assembled from throwaway snapshots of its
    /// members (E1): the dump shows it on the members, as the installed
    /// system has it, and neither the snapshots nor the loop devices under
    /// their copy-on-write space; any other loop device stays.
    #[test]
    fn md_member_snapshots_are_left_out_e1() {
        let t = crate::testutil::Tree::new("md-snaps");
        t.disk("sda", "8:0", &[0u8; 8192], 512)
            .partition("sda", "sda1", "8:1", 1, 2, 8, &[0u8; 8192])
            .file("/sys/block/sda/sda1/holders/dm-3", "")
            .disk("sdb", "8:16", &[0u8; 8192], 512)
            .partition("sdb", "sdb1", "8:17", 1, 2, 8, &[0u8; 8192])
            .file("/sys/block/sdb/sdb1/holders/dm-2", "")
            .disk("md0", "9:0", &[0u8; 8192], 512)
            .file("/sys/block/md0/slaves/dm-2", "")
            .file("/sys/block/md0/slaves/dm-3", "")
            .file("/sys/block/md0/md/level", "raid1\n")
            .disk("loop10", "7:10", &[0u8; 8192], 512)
            .file("/sys/block/loop10/loop/backing_file", "/srv/x.img\n");
        for (dm, devno, m, lo, lono, slot) in [
            ("dm-2", "253:2", "sdb1", "loop8", "7:8", "1"),
            ("dm-3", "253:3", "sda1", "loop9", "7:9", "0"),
        ] {
            t.disk(dm, devno, &[0u8; 8192], 512)
                .file(&format!("/sys/block/{dm}/dm/name"), format!("bko-src-md-{m}\n"))
                .file(&format!("/sys/block/{dm}/dm/uuid"), format!("BKO-SRC-MD-{m}\n"))
                .file(&format!("/sys/block/{dm}/slaves/{m}"), "")
                .file(&format!("/sys/block/{dm}/slaves/{lo}"), "")
                .file(&format!("/sys/block/{dm}/holders/md0"), "")
                .disk(lo, lono, &[0u8; 8192], 512)
                .file(&format!("/sys/block/{lo}/holders/{dm}"), "")
                .file(
                    &format!("/sys/block/{lo}/loop/backing_file"),
                    format!("/run/bko-holt/source/bko-src-md-{m}.cow (deleted)\n"),
                )
                .file(&format!("/sys/block/md0/md/dev-{dm}/slot"), format!("{slot}\n"))
                .file(&format!("/sys/block/md0/md/dev-{dm}/state"), "in_sync\n");
        }
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = build(&s, None, "2026-12-10T00:00:00Z");
        let names = |path: &[&str]| -> Vec<String> {
            v.arr_at(path)
                .iter()
                .filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert!(names(&["storage", "dm_devices"]).is_empty());
        assert_eq!(names(&["storage", "loop_devices"]), ["loop10"]);
        let md = &v.arr_at(&["storage", "md_arrays"])[0];
        let strs = |x: Option<&Value>| -> Vec<String> {
            x.and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        assert_eq!(strs(md.get("slaves")), ["sda1", "sdb1"]);
        let members: Vec<(String, String)> = md
            .arr_at(&["md", "members"])
            .iter()
            .map(|m| {
                (
                    m.str_at(&["device"]).unwrap().to_string(),
                    m.str_at(&["slot"]).unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            members,
            [("sda1".to_string(), "0".to_string()), ("sdb1".to_string(), "1".to_string())]
        );
        for (disk, part) in [(0, "sda1"), (1, "sdb1")] {
            let p = &v.arr_at(&["storage", "disks"])[disk].arr_at(&["partitions"])[0];
            assert_eq!(p.str_at(&["name"]), Some(part));
            assert_eq!(strs(p.get("holders")), ["md0"]);
        }
    }

    /// A btrfs RAID1 root over sda2 and sdb2 (mountinfo names sda2 only);
    /// a bcachefs /home over sdc1 and sdd1 (named both, by its source), and
    /// one over sde1 and sdf1 named by sde1 alone, its devices in sysfs.
    #[test]
    fn needed_through_multi_device_filesystems() {
        let t = crate::testutil::Tree::new("needed-multi");
        for (d, n) in [("sda", 0), ("sdb", 16), ("sdc", 32), ("sdd", 48), ("sde", 64), ("sdf", 80), ("sdg", 96)] {
            t.disk(d, &format!("8:{n}"), &[0u8; 8192], 512).partition(
                d,
                &format!("{d}{}", if d == "sda" || d == "sdb" { 2 } else { 1 }),
                &format!("8:{}", n + 1),
                1,
                2,
                8,
                &[0u8; 8192],
            );
        }
        t.file("/sys/fs/btrfs/0f5e2a6c-1111-4222-8333-944455556666/devices/sda2", "")
            .file("/sys/fs/btrfs/0f5e2a6c-1111-4222-8333-944455556666/devices/sdb2", "")
            .file("/sys/fs/btrfs/features/raid1c34", "")
            .symlink("/sys/fs/bcachefs/7c1d/dev-0/block", "../../../../devices/block/sde/sde1")
            .symlink("/sys/fs/bcachefs/7c1d/dev-1/block", "../../../../devices/block/sdf/sdf1")
            .file(
                "/proc/self/mountinfo",
                "26 1 0:30 / / rw - btrfs /dev/sda2 rw\n\
                 27 26 0:31 / /home rw - bcachefs /dev/sdc1:/dev/sdd1 rw\n\
                 28 26 0:32 / /var rw - bcachefs /dev/sde1 rw\n",
            );
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let why = needed_by_system(&s, &v(&["sdb", "sdd", "sdf", "sdg"]), true);
        assert_eq!(
            why,
            vec![
                ("sdb".to_string(), "/ is on a btrfs file system with its device sdb2 there".to_string()),
                ("sdd".to_string(), "/home is on a bcachefs file system with its device sdd1 there".to_string()),
                ("sdf".to_string(), "/var is on a bcachefs file system with its device sdf1 there".to_string()),
            ]
        );
        // So --exclude-disk sdb is refused, and --only-disk sda can't leave
        // it out either.
        let e = choose_disks(&s, &[], &v(&["sdb"])).unwrap_err();
        assert!(e.starts_with("--exclude-disk sdb: the system being dumped needs this disk (/ is on a btrfs"), "{e}");
        let e = choose_disks(&s, &v(&["sda", "sdc", "sdd", "sde", "sdf"]), &[]).unwrap_err();
        assert!(e.starts_with("--only-disk leaves out sdb, which the system being dumped needs"), "{e}");
    }

    /// The LVs of a mounted bcachefs, which only its mount names, aren't
    /// among those that nothing has mounted; another's is.
    #[test]
    fn a_mounted_bcachefs_covers_its_lvs() {
        let t = crate::testutil::Tree::new("bcachefs-lvs");
        let dm: Vec<Value> = (0..3)
            .map(|n| {
                t.file(&format!("/dev/dm-{n}"), "")
                    .symlink(&format!("/dev/mapper/vg-{n}"), &format!("../dm-{n}"));
                let d = format!(r#"{{"name": "dm-{n}", "content": {{"type": "bcachefs"}}, "dm": {{"target": "lvm"}}}}"#);
                crate::json::parse(&d).unwrap()
            })
            .collect();
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let unmounted = |mountinfo: &str| -> Vec<&str> {
            let mounts = mounts::parse_mountinfo(mountinfo);
            let none = BTreeMap::new();
            let lvs = warn_unmounted(&s, &[&[], &[], &dm], &[], &[], &mounts, None, &none);
            lvs.iter().filter_map(|d| d.get_str("name")).collect()
        };
        assert_eq!(unmounted(""), ["dm-0", "dm-1", "dm-2"]);
        let both = "27 26 0:31 / /srv rw - bcachefs /dev/mapper/vg-0:/dev/mapper/vg-1 rw\n";
        assert_eq!(unmounted(both), ["dm-2"]);
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// Ubuntu's ZFS + encryption install, dumped --only-disk nvme0n1 (the
    /// Thinkpad, 26.10): its rpool's vdev is nvme0n1p1 here, and the zvol
    /// rpool/keystore (zd0, LUKS holding the pool's key) is a whole disk of
    /// its own.  The zvol stays, with its partition (zd0p1), as does the
    /// dm-0 on it; another pool's zvol (`my tank`'s zd16, on sda; udev's
    /// link has `+` for the space) goes with sda.
    #[test]
    fn only_disk_keeps_the_zvols_of_its_pools() {
        let t = crate::testutil::Tree::new("only-disk-zvol");
        let label = |pool: &str, guid: u64| {
            let cfg = crate::json::parse(&format!(
                r#"{{"version": 5000, "name": "{pool}", "state": 0, "txg": 4, "pool_guid": {guid}, "top_guid": 1, "guid": 1, "vdev_children": 1,
                    "vdev_tree": {{"type": "disk", "id": 0, "guid": 1, "path": "/dev/x", "whole_disk": 0, "ashift": 12}}}}"#
            ))
            .unwrap();
            let mut img = vec![0u8; 8 << 20];
            img[1 << 20..5 << 20].copy_from_slice(&probe::zfs::pack::vdev(4 << 20, &cfg));
            img
        };
        let (nvme, sda) = (label("rpool", 777), label("my tank", 888));
        t.disk("nvme0n1", "259:0", &nvme, 512).partition(
            "nvme0n1",
            "nvme0n1p1",
            "259:1",
            1,
            2048,
            8192,
            &nvme,
        );
        t.disk("sda", "8:0", &sda, 512)
            .partition("sda", "sda1", "8:1", 1, 2048, 8192, &sda);
        t.disk("zd0", "230:0", &[0u8; 8192], 512)
            .partition("zd0", "zd0p1", "230:1", 1, 2, 8, &[0u8; 8192])
            .file("/run/udev/data/b230:0", "S:zvol/rpool/keystore\n");
        t.disk("zd16", "230:16", &[0u8; 8192], 512)
            .file("/run/udev/data/b230:16", "S:zvol/my+tank/vol\n");
        t.disk("dm-0", "252:0", &[0u8; 8192], 512)
            .file("/sys/block/dm-0/slaves/zd0p1", "")
            .file("/sys/block/dm-0/dm/name", "keystore-rpool");
        t.file("/proc/self/mountinfo", "");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let names = |only: &[&str], sect: &str| -> Vec<String> {
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            let v = build_only(&s, None, "2026-11-18T00:00:00Z", &only);
            v.at(&["storage", sect])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert_eq!(names(&[], "disks"), ["nvme0n1", "sda", "zd0", "zd16"]);
        assert_eq!(names(&["nvme0n1"], "disks"), ["nvme0n1", "zd0"]);
        assert_eq!(names(&["nvme0n1"], "dm_devices"), ["dm-0"]);
        // No pool is imported here (no zpool answers, no ZFS is mounted): each
        // of the disks dumped is one load refuses, and marked so, not the pool
        // of a disk left out.
        for (only, pools) in [(&["nvme0n1"][..], &["rpool"][..]), (&[][..], &["rpool", "\"my tank\""][..])] {
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            let v = build_only(&s, None, "2026-11-18T00:00:00Z", &only);
            let marks: Vec<&str> = v
                .arr_at(&["restore_refused"])
                .iter()
                .filter_map(|m| Some(m.get_str("text")?.split_once(" ZFS pool ")?.1))
                .collect();
            assert_eq!(marks.len(), pools.len(), "{marks:?}");
            for (m, p) in marks.iter().zip(pools) {
                assert!(m.starts_with(&format!("{p} ")), "{m}");
            }
        }
        let v = build_only(&s, None, "2026-11-18T00:00:00Z", &["nvme0n1".to_string()]);
        let zd0 = v.at(&["storage", "disks", "1"]).unwrap();
        assert_eq!(
            zd0.at(&["partitions", "0", "name"]).and_then(Value::as_str),
            Some("zd0p1")
        );
        assert_eq!(
            zd0.at(&["links", "0"]).and_then(Value::as_str),
            Some("/dev/zvol/rpool/keystore")
        );
        assert_eq!(names(&["sda"], "disks"), ["sda", "zd16"]);
        // --exclude-disk zd0 leaves it and its partition out, though its
        // pool is kept; alone, or with --only-disk.
        let excluded = |only: &[&str], exclude: &[&str]| -> Vec<String> {
            let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
            let (keep, exclude) = choose_disks(&s, &v(only), &v(exclude)).unwrap();
            let r = build_with(&s, None, "2026-12-05T00:00:00Z", &keep, &exclude, &crate::luksheader::Options::default()).unwrap();
            r.at(&["storage", "disks"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert_eq!(excluded(&[], &["zd0"]), ["nvme0n1", "sda", "zd16"]);
        assert_eq!(excluded(&[], &["/dev/zd0"]), ["nvme0n1", "sda", "zd16"]);
        assert_eq!(excluded(&["nvme0n1"], &["zd0"]), ["nvme0n1"]);
        // A zvol whose pool udev doesn't name (no link) isn't kept.
        std::fs::remove_file(t.p("/run/udev/data/b230:0")).unwrap();
        assert_eq!(names(&["nvme0n1"], "disks"), ["nvme0n1"]);
    }

    /// What sits on left-out disks alone goes with them, as their
    /// partitions do: an opened LUKS container, an md array, a ZFS pool
    /// (a member of it gone) with its datasets and mounts, and what sits on
    /// its volumes.  An array with a member on a kept disk stays: load
    /// refuses half of one.
    #[test]
    fn only_disk_leaves_out_what_sits_on_the_others() {
        let t = crate::testutil::Tree::new("only-disk-stacks");
        for (i, d) in ["sda", "sdb", "sdc", "sdd", "sde"].into_iter().enumerate() {
            let n = 16 * i;
            t.disk(d, &format!("8:{n}"), &[0u8; 8192], 512)
                .partition(d, &format!("{d}1"), &format!("8:{}", n + 1), 1, 2, 4, &[0u8; 8192])
                .partition(d, &format!("{d}2"), &format!("8:{}", n + 2), 2, 6, 4, &[0u8; 8192]);
        }
        for (up, devno, on) in [
            ("dm-0", "253:0", &["sdb1"][..]),
            ("md0", "9:0", &["sdc1", "sdd1"][..]),
            ("md1", "9:1", &["sda2", "sdc2"][..]),
            ("dm-1", "253:1", &["md0"][..]),
            ("dm-2", "253:2", &["zd16"][..]),
        ] {
            t.disk(up, devno, &[0u8; 8192], 512);
            for s in on {
                t.file(&format!("/sys/block/{up}/slaves/{s}"), "");
            }
        }
        t.disk("zd16", "230:16", &[0u8; 8192], 512)
            .file("/run/udev/data/b230:16", "S:zvol/tank/vol\n");
        t.partition("md0", "md0p1", "259:0", 1, 2, 4, &[0u8; 8192]);
        t.file(
            "/proc/self/mountinfo",
            "26 1 8:1 / / rw - ext4 /dev/sda1 rw\n\
             27 26 253:0 / /data rw - ext4 /dev/mapper/data rw\n\
             29 26 259:0 / /srv rw - ext4 /dev/md0p1 rw\n\
             28 26 0:40 / /tank rw - zfs tank rw\n",
        );
        let run = || {
            crate::sys::FakeRunner::default()
                .with("zpool list -H -o name", "rpool\ntank\n")
                .with("zpool list -H -o name,altroot", "rpool\t-\ntank\t-\n")
                .with(
                    "zpool status -P",
                    "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\trpool  ONLINE\n\t  /dev/sda2  ONLINE\n\n\
                     \x20 pool: tank\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\ttank  DEGRADED\n\t  mirror-0  DEGRADED\n\t    /dev/sde1  ONLINE\n\t    /dev/sdz1  UNAVAIL\n",
                )
        };
        let names = |only: &[&str], at: &[&str], key: &str| -> Vec<String> {
            let s = Sys::new(t.root(), Box::new(run()), true);
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            build_only(&s, None, "2026-12-23T00:00:00Z", &only)
                .arr_at(at)
                .iter()
                .filter_map(|d| d.get_str(key).map(str::to_string))
                .collect()
        };
        let dm = ["storage", "dm_devices"];
        let md = ["storage", "md_arrays"];
        let pools = ["storage", "zfs", "tools", "imported_pools"];
        let sources = ["storage", "backup_sources"];
        assert_eq!(names(&[], &dm, "name"), ["dm-0", "dm-1", "dm-2"]);
        assert_eq!(names(&[], &md, "name"), ["md0", "md1"]);
        assert_eq!(names(&[], &pools, "name"), ["rpool", "tank"]);
        assert_eq!(names(&[], &sources, "path"), ["/", "/data", "/srv", "/tank"]);
        assert_eq!(names(&["sda"], &dm, "name"), [""; 0]);
        assert_eq!(names(&["sda"], &md, "name"), ["md1"]);
        assert_eq!(names(&["sda"], &pools, "name"), ["rpool"]);
        assert_eq!(names(&["sda"], &sources, "path"), ["/"]);
        // A disk kept keeps what is on it.
        assert_eq!(names(&["sda", "sdb"], &dm, "name"), ["dm-0"]);
        assert_eq!(names(&["sda", "sdc"], &dm, "name"), ["dm-1"]);
        assert_eq!(names(&["sda", "sdc"], &sources, "path"), ["/", "/srv"]);
        assert_eq!(names(&["sda", "sde"], &pools, "name"), ["rpool", "tank"]);
    }

    /// `backup_sources` less what isn't backed up: with --only-disk, the
    /// mounts of left-out disks (the backup drive); a key store for a ZFS
    /// encryption root that fstab doesn't mount (Ubuntu's keystore); not
    /// a file system fstab mounts that holds a key file, nor a ZFS one.
    #[test]
    fn not_backed_up_sources() {
        let src = |path: &str, device: Option<&str>, fstype: &str, source: &str| BackupSource {
            path: path.into(),
            from: Some(path.into()),
            device: device.map(str::to_string),
            fstype: fstype.into(),
            source: source.into(),
            subvol: None,
            mount: None,
            note: None,
        };
        let all = vec![
            src("/", None, "zfs", "rpool/ROOT/ubuntu"),
            src("/boot", Some("nvme0n1p2"), "ext4", "/dev/nvme0n1p2"),
            src("/etc/zfs/keys", Some("nvme0n1p5"), "ext4", "/dev/nvme0n1p5"),
            src(
                "/run/keystore/rpool",
                Some("dm-0"),
                "ext4",
                "/dev/mapper/keystore-rpool",
            ),
            src("/run/media/m/mybig512", None, "xfs", "/dev/sdb1"),
            src("/srv/nfs", None, "nfs4", "server:/srv"),
        ];
        let tools = crate::json::parse(
            r#"{"datasets": [{"name": "rpool", "encryptionroot": "rpool", "keylocation": "file:///run/keystore/rpool/system.key"},
                             {"name": "tank", "encryptionroot": "tank", "keylocation": "file:///etc/zfs/keys/tank.key"},
                             {"name": "rpool/ROOT", "encryptionroot": "rpool", "keylocation": "none"}]}"#,
        )
        .unwrap();
        let fstab_e = mounts::parse_fstab(
            "UUID=x /etc/zfs/keys ext4 defaults 0 2\nUUID=y /boot ext4 defaults 0 2\n",
        );
        let fstab: Vec<(&mounts::FstabEntry, Option<String>)> =
            fstab_e.iter().map(|e| (e, None)).collect();
        let paths = |only: bool| {
            let mut v = all.clone();
            not_backed_up(&mut v, only, &tools, &fstab);
            v.into_iter().map(|s| s.path).collect::<Vec<_>>()
        };
        assert_eq!(paths(true), ["/", "/boot", "/etc/zfs/keys", "/srv/nfs"]);
        assert_eq!(
            paths(false),
            [
                "/",
                "/boot",
                "/etc/zfs/keys",
                "/run/media/m/mybig512",
                "/srv/nfs"
            ]
        );

        // Ancestor mounts, persistent non-/run mounts, passphrase key stores,
        // and unbacked/network mounts stay in backup_sources.
        let mut edge = vec![
            src("/", None, "zfs", "rpool/ROOT/ubuntu"),
            src("/boot", Some("nvme0n1p1"), "vfat", "/dev/nvme0n1p1"),
            src("/var", Some("nvme0n1p3"), "ext4", "/dev/nvme0n1p3"),
            src("/var/keys", Some("nvme0n1p4"), "ext4", "/dev/nvme0n1p4"),
            src("/run/parent", Some("dm-1"), "ext4", "/dev/mapper/parent"),
            src("/run/parent/usb", None, "ext4", "/dev/sdb1"),
            src(
                "/run/keystore/pass",
                Some("dm-2"),
                "ext4",
                "/dev/mapper/pass",
            ),
            src("/run/nfs-keys", None, "nfs4", "server:/keys"),
        ];
        let edge_tools = crate::json::parse(
            r#"{"datasets": [
                {"name": "bpool", "encryptionroot": "bpool", "keyformat": "raw", "keylocation": "file:///boot/zfs.key"},
                {"name": "vpool", "encryptionroot": "vpool", "keyformat": "raw", "keylocation": "file:///var/keys/vpool.key"},
                {"name": "upool", "encryptionroot": "upool", "keyformat": "hex", "keylocation": "file:///run/parent/usb/upool.key"},
                {"name": "ppool", "encryptionroot": "ppool", "keyformat": "passphrase", "keylocation": "file:///run/keystore/pass/ppool.key"},
                {"name": "npool", "encryptionroot": "npool", "keyformat": "raw", "keylocation": "file:///run/nfs-keys/npool.key"}
            ]}"#,
        )
        .unwrap();
        let edge_fstab_e = mounts::parse_fstab("UUID=k /var/keys ext4 defaults 0 2\n");
        let edge_fstab: Vec<(&mounts::FstabEntry, Option<String>)> =
            edge_fstab_e.iter().map(|e| (e, None)).collect();
        not_backed_up(&mut edge, true, &edge_tools, &edge_fstab);
        let edge_paths: Vec<String> = edge.into_iter().map(|s| s.path).collect();
        assert_eq!(
            edge_paths,
            [
                "/",
                "/boot",
                "/var",
                "/var/keys",
                "/run/parent",
                "/run/keystore/pass",
                "/run/nfs-keys"
            ]
        );
    }

    /// A partition whose start can't be read: the dump warns, and has
    /// udev's word for what is on it, as for a device it can't open.  One
    /// with a bad sector elsewhere keeps what was read.
    #[test]
    fn a_read_error_is_warned_of_and_udev_asked() {
        let look = |bad: Option<u64>| {
            let t = crate::testutil::Tree::new("examine");
            let xfs = probe::xfs::sample::image("old");
            t.disk("vdb", "253:16", &xfs, 512)
                .file("/run/udev/data/b253:16", "E:ID_FS_TYPE=ext4\n");
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            if let Some(at) = bad {
                crate::bytes::fail_read(&s.p("/dev/vdb"), at);
            }
            let d = examine(&s, blockdev::scan(&s).remove(0));
            let c = content_json(&d);
            assert_eq!(c.get_str("type"), d.fs_type().as_deref());
            let of = |k: &str| c.get_str(k).map(str::to_string);
            (of("type").unwrap(), of("source"), s.warnings())
        };
        assert_eq!(look(None), ("xfs".into(), None, vec![]));
        let (kind, source, warnings) = look(Some(40_000));
        assert_eq!((kind.as_str(), source), ("xfs", None));
        assert!(
            warnings.len() == 1 && warnings[0].starts_with("/dev/vdb: can't be read at byte "),
            "{warnings:?}"
        );
        let (kind, source, warnings) = look(Some(0));
        assert_eq!((kind.as_str(), source.as_deref()), ("ext4", Some("udev")));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn dm_classification() {
        let mk = |name: &str, uuid: &str| {
            let t = crate::testutil::Tree::new("dmcls");
            t.disk("dm-0", "253:0", &[0u8; 1024], 512)
                .file("/sys/block/dm-0/dm/name", name)
                .file("/sys/block/dm-0/dm/uuid", uuid);
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
            let mut b = blockdev::scan(&s);
            dm_json(&Dev {
                b: b.remove(0),
                table: None,
                contents: vec![],
                boot_code: None,
                partition_boot_code: None,
                first_partition_lba: None,
                read_ok: false,
                fat_itself: false,
                code_only: false,
                beside: vec![],
                hidden: None,
            })
        };
        let v = mk(
            "vg0-root",
            &format!("LVM-{}{}", "a".repeat(32), "b".repeat(32)),
        );
        assert_eq!(v.get("target").and_then(Value::as_str), Some("lvm"));
        assert_eq!(v.get("vg").and_then(Value::as_str), Some("vg0"));
        assert_eq!(v.get("lv").and_then(Value::as_str), Some("root"));
        assert_eq!(
            v.get("vg_uuid").and_then(Value::as_str),
            Some("aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaaa")
        );
        assert!(v.get("lv_layer").is_none());
        let v = mk(
            "vg0-pool_tdata",
            &format!("LVM-{}{}-tdata", "a".repeat(32), "b".repeat(32)),
        );
        assert_eq!(v.get("lv_layer").and_then(Value::as_str), Some("tdata"));
        let v = mk(
            "vda5_crypt",
            "CRYPT-LUKS2-0b5f04ede7314ac6933e83ff25657722-vda5_crypt",
        );
        assert_eq!(v.get("target").and_then(Value::as_str), Some("crypt"));
        assert_eq!(v.get("crypt_type").and_then(Value::as_str), Some("LUKS2"));
        assert_eq!(
            v.get("luks_uuid").and_then(Value::as_str),
            Some("0b5f04ed-e731-4ac6-933e-83ff25657722")
        );
        assert_eq!(
            v.get("mapper_path").and_then(Value::as_str),
            Some("/dev/mapper/vda5_crypt")
        );
        let v = mk("swap", "CRYPT-PLAIN-swap");
        assert_eq!(v.get("crypt_type").and_then(Value::as_str), Some("PLAIN"));
        assert!(v.get("luks_uuid").is_none());
        // GNOME OS's /usr (gnomeos51, GN2): dm-verity, no crypt mapping.
        let v = mk("usr", "CRYPT-VERITY-297938942aad409eb3aa2266c08dbe73-usr");
        assert_eq!(v.get("target").and_then(Value::as_str), Some("verity"));
        assert_eq!(v.get("crypt_type").and_then(Value::as_str), Some("VERITY"));
        let mut dm = vec![
            crate::json::parse(
                r#"{"name": "dm-0", "slaves": ["vda4", "vda5"], "dm": {"target": "verity"}}"#,
            )
            .unwrap(),
        ];
        let disks = vec![
            crate::json::parse(
                r#"{"name": "vda", "partitions": [
                    {"name": "vda4", "content": {"type": "DM_verity_hash"}},
                    {"name": "vda5", "content": {"type": "erofs"}}]}"#,
            )
            .unwrap(),
        ];
        verity_roles(&mut dm, &[&disks]);
        assert_eq!(dm[0].str_at(&["dm", "data_device"]), Some("vda5"));
        assert_eq!(dm[0].str_at(&["dm", "hash_device"]), Some("vda4"));
        assert_eq!(
            mk("mpatha", "mpath-3600")
                .get("target")
                .and_then(Value::as_str),
            Some("multipath")
        );
        assert_eq!(
            mk("mpatha1", "part1-mpath-3600")
                .get("target")
                .and_then(Value::as_str),
            Some("partition")
        );
        assert_eq!(
            mk("x", "").get("target").and_then(Value::as_str),
            Some("unknown")
        );
        assert_eq!(
            mk("x", "SOMETHING").get("target").and_then(Value::as_str),
            Some("other")
        );
    }

    /// `RustAudit1` H3-09: a dm uuid with a multi-byte char across one of the
    /// fixed cuts must not panic the dump; the fields that don't split are
    /// left out, the rest of the device is still described.
    #[test]
    fn dm_classification_non_ascii_uuid() {
        let mk = |name: &str, uuid: &str| {
            let t = crate::testutil::Tree::new("dmcls8");
            t.disk("dm-0", "253:0", &[0u8; 1024], 512)
                .file("/sys/block/dm-0/dm/name", name)
                .file("/sys/block/dm-0/dm/uuid", uuid);
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
            let mut b = blockdev::scan(&s);
            dm_json(&Dev {
                b: b.remove(0),
                table: None,
                contents: vec![],
                boot_code: None,
                partition_boot_code: None,
                first_partition_lba: None,
                read_ok: false,
                fat_itself: false,
                code_only: false,
                beside: vec![],
                hidden: None,
            })
        };
        // 'é' is 2 bytes; 31 ASCII bytes put it across byte 32.
        let v = mk(
            "vg0-root",
            &format!("LVM-{}é{}", "a".repeat(31), "b".repeat(32)),
        );
        assert_eq!(v.get("target").and_then(Value::as_str), Some("lvm"));
        assert_eq!(v.get("vg").and_then(Value::as_str), Some("vg0"));
        assert!(
            v.get("vg_uuid").is_none() && v.get("lv_uuid").is_none() && v.get("lv_layer").is_none()
        );
        // Across byte 64.
        let v = mk("vg0-root", &format!("LVM-{}é-tdata", "a".repeat(63)));
        assert!(v.get("vg_uuid").is_none() && v.get("lv_layer").is_none());
        // Across byte 32 of the LUKS hex, and across an inner cut (byte 8).
        let v = mk(
            "c",
            &format!("CRYPT-LUKS2-{}é{}-c", "0".repeat(31), "1".repeat(8)),
        );
        assert_eq!(v.get("crypt_type").and_then(Value::as_str), Some("LUKS2"));
        assert!(v.get("luks_uuid").is_none());
        let v = mk(
            "c",
            &format!("CRYPT-LUKS2-{}é{}-c", "0".repeat(7), "1".repeat(30)),
        );
        assert!(v.get("luks_uuid").is_none());
        // A lossy read's U+FFFD (3 bytes) across a cut.
        let v = mk(
            "c",
            &format!("CRYPT-LUKS1-{}\u{fffd}{}", "0".repeat(30), "1".repeat(8)),
        );
        assert!(v.get("luks_uuid").is_none());
        assert_eq!(
            luks_uuid_from_dm("0b5f04ede7314ac6933e83ff25657722-x").as_deref(),
            Some("0b5f04ed-e731-4ac6-933e-83ff25657722")
        );
        assert_eq!(luks_uuid_from_dm("0b5f04ed"), None);
    }

    /// An XFS external log's device where devices under it show its
    /// records too.  A whole MBR disk whose partition holding the log
    /// starts in the disk's first 256 KiB (sector 63) has no content of its
    /// own, and the partition is the log's device, not the disk listed
    /// before it, which load would give mkfs.xfs as -l logdev= (over the
    /// table the partition stage writes).  A device made of another (dm-1
    /// on dm-0, as an LV on a PV whose first extent is in its first 256
    /// KiB) is the log's, not the one under it.  Of two unrelated copies,
    /// the one the mount's logdev= names.  A record in a disk's room before
    /// its first partition stays the disk's.
    #[test]
    fn an_xfs_logs_device_is_the_one_nothing_else_is_on() {
        use crate::parttable::build::mbr_entry;
        use crate::probe::xfs::sample;
        let fs = |id: u8| {
            let mut x = sample::image("x");
            x[48..56].fill(0);
            for (i, b) in x[32..48].iter_mut().enumerate() {
                *b = id + i as u8;
            }
            let mut img = vec![0u8; 1 << 20];
            img[..x.len()].copy_from_slice(&x);
            img
        };
        // An image of 2 MiB with a log record naming filesystem ID at byte AT.
        let log_at = |id: u8, at: usize| {
            let mut img = vec![0u8; 2 << 20];
            img[at..at + 512].copy_from_slice(&sample::log_record(id)[1024..1536]);
            img
        };
        let mbr = |start: u32, id: u8, gap: Option<u8>| {
            let mut img = log_at(id, start as usize * 512);
            mbr_entry(&mut img[..512], 0, 0, 0x83, start, 1024);
            if let Some(g) = gap {
                img[4096..4608].copy_from_slice(&sample::log_record(g)[1024..1536]);
            }
            img
        };
        let t = crate::testutil::Tree::new("xfs-logs");
        let (sdc, sdh) = (mbr(63, 0xa0, None), mbr(2048, 0xd0, Some(0x10)));
        t.disk("sda", "8:0", &fs(0xa0), 512)
            .disk("sdc", "8:32", &sdc, 512)
            .partition("sdc", "sdc1", "8:33", 1, 63, 1024, &sdc)
            .disk("sdb", "8:16", &fs(0xb0), 512)
            .disk("dm-0", "253:0", &log_at(0xb0, 192 << 10), 512)
            .file("/sys/block/dm-0/dm/name", "under\n")
            .file("/sys/block/dm-0/holders/dm-1", "")
            .disk("dm-1", "253:1", &log_at(0xb0, 0), 512)
            .file("/sys/block/dm-1/dm/name", "log\n")
            .file("/sys/block/dm-1/slaves/dm-0", "")
            .disk("sde", "8:64", &fs(0xc0), 512)
            .disk("sdf", "8:80", &log_at(0xc0, 0), 512)
            .disk("sdg", "8:96", &log_at(0xc0, 0), 512)
            .disk("sdd", "8:48", &fs(0xd0), 512)
            .disk("sdh", "8:112", &sdh, 512)
            .partition("sdh", "sdh1", "8:113", 1, 2048, 1024, &sdh);
        t.file("/etc/fstab", "");
        let run = |mounts: &str| {
            t.file("/proc/self/mountinfo", mounts);
            let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            build_only(&s, None, "2026-12-23T00:00:00Z", &[])
        };
        let log_of = |v: &Value, fs: &str| {
            let l = v.at(&["storage", "xfs_external_logs"]).unwrap();
            l.as_array()
                .unwrap()
                .iter()
                .find(|l| l.get_str("filesystem_device") == Some(fs))
                .unwrap_or_else(|| panic!("no log of {fs}"))
                .get("log_device")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        // The content at AT of disk NAME's entry.
        let content = |v: &Value, name: &str, at: &[&str]| {
            let d = v.at(&["storage", "disks"]).unwrap().as_array().unwrap();
            let d = d.iter().find(|d| d.get_str("name") == Some(name)).unwrap();
            d.at(at).cloned().unwrap()
        };
        let (whole, part) = (&["content"][..], &["partitions", "0", "content"][..]);
        let v = run("");
        assert_eq!(log_of(&v, "sda").as_deref(), Some("sdc1"));
        assert_eq!(content(&v, "sdc", whole), Value::Null);
        let c = content(&v, "sdc", part);
        assert_eq!(c.get_str("type"), Some("xfs_external_log"));
        assert_eq!(c.get("record_offset").and_then(Value::as_u64), Some(0));
        assert_eq!(log_of(&v, "sdb").as_deref(), Some("dm-1"));
        assert_eq!(log_of(&v, "sde").as_deref(), Some("sdf"));
        assert_eq!(log_of(&v, "sdd").as_deref(), Some("sdh1"));
        let c = content(&v, "sdh", whole);
        assert_eq!(c.get_str("type"), Some("xfs_external_log"));
        assert_eq!(
            c.get("filesystem_uuid").and_then(Value::as_str),
            Some("10111213-1415-1617-1819-1a1b1c1d1e1f")
        );
        // Mounted with logdev=: the copy it names; a device that shows no
        // record is taken only where none does.
        let v = run("30 1 8:64 / /x rw - xfs /dev/sde rw,logdev=/dev/sdg\n");
        assert_eq!(log_of(&v, "sde").as_deref(), Some("sdg"));
        let v = run("30 1 8:64 / /x rw - xfs /dev/sde rw,logdev=/dev/sdd\n");
        assert_eq!(log_of(&v, "sde").as_deref(), Some("sdf"));
        let v = run("30 1 8:0 / /x rw - xfs /dev/sda rw,logdev=/dev/sdc1\n");
        assert_eq!(log_of(&v, "sda").as_deref(), Some("sdc1"));
    }
}
