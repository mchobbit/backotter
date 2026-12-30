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
const NILFS2: [&str; 1] = ["block_count"];

// What is said of more than one type.
const UNKNOWN_FEATURE: &str = "have one that isn't known";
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
        let text = "has one without another that it needs";
        self.need(ok, "features", text);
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
    use super::super::testing::{deb, made, on_btrfs, rlvm, root_is, set, ubuefi};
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
        /// With `/` on btrfs, on F2FS and on NILFS2.
        Btr,
        F2,
        Nil,
    }

    /// Each M's layout.
    fn all_made() -> [Value; 6] {
        let btrfs = on_btrfs(&[
            ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs"),
            ("/home", "subvol=@home", "subvolid=257,subvol=/@home"),
            ("/srv/x", "", "subvolid=258,subvol=/@x"),
            // `load` wouldn't mount this one.
            ("/srv/y", "", "subvolid=257,subvol=/@home"),
        ]);
        let of = |kind| {
            let mut f = deb();
            root_is(&mut f, kind, "rw");
            f
        };
        let all = [deb(), ubuefi(), rlvm(), btrfs, of("f2fs"), of("nilfs2")];
        all.map(|f| made(&f, &[]))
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
        use M::{Btr, Deb, Efi, F2, Lvm, Nil};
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
                Put("/storage/disks/0/partitions/0/content/type", "\"jfs\""),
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
            (
                8,
                Btr,
                Put(
                    "/storage/disks/0/partitions/2/content/features",
                    r#"["raid56"]"#,
                ),
                "content/features",
            ),
            (
                8,
                Btr,
                Put(
                    "/storage/disks/0/partitions/2/content/compat_ro_features",
                    r#"["verity"]"#,
                ),
                "content/compat_ro_features",
            ),
            (
                8,
                Btr,
                Put(
                    "/storage/disks/0/partitions/2/content/compat_ro_features",
                    r#"["block_group_tree"]"#,
                ),
                "content/compat_ro_features",
            ),
            (
                8,
                Btr,
                Put("/storage/disks/0/partitions/2/content/sector_size", "16384"),
                "content/sector_size",
            ),
            (
                8,
                Btr,
                Put("/storage/disks/0/partitions/2/content/node_size", "2048"),
                "content/node_size",
            ),
            (
                8,
                Btr,
                Put("/storage/disks/0/partitions/2/content/node_size", "5000"),
                "content/node_size",
            ),
            (
                8,
                Btr,
                Put("/storage/disks/0/partitions/2/content/checksum", r#""md5""#),
                "content/checksum",
            ),
            (
                8,
                Btr,
                Put(
                    "/storage/disks/0/partitions/2/content/total_bytes",
                    "99999999999999",
                ),
                "content/total_bytes",
            ),
            (
                8,
                F2,
                Put(
                    "/storage/disks/0/partitions/2/content/features",
                    r#"["zoned"]"#,
                ),
                "content/features",
            ),
            (
                8,
                F2,
                Put("/storage/disks/0/partitions/2/content/block_size", "1024"),
                "content/block_size",
            ),
            (
                8,
                F2,
                Put("/storage/disks/0/partitions/2/content/blocks", "99999999"),
                "content/blocks",
            ),
            (
                8,
                Nil,
                Put("/storage/disks/0/partitions/2/content/features", r#"["x"]"#),
                "content/features",
            ),
            (
                8,
                Nil,
                Put("/storage/disks/0/partitions/2/content/block_size", "512"),
                "content/block_size",
            ),
            (
                8,
                Nil,
                Put(
                    "/storage/disks/0/partitions/2/content/blocks_per_segment",
                    "100",
                ),
                "content/blocks_per_segment",
            ),
            (
                8,
                Nil,
                Put(
                    "/storage/disks/0/partitions/2/content/blocks_per_segment",
                    "8",
                ),
                "content/blocks_per_segment",
            ),
            (
                8,
                Nil,
                Put(
                    "/storage/disks/0/partitions/2/content/reserved_segments_percentage",
                    "0",
                ),
                "content/reserved_segments_percentage",
            ),
            (
                8,
                Nil,
                Put(
                    "/storage/disks/0/partitions/2/content/size_bytes",
                    "99999999999999",
                ),
                "content/size_bytes",
            ),
            (
                8,
                Btr,
                Drop("/storage/disks/0/partitions/2/content/features"),
                "content/features",
            ),
            (
                8,
                F2,
                Drop("/storage/disks/0/partitions/2/content/features"),
                "content/features",
            ),
            (
                8,
                Nil,
                Drop("/storage/disks/0/partitions/2/content/features"),
                "content/features",
            ),
            (
                8,
                Btr,
                Drop("/storage/disks/0/partitions/2/content/compat_ro_features"),
                "content/compat_ro_features",
            ),
            // `load` takes the first of two.
            (
                17,
                Btr,
                Put(
                    "/storage/fstab/4/options",
                    r#""subvol=@home,subvol=@rootfs""#,
                ),
                "/fstab/4/options",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/devices", r#"["vda3", "vda1"]"#),
                "/btrfs/0/devices",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/devices", r#"["vda1"]"#),
                "/btrfs/0/devices",
            ),
            (
                17,
                Btr,
                Put(
                    "/storage/btrfs/0/uuid",
                    r#""7e57ab1e-0000-4000-8000-000000000001""#,
                ),
                "/btrfs/0/uuid",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/allocation_profiles/data", r#"["raid1"]"#),
                "/allocation_profiles/data",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/allocation_profiles/metadata", "[]"),
                "/allocation_profiles/metadata",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/path", r#""a/../b""#),
                "/subvolumes/1/path",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/path", r#""""#),
                "/subvolumes/1/path",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/path", r#""@rootfs""#),
                "/subvolumes/1/path",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/id", "256"),
                "/subvolumes/1/id",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/id", "255"),
                "/subvolumes/1/id",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/subvolumes/1/id", r#""x""#),
                "/subvolumes/1/id",
            ),
            (
                17,
                Btr,
                Put("/storage/btrfs/0/default_subvolume/id", "300"),
                "/default_subvolume/id",
            ),
            (
                17,
                Btr,
                Drop("/storage/btrfs/0/default_subvolume/id"),
                "/default_subvolume/id",
            ),
            (
                17,
                Btr,
                Put("/storage/fstab/4/options", r#""subvol=@gone""#),
                "/fstab/4/options",
            ),
            (
                17,
                Btr,
                Put("/storage/fstab/4/options", r#""subvolid=300""#),
                "/fstab/4/options",
            ),
            (
                17,
                Btr,
                Put(
                    "/storage/fstab/4/options",
                    r#""subvolid=257,subvol=@rootfs""#,
                ),
                "/fstab/4/options",
            ),
            (17, Btr, Put("/storage/btrfs", "[]"), "/partitions/2"),
            (
                17,
                Btr,
                Push("/storage/btrfs", r#"{"devices": ["vda3"]}"#),
                "/btrfs/1/devices",
            ),
            (
                18,
                Btr,
                Put("/storage/backup_sources/2/subvol", r#""/@rootfs""#),
                "/backup_sources/2",
            ),
            (
                18,
                Btr,
                Put("/storage/backup_sources/2/device", r#""vda1""#),
                "/backup_sources/2",
            ),
            (
                18,
                Btr,
                Put("/storage/backup_sources/2/path", r#""/hom""#),
                "/backup_sources/2",
            ),
            (
                18,
                Btr,
                Put("/storage/backup_sources/2/from", r#""/hom""#),
                "/backup_sources/2",
            ),
            (
                18,
                Btr,
                Put("/storage/backup_sources/2/fstype", r#""ext4""#),
                "/backup_sources/2",
            ),
            (
                18,
                Btr,
                Push("/storage/backup_sources", r#"{"path": "/"}"#),
                "/backup_sources/4",
            ),
            (
                18,
                Btr,
                Drop("/storage/backup_sources/1"),
                "/backup_sources",
            ),
            (
                18,
                Btr,
                Push(
                    "/storage/backup_sources",
                    r#"{"path": "/srv/y", "from": "/srv/y", "device": "vda3",
                    "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/@home"}"#,
                ),
                "/backup_sources",
            ),
        ]
    }

    #[test]
    fn the_real_layouts_have_no_fault() {
        for v in all_made() {
            assert_eq!(structure(&v), []);
        }
    }

    /// What GRUB had in its own block no record has.
    #[test]
    fn a_block_of_grubs_is_made_empty() {
        let v = &all_made()[M::Btr as usize];
        for (block, faults) in [("{}", 0), (r#"{"next_entry":"1"}"#, 1), ("null", 1)] {
            let mut v = v.clone();
            let c = v.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]);
            let Some(Value::Obj(all)) = c else { panic!() };
            all.push(("grub_env_block".into(), json::parse(block).unwrap()));
            let found = structure(&v);
            assert_eq!(found.len(), faults, "{block}: {found:?}");
        }
    }

    #[test]
    fn each_check_finds_what_it_is_for() {
        let good = all_made();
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
            (1..=18).collect::<Vec<_>>()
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
