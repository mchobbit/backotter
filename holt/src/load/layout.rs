//! A `bko-holt dump` read back: the contract checks, and typed views of the
//! parts `load` rebuilds.  Everything else stays in the JSON (`Layout::v`),
//! read where it's needed.

use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The formats `load` reads: this tool's, and the same document from before
/// the rename (bko-laydump 0.1).
pub const FORMATS: [&str; 2] = [crate::report::FORMAT, crate::report::FORMAT_OLD];
pub const SCHEMA: u64 = 1;
/// Every dump schema `load` reads: the api document's `dump_schemas`, which
/// an image build copies into the stick's marker, so the backup tool can
/// warn when a stick can't read a machine's dump (holt-json.md's open
/// question 11).
pub const DUMP_SCHEMAS: &[u64] = &[SCHEMA];

/// `DUMP_SCHEMAS` in words: "schema 1", or "schemas 1, 2".
fn schemas_read() -> String {
    let l: Vec<String> = DUMP_SCHEMAS.iter().map(u64::to_string).collect();
    format!(
        "schema{} {}",
        if l.len() == 1 { "" } else { "s" },
        l.join(", ")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Gpt,
    Mbr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub kind: TableKind,
    /// The disk GUID (GPT) or the 32-bit disk signature as "0x1234abcd" (MBR).
    pub id: Option<String>,
    pub first_usable_lba: Option<u64>,
    pub last_usable_lba: Option<u64>,
    /// GPT's backup header, where the source had it (its last sector, but
    /// on a disk grown without moving the table).
    pub backup_lba: Option<u64>,
    pub entry_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub number: u32,
    /// Its kernel name on the source (vda1, nvme0n1p2).
    pub name: String,
    pub start_lba: u64,
    pub sectors: u64,
    /// A GPT type GUID, or an MBR type as "0x83".
    pub ptype: String,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub attributes: u64,
    pub bootable: bool,
    pub extended: bool,
    pub logical: bool,
    pub content: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub name: String,
    pub size_bytes: u64,
    pub sector_size: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub wwid: Option<String>,
    pub table: Option<Table>,
    pub parts: Vec<Part>,
    /// What's on the whole disk when it has no table (a pool member, a PV).
    pub content: Value,
    /// Whether the disk holds anything at all; an empty one needs no target.
    pub used: bool,
}

impl Disk {
    pub fn describe(&self) -> String {
        let mut s = format!("{} ({}", self.name, crate::report::human(self.size_bytes));
        if let Some(m) = &self.model {
            s += &format!(", {m}");
        }
        if let Some(n) = &self.serial {
            s += &format!(", serial {n}");
        }
        s + ")"
    }
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub v: Value,
    pub disks: Vec<Disk>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn b(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

/// The key of OpenRC dmcrypt's `swap=` entry E with no `key=`: its
/// cryptsetup `options=` (dmcrypt's default `-c aes -h sha1 -d
/// /dev/urandom` when there are none) name it with `-d`/`--key-file`.
/// None for a `target=`, a `key=`, or options naming no key file (a
/// passphrase at every boot).
fn dmcrypt_swap_key(e: &Value) -> Option<String> {
    if s(e, "type").as_deref() != Some("swap") || s(e, "key_file").is_some() {
        return None;
    }
    let opts = s(e, "cryptsetup_options").unwrap_or_else(|| "-c aes -h sha1 -d /dev/urandom".into());
    let mut key = None;
    let mut w = opts.split_whitespace();
    while let Some(o) = w.next() {
        if o == "-d" || o == "--key-file" {
            key = w.next().map(str::to_string);
        } else if let Some(k) = o.strip_prefix("--key-file=") {
            key = Some(k.to_string());
        } else if let Some(k) = o.strip_prefix("-d").filter(|k| !k.is_empty()) {
            key = Some(k.to_string());
        }
    }
    key
}

/// `"0x0000000000000001"` or a number.
fn attrs(v: &Value) -> u64 {
    match v.get("attributes") {
        Some(Value::Str(t)) => u64::from_str_radix(t.trim_start_matches("0x"), 16).unwrap_or(0),
        Some(x) => x.as_u64().unwrap_or(0),
        None => 0,
    }
}

fn table(v: &Value) -> Option<Table> {
    let kind = match v.get("type").and_then(Value::as_str)? {
        "gpt" => TableKind::Gpt,
        "dos" | "mbr" => TableKind::Mbr,
        _ => return None,
    };
    let id = match kind {
        TableKind::Gpt => s(v, "disk_guid"),
        // dump writes the MBR signature as bare hex ("ffe14ceb"); sfdisk
        // wants it with 0x, or reads it as decimal.
        TableKind::Mbr => match v.get("disk_signature") {
            Some(Value::Str(t)) => u32::from_str_radix(t.trim_start_matches("0x"), 16)
                .ok()
                .map(|n| format!("0x{n:08x}")),
            Some(x) => x.as_u64().map(|n| format!("0x{n:08x}")),
            None => None,
        },
    };
    Some(Table {
        kind,
        id,
        first_usable_lba: v.get_u64_lenient("first_usable_lba"),
        last_usable_lba: v.get_u64_lenient("last_usable_lba"),
        backup_lba: v.get_u64_lenient("backup_lba"),
        entry_count: v.get_u64_lenient("entry_count"),
    })
}

fn part(v: &Value, sector: u64) -> Option<Part> {
    let start_lba = v
        .get_u64_lenient("start_lba")
        .or_else(|| v.get_u64_lenient("start_bytes").map(|b| b / sector))?;
    let sectors = v
        .get_u64_lenient("sectors")
        .or_else(|| v.get_u64_lenient("size_bytes").map(|b| b / sector))?;
    let ptype = match v.get("type") {
        Some(Value::Str(t)) => t.clone(),
        Some(x) => format!("0x{:02x}", x.as_u64().unwrap_or(0)),
        None => return None,
    };
    Some(Part {
        number: v.get_u64_lenient("number")? as u32,
        name: s(v, "name").unwrap_or_default(),
        start_lba,
        sectors,
        ptype,
        uuid: s(v, "uuid"),
        label: s(v, "partlabel").filter(|l| !l.is_empty()),
        attributes: attrs(v),
        bootable: b(v, "bootable"),
        extended: b(v, "extended"),
        logical: b(v, "logical"),
        content: v.get("content").cloned().unwrap_or(Value::Null),
    })
}

/// Disk D of a dump (its JSON), as load takes it; Err where its table is
/// none load can make.
pub(crate) fn disk_in(d: &Value) -> Result<Disk, String> {
    let sector = d
        .get_u64_lenient("logical_sector_size")
        .unwrap_or(512)
        .max(512);
    let tv = d.get("partition_table").cloned().unwrap_or(Value::Null);
    let table = table(&tv);
    if !tv.is_null() && table.is_none() {
        let t = tv.get("type").and_then(Value::as_str).unwrap_or("?");
        return Err(format!(
            "{}: partition table type {t:?} isn't one bko-holt load can make",
            s(d, "name").unwrap_or_default()
        ));
    }
    let parts: Vec<Part> = d
        .get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| part(p, sector))
        .collect();
    let content = d.get("content").cloned().unwrap_or(Value::Null);
    Ok(Disk {
        name: s(d, "name").unwrap_or_default(),
        size_bytes: d.get_u64_lenient("size_bytes").unwrap_or(0),
        sector_size: sector,
        model: s(d, "model"),
        serial: s(d, "serial"),
        wwid: s(d, "wwid"),
        used: table.is_some() || !content.is_null(),
        table,
        parts,
        content,
    })
}

/// The most a size or a place on a device may be in a layout, in bytes: 64
/// PiB, past any device's, and little enough that a sum of a few of them, or
/// a hundred of one, fits in 64 bits.  Past any disk or array made, and
/// four times the largest LV that LVM makes with its default 4 MiB extents
/// (2^32 extents, 16 PiB), thin ones too.  Virtual devices may be bigger (a
/// thin LV in a group with extents over 16 MiB, a sparse zvol: ZFS allows 8
/// EiB, GPT 2^64 sectors): their layouts are refused, as load's percentages
/// (a size times 100) and sums would need 128 bits past this.
const MOST_BYTES: u128 = 1 << 56;

/// A size or a place X (a part of the dump's `storage`, inside what is
/// named NAME) gives in bytes, sectors, blocks or extents that no device
/// has, as said to the user: none of load's products and sums of them wraps
/// where this is None.  UNITS: the sector and the extent size of what X is
/// in.  UNMADE: the contents that load makes nothing of, and so counts
/// nothing of, which aren't looked into (sizes.rs `unmade`).
fn impossible_size(x: &Value, name: &str, units: (u64, u64), unmade: &[&Value]) -> Option<String> {
    if unmade.iter().any(|c| std::ptr::eq(*c, x)) {
        return None;
    }
    let kv = match x {
        Value::Arr(a) => return a.iter().find_map(|x| impossible_size(x, name, units, unmade)),
        Value::Obj(kv) => kv,
        _ => return None,
    };
    let n = |k: &str| x.get_u64_lenient(k);
    let name = x.get("name").and_then(Value::as_str).unwrap_or(name);
    let (sector, extent) = (
        n("logical_sector_size").unwrap_or(units.0),
        n("extent_size_bytes").unwrap_or(units.1),
    );
    let block = n("block_size").unwrap_or(1);
    let past = |n: u64, each: u64| u128::from(n) * u128::from(each.max(1)) > MOST_BYTES;
    let too_big = |k: &str, v: &Value| {
        // An LVM segment's stripes: each PV's name and the extent it
        // starts at.
        if k == "stripes" {
            return v
                .as_array()
                .is_some_and(|a| a.iter().any(|s| s.as_u64().is_some_and(|n| past(n, extent))));
        }
        // A GPT header's fields of 32 bits (sfdisk's table-length).
        if matches!(k, "entry_count" | "entry_size") {
            return n(k).is_some_and(|n| n > u64::from(u32::MAX));
        }
        let each = match k {
            "start_lba" | "end_lba" | "sectors" => sector,
            "start_extent" | "extent_count" | "pe_count" => extent,
            "blocks" | "ag_blocks" | "log_blocks" | "blocks_per_group" | "first_data_block"
            | "reserved_blocks" | "reserved_gdt_blocks" | "stripe_unit" | "stripe_width"
            | "log_stripe_unit" => block,
            "inodes_per_group" => n("inode_size").unwrap_or(1),
            "stripe_size" | "chunk_size" => 512,
            "size" | "offset" | "bytes" | "block_size" | "inode_size" | "logical_sector_size"
            | "provsize" => 1,
            _ if k.ends_with("_bytes") => 1,
            _ => return false,
        };
        n(k).is_some_and(|n| past(n, each))
    };
    if let Some((k, v)) = kv.iter().find(|(k, v)| too_big(k, v)) {
        return Some(format!(
            "{name}: the layout gives {k} {}, more than any device has: the dump misread it, or the layout file is damaged or was changed",
            v.compact()
        ));
    }
    // A partition's three numbers, of which the table is made from two and
    // read back by the third.
    if let (Some(start), Some(len), Some(end)) = (n("start_lba"), n("sectors"), n("end_lba")) {
        if start.saturating_add(len) != end.saturating_add(1) {
            return Some(format!(
                "{name}: the layout gives start_lba {start}, sectors {len} and end_lba {end}, which don't fit together: the layout file is damaged or was changed"
            ));
        }
    }
    kv.iter()
        .find_map(|(_, x)| impossible_size(x, name, (sector, extent), unmade))
}

/// The most a btrfs subvolume's ID may be in a layout: a btrfs counts them
/// up from 256, one a subvolume made, so none comes near; and the IDs load
/// counts on from one (placeholders, shared snapshots) don't wrap.
const MOST_SUBVOLUME_ID: u64 = 1 << 56;

/// A btrfs subvolume ID of V's no btrfs has made, as said to the user.
fn impossible_subvolume_id(v: &Value) -> Option<String> {
    let fss = v.at(&["storage", "btrfs"]).and_then(Value::as_array)?;
    fss.iter().find_map(|fs| {
        let subs = fs.get("subvolumes").and_then(Value::as_array)?;
        subs.iter().find_map(|s| {
            let id = s.get_u64_lenient("id").filter(|&id| id > MOST_SUBVOLUME_ID)?;
            Some(format!(
                "btrfs {}: the layout gives subvolume {} the ID {id}, more than any btrfs has made: the dump misread it, or the layout file is damaged or was changed",
                fs.get_str("uuid").unwrap_or_default(),
                s.get_str("path").unwrap_or_default()
            ))
        })
    })
}

/// What in the layout V no device or btrfs has (`impossible_size`,
/// `impossible_subvolume_id`), as said to the user: load refuses V for it,
/// and dump says so at its end.
pub(crate) fn impossible_numbers(v: &Value) -> Option<String> {
    let unmade = super::sizes::unmade(v);
    // (Not the mounts': a network filesystem may say it has any size.)
    ["disks", "md_arrays", "dm_devices", "softraid_volumes", "lvm"]
        .iter()
        .find_map(|sect| impossible_size(v.at(&["storage", sect])?, sect, (512, 1), &unmade))
        .or_else(|| impossible_subvolume_id(v))
}

/// The storage sections whose entries are block devices with partitions,
/// in the order load walks them.
const DEVICE_SECTIONS: [&str; 3] = ["disks", "md_arrays", "dm_devices"];

/// Every device of layout V: storage's disks, md arrays and dm devices,
/// each followed by its partitions.
pub fn all_devices(v: &Value) -> impl Iterator<Item = &Value> {
    DEVICE_SECTIONS
        .iter()
        .flat_map(move |sect| {
            v.at(&["storage", sect])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .flat_map(|d| {
            std::iter::once(d).chain(
                d.get("partitions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
        })
}

/// The first of `all_devices(V)` named NAME.
pub fn find_device<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    all_devices(v).find(|d| d.get("name").and_then(Value::as_str) == Some(name))
}

/// Every block device's entry of layout V by its kernel name on the source:
/// disks, their partitions, md arrays, device-mapper devices and OpenBSD's
/// softraid volumes.
pub(crate) fn device_in<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    for sect in ["disks", "md_arrays", "dm_devices", "softraid_volumes"] {
        for d in v
            .at(&["storage", sect])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if d.get("name").and_then(Value::as_str) == Some(name) {
                return Some(d);
            }
            // A BSD disklabel's partitions (other/) are the disk's too.
            for k in ["partitions", "label_partitions"] {
                for p in d.get(k).and_then(Value::as_array).into_iter().flatten() {
                    if p.get("name").and_then(Value::as_str) == Some(name) {
                        return Some(p);
                    }
                }
            }
            // A GELI provider (FreeBSD's vtbd0p3.eli): its record, whose
            // content is what's inside it.
            for p in std::iter::once(d).chain(
                d.get("partitions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            ) {
                if p.at(&["geli", "provider"]).and_then(Value::as_str) == Some(name) {
                    return p.get("geli");
                }
            }
        }
    }
    None
}

/// F on each of `all_devices(V)`, in the same order, for writing: a device
/// before its partitions (which F may have changed).
pub fn for_each_device_mut(v: &mut Value, mut f: impl FnMut(&mut Value)) {
    for sect in DEVICE_SECTIONS {
        for d in v
            .at_mut(&["storage", sect])
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            f(d);
            for p in d
                .get_mut("partitions")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                f(p);
            }
        }
    }
}

/// A dump from before `rewrite-1`'s fix resolved a UEFI boot entry's
/// partition (`boot.efi.entries[].partition.device`) on GPT only: an entry
/// on a dos disk (HD(N,MBR,SIGNATURE,...)) has `device` null, so load made
/// no entry for it.  Each such entry on a primary partition (1-4) gets the
/// partition of the one layout disk whose `disk_signature` is SIGNATURE,
/// as `efi::boot_json` now resolves it (the kernel's SIGNATURE-NN).
fn mbr_efi_entry_devices(v: &mut Value, disks: &[Disk]) {
    let Some(entries) = v
        .at_mut(&["boot", "efi", "entries"])
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for e in entries {
        let Some(p) = e.get_mut("partition") else {
            continue;
        };
        if s(p, "table").as_deref() != Some("dos")
            || !p.get("device").is_none_or(Value::is_null)
        {
            continue;
        }
        let (Some(sig), Some(num)) = (
            s(p, "uuid").and_then(|u| u32::from_str_radix(&u, 16).ok()),
            p.get_u64_lenient("number"),
        ) else {
            continue;
        };
        if sig == 0 || !(1..=4).contains(&num) {
            continue;
        }
        let id = format!("0x{sig:08x}");
        let mut on = disks.iter().filter(|d| {
            d.table
                .as_ref()
                .is_some_and(|t| t.kind == TableKind::Mbr && t.id.as_deref() == Some(id.as_str()))
        });
        let (Some(d), None) = (on.next(), on.next()) else {
            continue;
        };
        if let Some(part) = d.parts.iter().find(|x| u64::from(x.number) == num) {
            p.put("device", part.name.as_str());
        }
    }
}

/// Whether storage.dm_devices entry D of layout V is one of a thin pool's
/// own devices (its data and metadata LVs, its -tpool, the visible pool
/// LV, and the raid1, mirror or cache sub-LVs under them:
/// `crate::probe::lvm::thin_pool_own`, the rule the dump's
/// report/btrfs.rs `thin_pool_own` follows): what a probe found on one is
/// a thin LV's (its first chunk), or nothing.  lvcreate makes them (vg).
/// A dump without `holders` gives the layers alone, as before audit D2.
pub(crate) fn thin_pool_own<'a>(v: &'a Value, d: &'a Value) -> bool {
    let dms: &'a [Value] = v
        .at(&["storage", "dm_devices"])
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    crate::probe::lvm::thin_pool_own_in(d, &|n| {
        dms.iter()
            .find(|x| x.get("name").and_then(Value::as_str) == Some(n))
    })
}

/// The source devices of V whose bytes load writes back as they were, and
/// makes nothing on: the raw volumes (`raw_volume`, load/rawvol.rs) and
/// the raw partitions (crate::rawpart).
pub(crate) fn raw_device_names(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v
        .at(&["storage", "dm_devices"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("raw_volume").is_some_and(|r| !r.is_null()))
        .filter_map(|d| s(d, "name"))
        .collect();
    out.extend(crate::rawpart::of_layout(v).into_iter().map(|(n, _, _)| n));
    out
}

/// Whether every device of storage.btrfs entry FS is one of RAW
/// (`raw_device_names`): load doesn't make that btrfs; its bytes come back
/// with the devices'.
pub(crate) fn btrfs_all_raw(fs: &Value, raw: &[String]) -> bool {
    let devs: Vec<&str> = fs
        .get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    !devs.is_empty() && devs.iter().all(|d| raw.iter().any(|r| r == d))
}

/// storage.btrfs as load takes it (audit b1 rerun, U1 and U2):
/// - A thin pool's own devices (`thin_pool_own`) are no btrfs's: a dump
///   from before counted them among the devices of the btrfs written first
///   into the pool (or as one of its own), and load would make the btrfs
///   over the pool.  They come out of every entry; an entry left with none
///   goes.
/// - An entry on raw devices alone (`btrfs_all_raw`: an idle thin snapshot
///   of a mounted btrfs's LV, a raw clone) whose fsid another entry, one
///   load makes, has too: load makes nothing on it and writes its bytes
///   back after, and it would stand for the made one wherever load looks a
///   btrfs up by its fsid (its plan of shared snapshots, its mkfs), so it
///   goes.
///
/// `Layout::from_json` runs it, and so do `reformat::work_out` and
/// `reformat::apply`, which load runs on the dump as read: --reformat
/// takes a btrfs as load makes it, as the --json plan's trials on the
/// layout do.  Running it twice changes nothing.
pub(crate) fn btrfs_load_makes(v: &mut Value) {
    super::seeds::mounted_lines(v);
    let pool: Vec<String> = v
        .at(&["storage", "dm_devices"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| thin_pool_own(v, d))
        .filter_map(|d| s(d, "name"))
        .collect();
    let raw = raw_device_names(v);
    let Some(Value::Arr(fss)) = v.at_mut(&["storage", "btrfs"]) else {
        return;
    };
    if !pool.is_empty() {
        fss.retain_mut(|fs| {
            let Some(Value::Arr(devs)) = fs.get_mut("devices") else {
                return true;
            };
            let before = devs.len();
            devs.retain(|d| !d.as_str().is_some_and(|n| pool.iter().any(|p| p == n)));
            devs.len() == before || !devs.is_empty()
        });
    }
    let made: Vec<String> = fss
        .iter()
        .filter(|fs| !btrfs_all_raw(fs, &raw))
        .filter_map(|fs| s(fs, "uuid").map(|u| u.to_ascii_lowercase()))
        .collect();
    fss.retain(|fs| {
        !(btrfs_all_raw(fs, &raw)
            && s(fs, "uuid").is_some_and(|u| made.contains(&u.to_ascii_lowercase())))
    });
}

/// A dump from before `r2stacks-1`'s fix may give an LVM physical volume on
/// an md array with metadata 1.0 or 0.90 (whose data starts at its members'
/// start) as one of the array's members: LVM refuses an md member, so the
/// array is the PV.  Each such `device` becomes the array that has it as a
/// member and shows the same PV's label itself.
fn pv_on_md_member(v: &mut Value) {
    // (member, array, the PV id the array shows)
    let mut array_of: Vec<(String, String, String)> = Vec::new();
    for a in v
        .at(&["storage", "md_arrays"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(pv)) = (s(a, "name"), a.get("content")) else {
            continue;
        };
        let Some(id) = s(pv, "uuid").filter(|_| s(pv, "type").as_deref() == Some("LVM2_member"))
        else {
            continue;
        };
        for m in a
            .at(&["md", "members"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(dev) = s(m, "device") {
                array_of.push((dev, name.clone(), id.clone()));
            }
        }
    }
    if array_of.is_empty() {
        return;
    }
    for vg in v
        .at_mut(&["storage", "lvm", "volume_groups"])
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for pv in vg
            .get_mut("physical_volumes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let (Some(dev), Some(id)) = (s(pv, "device"), s(pv, "id")) else {
                continue;
            };
            let Some((_, md, _)) = array_of.iter().find(|(m, _, i)| *m == dev && *i == id) else {
                continue;
            };
            if let Some(d) = pv.get_mut("device") {
                *d = Value::from(md.clone());
            }
        }
    }
}

/// The disks of the dump V that load may write.
fn read_disks(v: &Value) -> Result<Vec<Disk>, String> {
    v.arr_at(&["storage", "disks"])
        .iter()
        // Not a RAM disk, nor a ZFS volume (zdN): made inside its pool, not
        // mapped to a disk.
        .filter(|d| !crate::rawpart::unmapped_kind(d))
        .map(disk_in)
        .collect()
}

/// What a partition of an md array is needed for (`Layout::md_partition_use`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MdUse {
    /// Only an fstab line the boot waits for: nofail there would do.
    Fstab,
    /// crypttab, or a stack on it: LUKS, LVM, another array.
    Stack,
}

/// The systems with rpm whose own initramfs generator is dracut.  Not
/// `PCLinuxOS`, which has mkinitrd, nor the systems transactional-update
/// updates, where load remakes no initramfs.
const RPM_DRACUT: &[&str] = &[
    "fedora",
    "ultramarine",
    "nobara",
    "opensuse-tumbleweed",
    "opensuse-leap",
    "rocky",
    "almalinux",
    "centos",
    "mageia",
    "qubes",
];

/// Set (true) on a value of the layout that load assumed, for its note.
pub(crate) const ASSUMED: &str = "assumed";

/// An older dump whose `rpm -qa` failed has an empty package list and so no
/// initramfs generator: dracut, on the systems whose own it is (the user,
/// 2026-12-22).  So has one that read an empty dpkg database before rpm's,
/// which it doesn't tell apart.  Nothing is assumed where the source had an
/// update-initramfs (commands.rs, `foreign_package_list`, refuses that).  A
/// newer dump has no list then, and has looked for dracut's program itself.
fn dracut_for_an_empty_list(v: &mut Value) {
    let empty = matches!(v.at(&["boot", "packages"]), Some(Value::Obj(o)) if o.is_empty());
    let rpm = v
        .at(&["os", "id"])
        .and_then(Value::as_str)
        .is_some_and(|id| RPM_DRACUT.contains(&id));
    if !empty || !rpm {
        return;
    }
    if let Some(i) = v.at_mut(&["boot", "initramfs"]) {
        if i.get("generator") == Some(&Value::Null) && i.get("update_initramfs").is_none() {
            i.put("generator", "dracut");
            i.put(ASSUMED, true);
        }
    }
}

/// Whether L, a line of fstab, can mount a btrfs by its type: `btrfs`, `auto`,
/// or a list with either.  The caller has seen that its device has one.
pub(crate) fn may_mount_btrfs(l: &Value) -> bool {
    let types = l.get_str("type").unwrap_or_default();
    types.split(',').any(|t| matches!(t, "btrfs" | "auto"))
}

/// Whether L, a line of layout V's fstab, mounts a btrfs: by its type, or
/// by its device where that leaves it open.
pub(crate) fn mounts_btrfs(v: &Value, l: &Value) -> bool {
    let on = l.get_str("resolves_to").and_then(|d| device_in(v, d));
    let is_btrfs = on.is_some_and(|d| d.str_at(&["content", "type"]) == Some("btrfs"));
    l.get_str("type") == Some("btrfs") || is_btrfs && may_mount_btrfs(l)
}

/// The mount points of fstab's lines for the btrfs FS that name no
/// subvolume, / first: its default subvolume is what they mount.  Not of one
/// of type `auto` that is noauto where the dump had nothing mounted: load
/// needn't refuse the layout for that.
pub(crate) fn mounts_of_the_default(v: &Value, fs: &Value) -> Vec<String> {
    let devs = fs.get("devices").and_then(Value::as_array);
    let on = |d: &str| devs.is_some_and(|a| a.iter().any(|x| x.as_str() == Some(d)));
    let mut out: Vec<String> = v
        .at(&["storage", "fstab"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| may_mount_btrfs(e))
        .filter(|e| {
            let is_noauto = s(e, "options").is_some_and(|o| o.split(',').any(|x| x == "noauto"));
            let at = s(e, "file").unwrap_or_default();
            !is_noauto
                || s(e, "type").as_deref() == Some("btrfs")
                || super::unlisted::was_mounted(v, &at)
        })
        .filter(|e| s(e, "resolves_to").is_some_and(|d| on(&d)))
        .filter(|e| {
            !s(e, "options").is_some_and(|o| {
                o.split(',')
                    .any(|x| x.starts_with("subvol=") || x.starts_with("subvolid="))
            })
        })
        .filter_map(|e| s(e, "file"))
        .collect();
    out.sort_by_key(|t| t != "/");
    out
}

/// Whether the dump couldn't read the btrfs FS's default subvolume (null,
/// though it was mounted), and it can be another than the top level: only
/// `set-default` sets the `default_subvol` feature, and nothing clears it.
pub(crate) fn default_unread(fs: &Value) -> bool {
    fs.get("mounted") == Some(&Value::Bool(true))
        && fs.get("default_subvolume") == Some(&Value::Null)
        && fs
            .get("features")
            .and_then(Value::as_array)
            .is_none_or(|f| f.iter().any(|x| x.as_str() == Some("default_subvol")))
}

/// `dump`'s warnings for the report V of each btrfs whose default subvolume
/// it couldn't read and load can't tell either, for which load refuses it
/// (`Builder::btrfs_unread`).
pub(crate) fn default_unread_warnings(v: &Value) -> Vec<String> {
    let Ok(l) = Layout::from_json(v.clone()) else {
        return Vec::new();
    };
    l.arr(&["storage", "btrfs"])
        .iter()
        .filter(|fs| default_unread(fs))
        .filter_map(|fs| {
            let at = mounts_of_the_default(&l.v, fs).into_iter().next()?;
            Some(format!(
                "btrfs {}: its default subvolume, which fstab mounts at {at}, couldn't be read, and the subvolume mounted there isn't in the list: bko-holt load refuses this layout; dump and back up again",
                s(fs, "uuid").unwrap_or_default()
            ))
        })
        .collect()
}

/// The path of X, one of a dump's list of a btrfs's subvolumes.
fn listed(x: &Value) -> &str {
    let p = x.get_str("path").unwrap_or_default();
    p.trim_start_matches("<FS_TREE>/")
}

/// A subvolume's path as an older dump lists it: any white space is one space.
fn shortened(path: &str) -> String {
    path.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The subvolumes of the btrfs FS that dump V says were mounted, each with its ID,
/// if the kernel told.
fn mounted_names(v: &Value, fs: &Value) -> BTreeSet<(String, Option<u64>)> {
    let devs = fs.arr_at(&["devices"]);
    let its = |e: &&Value| e.get("device").is_some_and(|d| devs.contains(d));
    let of = |e: &Value| {
        let sv = crate::covered::subvol(e).filter(|sv| !sv.is_empty())?;
        let mut opts = e.get_str("super_options")?.split(',');
        let id = opts.find_map(|o| o.strip_prefix("subvolid=")?.parse().ok());
        Some((sv, id))
    };
    let all = v.arr_at(&["storage", "mounts"]).iter();
    all.filter(its).filter_map(of).collect()
}

/// The names that the list of the btrfs FS in dump V, an older one, has `shortened`,
/// by the mounts: of which of the list each is, by its ID, or as it is the only
/// one.  And those of which that isn't clear.
fn names_shortened(v: &Value, fs: &Value) -> (BTreeMap<usize, String>, Vec<String>) {
    let subs = fs.arr_at(&["subvolumes"]);
    let mounted = mounted_names(v, fs);
    let (mut found, mut unclear) = (BTreeMap::new(), Vec::new());
    for (sv, id) in &mounted {
        let as_listed = shortened(sv);
        if as_listed == *sv || subs.iter().any(|x| listed(x) == sv) {
            continue;
        }
        let its = subs.iter().enumerate();
        let its: Vec<_> = its.filter(|(_, x)| listed(x) == as_listed).collect();
        let alike = mounted.iter().filter(|(x, _)| shortened(x) == as_listed);
        let is_it = |x: &Value| id.is_some() && x.get_u64("id") == *id;
        match (&its[..], its.iter().find(|(_, x)| is_it(x))) {
            ([], _) => {}
            (_, Some((i, _))) => {
                found.insert(*i, sv.clone());
            }
            ([(i, _)], None) if id.is_none() && alike.count() == 1 => {
                found.insert(*i, sv.clone());
            }
            _ => unclear.push(sv.clone()),
        }
    }
    // What is in one of those, and what that is in, has its name in it, or part of
    // that.
    let mut todo: Vec<usize> = found.keys().copied().collect();
    while let Some(i) = todo.pop() {
        let name = found[&i].clone();
        let id = |x: &Value, k: &str| x.get_u64(k);
        let above = id(&subs[i], "parent").or(id(&subs[i], "top_level"));
        let below = shortened(&format!("{name}/."));
        for (j, x) in subs.iter().enumerate() {
            let on = id(x, "parent").or(id(x, "top_level"));
            let is_in = on.is_some() && on == id(&subs[i], "id");
            let is_above = above.is_some() && above == id(x, "id");
            let rest = listed(x).strip_prefix(below.trim_end_matches('.'));
            let its = if is_above {
                let mut ends = name.match_indices('/').map(|(n, _)| &name[..n]);
                ends.find(|p| shortened(p) == listed(x)).map(str::to_string)
            } else {
                rest.filter(|_| is_in).map(|r| format!("{name}/{r}"))
            };
            if let Some(its) = its.filter(|its| its != listed(x) && !found.contains_key(&j)) {
                found.insert(j, its);
                todo.push(j);
            }
        }
    }
    (found, unclear)
}

/// A live dump of FreeBSD 14 or later from before `freebsd::real_spec` gives
/// no device for a mount or an fstab line by a disk's other name
/// (/dev/nvd0p2): / was on none, and the plan refused the dump.  It is
/// nda0p2: the kernel gives that name to the disk of that number alone.
/// Only where the dump itself shows that this kernel had such a name
/// mounted, with nda0p2 on its disks and no nvd0p2: a dump made from the
/// rescue stick (another system's numbers) gives every mount its device, so
/// a line it gives none has none.
fn lines_by_a_disks_other_name(v: &mut Value) {
    if crate::other::Family::of_layout(v) != Some(crate::other::Family::FreeBsd) {
        return;
    }
    let own = |v: &Value, e: &Value, name: &str, dev: &str| {
        let spec = s(e, name).filter(|_| e.get(dev).is_some_and(Value::is_null))?;
        let given = spec.strip_prefix("/dev/")?;
        let given = given.strip_suffix(".eli").unwrap_or(given);
        crate::other::freebsd::own_name(given)
            .filter(|own| device_in(v, own).is_some() && device_in(v, given).is_none())
    };
    let mut mounts = v.arr_at(&["storage", "mounts"]).iter();
    if !mounts.any(|m| own(v, m, "source", "device").is_some()) {
        return;
    }
    for (list, name, dev) in [("mounts", "source", "device"), ("fstab", "spec", "resolves_to")] {
        let lines = v.arr_at(&["storage", list]).iter();
        let found: Vec<_> = lines.map(|e| own(v, e, name, dev)).collect();
        let lines = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
        for (e, own) in lines.into_iter().flatten().zip(found) {
            if let Some(own) = own {
                e.put(dev, own);
            }
        }
    }
}

/// Gives the subvolumes that an older dump lists by names `shortened` those of the
/// mounts, which mount asks for.
fn names_of_the_mounts(v: &mut Value) {
    let all = v.arr_at(&["storage", "btrfs"]).iter();
    let all: Vec<_> = all.map(|fs| names_shortened(v, fs).0).collect();
    let its = v
        .at_mut(&["storage", "btrfs"])
        .and_then(Value::as_array_mut);
    for (fs, names) in its.into_iter().flatten().zip(all) {
        for (i, name) in names {
            let mut id = None;
            if let Some(x) = fs.at_mut(&["subvolumes", &i.to_string()]) {
                let was = x.get_str("path").unwrap_or_default();
                let top = &was[..was.len() - listed(x).len()];
                x.put("path", format!("{top}{name}"));
                id = x.get_u64("id");
            }
            let default = fs.get_mut("default_subvolume");
            if let Some(d) = default.filter(|d| id.is_some() && d.get_u64("id") == id) {
                d.put("path", name);
            }
        }
    }
}

/// The subvolumes of the btrfs FS that were mounted and that load mounts by their
/// names: the root's, and those of a line of dump V's fstab.
fn names_to_mount(v: &Value, fs: &Value) -> BTreeSet<String> {
    let devs = fs.arr_at(&["devices"]);
    let at =
        |x: &Value, k: &str| crate::covered::trim(x.get_str(k).unwrap_or_default()).to_string();
    let is_mounted = |e: &&Value| {
        let target = at(e, "target");
        let is_its = |l: &Value| {
            let is_there = l.get("resolves_to").is_some_and(|d| devs.contains(d));
            crate::covered::names(v, l, e) || is_there && at(l, "file") == target
        };
        e.get("device").is_some_and(|d| devs.contains(d))
            && (target == "/" || v.arr_at(&["storage", "fstab"]).iter().any(is_its))
    };
    let all = v.arr_at(&["storage", "mounts"]).iter();
    all.filter(is_mounted)
        .filter_map(crate::covered::subvol)
        .collect()
}

/// Why load can't make a subvolume of dump V that it is to mount by its name.  (One
/// that was mounted by hand alone isn't mounted for the restore, which says so.)
pub(crate) fn name_problems(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for fs in v.arr_at(&["storage", "btrfs"]) {
        let uuid = fs.get_str("uuid").unwrap_or_default();
        let odd = names_to_mount(v, fs);
        out.extend(odd.iter().filter(|sv| sv.contains('\n')).map(|sv| format!(
            "btrfs {uuid}: its subvolume {sv:?} has a newline in its name: load can't restore it; rename it on the source, then dump and back up again"
        )));
        let unclear = names_shortened(v, fs).1;
        out.extend(unclear.iter().filter(|sv| odd.contains(*sv)).map(|sv| format!(
            "btrfs {uuid}: the dump, one of an older bko-holt, has the white space in the names of its subvolumes shortened, and doesn't tell which of them is {sv:?}, which was mounted: load can't make it by its name; dump and back up again"
        )));
    }
    out
}

/// A default subvolume the dump couldn't read: the one mounted on the
/// source where fstab names none, else the one mounted at / (the user,
/// 2026-12-22).  Left null when that isn't in the dump's list.
fn unread_default_subvolumes(v: &mut Value) {
    let strip = |p: &str| {
        p.trim_start_matches("<FS_TREE>/")
            .trim_matches('/')
            .to_string()
    };
    let known: Vec<Option<Value>> = v
        .at(&["storage", "btrfs"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|fs| {
            if !default_unread(fs) {
                return None;
            }
            let arr = |k: &str| fs.get(k).and_then(Value::as_array).into_iter().flatten();
            let path = mounts_of_the_default(v, fs)
                .into_iter()
                .chain(["/".to_string()])
                .find_map(|t| {
                    arr("mounted_subvolumes")
                        .find(|m| s(m, "target").as_deref() == Some(t.as_str()))
                        .and_then(|m| s(m, "subvol"))
                        .map(|sv| crate::covered::subvol_at(v, &t, &sv))
                })?;
            let id = if path.is_empty() {
                5
            } else {
                arr("subvolumes")
                    .find(|x| s(x, "path").is_some_and(|p| strip(&p) == path))?
                    .get("id")?
                    .as_u64()?
            };
            Some(
                crate::json::Obj::new()
                    .set("id", id)
                    .set("path", path)
                    .set(ASSUMED, true)
                    .build(),
            )
        })
        .collect();
    for (fs, d) in v
        .at_mut(&["storage", "btrfs"])
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .zip(known)
    {
        if let Some(d) = d {
            fs.put("default_subvolume", d);
        }
    }
}

/// What a transactional-update system's boot.transactional says of slots the
/// dump couldn't read: its booted and default slot are read-only, as
/// transactional-update keeps every slot, and the default is the booted one
/// where load took that (`unread_default_subvolumes`).
fn unread_slots(v: &mut Value) {
    let at = |k: &str| v.at(&["boot", "transactional", k]).cloned();
    let (Some(uuid), Some(booted), default) = (at("filesystem"), at("booted"), at("default"))
    else {
        return;
    };
    let slots: Vec<String> = [Some(&booted), default.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|x| s(x, "path"))
        .collect();
    let mut taken = false;
    for fs in v
        .at_mut(&["storage", "btrfs"])
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter(|fs| fs.get("uuid") == Some(&uuid))
    {
        taken |= fs.at(&["default_subvolume", ASSUMED]).is_some()
            && fs.at(&["default_subvolume", "id"]) == booted.get("id");
        for x in fs
            .get_mut("subvolumes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let slot = s(x, "path")
                .is_some_and(|p| slots.iter().any(|q| q == p.trim_start_matches("<FS_TREE>/")));
            if slot && x.get("readonly") == Some(&Value::Null) {
                x.put("readonly", true);
                x.put(ASSUMED, true);
            }
        }
    }
    if taken {
        if let Some(t) = v.at_mut(&["boot", "transactional"]) {
            t.put("default", booted);
        }
    }
}

/// An older dump whose `btrfs subvolume list -r` failed says every
/// subvolume is writable, beside its own `ro` property that says it isn't.
/// One that is read-only says the list answered: it's right then.
fn read_only_by_property(v: &mut Value) {
    for subs in v
        .at_mut(&["storage", "btrfs"])
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|fs| fs.get_mut("subvolumes").and_then(Value::as_array_mut))
    {
        if subs
            .iter()
            .any(|x| x.get("readonly") == Some(&Value::Bool(true)))
        {
            continue;
        }
        for x in subs {
            if x.at(&["properties", "ro"]).and_then(Value::as_str) == Some("true") {
                x.put("readonly", true);
            }
        }
    }
}

impl Layout {
    /// Checks the document is a dump `load` can read, and reads its disks.
    pub fn from_json(mut v: Value) -> Result<Self, String> {
        let format = v.get("format").and_then(Value::as_str).unwrap_or("");
        if format == "backotter-system" {
            // A stick's system.json: the dump is inside it (open question 8).
            return Err("a backotter-system document (a stick's system.json), not a bko-holt dump: `bko-holt stick --copy INSTALL_ID OUT --json` writes the layout it carries to OUT, which load takes".into());
        }
        if !FORMATS.contains(&format) {
            return Err(format!(
                "not a bko-holt dump (format {format:?}, want {:?})",
                FORMATS[0]
            ));
        }
        match v.get("schema").and_then(Value::as_u64) {
            Some(s) if DUMP_SCHEMAS.contains(&s) => {}
            other => {
                return Err(format!(
                    "schema {other:?} isn't one this bko-holt knows (it reads {})",
                    schemas_read()
                ));
            }
        }
        let id = v.at(&["os", "id"]).and_then(Value::as_str).unwrap_or("");
        let ver = v
            .at(&["os", "version_id"])
            .and_then(Value::as_str)
            .unwrap_or("");
        // Slackware -current by its codename (osrel::check_supported).
        let codename = v.at(&["os", "version_codename"]).and_then(Value::as_str);
        // Debian 14 forky while testing by its codename too, sid in forky's
        // cycle with it (osrel::debian_forky).
        if !crate::osrel::supported(id, ver)
            && !crate::osrel::slackware_current(id, ver, codename)
            && !crate::osrel::debian_forky(id, ver, codename)
        {
            let what = if ver.is_empty() { id.to_string() } else { format!("{id} {ver}") };
            return Err(format!(
                "the source system is {what}; bko-holt load supports only {}",
                crate::osrel::supported_names()
            ));
        }
        // Peppermint OS: its Devuan edition only (osrel::peppermint_codename_ok).
        if !crate::osrel::peppermint_codename_ok(id, codename) {
            return Err(format!(
                "the source system is Peppermint OS with VERSION_CODENAME={}; bko-holt load supports only its Devuan edition (VERSION_CODENAME=excalibur)",
                codename.unwrap_or("")
            ));
        }
        // -current on x86_64 only (osrel::check_slackware_current_machine);
        // a dump with no os.machine is from before A3, so x86_64.
        let machine = v
            .at(&["os", "machine"])
            .and_then(Value::as_str)
            .unwrap_or("x86_64");
        if crate::osrel::slackware_current(id, ver, codename) && machine != "x86_64" {
            return Err(format!(
                "the source system is Slackware -current on {machine}; bko-holt load supports -current on x86_64 (Slackware64-current) only"
            ));
        }
        // OpenMandriva: its row takes the ID, ROME only (osrel::check_supported).
        if crate::osrel::openmandriva_not_rome(id, codename) {
            return Err(format!(
                "the source system is OpenMandriva Lx {ver} (VERSION_CODENAME={}); bko-holt load supports OpenMandriva Lx ROME (VERSION_CODENAME=rome) only",
                codename.unwrap_or("")
            ));
        }
        if v.get("privileged").and_then(Value::as_bool) == Some(false) {
            return Err("the dump wasn't made as root, so it has udev's view of the disks only; dump again as root".into());
        }
        if let Some(e) = impossible_numbers(&v) {
            return Err(e);
        }
        crate::wholedisk::fat_layout(&mut v);
        super::seeds::without_label(&mut v);
        let disks = read_disks(&v)?;
        pv_on_md_member(&mut v);
        btrfs_load_makes(&mut v);
        mbr_efi_entry_devices(&mut v, &disks);
        lines_by_a_disks_other_name(&mut v);
        dracut_for_an_empty_list(&mut v);
        read_only_by_property(&mut v);
        names_of_the_mounts(&mut v);
        unread_default_subvolumes(&mut v);
        unread_slots(&mut v);
        crate::covered::put_back(&mut v);
        Ok(Self { v, disks })
    }

    pub fn disk(&self, name: &str) -> Option<&Disk> {
        self.disks.iter().find(|d| d.name == name)
    }

    pub fn arr(&self, path: &[&str]) -> &[Value] {
        self.v
            .at(path)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    pub fn str_at(&self, path: &[&str]) -> Option<&str> {
        self.v.at(path).and_then(Value::as_str)
    }

    pub fn uefi(&self) -> bool {
        self.str_at(&["boot", "loader", "firmware"]) == Some("uefi")
            || self.str_at(&["firmware", "mode"]) == Some("uefi")
    }

    /// The firmware the source boots with, as people name it: what its disks
    /// boot with ("BIOS or UEFI") where the dump says (`dump --disk`'s
    /// `firmware.boots`), else the one it was booted with.
    pub fn boots(&self) -> String {
        let b: Vec<String> = self
            .arr(&["firmware", "boots"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_uppercase)
            .collect();
        if b.is_empty() {
            String::from(if self.uefi() { "UEFI" } else { "BIOS" })
        } else {
            b.join(" or ")
        }
    }

    pub fn hostname(&self) -> &str {
        self.str_at(&["host", "hostname"]).unwrap_or("?")
    }

    /// The source system as people name it: os-release's `PRETTY_NAME`, else
    /// its ID and `VERSION_ID`; a product built on it (os.product, Proxmox
    /// VE's) first.
    pub fn os_name(&self) -> String {
        let base = match self.str_at(&["os", "pretty_name"]).map(str::trim) {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => {
                let id = self.str_at(&["os", "id"]).unwrap_or("?");
                match self.str_at(&["os", "version_id"]) {
                    Some(v) if !v.is_empty() => format!("{id} {v}"),
                    _ => id.to_string(),
                }
            }
        };
        match self.str_at(&["os", "product"]) {
            Some(p) if !p.is_empty() => format!("{p} ({base})"),
            _ => base,
        }
    }

    /// Every block device's entry by its kernel name on the source
    /// (`device_in`).
    pub fn device(&self, name: &str) -> Option<&Value> {
        device_in(&self.v, name)
    }

    /// The content (filesystem, container, member signature) of a source device.
    pub fn content(&self, name: &str) -> Option<&Value> {
        self.device(name)
            .and_then(|d| d.get("content"))
            .filter(|c| !c.is_null())
    }

    /// The source devices a device-mapper or md device sits on.
    pub fn slaves(&self, name: &str) -> Vec<String> {
        let Some(d) = self.device(name) else {
            return vec![];
        };
        if let Some(m) = d.at(&["md", "members"]).and_then(Value::as_array) {
            return m
                .iter()
                .filter_map(|x| x.get("device").and_then(Value::as_str).map(str::to_string))
                .collect();
        }
        d.get("slaves")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    /// The crypttab line for a LUKS container, found by the name it was
    /// opened under (as device-mapper writes it, or as crypttab does) or by
    /// its UUID; else OpenRC's dmcrypt entry for it
    /// (`storage.dmcrypt`, gentoo-finish.md GF6a), which the dump writes
    /// in crypttab's shape: its key file is restored and given a keyslot
    /// as crypttab's is; else ugrd's container for it
    /// (`boot.initramfs.ugrd.cryptsetup`, GF7), likewise.
    pub fn crypttab_entry(&self, dm_name: &str, luks_uuid: Option<&str>) -> Option<&Value> {
        crypttab_line(self.arr(&["storage", "crypttab"]), dm_name, luks_uuid)
            .or_else(|| crypttab_line(self.arr(&["storage", "dmcrypt", "entries"]), dm_name, luks_uuid))
            .or_else(|| crypttab_line(self.arr(&["boot", "initramfs", "ugrd", "cryptsetup"]), dm_name, luks_uuid))
    }

    /// `crypttab_entry`'s, where it is one of OpenRC's dmcrypt.
    pub(crate) fn dmcrypt_entry(&self, dm_name: &str, luks_uuid: Option<&str>) -> Option<&Value> {
        self.crypttab_entry(dm_name, luks_uuid).filter(|e| self.is_dmcrypt(e))
    }

    /// Whether E, a `crypttab_entry`, is one of `storage.dmcrypt`'s.
    fn is_dmcrypt(&self, e: &Value) -> bool {
        self.arr(&["storage", "dmcrypt", "entries"]).iter().any(|d| std::ptr::eq(d, e))
    }

    /// A plain dm-crypt device that crypttab makes afresh at every boot,
    /// with a random key (/dev/urandom or /dev/random) and the `swap` or
    /// `tmp` option (Ubuntu's encrypted swap, `dm_crypt-0 PARTUUID=...
    /// /dev/urandom ...,plain,swap`): (its open name, the key, the option).
    /// Nothing on it outlives a boot, so load makes nothing on it and
    /// leaves it to the restored crypttab.  A plain one with a real key
    /// isn't this, and stays a Problem.  OpenRC's dmcrypt `swap=` with no
    /// `key=` is this too: dmcrypt opens it with its `options=`, by
    /// default `-c aes -h sha1 -d /dev/urandom` (sys-fs/cryptsetup's
    /// dmcrypt.rc, the stock conf.d's own swap example), so the key is
    /// those options' `-d`/`--key-file`.  The last is what makes it:
    /// `crypttab` or `/etc/conf.d/dmcrypt`.
    pub fn random_key_crypt(&self, name: &str) -> Option<(String, String, String, &'static str)> {
        let dm = self
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(name))?;
        if dm.at(&["dm", "target"]).and_then(Value::as_str) != Some("crypt")
            || dm.at(&["dm", "crypt_type"]).and_then(Value::as_str) != Some("PLAIN")
        {
            return None;
        }
        let dm_name = dm
            .at(&["dm", "dm_name"])
            .and_then(Value::as_str)
            .unwrap_or(name);
        let e = self.crypttab_entry(dm_name, None)?;
        let by = if self.is_dmcrypt(e) {
            "/etc/conf.d/dmcrypt"
        } else {
            "crypttab"
        };
        let key = s(e, "key_file")
            .or_else(|| (by != "crypttab").then(|| dmcrypt_swap_key(e)).flatten())
            .filter(|k| matches!(k.as_str(), "/dev/urandom" | "/dev/random"))?;
        let opt = crypttab_options(e)
            .into_iter()
            .find(|o| *o == "swap" || *o == "tmp" || o.starts_with("tmp="))?;
        Some((
            s(e, "name").unwrap_or_else(|| dm_name.to_string()),
            key,
            opt.to_string(),
            by,
        ))
    }

    /// What the restored system needs the partition DEV of an md array for,
    /// which load doesn't make: it refuses the layout then (`md_partitions`),
    /// and the dump says so (load/unrecognised.rs `md_warnings`).
    pub(crate) fn md_partition_use(&self, dev: &str) -> Option<MdUse> {
        let on = |v: &Value, k: &str| s(v, k).as_deref() == Some(dev);
        let crypttab = self.arr(&["storage", "crypttab"]).iter().any(|e| {
            // Swap or /tmp crypttab makes afresh at each boot.
            on(e, "resolves_to") && !crypttab_options(e).iter().any(|o| matches!(*o, "swap" | "tmp"))
        });
        let under = self.arr(&["storage", "dm_devices"]).iter().any(|d| {
            d.get("slaves")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(dev)))
                && s(d, "name").is_none_or(|n| self.random_key_crypt(&n).is_none())
        }) || self.arr(&["storage", "md_arrays"]).iter().any(|a| {
            a.at(&["md", "members"])
                .and_then(Value::as_array)
                .is_some_and(|m| m.iter().any(|x| on(x, "device")))
        }) || self
            .arr(&["storage", "lvm", "volume_groups"])
            .iter()
            .filter_map(|g| g.get("physical_volumes").and_then(Value::as_array))
            .flatten()
            .any(|p| on(p, "device"));
        if crypttab || under {
            return Some(MdUse::Stack);
        }
        // An fstab line the restored system's boot waits for (not swap; no
        // nofail, noauto or automount).
        self.arr(&["storage", "fstab"])
            .iter()
            .any(|e| {
                on(e, "resolves_to")
                    && s(e, "type").as_deref() != Some("swap")
                    && !s(e, "options")
                        .unwrap_or_default()
                        .split(',')
                        .any(|o| matches!(o, "nofail" | "noauto" | "x-systemd.automount"))
            })
            .then_some(MdUse::Fstab)
    }

    /// The dump's record of the key file mkinitcpio's encrypt hook opens
    /// its `cryptdevice=` container with by itself
    /// (`boot.initramfs.encrypt_key`: FILES's /crypto_keyfile.bin, or
    /// `cryptkey=rootfs:PATH`'s): (the file, whether it was there at the
    /// dump, each `cryptdevice=` value the boot entries give, false).
    /// Which container that is, is the builder's to say
    /// (`encrypt_hook_key`).  With dracut, its `install_items`' key file
    /// for the `rd.luks.uuid=` containers (`boot.initramfs.dracut_key`,
    /// `MocaccinoOS`'s Calamares): each UUID as a `cryptdevice=` device
    /// (`UUID=U`), and true.
    pub fn encrypt_hook_key(&self) -> Option<(String, bool, Vec<String>, bool)> {
        let (field, list, dracut) = match self.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitcpio") => ("encrypt_key", "cryptdevice", false),
            Some("dracut") => ("dracut_key", "luks_uuid", true),
            _ => return None,
        };
        let k = self.v.at(&["boot", "initramfs", field])?;
        let file = s(k, "file")?;
        let present = k.get("present").and_then(Value::as_bool).unwrap_or(false);
        let devices = k
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|d| if dracut { format!("UUID={d}") } else { d.to_string() })
            .collect();
        Some((file, present, devices, dracut))
    }

    /// Whether dracut's `install_items` key file opened the container
    /// whose LUKS UUID is UUID when the dump tried it
    /// (`boot.initramfs.dracut_key.opens`, cryptsetup's read-only test,
    /// `crate::lukskeys::test_key`): None where it wasn't tried (a dump
    /// older than the field, one made without root or cryptsetup, or a
    /// container whose device the dump didn't find); Some(None) where it
    /// was and the answer isn't known (null: the dump's warnings say why,
    /// or a value that isn't true or false).
    pub fn dracut_key_opens(&self, uuid: &str) -> Option<Option<bool>> {
        match self.v.at(&["boot", "initramfs", "dracut_key", "opens"])? {
            Value::Obj(o) => o
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(uuid))
                .map(|(_, v)| v.as_bool()),
            _ => None,
        }
    }
}

/// The first of `entries` (crypttab's lines in the dump's shape) for the
/// LUKS container opened as `dm_name`, or whose LUKS UUID is `luks_uuid`:
/// the line's name is `dm_name`, or its device is `UUID=` that UUID as
/// written (case aside).
/// `Layout::crypttab_entry`'s one rule, and the dump's for
/// `boot.initramfs.dracut_key.opens` (`crate::keyboard::dracut_key`): a
/// container load finds a crypttab key for is the one the dump leaves out
/// there, so the two never disagree on which line is the container's.
pub(crate) fn crypttab_line<'a>(entries: &'a [Value], dm_name: &str, luks_uuid: Option<&str>) -> Option<&'a Value> {
    entries.iter().find(|e| {
        e.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n == dm_name || crate::sys::dm_escaped(n) == dm_name)
            || luks_uuid.is_some_and(|u| {
                e.get("device")
                    .and_then(Value::as_str)
                    .is_some_and(|d| d.eq_ignore_ascii_case(&format!("UUID={u}")))
            })
    })
}

/// Whether the crypttab line E gives its container a key: its key field
/// neither `none`, `-` nor empty (a key file, or keyscript's key name), as
/// load's key steps read it (`crate::load::commands`' `tab_key`).
pub(crate) fn crypttab_gives_key(e: &Value) -> bool {
    s(e, "key_file").is_some_and(|k| !matches!(k.as_str(), "none" | "-" | ""))
}

/// The options of the crypttab line E: a list, as the dump writes them, or,
/// edited by hand, as the line has them.
pub(crate) fn crypttab_options(e: &Value) -> Vec<&str> {
    let options: Vec<&str> = match e.get("options") {
        Some(Value::Arr(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::Str(o)) => o.split(',').collect(),
        _ => Vec::new(),
    };
    options.into_iter().map(str::trim).collect()
}

/// What `--pools` makes of a layout (`Layout::only_pools`).
pub struct OnlyPools {
    /// The layout without the pools left out and the disks they're on.
    pub layout: Layout,
    pub notes: Vec<String>,
    pub problems: Vec<String>,
    /// The source disks left out.
    pub disks: Vec<String>,
    /// The left-out pools' GUIDs (lower case): a target holding one is
    /// one of their disks here.
    pub guids: Vec<(String, String)>,
}

/// What `--leave-out-disk` makes of a layout (`Layout::leave_out_disks`).
pub struct LeftOut {
    /// The layout without the disks left out.
    pub layout: Layout,
    pub notes: Vec<String>,
    pub problems: Vec<String>,
    /// The disks left out, as the dump has them.
    pub disks: Vec<Disk>,
    /// What keeps a disk from being left out though nothing on it is in use on a
    /// kept disk too: a ZFS pool's device that the dump lacks, or an old part of
    /// a pool, there or on a kept disk; within a sentence (`cant_leave_out`).
    pub why: Vec<String>,
}

impl Layout {
    /// Whether DEV is on one of DISKS: a disk of them, a partition of one
    /// (its BSD disklabel's too), or what sits on one (md, device-mapper: its
    /// slaves, and those of the one that it is a partition of).
    pub(crate) fn on_disks(&self, dev: &str, disks: &[String], depth: usize) -> bool {
        let mut label = disks
            .iter()
            .filter_map(|d| self.device(d))
            .flat_map(|d| d.arr_at(&["label_partitions"]));
        if disks.iter().any(|d| d == dev)
            || self
                .disks
                .iter()
                .filter(|d| disks.contains(&d.name))
                .any(|d| d.parts.iter().any(|p| p.name == dev))
            || label.any(|p| p.get_str("name") == Some(dev))
        {
            return true;
        }
        depth < 8
            && self
                .slaves(dev)
                .iter()
                .chain(&super::unbacked::array_of_partition(self, dev))
                .any(|s| self.on_disks(s, disks, depth + 1))
    }

    /// DISK and the disks that can only be left out with it: something is on
    /// both that `drop_disks` or `drop_pools` can't do half of.
    pub(crate) fn tied_disks(&self, disk: &str) -> Vec<String> {
        self.tied(&[disk.to_string()])
    }

    /// `tied_disks` of several, which come first.
    pub(crate) fn tied(&self, disks: &[String]) -> Vec<String> {
        use super::commands::{aux_label, pool_devices};
        let mut spans: Vec<Vec<String>> = Vec::new();
        for (list, devs) in [
            (&["storage", "md_arrays"][..], &["md", "members"][..]),
            (&["storage", "lvm", "volume_groups"], &["physical_volumes"]),
            (&["storage", "dm_devices"], &["slaves"]),
            (&["storage", "btrfs"], &["devices"]),
        ] {
            spans.extend(self.arr(list).iter().map(|x| {
                let devs = x.arr_at(devs).iter();
                devs.filter_map(|d| d.as_str().or(d.get_str("device")))
                    .map(str::to_string)
                    .collect()
            }));
        }
        let pools = self.arr(&["storage", "zfs", "tools", "imported_pools"]);
        spans.extend(pools.iter().map(|p| pool_devices(self, p).0));
        // (One record has the spares and caches of every pool.)
        let labels = self.arr(&["storage", "zfs", "pools_from_labels"]).iter();
        spans.extend(labels.filter(|l| !aux_label(l)).map(|l| {
            let on = l.arr_at(&["member_devices"]).iter();
            on.filter_map(Value::as_str).map(str::to_string).collect()
        }));
        let on = |devs: &[String], disks: &[String]| devs.iter().any(|d| self.on_disks(d, disks, 0));
        let mut out = disks.to_vec();
        loop {
            let more = self.disks.iter().map(|d| &d.name).find(|n| {
                let it = std::slice::from_ref(*n);
                !out.contains(n) && spans.iter().any(|x| on(x, &out) && on(x, it))
            });
            match more {
                Some(n) => out.push(n.clone()),
                None => return out,
            }
        }
    }

    /// Takes `OUT_DISKS` out of V (this layout's JSON), with the md arrays,
    /// volume groups, device-mapper devices and btrfs filesystems on them;
    /// one that is on a kept disk too is a problem of FLAG's
    /// (`tied_disks` goes by the same four, and by `drop_pools`' pools).
    fn drop_disks(
        &self,
        v: &mut Value,
        out_disks: &[String],
        flag: &str,
        problems: &mut Vec<String>,
    ) {
        let kept_disks: Vec<String> = self
            .disks
            .iter()
            .map(|d| d.name.clone())
            .filter(|n| !out_disks.contains(n))
            .collect();
        let mut check_split = |what: &str, name: &str, devs: &[String]| -> bool {
            let has_out = devs.iter().any(|d| self.on_disks(d, out_disks, 0));
            if has_out && devs.iter().any(|d| self.on_disks(d, &kept_disks, 0)) {
                problems.push(format!("{flag}: {what} {name} spans kept and left-out disks; bko-holt load can't do half of it"));
            }
            has_out
        };
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "md_arrays"]) {
            a.retain(|m| {
                let mems: Vec<String> = m
                    .at(&["md", "members"])
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| s(x, "device"))
                    .collect();
                !check_split("md array", &s(m, "name").unwrap_or_default(), &mems)
            });
        }
        let mut out_vgs: Vec<String> = Vec::new();
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "lvm", "volume_groups"]) {
            a.retain(|vg| {
                let pvs: Vec<String> = vg
                    .get("physical_volumes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| s(p, "device"))
                    .collect();
                let vn = s(vg, "name").unwrap_or_default();
                let drop_vg = check_split("volume group", &vn, &pvs);
                if drop_vg {
                    out_vgs.push(vn);
                }
                !drop_vg
            });
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "dm_devices"]) {
            a.retain(|d| {
                let in_out_vg = d
                    .at(&["dm", "vg"])
                    .and_then(Value::as_str)
                    .is_some_and(|g| out_vgs.iter().any(|x| x == g));
                let sl: Vec<String> = d
                    .get("slaves")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                !in_out_vg
                    && !check_split(
                        "device-mapper device",
                        &s(d, "name").unwrap_or_default(),
                        &sl,
                    )
            });
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "btrfs"]) {
            a.retain(|fs| {
                let devs: Vec<String> = fs
                    .get("devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                !check_split(
                    "btrfs filesystem",
                    &s(fs, "uuid").unwrap_or_default(),
                    &devs,
                )
            });
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "xfs_external_logs"]) {
            a.retain(|l| !s(l, "log_device").is_some_and(|ld| self.on_disks(&ld, out_disks, 0)));
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "disks"]) {
            a.retain(|d| !s(d, "name").is_some_and(|n| out_disks.contains(&n)));
        }
    }

    /// Where the datasets of the ZFS pool NAME were mounted.
    pub(crate) fn pool_mounts(&self, name: &str) -> Vec<String> {
        let mounts = self.arr(&["storage", "mounts"]).iter();
        mounts
            .filter(|m| s(m, "fstype").as_deref() == Some("zfs"))
            .filter(|m| s(m, "source").is_some_and(|x| x.split('/').next() == Some(name)))
            .filter_map(|m| s(m, "target"))
            .collect()
    }

    /// Takes the ZFS pools on the disks OUT out of V (this layout's JSON),
    /// imported or known by their labels alone, and adds their volumes (zdN)
    /// to OUT, for `drop_disks`.  Only where the backup is the system's own
    /// tree, and so has no pool's files: NOTES say that they aren't in it.  A
    /// pool with a device elsewhere too is a problem, and stays; so is an
    /// imported one with a device that the dump lacks, as that may be a kept
    /// disk's under another name, a kept pool's old part, which has the GUID
    /// that load gives the new one, and one whose old part is on a kept disk.
    /// WHY has the last three.
    fn drop_pools(
        &self,
        v: &mut Value,
        out: &mut Vec<String>,
        notes: &mut Vec<String>,
        problems: &mut Vec<String>,
        why: &mut Vec<String>,
    ) {
        use super::commands::{LabelPool, label_pool, pool_devices, zvols_of};
        let split = |name: &str, kept: &[String]| {
            format!("--leave-out-disk: the ZFS pool {name} is on kept and left-out disks (it is on {} too); bko-holt load can't do half of it", kept.join(", "))
        };
        let mut note = |name: &str, on: &[String], at: &[String]| {
            let at = if at.is_empty() {
                String::new()
            } else {
                format!(", mounted at {}", at.join(", "))
            };
            notes.push(format!("--leave-out-disk: the ZFS pool {name} (on {}{at}) isn't made either, and stays as it is there; its files aren't in the backup", on.join(", ")));
        };
        let is_out = |d: &String, out: &[String]| self.on_disks(d, out, 0);
        let pool_part = |ds: &str| ds.split('/').next().unwrap_or(ds).to_string();
        let imported = self.arr(&["storage", "zfs", "tools", "imported_pools"]);
        let mut pools: Vec<_> = imported
            .iter()
            .map(|p| (p, pool_devices(self, p)))
            .collect();
        let mut gone: Vec<Value> = Vec::new();
        let mut halved: Vec<String> = Vec::new();
        // (Again for each pool found: one may be on a volume of another.)
        while let Some(i) = pools
            .iter()
            .position(|(_, (on, _))| on.iter().any(|d| is_out(d, out)))
        {
            let (p, (on, unknown)) = pools.remove(i);
            let name = s(p, "name").unwrap_or_default();
            let mut kept = on.clone();
            kept.retain(|d| !is_out(d, out));
            if !kept.is_empty() || !unknown.is_empty() {
                if kept.is_empty() {
                    let what = format!("the ZFS pool {name} has a device that the dump doesn't have ({})", unknown.join(", "));
                    problems.push(format!("--leave-out-disk: {what}, so whether all of it is on left-out disks isn't known; bko-holt load leaves out only a whole pool"));
                    why.push(what);
                } else {
                    problems.push(split(&name, &[unknown, kept].concat()));
                }
                halved.push(name);
                continue;
            }
            note(&name, &on, &self.pool_mounts(&name));
            for (zvol, _) in zvols_of(self, &name) {
                let parts = self.device(&zvol).and_then(|d| d.get("partitions"));
                let parts = parts.and_then(Value::as_array).into_iter().flatten();
                out.extend(parts.filter_map(|p| s(p, "name")));
                out.push(zvol);
            }
            gone.push(p.clone());
        }
        let stay = imported.iter().filter(|p| !gone.contains(p));
        let stay: Vec<Value> = stay.cloned().collect();
        let left = |n: &str| gone.iter().any(|p| s(p, "name").as_deref() == Some(n));
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) {
            a.retain(|d| !s(d, "name").is_some_and(|n| left(&pool_part(&n))));
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "pools_from_labels"]) {
            a.retain_mut(|l| {
                let on = l.get("member_devices").and_then(Value::as_array);
                let on = on.into_iter().flatten().filter_map(Value::as_str);
                let (there, kept): (Vec<String>, Vec<String>) =
                    on.map(str::to_string).partition(|d| is_out(d, out));
                let name = s(l, "name").unwrap_or_default();
                match label_pool(l, &stay) {
                    LabelPool::Imported => {
                        // (One that the pool no longer had is a part of it too.)
                        let leaf = |d: &String| super::unbacked::is_leaf(self, d);
                        if there.iter().any(leaf) && !halved.contains(&name) {
                            let of = |p: &&Value| s(p, "name").as_deref() == Some(&name);
                            let on = stay.iter().find(of).map(|p| pool_devices(self, p));
                            let (on, unknown) = on.unwrap_or((kept, Vec::new()));
                            // (It may be the one that the dump lacks by its name.)
                            let part = if unknown.is_empty() { "an old part" } else { "a part" };
                            let what = format!("{} has {part} of the ZFS pool {name}, which is on {}", there.join(", "), [unknown, on].concat().join(", "));
                            problems.push(format!("--leave-out-disk: {what} and isn't left out; bko-holt load leaves out only a whole pool"));
                            why.push(what);
                        }
                        return true;
                    }
                    // One record has the spares and caches of every pool.
                    LabelPool::Aux => {
                        let some = there.is_empty() || !kept.is_empty();
                        l.put("member_devices", kept);
                        return some;
                    }
                    _ => {}
                }
                let of = label_pool(l, &gone);
                if there.is_empty() && !matches!(of, LabelPool::Imported) {
                    // (Another pool that has the name: `label_pool` takes it
                    // as beside that one still.)
                    if let LabelPool::Namesake(p) = of {
                        let p = p.clone();
                        l.put("left_out_namesake", p);
                    }
                    return true;
                }
                if !kept.is_empty() {
                    // (All that the pool itself is on goes, or it would stay.)
                    let is = |p: &&Value| matches!(label_pool(l, std::slice::from_ref(*p)), LabelPool::Imported);
                    let Some(p) = gone.iter().find(is) else {
                        problems.push(split(&name, &kept));
                        return true;
                    };
                    let kept = kept.join(", ");
                    let part = format!("has an old part of the ZFS pool {name}, which is on {}", pool_devices(self, p).0.join(", "));
                    problems.push(format!("--leave-out-disk: {kept} (not left out) {part}; bko-holt load leaves out only a whole pool"));
                    why.push(format!("{kept} {part} (if that old part isn't wanted, clear the labels on {kept} first, with `zpool labelclear -f`)"));
                    // (With its pool gone it would be said not to have been imported.)
                    return false;
                }
                if !matches!(of, LabelPool::Imported) {
                    note(&name, &there, &[]);
                }
                false
            });
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]) {
            *a = stay;
        }
    }

    /// The layout without the source disks NAMES (--leave-out-disk,
    /// docs/design/steamos.md): `SteamOS`'s only, whose backup is its eight
    /// partitions, and only a disk that holds none of those; likewise the
    /// other systems whose backup is their own tree (load/unbacked.rs), a
    /// disk that holds none of it (`holds_no_source`), a raw volume aside, or
    /// that a restore isn't to make all the same (`outside`); any other's, a disk
    /// whose table load can't make and the system doesn't need
    /// (load/unmakeable.rs).  A ZFS pool on them goes with them
    /// (`drop_pools`), if none of it is elsewhere.
    pub fn leave_out_disks(&self, names: &[String]) -> LeftOut {
        let mut v = self.v.clone();
        let mut notes = Vec::new();
        let mut problems = Vec::new();
        let mut left: Vec<Disk> = Vec::new();
        let st = super::steamos::of(&self.v);
        // The other systems whose backup is their own tree (load/unbacked.rs):
        // a disk none of the tree is on, likewise.
        let own = super::unbacked::own_tree(&self.v);
        // (Not a raw volume: its image stays in the backup, `images_stay`.)
        let tree_devs = super::unbacked::tree_devices(self);
        let outside = own.map(|_| super::unbacked::outside(self));
        let outside = outside.unwrap_or_default();
        for n in names {
            let Some(d) = self.disk(n) else {
                problems.push(format!("--leave-out-disk {n}: the layout has no disk {n}"));
                continue;
            };
            let mut then = String::from("; its files aren't in the backup, and lines of the restored fstab that mount it stay");
            match (st, own) {
                (Some(st), _) => {
                    let holds = super::steamos::roles_on(st, d);
                    if !holds.is_empty() {
                        problems.push(format!(
                            "--leave-out-disk {n}: it holds SteamOS's own {}",
                            holds.join(", ")
                        ));
                        continue;
                    }
                }
                (None, Some((os, _))) => {
                    if !super::unbacked::holds_no_source(self, &tree_devs, n)
                        && !outside.contains(n)
                    {
                        let on: Vec<String> = self
                            .arr(&["storage", "backup_sources"])
                            .iter()
                            .filter(|b| {
                                s(b, "device")
                                    .is_some_and(|x| self.on_disks(&x, std::slice::from_ref(n), 0))
                            })
                            .filter_map(|b| s(b, "path"))
                            .collect();
                        problems.push(format!(
                            "--leave-out-disk {n}: it holds {os}'s backup tree ({})",
                            on.join(", ")
                        ));
                        continue;
                    }
                    then = super::unbacked::images_stay(self, n) + &then;
                }
                (None, None) => match super::unmakeable::leave_out(self, n) {
                    Some(Ok(said)) => then = said,
                    Some(Err(need)) => {
                        problems.push(format!("--leave-out-disk {n}: {need}"));
                        continue;
                    }
                    None => {
                        problems.push(format!("--leave-out-disk {n}: only SteamOS's backup, which is its eight partitions, and the others that are the system's own tree (KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core, ZimaOS) leave a disk out, and any other's a disk whose partition table load can't make; {}",
                            if crate::other::Family::of_layout(&self.v)
                                == Some(crate::other::Family::DragonFly)
                            {
                                "take that disk off, then dump this system again"
                            } else {
                                "dump this system again with --only-disk naming the disks to restore"
                            }
                        ));
                        continue;
                    }
                },
            }
            notes.push(format!(
                "--leave-out-disk: source disk {} gets no target and isn't made{then}",
                d.describe()
            ));
            left.push(d.clone());
        }
        let mut out: Vec<String> = left.iter().map(|d| d.name.clone()).collect();
        let before = problems.len();
        let mut why = Vec::new();
        // DECISION(leave-out-pool-disk): a disk with a ZFS pool's label may be left out, if the whole pool is on left-out disks.
        // Alternative: leave out no such disk (the rule from 2026-12-03 on).  User, 2026-12-28.
        if st.is_some() || own.is_some() {
            self.drop_pools(&mut v, &mut out, &mut notes, &mut problems, &mut why);
        }
        self.drop_disks(&mut v, &out, "--leave-out-disk", &mut problems);
        if before == 0 && !problems.is_empty() {
            // (Of all that go together none ties another: this ends.)
            let all = self.tied(names);
            let more: Vec<&str> = all[names.len()..].iter().map(String::as_str).collect();
            if !more.is_empty() && self.leave_out_disks(&all).problems.is_empty() {
                let more = more.join(" --leave-out-disk ");
                for p in &mut problems {
                    *p += &format!("; give --leave-out-disk {more} too");
                }
            }
        }
        let layout = match Self::from_json(v) {
            Ok(l) => l,
            Err(e) => {
                problems.push(format!("--leave-out-disk: the layout without the disks it leaves out isn't one load can read back ({e})"));
                self.clone()
            }
        };
        LeftOut {
            layout,
            notes,
            problems,
            disks: left,
            why,
        }
    }

    /// The layout `--pools KEEP` plans (docs/design/truenas.md, decision
    /// 6): the ZFS pools not in KEEP are left untouched, with the disks
    /// that hold their vdevs.  Those disks aren't partitioned, the pools
    /// and datasets aren't made, and the files of their backup sources
    /// aren't restored (`storage.zfs.left_out_pools`, the restore's globs).
    /// A disk that holds a vdev of a kept pool too is a problem, as is a
    /// name in KEEP that isn't one of the layout's pools.
    pub fn only_pools(&self, keep: &[String]) -> OnlyPools {
        let mut v = self.v.clone();
        let mut notes = Vec::new();
        let mut problems = Vec::new();
        let mut names: Vec<String> = self
            .arr(&["storage", "zfs", "tools", "imported_pools"])
            .iter()
            .filter_map(|p| s(p, "name"))
            .collect();
        for p in self.arr(&["storage", "zfs", "pools_from_labels"]) {
            if let Some(n) = s(p, "name").filter(|n| !names.contains(n)) {
                names.push(n);
            }
        }
        for k in keep.iter().filter(|k| !names.contains(k)) {
            problems.push(format!(
                "--pools {k}: the layout has no ZFS pool {k} (it has {})",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        }
        let left: Vec<String> = names
            .iter()
            .filter(|n| !keep.contains(n))
            .cloned()
            .collect();
        let pool_of = |c: &Value| {
            (s(c, "type").as_deref() == Some("zfs_member"))
                .then(|| s(c, "pool_name").or_else(|| s(c, "label")))
                .flatten()
        };
        let mut out_disks: Vec<String> = Vec::new();
        let mut on: Vec<(String, Vec<String>)> =
            left.iter().map(|n| (n.clone(), Vec::new())).collect();
        // Inspect GELI inner content as well as direct partition content when
        // selecting disks for `--pools`, refuse stacked md/dm/LVM/btrfs/XFS
        // structures that span kept and excluded disks, and prune those
        // sitting on excluded disks only.
        for d in &self.disks {
            let geli_c = std::iter::once(d.name.as_str())
                .chain(d.parts.iter().map(|p| p.name.as_str()))
                .filter_map(|n| self.device(n)?.at(&["geli", "content"]));
            let pools: Vec<String> = std::iter::once(&d.content)
                .chain(d.parts.iter().map(|p| &p.content))
                .chain(geli_c)
                .filter_map(pool_of)
                .collect();
            let gone: Vec<&String> = pools.iter().filter(|p| left.contains(p)).collect();
            if gone.is_empty() {
                continue;
            }
            if let Some(k) = pools.iter().find(|p| !left.contains(p)) {
                problems.push(format!("--pools: {} holds a vdev of pool {k}, which is restored, and of pool {}, which --pools leaves untouched; bko-holt load can't do half a disk", d.name, gone[0]));
                continue;
            }
            out_disks.push(d.name.clone());
            for g in gone {
                if let Some((_, ds)) = on.iter_mut().find(|(n, _)| n == g) {
                    if !ds.contains(&d.name) {
                        ds.push(d.name.clone());
                    }
                }
            }
        }
        let pool_part = |ds: &str| ds.split('/').next().unwrap_or(ds).to_string();
        let mut left_json = Vec::new();
        let mut all_paths: Vec<String> = Vec::new();
        for (n, ds) in &on {
            let paths: Vec<String> = self
                .arr(&["storage", "backup_sources"])
                .iter()
                .filter(|b| {
                    s(b, "fstype").as_deref() == Some("zfs")
                        && s(b, "source").is_some_and(|x| pool_part(&x) == *n)
                })
                .filter_map(|b| s(b, "path"))
                .collect();
            let guid = self
                .arr(&["storage", "zfs", "pools_from_labels"])
                .iter()
                .find(|l| s(l, "name").as_deref() == Some(n.as_str()))
                .and_then(|l| l.get("pool_guid"))
                .and_then(|g| {
                    g.as_str()
                        .map(str::to_string)
                        .or_else(|| g.as_u64().map(|x| x.to_string()))
                });
            if ds.is_empty() {
                problems.push(format!("--pools: pool {n} is to be left untouched, but no disk of the layout holds a vdev of it (its label wasn't read, or it's inside GELI or LUKS), so bko-holt load can't tell which disks to leave alone"));
            }
            if guid.is_none() {
                problems.push(format!("--pools: pool {n} has no GUID in the dump (storage.zfs.pools_from_labels), so a target disk holding it couldn't be recognised and refused"));
            }
            let files = if paths.is_empty() {
                String::new()
            } else {
                format!("; its files under {} aren't restored", paths.join(", "))
            };
            notes.push(format!(
                "--pools: pool {n} on {} left untouched (not partitioned, made or restored){files}",
                if ds.is_empty() {
                    "no disk of the layout".to_string()
                } else {
                    ds.join(", ")
                }
            ));
            all_paths.extend(paths.iter().cloned());
            left_json.push(
                crate::json::Obj::new()
                    .set("name", n.as_str())
                    .set("guid", guid)
                    .set("disks", ds.clone())
                    .set("paths", paths)
                    .build(),
            );
        }
        // Whatever else those disks hold (an ext4 /srv beside the pool's
        // partition) isn't made either: its files aren't restored.
        let mut others: Vec<String> = Vec::new();
        for b in self.arr(&["storage", "backup_sources"]) {
            let (Some(path), Some(dev)) = (s(b, "path"), s(b, "device")) else {
                continue;
            };
            if !all_paths.contains(&path) && self.on_disks(&dev, &out_disks, 0) {
                others.push(format!("{path} ({dev})"));
                all_paths.push(path);
            }
        }
        if !others.is_empty() {
            notes.push(format!(
                "--pools: the left-out disks also hold {}, which aren't made or restored either",
                others.join(", ")
            ));
        }
        let guids: Vec<(String, String)> = left_json
            .iter()
            .filter_map(|p| Some((s(p, "name")?, s(p, "guid")?.to_ascii_lowercase())))
            .collect();
        self.drop_disks(&mut v, &out_disks, "--pools", &mut problems);
        for path in [
            &["storage", "zfs", "tools", "imported_pools"][..],
            &["storage", "zfs", "pools_from_labels"][..],
        ] {
            if let Some(Value::Arr(a)) = v.at_mut(path) {
                a.retain(|p| !s(p, "name").is_some_and(|n| left.contains(&n)));
            }
        }
        if let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) {
            a.retain(|d| !s(d, "name").is_some_and(|n| left.contains(&pool_part(&n))));
        }
        if let Some(Value::Obj(z)) = v.at_mut(&["storage", "zfs"]) {
            z.retain(|(k, _)| k != "left_out_pools" && k != "left_out_paths");
            z.push(("left_out_pools".into(), Value::Arr(left_json)));
            z.push((
                "left_out_paths".into(),
                Value::Arr(all_paths.into_iter().map(Value::from).collect()),
            ));
        }
        let layout = match Self::from_json(v) {
            Ok(l) => l,
            Err(e) => {
                problems.push(format!("--pools: the layout without the pools it leaves untouched isn't one load can read back ({e}), so --pools can't be honoured"));
                self.clone()
            }
        };
        OnlyPools {
            layout,
            notes,
            problems,
            disks: out_disks,
            guids,
        }
    }
}

#[cfg(test)]
pub mod sample {
    /// The same dump with the figures --fit-largest needs: the root
    /// filesystem's size on its partition, and how much of it is used.
    pub fn fittable() -> String {
        bios_mbr().replace("\"devid\": 1", "\"devid\": 1, \"total_bytes\": 14178844672").replace(
            "\"mounts\": []",
            "\"mounts\": [{\"target\": \"/\", \"source\": \"/dev/vda3\", \"device\": \"vda3\", \"fstype\": \"btrfs\", \"size_bytes\": 14178844672, \"used_bytes\": 2147483648}]",
        )
    }

    /// `bios_mbr` with vda3 an LVM physical volume (holt-json.md's open
    /// question 37): volume group vg0, / the ext4 on its linear LV root
    /// (3252 extents of 4 MiB, filling it), then swap (128), no extent
    /// free.  With LUKS, the PV is inside LUKS2 on vda3 (cryptroot).
    pub fn fittable_lvm(luks: bool) -> String {
        let t = bios_mbr();
        let a = t.find(r#""content": {"type": "btrfs""#).unwrap();
        let b = t[a..].find(r#""block_group_tree"]}"#).unwrap() + a + r#""block_group_tree"]}"#.len();
        let (pv_dev, vda3) = if luks {
            ("dm-2", r#""content": {"type": "crypto_LUKS", "usage": "crypto", "uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "version": "2", "segments": {"0": {"offset": "16777216", "size": "dynamic"}}}"#)
        } else {
            ("vda3", r#""content": {"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000001"}"#)
        };
        let mut t = format!("{}{vda3}{}", &t[..a], &t[b..]);
        let a = t.find(r#""btrfs": [{"uuid""#).unwrap();
        let b = t[a..].find(r#""qgroups": null}]"#).unwrap() + a + r#""qgroups": null}]"#.len();
        t = format!("{}\"btrfs\": []{}", &t[..a], &t[b..]);
        let root = 3252u64 * 4 * 1024 * 1024;
        let ext4 = format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": {}, "size_bytes": {root}, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 2000000, "features": ["has_journal", "extent", "64bit"]}}"#,
            root / 4096
        );
        let pv_size: u64 = if luks { 14_178_844_672 - 16_777_216 } else { 14_178_844_672 };
        let crypt = if luks {
            format!(
                r#"{{"name": "dm-2", "kind": "dm", "size_bytes": {pv_size}, "slaves": ["vda3"], "holders": ["dm-0", "dm-1"],
                   "content": {{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000001"}},
                   "dm": {{"dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot", "target": "crypt", "crypt_type": "LUKS2"}}}}, "#
            )
        } else {
            String::new()
        };
        let dm = format!(
            r#""dm_devices": [{crypt}
              {{"name": "dm-0", "kind": "dm", "size_bytes": {root}, "slaves": ["{pv_dev}"], "holders": [], "content": {ext4},
               "dm": {{"dm_name": "vg0-root", "mapper_path": "/dev/mapper/vg0-root", "target": "linear", "vg": "vg0", "lv": "root"}}}},
              {{"name": "dm-1", "kind": "dm", "size_bytes": 536870912, "slaves": ["{pv_dev}"], "holders": [],
               "content": {{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000009", "label": null, "page_size": 4096}},
               "dm": {{"dm_name": "vg0-swap", "mapper_path": "/dev/mapper/vg0-swap", "target": "linear", "vg": "vg0", "lv": "swap"}}}}]"#
        );
        let lv = |name: &str, n: u64, at: u64, id: u64| {
            format!(
                r#"{{"name": "{name}", "id": "bkoLVM-0000-0000-0000-0000-0000-00000{id}", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                    "segments": [{{"start_extent": 0, "extent_count": {n}, "type": "striped", "stripe_count": 1, "stripes": ["pv0", {at}]}}]}}"#,
                n * 4 * 1024 * 1024
            )
        };
        let vg = format!(
            r#""lvm": {{"volume_groups": [{{"name": "vg0", "id": "bkoLVM-0000-0000-0000-0000-0000-000002", "seqno": 4, "format": "lvm2",
                 "status": ["RESIZEABLE", "READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304, "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                 "physical_volumes": [{{"name": "pv0", "id": "bkoLVM-0000-0000-0000-0000-0000-000001", "device_hint": "/dev/{pv_dev}",
                   "dev_size_bytes": {pv_size}, "pe_start_bytes": 1048576, "pe_count": {}, "status": ["ALLOCATABLE"], "device": "{pv_dev}"}}],
                 "logical_volumes": [{}, {}]}}]}}"#,
            (pv_size - 1_048_576) / 4_194_304,
            lv("root", 3252, 0, 3),
            lv("swap", 128, 3252, 4)
        );
        let mut t = t
            .replace(r#""dm_devices": []"#, &dm)
            .replace(r#""lvm": {"volume_groups": []}"#, &vg)
            .replace(
                r#""mounts": []"#,
                &format!(r#""mounts": [{{"target": "/", "source": "/dev/mapper/vg0-root", "device": "dm-0", "fstype": "ext4", "size_bytes": {root}, "used_bytes": 2147483648}}]"#),
            )
            .replace(
                r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}"#,
                r#"{"spec": "/dev/mapper/vg0-root", "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "dm-0"}"#,
            );
        if luks {
            t = t.replace(
                r#""crypttab": null"#,
                r#""crypttab": [{"name": "cryptroot", "device": "UUID=a3a3a3a3-0000-4000-8000-000000000003", "key_file": "/etc/keys/root.key", "options": ["luks"], "resolves_to": "vda3"}]"#,
            );
        }
        t
    }

    /// `bios_mbr` with / in a LUKS2 container (cryptroot, its key file in
    /// crypttab): assemble opens it, and so does the open stage.
    pub fn luks_keyfile() -> String {
        bios_mbr()
            .replacen(
                r#""content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003""#,
                r#""content": {"type": "crypto_LUKS", "usage": "crypto", "uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "version": "2"}, "x": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003""#,
                1,
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [
                  {"name": "dm-1", "kind": "dm", "size_bytes": 14178844672, "slaves": ["vda3"], "holders": [],
                   "content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, "node_size": 16384, "sector_size": 4096, "checksum": "crc32c", "devid": 1, "features": [], "compat_ro_features": []},
                   "dm": {"dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot", "target": "crypt", "crypt_type": "LUKS2"}}]"#,
            )
            .replace(r#""devices": ["vda3"]"#, r#""devices": ["dm-1"]"#)
            .replace(r#""resolves_to": "vda3""#, r#""resolves_to": "dm-1""#)
            .replace(
                r#""crypttab": null"#,
                r#""crypttab": [{"name": "cryptroot", "device": "UUID=a3a3a3a3-0000-4000-8000-000000000003", "key_file": "/etc/keys/root.key", "options": ["luks"], "resolves_to": "vda3"}]"#,
            )
    }

    /// `bios_mbr` with CONTENT on vda2 instead of its swap, and no swap line
    /// in fstab.
    pub fn with_vda2(content: &str) -> String {
        let mut t = bios_mbr();
        for (from, to) in [
            (
                r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                content,
            ),
            (
                r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                "",
            ),
        ] {
            assert!(t.contains(from), "the sample changed, no {from}");
            t = t.replacen(from, to, 1);
        }
        t
    }

    /// `bios_mbr` with /boot on md0, a mirror that vda1 alone was left of, and
    /// vda2 an old member of it: both have the UUID of
    /// `probe::md::sample::v1`.
    pub fn old_member() -> String {
        let member = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "30313233-3435-3637-3839-3a3b3c3d3e3f", "label": "deb13:0", "version": "1.2", "metadata": "1.2", "data_offset_bytes": 1048576, "super_offset_bytes": 4096}"#;
        let mut v = crate::json::parse(&with_vda2(member)).unwrap();
        let at = ["storage", "disks", "0", "partitions", "0", "content"];
        let boot = v.at(&at).unwrap().compact();
        *v.at_mut(&at).unwrap() = crate::json::parse(member).unwrap();
        let array = format!(
            r#"[{{"name": "md0", "kind": "md", "size_bytes": 1000341504, "slaves": ["vda1"], "partitions": [], "content": {boot}, "mounted_at": [],
                 "md": {{"level": "raid1", "raid_disks": 2, "metadata_version": "1.2", "uuid": "30313233:34353637:38393a3b:3c3d3e3f", "name": "deb13:0",
                         "members": [{{"device": "vda1", "slot": "0", "state": "in_sync"}}]}}}}]"#
        );
        let storage = v.get_mut("storage").unwrap();
        storage.put("md_arrays", crate::json::parse(&array).unwrap());
        let t = v.compact();
        t.replace(r#""resolves_to":"vda1""#, r#""resolves_to":"md0""#)
    }

    /// `old_member` with vda2 a member of md0 too: the mirror is complete.
    pub fn mirror() -> String {
        let one = r#"{"device":"vda1","slot":"0","state":"in_sync"}"#;
        let two = r#"{"device":"vda2","slot":"1","state":"in_sync"}"#;
        let t = old_member();
        assert!(t.contains(one), "the sample changed, no {one}");
        t.replace(one, &format!("{one},{two}"))
            .replace(r#""slaves":["vda1"]"#, r#""slaves":["vda1","vda2"]"#)
    }

    /// `bios_mbr` with a LUKS container on vda2 that was closed when the dump
    /// was made: load makes nothing on it.
    pub fn closed_luks() -> String {
        with_vda2(
            r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "c105ed00-0000-4000-8000-000000000002", "label": null, "version": "2"}"#,
        )
    }

    /// `bios_mbr` with vda2 the physical volume of a volume group beside the
    /// system, debvg, with the linear LVs swap (32 extents of 4 MiB) and boot
    /// (175), as in a dump made while it was ACTIVE, or while none of its LVs
    /// was: the dump then has the group from its metadata alone.
    pub fn second_group(active: bool) -> String {
        let lv = |name: &str, n: u64, at: u64, id: u64| {
            format!(
                r#"{{"name": "{name}", "id": "bkoLVM-0000-0000-0000-0000-0000-00001{id}", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                    "segments": [{{"start_extent": 0, "extent_count": {n}, "type": "striped", "stripe_count": 1, "stripes": ["pv0", {at}]}}]}}"#,
                n * 4_194_304
            )
        };
        let vg = format!(
            r#""lvm": {{"volume_groups": [{{"name": "debvg", "id": "bkoLVM-0000-0000-0000-0000-0000-000012", "seqno": 3, "format": "lvm2",
                 "status": ["RESIZEABLE", "READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304, "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                 "physical_volumes": [{{"name": "pv0", "id": "bkoLVM-0000-0000-0000-0000-0000-000011", "device_hint": "/dev/vda2",
                   "dev_size_bytes": 1999634432, "pe_start_bytes": 1048576, "pe_count": 476, "status": ["ALLOCATABLE"], "device": "vda2"}}],
                 "logical_volumes": [{}, {}]}}]}}"#,
            lv("swap", 32, 0, 3),
            lv("boot", 175, 32, 4)
        );
        let dev = |dm: &str, name: &str, n: u64, content: &str| {
            format!(
                r#"{{"name": "{dm}", "kind": "dm", "size_bytes": {}, "slaves": ["vda2"], "holders": [], "content": {content},
                   "dm": {{"dm_name": "debvg-{name}", "mapper_path": "/dev/mapper/debvg-{name}", "target": "lvm", "vg": "debvg", "lv": "{name}"}}}}"#,
                n * 4_194_304
            )
        };
        let dm = if active {
            format!(
                "{}, {}",
                dev(
                    "dm-0",
                    "swap",
                    32,
                    r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000009", "label": null, "page_size": 4096}"#
                ),
                dev(
                    "dm-1",
                    "boot",
                    175,
                    r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "c105ed00-0000-4000-8000-000000000002", "label": null, "version": "2"}"#
                )
            )
        } else {
            String::new()
        };
        with_vda2(
            r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"}"#,
        )
        .replacen(r#""dm_devices": []"#, &format!(r#""dm_devices": [{dm}]"#), 1)
        .replacen(r#""lvm": {"volume_groups": []}"#, &vg, 1)
    }

    /// `second_group`, exported.
    pub fn exported_group() -> String {
        second_group(false).replacen(
            r#""status": ["RESIZEABLE", "READ", "WRITE"]"#,
            r#""status": ["EXPORTED", "RESIZEABLE", "READ", "WRITE"]"#,
            1,
        )
    }

    /// A minimal dump: Debian 13, one BIOS + MBR disk with /boot, swap and /.
    pub fn bios_mbr() -> String {
        r#"{
  "format": "bko-holt", "schema": 1, "privileged": true,
  "host": {"hostname": "deb13"},
  "os": {"id": "debian", "version_id": "13"},
  "firmware": {"mode": "bios"},
  "storage": {
    "disks": [{
      "name": "vda", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512,
      "model": null, "serial": null, "wwid": null,
      "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4c"},
      "partitions": [
        {"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 1953792, "type": "0x83", "bootable": true,
         "content": {"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,
                     "block_size": 4096, "inode_size": 256, "inodes": 61056, "blocks_per_group": 32768,
                     "features": ["has_journal", "ext_attr", "resize_inode", "dir_index", "filetype", "extent", "64bit", "flex_bg", "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize", "metadata_csum", "needs_recovery"],
                     "hash_seed": "9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd", "flex_bg_size": 16, "reserved_blocks": 12211, "blocks": 244224}},
        {"name": "vda2", "number": 2, "start_lba": 1955840, "sectors": 3905536, "type": "0x82", "bootable": false,
         "content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}},
        {"name": "vda3", "number": 3, "start_lba": 5861376, "sectors": 27693056, "type": "0x83", "bootable": false,
         "content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null,
                     "node_size": 16384, "sector_size": 4096, "checksum": "crc32c", "devid": 1,
                     "features": ["mixed_backref", "big_metadata", "extended_iref", "skinny_metadata", "no_holes"],
                     "compat_ro_features": ["free_space_tree", "free_space_tree_valid", "block_group_tree"]}}
      ],
      "content": null, "boot_code": {"kind": "grub2"}
    }],
    "md_arrays": [], "dm_devices": [],
    "lvm": {"volume_groups": []},
    "zfs": {"pools_from_labels": [], "tools": null},
    "btrfs": [{"uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, "devices": ["vda3"],
               "allocation_profiles": {"data": ["single"], "metadata": ["dup"], "system": ["dup"]},
               "subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],
               "default_subvolume": {"id": 5}, "quota_enabled": false, "qgroups": null}],
    "xfs_external_logs": [],
    "fstab": [
      {"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}
    ],
    "crypttab": null, "mounts": [], "swaps": []
  },
  "boot": {
    "loader": {"name": "grub", "firmware": "bios", "via_shim": false},
    "efi": null,
    "grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}},
    "kernels": {"installed": [{"version": "6.12.48+deb13-amd64", "running": true}]}
  }
}"#
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is made from a partition's start and length, and read back
    /// by its end: a dump where they disagree would be refused only after
    /// the wipe.
    #[test]
    fn a_partition_whose_numbers_disagree_is_refused() {
        let with = |end: u64| {
            impossible_numbers(&crate::json::parse(&format!(r#"{{"storage": {{"disks": [{{"partitions": [{{"name": "vda1", "start_lba": 2048, "sectors": 100, "end_lba": {end}}}]}}]}}}}"#)).unwrap())
        };
        assert_eq!(with(2147), None);
        let e = with(2148).unwrap();
        assert!(e.starts_with("vda1: the layout gives start_lba 2048, sectors 100 and end_lba 2148, which don't fit together"), "{e}");
    }

    /// A line's type tells whether it mounts a btrfs, or its device does.
    #[test]
    fn which_lines_of_fstab_mount_a_btrfs() {
        let v = crate::json::parse(&sample::bios_mbr()).unwrap();
        let is = |ty: &str, dev: &str| {
            let l = format!(r#"{{"type": "{ty}", "resolves_to": "{dev}"}}"#);
            mounts_btrfs(&v, &crate::json::parse(&l).unwrap())
        };
        for ty in ["btrfs", "auto", "btrfs,auto", "ext4,btrfs"] {
            assert!(is(ty, "vda3"), "{ty}");
        }
        assert!(is("btrfs", "sdz1"));
        assert!(!is("auto", "vda1") && !is("auto", "sdz1") && !is("ext4,btrfs", "vda1"));
        assert!(!is("ext4", "vda3") && !is("btrfs2", "vda3"));

        let mut v = v.clone();
        let root = v.at_mut(&["storage", "fstab", "0"]).unwrap();
        root.put("type", "auto");
        root.put("options", "defaults");
        let fs = v.at(&["storage", "btrfs", "0"]).unwrap();
        assert_eq!(mounts_of_the_default(&v, fs), ["/"]);
    }

    #[test]
    fn the_schema_dump_writes_is_one_load_reads() {
        // Bumping report's SCHEMA alone would write dumps that this
        // bko-holt's load, and its image's marker, refuse.
        assert!(DUMP_SCHEMAS.contains(&u64::from(crate::report::SCHEMA)));
        assert_eq!(schemas_read(), "schema 1");
        let e = Layout::from_json(
            crate::json::parse(&sample::bios_mbr().replacen("\"schema\": 1", "\"schema\": 9", 1))
                .unwrap(),
        )
        .err()
        .unwrap();
        assert_eq!(
            e,
            "schema Some(9) isn't one this bko-holt knows (it reads schema 1)"
        );
    }

    /// A size or a place no device has is refused before anything is
    /// computed from it; one at the limit isn't, nor a mount's.
    #[test]
    fn sizes_no_device_has_are_refused() {
        let with = |storage: &str| {
            let v = crate::json::parse(&sample::bios_mbr()).unwrap();
            let mut v = Layout::from_json(v).unwrap().v;
            let Value::Obj(kv) = crate::json::parse(storage).unwrap() else {
                panic!("{storage}");
            };
            for (k, x) in kv {
                v.at_mut(&["storage"]).unwrap().put(&k, x);
            }
            Layout::from_json(v).err()
        };
        let most = 1u64 << 56;
        let part = |ss: u64, sectors: u64| {
            format!(
                r#"{{"disks": [{{"name": "vda", "logical_sector_size": {ss}, "partitions": [{{"name": "vda1", "number": 1, "type": "0x83", "start_lba": 1, "sectors": {sectors}}}]}}]}}"#
            )
        };
        let vg = |n: u64| {
            format!(
                r#"{{"lvm": {{"volume_groups": [{{"name": "vg0", "extent_size_bytes": 4194304, "logical_volumes": [{{"name": "root", "segments": [{{"extent_count": {n}}}]}}]}}]}}}}"#
            )
        };
        let stripe = |n: u64| {
            format!(
                r#"{{"lvm": {{"volume_groups": [{{"name": "vg0", "extent_size_bytes": 4194304, "logical_volumes": [{{"name": "root", "segments": [{{"extent_count": 1, "type": "striped", "stripes": ["pv0", {n}]}}]}}]}}]}}}}"#
            )
        };
        let subvol = |id: u64| {
            format!(
                r#"{{"btrfs": [{{"uuid": "u", "subvolumes": [{{"id": {id}, "path": "<FS_TREE>/@"}}]}}]}}"#
            )
        };
        let gpt = |k: &str, n: u64| {
            format!(
                r#"{{"disks": [{{"name": "vda", "partition_table": {{"type": "gpt", "{k}": {n}}}, "partitions": []}}]}}"#
            )
        };
        let fs = |blocks: u64| {
            format!(
                r#"{{"dm_devices": [{{"name": "dm-0", "content": {{"type": "xfs", "block_size": 4096, "log_blocks": "{blocks}"}}}}]}}"#
            )
        };
        for (fine, not, says) in [
            (part(512, most / 512), part(512, most / 512 + 1), "vda1: the layout gives sectors 140737488355329, "),
            (part(4096, most / 4096), part(4096, most / 512), "vda1: the layout gives sectors "),
            (vg(most >> 22), vg((most >> 22) + 1), "root: the layout gives extent_count "),
            (fs(most / 4096), fs(u64::MAX), "dm-0: the layout gives log_blocks "),
            (stripe(most >> 22), stripe((most >> 22) + 1), "root: the layout gives stripes ["),
            (subvol(most), subvol(most + 1), "btrfs u: the layout gives subvolume <FS_TREE>/@ the ID 72057594037927937, "),
            (gpt("entry_count", u32::MAX.into()), gpt("entry_count", 1 << 32), "vda: the layout gives entry_count 4294967296, "),
            (gpt("entry_size", u32::MAX.into()), gpt("entry_size", 1 << 32), "vda: the layout gives entry_size 4294967296, "),
        ] {
            assert_eq!(with(&fine), None);
            let e = with(&not).unwrap();
            assert!(e.starts_with(says) && e.contains("more than any "), "{e}");
        }
        let cloud = format!(r#"{{"mounts": [{{"target": "/mnt", "size_bytes": {}}}]}}"#, u64::MAX);
        assert_eq!(with(&cloud), None);
        // What dump says at its end.
        let dumped = |storage: &str| {
            impossible_numbers(&crate::json::parse(&format!(r#"{{"storage": {storage}}}"#)).unwrap())
        };
        assert!(dumped(&vg((most >> 22) + 1)).is_some_and(|w| w.starts_with("root: the layout gives extent_count ")));
        assert_eq!(dumped(&vg(most >> 22)), None);
        assert_eq!(dumped(&cloud), None);
    }

    #[test]
    fn disks_that_go_together() {
        let disk = |n: &str| {
            format!(
                r#"{{"name": "{n}", "partitions": [{{"name": "{n}1", "number": 1, "start_lba": 2048, "sectors": 2048, "type": "0x83"}}]}}"#
            )
        };
        let disks: Vec<String> = [
            "sda", "sdb", "sdc", "sdd", "sde", "sdf", "sdg", "sdh", "sdi", "sdj", "sdk",
        ]
        .map(disk)
        .to_vec();
        // An array on sda and sdb, a volume group on it and sdc; a btrfs on
        // sde and on the container on sdd; the group on sdf has another PV,
        // which is on nothing here.  A pool on the container on sdh and on sdi,
        // and one known by its labels alone on sdj and sdk; the record of the
        // spares and caches ties none.
        let l = Layout::from_json(
            crate::json::parse(&format!(
                r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [{}],
                    "md_arrays": [{{"name": "md0", "md": {{"members": [{{"device": "sda1"}}, {{"device": "sdb1"}}]}}}}],
                    "lvm": {{"volume_groups": [
                        {{"name": "a", "physical_volumes": [{{"name": "pv0", "device": "md0"}}, {{"name": "pv1", "device": "sdc1"}}]}},
                        {{"name": "b", "physical_volumes": [{{"name": "pv0", "device": "sdf1"}}, {{"name": "pv1", "device": null}}]}}]}},
                    "dm_devices": [{{"name": "dm-0", "slaves": ["sdd1"]}}, {{"name": "dm-1", "slaves": ["sdh1"], "dm": {{"dm_name": "tank"}}}}],
                    "btrfs": [{{"uuid": "u", "devices": ["dm-0", "sde1"]}}],
                    "zfs": {{"tools": {{"imported_pools": [{{"name": "tank", "vdevs": {{"vdevs": {{"tank": {{"vdev_type": "root", "vdevs": {{
                            "a": {{"vdev_type": "disk", "path": "/dev/mapper/tank"}}, "b": {{"vdev_type": "disk", "path": "/dev/sdi1"}}}}}}}}}}}}]}},
                        "pools_from_labels": [
                            {{"name": "old", "pool_guid": "8", "state": 1, "member_devices": ["sdj1", "sdk1"]}},
                            {{"name": null, "pool_guid": null, "state": 4, "member_devices": ["sdf1", "sdg1"]}}]}}}}}}"#,
                disks.join(", ")
            ))
            .unwrap(),
        )
        .unwrap();
        for (disk, with) in [
            ("sda", &["sda", "sdb", "sdc"][..]),
            ("sdc", &["sdc", "sda", "sdb"]),
            ("sdd", &["sdd", "sde"]),
            ("sde", &["sde", "sdd"]),
            ("sdf", &["sdf"]),
            ("sdg", &["sdg"]),
            ("sdh", &["sdh", "sdi"]),
            ("sdi", &["sdi", "sdh"]),
            ("sdk", &["sdk", "sdj"]),
        ] {
            assert_eq!(l.tied_disks(disk), with, "{disk}");
        }
    }

    #[test]
    fn device_walk_order() {
        let mut v = crate::json::parse(
            r#"{"storage": {"dm_devices": [{"name": "dm-0"}], "disks": [{"name": "sda", "partitions": [{"name": "sda1"}, {"name": "sda2"}]}, {"name": "sdb"}],
                "md_arrays": [{"name": "md0", "partitions": [{"name": "md0p1"}]}], "softraid_volumes": [{"name": "sd9"}]}}"#,
        )
        .unwrap();
        let names = |v: &Value| {
            all_devices(v)
                .filter_map(|d| d.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&v),
            ["sda", "sda1", "sda2", "sdb", "md0", "md0p1", "dm-0"]
        );
        assert_eq!(
            find_device(&v, "md0p1")
                .and_then(|d| d.get("name"))
                .and_then(Value::as_str),
            Some("md0p1")
        );
        assert!(find_device(&v, "sd9").is_none());
        let mut seen = Vec::new();
        for_each_device_mut(&mut v, |d| {
            seen.push(
                d.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
            d.put("seen", seen.len() as u64);
        });
        assert_eq!(seen, names(&v));
        assert_eq!(
            v.at(&["storage", "disks", "0", "partitions", "1", "seen"])
                .and_then(Value::as_u64),
            Some(3)
        );
        assert_eq!(
            names(&crate::json::parse("{}").unwrap()),
            Vec::<String>::new()
        );
    }

    fn parse(t: &str) -> Result<Layout, String> {
        Layout::from_json(crate::json::parse(t).unwrap())
    }

    #[test]
    fn reads_the_sample() {
        let l = parse(&sample::bios_mbr()).unwrap();
        assert_eq!(l.disks.len(), 1);
        let d = &l.disks[0];
        assert_eq!(d.name, "vda");
        assert_eq!(d.table.as_ref().unwrap().kind, TableKind::Mbr);
        assert_eq!(d.table.as_ref().unwrap().id.as_deref(), Some("0x1f2e3d4c"));
        assert_eq!(d.parts.len(), 3);
        assert!(d.parts[0].bootable);
        assert_eq!(d.parts[1].ptype, "0x82");
        assert!(d.used);
        assert!(!l.uefi());
        assert_eq!(
            l.content("vda3")
                .and_then(|c| c.get("type"))
                .and_then(Value::as_str),
            Some("btrfs")
        );
        assert_eq!(l.hostname(), "deb13");
    }

    /// `RustAudit1` H7-09: a partition's and a disk's numbers read the same
    /// in each spelling dump writes (`Value::get_u64_lenient`), as fit's and
    /// write-table's readers read them, so they agree on the partitions.
    #[test]
    fn numbers_in_every_spelling() {
        let good = sample::bios_mbr();
        for (start, sectors, number, size) in [
            ("2048", "1953792", "1", "17179869184"),
            ("\"2048\"", "\"1953792\"", "\"1\"", "\"17179869184\""),
            ("\"0x800\"", "\"0x1dd000\"", "\"0x1\"", "\"0x400000000\""),
        ] {
            let t = good
                .replace(
                    "\"number\": 1, \"start_lba\": 2048, \"sectors\": 1953792",
                    &format!(
                        "\"number\": {number}, \"start_lba\": {start}, \"sectors\": {sectors}"
                    ),
                )
                .replace(
                    "\"size_bytes\": 17179869184, \"logical_sector_size\": 512",
                    &format!("\"size_bytes\": {size}, \"logical_sector_size\": \"0x200\""),
                );
            assert_ne!(t, good, "{start}");
            let l = parse(&t).unwrap();
            let d = &l.disks[0];
            assert_eq!(
                (d.size_bytes, d.sector_size, d.parts.len()),
                (17_179_869_184, 512, 3),
                "{start}"
            );
            assert_eq!(
                (d.parts[0].number, d.parts[0].start_lba, d.parts[0].sectors),
                (1, 2048, 1_953_792),
                "{start}"
            );
        }
        // Not a spelling dump writes: the partition isn't read.
        let t = good.replace("\"start_lba\": 2048,", "\"start_lba\": \"0X800\",");
        assert_eq!(parse(&t).unwrap().disks[0].parts.len(), 2);
    }

    #[test]
    fn contract_checks() {
        let good = sample::bios_mbr();
        assert!(parse(&good.replace("\"bko-holt\"", "\"bko-laydump\"")).is_ok());
        assert!(
            parse(&good.replace("\"bko-holt\"", "\"other\""))
                .unwrap_err()
                .contains("not a bko-holt dump")
        );
        assert!(
            parse(&good.replace("\"schema\": 1", "\"schema\": 2"))
                .unwrap_err()
                .contains("schema")
        );
        assert!(
            parse(&good.replace("\"version_id\": \"13\"", "\"version_id\": \"11\""))
                .unwrap_err()
                .contains("supports only Debian 13, Linux Mint 22")
        );
        let mint = good.replace(
            "\"id\": \"debian\", \"version_id\": \"13\"",
            "\"id\": \"linuxmint\", \"version_id\": \"22.3\"",
        );
        assert!(parse(&mint).is_ok());
        // Debian 14 forky: released ("14"), or testing by its codename with
        // no VERSION_ID (sid in forky's cycle says the same and is taken
        // too; osrel::debian_forky).  Not another codename's empty
        // VERSION_ID, nor an empty one.
        let deb = |os: &str| good.replace("\"id\": \"debian\", \"version_id\": \"13\"", os);
        assert!(parse(&deb("\"id\": \"debian\", \"version_id\": \"14\"")).is_ok());
        assert!(parse(&deb("\"id\": \"debian\", \"version_id\": null, \"version_codename\": \"forky\"")).is_ok());
        assert!(parse(&deb("\"id\": \"debian\", \"version_codename\": \"forky\"")).is_ok());
        let e = parse(&deb("\"id\": \"debian\", \"version_id\": null")).map(|_| ()).unwrap_err();
        assert!(e.starts_with("the source system is debian; bko-holt load supports only"), "{e}");
        for os in [
            "\"id\": \"debian\", \"version_id\": null, \"version_codename\": \"duke\"",
            "\"id\": \"debian\", \"version_id\": null, \"version_codename\": \"trixie\"",
            "\"id\": \"debian\", \"version_id\": null",
            "\"id\": \"debian\", \"version_id\": \"15\", \"version_codename\": \"forky\"",
            "\"id\": \"devuan\", \"version_id\": null, \"version_codename\": \"forky\"",
        ] {
            let e = parse(&deb(os)).map(|_| ()).unwrap_err();
            assert!(e.contains("Debian 14"), "{os}: {e}");
        }
        assert!(
            parse(&good.replace("\"privileged\": true", "\"privileged\": false"))
                .unwrap_err()
                .contains("as root")
        );
        assert!(
            parse(&good.replace("\"type\": \"dos\"", "\"type\": \"sun\""))
                .unwrap_err()
                .contains("isn't one")
        );
    }

    /// What goes with the disks a layout leaves out (`--leave-out-disk`,
    /// `--pools`): the md arrays, volume groups (and their LVs),
    /// device-mapper devices (on them through md too), btrfs filesystems
    /// and XFS external logs on them; one on a kept disk as well is a
    /// problem (the plan is refused), and goes too.  What is on the kept
    /// disks alone stays.
    #[test]
    fn what_goes_with_the_disks_left_out() {
        let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
        let vda4 = crate::json::parse(r#"{"name": "vda4", "number": 4, "start_lba": 33554432, "sectors": 2048, "type": "0x83", "bootable": false, "content": null}"#).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(vda4);
        let vdb = crate::json::parse(&format!(
            r#"{{"name": "vdb", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "2f2e3d4c"}}, "partitions": [{}], "content": null}}"#,
            (1..=6)
                .map(|n| format!(r#"{{"name": "vdb{n}", "number": {n}, "start_lba": {}, "sectors": 2048, "type": "0x83", "bootable": false, "content": null}}"#, 2048 * n))
                .collect::<Vec<_>>()
                .join(", ")
        ))
        .unwrap();
        v.at_mut(&["storage", "disks"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(vdb);
        let storage = |k: &str, j: &str| crate::json::parse(j).map(|x| (k.to_string(), x)).unwrap();
        for (k, x) in [
            storage(
                "md_arrays",
                r#"[{"name": "md0", "md": {"members": [{"device": "vda4"}, {"device": "vdb1"}]}},
                    {"name": "md1", "md": {"members": [{"device": "vdb2"}]}}]"#,
            ),
            storage(
                "lvm",
                r#"{"volume_groups": [{"name": "vg0", "physical_volumes": [{"device": "vdb3"}]},
                                      {"name": "vgk", "physical_volumes": [{"device": "vda4"}]}]}"#,
            ),
            storage(
                "dm_devices",
                r#"[{"name": "vg0-root", "dm": {"vg": "vg0"}, "slaves": ["vdb3"]},
                    {"name": "crypt1", "slaves": ["vdb4"]},
                    {"name": "crypt2", "slaves": ["md1"]},
                    {"name": "crypt3", "slaves": ["vda4", "vdb5"]},
                    {"name": "vgk-home", "dm": {"vg": "vgk"}, "slaves": ["vda4"]}]"#,
            ),
            storage(
                "xfs_external_logs",
                r#"[{"log_device": "vdb6"}, {"log_device": "vda4"}]"#,
            ),
        ] {
            v.at_mut(&["storage"]).unwrap().put(&k, x);
        }
        v.at_mut(&["storage", "btrfs"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .extend([
                crate::json::parse(r#"{"uuid": "b-out", "devices": ["vdb5"]}"#).unwrap(),
                crate::json::parse(r#"{"uuid": "b-split", "devices": ["vda3", "vdb6"]}"#).unwrap(),
            ]);
        let l = Layout::from_json(v.clone()).unwrap();
        let mut problems = Vec::new();
        l.drop_disks(&mut v, &["vdb".to_string()], "--test", &mut problems);
        let names = |p: &[&str], k: &str| -> Vec<String> {
            v.at(p)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|x| x.get(k).and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        assert_eq!(names(&["storage", "disks"], "name"), ["vda"]);
        assert_eq!(
            names(&["storage", "md_arrays"], "name"),
            Vec::<String>::new()
        );
        assert_eq!(names(&["storage", "lvm", "volume_groups"], "name"), ["vgk"]);
        assert_eq!(names(&["storage", "dm_devices"], "name"), ["vgk-home"]);
        assert_eq!(
            names(&["storage", "btrfs"], "uuid"),
            ["b7b7b7b7-0000-4000-8000-000000000003"]
        );
        assert_eq!(
            names(&["storage", "xfs_external_logs"], "log_device"),
            ["vda4"]
        );
        let spans = |what: &str| {
            format!(
                "--test: {what} spans kept and left-out disks; bko-holt load can't do half of it"
            )
        };
        assert_eq!(
            problems,
            [
                spans("md array md0"),
                spans("device-mapper device crypt3"),
                spans("btrfs filesystem b-split")
            ]
        );
    }

    /// An older live dump of a system whose fstab has a disk's other name
    /// (/dev/nvd0p3 for nda0p3) has no device for those lines: load gives
    /// them the partition where the dump shows the kernel had such a name
    /// mounted, and nowhere else.
    #[test]
    fn an_older_dumps_nvd_lines_get_their_partitions() {
        // corpus freebsd15 (UFS or ZFS, as it is) with an NVMe disk; its /
        // line and mount by SPEC, with no device.
        let dump = |spec: &str, mounted: bool, disk: &str| {
            let t = include_str!("../../tests/corpus/freebsd15/src.json").replace("vtbd0", disk);
            let mut v = crate::json::parse(&t).unwrap();
            for (list, name, dev) in [("mounts", "source", "device"), ("fstab", "spec", "resolves_to")] {
                let mut e = crate::json::Obj::new()
                    .set(name, spec)
                    .set(if list == "mounts" { "target" } else { "file" }, "/data")
                    .build();
                let there = list == "mounts" && !mounted;
                e.put(dev, if there { Value::from(format!("{disk}p1")) } else { Value::Null });
                v.at_mut(&["storage", list]).and_then(Value::as_array_mut).unwrap().push(e);
            }
            let l = Layout::from_json(v).unwrap();
            let of = |list: &str, dev: &str| s(l.arr(&["storage", list]).last().unwrap(), dev);
            (of("mounts", "device"), of("fstab", "resolves_to"))
        };
        let on = |n: &str| (Some(n.to_string()), Some(n.to_string()));
        assert_eq!(dump("/dev/nvd0p1", true, "nda0"), on("nda0p1"));
        assert_eq!(dump("/dev/nvd0p1.eli", true, "nda0"), on("nda0p1"));
        // Another disk's number, a partition the dump hasn't, a disk that is
        // no NVMe one, or another name altogether: no guess.
        for (spec, disk) in [
            ("/dev/nvd1p1", "nda0"),
            ("/dev/nvd0p1", "nda1"),
            ("/dev/nvd0p9", "nda0"),
            ("/dev/nvd0p1", "ada0"),
            ("/dev/gpt/nvd0p1", "nda0"),
        ] {
            assert_eq!(dump(spec, true, disk), (None, None), "{spec} on {disk}");
        }
        // The mount has its device, so the dump knew the names: its line
        // without one has none.
        assert_eq!(dump("/dev/nvd0p1", false, "nda0").1, None);
    }
}
