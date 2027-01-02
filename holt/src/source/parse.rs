//! The tools' outputs `source open` reads: lsblk's JSON, `mdadm --examine
//! --export`, `cryptsetup luksDump`, LVM's JSON reports, `zpool import` and
//! `zpool status`, `zfs get`, `btrfs subvolume list`, and the installed
//! system's own files (crypttab, mdadm.conf, the kernel command lines).

use crate::json::Value;
use std::collections::BTreeMap;

/// The columns of every lsblk run (`lsblk -J -b -p -o COLUMNS`).
pub const LSBLK_COLUMNS: &str = "NAME,KNAME,TYPE,FSTYPE,FSVER,UUID,LABEL,PARTUUID,PARTLABEL,PARTTYPE,SERIAL,RO,MAJ:MIN,MOUNTPOINTS";

/// One block device as lsblk shows it.  Strings lsblk gives as null are
/// empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dev {
    /// Its path (lsblk -p): /dev/nvme0n1p2, /dev/mapper/luks-..., /dev/md127.
    pub name: String,
    pub kname: String,
    /// disk, part, crypt, lvm, raid1, ...
    pub ty: String,
    pub fstype: String,
    pub fsver: String,
    pub uuid: String,
    pub label: String,
    pub partuuid: String,
    pub partlabel: String,
    /// The partition's type: a GPT type GUID, or an MBR type (`0xef`).
    pub parttype: String,
    pub serial: String,
    pub ro: bool,
    pub majmin: String,
    pub mountpoints: Vec<String>,
    /// The names of the devices on it (its holders), in lsblk's order.
    pub children: Vec<String>,
}

/// lsblk's JSON (a tree) as a list, parents before their holders, each
/// device once (an md array under each of its members' disks is one).
pub fn lsblk(text: &str) -> Option<Vec<Dev>> {
    let tree = crate::json::parse(text).ok()?;
    let mut devs = Vec::new();
    for v in tree.get_arr("blockdevices")? {
        walk(v, &mut devs);
    }
    Some(devs)
}

/// Adds the device V to DEVS, then all that is on it.
fn walk(v: &Value, devs: &mut Vec<Dev>) {
    // autorewritten
    let holders = v.get_arr("children").map_or(&[][..], Vec::as_slice);
    let dev = one_dev(v, holders);
    match devs.iter_mut().find(|d| d.name == dev.name) {
        // Met before, under another parent: only its new holders are news.
        Some(known) => {
            for child in dev.children {
                if !known.children.contains(&child) {
                    known.children.push(child);
                }
            }
        }
        None => devs.push(dev),
    }
    for holder in holders {
        walk(holder, devs);
    }
}

/// The device V of lsblk's tree by itself, its HOLDERS by name only.
fn one_dev(v: &Value, holders: &[Value]) -> Dev {
    // autorewritten
    // The column MOUNTPOINT (before util-linux 2.37 the only one) is no list.
    let mountpoints = match v.get("mountpoints").or_else(|| v.get("mountpoint")) {
        Some(Value::Arr(all)) => all
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(Value::Str(one)) => vec![one.clone()],
        _ => Vec::new(),
    };
    Dev {
        name: field(v, "name"),
        kname: bare_kname(&field(v, "kname")),
        ty: field(v, "type"),
        fstype: field(v, "fstype"),
        fsver: field(v, "fsver"),
        uuid: field(v, "uuid"),
        label: field(v, "label"),
        partuuid: field(v, "partuuid"),
        partlabel: field(v, "partlabel"),
        parttype: field(v, "parttype").to_ascii_lowercase(),
        serial: field(v, "serial").trim().to_string(),
        ro: matches!(field(v, "ro").as_str(), "1" | "true"),
        majmin: field(v, "maj:min"),
        mountpoints,
        children: holders.iter().map(|h| field(h, "name")).collect(),
    }
}

/// One column of a device as text: a bool as `1` or `0`, null as nothing.
fn field(v: &Value, column: &str) -> String {
    match v.get(column) {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::UInt(n)) => n.to_string(),
        Some(Value::Int(n)) => n.to_string(),
        Some(Value::Bool(b)) => u8::from(*b).to_string(),
        _ => String::new(),
    }
}

/// `lsblk -p` prints KNAME as a path too (/dev/sda, /dev/dm-0); the kernel
/// name is the bare word sysfs uses.
fn bare_kname(kname: &str) -> String {
    kname.strip_prefix("/dev/").unwrap_or(kname).to_string()
}

impl Dev {
    /// An EFI system partition: a partition of the ESP type (GPT's, or
    /// MBR's 0xef) holding vfat.
    pub fn is_esp(&self) -> bool {
        self.ty == "part"
            && self.fstype == "vfat"
            && (self.parttype == crate::parttable::ESP || self.parttype == "0xef")
    }
}

/// The kernel names of the whole disks under a device, from `lsblk -J -s`'s
/// inverse tree (its leaves are the disks).
pub fn disks_under(text: &str) -> Option<Vec<String>> {
    let mut disks: Vec<String> = lsblk(text)?
        .into_iter()
        .filter(|d| d.ty == "disk")
        .map(|d| d.kname)
        .collect();
    disks.sort();
    disks.dedup();
    Some(disks)
}

/// The partition's number in a name the kernel gives (`sda2`, `nvme0n1p2`,
/// `md0p1`); none in a whole device's (`sda`, `nvme0n1`, `md0`, `dm-0`).
pub fn partition_number(kname: &str) -> Option<u32> {
    // autorewritten
    let stem = kname.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &kname[stem.len()..];
    // A disk whose own name ends in a digit has a `p` before the number.
    let is_partition = stem
        .strip_suffix('p')
        .is_some_and(|disk| disk.ends_with(|c: char| c.is_ascii_digit()))
        || ["sd", "vd", "hd", "xvd"]
            .iter()
            .any(|disk| stem.starts_with(disk));
    if is_partition {
        number.parse().ok()
    } else {
        None
    }
}

/// `mdadm --examine --export`'s KEY=VALUE lines.
pub fn export(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// `mdadm --examine`'s "Events : N" (0.90's "Events : 0.N" too).
pub fn examine_events(text: &str) -> Option<u64> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim() == "Events")
        .find_map(|(_, v)| v.trim().rsplit('.').next()?.parse().ok())
}

/// A UUID as one lower-case word, without `:` or `-`, so mdadm's
/// `aa:bb:...`, blkid's and crypttab's forms compare.
pub fn norm_uuid(u: &str) -> String {
    u.chars()
        .filter(|c| *c != ':' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// mdadm.conf's ARRAY lines: (device, UUID), continuation lines joined.
pub fn mdadm_conf_arrays(text: &str) -> Vec<(String, String)> {
    // autorewritten
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default();
        let words = line.trim();
        if words.is_empty() {
            continue;
        }
        match lines.last_mut() {
            // A blank in front continues the line before.
            Some(last) if line.starts_with([' ', '\t']) => {
                last.push(' ');
                last.push_str(words);
            }
            _ => lines.push(words.to_string()),
        }
    }
    lines
        .iter()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            if words.next()? != "ARRAY" {
                return None;
            }
            // Not `<ignore>`, nor a bare name.
            let dev = words.next().filter(|d| d.starts_with("/dev/"))?;
            let uuid =
                words.find_map(|w| w.strip_prefix("UUID=").or_else(|| w.strip_prefix("uuid=")))?;
            Some((dev.to_string(), uuid.to_string()))
        })
        .collect()
}

/// The token types that hold a machine's key, not one a person types
/// (stick-stacks.md D5).
pub const MACHINE_TOKENS: &[&str] = &["systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis"];

/// What opens a LUKS volume: its keyslots, those a passphrase or key file
/// can open, and those only a machine token opens (each with its tokens).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keyslots {
    pub all: Vec<String>,
    pub typable: Vec<String>,
    pub machine: Vec<(String, Vec<String>)>,
}

/// Whether an online re-encryption of a LUKS2 volume (`luksDump
/// --dump-json-metadata`) stopped in the middle of a segment, as cryptsetup
/// tells it (`LUKS2_reencrypt_status`, `CRYPT_REENCRYPT_CRASH`): `open` then
/// repairs that segment first, which writes, `--readonly` or not.  One that
/// was paused has no such segment, and opens.
pub fn luks2_reencrypt_crashed(text: &str) -> bool {
    // autoreviewed: original kept
    let Ok(v) = crate::json::parse(text) else {
        return false;
    };
    let has = |a: Option<&Vec<Value>>, f: &dyn Fn(&str) -> bool| {
        a.into_iter().flatten().filter_map(Value::as_str).any(f)
    };
    let online = has(
        v.at(&["config", "requirements", "mandatory"])
            .and_then(Value::as_array),
        &|r| r.starts_with("online-reencrypt"),
    );
    let Some(Value::Obj(segs)) = v.get("segments") else {
        return false;
    };
    online
        && segs
            .iter()
            .any(|(_, s)| has(s.get_arr("flags"), &|f| f == "in-reencryption"))
}

/// Whether a LUKS2 volume (`luksDump --dump-json-metadata`) has a segment
/// with integrity (dm-integrity under the crypt: S1 never opened one, and
/// its journal is replayed when it loads).
pub fn luks2_integrity(text: &str) -> bool {
    // autoreviewed: original kept
    let Ok(v) = crate::json::parse(text) else {
        return false;
    };
    let Some(Value::Obj(segs)) = v.get("segments") else {
        return false;
    };
    segs.iter().any(|(_, s)| {
        s.get("integrity")
            .is_some_and(|i| !matches!(i, Value::Null))
    })
}

/// The keyslots of LUKS2's `cryptsetup luksDump --dump-json-metadata`.
pub fn luks2_keyslots(text: &str) -> Option<Keyslots> {
    // autoreviewed: original kept
    let v = crate::json::parse(text).ok()?;
    let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(Value::Obj(ts)) = v.get("tokens") {
        for (_, t) in ts {
            let ty = t.get_str("type").unwrap_or("?").to_string();
            for k in t.get_arr("keyslots").map(Vec::as_slice).unwrap_or_default() {
                let k = match k {
                    Value::Str(s) => s.clone(),
                    other => other.compact(),
                };
                bound.entry(k).or_default().push(ty.clone());
            }
        }
    }
    let mut all: Vec<String> = match v.get("keyslots") {
        Some(Value::Obj(ks)) => ks.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    };
    all.sort_by_key(|k| k.parse::<u32>().unwrap_or(u32::MAX));
    let mut ks = Keyslots {
        all: all.clone(),
        ..Keyslots::default()
    };
    for k in all {
        let types = bound.get(&k).cloned().unwrap_or_default();
        if types.iter().any(|t| MACHINE_TOKENS.contains(&t.as_str())) {
            ks.machine.push((k, types));
        } else {
            ks.typable.push(k);
        }
    }
    Some(ks)
}

/// LUKS1's `cryptsetup luksDump` text: the enabled keyslots and the
/// payload offset (sectors).
pub fn luks1_dump(text: &str) -> (Vec<String>, Option<u64>) {
    // autoreviewed: original kept
    let mut slots = Vec::new();
    let mut payload = None;
    for l in text.lines() {
        if let Some(rest) = l.strip_prefix("Key Slot ") {
            if let Some((n, state)) = rest.split_once(':') {
                if state.trim() == "ENABLED" {
                    slots.push(n.trim().to_string());
                }
            }
        } else if let Some(rest) = l.strip_prefix("Payload offset:") {
            payload = rest.trim().parse().ok();
        }
    }
    (slots, payload)
}

/// Clevis' UUID in a luksmeta slot (luksmeta(8), clevis-luks-bind).
pub(crate) const CLEVIS_UUID: [u8; 16] = [
    0xcb, 0x6e, 0x89, 0x04, 0x81, 0xff, 0x40, 0xda, 0xa8, 0x4a, 0x07, 0xab, 0x9a, 0xb5, 0x71, 0x5e,
];

/// The bytes of one slot in luksmeta's header.
const LUKSMETA_SLOT: usize = 32;

/// The LUKS1 keyslots clevis holds, from luksmeta's area in the header
/// gap (BYTES, the device's start up to the payload): None without
/// luksmeta's magic; Some(empty) when it holds none of clevis'.  luksmeta's
/// header: "LUKSMETA", version and CRC (big-endian u32 each), then eight
/// slots of a 16-byte UUID, offset, length, CRC and four reserved bytes
/// (`LUKSMETA_SLOT`); at a 4 KiB boundary.
pub fn luksmeta_clevis(bytes: &[u8]) -> Option<Vec<String>> {
    // autoreviewed: original kept
    let mut at = 4096;
    while at + 16 + 8 * LUKSMETA_SLOT <= bytes.len() {
        if bytes.get(at..at + 8) == Some(b"LUKSMETA".as_slice()) {
            let mut slots = Vec::new();
            for i in 0..8 {
                let s = at + 16 + i * LUKSMETA_SLOT;
                if bytes.get(s..s + 16) == Some(CLEVIS_UUID.as_slice()) {
                    slots.push(i.to_string());
                }
            }
            return Some(slots);
        }
        at += 4096;
    }
    None
}

/// One kind of row (`vg`, `lv`, `pv`) of LVM's `--reportformat json`, each
/// row's fields as strings.  LVM prints KIND's list with no rows too, so a
/// report without one isn't an empty one.  Before 2.03.33 it printed the
/// backslash of a PV's path (`dm_escaped`'s `\xNN`) as it is, which isn't
/// JSON: such a report is read with it doubled.
///
/// # Errors
///
/// Why it can't be read.
pub fn lvm_report(text: &str, kind: &str) -> Result<Vec<BTreeMap<String, String>>, String> {
    // autorewritten
    let json = crate::json::parse(text)
        .or_else(|_| crate::json::parse(&text.replace(r"\x", r"\\x")))
        .map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    let mut listed = false;
    for list in json
        .arr_at(&["report"])
        .iter()
        .filter_map(|r| r.get_arr(kind))
    {
        listed = true;
        for row in list {
            let Value::Obj(fields) = row else {
                return Err(format!("a {kind:?} row that is no object"));
            };
            let fields = fields.iter().map(|(name, v)| (name.clone(), field_of(v)));
            rows.push(fields.collect());
        }
    }
    if listed {
        Ok(rows)
    } else {
        Err(format!("no {kind:?} list in it"))
    }
}

/// A field of an LVM row as text: null is empty.
fn field_of(v: &Value) -> String {
    match v {
        Value::Str(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.compact(),
    }
}

/// Whether LVM's report row R (its `vg_attr`) is of an exported VG.
pub fn vg_exported(r: &BTreeMap<String, String>) -> bool {
    r.get("vg_attr")
        .is_some_and(|attr| attr.chars().nth(2) == Some('x'))
}

/// Whether `pvs --foreign --shared` with the system ID and lock type
/// failed, saying ERR, as this lvm2 knows no such option (glibc's words,
/// musl's) or field: it passes over no VG for them.
pub fn lvm_too_old(err: &str) -> bool {
    // autorewritten
    let ends = [
        "Unrecognised field: vg_systemid",
        "Unrecognised field: vg_lock_type",
        "unrecognized option '--foreign'",
        "unrecognized option '--shared'",
        "unrecognized option: foreign",
        "unrecognized option: shared",
    ];
    err.lines()
        .map(str::trim_end)
        .any(|l| ends.iter().any(|end| l.ends_with(end)))
}

/// The regular expression of exactly PATH, for an LVM filter.  LVM's
/// configuration takes one of two backslashes away inside a string, so one
/// of PATH's own (`dm_escaped`'s `\xNN`) is four.
pub fn regex_exact(path: &str) -> String {
    // autorewritten
    let mut regex = String::from("^");
    for c in path.chars() {
        if c == '\\' {
            regex.push_str(r"\\\\");
        } else {
            if ".^$|?*+()[]{}".contains(c) {
                regex.push('\\');
            }
            regex.push(c);
        }
    }
    regex.push('$');
    regex
}

/// A thin pool's metadata superblock (its first block): whether the
/// kernel's `needs_check` flag is set; None when it isn't one (the magic,
/// 27022010, at byte 32; the flags, bit 0 `needs_check`, at byte 4).
pub fn thin_needs_check(sb: &[u8]) -> Option<bool> {
    let magic = u64::from_le_bytes(sb.get(32..40)?.try_into().ok()?);
    let flags = u32::from_le_bytes(sb.get(4..8)?.try_into().ok()?);
    (magic == 27_022_010).then_some(flags & 1 != 0)
}

/// LVM's device-mapper name of VG/LV (each `-` doubled).
pub fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// The device's own ID in `btrfs inspect-internal dump-super`'s output.
pub fn btrfs_devid(out: &str) -> Option<u64> {
    out.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "dev_item.devid").then(|| w.next()?.parse().ok())?
    })
}

/// Whether its flags, in the same output, mark the btrfs as a seed device
/// (`btrfstune -S 1`).
pub fn btrfs_seeding(out: &str) -> bool {
    out.lines()
        .find_map(|l| {
            let mut w = l.split_whitespace();
            (w.next()? == "flags").then(|| w.next()?.strip_prefix("0x"))?
        })
        .and_then(|f| u64::from_str_radix(f, 16).ok())
        .is_some_and(|f| f & crate::probe::btrfs::SEEDING != 0)
}

/// Where the chunk tree's root block is, in the same output.
pub fn btrfs_chunk_root(out: &str) -> Option<&str> {
    out.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "chunk_root").then(|| w.next())?
    })
}

/// The devices of a btrfs in `btrfs inspect-internal dump-tree`'s output of
/// its chunk tree: each one's ID and the UUID of the btrfs it is of, for a
/// seed device another than the rest's.
pub fn btrfs_chunk_devs(out: &str) -> Vec<(u64, String)> {
    // autoreviewed: original kept
    let mut devs = Vec::new();
    let mut id = None;
    for l in out.lines() {
        let mut w = l.split_whitespace();
        match (w.next(), w.next()) {
            (Some("devid"), Some(n)) => id = n.parse().ok(),
            (Some("fsid"), Some(u)) => devs.extend(id.take().map(|i| (i, u.to_string()))),
            _ => {}
        }
    }
    devs
}

/// A pool `zpool import -d ...` finds: its name, numeric ID and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanPool {
    pub name: String,
    pub id: String,
    pub state: String,
    /// Its `status:` and `action:` lines, for a refusal.
    pub said: String,
}

/// The pools in TEXT, `zpool import`'s listing.  Only the first `id:` and
/// `state:` after a `pool:` line are that pool's: zpool prints them there,
/// and free text (a pool's comment) further down.  A name may end in a
/// blank, which is kept.
pub fn import_scan(text: &str) -> Vec<ScanPool> {
    // autoreviewed: original kept
    let mut out: Vec<ScanPool> = Vec::new();
    for l in text.lines() {
        let Some((k, v)) = l.trim_start().split_once(':') else {
            continue;
        };
        let name = v.strip_prefix(' ').unwrap_or(v);
        let v = v.trim();
        match k {
            "pool" => out.push(ScanPool {
                name: name.to_string(),
                id: String::new(),
                state: String::new(),
                said: String::new(),
            }),
            "id" => {
                if let Some(p) = out.last_mut().filter(|p| p.id.is_empty()) {
                    p.id = v.to_string();
                }
            }
            "state" => {
                if let Some(p) = out.last_mut().filter(|p| p.state.is_empty()) {
                    p.state = v.to_string();
                }
            }
            "status" | "action" => {
                if let Some(p) = out.last_mut() {
                    if !p.said.is_empty() {
                        p.said.push(' ');
                    }
                    p.said.push_str(v);
                }
            }
            _ => {}
        }
    }
    out
}

/// The vdevs `zpool status -P POOL` shows in another state than ONLINE
/// (UNAVAIL, REMOVED, FAULTED, OFFLINE, DEGRADED groups): name and state;
/// the pool's own row aside.
pub fn status_not_online(text: &str, pool: &str) -> Vec<(String, String)> {
    // autoreviewed: original kept
    let mut out = Vec::new();
    let mut inside = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("config:") {
            inside = true;
            continue;
        }
        if t.starts_with("errors:") {
            break;
        }
        if !inside {
            continue;
        }
        let mut w = t.split_whitespace();
        let (Some(name), Some(state)) = (w.next(), w.next()) else {
            continue;
        };
        if name == "NAME" || name == pool {
            continue;
        }
        if matches!(
            state,
            "UNAVAIL" | "REMOVED" | "FAULTED" | "OFFLINE" | "DEGRADED"
        ) {
            out.push((name.to_string(), state.to_string()));
        }
    }
    out
}

/// `zfs get -H -p -o name,property,value P1,P2 ...` as each dataset's
/// properties, in its order.
pub fn zfs_get(text: &str) -> Vec<(String, BTreeMap<String, String>)> {
    // autoreviewed: original kept
    let mut out: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [name, prop, value] = f.as_slice() else {
            continue;
        };
        match out.iter_mut().find(|(n, _)| n == name) {
            Some((_, m)) => {
                m.insert((*prop).to_string(), (*value).to_string());
            }
            None => out.push((
                (*name).to_string(),
                BTreeMap::from([((*prop).to_string(), (*value).to_string())]),
            )),
        }
    }
    out
}

/// `zfs list -H -o C1,C2...`'s rows (tab-separated).
pub fn tab_rows(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

/// A btrfs subvolume: ID, its parent UUID (`-` for none: not a snapshot),
/// its received UUID (`-` but for one that `btrfs receive` made: its parent is
/// then the one received before it) and its path from the top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subvol {
    pub id: u64,
    pub parent_uuid: String,
    pub received_uuid: String,
    pub path: String,
}

impl Subvol {
    /// Whether it lies where Timeshift, snapper or Nobara's updater keep their
    /// snapshots: writable ones too, a system that one took the place of, and
    /// what lies inside one of them.  Not inside one of MOUNTED, the
    /// subvolumes in use: openSUSE's running system is one of snapper's.
    pub fn in_snapshots_place(&self, mounted: &[String]) -> bool {
        let ends = self.path.match_indices('/').map(|(i, _)| &self.path[..i]);
        ends.filter(|dir| !mounted.iter().any(|m| m == dir))
            .chain([self.path.as_str()])
            .any(is_snapshots_place)
    }
}

fn is_snapshots_place(path: &str) -> bool {
    crate::load::shared::timeshift_name(path).is_some()
        || crate::load::shared::is_snappers(path)
        || crate::load::commands::nobara_job_path(path)
            .is_some_and(|(_, name)| matches!(name, "saved" | "root" | "displaced"))
}

/// `btrfs subvolume list -qR TOP`, lines like
/// `ID 256 gen 12 top level 5 parent_uuid - received_uuid - path @`.
pub fn subvol_list(text: &str) -> Vec<Subvol> {
    // autoreviewed: original kept
    text.lines()
        .filter_map(|l| {
            let (head, path) = l.split_once(" path ")?;
            let w: Vec<&str> = head.split_whitespace().collect();
            let id = w.get(1)?.parse().ok()?;
            let after = |key: &str| {
                let value = w.iter().position(|x| *x == key).and_then(|i| w.get(i + 1));
                value.map_or("-", |s| s).to_string()
            };
            Some(Subvol {
                id,
                parent_uuid: after("parent_uuid"),
                received_uuid: after("received_uuid"),
                path: path.to_string(),
            })
        })
        .collect()
}

/// `btrfs subvolume get-default TOP`: the default subvolume's ID (5 for
/// the top level, `ID 5 (FS_TREE)`).
pub fn get_default(text: &str) -> Option<u64> {
    let l = text.lines().next()?;
    l.strip_prefix("ID ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// fstab's options for a read-only mount of a btrfs line: its own
/// (`subvol=`, `subvolid=`, `compress=`...) less those that write, repair
/// or only matter read-write, plus `ro,rescue=nologreplay` (S1: the bare
/// `nologreplay` is gone from the stick's kernel).
pub fn btrfs_options(fstab: &str) -> String {
    // autoreviewed: original kept
    let mut out: Vec<&str> = fstab
        .split(',')
        .filter(|o| !o.is_empty())
        .filter(|o| {
            let k = o.split('=').next().unwrap_or(o);
            !(matches!(
                k,
                "rw" | "ro"
                    | "defaults"
                    | "auto"
                    | "noauto"
                    | "nofail"
                    | "user"
                    | "users"
                    | "nouser"
                    | "owner"
                    | "group"
                    | "_netdev"
                    | "comment"
                    | "clear_cache"
                    | "rescan_uuid_tree"
                    | "space_cache"
                    | "nospace_cache"
                    | "autodefrag"
                    | "noautodefrag"
                    | "commit"
                    | "flushoncommit"
                    | "noflushoncommit"
                    | "skip_balance"
                    | "discard"
                    | "nodiscard"
                    | "usebackuproot"
                    | "recovery"
                    | "rescue"
                    | "nologreplay"
                    | "degraded"
                    | "enospc_debug"
                    | "fatal_errors"
                    | "ssd_spread"
            ) || k.starts_with("x-")
                || k.starts_with("check_int"))
        })
        .collect();
    out.extend(["ro", "rescue=nologreplay"]);
    out.join(",")
}

/// Mount flags fstab gives any filesystem that the read-only mount keeps,
/// as the running system has them: they change nothing on the disk.
const KEEP_ANY: &[&str] = &[
    "noatime",
    "relatime",
    "strictatime",
    "nodiratime",
    "nodev",
    "nosuid",
    "noexec",
];

/// fstab options of FSTYPE that shape what is read (vfat's owner, modes,
/// name and time conversions; ext's ACLs and user xattrs; XFS's external
/// log and realtime devices) or show in the superblock's options as the
/// running system has them (`errors=`).
fn keep_for(fstype: &str) -> &'static [&'static str] {
    // autoreviewed: original kept
    match fstype {
        "vfat" => &[
            "uid",
            "gid",
            "umask",
            "fmask",
            "dmask",
            "allow_utime",
            "codepage",
            "iocharset",
            "utf8",
            "uni_xlate",
            "shortname",
            "nonumtail",
            "tz",
            "time_offset",
            "showexec",
            "quiet",
            "sys_immutable",
            "rodir",
            "dotsOK",
            "check",
            "errors",
        ],
        // Not noacl or nouser_xattr: on the read-only mount they would
        // hide ACLs and user xattrs the disk holds from the backup.
        "ext2" | "ext3" | "ext4" => &["errors", "acl", "user_xattr"],
        "xfs" => &["logdev", "rtdev", "nouuid"],
        _ => &[],
    }
}

/// fstab's options (FSTAB) for a read-only mount of a FSTYPE line that
/// replays no log: `fs_options_fat` without the installed kernel's FAT
/// defaults.
pub fn fs_options(fstype: &str, fstab: &str) -> String {
    fs_options_fat(fstype, fstab, None)
}

/// The installed kernel's defaults for a vfat mount whose fstab line
/// doesn't say (its config's CONFIG_FAT_DEFAULT_UTF8 and
/// CONFIG_FAT_DEFAULT_IOCHARSET): the stick's kernel has its own, which
/// can differ (Debian's and Alpine's utf8, Ubuntu's and the stick's not;
/// Alpine's iocharset ascii, the others' iso8859-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FatDefaults {
    pub utf8: bool,
    pub iocharset: Option<String>,
}

/// A kernel config's (TEXT, /boot/config-VERSION or
/// /usr/lib/modules/VERSION/config) FAT defaults; None when it builds no
/// vfat (no CONFIG_VFAT_FS) or isn't a kernel config.
pub fn fat_defaults(text: &str) -> Option<FatDefaults> {
    // autoreviewed: original kept
    let mut vfat = false;
    let mut utf8 = false;
    let mut iocharset = None;
    for l in text.lines().map(str::trim) {
        if let Some(v) = l.strip_prefix("CONFIG_VFAT_FS=") {
            vfat = v == "y" || v == "m";
        } else if l == "CONFIG_FAT_DEFAULT_UTF8=y" {
            utf8 = true;
        } else if let Some(v) = l.strip_prefix("CONFIG_FAT_DEFAULT_IOCHARSET=") {
            let v = v.trim_matches('"');
            if !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                iocharset = Some(v.to_string());
            }
        }
    }
    vfat.then_some(FatDefaults { utf8, iocharset })
}

/// fstab's options (FSTAB) for a read-only mount of a FSTYPE line that
/// replays no log: btrfs's `btrfs_options`; any other's `clean_options`
/// plus those of its own that shape what is read or how the mount shows
/// (`KEEP_ANY`, `keep_for`), so the tree and the dump read as on the
/// running system (S3: vfat's umask and utf8, ext4's errors= and noatime).
/// Whatever writes, repairs or only matters read-write is left out, and
/// so are what would hide what the disk holds (`noacl`, `nouser_xattr`)
/// or panic the stick (`errors=panic`).  A vfat line that doesn't say
/// gets the installed kernel's defaults (FAT, `fat_defaults`), as the
/// running system mounts it: `utf8` when it defaults to it, its
/// iocharset; without a config to read, `utf8` (most distributions'
/// kernels default to it, the stick's doesn't).  Without them a name
/// outside ASCII would read in the stick's way, not the running system's.
pub fn fs_options_fat(fstype: &str, fstab: &str, fat: Option<&FatDefaults>) -> String {
    // autoreviewed: original kept
    if fstype == "btrfs" {
        return btrfs_options(fstab);
    }
    let base = clean_options(fstype);
    let mut out: Vec<String> = base.split(',').map(str::to_string).collect();
    let keep = keep_for(fstype);
    for o in fstab.split(',').map(str::trim).filter(|o| !o.is_empty()) {
        let k = o.split('=').next().unwrap_or(o);
        // errors=panic would panic the stick on a damaged filesystem in
        // the middle of the backup; its read-only mount returns the error.
        if (KEEP_ANY.contains(&o) || keep.contains(&k))
            && o != "errors=panic"
            && !out.iter().any(|x| x == o)
        {
            out.push(o.to_string());
        }
    }
    if fstype == "vfat" {
        let says = |out: &[String], p: &str| {
            out.iter()
                .any(|o| o == p || o.starts_with(&format!("{p}=")))
        };
        if !says(&out, "utf8") && !says(&out, "uni_xlate") && fat.is_none_or(|f| f.utf8) {
            out.push("utf8".into());
        }
        if let Some(cs) = fat.and_then(|f| f.iocharset.as_deref()) {
            if !says(&out, "iocharset") {
                out.push(format!("iocharset={cs}"));
            }
        }
    }
    out.join(",")
}

/// The options a FSTYPE mount falls back to when the stick's kernel
/// refuses fstab's (OPTS, `fs_options`'): `clean_options`, and for vfat
/// the `utf8` OPTS asked for, so names outside ASCII still read as on the
/// running system (a codepage the stick lacks is what's dropped).
pub fn fallback_options(fstype: &str, opts: &str) -> String {
    // autoreviewed: original kept
    let clean = clean_options(fstype);
    let utf8 = fstype == "vfat"
        && opts.split(',').map(str::trim).any(|o| {
            o == "utf8"
                || (o.starts_with("utf8=") && !matches!(o, "utf8=0" | "utf8=no" | "utf8=false"))
        });
    if utf8 {
        format!("{clean},utf8")
    } else {
        clean.to_string()
    }
}

/// The options of a read-only mount that replays no log (S1): ext3/4
/// `noload`, XFS `norecovery`, btrfs `rescue=nologreplay`; else plain `ro`.
pub fn clean_options(fstype: &str) -> &'static str {
    match fstype {
        "ext3" | "ext4" => "ro,noload",
        "xfs" => "ro,norecovery",
        "btrfs" => "ro,rescue=nologreplay",
        _ => "ro",
    }
}

/// The name the kernel command line TEXT (a file of them: grub's
/// defaults, /etc/kernel/cmdline, a loader entry, grub.cfg) gives the LUKS
/// volume UUID: `rd.luks.name=UUID=NAME`, `luks.name=UUID=NAME`,
/// `cryptdevice=UUID=UUID:NAME`, or `cryptdm=NAME` beside
/// `cryptroot=UUID=UUID`.
pub fn cmdline_luks_name(text: &str, uuid: &str) -> Option<String> {
    // autoreviewed: original kept
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .filter(|w| !w.is_empty())
        .collect();
    let same = |u: &str| norm_uuid(u) == norm_uuid(uuid);
    for w in &words {
        for key in ["rd.luks.name=", "luks.name="] {
            if let Some((u, n)) = w.strip_prefix(key).and_then(|r| r.split_once('=')) {
                if same(u) && !n.is_empty() {
                    return Some(n.to_string());
                }
            }
        }
        if let Some(rest) = w.strip_prefix("cryptdevice=UUID=") {
            let mut p = rest.split(':');
            if let (Some(u), Some(n)) = (p.next(), p.next()) {
                if same(u) && !n.is_empty() {
                    return Some(n.to_string());
                }
            }
        }
    }
    let root = words
        .iter()
        .any(|w| w.strip_prefix("cryptroot=UUID=").is_some_and(same));
    if root {
        return words
            .iter()
            .find_map(|w| w.strip_prefix("cryptdm="))
            .filter(|n| !n.is_empty())
            .map(str::to_string);
    }
    None
}

/// TEXT, a file of kernel command lines, without its comments: from a `#`
/// that starts a word to the line's end.
pub fn uncommented(text: &str) -> String {
    // autoreviewed: original kept
    let mut out = String::new();
    for l in text.lines() {
        let mut last = ' ';
        for c in l.chars() {
            if c == '#' && last.is_whitespace() {
                break;
            }
            out.push(c);
            last = c;
        }
        out.push('\n');
    }
    out
}

/// The (DEVICE, NAME) of each `cryptdevice=DEVICE:NAME[:OPTIONS]` (Arch's
/// encrypt hook) and of each `cryptroot=DEVICE` with a `cryptdm=NAME` on its
/// line (Alpine's initramfs) in the kernel command lines TEXT: what the LUKS
/// volume `/` is on is opened as.
pub fn cmdline_crypt_root(text: &str) -> Vec<(String, String)> {
    // autoreviewed: original kept
    let text = text.replace("\\\n", " ");
    let mut out = Vec::new();
    for l in text.lines() {
        let words: Vec<&str> = l
            .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .collect();
        for w in &words {
            if let Some((dev, rest)) = w
                .strip_prefix("cryptdevice=")
                .and_then(|r| r.split_once(':'))
            {
                out.push((dev, rest.split(':').next().unwrap_or_default()));
            }
        }
        let value = |key: &str| words.iter().find_map(|w| w.strip_prefix(key));
        if let (Some(dev), Some(name)) = (value("cryptroot="), value("cryptdm=")) {
            out.push((dev, name));
        }
    }
    out.into_iter()
        .filter(|(dev, name)| !dev.is_empty() && !name.is_empty())
        .map(|(dev, name)| (dev.to_string(), name.to_string()))
        .collect()
}

/// The `root=` of the kernel command line TEXT: the last, as the kernel
/// takes it.
pub fn cmdline_root(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .rev()
        .find_map(|w| w.strip_prefix("root="))
        .map(str::to_string)
}

/// A btrfs subvolume a kernel command line boots as `/`:
/// `rootflags=subvol=PATH` (PATH from the top level, without its leading
/// `/`) or `rootflags=subvolid=ID`, with the line's `root=` when it has
/// one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootSubvol {
    pub root: Option<String>,
    pub subvol: Option<String>,
    pub subvolid: Option<u64>,
}

/// Each line of TEXT (grub.cfg, a loader entry, /etc/kernel/cmdline,
/// grub's defaults) whose `rootflags=` names a subvolume.  A line with
/// `subvolid=` is taken by its ID, as the kernel does.
pub fn cmdline_root_subvols(text: &str) -> Vec<BootSubvol> {
    // autoreviewed: original kept
    let mut out = Vec::new();
    for l in text.lines() {
        let words: Vec<&str> = l
            .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .filter(|w| !w.is_empty())
            .collect();
        let Some(flags) = words
            .iter()
            .rev()
            .find_map(|w| w.strip_prefix("rootflags="))
        else {
            continue;
        };
        let mut b = BootSubvol {
            root: words
                .iter()
                .rev()
                .find_map(|w| w.strip_prefix("root="))
                .map(str::to_string),
            subvol: None,
            subvolid: None,
        };
        for o in flags.split(',') {
            if let Some(p) = o.strip_prefix("subvol=") {
                b.subvol = Some(p.trim_start_matches('/').to_string());
            } else if let Some(i) = o.strip_prefix("subvolid=") {
                b.subvolid = i.parse().ok();
            }
        }
        if b.subvol.is_some() || b.subvolid.is_some() {
            out.push(b);
        }
    }
    out
}

/// The default menu entry's root label (`vos-a` or `vos-b`) in `ABRoot`'s
/// `grub.cfg` on `vos-boot`: `set default=N`, then the Nth `menuentry`'s
/// `configfile` line.
pub fn abroot_present(grub_cfg: &str) -> Option<String> {
    // autoreviewed: original kept
    let def: usize = grub_cfg
        .lines()
        .find_map(|l| l.trim().strip_prefix("set default="))
        .map(|v| v.trim_matches(|c| c == '"' || c == '\''))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut entry = 0usize;
    let mut seen = false;
    for l in grub_cfg.lines() {
        let t = l.trim_start();
        if t.starts_with("menuentry ") || t.starts_with("menuentry\t") {
            entry += 1;
            seen = true;
            continue;
        }
        if seen && entry == def + 1 && t.contains("configfile") {
            for lab in ["vos-a", "vos-b"] {
                if t.contains(lab) {
                    return Some(lab.to_string());
                }
            }
        }
    }
    None
}

/// A /dev/disk/by-* link's name decoded: udev writes each byte outside its
/// safe set as `\xNN` (a space `\x20`, a quote `\x22`, a slash `\x2f`).
pub fn unhex_udev(name: &str) -> String {
    // autoreviewed: original kept
    let b = name.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'x') {
            if let Some(v) = b
                .get(i + 2..i + 4)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether fstab's SPEC names a block device, here or not: a path in /dev
/// or a tag (UUID=X, PARTLABEL=X, ID=X).  An image file, a share
/// (`host:/path`) or `none` names none.
pub fn names_device(spec: &str) -> bool {
    spec.starts_with("/dev/")
        || spec
            .split_once('=')
            .is_some_and(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_uppercase()))
}

/// What mergerfs's SPEC pools (`/d1:/d2=RO:/mnt/disk*`): each directory or
/// pattern without its mode, and the directory that is to be there, for a
/// pattern the one its matches are under.
pub fn mergerfs_branches(spec: &str) -> Vec<(&str, &str)> {
    // autoreviewed: original kept
    let mode = |m: &str| ["RW", "RO", "NC"].iter().any(|x| m.starts_with(x));
    spec.split(':')
        .map(|b| match b.rsplit_once('=') {
            Some((dir, m)) if mode(m) => dir,
            _ => b,
        })
        .map(|b| match b.find(['*', '?', '[']) {
            Some(i) => (b, b[..i].rfind('/').map_or("", |s| &b[..=s])),
            None => (b, b),
        })
        .collect()
}

/// udev's link to the device fstab's SPEC names: /dev/disk/by-uuid/X for
/// UUID=X or UUID="X" (LABEL, PARTUUID and PARTLABEL likewise), any other
/// SPEC as it is.
pub fn udev_link(spec: &str) -> String {
    // autoreviewed: original kept
    for (key, dir) in [
        ("UUID=", "by-uuid"),
        ("LABEL=", "by-label"),
        ("PARTUUID=", "by-partuuid"),
        ("PARTLABEL=", "by-partlabel"),
    ] {
        if let Some(v) = spec.strip_prefix(key) {
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .unwrap_or(v);
            return format!("/dev/disk/{dir}/{}", crate::report::udev_encode(v));
        }
    }
    spec.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
        of.iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect()
    }

    fn map(of: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs(of).into_iter().collect()
    }

    // Block devices and mdadm.

    #[test]
    fn lsblk_tree_flattens_once_each() {
        // autorewritten
        let tree = r#"{"blockdevices":[
 {"name":"/dev/vda","kname":"vda","type":"disk","fstype":null,"ro":false,"maj:min":"252:0","mountpoints":[null],"serial":"S1 ",
  "children":[{"name":"/dev/vda1","kname":"vda1","type":"part","fstype":"linux_raid_member","ro":"0","maj:min":"252:1","mountpoints":[null],
     "children":[{"name":"/dev/md127","kname":"md127","type":"raid1","fstype":"ext4","uuid":"u","ro":true,"mountpoints":["/mnt/x"],
        "children":[{"name":"/dev/md127p1"}]}]}]},
 {"name":"/dev/vdb","kname":"vdb","type":"disk","ro":"true","children":[{"name":"/dev/vdb1","kname":"vdb1","type":"part","fstype":"linux_raid_member",
     "children":[{"name":"/dev/md127","kname":"md127","type":"raid1","fstype":"ext4",
        "children":[{"name":"/dev/md127p1"},{"name":"/dev/md127p2"}]}]}]}]}"#;
        let devs = lsblk(tree).unwrap();
        let names: Vec<&str> = devs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "/dev/vda",
                "/dev/vda1",
                "/dev/md127",
                "/dev/md127p1",
                "/dev/vdb",
                "/dev/vdb1",
                "/dev/md127p2",
            ]
        );
        assert_eq!(devs[0].serial, "S1");
        assert!(!devs[0].ro && !devs[1].ro && devs[2].ro && devs[4].ro);
        assert_eq!(devs[0].mountpoints, Vec::<String>::new());
        assert_eq!(devs[1].children, ["/dev/md127"]);
        // The array keeps what its first sight said, and has the holders of both.
        assert_eq!(devs[2].uuid, "u");
        assert_eq!(devs[2].mountpoints, ["/mnt/x"]);
        assert_eq!(devs[2].children, ["/dev/md127p1", "/dev/md127p2"]);
    }

    #[test]
    fn lsblk_fields_go_where_they_belong() {
        // autorewritten
        let tree = r#"{"blockdevices":[{"name":"/dev/a","kname":"b","type":"part","fstype":"vfat",
            "fsver":"FAT32","uuid":"U-1","label":"L","partuuid":"P-1","partlabel":"PL","parttype":"0xEF",
            "serial":7,"ro":1,"maj:min":"8:1","mountpoint":"/old"}]}"#;
        let esp = Dev {
            name: "/dev/a".into(),
            kname: "b".into(),
            ty: "part".into(),
            fstype: "vfat".into(),
            fsver: "FAT32".into(),
            uuid: "U-1".into(),
            label: "L".into(),
            partuuid: "P-1".into(),
            partlabel: "PL".into(),
            parttype: "0xef".into(),
            serial: "7".into(),
            ro: true,
            majmin: "8:1".into(),
            mountpoints: vec!["/old".into()],
            children: vec![],
        };
        assert_eq!(lsblk(tree).unwrap(), [esp]);
        assert_eq!(lsblk(r#"{"blockdevices":[]}"#), Some(vec![]));
        assert_eq!(lsblk("{}"), None);
        assert_eq!(lsblk("lsblk: not a block device"), None);
    }

    /// Real `lsblk -J -p -o NAME,KNAME,TYPE` (util-linux 2.41): KNAME is a
    /// path too, and the kernel name is kept bare.
    #[test]
    fn lsblk_p_knames_are_bare() {
        // autorewritten
        let tree = r#"{
   "blockdevices": [
      {
         "name": "/dev/sda",
         "kname": "/dev/sda",
         "type": "disk",
         "children": [
            {
               "name": "/dev/sda3",
               "kname": "/dev/sda3",
               "type": "part",
               "children": [
                  {
                     "name": "/dev/mapper/luks-x",
                     "kname": "/dev/dm-0",
                     "type": "crypt"
                  }
               ]
            }
         ]
      },{
         "name": "/dev/nvme0n1",
         "kname": "/dev/nvme0n1",
         "type": "disk"
      }
   ]
}"#;
        let devs = lsblk(tree).unwrap();
        let knames: Vec<&str> = devs.iter().map(|d| d.kname.as_str()).collect();
        assert_eq!(knames, ["sda", "sda3", "dm-0", "nvme0n1"]);
        assert_eq!(devs[2].name, "/dev/mapper/luks-x");
    }

    #[test]
    fn disks_under_a_device() {
        // autorewritten
        // An LV over two disks, as lsblk -s's inverse tree: the disks by
        // kernel name, sorted, each once.
        let tree = r#"{"blockdevices":[{"name":"/dev/mapper/vg0-root","kname":"/dev/dm-1","type":"lvm","children":[
            {"name":"/dev/sdb1","kname":"/dev/sdb1","type":"part",
             "children":[{"name":"/dev/sdb","kname":"/dev/sdb","type":"disk"}]},
            {"name":"/dev/sda3","kname":"/dev/sda3","type":"part",
             "children":[{"name":"/dev/sda","kname":"/dev/sda","type":"disk"},
                         {"name":"/dev/again","kname":"/dev/sda","type":"disk"}]}]}]}"#;
        assert_eq!(disks_under(tree).unwrap(), ["sda", "sdb"]);
        assert_eq!(disks_under(""), None);
    }

    #[test]
    fn esp_is_a_vfat_partition_of_its_type() {
        // autorewritten
        let esp = |ty: &str, fstype: &str, parttype: &str| {
            let dev = Dev {
                ty: ty.into(),
                fstype: fstype.into(),
                parttype: parttype.into(),
                ..Dev::default()
            };
            dev.is_esp()
        };
        let gpt = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
        assert!(esp("part", "vfat", gpt));
        assert!(esp("part", "vfat", "0xef"));
        assert!(!esp("disk", "vfat", gpt));
        assert!(!esp("part", "ext4", gpt));
        assert!(!esp("part", "vfat", "0xc"));
    }

    #[test]
    fn partition_numbers() {
        // autorewritten
        for (kname, number) in [
            ("sda2", Some(2)),
            ("sdp11", Some(11)),
            ("vda1", Some(1)),
            ("hdc3", Some(3)),
            ("xvda4", Some(4)),
            ("nvme0n1p3", Some(3)),
            ("mmcblk0p1", Some(1)),
            ("md0p2", Some(2)),
            ("sda", None),
            ("nvme0n1", None),
            ("mmcblk0", None),
            ("md127", None),
            ("dm-0", None),
            ("loop0p", None),
            ("p1", None),
            ("sda4294967296", None),
        ] {
            assert_eq!(partition_number(kname), number, "{kname}");
        }
    }

    #[test]
    fn mdadm_outputs() {
        // autorewritten
        assert_eq!(
            export("MD_LEVEL=raid1\nno pair\n MD_NAME = h:a=b \n"),
            map(&[("MD_LEVEL", "raid1"), ("MD_NAME", "h:a=b")])
        );
        for (said, events) in [
            ("  Magic : 7\n   Events : 1234\n", Some(1234)),
            ("         Events : 0.42\n", Some(42)),
            ("Events : ?\nEvents : 5\n", Some(5)),
            ("Old Events : 3\n", None),
        ] {
            assert_eq!(examine_events(said), events, "{said}");
        }
        assert_eq!(norm_uuid("0A:1b-2C"), "0a1b2c");
    }

    #[test]
    fn mdadm_conf_array_lines() {
        // autorewritten
        let conf = "# mdadm.conf
ARRAY /dev/md/root metadata=1.2 name=h:root
# between, and a blank line

   UUID=aa:bb:cc:dd
ARRAY /dev/md0 UUID=11:22:33:44 # the UUID=0 of old
ARRAY <ignore> UUID=x
ARRAY /dev/md1 name=h:1
MAILADDR /dev/x UUID=y
ARRAY /dev/md2
\tuuid=5
";
        assert_eq!(
            mdadm_conf_arrays(conf),
            pairs(&[
                ("/dev/md/root", "aa:bb:cc:dd"),
                ("/dev/md0", "11:22:33:44"),
                ("/dev/md2", "5"),
            ])
        );
        // Nothing before it to go on with.
        assert_eq!(
            mdadm_conf_arrays(" ARRAY /dev/md0 UUID=1"),
            pairs(&[("/dev/md0", "1")])
        );
    }

    // LUKS.

    #[test]
    fn luks2_reencryption() {
        // autorewritten
        let json = |requirement: &str, flags: &str| {
            format!(
                r#"{{"segments":{{"0":{{"type":"crypt"}},"1":{{"type":"crypt","flags":[{flags}]}},"2":{{"type":"crypt","flags":["backup-final"]}}}},"config":{{"requirements":{{"mandatory":[{requirement}]}}}}}}"#
            )
        };
        let online = r#""online-reencrypt-v2""#;
        let halfway = r#""in-reencryption""#;
        assert!(luks2_reencrypt_crashed(&json(online, halfway)));
        // Paused, and one with no requirement (cryptsetup sees none then).
        assert!(!luks2_reencrypt_crashed(&json(online, "")));
        assert!(!luks2_reencrypt_crashed(&json("", halfway)));
        assert!(!luks2_reencrypt_crashed(&json(r#""other""#, halfway)));
        assert!(!luks2_reencrypt_crashed(r#"{"segments":{}}"#));
        assert!(!luks2_reencrypt_crashed("no JSON"));
    }

    #[test]
    fn luks2_integrity_segments() {
        // autorewritten
        for (segment, integrity) in [
            (r#"{"type":"crypt","encryption":"aes-xts-plain64"}"#, false),
            (r#"{"type":"crypt","integrity":null}"#, false),
            (
                r#"{"type":"crypt","integrity":{"type":"hmac(sha256)","journal_encryption":"none"}}"#,
                true,
            ),
        ] {
            let json = format!(r#"{{"segments":{{"0":{{}},"1":{segment}}}}}"#);
            assert_eq!(luks2_integrity(&json), integrity, "{json}");
        }
        assert!(!luks2_integrity("no JSON"));
    }

    #[test]
    fn luks2_tokens_tell_machine_slots() {
        // autorewritten
        let slots = luks2_keyslots(
            r#"{"keyslots":{"0":{},"10":{},"1":{},"2":{}},"tokens":{
                "0":{"type":"systemd-tpm2","keyslots":["1",2]},
                "1":{"type":"systemd-recovery","keyslots":["10","2","7"]},
                "2":{"keyslots":["2"]}}}"#,
        );
        let slots = slots.unwrap();
        assert_eq!(slots.all, ["0", "1", "2", "10"]);
        assert_eq!(slots.typable, ["0", "10"]);
        let types = |of: &[&str]| -> Vec<String> { of.iter().map(ToString::to_string).collect() };
        assert_eq!(
            slots.machine,
            [
                ("1".to_string(), types(&["systemd-tpm2"])),
                (
                    "2".to_string(),
                    types(&["systemd-tpm2", "systemd-recovery", "?"])
                ),
            ]
        );
        for ty in ["systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis"] {
            let json = format!(
                r#"{{"keyslots":{{"1":{{}}}},"tokens":{{"0":{{"type":"{ty}","keyslots":["1"]}}}}}}"#
            );
            let slots = luks2_keyslots(&json).unwrap();
            assert_eq!(slots.typable, Vec::<String>::new(), "{ty}");
            assert_eq!(slots.machine, [("1".to_string(), types(&[ty]))]);
        }
        assert_eq!(luks2_keyslots("{}"), Some(Keyslots::default()));
        assert_eq!(luks2_keyslots("no JSON"), None);
    }

    #[test]
    fn luks1_dump_text() {
        let dump = "LUKS header information for /dev/vda5\n\nVersion:       \t1\nPayload offset:\t4096\nKey Slot 0: ENABLED\n\tIterations: 1\nKey Slot 1: DISABLED\nKey Slot 2: ENABLED\n";
        assert_eq!(
            luks1_dump(dump),
            (vec!["0".to_string(), "2".to_string()], Some(4096))
        );
        assert_eq!(luks1_dump(""), (vec![], None));
    }

    #[test]
    fn luksmeta_slots_of_clevis() {
        // autorewritten
        const HEADER: usize = 16 + 8 * 32;
        let mut gap = vec![0u8; 8192 + HEADER];
        assert_eq!(luksmeta_clevis(&gap), None);
        gap[8192..8200].copy_from_slice(b"LUKSMETA");
        assert_eq!(luksmeta_clevis(&gap), Some(vec![]));
        for slot in [2, 7] {
            let at = 8192 + 16 + slot * 32;
            gap[at..at + 16].copy_from_slice(&CLEVIS_UUID);
        }
        assert_eq!(
            luksmeta_clevis(&gap),
            Some(vec!["2".to_string(), "7".to_string()])
        );
        // 4 KiB in is the first place it can be at.
        assert_eq!(luksmeta_clevis(&gap[4096..]), luksmeta_clevis(&gap));
        // Cut short, not at a 4 KiB boundary, and where LUKS1's header is.
        assert_eq!(luksmeta_clevis(&gap[..8192 + HEADER - 1]), None);
        assert_eq!(luksmeta_clevis(&gap[512..]), None);
        assert_eq!(luksmeta_clevis(&gap[8192..]), None);
    }

    // LVM.

    #[test]
    fn lvm_reports() {
        // autorewritten
        let lvs = r#"{"report":[{"lv":[{"vg_name":" vg ","lv_name":"[pool_tmeta]","thin_id":null}]},{"lv":[{"vg_name":"vg","lv_name":"root","thin_id":1}]}],"log":[]}"#;
        assert_eq!(
            lvm_report(lvs, "lv").unwrap(),
            [
                map(&[
                    ("vg_name", "vg"),
                    ("lv_name", "[pool_tmeta]"),
                    ("thin_id", "")
                ]),
                map(&[("vg_name", "vg"), ("lv_name", "root"), ("thin_id", "1")]),
            ]
        );
        let empty = lvm_report(r#"{"report":[{"lv":[]}]}"#, "lv");
        assert_eq!(empty, Ok(vec![]));
        for (text, why) in [
            (lvs, r#"no "vg" list in it"#),
            (
                r#"{"report":[{"vg":["x"]}]}"#,
                r#"a "vg" row that is no object"#,
            ),
            ("", "unexpected end at byte 0"),
        ] {
            assert_eq!(lvm_report(text, "vg"), Err(why.to_string()));
        }
        // A PV on a mapping whose name device-mapper escapes, as LVM
        // 2.03.31 prints it, and as LVM does since 2.03.33.
        let pvs = r#"{"report":[{"pv":[{"pv_name":"/dev/mapper/donn\xc3\xa9es", "vg_name":""}]}],"log":[]}"#;
        for text in [pvs, &pvs.replace('\\', r"\\")] {
            let rows = lvm_report(text, "pv").unwrap();
            assert_eq!(rows[0]["pv_name"], r"/dev/mapper/donn\xc3\xa9es");
        }
    }

    #[test]
    fn lvm_names() {
        assert_eq!(dm_name("my-vg", "thin-pool"), "my--vg-thin--pool");
        for (path, regex) in [
            ("/dev/mapper/a.b", r"^/dev/mapper/a\.b$"),
            (r"/dev/mapper/a\x20b", r"^/dev/mapper/a\\\\x20b$"),
            (".^$|?*+()[]{}", r"^\.\^\$\|\?\*\+\(\)\[\]\{\}$"),
        ] {
            assert_eq!(regex_exact(path), regex);
        }
    }

    #[test]
    fn lvm_exported_and_too_old() {
        // autorewritten
        for (attr, exported) in [("wzx-n-", true), ("wz--n-", false), ("xx", false)] {
            assert_eq!(vg_exported(&map(&[("vg_attr", attr)])), exported, "{attr}");
        }
        assert!(!vg_exported(&map(&[])));

        for end in [
            "Unrecognised field: vg_systemid",
            "Unrecognised field: vg_lock_type",
            "unrecognized option '--foreign'",
            "unrecognized option '--shared'",
            "unrecognized option: foreign",
            "unrecognized option: shared",
        ] {
            assert!(
                lvm_too_old(&format!("a warning\n  pvs: {end} \nmore")),
                "{end}"
            );
            assert!(!lvm_too_old(&format!("{end}, or not")), "{end}");
        }
    }

    #[test]
    fn thin_superblock_flags() {
        // autorewritten
        let mut sb = vec![0u8; 4096];
        assert_eq!(thin_needs_check(&sb), None);
        sb[32..40].copy_from_slice(&27_022_010u64.to_le_bytes());
        assert_eq!(thin_needs_check(&sb), Some(false));
        sb[4] = 2;
        assert_eq!(thin_needs_check(&sb), Some(false));
        sb[4] = 1;
        assert_eq!(thin_needs_check(&sb), Some(true));
        assert_eq!(thin_needs_check(&sb[..40]), Some(true));
        assert_eq!(thin_needs_check(&sb[..39]), None);
    }

    // ZFS and btrfs.

    #[test]
    fn zpool_import_listing() {
        // autorewritten
        let pool = |name: &str, id: &str, state: &str, said: &str| ScanPool {
            name: name.into(),
            id: id.into(),
            state: state.into(),
            said: said.into(),
        };
        let scan = "   pool: rpool\n     id: 123\n  state: DEGRADED\n status: One or more devices are missing.\n action: The pool can be imported: it lacks a device.\n config:\n\n\trpool  DEGRADED\n\t  mirror-0  DEGRADED\ncomment: x\n  state: of the art\n     id: 9\n   pool: my pool \n     id: 7\n  state: ONLINE\n";
        assert_eq!(
            import_scan(scan),
            [
                pool(
                    "rpool",
                    "123",
                    "DEGRADED",
                    "One or more devices are missing. The pool can be imported: it lacks a device."
                ),
                pool("my pool ", "7", "ONLINE", ""),
            ]
        );
        assert_eq!(import_scan("no pools available to import\n"), []);
        // Nothing before the first pool is its own.
        assert_eq!(import_scan("id: 1\npool: p\n"), [pool("p", "", "", "")]);
    }

    #[test]
    fn zpool_status_vdevs() {
        // autorewritten
        let status = "  pool: rpool\n state: DEGRADED\nstatus: x DEGRADED\n  scan: resilvered OFFLINE\nconfig:\n\n\tNAME          STATE     READ WRITE CKSUM\n\trpool         DEGRADED     0     0     0\n\t  mirror-0    DEGRADED     0     0     0\n\t    /dev/vda3 ONLINE       0     0     0\n\t    1234567   UNAVAIL      0     0     0  was /dev/vdb3\n\t    a REMOVED\n\t    b FAULTED\n\t    c OFFLINE\n\nerrors: No known data errors\nd UNAVAIL\n";
        assert_eq!(
            status_not_online(status, "rpool"),
            pairs(&[
                ("mirror-0", "DEGRADED"),
                ("1234567", "UNAVAIL"),
                ("a", "REMOVED"),
                ("b", "FAULTED"),
                ("c", "OFFLINE"),
            ])
        );
        assert_eq!(status_not_online("scan: x\na UNAVAIL\n", "rpool"), []);
    }

    #[test]
    fn zfs_rows() {
        // autorewritten
        let got = "z\tmounted\tyes\na b\tmounted\tno\nz\tcanmount\ton\nwarning: x\nz\tmounted\t -\nz\ta\tb\tc\n";
        assert_eq!(
            zfs_get(got),
            [
                (
                    "z".to_string(),
                    map(&[("mounted", " -"), ("canmount", "on")])
                ),
                ("a b".to_string(), map(&[("mounted", "no")])),
            ]
        );
        assert_eq!(
            tab_rows("a\t\tb c\n\n \n"),
            [vec!["a", "", "b c"], vec![" "]]
        );
    }

    #[test]
    fn btrfs_superblock_dumps() {
        let dump = "chunk_root_level\t0\nchunk_root\t\t22020096\nflags\t\t\t0x100000001\n\t\t\t( WRITTEN |\n\t\t\t  SEEDING )\ndev_item.uuid\t\tu\ndev_item.devid\t\t3\n";
        assert_eq!(btrfs_devid(dump), Some(3));
        assert_eq!(btrfs_chunk_root(dump), Some("22020096"));
        assert!(btrfs_seeding(dump));
        assert!(!btrfs_seeding("flags\t0x1\n"));
        assert!(!btrfs_seeding("incompat_flags\t0x100000000\n"));
        assert_eq!(btrfs_devid("devid 3\n"), None);
        assert_eq!(btrfs_chunk_root("chunk_root_level 0\n"), None);
    }

    #[test]
    fn btrfs_chunk_tree_devices() {
        let dump = "\tdevid 1 total_bytes 10\n\t\tuuid x\n\t\tfsid aa\n\tdevid 2 total_bytes 10\n\t\tfsid bb\n\t\tfsid cc\n";
        assert_eq!(
            btrfs_chunk_devs(dump),
            [(1, "aa".to_string()), (2, "bb".to_string())]
        );
    }

    #[test]
    fn btrfs_subvolumes() {
        // autorewritten
        let subvol = |id: u64, parent_uuid: &str, path: &str| Subvol {
            id,
            parent_uuid: parent_uuid.into(),
            received_uuid: "-".into(),
            path: path.into(),
        };
        let list = "ID 256 gen 30 top level 5 parent_uuid - path @\nID 257 gen 31 top level 5 path a path b \nno subvolume\nID 300 gen 40 top level 256 parent_uuid 1a2b path @/.snapshots/1/snapshot\n";
        assert_eq!(
            subvol_list(list),
            [
                subvol(256, "-", "@"),
                subvol(257, "-", "a path b "),
                subvol(300, "1a2b", "@/.snapshots/1/snapshot"),
            ]
        );
        let received =
            subvol_list("ID 9 gen 9 top level 5 parent_uuid 1a2b received_uuid 3c4d path b\n");
        assert_eq!(
            (
                received[0].parent_uuid.as_str(),
                received[0].received_uuid.as_str()
            ),
            ("1a2b", "3c4d")
        );
        // openSUSE's running system is one of snapper's: what is in it isn't in a snapshot.
        let inside = subvol(301, "-", "@/.snapshots/1/snapshot/home");
        assert!(inside.in_snapshots_place(&["@/.snapshots/2/snapshot".into()]));
        assert!(!inside.in_snapshots_place(&["@/.snapshots/1/snapshot".into()]));
        assert!(!subvol(302, "-", "@/home").in_snapshots_place(&[]));
        assert_eq!(get_default("ID 5 (FS_TREE)\n"), Some(5));
        assert_eq!(get_default("ID 256 gen 9 top level 5 path @\n"), Some(256));
        assert_eq!(get_default("ERROR: x\nID 5 (FS_TREE)\n"), None);
    }

    // Mount options.

    #[test]
    fn btrfs_mount_options() {
        // autorewritten
        let clean = "ro,rescue=nologreplay";
        assert_eq!(
            btrfs_options(
                "defaults,noatime,subvol=@,compress=zstd:1,space_cache=v2,x-systemd.device-timeout=0,discard=async"
            ),
            format!("noatime,subvol=@,compress=zstd:1,{clean}")
        );
        for gone in "rw ro defaults auto noauto nofail user users nouser owner group _netdev \
            comment clear_cache rescan_uuid_tree space_cache nospace_cache autodefrag \
            noautodefrag commit flushoncommit noflushoncommit skip_balance discard nodiscard \
            usebackuproot recovery rescue nologreplay degraded enospc_debug fatal_errors \
            ssd_spread x-a check_int check_int_data"
            .split_whitespace()
        {
            assert_eq!(
                btrfs_options(&format!("{gone},,{gone}=1=2")),
                clean,
                "{gone}"
            );
        }
        assert_eq!(
            btrfs_options("ssd,subvolid=5,X-a"),
            format!("ssd,subvolid=5,X-a,{clean}")
        );
    }

    #[test]
    fn fstab_options_kept_and_left_out() {
        // autorewritten
        for (fstype, fstab, options) in [
            (
                "ext4",
                "defaults, noatime ,errors=remount-ro,,data=journal,noatime",
                "ro,noload,noatime,errors=remount-ro",
            ),
            ("ext4", "errors=panic,noacl,nouser_xattr", "ro,noload"),
            ("ext2", "errors=continue", "ro,errors=continue"),
            ("ext3", "acl,user_xattr,uid=1", "ro,noload,acl,user_xattr"),
            (
                "xfs",
                "logdev=/dev/a,rtdev=/dev/b,nouuid,noatime=1,acl",
                "ro,norecovery,logdev=/dev/a,rtdev=/dev/b,nouuid",
            ),
            (
                "f2fs",
                "rw,noatime,relatime,strictatime,nodiratime,nodev,nosuid,noexec,errors=x",
                "ro,noatime,relatime,strictatime,nodiratime,nodev,nosuid,noexec",
            ),
            ("vfat", "uid=1,uid=2,flush", "ro,uid=1,uid=2,utf8"),
            ("vfat", "uni_xlate", "ro,uni_xlate"),
            ("btrfs", "noatime,rw", "noatime,ro,rescue=nologreplay"),
        ] {
            assert_eq!(fs_options(fstype, fstab), options, "{fstype} {fstab}");
        }
        for kept in "uid gid umask fmask dmask allow_utime codepage iocharset utf8 uni_xlate \
            shortname nonumtail tz time_offset showexec quiet sys_immutable rodir dotsOK check \
            errors"
            .split_whitespace()
        {
            let fstab = format!("{kept}=1,utf8=0");
            assert!(
                fs_options("vfat", &fstab).starts_with(&format!("ro,{kept}=1")),
                "{kept}"
            );
        }
    }

    #[test]
    fn installed_kernels_fat_defaults() {
        // autorewritten
        let defaults = |utf8: bool, iocharset: Option<&str>| FatDefaults {
            utf8,
            iocharset: iocharset.map(str::to_string),
        };
        for (config, fat) in [
            (
                "CONFIG_VFAT_FS=m\nCONFIG_FAT_DEFAULT_IOCHARSET=\"iso8859-1\"\nCONFIG_FAT_DEFAULT_UTF8=y\n",
                Some(defaults(true, Some("iso8859-1"))),
            ),
            (
                " CONFIG_VFAT_FS=y\n# CONFIG_FAT_DEFAULT_UTF8 is not set\nCONFIG_FAT_DEFAULT_IOCHARSET=\"a_b\"\nCONFIG_FAT_DEFAULT_IOCHARSET=\"\"\n",
                Some(defaults(false, Some("a_b"))),
            ),
            (
                "CONFIG_VFAT_FS=y\nCONFIG_FAT_DEFAULT_IOCHARSET=\"x,y\"\n",
                Some(defaults(false, None)),
            ),
            ("CONFIG_VFAT_FS=n\nCONFIG_FAT_DEFAULT_UTF8=y\n", None),
            ("# CONFIG_VFAT_FS is not set\n", None),
        ] {
            assert_eq!(fat_defaults(config), fat, "{config}");
        }

        let (alpine, ubuntu) = (defaults(true, Some("ascii")), defaults(false, None));
        for (fstab, fat, options) in [
            ("", Some(&alpine), "ro,utf8,iocharset=ascii"),
            ("", Some(&ubuntu), "ro"),
            ("", None, "ro,utf8"),
            ("utf8", Some(&ubuntu), "ro,utf8"),
            (
                "utf8=0,iocharset=koi8-r",
                Some(&alpine),
                "ro,utf8=0,iocharset=koi8-r",
            ),
            (
                "uni_xlate=1",
                Some(&alpine),
                "ro,uni_xlate=1,iocharset=ascii",
            ),
        ] {
            assert_eq!(fs_options_fat("vfat", fstab, fat), options, "{fstab}");
        }
        assert_eq!(fs_options_fat("ext2", "", Some(&alpine)), "ro");
    }

    #[test]
    fn options_when_the_kernel_refuses_fstabs() {
        // autorewritten
        for (fstype, clean) in [
            ("ext2", "ro"),
            ("ext3", "ro,noload"),
            ("ext4", "ro,noload"),
            ("xfs", "ro,norecovery"),
            ("btrfs", "ro,rescue=nologreplay"),
            ("vfat", "ro"),
        ] {
            assert_eq!(clean_options(fstype), clean);
            assert_eq!(fallback_options(fstype, "ro,codepage=850"), clean);
        }
        assert_eq!(fallback_options("xfs", "utf8"), "ro,norecovery");
        for (opts, fallback) in [
            ("ro, utf8 ", "ro,utf8"),
            ("ro,utf8=1", "ro,utf8"),
            ("ro,utf8=0", "ro"),
            ("ro,utf8=no", "ro"),
            ("ro,utf8=false", "ro"),
            ("ro,utf8x", "ro"),
        ] {
            assert_eq!(fallback_options("vfat", opts), fallback, "{opts}");
        }
    }

    // Command lines and fstab specs.

    const LUKS: &str = "0a1b2c3d-0000-4000-8000-000000000001";

    #[test]
    fn luks_name_on_a_command_line() {
        // autorewritten
        for (line, name) in [
            (
                "GRUB_CMDLINE_LINUX=\"quiet rd.luks.name=@=root\"\n",
                Some("root"),
            ),
            ("'luks.name=@=a=b'", Some("a=b")),
            (
                "options cryptdevice=UUID=@:cryptroot:allow-discards root=/dev/mapper/cryptroot",
                Some("cryptroot"),
            ),
            (
                "default_kernel_opts=\"cryptroot=UUID=@ cryptdm=lukscrypt\"",
                Some("lukscrypt"),
            ),
            // The first word that gives a name; cryptroot's only if none does.
            (
                "cryptroot=UUID=@ cryptdm=a luks.name=@= cryptdevice=UUID=@:b rd.luks.name=@=c",
                Some("b"),
            ),
            ("cryptroot=UUID=@", None),
            ("cryptroot=UUID=@ cryptdm= cryptdm=x", None),
            ("cryptdm=x cryptroot=/dev/sda2", None),
            ("cryptdevice=/dev/sda2:x", None),
        ] {
            let line = line.replace('@', LUKS);
            assert_eq!(cmdline_luks_name(&line, LUKS).as_deref(), name, "{line}");
            assert_eq!(cmdline_luks_name(&line, "ffff"), None, "{line}");
            // Written another way, it is the same volume.
            let bare = LUKS.replace('-', "").to_uppercase();
            assert_eq!(cmdline_luks_name(&line, &bare).as_deref(), name, "{line}");
        }
    }

    #[test]
    fn comments_go_from_a_file_of_command_lines() {
        // autorewritten
        for (text, said) in [
            ("# all\nid=a#b c # d # e\n", "\nid=a#b c \n"),
            ("a\t#b\r\n'#c'", "a\t\n'#c'\n"),
            ("", ""),
        ] {
            assert_eq!(uncommented(text), said);
        }
        let text = format!("# rd.luks.name={LUKS}=a\nroot=x # luks.name={LUKS}=b\n");
        assert_eq!(cmdline_luks_name(&uncommented(&text), LUKS), None);
    }

    #[test]
    fn crypt_root_devices() {
        // autorewritten
        for (text, opened) in [
            (
                "cryptdevice=/dev/sda2:a:discard cryptdevice=LABEL=x\ncryptroot=PARTUUID=p-1 cryptdm=b\n",
                &[("/dev/sda2", "a"), ("PARTUUID=p-1", "b")][..],
            ),
            // Each half on a line of its own.
            ("cryptroot=/dev/sda3\ncryptdm=c", &[]),
            ("cryptdevice=:d cryptdevice=/dev/sda4:", &[]),
            // Joined by a backslash.
            (
                "X='cryptroot=/dev/sda2 \\\n cryptdm=a'",
                &[("/dev/sda2", "a")],
            ),
            // The first of each, after the line's cryptdevices.
            (
                "cryptdm=a cryptroot=x cryptroot=y cryptdm=b cryptdevice=z:c",
                &[("z", "c"), ("x", "a")],
            ),
        ] {
            assert_eq!(cmdline_crypt_root(text), pairs(opened), "{text}");
        }
    }

    #[test]
    fn root_on_a_command_line() {
        // autorewritten
        for (line, root) in [
            (
                "root=/dev/sda2 cryptroot=x \"root=UUID=F\" ro",
                Some("UUID=F"),
            ),
            ("root=a root=", Some("")),
            ("cryptroot=x", None),
        ] {
            assert_eq!(cmdline_root(line).as_deref(), root, "{line}");
        }
    }

    #[test]
    fn rootflags_subvolumes() {
        // autorewritten
        let boot = |root: Option<&str>, subvol: Option<&str>, subvolid| BootSubvol {
            root: root.map(str::to_string),
            subvol: subvol.map(str::to_string),
            subvolid,
        };
        let cfg = "menuentry 'Ubuntu' {\n\tlinux\t/@/boot/vmlinuz root=UUID=F ro rootflags=subvol=@  quiet splash\n}\n\tlinux /vmlinuz root=/dev/sda2 rootflags=compress=zstd,subvolid=259\nGRUB_CMDLINE_LINUX=\"rootflags=subvol=/@snapshots/1/snapshot\"\nlinux /vmlinuz root=UUID=F ro quiet\nroot=a rootflags=subvol=x root=b rootflags=subvol=//y,subvolid=7\nrootflags=noatime\nrootflags=subvol=/\nrootflags=subvolid=x\n";
        assert_eq!(
            cmdline_root_subvols(cfg),
            [
                boot(Some("UUID=F"), Some("@"), None),
                boot(Some("/dev/sda2"), None, Some(259)),
                boot(None, Some("@snapshots/1/snapshot"), None),
                boot(Some("b"), Some("y"), Some(7)),
                boot(None, Some(""), None),
            ]
        );
    }

    #[test]
    fn abroot_default_entry() {
        // autorewritten
        let menu = "configfile vos-b\nmenuentry 'A' {\n  search vos-b\n  configfile \"(hd0)/x\"\n  configfile \"(vos-a)/grub.cfg\"\n}\n menuentry\t'B' {\n  configfile \"(vos-b)/grub.cfg\"\n}\n";
        for (default, label) in [
            ("set default=1\n", Some("vos-b")),
            (" set default=\"0\"\nset default=1\n", Some("vos-a")),
            ("set default='1'\n", Some("vos-b")),
            ("set default=${saved_entry}\n", Some("vos-a")),
            ("", Some("vos-a")),
            ("set default=2\n", None),
        ] {
            let cfg = format!("{default}{menu}");
            assert_eq!(abroot_present(&cfg).as_deref(), label, "{default}");
        }
    }

    #[test]
    fn udev_link_names_decode() {
        // autorewritten
        for (link, name) in [
            ("data,\\x20\\x22x\\x22", "data, \"x\""),
            ("a\\x2fb", "a/b"),
            ("a\\x2Fb", "a/b"),
            ("\\xc3\\xa9", "é"),
            ("plain-name_1", "plain-name_1"),
            ("odd\\xZZ\\", "odd\\xZZ\\"),
            ("\\x\\x2", "\\x\\x2"),
        ] {
            assert_eq!(unhex_udev(link), name, "{link}");
        }
    }

    #[test]
    fn specs_that_name_a_device() {
        for spec in ["/dev/sda1", "UUID=X", "PARTLABEL=a b=c", "ID="] {
            assert!(names_device(spec), "{spec}");
        }
        for spec in ["none", "/img", "/dev", "host:/path", "=x", "uuid=x", "A1=x"] {
            assert!(!names_device(spec), "{spec}");
        }
    }

    #[test]
    fn mergerfs_branches_of_a_line() {
        // autorewritten
        for (spec, pooled) in [
            ("/d1", &[("/d1", "/d1")][..]),
            (
                "/d1=RW:/d2=NC,10G:/a=b",
                &[("/d1", "/d1"), ("/d2", "/d2"), ("/a=b", "/a=b")],
            ),
            (
                "/mnt/disk*:/mnt/[ab]/x=RO:/*",
                &[
                    ("/mnt/disk*", "/mnt/"),
                    ("/mnt/[ab]/x", "/mnt/"),
                    ("/*", "/"),
                ],
            ),
            (
                "/a/b?c/d*:d*:/a=b=RO",
                &[("/a/b?c/d*", "/a/"), ("d*", ""), ("/a=b", "/a=b")],
            ),
        ] {
            assert_eq!(mergerfs_branches(spec), pooled, "{spec}");
        }
    }

    #[test]
    fn udev_link_of_a_tag() {
        // autorewritten
        for (spec, link) in [
            ("UUID=AB12-CD34", "/dev/disk/by-uuid/AB12-CD34"),
            ("LABEL=my data", "/dev/disk/by-label/my\\x20data"),
            ("PARTUUID=\"0a-01\"", "/dev/disk/by-partuuid/0a-01"),
            ("PARTLABEL=a/b", "/dev/disk/by-partlabel/a\\x2fb"),
            ("LABEL=\"a", "/dev/disk/by-label/\\x22a"),
            ("/dev/zvol/rpool/vm", "/dev/zvol/rpool/vm"),
            ("ID=x y", "ID=x y"),
        ] {
            assert_eq!(udev_link(spec), link);
        }
    }
}
