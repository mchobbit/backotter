//! The tools' outputs `source open` reads: lsblk's JSON, `mdadm --examine
//! --export`, `cryptsetup luksDump`, LVM's JSON reports, `zpool import` and
//! `zpool status`, `zfs get`, `btrfs subvolume list`, and the installed
//! system's own files (crypttab, mdadm.conf, the kernel command lines).

use crate::json::Value;
use std::collections::BTreeMap;

/// The columns of every lsblk run (`lsblk -J -b -p -o COLUMNS`).
pub const LSBLK_COLUMNS: &str =
    "NAME,KNAME,TYPE,FSTYPE,FSVER,UUID,LABEL,PARTUUID,PARTLABEL,PARTTYPE,SERIAL,RO,MAJ:MIN,MOUNTPOINTS";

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

fn field(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::UInt(n)) => n.to_string(),
        Some(Value::Int(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "1" } else { "0" }.to_string(),
        _ => String::new(),
    }
}

/// lsblk's JSON (a tree) as a list, parents before their holders, each
/// device once (an md array under each of its members' disks is one).
pub fn lsblk(text: &str) -> Option<Vec<Dev>> {
    let v = crate::json::parse(text).ok()?;
    let mut out: Vec<Dev> = Vec::new();
    for d in v.get_arr("blockdevices")? {
        walk(d, &mut out);
    }
    Some(out)
}

fn walk(v: &Value, out: &mut Vec<Dev>) {
    let kids = v.get_arr("children").map(Vec::as_slice).unwrap_or_default();
    let mountpoints = match v.get("mountpoints").or_else(|| v.get("mountpoint")) {
        Some(Value::Arr(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(Value::Str(s)) => vec![s.clone()],
        _ => Vec::new(),
    };
    let d = Dev {
        name: field(v, "name"),
        // `lsblk -p` prints KNAME as a path too (/dev/sda, /dev/dm-0);
        // the kernel name is the bare word sysfs uses.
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
        children: kids.iter().map(|k| field(k, "name")).collect(),
    };
    match out.iter_mut().find(|o| o.name == d.name) {
        Some(o) => {
            for c in d.children {
                if !o.children.contains(&c) {
                    o.children.push(c);
                }
            }
        }
        None => out.push(d),
    }
    for k in kids {
        walk(k, out);
    }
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

/// A kernel name without lsblk -p's `/dev/` in front.
fn bare_kname(k: &str) -> String {
    k.strip_prefix("/dev/").unwrap_or(k).to_string()
}

/// The kernel names of the whole disks under a device, from `lsblk -J -s`'s
/// inverse tree (its leaves are the disks).
pub fn disks_under(text: &str) -> Option<Vec<String>> {
    let devs = lsblk(text)?;
    let mut v: Vec<String> = devs
        .iter()
        .filter(|d| d.ty == "disk")
        .map(|d| d.kname.clone())
        .collect();
    v.sort();
    v.dedup();
    Some(v)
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
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.trim() != "Events" {
            return None;
        }
        let v = v.trim();
        v.rsplit('.').next()?.parse().ok()
    })
}

/// A UUID as one lower-case word, without `:` or `-`, so mdadm's
/// `aa:bb:...`, blkid's and crypttab's forms compare.
pub fn norm_uuid(u: &str) -> String {
    u.chars()
        .filter(|c| *c != ':' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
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
const CLEVIS_UUID: [u8; 16] = [
    0xcb, 0x6e, 0x89, 0x04, 0x81, 0xff, 0x40, 0xda, 0xa8, 0x4a, 0x07, 0xab, 0x9a, 0xb5, 0x71, 0x5e,
];

/// The LUKS1 keyslots clevis holds, from luksmeta's area in the header
/// gap (BYTES, the device's start up to the payload): None without
/// luksmeta's magic; Some(empty) when it holds none of clevis'.  luksmeta's
/// header: "LUKSMETA", version and CRC (big-endian u32 each), then eight
/// slots of a 16-byte UUID, offset, length and CRC; at a 4 KiB boundary.
pub fn luksmeta_clevis(bytes: &[u8]) -> Option<Vec<String>> {
    let mut at = 4096;
    while at + 16 + 8 * 28 <= bytes.len() {
        if bytes.get(at..at + 8) == Some(b"LUKSMETA".as_slice()) {
            let mut slots = Vec::new();
            for i in 0..8 {
                let s = at + 16 + i * 28;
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
    let v = crate::json::parse(text)
        .or_else(|_| crate::json::parse(&text.replace(r"\x", r"\\x")))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut found = false;
    for r in v.get_arr("report").into_iter().flatten() {
        for row in r
            .get_arr(kind)
            .inspect(|_| found = true)
            .into_iter()
            .flatten()
        {
            let Value::Obj(fields) = row else {
                return Err(format!("a {kind:?} row that is no object"));
            };
            out.push(
                fields
                    .iter()
                    .map(|(k, x)| (k.clone(), field_of(x)))
                    .collect(),
            );
        }
    }
    if found {
        Ok(out)
    } else {
        Err(format!("no {kind:?} list in it"))
    }
}

/// The device's own ID in `btrfs inspect-internal dump-super`'s output.
pub fn btrfs_devid(out: &str) -> Option<u64> {
    out.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "dev_item.devid").then(|| w.next()?.parse().ok())?
    })
}

/// Its generation, in the same output: how new its superblock is.
pub fn btrfs_generation(out: &str) -> Option<u64> {
    out.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "generation").then(|| w.next()?.parse().ok())?
    })
}

/// Whether its flags, in the same output, mark the btrfs as a seed device
/// (`btrfstune -S 1`).
pub fn btrfs_seeding(out: &str) -> bool {
    btrfs_flags(out).is_some_and(|f| f & crate::probe::btrfs::SEEDING != 0)
}

/// Those flags.
pub fn btrfs_flags(out: &str) -> Option<u64> {
    out.lines()
        .find_map(|l| {
            let mut w = l.split_whitespace();
            (w.next()? == "flags").then(|| w.next()?.strip_prefix("0x"))?
        })
        .and_then(|f| u64::from_str_radix(f, 16).ok())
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

/// In the same output, each device's ID and generation: a seed's superblock
/// had that one when the btrfs was built on it.
pub fn btrfs_dev_generations(out: &str) -> Vec<(u64, u64)> {
    let mut devs = Vec::new();
    let mut id = None;
    for l in out.lines() {
        let mut w = l.split_whitespace();
        match (w.next(), w.next()) {
            (Some("devid"), Some(n)) => id = n.parse().ok(),
            (Some("generation"), Some(g)) => devs.extend(id.take().zip(g.parse().ok())),
            _ => {}
        }
    }
    devs
}

/// The seed devices in that output (TREE) of the btrfs that has the one
/// numbered ID, whose tree it is: each one's ID in it and the UUID of the
/// btrfs it is of.  None where ID isn't in it.
pub fn btrfs_seed_devs(tree: &str, id: Option<u64>) -> Vec<(u64, String)> {
    let mut devs = btrfs_chunk_devs(tree);
    let own = devs.iter().find(|d| Some(d.0) == id).map(|d| d.1.clone());
    devs.retain(|d| own.as_ref().is_some_and(|o| d.1 != *o));
    devs
}

/// The allocation profiles in that output, as sysfs names them, of each
/// KIND of chunk (`DATA`, `METADATA`, `SYSTEM`): `type METADATA|DUP` is dup,
/// and one it names no profile of is single.
pub fn btrfs_chunk_profiles(tree: &str, kind: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in tree.lines() {
        let Some((_, ty)) = l
            .split_once(" stripe_len ")
            .and_then(|x| x.1.split_once(" type "))
        else {
            continue;
        };
        let mut words = ty.trim().split('|');
        if !words.clone().any(|w| w == kind) {
            continue;
        }
        let p = words
            .find(|w| !matches!(*w, "DATA" | "METADATA" | "SYSTEM"))
            .map_or_else(|| "single".to_string(), str::to_lowercase);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// Whether LVM's report row R (its `vg_attr`) is of an exported VG.
pub fn vg_exported(r: &BTreeMap<String, String>) -> bool {
    r.get("vg_attr").and_then(|a| a.chars().nth(2)) == Some('x')
}

/// Whether `pvs --foreign --shared` with the system ID and lock type
/// failed, saying ERR, as this lvm2 knows no such option (glibc's words,
/// musl's) or field: it passes over no VG for them.
pub fn lvm_too_old(err: &str) -> bool {
    let ends = [
        "Unrecognised field: vg_systemid",
        "Unrecognised field: vg_lock_type",
        "unrecognized option '--foreign'",
        "unrecognized option '--shared'",
        "unrecognized option: foreign",
        "unrecognized option: shared",
    ];
    err.lines()
        .any(|l| ends.iter().any(|e| l.trim_end().ends_with(e)))
}

fn field_of(x: &Value) -> String {
    match x {
        Value::Str(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.compact(),
    }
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

/// A btrfs subvolume: ID, its parent UUID (`-` for none: not a snapshot)
/// and its path from the top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subvol {
    pub id: u64,
    pub parent_uuid: String,
    pub path: String,
}

/// `btrfs subvolume list -q TOP`, lines like
/// `ID 256 gen 12 top level 5 parent_uuid - path @`.
pub fn subvol_list(text: &str) -> Vec<Subvol> {
    text.lines()
        .filter_map(|l| {
            let (head, path) = l.split_once(" path ")?;
            let w: Vec<&str> = head.split_whitespace().collect();
            let id = w.get(1)?.parse().ok()?;
            let pu = w
                .iter()
                .position(|x| *x == "parent_uuid")
                .and_then(|i| w.get(i + 1))
                .map_or("-", |s| s);
            Some(Subvol {
                id,
                parent_uuid: pu.to_string(),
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

/// mdadm.conf's ARRAY lines: (device, UUID), continuation lines joined.
pub fn mdadm_conf_arrays(text: &str) -> Vec<(String, String)> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let l = raw.split('#').next().unwrap_or("");
        if l.trim().is_empty() {
            continue;
        }
        if l.starts_with([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push(' ');
                last.push_str(l.trim());
                continue;
            }
        }
        lines.push(l.trim().to_string());
    }
    lines
        .iter()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            if w.next()? != "ARRAY" {
                return None;
            }
            let dev = w.next()?;
            let uuid = l
                .split_whitespace()
                .find_map(|x| x.strip_prefix("UUID=").or_else(|| x.strip_prefix("uuid=")))?;
            dev.starts_with("/dev/")
                .then(|| (dev.to_string(), uuid.to_string()))
        })
        .collect()
}

/// The name the kernel command line TEXT gives the LUKS volume UUID: the
/// first of `cmdline_luks_names`.
pub fn cmdline_luks_name(text: &str, uuid: &str) -> Option<String> {
    let mut names = cmdline_luks_names(text).into_iter();
    names.find(|(u, _)| *u == norm_uuid(uuid)).map(|(_, n)| n)
}

/// The (UUID, NAME) of each LUKS volume that the kernel command line TEXT
/// (a file of them: grub's defaults, /etc/kernel/cmdline, a loader entry,
/// grub.cfg) names by its UUID: `rd.luks.name=UUID=NAME`,
/// `luks.name=UUID=NAME`, `cryptdevice=UUID=UUID:NAME`, or `cryptdm=NAME`
/// beside `cryptroot=UUID=UUID`.
pub fn cmdline_luks_names(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |uuid: &str, name: &str| {
        if !uuid.is_empty() && !name.is_empty() {
            out.push((norm_uuid(uuid), name.to_string()));
        }
    };
    for w in text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        for key in ["rd.luks.name=", "luks.name="] {
            if let Some((u, n)) = w.strip_prefix(key).and_then(|r| r.split_once('=')) {
                add(u, n);
            }
        }
        if let Some(rest) = w.strip_prefix("cryptdevice=UUID=") {
            let mut p = rest.split(':');
            if let (Some(u), Some(n)) = (p.next(), p.next()) {
                add(u, n);
            }
        }
    }
    // Alpine's `cryptdm=` is for the `cryptroot=` on its line; one by itself
    // (GRUB's two variables) for a line that has none.
    let text = text.replace("\\\n", " ");
    let value = |l: &str, key: &str| {
        l.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .find_map(|w| w.strip_prefix(key).map(str::to_string))
    };
    let name = |l: &str| value(l, "cryptdm=").filter(|n| !n.is_empty());
    let alone = |l: &&str| value(l, "cryptroot=").is_none();
    let alone = text.lines().filter(alone).find_map(name);
    let own = |l: &str| Some((value(l, "cryptroot=UUID=")?, name(l)));
    let (named, bare): (Vec<_>, Vec<_>) = text.lines().filter_map(own).partition(|x| x.1.is_some());
    for (u, n) in named.into_iter().chain(bare) {
        add(&u, &n.or_else(|| alone.clone()).unwrap_or_default());
    }
    out
}

/// TEXT, a file of kernel command lines, without its comments: from a `#`
/// that starts a word to the line's end.
pub fn uncommented(text: &str) -> String {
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

/// The kernel command lines in TEXT, a file of GRUB's or systemd-boot's
/// entries, without its comments: a loader entry's `options` are one, and
/// each line of grub.cfg is.
pub fn boot_lines(text: &str) -> Vec<String> {
    let text = uncommented(text).replace("\\\n", " ");
    let options = |l: &str| {
        let l = l.trim_start().strip_prefix("options")?;
        l.starts_with(char::is_whitespace).then(|| l.to_string())
    };
    let options: Vec<String> = text.lines().filter_map(options).collect();
    if options.is_empty() {
        return text.lines().map(str::to_string).collect();
    }
    vec![options.concat()]
}

/// Whether the kernel command line TEXT opens the LUKS volume UUID without
/// a name (`rd.luks.uuid=UUID`, `luks.uuid=UUID`), so as `luks-UUID`.
/// dracut takes that name too, and a UUID's first characters.
pub fn cmdline_luks_unnamed(text: &str, uuid: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .map(|w| w.strip_prefix("rd.").unwrap_or(w))
        .filter_map(|w| w.strip_prefix("luks.uuid="))
        .map(|u| norm_uuid(u.strip_prefix("luks-").unwrap_or(u)))
        .any(|u| !u.is_empty() && norm_uuid(uuid).starts_with(&u))
}

/// The (DEVICE, NAME) of each `cryptdevice=DEVICE:NAME[:OPTIONS]` (Arch's
/// encrypt hook) and of each `cryptroot=DEVICE` with a `cryptdm=NAME` on its
/// line (Alpine's initramfs) in the kernel command lines TEXT: what the LUKS
/// volume `/` is on is opened as.
pub fn cmdline_crypt_root(text: &str) -> Vec<(String, String)> {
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

/// The partition's number in a name the kernel gives (`sda2`, `nvme0n1p2`,
/// `md0p1`); none in a whole device's (`sda`, `nvme0n1`, `md0`, `dm-0`).
pub fn partition_number(kname: &str) -> Option<u32> {
    let of = kname.trim_end_matches(|c: char| c.is_ascii_digit());
    let part = of
        .strip_suffix('p')
        .is_some_and(|d| d.ends_with(|c: char| c.is_ascii_digit()))
        || ["sd", "vd", "hd", "xvd"].iter().any(|d| of.starts_with(d));
    kname[of.len()..].parse().ok().filter(|_| part)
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

/// The regular expression of exactly PATH, for an LVM filter.  LVM's
/// configuration takes one of two backslashes away inside a string, so one
/// of PATH's own (`dm_escaped`'s `\xNN`) is four.
pub fn regex_exact(path: &str) -> String {
    let mut s = String::from("^");
    for c in path.chars() {
        if c == '\\' {
            s.push_str(r"\\\\");
            continue;
        }
        if ".^$|?*+()[]{}".contains(c) {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('$');
    s
}

/// A thin pool's metadata superblock (its first block): whether the
/// kernel's `needs_check` flag is set; None when it isn't one (the magic,
/// 27022010, at byte 32; the flags, bit 0 `needs_check`, at byte 4).
pub fn thin_needs_check(sb: &[u8]) -> Option<bool> {
    let magic = u64::from_le_bytes(sb.get(32..40)?.try_into().ok()?);
    if magic != 27_022_010 {
        return None;
    }
    let flags = u32::from_le_bytes(sb.get(4..8)?.try_into().ok()?);
    Some(flags & 1 != 0)
}

/// LVM's device-mapper name of VG/LV (each `-` doubled).
pub fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// A /dev/disk/by-* link's name decoded: udev writes each byte outside its
/// safe set as `\xNN` (a space `\x20`, a quote `\x22`, a slash `\x2f`).
pub fn unhex_udev(name: &str) -> String {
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

    #[test]
    fn mergerfs_branches_of_a_line() {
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
        ] {
            assert_eq!(mergerfs_branches(spec), pooled, "{spec}");
        }
    }

    #[test]
    fn udev_link_of_a_tag() {
        for (spec, link) in [
            ("UUID=AB12-CD34", "/dev/disk/by-uuid/AB12-CD34"),
            ("LABEL=my data", "/dev/disk/by-label/my\\x20data"),
            ("PARTUUID=\"0a-01\"", "/dev/disk/by-partuuid/0a-01"),
            ("PARTLABEL=a/b", "/dev/disk/by-partlabel/a\\x2fb"),
            ("/dev/zvol/rpool/vm", "/dev/zvol/rpool/vm"),
        ] {
            assert_eq!(udev_link(spec), link);
        }
    }

    #[test]
    fn udev_link_names_decode() {
        assert_eq!(unhex_udev("data,\\x20\\x22x\\x22"), "data, \"x\"");
        assert_eq!(unhex_udev("a\\x2fb"), "a/b");
        assert_eq!(unhex_udev("plain-name_1"), "plain-name_1");
        assert_eq!(unhex_udev("odd\\xZZ\\"), "odd\\xZZ\\");
    }

    #[test]
    fn lsblk_tree_flattens_once_each() {
        let t = r#"{"blockdevices":[
 {"name":"/dev/vda","kname":"vda","type":"disk","fstype":null,"ro":false,"maj:min":"252:0","mountpoints":[null],"serial":"S1 ",
  "children":[{"name":"/dev/vda1","kname":"vda1","type":"part","fstype":"linux_raid_member","ro":"0","maj:min":"252:1","mountpoints":[null],
     "children":[{"name":"/dev/md127","kname":"md127","type":"raid1","fstype":"ext4","uuid":"u","ro":true,"mountpoints":["/mnt/x"]}]}]},
 {"name":"/dev/vdb","kname":"vdb","type":"disk","children":[{"name":"/dev/vdb1","kname":"vdb1","type":"part","fstype":"linux_raid_member",
     "children":[{"name":"/dev/md127","kname":"md127","type":"raid1","fstype":"ext4"}]}]}]}"#;
        let d = lsblk(t).unwrap();
        let names: Vec<&str> = d.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "/dev/vda",
                "/dev/vda1",
                "/dev/md127",
                "/dev/vdb",
                "/dev/vdb1"
            ]
        );
        assert_eq!(d[0].serial, "S1");
        assert!(!d[0].ro && !d[1].ro && d[2].ro);
        assert_eq!(d[2].mountpoints, ["/mnt/x"]);
        assert_eq!(d[0].mountpoints, Vec::<String>::new());
        assert_eq!(d[1].children, ["/dev/md127"]);
    }

    /// Real `lsblk -J -p -o NAME,KNAME,TYPE` (util-linux 2.41): KNAME is a
    /// path too, and the kernel name is kept bare.
    #[test]
    fn lsblk_p_knames_are_bare() {
        let t = r#"{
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
        let d = lsblk(t).unwrap();
        let k: Vec<&str> = d.iter().map(|x| x.kname.as_str()).collect();
        assert_eq!(k, ["sda", "sda3", "dm-0", "nvme0n1"]);
        assert_eq!(d[2].name, "/dev/mapper/luks-x");
        // lsblk -s's inverse tree: the disks by kernel name.
        let s = r#"{"blockdevices":[{"name":"/dev/mapper/vg0-root","kname":"/dev/dm-1","type":"lvm",
          "children":[{"name":"/dev/sda3","kname":"/dev/sda3","type":"part",
          "children":[{"name":"/dev/sda","kname":"/dev/sda","type":"disk"}]}]}]}"#;
        assert_eq!(disks_under(s).unwrap(), ["sda"]);
    }

    #[test]
    fn luks2_reencryption() {
        let json = |req: &str, flags: &str| {
            format!(
                r#"{{"segments":{{"0":{{"type":"crypt"}},"1":{{"type":"crypt","flags":[{flags}]}},"2":{{"type":"crypt","flags":["backup-final"]}}}},"config":{{"requirements":{{"mandatory":[{req}]}}}}}}"#
            )
        };
        let v2 = r#""online-reencrypt-v2""#;
        assert!(luks2_reencrypt_crashed(&json(v2, r#""in-reencryption""#)));
        // Paused, and one with no requirement (cryptsetup sees none then).
        assert!(!luks2_reencrypt_crashed(&json(v2, "")));
        assert!(!luks2_reencrypt_crashed(&json("", r#""in-reencryption""#)));
        assert!(!luks2_reencrypt_crashed(r#"{"segments":{}}"#));
    }

    #[test]
    fn luks2_integrity_segments() {
        assert!(!luks2_integrity(
            r#"{"segments":{"0":{"type":"crypt","encryption":"aes-xts-plain64"}}}"#
        ));
        assert!(luks2_integrity(
            r#"{"segments":{"0":{"type":"crypt","integrity":{"type":"hmac(sha256)","journal_encryption":"none"}}}}"#
        ));
    }

    #[test]
    fn thin_superblock_flags() {
        let mut sb = vec![0u8; 4096];
        assert_eq!(thin_needs_check(&sb), None);
        sb[32..40].copy_from_slice(&27_022_010u64.to_le_bytes());
        assert_eq!(thin_needs_check(&sb), Some(false));
        sb[4] = 1;
        assert_eq!(thin_needs_check(&sb), Some(true));
        assert_eq!(thin_needs_check(&sb[..20]), None);
    }

    #[test]
    fn luks2_tokens_tell_machine_slots() {
        let j = r#"{"keyslots":{"0":{},"1":{},"10":{}},"tokens":{"0":{"type":"systemd-tpm2","keyslots":["1"]},"1":{"type":"systemd-recovery","keyslots":["10"]}}}"#;
        let k = luks2_keyslots(j).unwrap();
        assert_eq!(k.all, ["0", "1", "10"]);
        assert_eq!(k.typable, ["0", "10"]);
        assert_eq!(
            k.machine,
            [("1".to_string(), vec!["systemd-tpm2".to_string()])]
        );
        let only = r#"{"keyslots":{"1":{}},"tokens":{"0":{"type":"clevis","keyslots":["1"]}}}"#;
        assert_eq!(luks2_keyslots(only).unwrap().typable.len(), 0);
    }

    #[test]
    fn luks1_and_luksmeta() {
        let dump = "LUKS header information for /dev/vda5\n\nVersion:       \t1\nPayload offset:\t4096\nKey Slot 0: ENABLED\n\tIterations: 1\nKey Slot 1: DISABLED\nKey Slot 2: ENABLED\n";
        assert_eq!(
            luks1_dump(dump),
            (vec!["0".to_string(), "2".to_string()], Some(4096))
        );
        let mut b = vec![0u8; 8192 + 4096];
        assert_eq!(luksmeta_clevis(&b), None);
        b[8192..8200].copy_from_slice(b"LUKSMETA");
        assert_eq!(luksmeta_clevis(&b), Some(vec![]));
        let s = 8192 + 16 + 2 * 28;
        b[s..s + 16].copy_from_slice(&CLEVIS_UUID);
        assert_eq!(luksmeta_clevis(&b), Some(vec!["2".to_string()]));
    }

    #[test]
    fn zpool_outputs() {
        let scan = "   pool: rpool\n     id: 123\n  state: DEGRADED\n status: One or more devices are missing.\n action: The pool can be imported despite missing devices.\n config:\n\n\trpool  DEGRADED\n\t  mirror-0  DEGRADED\n";
        let p = import_scan(scan);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].name.as_str(), p[0].id.as_str()), ("rpool", "123"));
        assert_eq!(p[0].state, "DEGRADED");
        assert!(p[0].said.starts_with("One or more"));
        let st = "  pool: rpool\n state: DEGRADED\nconfig:\n\n\tNAME          STATE     READ WRITE CKSUM\n\trpool         DEGRADED     0     0     0\n\t  mirror-0    DEGRADED     0     0     0\n\t    /dev/vda3 ONLINE       0     0     0\n\t    1234567   UNAVAIL      0     0     0  was /dev/vdb3\n\nerrors: No known data errors\n";
        assert_eq!(
            status_not_online(st, "rpool"),
            [
                ("mirror-0".to_string(), "DEGRADED".to_string()),
                ("1234567".to_string(), "UNAVAIL".to_string())
            ]
        );
    }

    #[test]
    fn btrfs_outputs_and_options() {
        let l = "ID 256 gen 30 top level 5 parent_uuid - path @\nID 257 gen 31 top level 5 parent_uuid - path @home\nID 300 gen 40 top level 256 parent_uuid 1a2b path @/.snapshots/1/snapshot\n";
        let s = subvol_list(l);
        assert_eq!(s.len(), 3);
        assert_eq!((s[2].id, s[2].parent_uuid.as_str()), (300, "1a2b"));
        assert_eq!(s[2].path, "@/.snapshots/1/snapshot");
        assert_eq!(get_default("ID 5 (FS_TREE)\n"), Some(5));
        assert_eq!(get_default("ID 256 gen 9 top level 5 path @\n"), Some(256));
        assert_eq!(
            btrfs_options(
                "defaults,noatime,subvol=@,compress=zstd:1,space_cache=v2,x-systemd.device-timeout=0,discard=async"
            ),
            "noatime,subvol=@,compress=zstd:1,ro,rescue=nologreplay"
        );
    }

    #[test]
    fn installed_names() {
        let conf = "# mdadm.conf\nARRAY /dev/md/root metadata=1.2 name=h:root\n   UUID=aa:bb:cc:dd\nARRAY /dev/md0 UUID=11:22:33:44\nARRAY <ignore> UUID=x\n";
        assert_eq!(
            mdadm_conf_arrays(conf),
            [
                ("/dev/md/root".to_string(), "aa:bb:cc:dd".to_string()),
                ("/dev/md0".to_string(), "11:22:33:44".to_string())
            ]
        );
        let u = "0a1b2c3d-0000-4000-8000-000000000001";
        let grub = format!("GRUB_CMDLINE_LINUX=\"quiet rd.luks.name={u}=root\"\n");
        assert_eq!(cmdline_luks_name(&grub, u).as_deref(), Some("root"));
        let arch = format!(
            "options cryptdevice=UUID={u}:cryptroot:allow-discards root=/dev/mapper/cryptroot"
        );
        assert_eq!(cmdline_luks_name(&arch, u).as_deref(), Some("cryptroot"));
        let alpine = format!("default_kernel_opts=\"cryptroot=UUID={u} cryptdm=lukscrypt\"");
        assert_eq!(cmdline_luks_name(&alpine, u).as_deref(), Some("lukscrypt"));
        assert_eq!(cmdline_luks_name(&alpine, "ffff"), None);
        // Its cryptdm= is on its line, which may go on in the next, or alone
        // on one: not another cryptroot='s.
        for (text, name) in [
            (
                format!("cryptroot=PARTUUID=p cryptdm=a\n{alpine}"),
                Some("lukscrypt"),
            ),
            (
                format!("cryptroot=PARTUUID=p cryptdm=a\ncryptroot=UUID={u}"),
                None,
            ),
            (
                format!("X='cryptroot=UUID={u} \\\n cryptdm=b'\nY='cryptdm=c'"),
                Some("b"),
            ),
            (format!("X='cryptdm=b'\nY='cryptroot=UUID={u}'"), Some("b")),
        ] {
            assert_eq!(cmdline_luks_name(&text, u).as_deref(), name, "{text}");
        }
        let text = format!(
            "# {arch}\nroot=/dev/sda2 # {alpine}\nid=a#b cryptdevice=/dev/sda2:a:discard cryptdevice=LABEL=x\ncryptroot=PARTUUID=p-1 cryptdm=b\ncryptroot=/dev/sda3\ncryptdm=c cryptdevice=:d cryptdevice=/dev/sda4:\n"
        );
        let said = uncommented(&text);
        assert_eq!(cmdline_luks_name(&said, u), None);
        assert!(said.contains("root=/dev/sda2 \nid=a#b crypt"), "{said}");
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            cmdline_crypt_root(&said),
            [pair("/dev/sda2", "a"), pair("PARTUUID=p-1", "b")]
        );
        assert_eq!(
            cmdline_crypt_root("X='cryptroot=/dev/sda2 \\\n cryptdm=a'"),
            [pair("/dev/sda2", "a")]
        );
        // All the names of a text, a name without a volume or a volume without
        // a name left out.
        let v = "0a1b2c3d-0000-4000-8000-000000000002";
        let many = format!(
            "rd.luks.name={v}=home luks.name={u}=root cryptdevice=UUID={u}:old\nrd.luks.name==x cryptdevice=UUID={v}:\ncryptroot=UUID={v} cryptdm=c"
        );
        let (first, second) = (norm_uuid(u), norm_uuid(v));
        assert_eq!(
            cmdline_luks_names(&many),
            [
                pair(&second, "home"),
                pair(&first, "root"),
                pair(&first, "old"),
                pair(&second, "c")
            ]
        );
        // A line's own cryptdm= comes before one that is by itself.
        let alone = format!("cryptdm=a\ncryptroot=UUID={u}\ncryptroot=UUID={u} cryptdm=b\n");
        assert_eq!(
            cmdline_luks_names(&alone),
            [pair(&first, "b"), pair(&first, "a")]
        );
        // A loader entry is one command line; of grub.cfg each line is one.
        let entry =
            "title A\n#options x\nlinux /v\noptions a=1 \\\n b=2\n\toptions c=3 # d\noptionse f\n";
        let words = |l: &String| l.split_whitespace().collect::<Vec<_>>().join(" ");
        let lines = |text: &str| boot_lines(text).iter().map(words).collect::<Vec<_>>();
        assert_eq!(lines(entry), ["a=1 b=2 c=3"]);
        assert_eq!(
            lines("menuentry 'A' {\n\tlinux /v a=1\n#\tlinux /v b=2\n}\n"),
            ["menuentry 'A' {", "linux /v a=1", "", "}"]
        );
        let root = cmdline_root("root=/dev/sda2 cryptroot=x \"root=UUID=F\" ro");
        assert_eq!(root.as_deref(), Some("UUID=F"));
        for (line, unnamed) in [
            (format!("quiet rd.luks.uuid={u}"), true),
            (format!("luks.uuid=luks-{}", u.to_uppercase()), true),
            (format!("rd.luks.uuid={}", &u[..6]), true),
            (format!("rd.luks.name={u}=root"), false),
            ("rd.luks.uuid= rd.luks.uuid=0b".to_string(), false),
        ] {
            assert_eq!(cmdline_luks_unnamed(&line, u), unnamed, "{line}");
        }
    }

    #[test]
    fn partition_numbers() {
        for (kname, n) in [
            ("sda2", Some(2)),
            ("sdp11", Some(11)),
            ("nvme0n1p3", Some(3)),
            ("mmcblk0p1", Some(1)),
            ("md0p2", Some(2)),
            ("sda", None),
            ("nvme0n1", None),
            ("mmcblk0", None),
            ("md127", None),
            ("dm-0", None),
        ] {
            assert_eq!(partition_number(kname), n, "{kname}");
        }
    }

    #[test]
    fn rootflags_subvolumes() {
        let cfg = "menuentry 'Ubuntu' {\n\tlinux\t/@/boot/vmlinuz root=UUID=F ro rootflags=subvol=@  quiet splash\n}\n\tlinux /vmlinuz root=/dev/sda2 rootflags=compress=zstd,subvolid=259\nGRUB_CMDLINE_LINUX=\"rootflags=subvol=/@snapshots/1/snapshot\"\nlinux /vmlinuz root=UUID=F ro quiet\n";
        assert_eq!(
            cmdline_root_subvols(cfg),
            [
                BootSubvol {
                    root: Some("UUID=F".into()),
                    subvol: Some("@".into()),
                    subvolid: None
                },
                BootSubvol {
                    root: Some("/dev/sda2".into()),
                    subvol: None,
                    subvolid: Some(259)
                },
                BootSubvol {
                    root: None,
                    subvol: Some("@snapshots/1/snapshot".into()),
                    subvolid: None
                },
            ]
        );
    }

    #[test]
    fn abroot_default_entry() {
        let cfg = "set default=1\nmenuentry 'A' {\n  configfile \"(vos-a)/grub.cfg\"\n}\nmenuentry 'B' {\n  configfile \"(vos-b)/grub.cfg\"\n}\n";
        assert_eq!(abroot_present(cfg).as_deref(), Some("vos-b"));
        assert_eq!(
            abroot_present(&cfg.replace("default=1", "default=\"0\"")).as_deref(),
            Some("vos-a")
        );
    }

    #[test]
    fn lvm_names() {
        assert_eq!(dm_name("my-vg", "thin-pool"), "my--vg-thin--pool");
        assert_eq!(regex_exact("/dev/mapper/a.b"), "^/dev/mapper/a\\.b$");
        assert_eq!(
            regex_exact(r"/dev/mapper/a\x20b"),
            r"^/dev/mapper/a\\\\x20b$"
        );
        let r = r#"{"report":[{"lv":[{"vg_name":"vg","lv_name":"[pool_tmeta]","thin_id":""},{"vg_name":"vg","lv_name":"root","thin_id":"1"}]}],"log":[]}"#;
        assert!(lvm_report(r, "vg").is_err());
        assert!(lvm_report(r#"{"report":[{"lv":["x"]}]}"#, "lv").is_err());
        assert!(
            lvm_report(r#"{"report":[{"lv":[]}]}"#, "lv")
                .unwrap()
                .is_empty()
        );
        let rows = lvm_report(r, "lv").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["thin_id"], "1");
        // A PV on a mapping whose name device-mapper escapes, as LVM
        // 2.03.31 prints it, and as LVM does since 2.03.33.
        let r = r#"{"report":[{"pv":[{"pv_name":"/dev/mapper/donn\xc3\xa9es", "vg_name":""}]}],"log":[]}"#;
        for r in [r, &r.replace('\\', r"\\")] {
            let rows = lvm_report(r, "pv").unwrap();
            assert_eq!(rows[0]["pv_name"], r"/dev/mapper/donn\xc3\xa9es");
        }
    }
}
