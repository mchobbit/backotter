//! The checks of a finished layout, whoever made it.  They know nothing of
//! how it came about, and use nothing of `make`'s but `refuse`'s two tables.
//!
//! The numbers are those of the design's list.

use super::Fault;
use super::assemble::{DRAFT, READY};
use super::refs::{hardware, unhex};
use super::refuse::{self, Family};
use super::volumes;
use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Of a PV: its device, how many extents it has, and those in use, each run
/// with its end.
type Pv<'a> = (&'a str, u64, Vec<(u64, u64)>);

const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
const NIL: &str = "00000000-0000-0000-0000-000000000000";
const MIB: u64 = 1 << 20;
/// What GRUB's core gets before a first partition at sector 63.
const CORE: u64 = 62 * 512;

const EXT: [&str; 16] = [
    "has_journal",
    "ext_attr",
    "resize_inode",
    "dir_index",
    "filetype",
    "extent",
    "64bit",
    "flex_bg",
    "sparse_super",
    "large_file",
    "huge_file",
    "dir_nlink",
    "extra_isize",
    "metadata_csum",
    "metadata_csum_seed",
    "orphan_file",
];
const EXT2: [&str; 6] = [
    "ext_attr",
    "resize_inode",
    "dir_index",
    "filetype",
    "sparse_super",
    "large_file",
];
/// A feature that mke2fs or mkfs.xfs refuses without the other.
const NEEDS: [(&str, &str); 5] = [
    ("resize_inode", "sparse_super"),
    ("64bit", "extent"),
    ("orphan_file", "has_journal"),
    ("metadata_csum_seed", "metadata_csum"),
    ("inobtcount", "finobt"),
];
const XFS: [&str; 12] = [
    "lazysbcount",
    "attr2",
    "projid32bit",
    "crc",
    "finobt",
    "rmapbt",
    "reflink",
    "inobtcount",
    "ftype",
    "sparse",
    "bigtime",
    "nrext64",
];

/// All that is wrong with LAYOUT; nothing if it can be used.
pub fn structure(layout: &Value) -> Vec<Fault> {
    let mut v = Verify {
        layout,
        faults: Vec::new(),
        devices: BTreeMap::new(),
    };
    v.system();
    v.disks();
    v.volumes();
    v.contents();
    v.fstab();
    v.boot();
    if let Some(all) = layout.as_object() {
        for (key, value) in all.iter().filter(|(k, _)| k != "mondo") {
            v.strings(&format!("/{key}"), value, 0);
        }
    }
    v.faults
}

/// A partition or an LV.
struct Device<'a> {
    path: String,
    bytes: u64,
    /// The disk's; of an LV the biggest of its disks'.
    sector: u64,
    content: Option<&'a Value>,
    /// Of a partition: its type and the names fstab can use.
    kind: Option<&'a str>,
    partuuid: Option<String>,
    partlabel: Option<&'a str>,
    /// Of an LV.
    dm: Option<(&'a str, &'a str)>,
}

struct Verify<'a> {
    layout: &'a Value,
    faults: Vec<Fault>,
    devices: BTreeMap<String, Device<'a>>,
}

fn hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn guid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let form = parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]);
    form && parts.iter().all(|p| hex(p)) && text != NIL
}

fn lvm_id(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    // LVM's alphabet has 64.
    let letter = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#');
    let letters = |p: &&str| p.bytes().all(letter);
    parts.iter().map(|p| p.len()).eq([6, 4, 4, 4, 4, 4, 6]) && parts.iter().all(letters)
}

fn lvm_name(text: &str) -> bool {
    let letter = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'.' | b'-');
    (1..=127).contains(&text.len())
        && !text.starts_with('-')
        && !matches!(text, "." | "..")
        && text.bytes().all(letter)
}

fn disk_name(text: &str) -> bool {
    let letter = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=32).contains(&text.len())
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text.bytes().all(letter)
}

fn extended(kind: Option<&str>) -> bool {
    matches!(kind, Some("0x05" | "0x0f" | "0x85"))
}

/// The value of SPEC for the tag TAG, as fstab and udev write it.
fn tagged(spec: &str, tag: &str) -> Option<String> {
    let dir = format!("/dev/disk/by-{}/", tag.to_ascii_lowercase());
    if let Some(v) = spec.strip_prefix(&dir) {
        return Some(unhex(v));
    }
    let v = spec.strip_prefix(tag)?.strip_prefix('=')?;
    let quoted = |q: char| v.strip_prefix(q)?.strip_suffix(q);
    Some(quoted('"').or_else(|| quoted('\'')).unwrap_or(v).into())
}

impl<'a> Verify<'a> {
    fn say(&mut self, path: &str, text: impl Into<String>) {
        self.faults.push(Fault {
            path: path.into(),
            text: text.into(),
        });
    }

    fn need(&mut self, ok: bool, path: &str, text: &str) {
        if !ok {
            self.say(path, text);
        }
    }

    /// Check 1.
    fn system(&mut self) {
        let l = self.layout;
        self.need(
            matches!(l.get_str("format"), Some(DRAFT | READY)),
            "/format",
            "is neither bko-holt nor bko-mondo-draft",
        );
        self.need(l.get_u64("schema") == Some(1), "/schema", "isn't 1");
        let mode = l.str_at(&["firmware", "mode"]);
        let mode = matches!(mode, Some("bios" | "uefi"));
        self.need(mode, "/firmware/mode", "is neither bios nor uefi");
        let family = self.family();
        self.need(
            family.is_some(),
            "/os",
            "isn't a system that can be restored",
        );
    }

    fn family(&self) -> Option<Family> {
        let os = self.layout.get("os")?;
        let get = |k| os.get_str(k).filter(|v| !v.is_empty());
        let (version, codename) = (get("version_id"), get("version_codename"));
        version.or(codename)?;
        refuse::family(get("id")?, version, codename)
    }

    /// Checks 2 to 6.
    fn disks(&mut self) {
        let layout = self.layout;
        let all = layout.arr_at(&["storage", "disks"]);
        self.need(!all.is_empty(), "/storage/disks", "there is none");
        let mut names = BTreeSet::new();
        for (i, d) in all.iter().enumerate() {
            let path = format!("/storage/disks/{i}");
            let name = d.get_str("name").unwrap_or("");
            self.need(
                disk_name(name),
                &format!("{path}/name"),
                "is no disk's name",
            );
            let once = names.insert(name);
            self.need(once, &format!("{path}/name"), "is there twice");
            self.disk(d, &path, name);
        }
    }

    fn disk(&mut self, d: &'a Value, path: &str, name: &str) {
        let sector = d.get_u64("logical_sector_size").unwrap_or(0);
        if !matches!(sector, 512 | 4096) {
            self.say(
                &format!("{path}/logical_sector_size"),
                "is neither 512 nor 4096",
            );
            return;
        }
        let bytes = d.get_u64("size_bytes").unwrap_or(0);
        let whole = bytes > 0 && bytes % sector == 0;
        self.need(
            whole,
            &format!("{path}/size_bytes"),
            "isn't a number of sectors",
        );
        let empty = d.get("content").is_none_or(Value::is_null);
        self.need(
            empty,
            &format!("{path}/content"),
            "a whole disk can't have one here",
        );
        let table = d.get("partition_table");
        let at = format!("{path}/partition_table");
        let get = |k| table.and_then(|t| t.get_str(k));
        let gpt = match get("type") {
            Some("gpt") => true,
            Some("dos") => false,
            _ => {
                self.say(&format!("{at}/type"), "is neither gpt nor dos");
                return;
            }
        };
        if gpt {
            let ok = get("disk_guid").is_some_and(guid);
            self.need(
                ok,
                &format!("{at}/disk_guid"),
                "isn't a GUID in lower case, or is 0",
            );
        } else {
            let ok = |s: &str| s.len() == 8 && hex(s) && s != "00000000";
            let ok = get("disk_signature").is_some_and(ok);
            let text = "isn't 8 hex digits in lower case, or is 0";
            self.need(ok, &format!("{at}/disk_signature"), text);
        }
        let parts = d.arr_at(&["partitions"]);
        let text = "there is no partition";
        self.need(!parts.is_empty(), &format!("{path}/partitions"), text);
        for (j, p) in parts.iter().enumerate() {
            let id = get("disk_signature").unwrap_or("");
            self.part(
                p,
                &format!("{path}/partitions/{j}"),
                name,
                (gpt, sector, id),
            );
        }
        self.places(d, path, gpt, bytes / sector);
    }

    /// Checks 2, 3 and 6 for one partition.
    fn part(&mut self, p: &'a Value, path: &str, disk: &str, (gpt, sector, id): (bool, u64, &str)) {
        let number = p.get_u64("number").unwrap_or(0);
        let digit = disk.ends_with(|c: char| c.is_ascii_digit());
        let right = format!("{disk}{}{number}", if digit { "p" } else { "" });
        let name = p.get_str("name").unwrap_or("");
        let text = format!("isn't {right}, the disk's with its number");
        self.need(name == right, &format!("{path}/name"), &text);
        let sectors = p.get_u64("sectors").unwrap_or(0);
        self.need(sectors > 0, &format!("{path}/sectors"), "is missing or 0");
        let start = p.get_u64("start_lba");
        self.need(start.is_some(), &format!("{path}/start_lba"), "is missing");
        let content = p.get("content");
        let text = "is missing; an empty partition has null";
        self.need(content.is_some(), &format!("{path}/content"), text);
        let kind = p.get_str("type");
        let ok = kind.is_some_and(|k| {
            let byte = |h: &str| h.len() == 2 && hex(h) && h != "00";
            if gpt {
                guid(k)
            } else {
                k.strip_prefix("0x").is_some_and(byte)
            }
        });
        let text = if gpt {
            "isn't a GUID in lower case, or is 0"
        } else {
            "isn't an MBR type such as 0x83"
        };
        self.need(ok, &format!("{path}/type"), text);
        let uuid = p.get("uuid").filter(|u| !u.is_null());
        let ok = uuid.is_none_or(|u| gpt && u.as_str().is_some_and(guid));
        self.need(
            ok,
            &format!("{path}/uuid"),
            "isn't a GUID in lower case, on GPT",
        );
        let label = p.get("partlabel").filter(|u| !u.is_null());
        let fits = |l: &str| gpt && !l.is_empty() && l.encode_utf16().count() <= 36;
        let ok = label.is_none_or(|l| l.as_str().is_some_and(fits));
        self.need(
            ok,
            &format!("{path}/partlabel"),
            "isn't up to 36 characters, on GPT",
        );
        let content = content.filter(|c| !c.is_null());
        if extended(kind) && !gpt && content.is_some() {
            self.say(
                &format!("{path}/content"),
                "an extended partition can't have one",
            );
        }
        let partuuid = if gpt {
            uuid.and_then(Value::as_str).map(Into::into)
        } else {
            Some(format!("{id}-{number:02x}"))
        };
        let device = Device {
            path: path.into(),
            bytes: sectors.checked_mul(sector).unwrap_or(0),
            sector,
            content,
            kind,
            partuuid,
            partlabel: label.and_then(Value::as_str),
            dm: None,
        };
        if self.devices.insert(name.into(), device).is_some() {
            self.say(&format!("{path}/name"), "is there twice");
        }
    }

    /// Checks 2, 4 and 5: numbers and places on one disk.
    fn places(&mut self, d: &'a Value, path: &str, gpt: bool, all: u64) {
        let sector = d.get_u64("logical_sector_size").unwrap_or(512);
        // The first usable sector, and the one after the last.
        let (low, high) = match (gpt, sector) {
            (false, _) => (1, all.min(u64::from(u32::MAX) + 1)),
            (true, 4096) => (6, all.saturating_sub(5)),
            (true, _) => (34, all.saturating_sub(33)),
        };
        let first = d
            .at(&["partition_table", "first_usable_lba"])
            .and_then(Value::as_u64);
        let (mut numbers, mut uuids) = (BTreeSet::new(), BTreeSet::new());
        let mut spans: Vec<(u64, u64, String)> = Vec::new();
        let (mut outer, mut logical, mut after) = (Vec::new(), Vec::new(), Vec::new());
        for (j, p) in d.arr_at(&["partitions"]).iter().enumerate() {
            let at = format!("{path}/partitions/{j}");
            let get = |k| p.get_u64(k).unwrap_or(0);
            let (number, start) = (get("number"), get("start_lba"));
            let most = if gpt { 128 } else { 60 };
            let ok = (1..=most).contains(&number);
            self.need(ok, &format!("{at}/number"), "is out of range");
            let once = numbers.insert(number);
            self.need(once, &format!("{at}/number"), "is there twice");
            let uuid = p.get_str("uuid").filter(|_| gpt);
            let once = uuid.is_none_or(|u| uuids.insert(u));
            self.need(once, &format!("{at}/uuid"), "is there twice");
            let Some(end) = start.checked_add(get("sectors")) else {
                self.say(&at, "ends beyond any disk");
                continue;
            };
            let on = start >= low && end <= high;
            self.need(
                on,
                &at,
                "isn't between the first and the last usable sector",
            );
            if gpt {
                let ok = first.is_some_and(|f| start >= f);
                self.need(ok, &at, "starts before first_usable_lba");
            }
            if gpt {
                spans.push((start, end, at));
            } else if number > 4 {
                logical.push((start, end, at.clone()));
                after.push((number, at));
            } else if extended(p.get_str("type")) {
                outer.push((start, end, at));
            } else {
                spans.push((start, end, at));
            }
        }
        if gpt {
            let ok = first.is_some_and(|f| f >= low);
            let at = format!("{path}/partition_table/first_usable_lba");
            self.need(ok, &at, "is missing, or inside the table");
        }
        for o in outer.iter().skip(1) {
            self.say(&o.2, "is a second extended partition");
        }
        for (start, end, at) in &logical {
            let inside = outer.first().is_some_and(|o| *start > o.0 && *end <= o.1);
            self.need(inside, at, "isn't inside an extended partition");
        }
        // sfdisk gives them the next number each, whatever the layout has.
        after.sort_unstable();
        for (right, (number, at)) in (5..).zip(after) {
            let text = "leaves a gap in the numbers of the logical ones";
            self.need(number <= right, &format!("{at}/number"), text);
        }
        // A logical one has its own table in the sector before it.
        for l in &mut logical {
            l.0 = l.0.saturating_sub(1);
        }
        spans.extend(outer.into_iter().take(1));
        self.overlap(logical);
        self.overlap(spans);
    }

    fn overlap(&mut self, mut spans: Vec<(u64, u64, String)>) {
        spans.sort_unstable();
        let mut end = 0;
        for (a, b, at) in spans {
            self.need(a >= end, &at, "overlaps the one before it");
            end = end.max(b);
        }
    }

    /// Checks 2 and 10.
    fn volumes(&mut self) {
        let layout = self.layout;
        let mut sizes: BTreeMap<(&str, &str), (u64, BTreeSet<&str>)> = BTreeMap::new();
        let mut groups = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for (i, g) in layout
            .arr_at(&["storage", "lvm", "volume_groups"])
            .iter()
            .enumerate()
        {
            let path = format!("/storage/lvm/volume_groups/{i}");
            let name = g.get_str("name").unwrap_or("");
            self.need(
                lvm_name(name),
                &format!("{path}/name"),
                "is no name for LVM",
            );
            let once = groups.insert(name);
            self.need(once, &format!("{path}/name"), "is there twice");
            for (lv, bytes, on) in self.group(g, &path, &mut ids) {
                if sizes.insert((name, lv), (bytes, on)).is_some() {
                    self.say(&path, format!("has the volume {lv} twice"));
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (k, d) in layout.arr_at(&["storage", "dm_devices"]).iter().enumerate() {
            let path = format!("/storage/dm_devices/{k}");
            let name = d.get_str("name").unwrap_or("");
            let number = name.strip_prefix("dm-");
            let ok = number.is_some_and(|n| n.parse::<u32>().is_ok());
            self.need(ok, &format!("{path}/name"), "isn't dm- and a number");
            let get = |k| d.str_at(&["dm", k]).unwrap_or("");
            let (vg, lv) = (get("vg"), get("lv"));
            let dm = format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"));
            let ok = get("dm_name") == dm && get("mapper_path") == format!("/dev/mapper/{dm}");
            self.need(ok, &format!("{path}/dm/dm_name"), &format!("isn't {dm}"));
            let lvm = get("target") == "lvm";
            self.need(lvm, &format!("{path}/dm/target"), "isn't lvm");
            let once = seen.insert((vg, lv));
            self.need(once, &path, "is there twice");
            let bytes = d.get_u64("size_bytes").unwrap_or(0);
            if let Some((right, on)) = sizes.get(&(vg, lv)) {
                self.need(
                    bytes == *right,
                    &format!("{path}/size_bytes"),
                    "isn't the volume's",
                );
                let slaves = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
                let ok = slaves.collect::<BTreeSet<_>>() == *on;
                self.need(
                    ok,
                    &format!("{path}/slaves"),
                    "aren't the partitions the volume is on",
                );
            } else {
                self.say(&path, "is a volume that no group has");
            }
            let text = "is missing; an empty volume has null";
            self.need(d.get("content").is_some(), &format!("{path}/content"), text);
            let under = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
            let under = under.filter_map(|s| Some(self.devices.get(s)?.sector));
            let device = Device {
                path: path.clone(),
                bytes,
                sector: under.max().unwrap_or(512),
                content: d.get("content").filter(|c| !c.is_null()),
                kind: None,
                partuuid: None,
                partlabel: None,
                dm: Some((vg, lv)),
            };
            if self.devices.insert(name.into(), device).is_some() {
                self.say(&format!("{path}/name"), "is there twice");
            }
        }
        for (vg, lv) in sizes.keys().filter(|k| !seen.contains(*k)) {
            self.say("/storage/dm_devices", format!("{vg}/{lv} has none"));
        }
    }

    /// One group; its volumes with their bytes and the devices they are on.
    fn group(
        &mut self,
        g: &'a Value,
        path: &str,
        ids: &mut BTreeSet<&'a str>,
    ) -> Vec<(&'a str, u64, BTreeSet<&'a str>)> {
        let mut id = |v: &'a Value| {
            let id = v.get_str("id").unwrap_or("");
            lvm_id(id) && ids.insert(id)
        };
        let ok = id(g);
        self.need(
            ok,
            &format!("{path}/id"),
            "isn't one of LVM's ids, or there twice",
        );
        let extent = g.get_u64("extent_size_bytes").unwrap_or(0);
        let ok = extent >= 1024 && (extent.is_power_of_two() || extent % (128 << 10) == 0);
        self.need(
            ok,
            &format!("{path}/extent_size_bytes"),
            "is no size for an extent",
        );
        self.flags(g, path, &["READ", "WRITE"], &["RESIZEABLE"]);

        // Of each PV: its device, its extents, and those in use.
        let mut pvs: BTreeMap<&str, Pv<'_>> = BTreeMap::new();
        let mut devices = BTreeSet::new();
        for (k, p) in g.arr_at(&["physical_volumes"]).iter().enumerate() {
            let at = format!("{path}/physical_volumes/{k}");
            let ok = id(p);
            self.need(
                ok,
                &format!("{at}/id"),
                "isn't one of LVM's ids, or there twice",
            );
            self.flags(p, &at, &[], &["ALLOCATABLE"]);
            let get = |k| p.get_u64(k);
            let sizes = (
                get("dev_size_bytes"),
                get("pe_start_bytes"),
                get("pe_count"),
            );
            let (size, start, count) = if let (Some(a), Some(b), Some(c)) = sizes {
                (a, b, c)
            } else {
                self.say(&at, "lacks dev_size_bytes, pe_start_bytes or pe_count");
                (0, 0, 0)
            };
            let end = count.checked_mul(extent).and_then(|n| n.checked_add(start));
            let ok = start > 0 && end.is_some_and(|e| e <= size);
            self.need(ok, &at, "has more extents than room");
            let device = p.get_str("device").unwrap_or("");
            let (mut member, mut fits) = (false, false);
            if let Some(d) = self.devices.get(device) {
                let is = |c: &Value| {
                    let same = c.get_str("uuid") == p.get_str("id");
                    same && c.get_str("type") == Some("LVM2_member")
                };
                (member, fits) = (d.content.is_some_and(is), size / 1024 <= d.bytes / 1024);
            }
            let at_device = format!("{at}/device");
            self.need(member, &at_device, "isn't a partition with this PV on it");
            self.need(!member || fits, &at, "is bigger than its partition");
            self.need(devices.insert(device), &at_device, "is there twice");
            let name = p.get_str("name").unwrap_or("");
            if pvs.insert(name, (device, count, Vec::new())).is_some() {
                self.say(&format!("{at}/name"), "is there twice");
            }
        }
        self.need(
            !pvs.is_empty(),
            &format!("{path}/physical_volumes"),
            "there is none",
        );

        let mut out = Vec::new();
        for (k, lv) in g.arr_at(&["logical_volumes"]).iter().enumerate() {
            let at = format!("{path}/logical_volumes/{k}");
            let name = lv.get_str("name").unwrap_or("");
            self.need(lvm_name(name), &format!("{at}/name"), "is no name for LVM");
            let ok = id(lv);
            self.need(
                ok,
                &format!("{at}/id"),
                "isn't one of LVM's ids, or there twice",
            );
            // `load` fills one without WRITE too, and makes it read-only after.
            self.flags(lv, &at, &["READ", "VISIBLE"], &["WRITE"]);
            let (total, on) = self.segments(lv, &at, extent, &mut pvs);
            let bytes = total.checked_mul(extent).unwrap_or(0);
            let ok = bytes > 0 && lv.get_u64("size_bytes") == Some(bytes);
            self.need(
                ok,
                &format!("{at}/size_bytes"),
                "isn't what its segments have",
            );
            out.push((name, bytes, on));
        }
        out
    }

    /// The status and the flags of V, a part of a group.  Any other flag says
    /// that the group is in use elsewhere, or not whole.
    fn flags(&mut self, v: &Value, path: &str, needed: &[&str], more: &[&str]) {
        let list = |k: &str| {
            let all = v.get(k)?.as_array()?;
            all.iter().map(Value::as_str).collect::<Option<Vec<_>>>()
        };
        let status = list("status");
        let ok = status.is_some_and(|all| {
            let known = |f: &&str| needed.contains(f) || more.contains(f);
            needed.iter().all(|f| all.contains(f)) && all.iter().all(known)
        });
        let text = "is missing, lacks a flag, or has one that can't be made";
        self.need(ok, &format!("{path}/status"), text);
        let there = v.get("flags").filter(|f| !f.is_null());
        let none = there.is_none() || list("flags").is_some_and(|l| l.is_empty());
        self.need(none, &format!("{path}/flags"), "aren't empty");
    }

    fn segments(
        &mut self,
        lv: &'a Value,
        path: &str,
        extent: u64,
        pvs: &mut BTreeMap<&'a str, Pv<'a>>,
    ) -> (u64, BTreeSet<&'a str>) {
        let (mut next, mut on) = (0u64, BTreeSet::new());
        for (k, s) in lv.arr_at(&["segments"]).iter().enumerate() {
            let at = format!("{path}/segments/{k}");
            let striped = s.get_str("type") == Some("striped");
            self.need(striped, &format!("{at}/type"), "isn't striped");
            let start = s.get_u64("start_extent");
            self.need(start == Some(next), &at, "leaves a gap, or overlaps");
            let count = s.get_u64("extent_count").unwrap_or(0);
            let stripes = s.arr_at(&["stripes"]);
            let n = u64::try_from(stripes.len() / 2).unwrap_or(0);
            let even = stripes.len() % 2 == 0 && s.get_u64("stripe_count") == Some(n);
            if n == 0 || !even || count == 0 || count % n != 0 {
                self.say(&at, "its stripes don't fit its extents");
                continue;
            }
            // In sectors: LVM takes no less than 4 KiB, and no more than an
            // extent.
            let size = s.get_u64("stripe_size").unwrap_or(0);
            let ok = size.is_power_of_two() && (8..=extent / 512).contains(&size);
            let text = "is missing, or is no size for a stripe";
            self.need(n == 1 || ok, &format!("{at}/stripe_size"), text);
            for pair in stripes.chunks(2) {
                let name = pair[0].as_str().unwrap_or("");
                let first = pair[1].as_u64().unwrap_or(u64::MAX);
                let end = first.saturating_add(count / n);
                let mut free = false;
                if let Some((device, all, used)) = pvs.get_mut(name) {
                    free = end <= *all && !used.iter().any(|(a, b)| first < *b && *a < end);
                    used.push((first, end));
                    on.insert(*device);
                }
                self.need(free, &at, "is on extents that aren't there, or used twice");
            }
            next = next.saturating_add(count);
        }
        (next, on)
    }

    /// Checks 7 to 9.
    fn contents(&mut self) {
        let mut uuids = BTreeSet::new();
        let mut faults = Vec::new();
        for d in self.devices.values() {
            let Some(c) = d.content else { continue };
            let path = format!("{}/content", d.path);
            let mut say = |key: &str, text: &str| {
                faults.push(Fault {
                    path: format!("{path}{key}"),
                    text: text.into(),
                });
            };
            let kind = c.get_str("type").unwrap_or("");
            let uuid = c.get_str("uuid").unwrap_or("");
            let fat = |u: &str| {
                let half = |p: &str| {
                    p.len() == 4 && p.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F'))
                };
                u.split_once('-').is_some_and(|(a, b)| half(a) && half(b))
            };
            let (ok, most) = match kind {
                "ext2" | "ext3" | "ext4" => (guid(uuid), 16),
                "xfs" => (guid(uuid), 12),
                "swap" => (guid(uuid), 15),
                "vfat" => (fat(uuid) && uuid != "0000-0000", 11),
                "LVM2_member" => (lvm_id(uuid), 0),
                _ => {
                    say("/type", "is no type that can be made");
                    continue;
                }
            };
            if !ok {
                say(
                    "/uuid",
                    "is missing, is 0, or isn't in the form of this type",
                );
            }
            if !uuids.insert(uuid) {
                say("/uuid", "is there twice");
            }
            let label = c.get("label").filter(|l| !l.is_null());
            let fits = |l: &str| !l.is_empty() && l.len() <= most;
            if label.is_some_and(|l| !l.as_str().is_some_and(fits)) {
                say("/label", "is empty, or too long for this type");
            }
            // What mkfs.fat takes, in any locale.
            let odd = |c: char| !matches!(c, ' '..='~') || "*?.,;:/\\|+=<>[]\"".contains(c);
            let text = label.and_then(Value::as_str).unwrap_or("");
            if kind == "vfat" && (text.starts_with(' ') || text.contains(odd)) {
                say("/label", "has a character that mkfs.fat doesn't take");
            }
            match kind {
                "ext2" | "ext3" | "ext4" | "xfs" => file_system(c, kind, d, &mut say),
                "vfat" => fat_size(c, d, &mut say),
                "swap" => {
                    if d.bytes < 40 << 10 {
                        say("", "is a swap under 40 KiB");
                    }
                    let page = c.get("page_size").filter(|p| !p.is_null());
                    if page.is_some_and(|p| p.as_u64() != Some(4096)) {
                        say("/page_size", "isn't 4096");
                    }
                }
                _ => {}
            }
        }
        self.faults.append(&mut faults);
    }

    /// Checks 11 and 12.
    fn fstab(&mut self) {
        let lines = self.layout.arr_at(&["storage", "fstab"]);
        let (mut root, mut files) = (false, BTreeSet::new());
        let mut faults: Vec<(String, String)> = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            let path = format!("/storage/fstab/{i}");
            let get = |k| l.get_str(k).unwrap_or("");
            let (spec, file, kind) = (get("spec"), get("file"), get("type"));
            let mut say = |text: String| faults.push((path.clone(), text));
            if file.starts_with('/') {
                if !files.insert(file) {
                    say(format!("{file} is there twice"));
                }
                if file.split('/').any(|p| p == "..") {
                    say(format!("{file} has a .. in it"));
                }
            } else if !matches!(file, "none" | "swap") {
                say(format!("{file:?} is no mount point"));
            }
            let options = get("options");
            if options.is_empty() || options.contains(char::is_whitespace) {
                say("has no options, or white space in them".into());
            }
            let to = l.get("resolves_to").and_then(Value::as_str);
            root |= file == "/" && to.is_some();
            let Some(name) = to else {
                let named = self.named(spec);
                if named.is_some_and(|d| d.content.is_some()) {
                    say(format!("{spec} is in the layout, but resolves_to is null"));
                }
                continue;
            };
            let Some(d) = self.devices.get(name) else {
                say(format!("resolves_to is {name}, which isn't in the layout"));
                continue;
            };
            let content = d.content.and_then(|c| c.get_str("type"));
            if content.is_some_and(|c| !refuse::type_agrees(kind, c)) {
                say(format!("its type is {kind}, but {name} has another"));
            }
            if d.content.is_none() {
                say(format!("resolves_to is {name}, which has nothing on it"));
            }
            // Nothing in the layout says which device a hardware name is.
            if !hardware(spec) && self.named(spec).is_none_or(|o| o.path != d.path) {
                say(format!("{spec} isn't {name}"));
            }
        }
        for (path, text) in faults {
            self.say(&path, text);
        }
        let text = "has no line for / with a device of the layout";
        self.need(root, "/storage/fstab", text);
    }

    /// The device of the layout that SPEC names.
    fn named(&self, spec: &str) -> Option<&Device<'a>> {
        let mut all = self.devices.iter();
        let content = |d: &Device<'_>, key: &str, value: &str| {
            let c = d
                .content
                .filter(|c| c.get_str("type") != Some("LVM2_member"));
            c.is_some_and(|c| {
                let fat = c.get_str("type") == Some("vfat") && key == "uuid";
                let has = c.get_str(key);
                has.is_some_and(|h| h == value || (fat && h.eq_ignore_ascii_case(value)))
            })
        };
        let found = if let Some(u) = tagged(spec, "UUID") {
            all.find(|(_, d)| content(d, "uuid", &u))
        } else if let Some(l) = tagged(spec, "LABEL") {
            all.find(|(_, d)| content(d, "label", &l))
        } else if let Some(u) = tagged(spec, "PARTUUID") {
            let u = u.to_ascii_lowercase();
            all.find(|(_, d)| d.partuuid.as_ref() == Some(&u))
        } else if let Some(l) = tagged(spec, "PARTLABEL") {
            all.find(|(_, d)| d.partlabel == Some(l.as_str()))
        } else {
            let spec = volumes::unlinked(spec);
            let name = spec.strip_prefix("/dev/")?;
            all.find(|(n, d)| {
                *n == name
                    || d.dm.is_some_and(|(vg, lv)| {
                        let dm = format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"));
                        name == format!("mapper/{dm}") || name == format!("{vg}/{lv}")
                    })
            })
        };
        found.map(|(_, d)| d)
    }

    /// Checks 13 to 15.
    fn boot(&mut self) {
        let layout = self.layout;
        let uefi = layout.str_at(&["firmware", "mode"]) == Some("uefi");
        let name = layout.str_at(&["boot", "loader", "name"]);
        self.need(name == Some("grub"), "/boot/loader/name", "isn't grub");
        let firmware = layout.str_at(&["boot", "loader", "firmware"]);
        let same = firmware == layout.str_at(&["firmware", "mode"]);
        self.need(same, "/boot/loader/firmware", "isn't the firmware's mode");
        let dir = layout.str_at(&["boot", "grub", "dir"]);
        let right = match self.family() {
            Some(Family::Debian) => dir == Some("/boot/grub"),
            Some(Family::RedHat) => dir == Some("/boot/grub2"),
            // Said already.
            None => true,
        };
        self.need(right, "/boot/grub/dir", "isn't this system's");
        let generator = layout.str_at(&["boot", "initramfs", "generator"]);
        let ok = matches!(generator, Some("initramfs-tools" | "dracut"));
        let text = "is neither initramfs-tools nor dracut";
        self.need(ok, "/boot/initramfs/generator", text);
        let red_hat = matches!(self.family(), Some(Family::RedHat));
        self.need(
            !ok || !red_hat || generator == Some("dracut"),
            "/boot/initramfs/generator",
            "isn't one that this system has",
        );
        let kernels = layout.arr_at(&["boot", "kernels", "installed"]);
        self.need(
            !kernels.is_empty(),
            "/boot/kernels/installed",
            "there is none",
        );
        let disks = layout.arr_at(&["storage", "disks"]);
        let kind = |d: &Value| d.str_at(&["boot_code", "kind"]).map(ToString::to_string);
        let grub: Vec<usize> = (0..disks.len())
            .filter(|i| kind(&disks[*i]).is_some())
            .collect();
        if uefi {
            for i in grub {
                let path = format!("/storage/disks/{i}/boot_code");
                self.say(&path, "isn't for a machine that starts by UEFI");
            }
            self.uefi();
            return;
        }
        let entry = layout.at(&["boot", "efi"]).is_some_and(|e| !e.is_null());
        self.need(
            !entry,
            "/boot/efi",
            "isn't for a machine that starts by BIOS",
        );
        let [i] = grub[..] else {
            self.say(
                "/storage/disks",
                "not one of them has GRUB's boot code, or several have",
            );
            return;
        };
        let path = format!("/storage/disks/{i}");
        let ok = kind(&disks[i]).as_deref() == Some("grub2");
        self.need(ok, &format!("{path}/boot_code/kind"), "isn't grub2");
        let parts = disks[i].arr_at(&["partitions"]);
        if disks[i].str_at(&["partition_table", "type"]) == Some("gpt") {
            // GRUB takes the first.
            let bios = |p: &&Value| p.get_str("type") == Some(BIOS_BOOT);
            let first = parts
                .iter()
                .filter(bios)
                .min_by_key(|p| p.get_u64("number"));
            let sector = disks[i].get_u64("logical_sector_size").unwrap_or(512);
            let bytes = first.and_then(|p| p.get_u64("sectors")?.checked_mul(sector));
            let text = "has no BIOS boot partition with room for GRUB's core";
            self.need(bytes.is_some_and(|b| b >= CORE), &path, text);
        } else {
            let first = parts.iter().filter_map(|p| p.get_u64("start_lba")).min();
            let ok = first.is_some_and(|f| f >= 63);
            self.need(
                ok,
                &path,
                "has no room for GRUB's core before its first partition",
            );
        }
    }

    fn uefi(&mut self) {
        let layout = self.layout;
        let esps = layout.arr_at(&["boot", "esps"]);
        self.need(
            !esps.is_empty(),
            "/boot/esps",
            "there is no EFI system partition",
        );
        let mut lists: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (k, e) in esps.iter().enumerate() {
            let path = format!("/boot/esps/{k}");
            let name = e.get_str("device").unwrap_or("");
            let at = e.get_str("mounted_at").unwrap_or("");
            let device = self.devices.get(name);
            let fat = device.and_then(|d| d.content?.get_str("type")) == Some("vfat");
            let kind = device.is_some_and(|d| matches!(d.kind, Some(ESP | "0xef")));
            self.need(
                fat && kind,
                &format!("{path}/device"),
                "isn't FAT of the ESP type",
            );
            let mounted = layout
                .arr_at(&["storage", "fstab"])
                .iter()
                .any(|l| l.get_str("resolves_to") == Some(name) && l.get_str("file") == Some(at));
            self.need(
                mounted,
                &format!("{path}/mounted_at"),
                "isn't what fstab has",
            );
            let files = e.arr_at(&["contents", "files"]);
            let paths: Vec<&str> = files.iter().filter_map(|f| f.get_str("path")).collect();
            let ok = !files.is_empty() && paths.len() == files.len();
            self.need(
                ok,
                &format!("{path}/contents/files"),
                "has no file, or one without a path",
            );
            for (n, f) in files.iter().enumerate() {
                let to = f.get_str("same_as");
                let there = |p: &str| paths.iter().any(|o| o.eq_ignore_ascii_case(p));
                let ok = to.is_none_or(|t| there(t) && Some(t) != f.get_str("path"));
                let at = format!("{path}/contents/files/{n}/same_as");
                self.need(ok, &at, "names no other file of the list");
            }
            lists.insert(name, paths);
        }
        let has = |device: &str, path: &str| {
            let list = lists.get(device).into_iter().flatten();
            list.into_iter().any(|p| p.eq_ignore_ascii_case(path))
        };
        let entries = layout.arr_at(&["boot", "efi", "entries"]);
        if entries.is_empty() {
            let any = lists.keys().any(|d| has(d, "EFI/BOOT/BOOTX64.EFI"));
            let text = "there is no entry, and no EFI/BOOT/BOOTX64.EFI either";
            self.need(any, "/boot/efi", text);
        }
        let numbers: Vec<&str> = entries.iter().filter_map(|e| e.get_str("number")).collect();
        let order = layout.arr_at(&["boot", "efi", "boot_order"]);
        let ok = order
            .iter()
            .all(|n| n.as_str().is_some_and(|n| numbers.contains(&n)));
        let ok = ok && numbers.len() == entries.len() && order.is_empty() == entries.is_empty();
        self.need(ok, "/boot/efi/boot_order", "doesn't fit the entries");
        for (k, e) in entries.iter().enumerate() {
            let path = format!("/boot/efi/entries/{k}");
            let part = |k: &str| e.get("partition").and_then(|p| p.get(k));
            let name = part("device").and_then(Value::as_str).unwrap_or("");
            let file = e.get_str("file").unwrap_or("").replace('\\', "/");
            let file = file.strip_prefix('/').unwrap_or("");
            let ok = has(name, file);
            self.need(
                ok,
                &format!("{path}/file"),
                "isn't in the list of the ESP's files",
            );
            let dot = file.len().checked_sub(4).and_then(|n| file.get(n..));
            let loader = dot.is_some_and(|d| d.eq_ignore_ascii_case(".efi"));
            self.need(loader, &format!("{path}/file"), "isn't a .efi file");
            let text = e.get_str("description").unwrap_or("");
            let ok = (1..=64).contains(&text.chars().count());
            self.need(
                ok,
                &format!("{path}/description"),
                "isn't 1 to 64 characters",
            );
            let disks = layout.arr_at(&["storage", "disks"]).iter();
            let mut all = disks.flat_map(|d| d.arr_at(&["partitions"]).iter());
            let real = all.find(|p| p.get_str("name") == Some(name));
            let same = |k: &str| {
                let want = real.and_then(|r| r.get_u64(k));
                want.is_some() && part(k).and_then(Value::as_u64) == want
            };
            let ok = ["number", "start_lba", "sectors"].iter().all(|k| same(k));
            self.need(
                ok,
                &format!("{path}/partition"),
                "isn't as the partition is",
            );
        }
    }

    /// Check 16.
    fn strings(&mut self, path: &str, v: &Value, depth: u32) {
        if let Some(s) = v.as_str() {
            let ok = s.len() < 4096 && !s.chars().any(char::is_control);
            self.need(ok, path, "has a control character, or is 4 KiB or longer");
        }
        // The parser has a limit of its own, but nothing here is deep.
        if depth > 32 {
            self.say(path, "is too deep");
            return;
        }
        for (i, v) in v.as_array().into_iter().flatten().enumerate() {
            self.strings(&format!("{path}/{i}"), v, depth + 1);
        }
        for (k, v) in v.as_object().into_iter().flatten() {
            if k.chars().any(char::is_control) {
                self.say(path, "has a key with a control character");
            }
            self.strings(&format!("{path}/{}", pointer(k)), v, depth + 1);
        }
    }
}

/// KEY in a JSON pointer.
pub(super) fn pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Check 8 for ext and XFS.
fn file_system(c: &Value, kind: &str, d: &Device<'_>, say: &mut dyn FnMut(&str, &str)) {
    let bytes = d.bytes;
    let list = c.arr_at(&["features"]);
    let has = |f: &str| list.iter().any(|x| x.as_str() == Some(f));
    let known: &[&str] = if kind == "xfs" { &XFS } else { &EXT };
    let ok = |f: &Value| f.as_str().is_some_and(|f| known.contains(&f));
    if list.is_empty() || !list.iter().all(ok) {
        say("/features", "is empty, or has one that isn't known");
    }
    if kind == "ext4" && !(has("has_journal") && has("extent")) {
        say("/features", "lacks has_journal or extent");
    }
    if kind == "xfs" && !(has("crc") && has("ftype")) {
        say("/features", "lacks crc or ftype");
    }
    // To blkid and the kernel ext3 is ext2 with a journal, and anything newer
    // makes either ext4.
    let journal = |f: &Value| f.as_str() == Some("has_journal");
    let old = |f: &Value| f.as_str().is_some_and(|f| EXT2.contains(&f));
    let right = match kind {
        "ext2" => list.iter().all(old),
        "ext3" => has("has_journal") && list.iter().all(|f| old(f) || journal(f)),
        _ => true,
    };
    if !right {
        say("/features", "aren't those of this type");
    }
    if NEEDS.iter().any(|(a, b)| has(a) && !has(b)) {
        say("/features", "has one without another that it needs");
    }
    let get = |k: &str| c.get_u64(k);
    let block = get("block_size").unwrap_or(0);
    if block < d.sector {
        say("/block_size", "is less than a sector of the disk");
    }
    if !block.is_power_of_two() || !(1024..=4096).contains(&block) {
        say("/block_size", "isn't 1024, 2048 or 4096");
    }
    let blocks = get("blocks").unwrap_or(0);
    if blocks == 0 || blocks.checked_mul(block).is_none_or(|b| b > bytes) {
        say("/blocks", "is missing, or more than the device has");
    }
    for key in ["free_blocks", "reserved_blocks"] {
        let there = c.get(key).filter(|v| !v.is_null());
        if there.is_some_and(|v| v.as_u64().is_none_or(|n| n >= blocks)) {
            say(&format!("/{key}"), "isn't less than blocks");
        }
    }
    // tune2fs takes no more.
    if get("reserved_blocks").is_some_and(|r| r > blocks / 2) {
        say("/reserved_blocks", "is more than half of the blocks");
    }
    if kind == "xfs" {
        if bytes < 16 * MIB {
            say("", "is an XFS under 16 MiB");
        }
        return;
    }
    if blocks < 128 {
        say("/blocks", "is fewer than 128");
    }
    let size = get("inode_size").unwrap_or(0);
    if !size.is_power_of_two() || size < 128 || size > block {
        say(
            "/inode_size",
            "isn't a power of two from 128 to the block size",
        );
    }
    let inodes = c.get("inodes").filter(|v| !v.is_null());
    let fits = |v: &Value| {
        let all = v
            .as_u64()
            .filter(|n| *n > 0)
            .and_then(|n| n.checked_mul(size));
        all.is_some_and(|a| a < bytes / 8 * 3)
    };
    if inodes.is_some_and(|v| !fits(v)) {
        say("/inodes", "is 0, or takes three eighths of the device");
    }
}

/// Check 8 for FAT.
fn fat_size(c: &Value, d: &Device<'_>, say: &mut dyn FnMut(&str, &str)) {
    let bits = c.get("fat_bits").filter(|v| !v.is_null());
    let bits = bits.map(|b| b.as_u64().unwrap_or(0));
    if bits.is_some_and(|b| !matches!(b, 12 | 16 | 32)) {
        say("/fat_bits", "isn't 12, 16 or 32");
    }
    if d.bytes < 64 << 10 {
        say("", "is a FAT under 64 KiB");
    }
    let cluster = c.get("sectors_per_cluster").filter(|v| !v.is_null());
    let cluster = cluster.map(|b| b.as_u64().unwrap_or(0));
    if cluster.is_some_and(|n| !n.is_power_of_two() || n > 128) {
        say("/sectors_per_cluster", "isn't a power of two up to 128");
        return;
    }
    // mkfs.fat only warns of too few clusters.  With a size of theirs they
    // are as they were; without one, it is no FAT32 that anyone had.
    let least = cluster.map_or(65525, |c| c.saturating_mul(8));
    let room = least.saturating_mul(d.sector);
    if bits == Some(32) && d.bytes < room {
        say("/fat_bits", "is 32 on a device too small for FAT32");
    }
    // The clusters that can be, and those that must: without a size of its
    // own mkfs.fat takes one that fits, up to 128 sectors.
    let sectors = d.bytes / d.sector;
    let most = sectors / cluster.unwrap_or(1);
    let size = cluster.unwrap_or(128);
    // Two copies of the FAT, the root directory and what is kept free.
    let own = |bits: u64| 2 * (most + 2) * bits / 8 / d.sector + 40 + 2 * size;
    let least = |bits| sectors.saturating_sub(own(bits)) / size;
    if bits == Some(12) && least(12) > 4084 {
        say("/fat_bits", "is 12 on a device too big for FAT12");
    }
    if bits == Some(16) && (most < 4085 || least(16) > 65524) {
        say("/fat_bits", "is 16, which doesn't fit the device");
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{deb, made, rlvm, set, ubuefi};
    use super::*;
    use crate::json;

    fn put(v: &mut Value, path: &str, json: &str) {
        set(v, path, json::parse(json).unwrap());
    }

    fn drop_key(v: &mut Value, path: &str) {
        let (parent, key) = path.rsplit_once('/').unwrap();
        let steps: Vec<&str> = parent.split('/').skip(1).collect();
        match v.at_mut(&steps).unwrap() {
            Value::Obj(all) => all.retain(|(k, _)| k != key),
            Value::Arr(all) => drop(all.remove(key.parse().unwrap())),
            _ => panic!("{path}"),
        }
    }

    fn push(v: &mut Value, path: &str, json: &str) {
        let steps: Vec<&str> = path.split('/').skip(1).collect();
        let all = v.at_mut(&steps).unwrap().as_array_mut().unwrap();
        all.push(json::parse(json).unwrap());
    }

    #[derive(Clone, Copy)]
    enum M {
        Deb,
        Efi,
        Lvm,
    }

    enum Do {
        /// A path and its new value.
        Put(&'static str, &'static str),
        /// It goes.
        Drop(&'static str),
        Push(&'static str, &'static str),
    }
    use Do::{Drop, Push, Put};

    /// Check, machine, what is done to its layout, and a part of the path the
    /// fault must have.
    type Case = (u32, M, Do, &'static str);

    #[allow(clippy::too_many_lines)]
    fn cases() -> Vec<Case> {
        use M::{Deb, Efi, Lvm};
        let p = "/storage/disks/0/partitions/0";
        vec![
            (1, Deb, Put("/format", "\"x\""), "/format"),
            (1, Deb, Put("/schema", "2"), "/schema"),
            (1, Deb, Drop("/os/id"), "/os"),
            (1, Deb, Put("/os/id", "\"arch\""), "/os"),
            (1, Deb, Put("/os/version_id", "\"11\""), "/os"),
            (1, Deb, Put("/firmware/mode", "\"efi\""), "/firmware/mode"),
            (
                2,
                Deb,
                Put("/storage/disks/0/name", "\"../x\""),
                "/disks/0/name",
            ),
            (
                2,
                Deb,
                Put("/storage/disks/0/partitions/1/number", "1"),
                "/number",
            ),
            (
                2,
                Deb,
                Put("/storage/disks/0/partitions/1/name", "\"vda1\""),
                "/partitions/1/name",
            ),
            (
                2,
                Lvm,
                Put("/storage/dm_devices/1/name", "\"dm-0\""),
                "/dm_devices/1/name",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/number"),
                "/partitions/0/name",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/name"),
                "/partitions/0/name",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/type"),
                "/partitions/0/type",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/start_lba"),
                "/start_lba",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/sectors"),
                "/sectors",
            ),
            (
                3,
                Deb,
                Put("/storage/disks/0/partitions/0/sectors", "0"),
                "/sectors",
            ),
            (
                3,
                Deb,
                Drop("/storage/disks/0/partitions/0/content"),
                "/content",
            ),
            (
                3,
                Deb,
                Put("/storage/disks/0/partitions/0/name", "\"vda9\""),
                "/name",
            ),
            (
                4,
                Deb,
                Put("/storage/disks/0/partitions/1/start_lba", "2048"),
                "/partitions/",
            ),
            (
                4,
                Deb,
                Put("/storage/disks/0/partitions/1/number", "5"),
                "/partitions/1",
            ),
            (
                4,
                Efi,
                Put("/storage/disks/0/partitions/1/number", "129"),
                "/number",
            ),
            (
                5,
                Deb,
                Put("/storage/disks/0/partitions/2/sectors", "27553793"),
                "/partitions/2",
            ),
            (
                5,
                Efi,
                Put("/storage/disks/0/partitions/1/sectors", "31989728"),
                "/partitions/1",
            ),
            (
                5,
                Efi,
                Put("/storage/disks/0/partitions/0/start_lba", "33"),
                "/partitions/0",
            ),
            (
                5,
                Efi,
                Drop("/storage/disks/0/partition_table/first_usable_lba"),
                "/first_usable",
            ),
            (
                5,
                Efi,
                Put("/storage/disks/0/partition_table/first_usable_lba", "2049"),
                p,
            ),
            (
                5,
                Efi,
                Put("/storage/disks/0/logical_sector_size", "520"),
                "/logical_sector",
            ),
            (
                5,
                Efi,
                Put("/storage/disks/0/size_bytes", "17179869185"),
                "/size_bytes",
            ),
            (
                6,
                Deb,
                Put("/storage/disks/0/partitions/0/type", "\"83\""),
                "/type",
            ),
            (
                6,
                Deb,
                Put("/storage/disks/0/partitions/0/type", "\"0x00\""),
                "/type",
            ),
            (
                6,
                Efi,
                Put("/storage/disks/0/partitions/1/type", "\"0x83\""),
                "/type",
            ),
            (
                6,
                Efi,
                Put("/storage/disks/0/partition_table/type", "\"sun\""),
                "/type",
            ),
            (
                6,
                Efi,
                Put("/storage/disks/0/partition_table/disk_guid", "\"x\""),
                "/disk_guid",
            ),
            (
                6,
                Deb,
                Put(
                    "/storage/disks/0/partition_table/disk_signature",
                    "\"00000000\"",
                ),
                "sig",
            ),
            (
                7,
                Deb,
                Put("/storage/disks/0/partitions/0/content/type", "\"btrfs\""),
                "/type",
            ),
            (
                7,
                Deb,
                Put(
                    "/storage/disks/0/partitions/0/content/uuid",
                    "\"DF75-11F7\"",
                ),
                "/uuid",
            ),
            (
                7,
                Deb,
                Drop("/storage/disks/0/partitions/0/content/uuid"),
                "/content/uuid",
            ),
            (
                7,
                Deb,
                Put(
                    "/storage/disks/0/partitions/1/content/uuid",
                    "\"5dac49a0-9320-405a-8aea-f90d880a43b0\"",
                ),
                "/content/uuid",
            ),
            (
                7,
                Efi,
                Put(
                    "/storage/disks/0/partitions/0/content/uuid",
                    "\"df75-11f7\"",
                ),
                "/uuid",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/features", "[]"),
                "/features",
            ),
            (
                8,
                Deb,
                Drop("/storage/disks/0/partitions/0/content/features/0"),
                "/features",
            ),
            (
                8,
                Deb,
                Drop("/storage/disks/0/partitions/0/content/features/5"),
                "/features",
            ),
            (
                8,
                Deb,
                Push("/storage/disks/0/partitions/0/content/features", "\"x\""),
                "/features",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/block_size", "3000"),
                "/block_",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/blocks", "249857"),
                "/blocks",
            ),
            (
                8,
                Deb,
                Drop("/storage/disks/0/partitions/0/content/blocks"),
                "/blocks",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/inodes", "2000000"),
                "/inodes",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/inode_size", "100"),
                "/inode_",
            ),
            (
                8,
                Deb,
                Put(
                    "/storage/disks/0/partitions/0/content/free_blocks",
                    "249856",
                ),
                "/free",
            ),
            (
                8,
                Deb,
                Put(
                    "/storage/disks/0/partitions/0/content/reserved_blocks",
                    "-1",
                ),
                "/res",
            ),
            (
                8,
                Lvm,
                Drop("/storage/disks/0/partitions/1/content/features/3"),
                "/features",
            ),
            (
                8,
                Lvm,
                Drop("/storage/disks/0/partitions/1/content/blocks"),
                "/blocks",
            ),
            (
                8,
                Efi,
                Put("/storage/disks/0/partitions/0/content/fat_bits", "33"),
                "/fat_bits",
            ),
            (
                8,
                Efi,
                Put("/storage/disks/0/partitions/0/content/fat_bits", "16"),
                "/fat_bits",
            ),
            (
                8,
                Lvm,
                Put(
                    "/storage/dm_devices/0/content",
                    r#"{"type": "vfat", "uuid": "DF75-11F7", "fat_bits": 12}"#,
                ),
                "/fat_bits",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/type", "\"ext3\""),
                "/content/features",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/type", "\"ext2\""),
                "/content/features",
            ),
            (
                8,
                Deb,
                Put("/storage/disks/0/partitions/0/content/blocks", "127"),
                "/blocks",
            ),
            (
                9,
                Efi,
                Put("/storage/disks/0/partitions/0/content/label", "\" A\""),
                "/label",
            ),
            (
                10,
                Lvm,
                Put("/storage/lvm/volume_groups/0/flags", "[\"x\"]"),
                "/0/flags",
            ),
            (
                9,
                Deb,
                Put("/storage/disks/0/partitions/1/content/label", "\"\""),
                "/label",
            ),
            (
                9,
                Deb,
                Put(
                    "/storage/disks/0/partitions/1/content/label",
                    "\"0123456789abcdef\"",
                ),
                "/label",
            ),
            (
                9,
                Lvm,
                Put(
                    "/storage/disks/0/partitions/1/content/label",
                    "\"0123456789abc\"",
                ),
                "/label",
            ),
            (
                10,
                Lvm,
                Put("/storage/lvm/volume_groups/0/name", "\"a/b\""),
                "/0/name",
            ),
            (
                10,
                Lvm,
                Put("/storage/lvm/volume_groups/0/id", "\"x\""),
                "/0/id",
            ),
            (
                10,
                Lvm,
                Put("/storage/lvm/volume_groups/0/extent_size_bytes", "3000"),
                "/extent_",
            ),
            (
                10,
                Lvm,
                Drop("/storage/lvm/volume_groups/0/status"),
                "/status",
            ),
            (
                10,
                Lvm,
                Drop("/storage/lvm/volume_groups/0/physical_volumes/0/pe_count"),
                "/0",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/physical_volumes/0/pe_count",
                    "4000",
                ),
                "0",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/physical_volumes/0/device",
                    "\"vda2\"",
                ),
                "/device",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/physical_volumes/0/dev_size_bytes",
                    "16102982656",
                ),
                "/physical_volumes/0",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/type",
                    "\"raid1\"",
                ),
                "/type",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/start_extent",
                    "1",
                ),
                "/segments/0",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/stripes",
                    "[\"pv0\", 1]",
                ),
                "/segments/0",
            ),
            (
                10,
                Lvm,
                Put(
                    "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/stripes",
                    "[\"pv7\", 0]",
                ),
                "/segments/0",
            ),
            (
                10,
                Lvm,
                Put("/storage/dm_devices/0/size_bytes", "4096"),
                "/size_bytes",
            ),
            (
                10,
                Lvm,
                Put("/storage/dm_devices/0/dm/dm_name", "\"x-y\""),
                "/dm_name",
            ),
            (
                10,
                Lvm,
                Put("/storage/dm_devices/0/slaves", "[\"vda2\"]"),
                "/slaves",
            ),
            (10, Lvm, Put("/storage/dm_devices", "[]"), "/dm_devices"),
            (
                11,
                Deb,
                Put("/storage/fstab/0/resolves_to", "null"),
                "/fstab",
            ),
            (11, Deb, Drop("/storage/fstab/0"), "/fstab"),
            (
                11,
                Deb,
                Put("/storage/fstab/1/resolves_to", "\"vdz1\""),
                "/fstab/1",
            ),
            (
                11,
                Deb,
                Put("/storage/fstab/1/resolves_to", "\"vda3\""),
                "/fstab/1",
            ),
            (11, Deb, Put("/storage/fstab/1/type", "\"xfs\""), "/fstab/1"),
            (11, Deb, Put("/storage/fstab/1/file", "\"/\""), "/fstab/1"),
            (
                11,
                Deb,
                Put("/storage/fstab/1/file", "\"/a/../b\""),
                "/fstab/1",
            ),
            (
                11,
                Deb,
                Put("/storage/fstab/1/options", "\"a b\""),
                "/fstab/1",
            ),
            (
                12,
                Deb,
                Put("/storage/fstab/1/resolves_to", "null"),
                "/fstab/1",
            ),
            (
                12,
                Deb,
                Put("/storage/fstab/3/resolves_to", "\"vda1\""),
                "/fstab/3",
            ),
            (13, Efi, Put("/boot/esps", "[]"), "/boot/esps"),
            (
                13,
                Efi,
                Put(
                    "/storage/disks/0/partitions/0/type",
                    "\"0fc63daf-8483-4772-8e79-3d69d8477de4\"",
                ),
                "/boot/esps/0/device",
            ),
            (
                13,
                Efi,
                Put("/boot/esps/0/mounted_at", "\"/efi\""),
                "/mounted_at",
            ),
            (13, Efi, Put("/boot/esps/0/contents/files", "[]"), "/files"),
            (
                13,
                Efi,
                Put("/boot/esps/0/contents/files/0/same_as", "\"EFI/x\""),
                "/same_as",
            ),
            (
                13,
                Efi,
                Put("/boot/efi/entries/0/file", "\"\\\\EFI\\\\x.efi\""),
                "/entries/0/file",
            ),
            (
                13,
                Efi,
                Put("/boot/efi/entries/0/partition/start_lba", "4096"),
                "/partition",
            ),
            (
                13,
                Efi,
                Put("/boot/efi/boot_order", "[\"0001\"]"),
                "/boot_order",
            ),
            (
                14,
                Deb,
                Put("/storage/disks/0/boot_code", "null"),
                "/storage/disks",
            ),
            (
                14,
                Deb,
                Put("/storage/disks/0/boot_code/kind", "\"lilo\""),
                "/boot_code/kind",
            ),
            (
                14,
                Deb,
                Put("/storage/disks/0/partitions/0/start_lba", "62"),
                "/storage/disks/0",
            ),
            (
                14,
                Lvm,
                Put(
                    "/storage/disks/0/partitions/0/type",
                    "\"0fc63daf-8483-4772-8e79-3d69d8477de4\"",
                ),
                "/storage/disks/0",
            ),
            (
                14,
                Efi,
                Put("/storage/disks/0/boot_code", "{\"kind\": \"grub2\"}"),
                "/boot_code",
            ),
            (
                15,
                Deb,
                Put("/boot/grub/dir", "\"/boot/grub2\""),
                "/boot/grub/dir",
            ),
            (
                15,
                Lvm,
                Put("/boot/grub/dir", "\"/boot/grub\""),
                "/boot/grub/dir",
            ),
            (
                15,
                Deb,
                Put("/boot/initramfs/generator", "\"mkinitcpio\""),
                "/generator",
            ),
            (
                16,
                Deb,
                Put("/host/hostname", "\"a\\nb\""),
                "/host/hostname",
            ),
            (
                16,
                Deb,
                Put("/storage/mounts/0/options", "\"a\\u001bb\""),
                "/mounts/0/options",
            ),
        ]
    }

    #[test]
    fn the_real_layouts_have_no_fault() {
        for f in [deb(), ubuefi(), rlvm()] {
            assert_eq!(structure(&made(&f, &[])), []);
        }
    }

    #[test]
    fn each_check_finds_what_it_is_for() {
        let good = [deb(), ubuefi(), rlvm()].map(|f| made(&f, &[]));
        let mut seen = BTreeSet::new();
        for (check, machine, change, path) in cases() {
            let mut v = good[machine as usize].clone();
            let what = match change {
                Put(p, json) => {
                    put(&mut v, p, json);
                    format!("{check}: {p} = {json}")
                }
                Drop(p) => {
                    drop_key(&mut v, p);
                    format!("{check}: no {p}")
                }
                Push(p, json) => {
                    push(&mut v, p, json);
                    format!("{check}: {p} + {json}")
                }
            };
            let faults = structure(&v);
            let hit = faults.iter().any(|f| f.path.contains(path));
            assert!(hit, "{what}: {faults:#?}");
            seen.insert(check);
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            (1..=16).collect::<Vec<_>>()
        );
    }

    #[test]
    fn what_lvm_allows_is_no_fault() {
        // `pvchange -xn`, `vgchange -xn` and `lvchange -pr`.
        let mut v = made(&rlvm(), &[]);
        let g = "/storage/lvm/volume_groups/0";
        put(&mut v, &format!("{g}/physical_volumes/0/status"), "[]");
        put(&mut v, &format!("{g}/status"), "[\"READ\", \"WRITE\"]");
        let lv = format!("{g}/logical_volumes/1/status");
        put(&mut v, &lv, "[\"READ\", \"VISIBLE\"]");
        assert_eq!(structure(&v), []);
    }

    #[test]
    fn an_lv_has_the_sectors_of_its_disk() {
        let mut v = made(&rlvm(), &[]);
        put(&mut v, "/storage/disks/0/logical_sector_size", "4096");
        put(&mut v, "/storage/dm_devices/0/content/block_size", "2048");
        let want = "/storage/dm_devices/0/content/block_size";
        let faults = structure(&v);
        let text = "is less than a sector of the disk";
        assert!(faults.iter().any(|f| f.path == want && f.text == text));
    }

    #[test]
    fn a_very_long_text_is_a_fault() {
        let mut v = made(&deb(), &[]);
        set(&mut v, "/host/hostname", "a".repeat(4096));
        assert_eq!(structure(&v).len(), 1);
        // The block of this program isn't `load`'s to read.
        let mut v = made(&deb(), &[]);
        set(&mut v, "/mondo/version", "a\nb");
        assert_eq!(structure(&v), []);
    }

    #[test]
    fn no_json_at_all_breaks_it() {
        for text in [
            "{}",
            "[]",
            "null",
            r#"{"storage": {"disks": [{}, {"logical_sector_size": 512}]}}"#,
            r#"{"storage": {"disks": 3, "fstab": [1, {}], "dm_devices": [{}],
                "lvm": {"volume_groups": [{"physical_volumes": [{}],
                  "logical_volumes": [{"segments": [{"stripes": [1, 2, 3]}]}]}]}},
                "firmware": {"mode": "uefi"}, "boot": {"esps": [{}], "efi": {"entries": [{}]}}}"#,
        ] {
            assert!(!structure(&json::parse(text).unwrap()).is_empty(), "{text}");
        }
        // Numbers at their ends.
        for (path, n) in [
            (
                "/storage/disks/0/partitions/0/sectors",
                "18446744073709551615",
            ),
            (
                "/storage/disks/0/partitions/0/start_lba",
                "18446744073709551615",
            ),
            (
                "/storage/lvm/volume_groups/0/extent_size_bytes",
                "9223372036854775808",
            ),
            (
                "/storage/lvm/volume_groups/0/physical_volumes/0/pe_count",
                "18446744073709551615",
            ),
            (
                "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/extent_count",
                "18446744073709551615",
            ),
            (
                "/storage/disks/0/partitions/1/content/blocks",
                "18446744073709551615",
            ),
        ] {
            let mut v = made(&rlvm(), &[]);
            put(&mut v, path, n);
            assert!(!structure(&v).is_empty(), "{path}");
        }
    }
}
