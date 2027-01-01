//! The checks of a finished layout, whoever made it.  They know nothing of
//! how it came about, and use nothing of `make`'s but `refuse`'s two tables.
//!
//! The numbers are those of the design's list.

use super::Fault;
use super::assemble::{DRAFT, READY};
use super::btrfs;
use super::refs::{hardware, unhex};
use super::refuse::{self, Family};
use super::tables::unescape;
use super::volumes;
use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

const NIL: &str = "00000000-0000-0000-0000-000000000000";

/// All that is wrong with LAYOUT; nothing if it can be used.
pub fn structure(layout: &Value) -> Vec<Fault> {
    // autorewritten
    let mut v = Verify {
        layout,
        faults: Vec::new(),
        devices: BTreeMap::new(),
    };
    v.system();
    // These two find the devices, which the others need.
    v.disks();
    v.volumes();
    v.contents();
    v.fstab();
    v.btrfs();
    v.sources();
    v.boot();
    for (key, value) in layout.as_object().into_iter().flatten() {
        // That one is this program's own: `load` doesn't read it.
        if key != "mondo" {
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
    /// Of an LV: its group and its name.
    dm: Option<(&'a str, &'a str)>,
}

struct Verify<'a> {
    layout: &'a Value,
    faults: Vec<Fault>,
    /// By name, as in `vda1` and `dm-0`.
    devices: BTreeMap<String, Device<'a>>,
}

/// The value of KEY in V; `None` when it is missing or null.
fn there<'v>(v: &'v Value, key: &str) -> Option<&'v Value> {
    v.get(key).filter(|value| !value.is_null())
}

/// Whether TEXT has nothing but hex digits in lower case.
fn hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether TEXT is a GUID in lower case, and not 0.
fn guid(text: &str) -> bool {
    let lengths = text.split('-').map(str::len);
    lengths.eq([8, 4, 4, 4, 12]) && text.split('-').all(hex) && text != NIL
}

/// Whether TEXT is an id as LVM makes them, of its alphabet of 64.
fn lvm_id(text: &str) -> bool {
    let lengths = text.split('-').map(str::len);
    let letter = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#' | b'-');
    lengths.eq([6, 4, 4, 4, 4, 4, 6]) && text.bytes().all(letter)
}

/// Device mapper's name of the volume LV in the group VG: a `-` in either is
/// doubled.  It is written out here, since a check of `volumes::dm_name` by itself
/// would find nothing.
fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// KEY in a JSON pointer.
pub(super) fn pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

impl Verify<'_> {
    fn say(&mut self, path: &str, text: impl Into<String>) {
        self.faults.push(Fault {
            path: path.into(),
            text: text.into(),
        });
    }

    /// Says TEXT of PATH unless OK.
    fn need(&mut self, ok: bool, path: &str, text: &str) {
        if !ok {
            self.say(path, text);
        }
    }

    /// Check 1.
    fn system(&mut self) {
        // autorewritten
        let layout = self.layout;
        let format = matches!(layout.get_str("format"), Some(DRAFT | READY));
        let text = "is neither bko-holt nor bko-mondo-draft";
        self.need(format, "/format", text);
        let schema = layout.get_u64("schema") == Some(1);
        self.need(schema, "/schema", "isn't 1");
        let mode = layout.str_at(&["firmware", "mode"]);
        let mode = matches!(mode, Some("bios" | "uefi"));
        self.need(mode, "/firmware/mode", "is neither bios nor uefi");
        let known = self.family().is_some();
        self.need(known, "/os", "isn't a system that can be restored");
    }

    /// The system's family, if it is one that can be restored.
    fn family(&self) -> Option<Family> {
        let os = self.layout.get("os")?;
        let get = |key| os.get_str(key).filter(|value| !value.is_empty());
        let (version, codename) = (get("version_id"), get("version_codename"));
        // One of them must be there, also for a system that is taken in any version.
        version.or(codename)?;
        refuse::family(get("id")?, version, codename)
    }

    /// Check 16, for V at PATH and all that is in it.
    fn strings(&mut self, path: &str, v: &Value, depth: u32) {
        // autorewritten
        if let Value::Str(text) = v {
            let ok = text.len() < 4096 && !text.contains(char::is_control);
            self.need(ok, path, "has a control character, or is 4 KiB or longer");
        }
        // The parser has a limit of its own, but nothing here is deep.
        if depth > 32 {
            self.say(path, "is too deep");
            return;
        }
        match v {
            Value::Arr(all) => {
                for (i, v) in all.iter().enumerate() {
                    self.strings(&format!("{path}/{i}"), v, depth + 1);
                }
            }
            Value::Obj(all) => {
                for (key, v) in all {
                    let ok = !key.contains(char::is_control);
                    self.need(ok, path, "has a key with a control character");
                    self.strings(&format!("{path}/{}", pointer(key)), v, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// A disk with a partition table, as the checks of its partitions need it.
struct PartedDisk<'a> {
    path: &'a str,
    name: &'a str,
    /// Whether the table is a GPT; else it is an MBR.
    gpt: bool,
    /// An MBR's.
    signature: &'a str,
    /// A GPT's, as the layout has it.
    first_usable: Option<u64>,
    /// The bytes of a sector, and how many sectors there are.
    sector: u64,
    sectors: u64,
}

impl PartedDisk<'_> {
    /// The first sector that the table leaves free, and the one after the last.
    fn usable(&self) -> (u64, u64) {
        match (self.gpt, self.sector) {
            (false, _) => (1, self.sectors.min(1 << 32)),
            (true, 4096) => (6, self.sectors.saturating_sub(5)),
            (true, _) => (34, self.sectors.saturating_sub(33)),
        }
    }
}

/// The place of a partition: its first sector and the one after its last.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PartSpan {
    start: u64,
    end: u64,
    path: String,
}

/// Whether TEXT can be the kernel's name of a disk, such as `vda` or `nvme0n1`.
fn disk_name(text: &str) -> bool {
    text.len() <= 32
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Whether TEXT is hex digits in lower case, as many as ZERO has, and isn't ZERO.
fn hex_not_zero(text: &str, zero: &str) -> bool {
    text.len() == zero.len() && hex(text) && text != zero
}

/// Whether TEXT is a type in an MBR, such as `0x83`, and not that of an empty entry.
fn mbr_type(text: &str) -> bool {
    text.strip_prefix("0x")
        .is_some_and(|digits| hex_not_zero(digits, "00"))
}

/// Whether KIND, a type in an MBR, is one of an extended partition.
fn extended(kind: Option<&str>) -> bool {
    matches!(kind, Some("0x05" | "0x0f" | "0x85"))
}

impl<'a> Verify<'a> {
    /// Checks 2 to 6.
    fn disks(&mut self) {
        // autorewritten
        let all = self.layout.arr_at(&["storage", "disks"]);
        self.need(!all.is_empty(), "/storage/disks", "there is none");
        let mut names = BTreeSet::new();
        for (i, d) in all.iter().enumerate() {
            let path = format!("/storage/disks/{i}");
            let name = d.get_str("name").unwrap_or("");
            let at = format!("{path}/name");
            self.need(disk_name(name), &at, "is no disk's name");
            self.need(names.insert(name), &at, "is there twice");
            self.disk(d, &path, name);
        }
    }

    fn disk(&mut self, d: &'a Value, path: &str, name: &str) {
        // autorewritten
        let at = |key: &str| format!("{path}/{key}");
        let Some(sector @ (512 | 4096)) = d.get_u64("logical_sector_size") else {
            self.say(&at("logical_sector_size"), "is neither 512 nor 4096");
            return;
        };
        let bytes = d.get_u64("size_bytes").unwrap_or(0);
        let whole = bytes > 0 && bytes.is_multiple_of(sector);
        self.need(whole, &at("size_bytes"), "isn't a number of sectors");
        let bare = there(d, "content").is_none();
        self.need(bare, &at("content"), "a whole disk can't have one here");

        let of_table = |key| d.str_at(&["partition_table", key]);
        let gpt = match of_table("type") {
            Some("gpt") => true,
            Some("dos") => false,
            _ => {
                self.say(&at("partition_table/type"), "is neither gpt nor dos");
                return;
            }
        };
        let signature = of_table("disk_signature").unwrap_or("");
        if gpt {
            let ok = of_table("disk_guid").is_some_and(guid);
            let text = "isn't a GUID in lower case, or is 0";
            self.need(ok, &at("partition_table/disk_guid"), text);
        } else {
            let ok = hex_not_zero(signature, "00000000");
            let text = "isn't 8 hex digits in lower case, or is 0";
            self.need(ok, &at("partition_table/disk_signature"), text);
        }

        let disk = PartedDisk {
            path,
            name,
            gpt,
            signature,
            first_usable: d.u64_at(&["partition_table", "first_usable_lba"]),
            sector,
            sectors: bytes / sector,
        };
        let parts = d.arr_at(&["partitions"]);
        let some = !parts.is_empty();
        self.need(some, &at("partitions"), "there is no partition");
        for (j, p) in parts.iter().enumerate() {
            self.part(p, &format!("{path}/partitions/{j}"), &disk);
        }
        self.places(parts, &disk);
    }

    /// Checks 2, 3 and 6 for P, a partition of DISK.
    fn part(&mut self, p: &'a Value, path: &str, disk: &PartedDisk<'_>) {
        // autorewritten
        let at = |key: &str| format!("{path}/{key}");
        let gpt = disk.gpt;

        let number = p.get_u64("number").unwrap_or(0);
        // After a digit there is a `p`: `vda1`, but `nvme0n1p1`.
        let digit = disk.name.ends_with(|c: char| c.is_ascii_digit());
        let right = format!("{}{}{number}", disk.name, if digit { "p" } else { "" });
        let name = p.get_str("name").unwrap_or("");
        let text = format!("isn't {right}, the disk's with its number");
        self.need(name == right, &at("name"), &text);

        let sectors = p.get_u64("sectors").unwrap_or(0);
        self.need(sectors > 0, &at("sectors"), "is missing or 0");
        let start = p.get_u64("start_lba");
        self.need(start.is_some(), &at("start_lba"), "is missing");
        let text = "is missing; an empty partition has null";
        self.need(p.get("content").is_some(), &at("content"), text);

        let kind = p.get_str("type");
        let (ok, text) = if gpt {
            let text = "isn't a GUID in lower case, or is 0";
            (kind.is_some_and(guid), text)
        } else {
            let text = "isn't an MBR type such as 0x83";
            (kind.is_some_and(mbr_type), text)
        };
        self.need(ok, &at("type"), text);
        let uuid = there(p, "uuid");
        let ok = uuid.is_none_or(|u| gpt && u.as_str().is_some_and(guid));
        self.need(ok, &at("uuid"), "isn't a GUID in lower case, on GPT");
        let label = there(p, "partlabel");
        let fits = |l: &str| !l.is_empty() && l.encode_utf16().count() <= 36;
        let ok = label.is_none_or(|l| gpt && l.as_str().is_some_and(fits));
        self.need(ok, &at("partlabel"), "isn't up to 36 characters, on GPT");
        let content = there(p, "content");
        let ok = gpt || !extended(kind) || content.is_none();
        let text = "an extended partition can't have one";
        self.need(ok, &at("content"), text);

        let partuuid = if gpt {
            uuid.and_then(Value::as_str).map(Into::into)
        } else {
            // As the kernel makes one up.
            Some(format!("{}-{number:02x}", disk.signature))
        };
        let device = Device {
            path: path.into(),
            bytes: sectors.checked_mul(disk.sector).unwrap_or(0),
            sector: disk.sector,
            content,
            kind,
            partuuid,
            partlabel: label.and_then(Value::as_str),
            dm: None,
        };
        let once = self.devices.insert(name.into(), device).is_none();
        self.need(once, &at("name"), "is there twice");
    }

    /// Checks 2, 4 and 5: the numbers and places of PARTS, all those of DISK.
    fn places(&mut self, parts: &[Value], disk: &PartedDisk<'_>) {
        // autorewritten
        let (gpt, first) = (disk.gpt, disk.first_usable);
        let (low, high) = disk.usable();
        let most = if gpt { 128 } else { 60 };
        let (mut numbers, mut uuids) = (BTreeSet::new(), BTreeSet::new());
        let (mut spans, mut outer, mut logical) = (Vec::new(), Vec::new(), Vec::new());
        for (j, p) in parts.iter().enumerate() {
            let path = format!("{}/partitions/{j}", disk.path);
            let get = |key| p.get_u64(key).unwrap_or(0);
            let (number, start) = (get("number"), get("start_lba"));
            let at = format!("{path}/number");
            let ok = (1..=most).contains(&number);
            self.need(ok, &at, "is out of range");
            self.need(numbers.insert(number), &at, "is there twice");
            let uuid = p.get_str("uuid").filter(|_| gpt);
            let once = uuid.is_none_or(|u| uuids.insert(u));
            self.need(once, &format!("{path}/uuid"), "is there twice");
            let Some(end) = start.checked_add(get("sectors")) else {
                self.say(&path, "ends beyond any disk");
                continue;
            };
            let ok = start >= low && end <= high;
            let text = "isn't between the first and the last usable sector";
            self.need(ok, &path, text);
            let ok = !gpt || first.is_some_and(|f| start >= f);
            self.need(ok, &path, "starts before first_usable_lba");
            let span = PartSpan { start, end, path };
            if !gpt && number > 4 {
                logical.push((number, span));
            } else if !gpt && extended(p.get_str("type")) {
                outer.push(span);
            } else {
                spans.push(span);
            }
        }
        let ok = !gpt || first.is_some_and(|f| f >= low);
        let at = format!("{}/partition_table/first_usable_lba", disk.path);
        self.need(ok, &at, "is missing, or inside the table");
        self.logical_places(logical, &outer);
        spans.extend(outer.into_iter().take(1));
        self.overlap(spans);
    }

    /// Checks 4 and 5 for the LOGICAL partitions of an MBR, each with its number.
    /// OUTER are the extended ones, of which there can be one.
    fn logical_places(&mut self, mut logical: Vec<(u64, PartSpan)>, outer: &[PartSpan]) {
        // autorewritten
        for second in outer.iter().skip(1) {
            self.say(&second.path, "is a second extended partition");
        }
        for (_, l) in &logical {
            let holds = |o: &PartSpan| o.start < l.start && l.end <= o.end;
            let inside = outer.first().is_some_and(holds);
            self.need(inside, &l.path, "isn't inside an extended partition");
        }
        // sfdisk gives them the next number each, whatever the layout has.
        let mut numbers: Vec<_> = logical.iter().map(|(n, l)| (*n, &l.path)).collect();
        numbers.sort_unstable();
        for (right, (number, path)) in (5..).zip(numbers) {
            let text = "leaves a gap in the numbers of the logical ones";
            self.need(number <= right, &format!("{path}/number"), text);
        }
        // Each has a table of its own in the sector before it.
        for (_, l) in &mut logical {
            l.start = l.start.saturating_sub(1);
        }
        self.overlap(logical.into_iter().map(|(_, l)| l).collect());
    }

    fn overlap(&mut self, mut spans: Vec<PartSpan>) {
        spans.sort_unstable();
        let mut end = 0;
        for s in spans {
            self.need(s.start >= end, &s.path, "overlaps the one before it");
            end = end.max(s.end);
        }
    }
}

/// A PV of a group: its device and its extents.
struct Pv<'a> {
    device: &'a str,
    extents: u64,
    /// The runs that LVs have, each as its first extent and the one after its last.
    used: Vec<(u64, u64)>,
}

impl Pv<'_> {
    /// Gives an LV the extents from FIRST up to END.  False if they aren't all there and free.
    fn take(&mut self, first: u64, end: u64) -> bool {
        let meets = |&(a, b): &(u64, u64)| first < b && a < end;
        let free = end <= self.extents && !self.used.iter().any(meets);
        self.used.push((first, end));
        free
    }
}

/// What a group says of an LV: its bytes and the devices it is on.
struct Lv<'a> {
    bytes: u64,
    on: BTreeSet<&'a str>,
}

/// Whether LVM takes TEXT as the name of a group or of a volume.
fn lvm_name(text: &str) -> bool {
    let letter = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'.' | b'-');
    (1..=127).contains(&text.len())
        && !text.starts_with('-')
        && !matches!(text, "." | "..")
        && text.bytes().all(letter)
}

impl<'a> Verify<'a> {
    /// Checks 2 and 10.
    fn volumes(&mut self) {
        // autorewritten
        let groups = self.layout.arr_at(&["storage", "lvm", "volume_groups"]);
        let (mut names, mut ids) = (BTreeSet::new(), BTreeSet::new());
        // By the names of their group and their own.
        let mut lvs = BTreeMap::new();
        for (i, g) in groups.iter().enumerate() {
            let path = format!("/storage/lvm/volume_groups/{i}");
            let vg = g.get_str("name").unwrap_or("");
            let at = format!("{path}/name");
            self.need(lvm_name(vg), &at, "is no name for LVM");
            self.need(names.insert(vg), &at, "is there twice");
            for (name, lv) in self.group(g, &path, &mut ids) {
                if lvs.insert((vg, name), lv).is_some() {
                    self.say(&path, format!("has the volume {name} twice"));
                }
            }
        }
        self.dm_devices(&lvs);
    }

    /// The other half of check 10: each of LVS, those of the groups, has its device.
    fn dm_devices(&mut self, lvs: &BTreeMap<(&'a str, &'a str), Lv<'a>>) {
        // autorewritten
        let mut seen = BTreeSet::new();
        let all = self.layout.arr_at(&["storage", "dm_devices"]);
        for (i, d) in all.iter().enumerate() {
            let path = format!("/storage/dm_devices/{i}");
            let at = |key: &str| format!("{path}/{key}");
            let name = d.get_str("name").unwrap_or("");
            let number = name.strip_prefix("dm-");
            let ok = number.is_some_and(|n| n.parse::<u32>().is_ok());
            self.need(ok, &at("name"), "isn't dm- and a number");

            let of_dm = |key| d.str_at(&["dm", key]).unwrap_or("");
            let (vg, lv) = (of_dm("vg"), of_dm("lv"));
            let dm = dm_name(vg, lv);
            let mapper = of_dm("mapper_path").strip_prefix("/dev/mapper/");
            let ok = of_dm("dm_name") == dm && mapper == Some(&dm);
            self.need(ok, &at("dm/dm_name"), &format!("isn't {dm}"));
            let lvm = of_dm("target") == "lvm";
            self.need(lvm, &at("dm/target"), "isn't lvm");
            self.need(seen.insert((vg, lv)), &path, "is there twice");

            let bytes = d.get_u64("size_bytes").unwrap_or(0);
            let slaves = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
            let slaves: BTreeSet<&str> = slaves.collect();
            if let Some(own) = lvs.get(&(vg, lv)) {
                let same = bytes == own.bytes;
                self.need(same, &at("size_bytes"), "isn't the volume's");
                let text = "aren't the partitions the volume is on";
                self.need(slaves == own.on, &at("slaves"), text);
            } else {
                self.say(&path, "is a volume that no group has");
            }
            let text = "is missing; an empty volume has null";
            self.need(d.get("content").is_some(), &at("content"), text);

            let under = slaves.iter().filter_map(|s| self.devices.get(*s));
            let device = Device {
                path: path.clone(),
                bytes,
                sector: under.map(|d| d.sector).max().unwrap_or(512),
                content: there(d, "content"),
                kind: None,
                partuuid: None,
                partlabel: None,
                dm: Some((vg, lv)),
            };
            let once = self.devices.insert(name.into(), device).is_none();
            self.need(once, &at("name"), "is there twice");
        }
        for (vg, lv) in lvs.keys().filter(|names| !seen.contains(names)) {
            self.say("/storage/dm_devices", format!("{vg}/{lv} has none"));
        }
    }

    /// The group G, at PATH.  Returns its LVs with their names; IDS are all the ids so far.
    fn group(
        &mut self,
        g: &'a Value,
        path: &str,
        ids: &mut BTreeSet<&'a str>,
    ) -> Vec<(&'a str, Lv<'a>)> {
        // autorewritten
        self.new_id(g, path, ids);
        let extent = g.get_u64("extent_size_bytes").unwrap_or(0);
        let ok = extent >= 1024 && (extent.is_power_of_two() || extent.is_multiple_of(128 << 10));
        let at = format!("{path}/extent_size_bytes");
        self.need(ok, &at, "is no size for an extent");
        self.flags(g, path, &["READ", "WRITE"], &["RESIZEABLE"]);
        let mut pvs = self.physical_volumes(g, path, extent, ids);

        let mut lvs = Vec::new();
        for (i, lv) in g.arr_at(&["logical_volumes"]).iter().enumerate() {
            let path = format!("{path}/logical_volumes/{i}");
            let name = lv.get_str("name").unwrap_or("");
            let at = format!("{path}/name");
            self.need(lvm_name(name), &at, "is no name for LVM");
            self.new_id(lv, &path, ids);
            // `load` fills one without WRITE too, and makes it read-only after.
            self.flags(lv, &path, &["READ", "VISIBLE"], &["WRITE"]);
            let (extents, on) = self.segments(lv, &path, extent, &mut pvs);
            let bytes = extents.checked_mul(extent).unwrap_or(0);
            let ok = bytes > 0 && lv.get_u64("size_bytes") == Some(bytes);
            let at = format!("{path}/size_bytes");
            self.need(ok, &at, "isn't what its segments have");
            lvs.push((name, Lv { bytes, on }));
        }
        lvs
    }

    /// The PVs of the group G, by their names.
    fn physical_volumes(
        &mut self,
        g: &'a Value,
        path: &str,
        extent: u64,
        ids: &mut BTreeSet<&'a str>,
    ) -> BTreeMap<&'a str, Pv<'a>> {
        // autorewritten
        let mut pvs = BTreeMap::new();
        let mut devices = BTreeSet::new();
        for (i, p) in g.arr_at(&["physical_volumes"]).iter().enumerate() {
            let path = format!("{path}/physical_volumes/{i}");
            self.new_id(p, &path, ids);
            self.flags(p, &path, &[], &["ALLOCATABLE"]);

            let sizes = ["dev_size_bytes", "pe_start_bytes", "pe_count"];
            let sizes = sizes.map(|key| p.get_u64(key));
            let (size, start, extents) = if let [Some(a), Some(b), Some(c)] = sizes {
                (a, b, c)
            } else {
                self.say(&path, "lacks dev_size_bytes, pe_start_bytes or pe_count");
                (0, 0, 0)
            };
            let end = extents.checked_mul(extent);
            let end = end.and_then(|bytes| bytes.checked_add(start));
            let ok = start > 0 && end.is_some_and(|e| e <= size);
            self.need(ok, &path, "has more extents than room");

            let device = p.get_str("device").unwrap_or("");
            let is_this = |c: &Value| {
                c.get_str("uuid") == p.get_str("id") && c.get_str("type") == Some("LVM2_member")
            };
            let own = self.devices.get(device);
            let own = own.filter(|d| d.content.is_some_and(is_this));
            // Both in whole KiB.
            let fits = own.is_none_or(|d| size / 1024 <= d.bytes / 1024);
            let (member, at) = (own.is_some(), format!("{path}/device"));
            self.need(member, &at, "isn't a partition with this PV on it");
            self.need(fits, &path, "is bigger than its partition");
            self.need(devices.insert(device), &at, "is there twice");

            let pv = Pv {
                device,
                extents,
                used: Vec::new(),
            };
            let name = p.get_str("name").unwrap_or("");
            let once = pvs.insert(name, pv).is_none();
            self.need(once, &format!("{path}/name"), "is there twice");
        }
        let at = format!("{path}/physical_volumes");
        self.need(!pvs.is_empty(), &at, "there is none");
        pvs
    }

    /// The id of V, a group or a part of one.  IDS are those before it.
    fn new_id(&mut self, v: &'a Value, path: &str, ids: &mut BTreeSet<&'a str>) {
        let id = v.get_str("id").unwrap_or("");
        let ok = lvm_id(id) && ids.insert(id);
        let text = "isn't one of LVM's ids, or there twice";
        self.need(ok, &format!("{path}/id"), text);
    }

    /// The status and the flags of V, a group or a part of one: all of NEEDED, and else only
    /// some of MORE.  Any other says that the group is in use elsewhere, or not whole.
    fn flags(&mut self, v: &Value, path: &str, needed: &[&str], more: &[&str]) {
        // autorewritten
        let status = v.get("status").and_then(Value::as_array);
        let ok = status.is_some_and(|all| {
            let has = |flag: &&str| all.iter().any(|f| f.as_str() == Some(flag));
            let known = |flag: &str| needed.contains(&flag) || more.contains(&flag);
            needed.iter().all(has) && all.iter().all(|f| f.as_str().is_some_and(known))
        });
        let text = "is missing, lacks a flag, or has one that can't be made";
        self.need(ok, &format!("{path}/status"), text);
        let flags = there(v, "flags");
        let none = flags.is_none_or(|f| f.as_array().is_some_and(Vec::is_empty));
        self.need(none, &format!("{path}/flags"), "aren't empty");
    }

    /// The segments of LV, which take their extents from PVS.  Returns how many extents
    /// they have, and the devices they are on.
    fn segments(
        &mut self,
        lv: &'a Value,
        path: &str,
        extent: u64,
        pvs: &mut BTreeMap<&'a str, Pv<'a>>,
    ) -> (u64, BTreeSet<&'a str>) {
        // autorewritten
        let (mut next, mut on) = (0u64, BTreeSet::new());
        for (i, s) in lv.arr_at(&["segments"]).iter().enumerate() {
            let path = format!("{path}/segments/{i}");
            let striped = s.get_str("type") == Some("striped");
            self.need(striped, &format!("{path}/type"), "isn't striped");
            let follows = s.get_u64("start_extent") == Some(next);
            self.need(follows, &path, "leaves a gap, or overlaps");

            // Each stripe is a PV's name and the first extent there.
            let (pairs, odd) = s.arr_at(&["stripes"]).as_chunks::<2>();
            let n = pairs.len() as u64;
            let count = s.get_u64("extent_count").unwrap_or(0);
            let counted = odd.is_empty() && s.get_u64("stripe_count") == Some(n);
            if n == 0 || !counted || count == 0 || count % n != 0 {
                self.say(&path, "its stripes don't fit its extents");
                continue;
            }
            // In sectors: LVM takes no less than 4 KiB, and no more than an extent.
            let size = s.get_u64("stripe_size").unwrap_or(0);
            let ok = size.is_power_of_two() && (8..=extent / 512).contains(&size);
            let text = "is missing, or is no size for a stripe";
            self.need(n == 1 || ok, &format!("{path}/stripe_size"), text);
            for [name, first] in pairs {
                let first = first.as_u64().unwrap_or(u64::MAX);
                let end = first.saturating_add(count / n);
                let pv = pvs.get_mut(name.as_str().unwrap_or(""));
                let free = pv.is_some_and(|pv| {
                    on.insert(pv.device);
                    pv.take(first, end)
                });
                let text = "is on extents that aren't there, or used twice";
                self.need(free, &path, text);
            }
            next = next.saturating_add(count);
        }
        (next, on)
    }
}

const MIB: u64 = 1 << 20;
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
/// A feature that mke2fs or mkfs.xfs refuses without the other.
const NEEDS: [(&str, &str); 5] = [
    ("resize_inode", "sparse_super"),
    ("64bit", "extent"),
    ("orphan_file", "has_journal"),
    ("metadata_csum_seed", "metadata_csum"),
    ("inobtcount", "finobt"),
];
/// Those of a btrfs that `load` passes to mkfs, and those of them that the kernel
/// can read past.
const BTRFS: [&str; 3] = ["extended_iref", "skinny_metadata", "no_holes"];
const BTRFS_RO: [&str; 2] = ["free_space_tree", "block_group_tree"];
/// What mkfs.f2fs can turn on without a table of its own.
const F2FS: [&str; 11] = [
    "encrypt",
    "extra_attr",
    "project_quota",
    "inode_checksum",
    "flexible_inline_xattr",
    "quota",
    "inode_crtime",
    "lost_found",
    "verity",
    "sb_checksum",
    "compression",
];
/// Those that it makes only with `extra_attr` (1.16.0, run).
const F2FS_EXTRA: [&str; 5] = [
    "project_quota",
    "inode_checksum",
    "flexible_inline_xattr",
    "inode_crtime",
    "compression",
];
const NILFS2: [&str; 1] = ["block_count"];

// What is said of more than one type.
const UNKNOWN_FEATURE: &str = "have one that isn't known";
const NEEDS_ANOTHER: &str = "has one without another that it needs";
const BAD_BLOCK: &str = "is no size for this type, or less than a sector of the disk";
const TOO_LARGE: &str = "is more than the device has";

/// Whether TEXT is the id of a FAT, `DF75-11F7`, and not 0.
fn fat_id(text: &str) -> bool {
    let digit = |b: u8| matches!(b, b'0'..=b'9' | b'A'..=b'F' | b'-');
    text.split('-').map(str::len).eq([4, 4]) && text.bytes().all(digit) && text != "0000-0000"
}

impl Verify<'_> {
    /// Checks 7 to 9.
    fn contents(&mut self) {
        // autorewritten
        let mut uuids = BTreeSet::new();
        for device in self.devices.values() {
            let Some(content) = device.content else {
                continue;
            };
            let mut check = ContentCheck {
                content,
                device,
                path: format!("{}/content", device.path),
                faults: &mut self.faults,
            };
            let kind = content.get_str("type").unwrap_or("");
            // The form of its id, and how many bytes its label can have.
            let (is_id, most): (fn(&str) -> bool, usize) = match kind {
                "ext2" | "ext3" | "ext4" => (guid, 16),
                "xfs" => (guid, 12),
                "btrfs" => (guid, 255),
                "f2fs" => (guid, 512),
                "nilfs2" => (guid, 80),
                "swap" => (guid, 15),
                "vfat" => (fat_id, 11),
                "LVM2_member" => (lvm_id, 0),
                _ => {
                    check.need(false, "type", "is no type that can be made");
                    continue;
                }
            };
            let uuid = content.get_str("uuid").unwrap_or("");
            let text = "is missing, is 0, or isn't in the form of this type";
            check.need(is_id(uuid), "uuid", text);
            check.need(uuids.insert(uuid), "uuid", "is there twice");
            check.label(kind, most);
            match kind {
                "btrfs" => check.btrfs(),
                "f2fs" => check.f2fs(),
                "nilfs2" => check.nilfs2(),
                "swap" => check.swap(),
                "vfat" => check.fat(),
                "LVM2_member" => {}
                _ => check.ext_or_xfs(kind),
            }
        }
    }
}

/// The checks of what is on one device.
struct ContentCheck<'c> {
    content: &'c Value,
    device: &'c Device<'c>,
    /// The content's.
    path: String,
    faults: &'c mut Vec<Fault>,
}

impl<'c> ContentCheck<'c> {
    /// Says TEXT of KEY in the content, or of the content if KEY is empty, unless OK.
    fn need(&mut self, ok: bool, key: &str, text: &str) {
        if !ok {
            let slash = if key.is_empty() { "" } else { "/" };
            self.faults.push(Fault {
                path: format!("{}{slash}{key}", self.path),
                text: text.into(),
            });
        }
    }

    /// The number KEY, 0 if there is none.
    fn number(&self, key: &str) -> u64 {
        self.content.get_u64(key).unwrap_or(0)
    }

    /// The names in the list KEY, an empty one for what is no text.
    fn names(&self, key: &str) -> Vec<&'c str> {
        let all = self.content.arr_at(&[key]).iter();
        all.map(|name| name.as_str().unwrap_or("")).collect()
    }

    /// Whether the device has room for COUNT blocks of SIZE bytes.
    fn has_room(&self, count: u64, size: u64) -> bool {
        let bytes = count.checked_mul(size);
        bytes.is_some_and(|bytes| bytes <= self.device.bytes)
    }

    /// Check 9: at MOST so many bytes.
    fn label(&mut self, kind: &str, most: usize) {
        // autorewritten
        let Some(label) = there(self.content, "label") else {
            return;
        };
        let label = label.as_str().unwrap_or("");
        let ok = (1..=most).contains(&label.len());
        self.need(ok, "label", "is empty, or too long for this type");
        if kind == "vfat" {
            // What mkfs.fat takes, in any locale.
            let odd = |c: char| !matches!(c, ' '..='~') || "*?.,;:/\\|+=<>[]\"".contains(c);
            let ok = !label.starts_with(' ') && !label.contains(odd);
            self.need(ok, "label", "has a character that mkfs.fat doesn't take");
        }
    }

    fn ext_or_xfs(&mut self, kind: &str) {
        // autorewritten
        let (content, bytes) = (self.content, self.device.bytes);
        self.ext_or_xfs_features(kind);

        let block = self.number("block_size");
        let ok = block >= self.device.sector;
        self.need(ok, "block_size", "is less than a sector of the disk");
        let ok = matches!(block, 1024 | 2048 | 4096);
        self.need(ok, "block_size", "isn't 1024, 2048 or 4096");
        let blocks = self.number("blocks");
        let ok = blocks > 0 && self.has_room(blocks, block);
        let text = "is missing, or more than the device has";
        self.need(ok, "blocks", text);
        for key in ["free_blocks", "reserved_blocks"] {
            let less = |v: &Value| v.as_u64().is_some_and(|n| n < blocks);
            let ok = there(content, key).is_none_or(less);
            self.need(ok, key, "isn't less than blocks");
        }
        // tune2fs takes no more.
        let ok = self.number("reserved_blocks") <= blocks / 2;
        let text = "is more than half of the blocks";
        self.need(ok, "reserved_blocks", text);
        if kind == "xfs" {
            self.need(bytes >= 16 * MIB, "", "is an XFS under 16 MiB");
            return;
        }

        self.need(blocks >= 128, "blocks", "is fewer than 128");
        let size = self.number("inode_size");
        let ok = size.is_power_of_two() && (128..=block).contains(&size);
        let text = "isn't a power of two from 128 to the block size";
        self.need(ok, "inode_size", text);
        let fits = |inodes: &Value| {
            let inodes = inodes.as_u64().filter(|n| *n > 0);
            let all = inodes.and_then(|n| n.checked_mul(size));
            all.is_some_and(|all| all < bytes / 8 * 3)
        };
        let ok = there(content, "inodes").is_none_or(fits);
        let text = "is 0, or takes three eighths of the device";
        self.need(ok, "inodes", text);
    }

    fn ext_or_xfs_features(&mut self, kind: &str) {
        // autorewritten
        let features = self.names("features");
        let has = |name: &str| features.contains(&name);
        let known: &[&str] = if kind == "xfs" { &XFS } else { &EXT };
        let ok = !features.is_empty() && features.iter().all(|f| known.contains(f));
        let text = "is empty, or has one that isn't known";
        self.need(ok, "features", text);
        // To blkid and the kernel ext3 is ext2 with a journal, and anything newer
        // makes either ext4.
        let of_ext2 = |f: &&str| EXT2.contains(f);
        let (ok, text) = match kind {
            "xfs" => (has("crc") && has("ftype"), "lacks crc or ftype"),
            "ext4" => (
                has("has_journal") && has("extent"),
                "lacks has_journal or extent",
            ),
            "ext3" => {
                let of_ext3 = |f: &&str| of_ext2(f) || *f == "has_journal";
                let ok = has("has_journal") && features.iter().all(of_ext3);
                (ok, "aren't those of this type")
            }
            _ => (features.iter().all(of_ext2), "aren't those of this type"),
        };
        self.need(ok, "features", text);
        let ok = NEEDS.iter().all(|(one, other)| !has(one) || has(other));
        self.need(ok, "features", NEEDS_ANOTHER);
    }

    /// The features that `load` tells mkfs of a btrfs, an F2FS or a NILFS2: the list must
    /// be there, and have none but those KNOWN.
    fn known_features(&mut self, known: &[&str]) {
        let there_are = self.content.get_arr("features").is_some();
        self.need(there_are, "features", "are missing");
        let ok = self.names("features").iter().all(|f| known.contains(f));
        self.need(ok, "features", UNKNOWN_FEATURE);
    }

    fn btrfs(&mut self) {
        // autorewritten
        let (content, sector) = (self.content, self.device.sector);
        self.known_features(&BTRFS);
        let key = "compat_ro_features";
        let ro = self.names(key);
        let there_are = content.get_arr(key).is_some();
        let ok = there_are && ro.iter().all(|f| BTRFS_RO.contains(f));
        self.need(ok, key, UNKNOWN_FEATURE);
        // The kernel doesn't take the one without the others.
        let ok = !ro.contains(&"block_group_tree")
            || (ro.contains(&"free_space_tree") && self.names("features").contains(&"no_holes"));
        let text = "have block_group_tree without free_space_tree and no_holes";
        self.need(ok, key, text);

        let ok = self.number("sector_size") == 4096 && sector <= 4096;
        let text = "isn't 4096, or less than a sector of the disk";
        self.need(ok, "sector_size", text);
        let node = self.number("node_size");
        let ok = node.is_power_of_two() && (4096..=65536).contains(&node);
        self.need(ok, "node_size", "is no size for this type");
        let sum = content.get_str("checksum");
        let ok = matches!(sum, Some("crc32c" | "xxhash" | "sha256" | "blake2"));
        self.need(ok, "checksum", "is none that btrfs has");
        let empty = |block: &Value| block.as_object().is_some_and(Vec::is_empty);
        let ok = content.get("grub_env_block").is_none_or(empty);
        let text = "isn't the empty one that is made";
        self.need(ok, "grub_env_block", text);
        let ok = self.has_room(self.number("total_bytes"), 1);
        self.need(ok, "total_bytes", TOO_LARGE);
    }

    fn f2fs(&mut self) {
        self.known_features(&F2FS);
        let features = self.names("features");
        let ok =
            features.contains(&"extra_attr") || !features.iter().any(|f| F2FS_EXTRA.contains(f));
        self.need(ok, "features", NEEDS_ANOTHER);
        let block = self.number("block_size");
        let ok = block == 4096 && self.device.sector <= block;
        self.need(ok, "block_size", BAD_BLOCK);
        let ok = self.has_room(self.number("blocks"), block);
        self.need(ok, "blocks", TOO_LARGE);
    }

    fn nilfs2(&mut self) {
        // autorewritten
        self.known_features(&NILFS2);
        let block = self.number("block_size");
        let ok = matches!(block, 1024 | 2048 | 4096) && self.device.sector <= block;
        self.need(ok, "block_size", BAD_BLOCK);
        let per = self.number("blocks_per_segment");
        let ok = per.is_power_of_two() && per >= 16;
        self.need(ok, "blocks_per_segment", "is no size for a segment");
        let key = "reserved_segments_percentage";
        let ok = (1..100).contains(&self.number(key));
        self.need(ok, key, "is no part of 100");
        let ok = self.has_room(self.number("size_bytes"), 1);
        self.need(ok, "size_bytes", TOO_LARGE);
    }

    fn swap(&mut self) {
        let ok = self.device.bytes >= 40 << 10;
        self.need(ok, "", "is a swap under 40 KiB");
        let page = there(self.content, "page_size");
        let ok = page.is_none_or(|size| size.as_u64() == Some(4096));
        self.need(ok, "page_size", "isn't 4096");
    }

    fn fat(&mut self) {
        // autorewritten
        let Device { bytes, sector, .. } = *self.device;
        // One that isn't a number is as wrong as 0.
        let number = |key| there(self.content, key).map(|n| n.as_u64().unwrap_or(0));
        let (bits, cluster) = (number("fat_bits"), number("sectors_per_cluster"));
        let ok = matches!(bits, None | Some(12 | 16 | 32));
        self.need(ok, "fat_bits", "isn't 12, 16 or 32");
        self.need(bytes >= 64 << 10, "", "is a FAT under 64 KiB");
        if cluster.is_some_and(|n| !n.is_power_of_two() || n > 128) {
            let text = "isn't a power of two up to 128";
            self.need(false, "sectors_per_cluster", text);
            return;
        }
        // The clusters that can be, and those that must: without a size of its
        // own mkfs.fat takes one that fits, up to 128 sectors.
        let sectors = bytes / sector;
        let size = cluster.unwrap_or(128);
        let most = sectors / cluster.unwrap_or(1);
        let least = |bits: u64| {
            // Two copies of the FAT, the root directory and what is kept free.
            let own = 2 * (most + 2) * bits / 8 / sector + 40 + 2 * size;
            sectors.saturating_sub(own) / size
        };
        let (ok, text) = match bits {
            Some(12) => (least(12) <= 4084, "is 12 on a device too big for FAT12"),
            Some(16) => (
                most >= 4085 && least(16) <= 65524,
                "is 16, which doesn't fit the device",
            ),
            Some(32) => {
                // mkfs.fat only warns of too few clusters.  With a size of theirs they
                // are as they were; without one, it is no FAT32 that anyone had.
                let least = cluster.map_or(65525, |size| 8 * size);
                let text = "is 32 on a device too small for FAT32";
                (sectors >= least, text)
            }
            _ => return,
        };
        self.need(ok, "fat_bits", text);
    }
}

/// The ID of a btrfs's top level, and of the first subvolume in it.
const TOP: u64 = 5;
const FIRST: u64 = 256;

/// A subvolume that `storage.btrfs` has, or the top level.
struct ListedSubvolume<'a> {
    /// From the top level, whose own is empty.
    path: &'a str,
    /// `None` where the layout has none, or one that can't be.
    id: Option<u64>,
}

/// The content of DEVICE if it is a btrfs.
fn btrfs_on<'a>(device: &Device<'a>) -> Option<&'a Value> {
    let is = |c: &&Value| c.get_str("type") == Some(btrfs::KIND);
    device.content.filter(is)
}

/// The value of SPEC for the tag TAG, as fstab and udev write it.
fn tagged(spec: &str, tag: &str) -> Option<String> {
    let links = format!("/dev/disk/by-{}/", tag.to_ascii_lowercase());
    if let Some(link) = spec.strip_prefix(&links) {
        return Some(unhex(link));
    }
    let value = spec.strip_prefix(tag)?.strip_prefix('=')?;
    let within = |quote: char| value.strip_prefix(quote)?.strip_suffix(quote);
    let bare = within('"').or_else(|| within('\''));
    Some(bare.unwrap_or(value).into())
}

/// Whether fstab can name CONTENT, that of a device, by VALUE, its KEY (`uuid` or `label`).
fn answers_to(content: &Value, key: &str, value: &str) -> bool {
    let kind = content.get_str("type");
    // A FAT's UUID may be written in lower case.
    let any_case = kind == Some("vfat") && key == "uuid";
    let is = |own: &str| own == value || (any_case && own.eq_ignore_ascii_case(value));
    // The id of a PV is LVM's own, and no tag.
    kind != Some("LVM2_member") && content.get_str(key).is_some_and(is)
}

impl<'a> Verify<'a> {
    /// Checks 11 and 12.
    fn fstab(&mut self) {
        // autorewritten
        let mut files = BTreeSet::new();
        let mut root = false;
        let lines = self.layout.arr_at(&["storage", "fstab"]);
        for (i, l) in lines.iter().enumerate() {
            let path = format!("/storage/fstab/{i}");
            let file = l.get_str("file").unwrap_or("");
            if file.starts_with('/') {
                if !files.insert(file) {
                    self.say(&path, format!("{file} is there twice"));
                }
                if file.split('/').any(|part| part == "..") {
                    self.say(&path, format!("{file} has a .. in it"));
                }
            } else if !matches!(file, "none" | "swap") {
                self.say(&path, format!("{file:?} is no mount point"));
            }
            let options = l.get_str("options").unwrap_or("");
            let ok = !options.is_empty() && !options.contains(char::is_whitespace);
            self.need(ok, &path, "has no options, or white space in them");
            for text in self.odd_device(l) {
                self.say(&path, text);
            }
            root |= file == "/" && l.get_str("resolves_to").is_some();
        }
        let text = "has no line for / with a device of the layout";
        self.need(root, "/storage/fstab", text);
    }

    /// What is wrong with the device that L, a line of fstab, resolves to.
    fn odd_device(&self, l: &Value) -> Vec<String> {
        // autorewritten
        let spec = l.get_str("spec").unwrap_or("");
        let Some(name) = l.get_str("resolves_to") else {
            if self.named(spec).is_some_and(|d| d.content.is_some()) {
                return vec![format!("{spec} is in the layout, but resolves_to is null")];
            }
            return Vec::new();
        };
        let Some(device) = self.devices.get(name) else {
            return vec![format!("resolves_to is {name}, which isn't in the layout")];
        };
        let mut odd = Vec::new();
        if let Some(content) = device.content {
            let kind = l.get_str("type").unwrap_or("");
            let own = content.get_str("type");
            if own.is_some_and(|own| !refuse::type_agrees(kind, own)) {
                odd.push(format!("its type is {kind}, but {name} has another"));
            }
        } else {
            odd.push(format!("resolves_to is {name}, which has nothing on it"));
        }
        // Nothing in the layout says which device a hardware name is.
        let same = |d: &Device<'_>| d.path == device.path;
        if !hardware(spec) && !self.named(spec).is_some_and(same) {
            odd.push(format!("{spec} isn't {name}"));
        }
        odd
    }

    /// The device of the layout that SPEC names.
    fn named(&self, spec: &str) -> Option<&Device<'a>> {
        // autorewritten
        let mut all = self.devices.values();
        if let Some(uuid) = tagged(spec, "UUID") {
            return all.find(|d| d.content.is_some_and(|c| answers_to(c, "uuid", &uuid)));
        }
        if let Some(label) = tagged(spec, "LABEL") {
            return all.find(|d| d.content.is_some_and(|c| answers_to(c, "label", &label)));
        }
        if let Some(uuid) = tagged(spec, "PARTUUID") {
            let uuid = uuid.to_ascii_lowercase();
            return all.find(|d| d.partuuid.as_ref() == Some(&uuid));
        }
        if let Some(label) = tagged(spec, "PARTLABEL") {
            return all.find(|d| d.partlabel == Some(&label));
        }
        let spec = volumes::unlinked(spec);
        let name = spec.strip_prefix("/dev/")?;
        let is_lv = |(vg, lv): (&str, &str)| {
            name.strip_prefix("mapper/") == Some(&dm_name(vg, lv)) || name == format!("{vg}/{lv}")
        };
        let mut all = self.devices.iter();
        let found = all.find(|(own, d)| *own == name || d.dm.is_some_and(is_lv));
        found.map(|(_, d)| d)
    }

    /// Check 17: `storage.btrfs` has each btrfs once, with every subvolume that
    /// something mounts.
    fn btrfs(&mut self) {
        // autorewritten
        // The btrfs that it hasn't had yet: device and content.
        let own = self.devices.iter();
        let own = own.filter_map(|(name, d)| Some((name.clone(), btrfs_on(d)?)));
        let mut left: BTreeMap<String, &Value> = own.collect();
        let all = self.layout.arr_at(&["storage", "btrfs"]);
        for (i, b) in all.iter().enumerate() {
            let path = format!("/storage/btrfs/{i}");
            let at = |key: &str| format!("{path}/{key}");
            let [device] = b.arr_at(&["devices"]) else {
                self.say(&at("devices"), "isn't one device");
                continue;
            };
            let device = device.as_str().unwrap_or("");
            let Some(content) = left.remove(device) else {
                let text = "is no btrfs in the layout, or is there twice";
                self.say(&at("devices"), text);
                continue;
            };
            let same = content.get_str("uuid") == b.get_str("uuid");
            self.need(same, &at("uuid"), "isn't that of its device");
            for of in ["data", "metadata"] {
                let profile = match b.arr_at(&["allocation_profiles", of]) {
                    [one] => one.as_str(),
                    _ => None,
                };
                let ok = matches!(profile, Some("single" | "dup"));
                let at = at(&format!("allocation_profiles/{of}"));
                self.need(ok, &at, "is neither single nor dup");
            }
            let subvolumes = self.subvolumes(b, &path);
            let default = b.u64_at(&["default_subvolume", "id"]);
            let ok = default.is_some() && subvolumes.iter().any(|s| s.id == default);
            let text = "is the ID of none of its subvolumes";
            self.need(ok, &at("default_subvolume/id"), text);
            self.mounted_subvolumes(device, &subvolumes);
        }
        for name in left.into_keys() {
            let path = self.devices[&name].path.clone();
            self.say(&path, "is a btrfs that isn't in storage.btrfs");
        }
    }

    /// The top level and the subvolumes of B, the entry of `storage.btrfs` at PLACE.
    fn subvolumes(&mut self, b: &'a Value, place: &str) -> Vec<ListedSubvolume<'a>> {
        // autorewritten
        let top = ListedSubvolume {
            path: "",
            id: Some(TOP),
        };
        let mut all = vec![top];
        for (i, s) in b.arr_at(&["subvolumes"]).iter().enumerate() {
            let at = format!("{place}/subvolumes/{i}/path");
            let path = s.get_str("path").unwrap_or("");
            let name = |n: &str| !matches!(n, "" | "." | "..") && n.len() <= 255;
            if !path.split('/').all(name) {
                self.say(&at, "is no path of a subvolume");
            } else if all.iter().any(|a| a.path == path) {
                self.say(&at, "is there twice");
            }
            let at = format!("{place}/subvolumes/{i}/id");
            let listed = there(s, "id");
            let id = listed.and_then(Value::as_u64).filter(|n| *n >= FIRST);
            if listed.is_some() && id.is_none() {
                self.say(&at, "is no ID of a subvolume");
            } else if id.is_some() && all.iter().any(|a| a.id == id) {
                self.say(&at, "is there twice");
            }
            all.push(ListedSubvolume { path, id });
        }
        all
    }

    /// Whether ALL, the subvolumes of the btrfs on DEVICE, have those that fstab names and
    /// those that were mounted.
    fn mounted_subvolumes(&mut self, device: &str, all: &[ListedSubvolume<'_>]) {
        // autorewritten
        let layout = self.layout;
        for (i, l) in layout.arr_at(&["storage", "fstab"]).iter().enumerate() {
            if l.get_str("resolves_to") == Some(device)
                && let Some(text) = odd_subvolume(layout, l, all)
            {
                self.say(&format!("/storage/fstab/{i}/options"), text);
            }
        }
        for (i, m) in layout.arr_at(&["storage", "mounts"]).iter().enumerate() {
            if m.get_str("device") == Some(device) {
                let root = m.get_str("root").map(|r| r.trim_matches('/'));
                let ok = root.is_none_or(|r| all.iter().any(|s| s.path == r));
                let at = format!("/storage/mounts/{i}/root");
                self.need(ok, &at, "is no subvolume of its btrfs");
            }
        }
    }

    /// Check 18: `load` mounts what `storage.backup_sources` has, so each must be one
    /// of `storage.mounts`, and `/` among them.
    fn sources(&mut self) {
        // autorewritten
        const AT: &str = "/storage/backup_sources";
        /// A key of a source, and that of a mount that must have the same text.
        const SAME: [(&str, &str); 4] = [
            ("path", "target"),
            ("from", "target"),
            ("device", "device"),
            ("fstype", "fstype"),
        ];
        let layout = self.layout;
        let all = layout.arr_at(&["storage", "backup_sources"]);
        let mounts = layout.arr_at(&["storage", "mounts"]);
        let mut seen = BTreeSet::new();
        for (i, s) in all.iter().enumerate() {
            let path = format!("{AT}/{i}");
            let is_it = |m: &Value| {
                let same = |(own, its): &(&str, &str)| {
                    let text = s.get_str(own);
                    text.is_some() && text == m.get_str(its)
                };
                // This one can be missing in both.
                SAME.iter().all(same) && s.get_str("subvol") == m.get_str("root")
            };
            let mounted = mounts.iter().any(is_it);
            self.need(mounted, &path, "isn't as storage.mounts has it");
            let once = seen.insert(s.get_str("path").unwrap_or(""));
            self.need(once, &path, "is there twice");
        }
        let root = all.is_empty() || seen.contains("/");
        self.need(root, AT, "doesn't have /");

        let mut missed = Vec::new();
        for (name, d) in &self.devices {
            if let Some(content) = btrfs_on(d) {
                missed.extend(btrfs::not_mounted(layout, name, content));
            }
        }
        let text = format!("has what `load` doesn't mount: {}", missed.join(", "));
        self.need(missed.is_empty(), AT, &text);
    }
}

/// What is wrong with the subvolume that L, a line of LAYOUT's fstab for a btrfs, names.
/// ALL are those that the btrfs has.
fn odd_subvolume(layout: &Value, l: &Value, all: &[ListedSubvolume<'_>]) -> Option<&'static str> {
    // autorewritten
    let options = l.get_str("options").unwrap_or("");
    if btrfs::for_load(options).is_some() {
        return Some("name a subvolume in a way that `load` reads as another");
    }
    let last = |key| options.split(',').rev().find_map(|o| o.strip_prefix(key));
    let path = last("subvol=").and_then(unescape);
    let path = path.as_deref().map(|p| p.trim_matches('/'));
    // One that is no number is that of a subvolume without an ID.  It isn't 0, which the
    // kernel takes for the top level: `for_load` has seen to that.
    let id = last("subvolid=").map(|n| n.parse::<u64>().ok());
    if path.is_none() && id.is_none() {
        return None;
    }
    let named = |s: &ListedSubvolume<'_>| {
        let same = path.is_none_or(|p| p == s.path);
        same && id.is_none_or(|n| n == s.id)
    };
    // A line that `load` passes over can name one that it doesn't make.
    let gone = || path.is_some_and(btrfs::timeshift) && btrfs::passed_over(layout, l);
    let ok = all.iter().any(named) || gone();
    (!ok).then_some("name a subvolume that its btrfs doesn't have")
}

const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";
/// What GRUB's core gets before a first partition at sector 63.
const CORE: u64 = 62 * 512;

/// The paths of the files on each ESP, by its device.
type EspFiles<'a> = BTreeMap<&'a str, Vec<&'a str>>;

/// Whether LIST has PATH, in any case, as a FAT finds it.
fn on_fat(list: &[&str], path: &str) -> bool {
    list.iter().any(|p| p.eq_ignore_ascii_case(path))
}

impl<'a> Verify<'a> {
    /// Checks 13 to 15.
    fn boot(&mut self) {
        // autorewritten
        let layout = self.layout;
        let name = layout.str_at(&["boot", "loader", "name"]);
        self.need(name == Some("grub"), "/boot/loader/name", "isn't grub");
        let mode = layout.str_at(&["firmware", "mode"]);
        let same = layout.str_at(&["boot", "loader", "firmware"]) == mode;
        self.need(same, "/boot/loader/firmware", "isn't the firmware's mode");

        // Without a family that is said already.
        let family = self.family();
        let dir = layout.str_at(&["boot", "grub", "dir"]);
        let right = family.is_none_or(|f| match f {
            Family::Debian => dir == Some("/boot/grub"),
            Family::RedHat => dir == Some("/boot/grub2"),
        });
        self.need(right, "/boot/grub/dir", "isn't this system's");
        let at = "/boot/initramfs/generator";
        let generator = layout.str_at(&["boot", "initramfs", "generator"]);
        let known = matches!(generator, Some("initramfs-tools" | "dracut"));
        self.need(known, at, "is neither initramfs-tools nor dracut");
        let odd = family == Some(Family::RedHat) && generator == Some("initramfs-tools");
        self.need(!odd, at, "isn't one that this system has");
        let kernels = layout.arr_at(&["boot", "kernels", "installed"]);
        let at = "/boot/kernels/installed";
        self.need(!kernels.is_empty(), at, "there is none");

        if mode == Some("uefi") {
            self.uefi();
        } else {
            self.bios();
        }
    }

    /// The disks that have boot code, each with its path and the kind of the code.
    fn boot_code(&self) -> Vec<(String, &'a Value, &'a str)> {
        let disks = self.layout.arr_at(&["storage", "disks"]).iter().enumerate();
        let own = |(i, d): (usize, &'a Value)| {
            let kind = d.str_at(&["boot_code", "kind"])?;
            Some((format!("/storage/disks/{i}"), d, kind))
        };
        disks.filter_map(own).collect()
    }

    /// Check 14 for a machine that starts by BIOS.
    fn bios(&mut self) {
        // autorewritten
        let boot = self.layout.get("boot");
        let efi = boot.and_then(|b| there(b, "efi"));
        let text = "isn't for a machine that starts by BIOS";
        self.need(efi.is_none(), "/boot/efi", text);
        let [(path, disk, kind)] = &self.boot_code()[..] else {
            let text = "not one of them has GRUB's boot code, or several have";
            self.say("/storage/disks", text);
            return;
        };
        let at = format!("{path}/boot_code/kind");
        self.need(*kind == "grub2", &at, "isn't grub2");
        let parts = disk.arr_at(&["partitions"]).iter();
        if disk.str_at(&["partition_table", "type"]) == Some("gpt") {
            // GRUB takes the first.
            let own = parts.filter(|p| p.get_str("type") == Some(BIOS_BOOT));
            let first = own.min_by_key(|p| p.get_u64("number"));
            let sectors = first.and_then(|p| p.get_u64("sectors"));
            let sector = disk.get_u64("logical_sector_size").unwrap_or(512);
            let bytes = sectors.and_then(|n| n.checked_mul(sector));
            let text = "has no BIOS boot partition with room for GRUB's core";
            self.need(bytes.is_some_and(|b| b >= CORE), path, text);
        } else {
            let first = parts.filter_map(|p| p.get_u64("start_lba")).min();
            let text = "has no room for GRUB's core before its first partition";
            self.need(first.is_some_and(|f| f >= 63), path, text);
        }
    }

    /// Check 13, and 14 for a machine that starts by UEFI.
    fn uefi(&mut self) {
        // autorewritten
        for (path, ..) in self.boot_code() {
            let text = "isn't for a machine that starts by UEFI";
            self.say(&format!("{path}/boot_code"), text);
        }
        let files = self.esps();
        let boot = |key| self.layout.arr_at(&["boot", "efi", key]);
        let (entries, order) = (boot("entries"), boot("boot_order"));
        if entries.is_empty() {
            let mut lists = files.values();
            let fallback = lists.any(|list| on_fat(list, "EFI/BOOT/BOOTX64.EFI"));
            let text = "there is no entry, and no EFI/BOOT/BOOTX64.EFI either";
            self.need(fallback, "/boot/efi", text);
        }
        let numbers = entries.iter().filter_map(|e| e.get_str("number"));
        let numbers: Vec<&str> = numbers.collect();
        let known = |n: &Value| n.as_str().is_some_and(|n| numbers.contains(&n));
        let ok = order.iter().all(known)
            && numbers.len() == entries.len()
            && order.is_empty() == entries.is_empty();
        self.need(ok, "/boot/efi/boot_order", "doesn't fit the entries");
        for (i, e) in entries.iter().enumerate() {
            self.efi_entry(e, &format!("/boot/efi/entries/{i}"), &files);
        }
    }

    /// The ESPs, and what is on them.
    fn esps(&mut self) -> EspFiles<'a> {
        // autorewritten
        let layout = self.layout;
        let esps = layout.arr_at(&["boot", "esps"]);
        let text = "there is no EFI system partition";
        self.need(!esps.is_empty(), "/boot/esps", text);
        let mut lists = EspFiles::new();
        for (i, e) in esps.iter().enumerate() {
            let path = format!("/boot/esps/{i}");
            let name = e.get_str("device").unwrap_or("");
            let ok = self.devices.get(name).is_some_and(|d| {
                let fat = d.content.and_then(|c| c.get_str("type")) == Some("vfat");
                fat && matches!(d.kind, Some(ESP | "0xef"))
            });
            self.need(ok, &format!("{path}/device"), "isn't FAT of the ESP type");
            let place = e.get_str("mounted_at").unwrap_or("");
            let mut lines = layout.arr_at(&["storage", "fstab"]).iter();
            let mounted = lines.any(|l| {
                l.get_str("resolves_to") == Some(name) && l.get_str("file") == Some(place)
            });
            let at = format!("{path}/mounted_at");
            self.need(mounted, &at, "isn't what fstab has");

            let files = e.arr_at(&["contents", "files"]);
            let paths = files.iter().filter_map(|f| f.get_str("path"));
            let paths: Vec<&str> = paths.collect();
            let at = format!("{path}/contents/files");
            let ok = !files.is_empty() && paths.len() == files.len();
            self.need(ok, &at, "has no file, or one without a path");
            for (j, f) in files.iter().enumerate() {
                let own = f.get_str("path");
                let other = |to: &str| on_fat(&paths, to) && own != Some(to);
                let ok = f.get_str("same_as").is_none_or(other);
                let at = format!("{at}/{j}/same_as");
                self.need(ok, &at, "names no other file of the list");
            }
            lists.insert(name, paths);
        }
        lists
    }

    /// E, an entry of the firmware's at PATH.  FILES are those on the ESPs.
    fn efi_entry(&mut self, e: &Value, path: &str, files: &EspFiles<'_>) {
        // autorewritten
        let of_part = |key: &str| e.get("partition").and_then(|p| p.get(key));
        let name = of_part("device").and_then(Value::as_str).unwrap_or("");
        // As `\EFI\debian\shimx64.efi`, from the ESP's root.
        let file = e.get_str("file").unwrap_or("").replace('\\', "/");
        let file = file.strip_prefix('/').unwrap_or("");
        let at = format!("{path}/file");
        let listed = files.get(name).is_some_and(|list| on_fat(list, file));
        self.need(listed, &at, "isn't in the list of the ESP's files");
        let loader = file.to_ascii_lowercase().ends_with(".efi");
        self.need(loader, &at, "isn't a .efi file");
        let text = e.get_str("description").unwrap_or("");
        let ok = (1..=64).contains(&text.chars().count());
        let at = format!("{path}/description");
        self.need(ok, &at, "isn't 1 to 64 characters");

        let disks = self.layout.arr_at(&["storage", "disks"]).iter();
        let mut parts = disks.flat_map(|d| d.arr_at(&["partitions"]));
        let real = parts.find(|p| p.get_str("name") == Some(name));
        let same = |key| {
            let number = real.and_then(|p| p.get_u64(key));
            number.is_some() && of_part(key).and_then(Value::as_u64) == number
        };
        let ok = ["number", "start_lba", "sectors"].into_iter().all(same);
        let at = format!("{path}/partition");
        self.need(ok, &at, "isn't as the partition is");
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{at, deb, made, on_btrfs, rlvm, root_is, set, ubuefi};
    use super::*;
    use crate::json;

    /// What the tables below start from: the real machines, and a Debian with `/` on
    /// btrfs, on F2FS and on NILFS2.
    fn layouts() -> BTreeMap<&'static str, Value> {
        let btrfs = on_btrfs(&[
            ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs"),
            ("/home", "subvol=@home", "subvolid=257,subvol=/@home"),
            ("/srv/x", "", "subvolid=258,subvol=/@x"),
            // `load` wouldn't mount this one.
            ("/srv/y", "", "subvolid=257,subvol=/@home"),
        ]);
        let root_on = |kind| {
            let mut f = deb();
            root_is(&mut f, kind, "rw");
            made(&f, &[])
        };
        BTreeMap::from([
            ("deb", made(&deb(), &[])),
            ("efi", made(&ubuefi(), &[])),
            ("lvm", made(&rlvm(), &[])),
            ("btrfs", made(&btrfs, &[])),
            ("f2fs", root_on("f2fs")),
            ("nilfs2", root_on("nilfs2")),
        ])
    }

    /// Tries each case of TABLE.  In it
    /// - `[LAYOUT BASE]` starts a section: all paths are from BASE, but for those with a
    ///   slash before them, and `.` is BASE itself;
    /// - `with CHANGES` changes the section's layout, and that has no fault, and breaks
    ///   nothing with an odd value in it;
    /// - `CHANGES => FAULTS` is a case: these faults and no others, in this order, or `ok`;
    /// - ` & ` is between two changes and between two faults;
    /// - a line that starts with two spaces goes on from the one before, and `#` is a remark.
    fn check(table: &str) {
        let (table, mut layouts) = (table.replace("\n ", ""), layouts());
        layouts.insert("empty", Value::Obj(Vec::new()));
        let (mut layout, mut base) = (Value::Null, "");
        let mut wrong = Vec::new();
        for line in table.lines() {
            if let Some(head) = line.strip_prefix('[') {
                let (name, path) = head.trim_end_matches(']').split_once(' ').unwrap();
                (layout, base) = (layouts[name].clone(), path);
            } else if let Some(changes) = line.strip_prefix("with ") {
                layout = changed(&layout, base, changes).remove(0);
                assert_eq!(said(&layout), [""; 0], "{line}");
                try_odd_values(&layout, base);
            } else if let Some((changes, faults)) = line.split_once(" => ") {
                let faults = faults.split(" & ").filter(|f| *f != "ok");
                let faults: Vec<String> = faults.map(|f| full(base, f.trim())).collect();
                for (i, v) in changed(&layout, base, changes).iter().enumerate() {
                    let said = said(v);
                    if said != faults {
                        wrong.push(format!("{line}\nvalue {i}: {said:#?}"));
                    }
                }
            } else {
                assert!(line.is_empty() || line.starts_with('#'), "{line}");
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    fn said(v: &Value) -> Vec<String> {
        let all = structure(v).into_iter();
        all.map(|f| format!("{}: {}", f.path, f.text)).collect()
    }

    /// PATH, or a fault that starts with one, from BASE.
    fn full(base: &str, path: &str) -> String {
        match path.strip_prefix('.') {
            Some(rest) => format!("{base}{rest}"),
            None if path.starts_with('/') => path.into(),
            None => format!("{base}/{path}"),
        }
    }

    /// LAYOUT after CHANGES, each of them `KEY = JSON`, `KEY += JSON` (one more in a list) or
    /// `no KEY`.  `JSON or JSON` makes a layout with either.
    fn changed(layout: &Value, base: &str, changes: &str) -> Vec<Value> {
        let mut all = vec![layout.clone()];
        for change in changes.split(" & ") {
            let once = |v| changed_once(v, base, change.trim());
            all = all.iter().flat_map(once).collect();
        }
        all
    }

    fn changed_once(layout: &Value, base: &str, change: &str) -> Vec<Value> {
        if let Some(key) = change.strip_prefix("no ") {
            return vec![with(layout, &full(base, key), None)];
        }
        let (key, values) = change.split_once("= ").expect(change);
        let mut path = full(base, key.trim_end_matches([' ', '+']));
        if key.ends_with('+') {
            let last = at(layout, &path).as_array().unwrap().len();
            path = format!("{path}/{last}");
        }
        let values = values.split(" or ").map(|v| json::parse(v.trim()));
        let one = |value| with(layout, &path, Some(value));
        values.map(|v| one(v.expect(change))).collect()
    }

    /// V with VALUE at PATH, whether there is anything or not, or without what is there.
    fn with(v: &Value, path: &str, value: Option<Value>) -> Value {
        let mut v = v.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        let steps: Vec<&str> = parent.split('/').skip(1).collect();
        match (v.at_mut(&steps), value) {
            (Some(Value::Arr(all)), value) => {
                let i = key.parse().unwrap();
                all.splice(i..all.len().min(i + 1), value);
            }
            (Some(Value::Obj(all)), None) => all.retain(|(k, _)| k != key),
            (Some(object @ Value::Obj(_)), Some(value)) => object.put(key, value),
            _ => panic!("no {parent}"),
        }
        v
    }

    /// Checks LAYOUT with an odd value in place of each that is in the one at PATH: nothing
    /// panics, whatever is found.
    fn try_odd_values(layout: &Value, path: &str) {
        let keys: Vec<String> = match at(layout, path) {
            Value::Arr(all) => (0..all.len()).map(|i| i.to_string()).collect(),
            Value::Obj(all) => all.iter().map(|(key, _)| key.clone()).collect(),
            _ => Vec::new(),
        };
        for key in keys {
            let path = format!("{path}/{key}");
            for odd in [u64::MAX.into(), Value::Arr(vec![Value::Null])] {
                structure(&with(layout, &path, Some(odd)));
            }
            try_odd_values(layout, &path);
        }
    }

    #[test]
    fn the_real_layouts_have_no_fault() {
        for (name, v) in layouts() {
            assert_eq!(structure(&v), [], "{name}");
            // `mondo` is the biggest part, and isn't read.
            try_odd_values(&with(&v, "/mondo", None), "");
        }
    }

    #[test]
    fn the_system() {
        check(SYSTEM);
    }

    const SYSTEM: &str = r#"
[deb /os]
/format = "bko-holt" or "bko-mondo-draft" => ok
/format = "x" or "" or 1 or null => /format: is neither bko-holt nor bko-mondo-draft
no /format => /format: is neither bko-holt nor bko-mondo-draft
/schema = 0 or 2 or "1" or 1.0 or null => /schema: isn't 1
/firmware/mode = "efi" or null or 1 => /firmware/mode: is neither bios nor uefi
  & /boot/loader/firmware: isn't the firmware's mode
no /os => /os: isn't a system that can be restored
no id & id_like = "debian" => .: isn't a system that can be restored
id = "" or "arch" or 12 => .: isn't a system that can be restored
version_id = "11" => .: isn't a system that can be restored
version_id = "" or null & version_codename = "bookworm" or "" or null => .: isn't a system that can be restored
version_id = "" or null & version_codename = "forky" => ok
# Kali is taken in any version, but it must have one.
id = "kali" & version_id = "" or null => ok
id = "kali" & version_codename = "" or null => ok
id = "kali" & version_id = "" or null & version_codename = "" or null => .: isn't a system that can be restored
/format = 1 & /schema = 2 & /firmware/mode = 3 & no id => /format: is neither bko-holt nor bko-mondo-draft
  & /schema: isn't 1 & /firmware/mode: is neither bios nor uefi & .: isn't a system that can be restored
  & /boot/loader/firmware: isn't the firmware's mode
"#;

    #[test]
    fn a_whole_disk() {
        check(DISK);
    }

    const DISK: &str = r#"
# 100 sectors, of which a GPT leaves 34 to 66 free.
[deb /storage/disks/1]
with /storage/disks += {"name": "vdb", "size_bytes": 51200, "logical_sector_size": 512,
  "partition_table": {"type": "gpt", "first_usable_lba": 34, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 34, "sectors": 16, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null},
    {"name": "vdb2", "number": 2, "start_lba": 50, "sectors": 17, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}]}
/storage/disks = [] => /storage/disks: there is none
  & /storage/fstab/0: resolves_to is vda3, which isn't in the layout
  & /storage/fstab/1: resolves_to is vda1, which isn't in the layout
  & /storage/fstab/2: resolves_to is vda2, which isn't in the layout
  & /storage/disks: not one of them has GRUB's boot code, or several have
partitions = [] or null => partitions: there is no partition

# Its name, and those of the partitions.
name = "a" & partitions/0/name = "a1" & partitions/1/name = "a2" => ok
name = "abcdefghijklmnopqrstuvwxyz012345" & partitions/0/name = "abcdefghijklmnopqrstuvwxyz012345p1"
  & partitions/1/name = "abcdefghijklmnopqrstuvwxyz012345p2" => ok
name = "abcdefghijklmnopqrstuvwxyz0123456" & partitions/0/name = "abcdefghijklmnopqrstuvwxyz0123456p1"
  & partitions/1/name = "abcdefghijklmnopqrstuvwxyz0123456p2" => name: is no disk's name
name = "nvme0n1" & partitions/0/name = "nvme0n1p1" & partitions/1/name = "nvme0n12"
  => partitions/1/name: isn't nvme0n1p2, the disk's with its number
name = "vd-b" & partitions/0/name = "vd-b1" & partitions/1/name = "vd-b2" => name: is no disk's name
name = "vBd" & partitions/0/name = "vBd1" & partitions/1/name = "vBd2" => name: is no disk's name
name = "1b" & partitions/0/name = "1b1" & partitions/1/name = "1b2" => name: is no disk's name
no name & partitions/0/name = "1" & partitions/1/name = "2" => name: is no disk's name
partitions/0/name = "vdb11" or "vdbp1" or "" or 1 or null => partitions/0/name: isn't vdb1, the disk's with its number
partitions/1/name = "vdb1" => partitions/1/name: isn't vdb2, the disk's with its number
  & partitions/1/name: is there twice
name = "vda" & partitions/0/name = "vda1" & partitions/1/name = "vda2" => name: is there twice
  & partitions/0/name: is there twice & partitions/1/name: is there twice
  & /storage/fstab/1: resolves_to is vda1, which has nothing on it
  & /storage/fstab/1: UUID=792b8695-24e4-43bf-8003-0151b424a789 isn't vda1
  & /storage/fstab/2: resolves_to is vda2, which has nothing on it
  & /storage/fstab/2: UUID=652d9ab8-3955-4d1b-9641-56440532510d isn't vda2

# Its size and its table.  What is after a wrong size of a sector or a wrong type isn't looked at.
logical_sector_size = 520 or 1024 or 0 or "512" or null & size_bytes = 1 => logical_sector_size: is neither 512 nor 4096
size_bytes = 51201 or 51711 => size_bytes: isn't a number of sectors
size_bytes = 0 or null => size_bytes: isn't a number of sectors
  & partitions/0: isn't between the first and the last usable sector
  & partitions/1: isn't between the first and the last usable sector
content = {} or "x" or false => content: a whole disk can't have one here
content = null => ok
partition_table/type = "sun" or "mbr" or 1 or null & no partitions => partition_table/type: is neither gpt nor dos
content = {} & partition_table/type = "sun"
  => content: a whole disk can't have one here & partition_table/type: is neither gpt nor dos
partition_table = null or "gpt" & no partitions => partition_table/type: is neither gpt nor dos
no partition_table => partition_table/type: is neither gpt nor dos
no partition_table/disk_guid => partition_table/disk_guid: isn't a GUID in lower case, or is 0
partition_table/disk_guid = "00000000-0000-0000-0000-000000000000" or 1 or "" or
  "48334649-CF12-462e-ac15-9e95ec9245a6" or "g8334649-cf12-462e-ac15-9e95ec9245a6" or
  "48334649-cf12-462e-ac15-9e95ec9245a" or "48334649-cf12-462e-ac15-9e95ec9245a67" or
  "4833464-9cf12-462e-ac15-9e95ec9245a6" or "48334649-cf1-2462e-ac15-9e95ec9245a6" or
  "48334649-cf12-462-eac15-9e95ec9245a6" or "48334649-cf12-462e-ac1-59e95ec9245a6" or
  "48334649-cf12-462e-ac15-9e95ec9245a6-" or "48334649cf12462eac159e95ec9245a6"
  => partition_table/disk_guid: isn't a GUID in lower case, or is 0
partition_table/disk_guid = "00000000-0000-0000-0000-000000000001" or "ffffffff-ffff-ffff-ffff-ffffffffffff" => ok

size_bytes = 1 & content = 1 & partition_table = {"type": "gpt"} & partitions = []
  => size_bytes: isn't a number of sectors
  & content: a whole disk can't have one here & partition_table/disk_guid: isn't a GUID in lower case, or is 0
  & partitions: there is no partition & partition_table/first_usable_lba: is missing, or inside the table

# The parts of one partition.
partitions/0/type = "0x05" & partitions/0/content = {} => partitions/0/type: isn't a GUID in lower case, or is 0
  & partitions/0/content/type: is no type that can be made
partitions/0/type = "0x05" & partitions/1/type = "0x05" => partitions/0/type: isn't a GUID in lower case, or is 0
  & partitions/1/type: isn't a GUID in lower case, or is 0
no partitions/0/content => partitions/0/content: is missing; an empty partition has null
partitions/0/type = "0x83" or 1 or null or "00000000-0000-0000-0000-000000000000"
  => partitions/0/type: isn't a GUID in lower case, or is 0
partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6" or null & partitions/1/uuid = null => ok
partitions/0/uuid = "x" or 1 or "48334649-CF12-462E-AC15-9E95EC9245A6"
  => partitions/0/uuid: isn't a GUID in lower case, on GPT
partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6" & partitions/1/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6"
  => partitions/1/uuid: is there twice
partitions/0/partlabel = "a" or null or "éééééééééééééééééééééééééééééééééééé" or "𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞" => ok
partitions/0/partlabel = "" or 1 or "ééééééééééééééééééééééééééééééééééééé" or "𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞𝄞a"
  => partitions/0/partlabel: isn't up to 36 characters, on GPT
partitions/0 = {} => partitions/0/name: isn't vdb0, the disk's with its number
  & partitions/0/sectors: is missing or 0 & partitions/0/start_lba: is missing
  & partitions/0/content: is missing; an empty partition has null
  & partitions/0/type: isn't a GUID in lower case, or is 0 & partitions/0/number: is out of range
  & partitions/0: isn't between the first and the last usable sector
  & partitions/0: starts before first_usable_lba
partitions/0/type = "x" & partitions/0/uuid = "x" & partitions/0/partlabel = ""
  => partitions/0/type: isn't a GUID in lower case, or is 0 & partitions/0/uuid: isn't a GUID in lower case, on GPT
  & partitions/0/partlabel: isn't up to 36 characters, on GPT
partitions/0/sectors = 0 or null or "16" => partitions/0/sectors: is missing or 0

# Numbers and places on a GPT.
partitions/1/number = 128 & partitions/1/name = "vdb128" => ok
partitions/1/number = 129 & partitions/1/name = "vdb129" => partitions/1/number: is out of range
partitions/1/number = 0 & partitions/1/name = "vdb0" => partitions/1/number: is out of range
partitions/1/number = 1 & partitions/1/name = "vdb1" => partitions/1/name: is there twice
  & partitions/1/number: is there twice
partitions/0/number = 129 & partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6"
  & partitions/1 = {"name": "vdb129", "number": 129,
  "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "start_lba": 50, "sectors": 18446744073709551615, "content": null}
  => partitions/0/name: isn't vdb129, the disk's with its number
  & partitions/1/type: isn't a GUID in lower case, or is 0
  & partitions/0/number: is out of range & partitions/1/number: is out of range & partitions/1/number: is there twice
  & partitions/1/uuid: is there twice & partitions/1: ends beyond any disk
partition_table/first_usable_lba = 33 => partition_table/first_usable_lba: is missing, or inside the table
partition_table/first_usable_lba = 35 => partitions/0: starts before first_usable_lba
no partition_table/first_usable_lba => partitions/0: starts before first_usable_lba
  & partitions/1: starts before first_usable_lba & partition_table/first_usable_lba: is missing, or inside the table
partition_table/first_usable_lba = 33 & partitions/0/start_lba = 33
  => partitions/0: isn't between the first and the last usable sector
  & partition_table/first_usable_lba: is missing, or inside the table
partitions/1/sectors = 18 => partitions/1: isn't between the first and the last usable sector
partitions/1/sectors = 18446744073709551565 => partitions/1: isn't between the first and the last usable sector
partitions/1/sectors = 18446744073709551566 => partitions/1: ends beyond any disk
partitions/0/sectors = 18446744073709551615 & partitions/1/sectors = 18 => partitions/0: ends beyond any disk
  & partitions/1: isn't between the first and the last usable sector
size_bytes = 512 => partitions/0: isn't between the first and the last usable sector
  & partitions/1: isn't between the first and the last usable sector
partitions/1/start_lba = 49 or 34 => partitions/1: overlaps the one before it
partitions/0/start_lba = 50 & partitions/1/start_lba = 34 => partitions/0: overlaps the one before it
partitions/1/start_lba = 34 & partitions/1/sectors = 16 => partitions/1: overlaps the one before it
partitions/0/sectors = 33 & partitions/1/start_lba = 36 & partitions/1/sectors = 2 & partitions +=
  {"name": "vdb3", "number": 3, "start_lba": 40, "sectors": 2, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}
  => partitions/1: overlaps the one before it & partitions/2: overlaps the one before it
partitions/1/start_lba = 40 & partitions +=
  {"name": "vdb3", "number": 3, "start_lba": 56, "sectors": 2, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}
  => partitions/1: overlaps the one before it & partitions/2: overlaps the one before it

# With sectors of 4 KiB it leaves 6 to 94 free.
[deb /storage/disks/1]
with /storage/disks += {"name": "vdb", "size_bytes": 409600, "logical_sector_size": 4096,
  "partition_table": {"type": "gpt", "first_usable_lba": 6, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 6, "sectors": 89, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}]}
size_bytes = 410112 => size_bytes: isn't a number of sectors
size_bytes = 4096 => partitions/0: isn't between the first and the last usable sector
partitions/0/sectors = 90 => partitions/0: isn't between the first and the last usable sector
partition_table/first_usable_lba = 5 => partition_table/first_usable_lba: is missing, or inside the table
partition_table/first_usable_lba = 5 & partitions/0/start_lba = 5
  => partitions/0: isn't between the first and the last usable sector
  & partition_table/first_usable_lba: is missing, or inside the table
# An MBR leaves all but the first here too.
partition_table = {"type": "dos", "disk_signature": "0000000a"} & partitions/0/type = "0x83"
  & partitions/0/start_lba = 1 => ok

# An MBR leaves all but the first; the logical ones are 12 to 19 and 21 to 29.
[deb /storage/disks/1]
with /storage/disks += {"name": "vdb", "size_bytes": 51200, "logical_sector_size": 512,
  "partition_table": {"type": "dos", "disk_signature": "0000000a"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 1, "sectors": 9, "type": "0x83", "content": null},
    {"name": "vdb4", "number": 4, "start_lba": 10, "sectors": 90, "type": "0x05", "content": null},
    {"name": "vdb5", "number": 5, "start_lba": 12, "sectors": 8, "type": "0xfd", "content": null},
    {"name": "vdb6", "number": 6, "start_lba": 21, "sectors": 9, "type": "0x0c", "content": null}]}
no partition_table/disk_signature => partition_table/disk_signature: isn't 8 hex digits in lower case, or is 0
partition_table/disk_signature = "00000000" or "0000000A" or "000000a" or "00000000a" or "0000000g" or 10 or ""
  => partition_table/disk_signature: isn't 8 hex digits in lower case, or is 0
partitions/0/type = "83" or "0X83" or "0x8" or "0x083" or "0xAB" or "0x00" or "0x" or "0xg0" or 131 or null
  or "0fc63daf-8483-4772-8e79-3d69d8477de4" => partitions/0/type: isn't an MBR type such as 0x83
partitions/0/type = "0x01" or "0xab" or "0xff" => ok
partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6" => partitions/0/uuid: isn't a GUID in lower case, on GPT
partitions/0/uuid = "x" & partitions/2/uuid = "x" => partitions/0/uuid: isn't a GUID in lower case, on GPT
  & partitions/2/uuid: isn't a GUID in lower case, on GPT
partitions/0/partlabel = "a" => partitions/0/partlabel: isn't up to 36 characters, on GPT
partitions/0/uuid = null & partitions/0/partlabel = null => ok
partitions/0/start_lba = 0 => partitions/0: isn't between the first and the last usable sector
partitions/1/type = "0x0f" or "0x85" => ok
partitions/1/type = "0x83" or "0x0e" => partitions/2: isn't inside an extended partition
  & partitions/3: isn't inside an extended partition
partitions/1/type = "0x05" or "0x0f" or "0x85" & partitions/1/content = {}
  => partitions/1/content: an extended partition can't have one & partitions/1/content/type: is no type that can be made
partitions/1/name = "vdb1" & partitions/1/uuid = 1 & partitions/1/partlabel = 1 & partitions/1/content = {}
  => partitions/1/name: isn't vdb4, the disk's with its number & partitions/1/uuid: isn't a GUID in lower case, on GPT
  & partitions/1/partlabel: isn't up to 36 characters, on GPT
  & partitions/1/content: an extended partition can't have one
  & partitions/1/name: is there twice & partitions/1/content/type: is no type that can be made
partitions/0/type = "0x05" & partitions/0/sectors = 9 or 10
  & partitions += {"name": "vdb3", "number": 3, "start_lba": 5, "sectors": 1, "type": "0x83", "content": null}
  => partitions/1: is a second extended partition
  & partitions/2: isn't inside an extended partition & partitions/3: isn't inside an extended partition
  & partitions/4: overlaps the one before it
partitions/1/start_lba = 9 => partitions/1: overlaps the one before it
partitions/1/sectors = 91 => partitions/1: isn't between the first and the last usable sector
partitions/1/sectors = 20 => ok
partitions/1/sectors = 19 => partitions/3: isn't inside an extended partition
partitions/2/start_lba = 11 => ok
partitions/2/start_lba = 10 => partitions/2: isn't inside an extended partition
partitions/2/start_lba = 0 => partitions/2: isn't between the first and the last usable sector
  & partitions/2: isn't inside an extended partition
partitions/3/start_lba = 20 => partitions/3: overlaps the one before it
partitions/1/start_lba = 9 & partitions/3/start_lba = 20 => partitions/3: overlaps the one before it
  & partitions/1: overlaps the one before it
partitions/2/start_lba = 22 & partitions/2/sectors = 2 => partitions/2: overlaps the one before it
partitions/2/number = 6 & partitions/2/name = "vdb6" & partitions/3/number = 5 & partitions/3/name = "vdb5" => ok
partitions/2/number = 7 & partitions/2/name = "vdb7"
  => partitions/3/number: leaves a gap in the numbers of the logical ones
  & partitions/2/number: leaves a gap in the numbers of the logical ones
partitions/2/number = 6 & partitions/2/name = "vdb6" => partitions/3/name: is there twice
  & partitions/3/number: is there twice
  & partitions/2/number: leaves a gap in the numbers of the logical ones
partitions/1/sectors = 19 & partitions/3/number = 7 & partitions/3/name = "vdb7" & partitions/3/start_lba = 20
  & partitions/3/sectors = 10
  => partitions/3: isn't inside an extended partition
  & partitions/3/number: leaves a gap in the numbers of the logical ones
  & partitions/3: overlaps the one before it
partitions/3/number = 60 & partitions/3/name = "vdb60"
  => partitions/3/number: leaves a gap in the numbers of the logical ones
partitions/3/number = 61 & partitions/3/name = "vdb61" => partitions/3/number: is out of range
  & partitions/3/number: leaves a gap in the numbers of the logical ones
partitions/3/number = 5 & partitions/3/name = "vdb5" => partitions/3/name: is there twice
  & partitions/3/number: is there twice
partitions/3/number = 3 & partitions/3/name = "vdb3" => partitions/3: overlaps the one before it
# No MBR reaches beyond 32 bits.
size_bytes = 2199023256064 & partitions/0/start_lba = 4294967295 & partitions/0/sectors = 1 => ok
size_bytes = 2199023256064 & partitions/0/start_lba = 4294967295 & partitions/0/sectors = 2
  => partitions/0: isn't between the first and the last usable sector
"#;

    #[test]
    fn groups_and_their_volumes() {
        check(LVM);
    }

    const LVM: &str = r#"
# A second group: on two PVs of 10 extents, of 1 MiB each, a volume of 8 on both and 3 on the first.
[lvm /storage/lvm/volume_groups/1]
with /storage/disks += {"name": "vdb", "size_bytes": 67108864, "logical_sector_size": 512,
  "partition_table": {"type": "gpt", "first_usable_lba": 2048, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 2048, "sectors": 22528, "type": "e6d6d379-f507-44c2-a23c-238f2a3df928",
     "content": {"type": "LVM2_member", "uuid": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa1"}},
    {"name": "vdb2", "number": 2, "start_lba": 24576, "sectors": 22528, "type": "e6d6d379-f507-44c2-a23c-238f2a3df928",
     "content": {"type": "LVM2_member", "uuid": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa2"}},
    {"name": "vdb3", "number": 3, "start_lba": 47104, "sectors": 2048, "type": "e6d6d379-f507-44c2-a23c-238f2a3df928",
     "content": null}]}
  & /storage/lvm/volume_groups += {"name": "a-b", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa0",
  "status": ["READ", "WRITE"], "extent_size_bytes": 1048576,
  "physical_volumes": [
    {"name": "pv0", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa1", "device": "vdb1", "status": [],
     "dev_size_bytes": 11534336, "pe_start_bytes": 1048576, "pe_count": 10},
    {"name": "pv1", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa2", "device": "vdb2", "status": [],
     "dev_size_bytes": 11534336, "pe_start_bytes": 1048576, "pe_count": 10}],
  "logical_volumes": [
    {"name": "c-d", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa3", "status": ["READ", "VISIBLE"],
  "size_bytes": 11534336,
     "segments": [
      {"type": "striped", "start_extent": 0, "extent_count": 8, "stripe_count": 2, "stripe_size": 128,
  "stripes": ["pv0", 0, "pv1", 0]},
      {"type": "striped", "start_extent": 8, "extent_count": 3, "stripe_count": 1, "stripes": ["pv0", 4]}]}]}
  & /storage/dm_devices += {"name": "dm-2", "size_bytes": 11534336, "content": null, "slaves": ["vdb2", "vdb1"],
  "dm": {"dm_name": "a--b-c--d", "mapper_path": "/dev/mapper/a--b-c--d", "target": "lvm", "vg": "a-b", "lv": "c-d"}}

# Ids.
id = "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaZ9!#" => ok
id = "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa_" or "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa"
  or "aaaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa0" or
  "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa0-" or "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaaa-aaaaa0"
  or "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaaaa" or "" or 1 or null
  => id: isn't one of LVM's ids, or there twice
id = "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0" => id: isn't one of LVM's ids, or there twice
id = "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa2" => physical_volumes/1/id: isn't one of LVM's ids, or there twice
logical_volumes/0/id = "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa0" or "x"
  => logical_volumes/0/id: isn't one of LVM's ids, or there twice

# Extents.  Those of another size need another number of them.
extent_size_bytes = 0 or 512 or 1023 or 3072 or 196608 or "1048576" or null & logical_volumes = []
  & no /storage/dm_devices/2
  => extent_size_bytes: is no size for an extent
extent_size_bytes = 1024 or 65536 or 131072 or 393216 or 1048576 & logical_volumes = [] & no /storage/dm_devices/2 => ok
extent_size_bytes = 9223372036854775808 & logical_volumes = [] & no /storage/dm_devices/2
  => physical_volumes/0: has more extents than room & physical_volumes/1: has more extents than room

# Status and flags.
status = ["WRITE", "READ", "RESIZEABLE"] => ok
status = [] or ["READ"] or ["WRITE", "RESIZEABLE"] or ["READ", "WRITE", "EXPORTED"] or ["READ", "WRITE", 1] or "READ"
  or null
  => status: is missing, lacks a flag, or has one that can't be made
flags = [] or null => ok
flags = ["x"] or [1] or "x" or {} => flags: aren't empty
physical_volumes/0/status = ["ALLOCATABLE"] => ok
physical_volumes/0/status = ["MISSING"] or ["READ"] or null
  => physical_volumes/0/status: is missing, lacks a flag, or has one that can't be made
physical_volumes/1/flags = ["x"] => physical_volumes/1/flags: aren't empty
logical_volumes/0/status = ["VISIBLE", "WRITE", "READ"] => ok
logical_volumes/0/status = ["READ", "WRITE"] or ["VISIBLE", "WRITE"] or ["READ", "VISIBLE", "LOCKED"]
  or ["READ", "VISIBLE", "ALLOCATABLE"]
  => logical_volumes/0/status: is missing, lacks a flag, or has one that can't be made
logical_volumes/0/flags = ["x"] => logical_volumes/0/flags: aren't empty

# PVs.
physical_volumes/0/pe_count = null or "10" => physical_volumes/0: lacks dev_size_bytes, pe_start_bytes or pe_count
  & physical_volumes/0: has more extents than room
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/segments/1: is on extents that aren't there, or used twice
no physical_volumes/1/pe_start_bytes => physical_volumes/1: lacks dev_size_bytes, pe_start_bytes or pe_count
  & physical_volumes/1: has more extents than room
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
no physical_volumes/1/dev_size_bytes => physical_volumes/1: lacks dev_size_bytes, pe_start_bytes or pe_count
  & physical_volumes/1: has more extents than room
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
physical_volumes/0/pe_start_bytes = 0 or 1048577 or 18446744073709551615
  => physical_volumes/0: has more extents than room
physical_volumes/0/pe_start_bytes = 1 => ok
physical_volumes/0/pe_count = 11 or 18446744073709551615 => physical_volumes/0: has more extents than room
physical_volumes/0/dev_size_bytes = 11535359 => ok
physical_volumes/0/dev_size_bytes = 11535360 => physical_volumes/0: is bigger than its partition
/storage/disks/1/partitions/0/sectors = 22527 => physical_volumes/0: is bigger than its partition
/storage/disks/1/partitions/0/content/type = "swap" => physical_volumes/0/device: isn't a partition with this PV on it
  & /storage/disks/1/partitions/0/content/uuid: is missing, is 0, or isn't in the form of this type
physical_volumes/0/id = "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa4"
  => physical_volumes/0/device: isn't a partition with this PV on it
physical_volumes/0/device = "vdb3" or "vdb9" or null & logical_volumes = [] & no /storage/dm_devices/2
  => physical_volumes/0/device: isn't a partition with this PV on it
physical_volumes/1/device = "vdb1" & /storage/dm_devices/2/slaves = ["vdb1"]
  => physical_volumes/1/device: isn't a partition with this PV on it & physical_volumes/1/device: is there twice
physical_volumes/1/name = "pv0" & /storage/dm_devices/2/slaves = ["vdb2"]
  => physical_volumes/1/name: is there twice
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
physical_volumes/1 = {"name": "pv1", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa1", "device": "vdb1", "status": [],
  "dev_size_bytes": 11535360, "pe_start_bytes": 1048576, "pe_count": 10} & logical_volumes = []
  & no /storage/dm_devices/2
  => physical_volumes/1/id: isn't one of LVM's ids, or there twice & physical_volumes/1: is bigger than its partition
  & physical_volumes/1/device: is there twice
physical_volumes = [] & logical_volumes = [] & no /storage/dm_devices/2 => physical_volumes: there is none

physical_volumes/1 = {"name": "pv0", "device": "vdb1", "flags": 1} & logical_volumes = [] & no /storage/dm_devices/2
  => physical_volumes/1/id: isn't one of LVM's ids, or there twice
  & physical_volumes/1/status: is missing, lacks a flag, or has one that can't be made
  & physical_volumes/1/flags: aren't empty
  & physical_volumes/1: lacks dev_size_bytes, pe_start_bytes or pe_count
  & physical_volumes/1: has more extents than room
  & physical_volumes/1/device: isn't a partition with this PV on it & physical_volumes/1/device: is there twice
  & physical_volumes/1/name: is there twice
physical_volumes = [] & logical_volumes/0/name = "" & no /storage/dm_devices/2
  => physical_volumes: there is none & logical_volumes/0/name: is no name for LVM
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/segments/1: is on extents that aren't there, or used twice & /storage/dm_devices: a-b/ has none

# Segments.
logical_volumes/0/segments/0/type = "raid1" or "linear" or null => logical_volumes/0/segments/0/type: isn't striped
logical_volumes/0/segments/1/start_extent = 7 or 9 or null => logical_volumes/0/segments/1: leaves a gap, or overlaps
logical_volumes/0/segments/0/extent_count = 7 or 0 or null
  => logical_volumes/0/segments/0: its stripes don't fit its extents
  & logical_volumes/0/segments/1: leaves a gap, or overlaps & logical_volumes/0/size_bytes: isn't what its segments have
  & /storage/dm_devices/2/size_bytes: isn't the volume's
  & /storage/dm_devices/2/slaves: aren't the partitions the volume is on
logical_volumes/0/segments/0/stripe_count = 1 or 3 or null
  => logical_volumes/0/segments/0: its stripes don't fit its extents
  & logical_volumes/0/segments/1: leaves a gap, or overlaps & logical_volumes/0/size_bytes: isn't what its segments have
  & /storage/dm_devices/2/size_bytes: isn't the volume's
  & /storage/dm_devices/2/slaves: aren't the partitions the volume is on
logical_volumes/0/segments/1/stripes = [] or ["pv0"] or ["pv0", 4, "pv1"] or ["pv0", 4, "pv1", 4] or null
  => logical_volumes/0/segments/1: its stripes don't fit its extents
  & logical_volumes/0/size_bytes: isn't what its segments have
  & /storage/dm_devices/2/size_bytes: isn't the volume's
logical_volumes/0/segments/1/stripes = [] & logical_volumes/0/segments/1/stripe_count = 0
  => logical_volumes/0/segments/1: its stripes don't fit its extents
  & logical_volumes/0/size_bytes: isn't what its segments have
  & /storage/dm_devices/2/size_bytes: isn't the volume's
logical_volumes/0/segments/0/stripe_size = 8 or 2048 => ok
logical_volumes/0/segments/0/stripe_size = 4 or 100 or 4096 or 0 or null
  => logical_volumes/0/segments/0/stripe_size: is missing, or is no size for a stripe
logical_volumes/0/segments/1/stripe_size = 3 => ok
logical_volumes/0/segments/1/stripes = ["pv0", 7] or ["pv1", 4] or ["pv1", 7] => ok
logical_volumes/0/segments/1/stripes = ["pv0", 3] or ["pv0", 8] or ["pv1", 3] or ["pv0", 0] or ["pv9", 4]
  or ["pv0", "4"]
  or ["pv0", 18446744073709551615] or [0, 4]
  => logical_volumes/0/segments/1: is on extents that aren't there, or used twice
logical_volumes/0/segments/0/stripes = ["pv0", 3, "pv1", 0] & logical_volumes/0/segments/1/stripes = ["pv0", 0] => ok
logical_volumes/0/segments/0/stripes = ["pv0", 2, "pv1", 0] & logical_volumes/0/segments/1/stripes = ["pv0", 0]
  => logical_volumes/0/segments/1: is on extents that aren't there, or used twice
logical_volumes/0/segments/0/stripes = ["pv0", 0, "pv0", 4] & logical_volumes/0/segments/1/stripes = ["pv1", 0] => ok
logical_volumes/0/segments/0/stripes = ["pv0", 0, "pv0", 4] & logical_volumes/0/segments/1/stripes = ["pv0", 0]
  => logical_volumes/0/segments/1: is on extents that aren't there, or used twice
  & /storage/dm_devices/2/slaves: aren't the partitions the volume is on
logical_volumes/0/segments/0/stripes = ["pv0", 0, "pv0", 7] or ["pv0", "0", "pv1", 3]
  & logical_volumes/0/segments/1/stripes = ["pv1", 0]
  => logical_volumes/0/segments/0: is on extents that aren't there, or used twice
logical_volumes/0/segments/1/extent_count = 17592186044419 or 18446744073709551615
  => logical_volumes/0/segments/1: is on extents that aren't there, or used twice
  & logical_volumes/0/size_bytes: isn't what its segments have & /storage/dm_devices/2/size_bytes: isn't the volume's

# Volumes.
logical_volumes/0/size_bytes = 11534335 or 11534337 or null
  => logical_volumes/0/size_bytes: isn't what its segments have
logical_volumes/0/segments = [] & logical_volumes/0/size_bytes = 0 & /storage/dm_devices/2/size_bytes = 0
  & /storage/dm_devices/2/slaves = []
  => logical_volumes/0/size_bytes: isn't what its segments have
logical_volumes += {"name": "c-d", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa4", "status": ["READ", "VISIBLE"],
  "size_bytes": 1048576,
  "segments": [{"type": "striped", "start_extent": 0, "extent_count": 1, "stripe_count": 1, "stripes": ["pv0", 7]}]}
  => .: has the volume c-d twice & /storage/dm_devices/2/size_bytes: isn't the volume's
  & /storage/dm_devices/2/slaves: aren't the partitions the volume is on
logical_volumes += {"name": "a", "id": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa4", "status": ["READ", "VISIBLE"],
  "size_bytes": 1048576,
  "segments": [{"type": "striped", "start_extent": 0, "extent_count": 1, "stripe_count": 1, "stripes": ["pv0", 6]}]}
  => logical_volumes/1/segments/0: is on extents that aren't there, or used twice & /storage/dm_devices: a-b/a has none
/storage/dm_devices/2/content = {"type": "swap", "uuid": "00000000-0000-0000-0000-000000000001"} & /storage/fstab +=
  {"spec": "/dev/mapper/a--b-c--d", "file": "none", "type": "swap", "options": "sw", "resolves_to": "dm-2"} or
  {"spec": "/dev/a-b/c-d", "file": "none", "type": "swap", "options": "sw", "resolves_to": "dm-2"} => ok
name = "rl_rocky10-lvm" & /storage/dm_devices/2/dm = {"dm_name": "rl_rocky10--lvm-c--d", "mapper_path":
  "/dev/mapper/rl_rocky10--lvm-c--d", "target": "lvm", "vg": "rl_rocky10-lvm", "lv": "c-d"} => name: is there twice
logical_volumes = [] & no /storage/dm_devices/2 & name = "a" or "Z9+_.-" or "..." => ok
logical_volumes = [] & no /storage/dm_devices/2 & name = "" or "." or ".." or "-a" or "a b" or "a/b" or "a:b" or "é"
  or 1 or null => name: is no name for LVM
/storage/lvm/volume_groups += {"name": "."} & /storage/lvm/volume_groups += {"name": "."}
  => /storage/lvm/volume_groups/2/name: is no name for LVM
  & /storage/lvm/volume_groups/2/id: isn't one of LVM's ids, or there twice
  & /storage/lvm/volume_groups/2/extent_size_bytes: is no size for an extent
  & /storage/lvm/volume_groups/2/status: is missing, lacks a flag, or has one that can't be made
  & /storage/lvm/volume_groups/2/physical_volumes: there is none & /storage/lvm/volume_groups/3/name: is no name for LVM
  & /storage/lvm/volume_groups/3/name: is there twice
  & /storage/lvm/volume_groups/3/id: isn't one of LVM's ids, or there twice
  & /storage/lvm/volume_groups/3/extent_size_bytes: is no size for an extent
  & /storage/lvm/volume_groups/3/status: is missing, lacks a flag, or has one that can't be made
  & /storage/lvm/volume_groups/3/physical_volumes: there is none
logical_volumes/0/name = "-" & /storage/dm_devices/2/dm = {"dm_name": "a--b---", "mapper_path": "/dev/mapper/a--b---",
  "target": "lvm", "vg": "a-b", "lv": "-"} => logical_volumes/0/name: is no name for LVM

logical_volumes/0 = {"flags": 1, "segments": [{"stripe_count": 2, "extent_count": 2, "stripes": [1, 2, 3, 4]}, {}]}
  & no /storage/dm_devices/2
  => logical_volumes/0/name: is no name for LVM & logical_volumes/0/id: isn't one of LVM's ids, or there twice
  & logical_volumes/0/status: is missing, lacks a flag, or has one that can't be made
  & logical_volumes/0/flags: aren't empty
  & logical_volumes/0/segments/0/type: isn't striped & logical_volumes/0/segments/0: leaves a gap, or overlaps
  & logical_volumes/0/segments/0/stripe_size: is missing, or is no size for a stripe
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/segments/1/type: isn't striped
  & logical_volumes/0/segments/1: leaves a gap, or overlaps
  & logical_volumes/0/segments/1: its stripes don't fit its extents
  & logical_volumes/0/size_bytes: isn't what its segments have & /storage/dm_devices: a-b/ has none

# Their devices.
[lvm /storage/dm_devices/1]
name = "dm-01" or "dm-4294967295" & /storage/fstab/2/resolves_to = null & /storage/fstab/2/spec = "/dev/x" => ok
name = "dm-4294967296" or "dm-" or "dm-x" or "dm1" or "1" or null & /storage/fstab/2/resolves_to = null
  & /storage/fstab/2/spec = "/dev/x"
  => name: isn't dm- and a number
name = "dm-0" => name: is there twice & /storage/fstab/0: its type is xfs, but dm-0 has another
  & /storage/fstab/0: UUID=ed2eba30-f65c-4d0c-a038-a32055e08142 isn't dm-0
  & /storage/fstab/2: resolves_to is dm-1, which isn't in the layout
dm/dm_name = "rl_rocky10-lvm-swap" or null => dm/dm_name: isn't rl_rocky10--lvm-swap
dm/mapper_path = "/dev/mapper/rl_rocky10-lvm-swap" or "rl_rocky10--lvm-swap" or "/dev/rl_rocky10-lvm/swap"
  or null => dm/dm_name: isn't rl_rocky10--lvm-swap
dm/target = "crypt" or null => dm/target: isn't lvm
size_bytes = 1719664641 or 1719664639 => size_bytes: isn't the volume's
slaves = ["vda3", "vda3", 1] => ok
slaves = ["vda2"] or ["vda2", "vda3"] or [] or null => slaves: aren't the partitions the volume is on
no content => content: is missing; an empty volume has null
  & /storage/fstab/2: resolves_to is dm-1, which has nothing on it
  & /storage/fstab/2: UUID=b045d99f-7cde-44c8-a429-cfdb710efa38 isn't dm-1
content = null & no /storage/fstab/2 => ok
no dm => dm/dm_name: isn't - & dm/target: isn't lvm & .: is a volume that no group has
  & /storage/dm_devices: rl_rocky10-lvm/swap has none
dm/vg = "a-b-c" => dm/dm_name: isn't a--b--c-swap & .: is a volume that no group has
  & /storage/dm_devices: rl_rocky10-lvm/swap has none
dm/lv = "root" & dm/target = "x" => dm/dm_name: isn't rl_rocky10--lvm-root & dm/target: isn't lvm & .: is there twice
  & size_bytes: isn't the volume's
  & /storage/dm_devices: rl_rocky10-lvm/swap has none
no . & no /storage/fstab/2 => /storage/dm_devices: rl_rocky10-lvm/swap has none
/storage/dm_devices = [] & no /storage/fstab/2 => /storage/dm_devices: rl_rocky10-lvm/root has none
  & /storage/dm_devices: rl_rocky10-lvm/swap has none & /storage/fstab/0: resolves_to is dm-0, which isn't in the layout
/storage/lvm = null => /storage/dm_devices/0: is a volume that no group has & .: is a volume that no group has

. = {"name": "dm-0"} & no /storage/fstab/2 & /storage/fstab/0/resolves_to = "dm-0"
  => dm/dm_name: isn't - & dm/target: isn't lvm & .: is a volume that no group has
  & content: is missing; an empty volume has null
  & name: is there twice & /storage/dm_devices: rl_rocky10-lvm/swap has none
  & /storage/fstab/0: resolves_to is dm-0, which has nothing on it
  & /storage/fstab/0: UUID=ed2eba30-f65c-4d0c-a038-a32055e08142 isn't dm-0

# A volume has the biggest sectors of its disks, or else 512.
[lvm /storage/dm_devices/0]
with /storage/disks += {"name": "vdb", "size_bytes": 409600, "logical_sector_size": 4096,
  "partition_table": {"type": "gpt", "first_usable_lba": 6, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 6, "sectors": 89, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}]}
content/block_size = 2048 => ok
slaves = ["vdb1", "vda3"] or ["vda3", "vdb1"] => slaves: aren't the partitions the volume is on
slaves = ["vdb1", "vda3"] or ["vda3", "vdb1"] & content/block_size = 2048
  => slaves: aren't the partitions the volume is on
  & content/block_size: is less than a sector of the disk
slaves = [] & content/block_size = 511 => slaves: aren't the partitions the volume is on
  & content/block_size: is less than a sector of the disk & content/block_size: isn't 1024, 2048 or 4096
slaves = [] & content/block_size = 512 => slaves: aren't the partitions the volume is on
  & content/block_size: isn't 1024, 2048 or 4096
"#;

    #[test]
    fn what_is_on_the_devices() {
        check(CONTENTS);
    }

    const CONTENTS: &str = r#"
# An ext4 that fills its 1023410176 bytes.
[deb /storage/disks/0/partitions/0/content]
with /storage/fstab/1/spec = "/dev/vda1" & /storage/fstab/2/spec = "/dev/vda2" & /storage/fstab/1/type = "auto"
type = "jfs" or "" or 1 or null & uuid = "x" & label = "" & features = []
  & /storage/disks/0/partitions/1/content/label = "" => type: is no type that can be made
  & /storage/disks/0/partitions/1/content/label: is empty, or too long for this type
no uuid => uuid: is missing, is 0, or isn't in the form of this type
uuid = "DF75-11F7" or "00000000-0000-0000-0000-000000000000" or "792B8695-24e4-43bf-8003-0151b424a789" or 1
  => uuid: is missing, is 0, or isn't in the form of this type
uuid = "652d9ab8-3955-4d1b-9641-56440532510d" => /storage/disks/0/partitions/1/content/uuid: is there twice
uuid = "652d9ab8-3955-4d1b-9641-56440532510d" & /storage/disks/0/partitions/1/content/label = ""
  => /storage/disks/0/partitions/1/content/uuid: is there twice
  & /storage/disks/0/partitions/1/content/label: is empty, or too long for this type
no uuid & no /storage/disks/0/partitions/1/content/uuid => uuid: is missing, is 0, or isn't in the form of this type
  & /storage/disks/0/partitions/1/content/uuid: is missing, is 0, or isn't in the form of this type
  & /storage/disks/0/partitions/1/content/uuid: is there twice
label = "x" or " *" or null => ok
label = "" or 1 or [] => label: is empty, or too long for this type
/storage/disks/0/partitions/0/sectors = 36028797018963968
  => /storage/disks/0/partitions/0: isn't between the first and the last usable sector
  & /storage/disks/0/partitions/1: overlaps the one before it
  & /storage/disks/0/partitions/2: overlaps the one before it
  & blocks: is missing, or more than the device has & inodes: is 0, or takes three eighths of the device

# The features of ext.
features = [] or null or "extent" => features: is empty, or has one that isn't known
  & features: lacks has_journal or extent
features += "metadata_csum_seed" & features += "orphan_file" => ok
features += "x" or "bigalloc" or "crc" or "" or 1 or null => features: is empty, or has one that isn't known
features = ["has_journal", "extent"] => ok
features = ["has_journal"] or ["extent"] => features: lacks has_journal or extent
features = ["has_journal", "extent", "resize_inode"] or ["has_journal", "extent", "metadata_csum_seed"]
  => features: has one without another that it needs
features = ["has_journal", "64bit"] or ["extent", "orphan_file"] => features: lacks has_journal or extent
  & features: has one without another that it needs
type = "ext3" & features = ["has_journal", "ext_attr", "resize_inode", "dir_index", "filetype", "sparse_super",
  "large_file"] or ["has_journal"] => ok
type = "ext3" & features = ["ext_attr"] or ["has_journal", "extent"] or ["has_journal", "huge_file"]
  => features: aren't those of this type
type = "ext3" & features = [] => features: is empty, or has one that isn't known & features: aren't those of this type
type = "ext2" & features = ["ext_attr", "resize_inode", "dir_index", "filetype", "sparse_super", "large_file"] => ok
type = "ext2" & features = ["ext_attr", "has_journal"] or ["ext_attr", "64bit", "extent"]
  => features: aren't those of this type
type = "ext2" & features = ["ext_attr", 1] => features: is empty, or has one that isn't known
  & features: aren't those of this type
type = "ext2" & features = [] => features: is empty, or has one that isn't known

# The sizes of ext.
block_size = 1024 or 2048 => ok
block_size = 512 or 3072 => block_size: isn't 1024, 2048 or 4096
block_size = 256 => block_size: is less than a sector of the disk & block_size: isn't 1024, 2048 or 4096
block_size = 8192 => block_size: isn't 1024, 2048 or 4096 & blocks: is missing, or more than the device has
no block_size => block_size: is less than a sector of the disk & block_size: isn't 1024, 2048 or 4096
  & inode_size: isn't a power of two from 128 to the block size
blocks = 249857 or 18446744073709551615 => blocks: is missing, or more than the device has
blocks = 0 or null => blocks: is missing, or more than the device has & free_blocks: isn't less than blocks
  & reserved_blocks: isn't less than blocks & reserved_blocks: is more than half of the blocks
  & blocks: is fewer than 128
blocks = 128 & free_blocks = 127 & reserved_blocks = 64 => ok
blocks = 129 & free_blocks = 129 & reserved_blocks = 65 => free_blocks: isn't less than blocks
  & reserved_blocks: is more than half of the blocks
blocks = 127 & free_blocks = null & reserved_blocks = null => blocks: is fewer than 128
free_blocks = 249856 or -1 or "1" => free_blocks: isn't less than blocks
reserved_blocks = -1 or "1" => reserved_blocks: isn't less than blocks
reserved_blocks = 249856 => reserved_blocks: isn't less than blocks & reserved_blocks: is more than half of the blocks
no free_blocks & no reserved_blocks & no inodes => ok
inode_size = 128 or 4096 => ok
inode_size = 64 or 384 or "256" or null => inode_size: isn't a power of two from 128 to the block size
inode_size = 8192 & inodes = null or 1 => inode_size: isn't a power of two from 128 to the block size
block_size = 1024 & inode_size = 2048 => inode_size: isn't a power of two from 128 to the block size
inodes = 1 or 1499135 or null => ok
inodes = 0 or 1499136 or 18446744073709551615 or -1 or "1" => inodes: is 0, or takes three eighths of the device

. = {"type": "ext4", "label": "", "features": ["64bit", 1], "blocks": 1, "free_blocks": 1, "reserved_blocks": 1,
  "inodes": 0}
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & features: is empty, or has one that isn't known & features: lacks has_journal or extent
  & features: has one without another that it needs & block_size: is less than a sector of the disk
  & block_size: isn't 1024, 2048 or 4096 & free_blocks: isn't less than blocks & reserved_blocks: isn't less than blocks
  & reserved_blocks: is more than half of the blocks & blocks: is fewer than 128
  & inode_size: isn't a power of two from 128 to the block size & inodes: is 0, or takes three eighths of the device

# An XFS that fills its partition.
[lvm /storage/disks/0/partitions/1/content]
uuid = "DF75-11F7" & /storage/fstab/1/spec = "/dev/vda2" => uuid: is missing, is 0, or isn't in the form of this type
features = ["crc", "ftype"] => ok
features = [] or null => features: is empty, or has one that isn't known & features: lacks crc or ftype
features = ["crc"] or ["ftype"] => features: lacks crc or ftype
features += "extent" or "realtime" or 1 => features: is empty, or has one that isn't known
features = ["crc", "ftype", "inobtcount"] => features: has one without another that it needs
block_size = 512 => block_size: isn't 1024, 2048 or 4096
blocks = 262145 => blocks: is missing, or more than the device has
blocks = 100 & free_blocks = 99 & reserved_blocks = 50 & inode_size = 1 & inodes = 0 => ok
blocks = 100 & free_blocks = 100 & reserved_blocks = 51 => free_blocks: isn't less than blocks
  & reserved_blocks: is more than half of the blocks
blocks = 4096 & free_blocks = 1 & /storage/disks/0/partitions/1/sectors = 32768 => ok
blocks = 4095 & free_blocks = 1 & /storage/disks/0/partitions/1/sectors = 32767 => .: is an XFS under 16 MiB

. = {"type": "xfs", "label": "", "features": ["inobtcount", 1], "free_blocks": 1, "reserved_blocks": 1}
  & /storage/fstab/1/spec = "/dev/vda2" & /storage/disks/0/partitions/1/sectors = 1
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & features: is empty, or has one that isn't known & features: lacks crc or ftype
  & features: has one without another that it needs
  & block_size: is less than a sector of the disk & block_size: isn't 1024, 2048 or 4096
  & blocks: is missing, or more than the device has & free_blocks: isn't less than blocks
  & reserved_blocks: isn't less than blocks
  & reserved_blocks: is more than half of the blocks & .: is an XFS under 16 MiB

# Swap.
[deb /storage/disks/0/partitions/1/content]
with /storage/fstab/2/spec = "/dev/vda2"
uuid = "DF75-11F7" => uuid: is missing, is 0, or isn't in the form of this type
page_size = 8192 or 16384 or "4096" or 0 => page_size: isn't 4096
no page_size => ok
page_size = null & /storage/disks/0/partitions/1/sectors = 80 => ok
/storage/disks/0/partitions/1/sectors = 79 => .: is a swap under 40 KiB

. = {"type": "swap", "label": "", "page_size": 1} & /storage/disks/0/partitions/1/sectors = 1
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & .: is a swap under 40 KiB & page_size: isn't 4096

# Btrfs.
[btrfs /storage/disks/0/partitions/2/content]
no features => features: are missing
features = null or "no_holes" or {} => features: are missing
features = [] => ok
features = ["raid56"] or ["no_holes", 1] or ["free_space_tree"] => features: have one that isn't known
compat_ro_features = [] => ok
compat_ro_features = ["verity"] or ["no_holes"] or [1] or null or "x" => compat_ro_features: have one that isn't known
compat_ro_features = ["block_group_tree", "free_space_tree"] => ok
compat_ro_features = ["block_group_tree"]
  => compat_ro_features: have block_group_tree without free_space_tree and no_holes
compat_ro_features = ["block_group_tree", "free_space_tree"] & features = ["extended_iref"]
  => compat_ro_features: have block_group_tree without free_space_tree and no_holes
sector_size = 512 or 8192 or 16384 or null => sector_size: isn't 4096, or less than a sector of the disk
node_size = 4096 or 65536 => ok
node_size = 2048 or 131072 or 5000 or 0 or null => node_size: is no size for this type
checksum = "crc32c" or "xxhash" or "sha256" or "blake2" => ok
checksum = "md5" or "" or 1 or null => checksum: is none that btrfs has
# What GRUB had in its own block no record has.
grub_env_block = {} => ok
grub_env_block = {"next_entry": "1"} or [] or null => grub_env_block: isn't the empty one that is made
total_bytes = 14106492929 => total_bytes: is more than the device has
no total_bytes => ok
no features & no compat_ro_features => features: are missing & compat_ro_features: have one that isn't known
. = {"type": "btrfs", "label": "", "features": [1], "compat_ro_features": ["block_group_tree", 1], "grub_env_block": 1,
  "total_bytes":
  14106492929} & /storage/fstab/4/spec = "/dev/vda3" & /storage/fstab/5/spec = "/dev/vda3"
  & /storage/btrfs/0/uuid = null
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & features: have one that isn't known & compat_ro_features: have one that isn't known
  & compat_ro_features: have block_group_tree without free_space_tree and no_holes
  & sector_size: isn't 4096, or less than a sector of the disk & node_size: is no size for this type
  & checksum: is none that btrfs has & grub_env_block: isn't the empty one that is made
  & total_bytes: is more than the device has

# F2FS.
[f2fs /storage/disks/0/partitions/2/content]
features = null or "quota" => features: are missing
features = ["encrypt", "extra_attr", "project_quota", "inode_checksum", "flexible_inline_xattr", "quota",
  "inode_crtime",
  "lost_found", "verity", "sb_checksum", "compression"] => ok
features = ["extra_attr", "compression"] or ["encrypt", "quota", "lost_found", "verity", "sb_checksum"] => ok
features = ["compression"] or ["project_quota", "quota"] or ["inode_checksum"] or ["flexible_inline_xattr"]
  or ["inode_crtime"] => features: has one without another that it needs
features = ["zoned"] or ["quota", 1] => features: have one that isn't known
block_size = 512 or 2048 or 16384 or null & no blocks
  => block_size: is no size for this type, or less than a sector of the disk
block_size = 8192 => block_size: is no size for this type, or less than a sector of the disk
  & blocks: is more than the device has
blocks = 3443969 or 4503599627370496 or 18446744073709551615 => blocks: is more than the device has
no blocks => ok
. = {"type": "f2fs", "label": "", "features": [1], "block_size": 8192, "blocks": 3443969}
  & /storage/fstab/0/spec = "/dev/vda3"
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & features: have one that isn't known & block_size: is no size for this type, or less than a sector of the disk
  & blocks: is more than the device has

# NILFS2.
[nilfs2 /storage/disks/0/partitions/2/content]
features = null or "block_count" => features: are missing
features = ["block_count"] => ok
features = ["x"] or ["block_count", 1] => features: have one that isn't known
block_size = 1024 or 2048 => ok
block_size = 512 or 8192 or 3000 or null => block_size: is no size for this type, or less than a sector of the disk
blocks_per_segment = 16 => ok
blocks_per_segment = 8 or 100 or 0 or null => blocks_per_segment: is no size for a segment
reserved_segments_percentage = 1 or 99 => ok
reserved_segments_percentage = 0 or 100 or null => reserved_segments_percentage: is no part of 100
size_bytes = 14106492929 => size_bytes: is more than the device has
. = {"type": "nilfs2", "label": "", "features": [1], "size_bytes": 14106492929} & /storage/fstab/0/spec = "/dev/vda3"
  => uuid: is missing, is 0, or isn't in the form of this type & label: is empty, or too long for this type
  & features: have one that isn't known & block_size: is no size for this type, or less than a sector of the disk
  & blocks_per_segment: is no size for a segment & reserved_segments_percentage: is no part of 100
  & size_bytes: is more than the device has

# On a disk with sectors of 4 KiB.
[deb /storage/disks/1/partitions/0/content]
with /storage/disks += {"name": "vdb", "size_bytes": 68719476736, "logical_sector_size": 4096,
  "partition_table": {"type": "gpt", "first_usable_lba": 6, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 6, "sectors": 100000, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
  "content": null}]}
. = {"type": "f2fs", "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "features": [], "block_size": 4096,
  "blocks": 100000} => ok
. = {"type": "nilfs2", "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "features": [], "block_size": 4096,
  "blocks_per_segment": 16,
  "reserved_segments_percentage": 5} => ok
. = {"type": "nilfs2", "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "features": [], "block_size": 2048,
  "blocks_per_segment": 16,
  "reserved_segments_percentage": 5} => block_size: is no size for this type, or less than a sector of the disk
. = {"type": "btrfs", "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "features": [], "compat_ro_features": [],
  "sector_size": 4096, "node_size": 4096, "checksum": "crc32c"}
  => /storage/disks/1/partitions/0: is a btrfs that isn't in storage.btrfs
. = {"type": "ext2", "uuid": "48334649-cf12-462e-ac15-9e95ec9245a6", "features": ["filetype"], "block_size": 2048,
  "blocks": 1000, "inode_size": 256}
  => block_size: is less than a sector of the disk
. = {"type": "vfat", "uuid": "DF75-11F7", "fat_bits": 32} => ok
. = {"type": "vfat", "uuid": "DF75-11F7", "fat_bits": 32} & /storage/disks/1/partitions/0/sectors = 65524
  => fat_bits: is 32 on a device too small for FAT32
. = {"type": "vfat", "uuid": "DF75-11F7", "fat_bits": 16, "sectors_per_cluster": 1}
  & /storage/disks/1/partitions/0/sectors = 65630 => ok
. = {"type": "vfat", "uuid": "DF75-11F7", "fat_bits": 16, "sectors_per_cluster": 1}
  & /storage/disks/1/partitions/0/sectors = 65631
  => fat_bits: is 16, which doesn't fit the device

# A PV without a group, on the 8 GiB that a FAT needs below.
[deb /storage/disks/1/partitions/0]
with /storage/disks += {"name": "vdb", "size_bytes": 8589934592, "logical_sector_size": 512,
  "partition_table": {"type": "gpt", "first_usable_lba": 2048, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 2048, "sectors": 128, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
     "content": {"type": "LVM2_member", "uuid": "aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaa1"}}]}
content/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6" or null
  => content/uuid: is missing, is 0, or isn't in the form of this type
content/label = null & content/features = [] => ok
content/label = "x" or "" => content/label: is empty, or too long for this type

# FAT.
with content = {"type": "vfat", "uuid": "DF75-11F7"}
content/uuid = "0000-0001" or "09AF-0000" => ok
content/uuid = "0000-0000" or "df75-11F7" or "DF75-11f7" or "DF7-511F7" or "DF75-11F" or "DF75-11F70" or "DF7511F7"
  or "DF75-11F7-" or "DG75-11F7" or null
  => content/uuid: is missing, is 0, or isn't in the form of this type
content/label = "A B" or "~!#$%&'" or "x " or "()-@^_`{}" => ok
content/label = " A" or "a*" or "a?" or "a." or "a," or "a;" or "a:" or "a/" or "a\\" or "a|" or "a+" or "a=" or "a<"
  or "a>" or "a[" or "a]"
  or "a\"" or "é" => content/label: has a character that mkfs.fat doesn't take
content/label = "a\u007f" => content/label: has a character that mkfs.fat doesn't take
  & /storage/disks/1/partitions/0/content/label: has a control character, or is 4 KiB or longer
content/label = " 0123456789" => content/label: has a character that mkfs.fat doesn't take
content/label = "*0123456789a" => content/label: is empty, or too long for this type
  & content/label: has a character that mkfs.fat doesn't take
sectors = 1 & content = {"type": "vfat", "label": "***********a", "fat_bits": 1, "sectors_per_cluster": 3}
  => content/uuid: is missing, is 0, or isn't in the form of this type
  & content/label: is empty, or too long for this type
  & content/label: has a character that mkfs.fat doesn't take & content/fat_bits: isn't 12, 16 or 32
  & content: is a FAT under 64 KiB & content/sectors_per_cluster: isn't a power of two up to 128
sectors = 127 & content/fat_bits = 32 => content: is a FAT under 64 KiB
  & content/fat_bits: is 32 on a device too small for FAT32
sectors = 127 & content/fat_bits = 16 => content: is a FAT under 64 KiB
  & content/fat_bits: is 16, which doesn't fit the device
content/fat_bits = null & content/sectors_per_cluster = null => ok
content/fat_bits = 0 or 8 or 33 or "32" => content/fat_bits: isn't 12, 16 or 32
sectors = 127 => content: is a FAT under 64 KiB
content/sectors_per_cluster = 1 or 128 => ok
content/sectors_per_cluster = 0 or 3 or 256 or "8" & content/fat_bits = 12 or 16 or 32
  => content/sectors_per_cluster: isn't a power of two up to 128
content/sectors_per_cluster = 3 & content/fat_bits = 1 & sectors = 1 => content/fat_bits: isn't 12, 16 or 32
  & content: is a FAT under 64 KiB & content/sectors_per_cluster: isn't a power of two up to 128
sectors = 65525 & content/fat_bits = 32 => ok
sectors = 65524 & content/fat_bits = 32 => content/fat_bits: is 32 on a device too small for FAT32
sectors = 1024 & content/fat_bits = 32 & content/sectors_per_cluster = 128 => ok
sectors = 1023 & content/fat_bits = 32 & content/sectors_per_cluster = 128
  => content/fat_bits: is 32 on a device too small for FAT32
sectors = 4150 & content/fat_bits = 12 & content/sectors_per_cluster = 1 => ok
sectors = 4151 & content/fat_bits = 12 & content/sectors_per_cluster = 1
  => content/fat_bits: is 12 on a device too big for FAT12
sectors = 32759 & content/fat_bits = 12 & content/sectors_per_cluster = 8 => ok
sectors = 32760 & content/fat_bits = 12 & content/sectors_per_cluster = 8
  => content/fat_bits: is 12 on a device too big for FAT12
sectors = 526258 & content/fat_bits = 12 => ok
sectors = 526259 & content/fat_bits = 12 => content/fat_bits: is 12 on a device too big for FAT12
sectors = 4085 & content/fat_bits = 16 & content/sectors_per_cluster = 1 or null => ok
sectors = 4084 & content/fat_bits = 16 & content/sectors_per_cluster = 1 or null
  => content/fat_bits: is 16, which doesn't fit the device
sectors = 32680 & content/fat_bits = 16 & content/sectors_per_cluster = 8 => ok
sectors = 32679 & content/fat_bits = 16 & content/sectors_per_cluster = 8
  => content/fat_bits: is 16, which doesn't fit the device
sectors = 66082 & content/fat_bits = 16 & content/sectors_per_cluster = 1 => ok
sectors = 66083 & content/fat_bits = 16 & content/sectors_per_cluster = 1
  => content/fat_bits: is 16, which doesn't fit the device
sectors = 8453538 & content/fat_bits = 16 => ok
sectors = 8453539 & content/fat_bits = 16 => content/fat_bits: is 16, which doesn't fit the device
"#;

    /// In bytes, whatever they are.
    #[test]
    fn a_label_has_its_length() {
        let layouts = layouts();
        for (name, partition, kind, most) in [
            ("deb", 2, "ext4", 16),
            ("deb", 2, "ext3", 16),
            ("deb", 2, "ext2", 16),
            ("lvm", 1, "xfs", 12),
            ("btrfs", 2, "btrfs", 255),
            ("f2fs", 2, "f2fs", 512),
            ("nilfs2", 2, "nilfs2", 80),
            ("deb", 1, "swap", 15),
            ("efi", 0, "vfat", 11),
        ] {
            let content = format!("/storage/disks/0/partitions/{partition}/content");
            let mut v = layouts[name].clone();
            set(&mut v, &format!("{content}/type"), kind);
            let label = format!("{content}/label");
            let long = format!("{label}: is empty, or too long for this type");
            for (text, right) in [
                ("a".repeat(most), true),
                ("a".repeat(most + 1), false),
                (format!("{}é", "a".repeat(most - 1)), false),
            ] {
                set(&mut v, &label, &text[..]);
                assert_eq!(!said(&v).contains(&long), right, "{kind}: {text}");
            }
        }
    }

    #[test]
    fn mkfs_fat_takes_only_some_characters() {
        let efi = &layouts()["efi"];
        let label = "/storage/disks/0/partitions/0/content/label";
        let odd = |c: &char| {
            let said = said(&with(efi, label, Some(format!("A{c}").into())));
            let fault = format!("{label}: has a character that mkfs.fat doesn't take");
            assert!(said.is_empty() || said == [fault], "{said:?}");
            !said.is_empty()
        };
        let all: String = (' '..='~').filter(odd).collect();
        assert_eq!(all, "\"*+,./:;<=>?[\\]|");
    }

    #[test]
    fn the_lines_of_fstab() {
        check(FSTAB);
    }

    const FSTAB: &str = r#"
[deb /storage/fstab]
with 0/spec = "/dev/vda3" & 2/spec = "/dev/vda2"
/storage/fstab = [] or null => .: has no line for / with a device of the layout
no 0 => .: has no line for / with a device of the layout
0/resolves_to = null or 1 => 0: /dev/vda3 is in the layout, but resolves_to is null
  & .: has no line for / with a device of the layout
0/file = "/x" => .: has no line for / with a device of the layout
0/resolves_to = "vdz1" => 0: resolves_to is vdz1, which isn't in the layout
0/resolves_to = "vda1" => 0: /dev/vda3 isn't vda1
1/file = "/" => 1: / is there twice
1/file = "/.." => 1: /.. has a .. in it
1/file = "/a/../b" => 1: /a/../b has a .. in it
1/file = "/a..b/..." or "none" or "swap" => ok
1/file = "x/.." => 1: "x/.." is no mount point
1/file = "" or 1 or null => 1: "" is no mount point
1/file = "a\"b" => 1: "a\"b" is no mount point
1/file = "none" & 3/file = "none" => ok
3/file = "/a/.." & 4/file = "/a/.." => 3: /a/.. has a .. in it & 4: /a/.. is there twice & 4: /a/.. has a .. in it
1/options = "" or "a b" or "a " or "a\u00a0b" or 1 or null => 1: has no options, or white space in them
1/type = "auto" or "xfs,ext4" => ok
/storage/disks/0/partitions/0/content/type = null
  => /storage/disks/0/partitions/0/content/type: is no type that can be made
1/type = "ext2" => 1: its type is ext2, but vda1 has another
no 1/type => 1: its type is , but vda1 has another
/storage/disks/0/partitions/0/content/type = "ext2" & /storage/disks/0/partitions/0/content/features = ["filetype"]
  => ok
/storage/disks/0/partitions/0/content = null & 1/spec = "/dev/vda1" & 1/type = "xfs"
  => 1: resolves_to is vda1, which has nothing on it
/storage/disks/0/partitions/0/content = null & 1/spec = "/dev/vda1" & 1/resolves_to = null => ok
# Of two with one UUID the first is meant.
/storage/disks/0/partitions/1/content/uuid = "792b8695-24e4-43bf-8003-0151b424a789"
  => /storage/disks/0/partitions/1/content/uuid: is there twice
1/file = "x" & 1/options = "" & 1/type = "xfs" & 1/spec = "/dev/x"
  & /storage/disks/0/partitions/0/content/label = ""
  => /storage/disks/0/partitions/0/content/label: is empty, or too long for this type & 1: "x" is no mount point
  & 1: has no options, or white space in them & 1: its type is xfs, but vda1 has another & 1: /dev/x isn't vda1

# The names of a device.
[deb /storage/fstab/1]
with /storage/disks/0/partitions/0/content/label = "a b"
spec = "/dev/vda1" or "UUID=\"792b8695-24e4-43bf-8003-0151b424a789\"" or "UUID='792b8695-24e4-43bf-8003-0151b424a789'"
  or "/dev/disk/by-uuid/792b8695-24e4-43bf-8003-0151b424a789" or "LABEL=a b" or "/dev/disk/by-label/a\\x20b"
  or "PARTUUID=6fbfc5db-01" or "PARTUUID=6FBFC5DB-01" or "/dev/disk/by-partuuid/6fbfc5db-01" => ok
# Those by the hardware can't be checked.
spec = "/dev/disk/by-id/x" or "/dev/disk/by-path/x" => ok
spec = "vda1" => .: vda1 isn't vda1
spec = "/dev/vda2" => .: /dev/vda2 isn't vda1
spec = "/dev/disk/by-id/dm-name-x" => .: /dev/disk/by-id/dm-name-x isn't vda1
spec = "UUID=792B8695-24E4-43BF-8003-0151B424A789" => .: UUID=792B8695-24E4-43BF-8003-0151B424A789 isn't vda1
spec = "UUID=\"792b8695-24e4-43bf-8003-0151b424a789'" => .: UUID="792b8695-24e4-43bf-8003-0151b424a789' isn't vda1
spec = "UUID792b8695-24e4-43bf-8003-0151b424a789" => .: UUID792b8695-24e4-43bf-8003-0151b424a789 isn't vda1
spec = "uuid=792b8695-24e4-43bf-8003-0151b424a789" => .: uuid=792b8695-24e4-43bf-8003-0151b424a789 isn't vda1
spec = "LABEL=A B" => .: LABEL=A B isn't vda1
spec = "LABEL=a\\x20b" => .: LABEL=a\x20b isn't vda1
spec = "LABEL=\"a b" => .: LABEL="a b isn't vda1
spec = "PARTUUID=6fbfc5db-1" => .: PARTUUID=6fbfc5db-1 isn't vda1
spec = "PARTUUID=6fbfc5db-02" => .: PARTUUID=6fbfc5db-02 isn't vda1
spec = "PARTUUID=6fbfc5db-01" & /storage/disks/0/partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6"
  => /storage/disks/0/partitions/0/uuid: isn't a GUID in lower case, on GPT
spec = "PARTLABEL=a b" => .: PARTLABEL=a b isn't vda1
spec = null or 1 => .:  isn't vda1
spec = "/dev/vda1" & resolves_to = null => .: /dev/vda1 is in the layout, but resolves_to is null
spec = "/dev/vda7" or "" or "/swap.img" & resolves_to = null => ok
# Of two with one label the first is meant.
spec = "LABEL=x" & /storage/disks/0/partitions/0/content/label = "x" & /storage/disks/0/partitions/2/content/label = "x"
  => ok
# On an MBR the number is in hex.  A PV isn't what its UUID or label names.
/storage/disks += {"name": "vdb", "size_bytes": 51200, "logical_sector_size": 512,
  "partition_table": {"type": "dos", "disk_signature": "0000000a"}, "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 10, "sectors": 90, "type": "0x05", "content": null},
    {"name": "vdb26", "number": 26, "start_lba": 12, "sectors": 80, "type": "0x82",
     "content": {"type": "swap", "uuid": "00000000-0000-0000-0000-000000000001"}}]}
  & /storage/fstab += {"spec": "PARTUUID=0000000a-1a", "file": "none", "type": "swap", "options": "sw",
  "resolves_to": "vdb26"}
  => /storage/disks/1/partitions/1/number: leaves a gap in the numbers of the logical ones

[efi /storage/fstab/1]
with /storage/disks/0/partitions/0/uuid = "48334649-cf12-462e-ac15-9e95ec9245a6"
  & /storage/disks/0/partitions/0/partlabel = "EFI x"
  & /storage/disks/0/partitions/0/content/label = "Esp"
spec = "UUID=df75-11f7" or "UUID=DF75-11F7" or "/dev/disk/by-uuid/df75-11f7" or "LABEL=Esp" or "PARTLABEL=EFI x"
  or "/dev/disk/by-partlabel/EFI\\x20x" or "PARTUUID=48334649-CF12-462E-AC15-9E95EC9245A6" => ok
type = "msdos" => ok
spec = "PARTLABEL=EFI x" & /storage/disks/0/partitions/1/partlabel = "EFI x" => ok
spec = "LABEL=ESP" => .: LABEL=ESP isn't vda1
spec = "PARTLABEL=efi x" => .: PARTLABEL=efi x isn't vda1
spec = "PARTUUID=-01" => .: PARTUUID=-01 isn't vda1

[lvm /storage/fstab/0]
spec = "/dev/dm-0" or "/dev/mapper/rl_rocky10--lvm-root" or "/dev/rl_rocky10-lvm/root"
  or "/dev/disk/by-id/dm-name-rl_rocky10--lvm-root" => ok
spec = "/dev/mapper/rl_rocky10-lvm-root" => .: /dev/mapper/rl_rocky10-lvm-root isn't dm-0
spec = "/dev/rl_rocky10--lvm/root" => .: /dev/rl_rocky10--lvm/root isn't dm-0
spec = "/dev/mapper/rl_rocky10--lvm-swap" => .: /dev/mapper/rl_rocky10--lvm-swap isn't dm-0
spec = "/dev/disk/by-id/dm-name-rl_rocky10--lvm-swap" => .: /dev/disk/by-id/dm-name-rl_rocky10--lvm-swap isn't dm-0
/storage/fstab += {"spec": "UUID=Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9", "file": "none", "options": "sw"} => ok
/storage/fstab += {"spec": "/dev/vda3", "file": "none", "options": "sw"}
  => /storage/fstab/3: /dev/vda3 is in the layout, but resolves_to is null
"#;

    #[test]
    fn subvolumes_and_what_is_mounted() {
        check(BTRFS_AND_SOURCES);
    }

    const BTRFS_AND_SOURCES: &str = r#"
[btrfs /storage/btrfs/0]
with /storage/backup_sources = []
/storage/btrfs = [] or null
  & /storage/disks/0/partitions/0/content = {"type": "btrfs", "uuid": "792b8695-24e4-43bf-8003-0151b424a789",
  "features": [], "compat_ro_features": [], "sector_size": 4096, "node_size": 4096, "checksum": "crc32c"}
  => /storage/fstab/0: its type is ext4, but vda1 has another
  & /storage/disks/0/partitions/0: is a btrfs that isn't in storage.btrfs
  & /storage/disks/0/partitions/2: is a btrfs that isn't in storage.btrfs
/storage/btrfs += {"devices": ["vda3"]} => /storage/btrfs/1/devices: is no btrfs in the layout, or is there twice
devices = ["vda3", "vda1"] or [] or "vda3" or null & /storage/btrfs += {}
  => devices: isn't one device & /storage/btrfs/1/devices: isn't one device
  & /storage/disks/0/partitions/2: is a btrfs that isn't in storage.btrfs
devices = ["vda1"] or ["vdz1"] or [3] & uuid = "x" & /storage/btrfs += {}
  => devices: is no btrfs in the layout, or is there twice & /storage/btrfs/1/devices: isn't one device
  & /storage/disks/0/partitions/2: is a btrfs that isn't in storage.btrfs
uuid = "7e57ab1e-0000-4000-8000-000000000001" or null => uuid: isn't that of its device
allocation_profiles/data = ["dup"] & allocation_profiles/metadata = ["single"] => ok
allocation_profiles/data = ["raid1"] or [] or ["single", "single"] or "single" or [1]
  => allocation_profiles/data: is neither single nor dup
allocation_profiles/metadata = ["raid1"] or null => allocation_profiles/metadata: is neither single nor dup
no allocation_profiles => allocation_profiles/data: is neither single nor dup
  & allocation_profiles/metadata: is neither single nor dup
subvolumes += {"id": 259, "path": "a/b..c/.d"} => ok
subvolumes += {"id": 259, "path": ""} or {"id": 259, "path": "."} or {"id": 259, "path": "a/../b"}
  or {"id": 259, "path": "/a"}
  or {"id": 259, "path": "a/"} or {"id": 259, "path": "a//b"} or {"id": 259, "path": "a/./b"} or {"id": 259, "path": 1}
  or {"id": 259} & subvolumes += {"id": 259, "path": "b"}
  => subvolumes/3/path: is no path of a subvolume & subvolumes/4/id: is there twice
subvolumes += {"id": 259, "path": "@home"} => subvolumes/3/path: is there twice
subvolumes += {"id": 256, "path": "a"} => subvolumes/3/id: is there twice
subvolumes += {"id": 255, "path": "a"} or {"id": 5, "path": "a"} or {"id": "x", "path": "a"} or {"id": -1, "path": "a"}
  & default_subvolume/id = 255
  => subvolumes/3/id: is no ID of a subvolume & default_subvolume/id: is the ID of none of its subvolumes
subvolumes += {"id": null, "path": "a"} & subvolumes += {"path": "b"} => ok
subvolumes += {"id": 1, "path": "@x"} => subvolumes/3/path: is there twice & subvolumes/3/id: is no ID of a subvolume
default_subvolume/id = 5 or 258 => ok
default_subvolume/id = 300 or "256" or null => default_subvolume/id: is the ID of none of its subvolumes
no default_subvolume & subvolumes += {"path": "a"} => default_subvolume/id: is the ID of none of its subvolumes
. = {"devices": ["vda3"], "subvolumes": [{"path": "@rootfs"}, {}]} & /storage/mounts/1/root = "/x"
  => uuid: isn't that of its device & allocation_profiles/data: is neither single nor dup
  & allocation_profiles/metadata: is neither single nor dup & subvolumes/1/path: is no path of a subvolume
  & default_subvolume/id: is the ID of none of its subvolumes
  & /storage/fstab/5/options: name a subvolume that its btrfs doesn't have
  & /storage/mounts/1/root: is no subvolume of its btrfs
  & /storage/mounts/2/root: is no subvolume of its btrfs & /storage/mounts/3/root: is no subvolume of its btrfs
  & /storage/mounts/4/root: is no subvolume of its btrfs

# What fstab mounts of it.
[btrfs /storage/fstab/5]
with /storage/backup_sources = [] & /storage/btrfs/0/subvolumes += {"path": "a b"}
  & /storage/btrfs/0/subvolumes += {"id": 300, "path": "timeshift-btrfs/snapshots/1/@"}
options = "defaults" or "subvol=/@home" or "subvolid=257" or "x,subvolid=257,subvol=@home,y" or "subvolid=5"
  or "subvolid=+257,subvol=@home" or "subvol=/"
  or "subvol=a\\040b" => ok
options = "subvol=@home,subvol=@rootfs" or "subvolid=256,subvolid=257" or "subvolid=0" or "subvol=./@home"
  => options: name a subvolume in a way that `load` reads as another
options = "subvol=@gone" or "subvolid=301" or "subvolid=257,subvol=@rootfs" or "subvol=home" or "noauto,subvol=@gone"
  or "subvol=timeshift-btrfs/snapshots/2/@" or "noauto,subvol=timeshift-btrfs/snapshots/2/@"
  & /storage/fstab/4/options = "subvol=@gone"
  => /storage/fstab/4/options: name a subvolume that its btrfs doesn't have
  & options: name a subvolume that its btrfs doesn't have
# An ID that is no number is that of a subvolume without one, here `a b`.
options = "subvolid=x" or "subvolid=x,subvol=a\\040b" => ok
options = "subvolid=x,subvol=@home" => options: name a subvolume that its btrfs doesn't have
resolves_to = null & spec = "/dev/x" & options = "subvol=@gone" => ok
# A line for what is no btrfs.
/storage/fstab/1/options = "subvol=@gone" => ok

# What was mounted of it.
[btrfs /storage/mounts]
with /storage/backup_sources = []
3/root = "/@home/" or "/" or "" or null or 1 => ok
3/root = "/@gone" or "/@home/x" => 3/root: is no subvolume of its btrfs
0/root = "/@gone" => ok

[btrfs /storage/backup_sources]
/storage/backup_sources = [] or null => ok
2/subvol = "/@rootfs" or "@home" or null => 2: isn't as storage.mounts has it
2/device = "vda1" or null => 2: isn't as storage.mounts has it
2/fstype = "ext4" or null => 2: isn't as storage.mounts has it
2/path = "/x" => 2: isn't as storage.mounts has it
2/from = "/hom" or null => 2: isn't as storage.mounts has it
0/path = null & /storage/mounts/0/target = null => 0: isn't as storage.mounts has it
0/fstype = null & /storage/mounts/0/fstype = null => 0: isn't as storage.mounts has it
0/device = null & /storage/mounts/0/device = null => 0: isn't as storage.mounts has it
/storage/mounts/0/root = "/" => 0: isn't as storage.mounts has it
0/subvol = "/" & /storage/mounts/0/root = "/" => ok
. += {"path": "/"} => 4: isn't as storage.mounts has it & 4: is there twice
no 1 => .: doesn't have /
. += {"path": "/srv/y", "from": "/srv/y", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3",
  "subvol": "/@home"}
  => .: has what `load` doesn't mount: /srv/y
. += {"path": "/srv/y", "from": "/srv/y", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3",
  "subvol": "/@home"}
  & . += {"path": "/srv/z", "from": "/srv/z", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3",
  "subvol": "/@home"}
  => 5: isn't as storage.mounts has it & .: has what `load` doesn't mount: /srv/y, /srv/z
/storage/disks/0/partitions/0/content = {"type": "btrfs", "uuid": "792b8695-24e4-43bf-8003-0151b424a789",
  "features": [], "compat_ro_features": [], "sector_size": 4096, "node_size": 4096, "checksum": "crc32c"}
  & . += {"path": "/srv/y", "from": "/srv/y", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3",
  "subvol": "/@home"}
  => /storage/fstab/0: its type is ext4, but vda1 has another
  & /storage/disks/0/partitions/0: is a btrfs that isn't in storage.btrfs
  & .: has what `load` doesn't mount: /srv/y
. = [{"path": "/x"}, {"path": "/x"}]
  => 0: isn't as storage.mounts has it & 1: isn't as storage.mounts has it & 1: is there twice & .: doesn't have /
# `load` passes over a line with noauto that wasn't mounted, if it is one of Timeshift's.
/storage/fstab += {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3",
  "options": "noauto,subvolid=300,subvol=timeshift-btrfs/snapshots/1/@"} => ok
/storage/fstab += {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3",
  "options": "subvol=timeshift-btrfs/snapshots/1/@"}
  or {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3",
  "options": "noauto,subvol=@gone"} or {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3",
  "options": "noauto,subvolid=301"} => /storage/fstab/6/options: name a subvolume that its btrfs doesn't have
# What isn't the path of a subvolume is mounted by its ID, around and beside others mounted by hand.
. += {"path": "/z", "from": "/z", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/"}
  or {"path": "/z", "from": "/z", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/éa"}
  & /storage/mounts += {"target": "/z", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "root": "/"}
  & /storage/mounts += {"target": "/z", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "root": "/éa"}
  & /storage/btrfs/0/subvolumes += {"id": 299, "path": "éa"}
  & /storage/btrfs/0/subvolumes += {"id": 300, "path": "/"} or {"id": 300, "path": "//"} or {"id": 300, "path": "/a"}
  or {"id": 300, "path": "a/"} or {"id": 300, "path": "é/"} or {"id": 300, "path": "/éa"} or {"id": 300, "path": "é//a"}
  & /storage/fstab += {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3",
  "options": "subvolid=300"}
  or {"spec": "/dev/vda3", "file": "/t", "type": "btrfs", "resolves_to": "vda3", "options": "defaults"}
  & /storage/btrfs/0/default_subvolume/id = 300
  => /storage/btrfs/0/subvolumes/4/path: is no path of a subvolume
"#;

    #[test]
    fn how_it_starts() {
        check(BOOT);
    }

    const BOOT: &str = r#"
[deb /boot]
loader/name = "lilo" or "grub2" or null => loader/name: isn't grub
loader/firmware = "uefi" or null => loader/firmware: isn't the firmware's mode
no loader/firmware & no /firmware/mode => /firmware/mode: is neither bios nor uefi
grub/dir = "/boot/grub2" or "/boot/grub/" or null => grub/dir: isn't this system's
grub/dir = "/x" & /os/id = "arch" => /os: isn't a system that can be restored
initramfs/generator = "dracut" => ok
initramfs/generator = "mkinitcpio" or null => initramfs/generator: is neither initramfs-tools nor dracut
kernels/installed = [] or null => kernels/installed: there is none
efi = {} or [] or false => efi: isn't for a machine that starts by BIOS
efi = {} & /storage/disks/0/boot_code = null
  => efi: isn't for a machine that starts by BIOS
  & /storage/disks: not one of them has GRUB's boot code, or several have
no efi => ok
esps = [{}] => ok
no /boot => loader/name: isn't grub & loader/firmware: isn't the firmware's mode & grub/dir: isn't this system's
  & initramfs/generator: is neither initramfs-tools nor dracut & kernels/installed: there is none

/boot = {"efi": 1} & /storage/disks/0/boot_code/kind = "x" & /storage/disks/0/partitions/0/start_lba = 1
  => loader/name: isn't grub & loader/firmware: isn't the firmware's mode & grub/dir: isn't this system's
  & initramfs/generator: is neither initramfs-tools nor dracut & kernels/installed: there is none
  & efi: isn't for a machine that starts by BIOS & /storage/disks/0/boot_code/kind: isn't grub2
  & /storage/disks/0: has no room for GRUB's core before its first partition

# GRUB's boot code and its core.
[deb /storage/disks]
0/boot_code = null or {} or {"kind": 1} => .: not one of them has GRUB's boot code, or several have
0/boot_code/kind = "lilo" => 0/boot_code/kind: isn't grub2
0/partitions/0/start_lba = 63 => ok
0/partitions/0/start_lba = 62 => 0: has no room for GRUB's core before its first partition
0/partitions += {"name": "vda4", "number": 4, "start_lba": 0, "sectors": 1, "type": "0x83", "content": null}
  or {"name": "vda4", "number": 4, "start_lba": 0, "sectors": 1, "type": "0x05", "content": null}
  => 0/partitions/3: isn't between the first and the last usable sector
  & 0: has no room for GRUB's core before its first partition
. += {"name": "vdb", "boot_code": {"kind": "grub2"}} => 1/logical_sector_size: is neither 512 nor 4096
  & .: not one of them has GRUB's boot code, or several have
0/boot_code = null & . += {"name": "vdb", "boot_code": {"kind": "grub2"}}
  => 1/logical_sector_size: is neither 512 nor 4096
  & 1: has no room for GRUB's core before its first partition

[lvm /storage/disks/0]
/boot/grub/dir = "/boot/grub" or null => /boot/grub/dir: isn't this system's
/boot/initramfs/generator = "initramfs-tools" => /boot/initramfs/generator: isn't one that this system has
/boot/initramfs/generator = "initramfs-tools" & /boot/kernels/installed = []
  => /boot/initramfs/generator: isn't one that this system has & /boot/kernels/installed: there is none
/boot/initramfs/generator = "x" => /boot/initramfs/generator: is neither initramfs-tools nor dracut
partitions/0/sectors = 62 => ok
partitions/0/sectors = 61 => .: has no BIOS boot partition with room for GRUB's core
partitions/0/type = "0fc63daf-8483-4772-8e79-3d69d8477de4" => .: has no BIOS boot partition with room for GRUB's core
partitions += {"name": "vda4", "number": 4, "start_lba": 33552384, "sectors": 8,
  "type": "21686148-6449-6e6f-744e-656564454649", "content": null}
  => ok
no partitions/0/sectors & partitions += {"name": "vda4", "number": 4, "start_lba": 33552384, "sectors": 100,
  "type": "21686148-6449-6e6f-744e-656564454649", "content": null}
  => partitions/0/sectors: is missing or 0 & .: has no BIOS boot partition with room for GRUB's core
partitions/0/number = 4 & partitions/0/name = "vda4"
  & partitions += {"name": "vda1", "number": 1, "start_lba": 33552384, "sectors": 8,
  "type": "21686148-6449-6e6f-744e-656564454649", "content": null}
  => .: has no BIOS boot partition with room for GRUB's core

# With sectors of 4 KiB.
[deb /storage/disks/1]
with /storage/disks/0/boot_code = null
  & /storage/disks += {"name": "vdb", "size_bytes": 409600, "logical_sector_size": 4096,
  "boot_code": {"kind": "grub2"},
  "partition_table": {"type": "gpt", "first_usable_lba": 6, "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
  "partitions": [
    {"name": "vdb1", "number": 1, "start_lba": 6, "sectors": 8, "type": "21686148-6449-6e6f-744e-656564454649",
  "content": null}]}
partitions/0/sectors = 7 => .: has no BIOS boot partition with room for GRUB's core

# UEFI: the ESPs.
[efi /boot/esps/0]
/storage/disks/0/boot_code = {"kind": "grub2"} & /storage/disks += {"name": "vdb", "boot_code": {"kind": "grub2"}}
  => /storage/disks/1/logical_sector_size: is neither 512 nor 4096
  & /storage/disks/0/boot_code: isn't for a machine that starts by UEFI
  & /storage/disks/1/boot_code: isn't for a machine that starts by UEFI
/storage/disks/0/boot_code = {"kind": "grub2"} & /boot/esps = []
  => /storage/disks/0/boot_code: isn't for a machine that starts by UEFI & /boot/esps: there is no EFI system partition
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files
/boot/esps = [] => /boot/esps: there is no EFI system partition
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files
device = "vda2" => device: isn't FAT of the ESP type & mounted_at: isn't what fstab has
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files
device = "vda2" & mounted_at = "/"
  & /boot/efi/entries/0/partition = {"device": "vda2", "number": 2, "start_lba": 1564672, "sectors": 31987712}
  => device: isn't FAT of the ESP type
no device => device: isn't FAT of the ESP type & mounted_at: isn't what fstab has
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files
/storage/disks/0/partitions/0/type = "0fc63daf-8483-4772-8e79-3d69d8477de4" => device: isn't FAT of the ESP type
/storage/disks/0/partitions/0/content = null => /storage/fstab/1: resolves_to is vda1, which has nothing on it
  & /storage/fstab/1: /dev/disk/by-uuid/DF75-11F7 isn't vda1 & device: isn't FAT of the ESP type
mounted_at = "/efi" or "/" or null => mounted_at: isn't what fstab has
/storage/fstab/1/resolves_to = null & /storage/fstab/1/spec = "/dev/x" => mounted_at: isn't what fstab has
contents/files = [] or null => contents/files: has no file, or one without a path
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files
contents/files/1/path = 1 or null => contents/files: has no file, or one without a path
contents/files/0 = {"same_as": "x"}
  => contents/files: has no file, or one without a path & contents/files/0/same_as: names no other file of the list
  & contents/files/7/same_as: names no other file of the list
contents/files/0/same_as = "efi/UBUNTU/shimx64.efi" or null => ok
contents/files/0/same_as = "EFI/x" or "EFI/BOOT/BOOTX64.EFI" or ""
  => contents/files/0/same_as: names no other file of the list
contents/files/7/same_as = "EFI/x" => contents/files/7/same_as: names no other file of the list
# Of two for one device the last one's files count.
/boot/esps += {"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "x"}]}}
  => /boot/efi/entries/0/file: isn't in the list of the ESP's files

# The type of an ESP on an MBR.
[efi /storage/disks/0]
with partition_table = {"type": "dos", "disk_signature": "0000000a"} & partitions/0/type = "0xef"
  & partitions/1/type = "0x83"
partitions/0/type = "0x0c" or "0xee" => /boot/esps/0/device: isn't FAT of the ESP type

# The entries.
[efi /boot/efi]
boot_order = [] or ["0001"] or ["0000", "0001"] or [0] or null => boot_order: doesn't fit the entries
boot_order = ["0000", "0000"] => ok
entries/0/number = null or 0 => boot_order: doesn't fit the entries
entries/0/number = "000a" & boot_order = ["000A"] => boot_order: doesn't fit the entries
entries = [] & boot_order = [] => ok
/boot/efi = null => ok
entries = [] => boot_order: doesn't fit the entries
entries = [] & boot_order = [] & /boot/esps/0/contents/files = [{"path": "efi/boot/bootx64.efi"}] => ok
entries = [] & /boot/esps/0/contents/files = [{"path": "x"}]
  => .: there is no entry, and no EFI/BOOT/BOOTX64.EFI either & boot_order: doesn't fit the entries
entries = [] & boot_order = []
  & /boot/esps += {"device": "vda2", "mounted_at": "/", "contents": {"files": [{"path": "x"}]}}
  => /boot/esps/1/device: isn't FAT of the ESP type
entries = [] & boot_order = [] & /boot/esps/0/contents/files = [{"path": "EFI/x.efi"}]
  => .: there is no entry, and no EFI/BOOT/BOOTX64.EFI either
entries = [] & boot_order = [] & /boot/esps = [] => /boot/esps: there is no EFI system partition
  & .: there is no entry, and no EFI/BOOT/BOOTX64.EFI either
entries/0/file = "/EFI/ubuntu/shimx64.efi" or "\\efi/UBUNTU\\SHIMX64.EFI" => ok
entries/0/file = "\\EFI\\x.efi" or "\\\\EFI\\ubuntu\\shimx64.efi"
  => entries/0/file: isn't in the list of the ESP's files
entries/0/file = "\\EFI\\ubuntu\\grub.cfg" => entries/0/file: isn't a .efi file
entries/0/file = "EFI\\ubuntu\\shimx64.efi" or "\\efi" or "\\éfi" or "" or 1 or null
  => entries/0/file: isn't in the list of the ESP's files & entries/0/file: isn't a .efi file
entries/0/file = "\\.efi" => entries/0/file: isn't in the list of the ESP's files
entries/0/description = "é" or "0123456789012345678901234567890123456789012345678901234567890123"
  or "ééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééé0" => ok
entries/0/description = "" or 1 or null or "01234567890123456789012345678901234567890123456789012345678901234"
  => entries/0/description: isn't 1 to 64 characters
entries/0/partition/number = 2 or "1" or null => entries/0/partition: isn't as the partition is
entries/0/partition/start_lba = 4096 or null => entries/0/partition: isn't as the partition is
entries/0/partition/sectors = 1562625 or null => entries/0/partition: isn't as the partition is
entries/0/partition/device = "vda2" => entries/0/file: isn't in the list of the ESP's files
  & entries/0/partition: isn't as the partition is
entries/0/partition = null or {} => entries/0/file: isn't in the list of the ESP's files
  & entries/0/partition: isn't as the partition is
# The partition can be on any disk, and of two with one name the first is meant.
/storage/disks += {"name": "vdb", "partitions": [{"name": "vdb1", "number": 1, "start_lba": 1, "sectors": 1}]}
  & entries/0/partition = {"device": "vdb1", "number": 1, "start_lba": 1, "sectors": 1}
  => /storage/disks/1/logical_sector_size: is neither 512 nor 4096
  & entries/0/file: isn't in the list of the ESP's files
/storage/disks/0/partitions/1/name = "vda1"
  => /storage/disks/0/partitions/1/name: isn't vda2, the disk's with its number
  & /storage/disks/0/partitions/1/name: is there twice
  & /storage/fstab/0: resolves_to is vda2, which isn't in the layout
  & /storage/fstab/1: its type is vfat, but vda1 has another
  & /storage/fstab/1: /dev/disk/by-uuid/DF75-11F7 isn't vda1 & /boot/esps/0/device: isn't FAT of the ESP type
entries += {"number": "0001", "description": "x", "file": "\\EFI\\ubuntu\\mmx64.efi",
  "partition": {"device": "vda1", "number": 1, "start_lba": 2048, "sectors": 1562624}} => ok
entries += {} => boot_order: doesn't fit the entries & entries/1/file: isn't in the list of the ESP's files
  & entries/1/file: isn't a .efi file
  & entries/1/description: isn't 1 to 64 characters & entries/1/partition: isn't as the partition is
"#;

    #[test]
    fn every_text() {
        check(TEXTS);
        // Paths and keys with a line's end, which a table can't have.
        let odd = json::parse(r#"{"a\nb": "\n"}"#).unwrap();
        let v = with(&layouts()["deb"], "/host/x", Some(odd));
        let key = "/host/x: has a key with a control character";
        let text = "/host/x/a\nb: has a control character, or is 4 KiB or longer";
        assert_eq!(said(&v), [key, text]);
    }

    const TEXTS: &str = r#"
[deb /host]
hostname = "a\nb" or "\u0000" or "\u007f" or "é\u0085" => hostname: has a control character, or is 4 KiB or longer
x = {"a/b": ["c", {"~d": "\t"}]} => x/a~1b/1/~0d: has a control character, or is 4 KiB or longer
x = {"a\nb": 1, "c": 1, "d\n": 1} => x: has a key with a control character & x: has a key with a control character
/storage/mounts/0/options = "a\u001bb" => /storage/mounts/0/options: has a control character, or is 4 KiB or longer
# A key at the top is as it is.  What this program says there isn't `load`'s to read.
/a~b = "\n" & /mondo2 = "\n" => /a~b: has a control character, or is 4 KiB or longer
  & /mondo2: has a control character, or is 4 KiB or longer
/mondo = "\n" or {"a\nb": ["\n"]} => ok
"#;

    #[test]
    fn a_text_is_under_4_kib_and_nothing_is_deep() {
        let deb = &layouts()["deb"];
        let with_x = |x: Value| said(&with(deb, "/x", Some(x)));
        let long = "has a control character, or is 4 KiB or longer";
        assert_eq!(with_x("é".repeat(2048).into()), [format!("/x: {long}")]);
        assert_eq!(with_x(format!("a{}", "é".repeat(2047)).into()), [""; 0]);

        let in_list = |v| Value::Arr(vec![v]);
        let in_object = |v| Value::Obj(vec![("0".into(), v)]);
        for within in [&in_list as &dyn Fn(Value) -> Value, &in_object] {
            let nested = |levels| (0..levels).fold("\n".into(), |v, _| within(v));
            let at = |levels| format!("/x{}", "/0".repeat(levels));
            let deep = format!("{}: is too deep", at(33));
            assert_eq!(with_x(nested(32)), [format!("{}: {long}", at(32))]);
            assert_eq!(with_x(nested(34)), [&deep[..]]);
            assert_eq!(with_x(nested(33)), [format!("{}: {long}", at(33)), deep]);
        }
    }

    #[test]
    fn a_name_in_a_btrfs_has_up_to_255_bytes() {
        let btrfs = &layouts()["btrfs"];
        let path = "/storage/btrfs/0/subvolumes/3";
        for (bytes, faults) in [(255, 0), (256, 1)] {
            let name = "a".repeat(bytes);
            let one = json::parse(&format!(r#"{{"id": 300, "path": "a/{name}"}}"#));
            let said = said(&with(btrfs, path, one.ok()));
            let wanted = [format!("{path}/path: is no path of a subvolume")];
            assert_eq!(said, wanted[..faults]);
        }
    }

    #[test]
    fn an_lvm_name_has_up_to_127_bytes() {
        let lvm = &layouts()["lvm"];
        for (bytes, right) in [(127, true), (128, false)] {
            let path = "/storage/lvm/volume_groups/0/name";
            let v = with(lvm, path, Some("a".repeat(bytes).into()));
            let fault = format!("{path}: is no name for LVM");
            assert_eq!(!said(&v).contains(&fault), right, "{bytes}");
        }
    }

    #[test]
    fn any_json_has_an_answer() {
        check(ANYTHING);
        let nothing = said(&Value::Obj(Vec::new()));
        for v in [Value::Null, Value::Arr(Vec::new()), 1u64.into()] {
            assert_eq!(said(&v), nothing);
        }
    }

    const ANYTHING: &str = r#"
[empty ]
/x = 1
  => /format: is neither bko-holt nor bko-mondo-draft & /schema: isn't 1 & /firmware/mode: is neither bios nor uefi
  & /os: isn't a system that can be restored & /storage/disks: there is none
  & /storage/fstab: has no line for / with a device of the layout & /boot/loader/name: isn't grub
  & /boot/initramfs/generator: is neither initramfs-tools nor dracut & /boot/kernels/installed: there is none
  & /storage/disks: not one of them has GRUB's boot code, or several have
/firmware = {"mode": "uefi"} & /boot = {"esps": [{}], "efi": {"entries": [{}]}}
  & /storage = {"disks": [{}, 1], "dm_devices": [{}], "fstab": [1, {}], "btrfs": [{}], "backup_sources": [{}],
  "mounts": [{}],
  "lvm": {"volume_groups": [{"physical_volumes": [{}], "logical_volumes": [{"segments": [{"stripes": [1, 2, 3]}]}]}]}}
  => /format: is neither bko-holt nor bko-mondo-draft & /schema: isn't 1 & /os: isn't a system that can be restored
  & /storage/disks/0/name: is no disk's name & /storage/disks/0/logical_sector_size: is neither 512 nor 4096
  & /storage/disks/1/name: is no disk's name & /storage/disks/1/name: is there twice
  & /storage/disks/1/logical_sector_size: is neither 512 nor 4096
  & /storage/lvm/volume_groups/0/name: is no name for LVM
  & /storage/lvm/volume_groups/0/id: isn't one of LVM's ids, or there twice
  & /storage/lvm/volume_groups/0/extent_size_bytes: is no size for an extent
  & /storage/lvm/volume_groups/0/status: is missing, lacks a flag, or has one that can't be made
  & /storage/lvm/volume_groups/0/physical_volumes/0/id: isn't one of LVM's ids, or there twice
  & /storage/lvm/volume_groups/0/physical_volumes/0/status: is missing, lacks a flag, or has one that can't be made
  & /storage/lvm/volume_groups/0/physical_volumes/0: lacks dev_size_bytes, pe_start_bytes or pe_count
  & /storage/lvm/volume_groups/0/physical_volumes/0: has more extents than room
  & /storage/lvm/volume_groups/0/physical_volumes/0/device: isn't a partition with this PV on it
  & /storage/lvm/volume_groups/0/logical_volumes/0/name: is no name for LVM
  & /storage/lvm/volume_groups/0/logical_volumes/0/id: isn't one of LVM's ids, or there twice
  & /storage/lvm/volume_groups/0/logical_volumes/0/status: is missing, lacks a flag, or has one that can't be made
  & /storage/lvm/volume_groups/0/logical_volumes/0/segments/0/type: isn't striped
  & /storage/lvm/volume_groups/0/logical_volumes/0/segments/0: leaves a gap, or overlaps
  & /storage/lvm/volume_groups/0/logical_volumes/0/segments/0: its stripes don't fit its extents
  & /storage/lvm/volume_groups/0/logical_volumes/0/size_bytes: isn't what its segments have
  & /storage/dm_devices/0/name: isn't dm- and a number & /storage/dm_devices/0/dm/dm_name: isn't -
  & /storage/dm_devices/0/dm/target: isn't lvm & /storage/dm_devices/0/content: is missing; an empty volume has null
  & /storage/fstab/0: "" is no mount point & /storage/fstab/0: has no options, or white space in them
  & /storage/fstab/1: "" is no mount point & /storage/fstab/1: has no options, or white space in them
  & /storage/fstab: has no line for / with a device of the layout & /storage/btrfs/0/devices: isn't one device
  & /storage/backup_sources/0: isn't as storage.mounts has it & /storage/backup_sources: doesn't have /
  & /boot/loader/name: isn't grub & /boot/loader/firmware: isn't the firmware's mode
  & /boot/initramfs/generator: is neither initramfs-tools nor dracut & /boot/kernels/installed: there is none
  & /boot/esps/0/device: isn't FAT of the ESP type & /boot/esps/0/mounted_at: isn't what fstab has
  & /boot/esps/0/contents/files: has no file, or one without a path & /boot/efi/boot_order: doesn't fit the entries
  & /boot/efi/entries/0/file: isn't in the list of the ESP's files & /boot/efi/entries/0/file: isn't a .efi file
  & /boot/efi/entries/0/description: isn't 1 to 64 characters & /boot/efi/entries/0/partition: isn't as the partition is
# Numbers at their ends.
[lvm /storage/lvm/volume_groups/0]
extent_size_bytes = 18446744073709551615
  => extent_size_bytes: is no size for an extent & physical_volumes/0: has more extents than room
  & logical_volumes/0/size_bytes: isn't what its segments have
  & logical_volumes/1/size_bytes: isn't what its segments have
  & /storage/dm_devices/0/size_bytes: isn't the volume's & /storage/dm_devices/1/size_bytes: isn't the volume's
logical_volumes/0/segments/0/extent_count = 18446744073709551615
  => logical_volumes/0/segments/0: is on extents that aren't there, or used twice
  & logical_volumes/0/size_bytes: isn't what its segments have
  & logical_volumes/1/segments/0: is on extents that aren't there, or used twice
  & /storage/dm_devices/1/size_bytes: isn't the volume's
"#;

    #[test]
    fn a_key_in_a_json_pointer() {
        assert_eq!(pointer("a/b~c~1/"), "a~1b~0c~01~1");
        assert_eq!(pointer(""), "");
    }
}
