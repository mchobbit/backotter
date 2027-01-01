//! LVM: `/etc/lvm/backup/VG`, and Mindi's `i-want-my-lvm`.

use super::NotUnderstood;
use super::tables::{bad, lines, plain};
use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// holt's reader of the text format, shared as source.  Its lints are holt's
/// business.
#[allow(clippy::pedantic, unreachable_pub, dead_code)]
#[path = "../../../holt/src/lvmtext.rs"]
mod lvmtext;

const VOLUMES_MAX: usize = 4096;

/// In one section, where each is looked for among those before it.
const KEYS_MAX: usize = 4200;

/// `/etc/lvm/backup/VG`.
#[derive(Debug, Clone, PartialEq)]
pub struct VgText {
    /// In the shape of `storage.lvm.volume_groups[]`, without `device`.
    pub group: Value,
    /// LVs with a segment that isn't linear or striped, and its type.
    pub odd: Vec<(String, String)>,
}

/// The backup file of the group NAME.
///
/// # Errors
///
/// Text, a flag or a reference that isn't understood.
pub fn backup(name: &str, text: &[u8]) -> Result<VgText, NotUnderstood> {
    // autorewritten
    let what = format!("/etc/lvm/backup/{name}");
    let whole = |why: String| bad(&what, 0, why);
    let text = readable(&what, text)?;
    if crowded(&text) {
        return Err(whole("it has too many entries in one section".into()));
    }
    let cfg = lvmtext::parse_config(&text).map_err(whole)?;
    let odd = walk(name, &cfg).map_err(whole)?;
    let group = lvmtext::vg_summary(&cfg).ok_or_else(|| whole("it has no volume group".into()))?;
    Ok(VgText { group, odd })
}

/// TEXT without its comments: only they may have bytes that aren't UTF-8.
fn readable(what: &str, text: &[u8]) -> Result<String, NotUnderstood> {
    let mut out = String::new();
    for (n, line) in (1..).zip(text.split(|&b| b == b'\n')) {
        let line = std::str::from_utf8(uncommented(line)).ok();
        let line = line.filter(|l| plain(l));
        out.push_str(line.ok_or_else(|| bad(what, n, "it isn't text"))?);
        out.push('\n');
    }
    Ok(out)
}

/// LINE up to its comment.
fn uncommented(line: &[u8]) -> &[u8] {
    // autorewritten
    // LVM escapes a quote in a string, and a `#` in one is no comment.
    let (mut quoted, mut escaped) = (false, false);
    for (i, &b) in line.iter().enumerate() {
        match b {
            b'#' if !quoted => return &line[..i],
            b'"' if !escaped => quoted = !quoted,
            _ => {}
        }
        escaped = b == b'\\' && !escaped;
    }
    line
}

/// Whether TEXT has more keys in one section than LVM ever writes there.
fn crowded(text: &str) -> bool {
    // autorewritten
    // Of the section being read, and of each one around it.
    let (mut keys, mut around) = (0, Vec::new());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'"' => skip_string(&mut bytes),
            b'=' | b'{' => {
                keys += 1;
                if keys > KEYS_MAX {
                    return true;
                }
                if b == b'{' {
                    around.push(keys);
                    keys = 0;
                }
            }
            b'}' => keys = around.pop().unwrap_or(keys),
            _ => {}
        }
    }
    false
}

/// Takes the rest of a string from BYTES, up to the first quote that isn't
/// escaped.
fn skip_string(bytes: &mut impl Iterator<Item = u8>) {
    while let Some(b) = bytes.next() {
        match b {
            b'"' => return,
            b'\\' => _ = bytes.next(),
            _ => {}
        }
    }
}

/// Every entry of a volume counts, whatever it is.
const SEGMENTS_MAX: usize = 65536;
/// What `vg_summary` turns extents into.
const SECTOR: u64 = 512;

/// Everything `vg_summary` would pass over in silence, and every number it
/// multiplies.  What comes back is `VgText::odd`.
fn walk(name: &str, cfg: &Value) -> Result<Vec<(String, String)>, String> {
    let vg = only_group(name, cfg)?;
    let mut ids = BTreeSet::new();
    let extent = group(name, vg, &mut ids)?;
    let pvs = physical_volumes(vg, extent, &mut ids)?;
    if pvs.is_empty() {
        return Err(format!("{name} has no physical volume"));
    }
    logical_volumes(vg, extent, &pvs, &mut ids)
}

/// The section of the group NAME, in a file with nothing else of note.
fn only_group<'a>(name: &str, cfg: &'a Value) -> Result<&'a Value, String> {
    // autorewritten
    made(cfg, "the file")?;
    if cfg.get("creation_time").is_none() {
        return Err("the file has no creation_time".into());
    }
    let mut group = None;
    for (key, v) in fields(cfg, "the file")? {
        match key.as_str() {
            "contents" if v.as_str() == Some("Text Format Volume Group") => {}
            "version" if v.as_u64() == Some(1) => {}
            "description" | "creation_host" | "creation_time" => {}
            _ if key == name && v.as_object().is_some() => group = Some(v),
            _ => return Err(format!("{key} isn't known")),
        }
    }
    group.ok_or_else(|| "the group isn't in it".into())
}

/// Checks what the group VG says of itself, and returns the sectors of an
/// extent.
fn group<'a>(name: &str, vg: &'a Value, ids: &mut BTreeSet<&'a str>) -> Result<u64, String> {
    // autorewritten
    known(vg, name, &VG_KEYS)?;
    flags(vg, name, &["RESIZEABLE", "READ", "WRITE"])?;
    // `load` makes its volumes and writes to them.
    if !(flag(vg, "READ") && flag(vg, "WRITE")) {
        return Err(format!("{name} is read-only, which can't be made again"));
    }
    if !name_ok(name) || text_of(vg, name, "format")? != "lvm2" {
        return Err(format!("{name} isn't a volume group"));
    }
    new_id(vg, name, ids)?;
    // A shared group needs a lock manager that isn't there afterwards.
    let lock = vg.get("lock_type");
    if lock.is_some_and(|t| t.as_str() != Some("none")) {
        return Err(format!("{name} is shared between machines"));
    }
    for key in ["seqno", "max_lv", "max_pv"] {
        number(vg, name, key)?;
    }
    limit(name, vg)?;
    // LVM before 2.02.69, of 2010, didn't write it.
    if vg.get("metadata_copies").is_some() {
        number(vg, name, "metadata_copies")?;
    }
    let extent = number(vg, name, "extent_size")?;
    if extent == 0 || bytes(extent).is_none() {
        return Err(format!("{name} has no extent size"));
    }
    Ok(extent)
}

/// The extents of each PV, by its name.
fn physical_volumes<'a>(
    vg: &'a Value,
    extent: u64,
    ids: &mut BTreeSet<&'a str>,
) -> Result<BTreeMap<&'a str, u64>, String> {
    // autorewritten
    let mut pvs = BTreeMap::new();
    for (pv, v) in volumes(vg, "physical_volumes")? {
        known(v, pv, &PV_KEYS)?;
        flags(v, pv, &["ALLOCATABLE"])?;
        if !name_ok(pv) {
            return Err(format!("{pv} isn't a name for a physical volume"));
        }
        new_id(v, pv, ids)?;
        text_of(v, pv, "device")?;
        let count = number(v, pv, "pe_count")?;
        let start = v.get_u64("pe_start");
        let end = count.checked_mul(extent).zip(start);
        let end = end.and_then(|(all, start)| all.checked_add(start));
        if end.and_then(bytes).is_none() || bytes(number(v, pv, "dev_size")?).is_none() {
            return Err(format!("{pv} is too big"));
        }
        pvs.insert(pv.as_str(), count);
    }
    Ok(pvs)
}

/// Checks every LV, and returns those of another type than `volume` knows.
fn logical_volumes<'a>(
    vg: &'a Value,
    extent: u64,
    pvs: &BTreeMap<&str, u64>,
    ids: &mut BTreeSet<&'a str>,
) -> Result<Vec<(String, String)>, String> {
    // autorewritten
    let lvs = volumes(vg, "logical_volumes")?;
    if lvs.len() > VOLUMES_MAX {
        return Err("it has too many volumes".into());
    }
    let any_odd = lvs.iter().any(|(_, v)| odd_type(v).is_some());
    let mut odd = Vec::new();
    let mut entries = 0;
    for (lv, v) in lvs {
        entries += v.as_object().map_or(0, Vec::len);
        if entries > SEGMENTS_MAX {
            return Err("it has too many segments".into());
        }
        if !name_ok(lv) {
            return Err(format!("{lv} isn't a name for a volume"));
        }
        new_id(v, lv, ids)?;
        made(v, lv)?;
        let kind = odd_type(v);
        // The parts of a pool, a cache or a RAID volume are hidden, and it is
        // what the group is refused for.
        let part = any_odd && hidden(v);
        let extents = if part || kind.is_some() {
            // Its flags and segments say things only LVM's own type knows, but
            // `vg_summary` adds up its extents too.
            let mut all = segments(v).map(|(_, s)| s.get_u64("extent_count").unwrap_or(0));
            all.try_fold(0, u64::checked_add)
        } else {
            Some(volume(lv, v, pvs, extent)?)
        };
        let sectors = extents.and_then(|n| n.checked_mul(extent));
        if sectors.and_then(bytes).is_none() {
            return Err(format!("{lv} is too big"));
        }
        odd.extend(kind.map(|kind| (lv.clone(), kind)));
    }
    Ok(odd)
}

const VG_KEYS: [&str; 16] = [
    "id",
    "seqno",
    "format",
    "status",
    "flags",
    "tags",
    "system_id",
    "lock_type",
    "extent_size",
    "max_lv",
    "max_pv",
    "allocation_policy",
    "profile",
    "metadata_copies",
    "physical_volumes",
    "logical_volumes",
];

const PV_KEYS: [&str; 12] = [
    "id",
    "device",
    "device_id_type",
    "device_id",
    "status",
    "flags",
    "tags",
    "dev_size",
    "pe_start",
    "pe_count",
    "ba_start",
    "ba_size",
];

/// The volumes under KEY.  A new group has no `logical_volumes`.
fn volumes<'a>(vg: &'a Value, key: &str) -> Result<&'a [(String, Value)], String> {
    vg.get(key).map_or(Ok(&[]), |v| fields(v, key))
}

/// Adds the id of V to IDS, those of everything before it.
fn new_id<'a>(v: &'a Value, of: &str, ids: &mut BTreeSet<&'a str>) -> Result<(), String> {
    if !ids.insert(id(v, of)?) {
        return Err(format!("{of}'s id is there twice"));
    }
    Ok(())
}

fn bytes(sectors: u64) -> Option<u64> {
    sectors.checked_mul(SECTOR)
}

/// LVM itself takes no group with more volumes than its limit
/// (`vg_validate`); 0 is none.
fn limit(name: &str, vg: &Value) -> Result<(), String> {
    let most = number(vg, name, "max_lv")?;
    let all = vg.get("logical_volumes").and_then(Value::as_object);
    let seen = all.map_or(0, |all| all.iter().filter(|(_, v)| !hidden(v)).count());
    if most != 0 && most < seen as u64 {
        return Err(format!("{name} has more volumes than its limit, {most}"));
    }
    Ok(())
}

const LV_KEYS: [&str; 10] = [
    "id",
    "status",
    "flags",
    "tags",
    "creation_time",
    "creation_host",
    "allocation_policy",
    "profile",
    "read_ahead",
    "segment_count",
];

const SEGMENT_KEYS: [&str; 7] = [
    "start_extent",
    "extent_count",
    "type",
    "stripe_count",
    "stripe_size",
    "stripes",
    "tags",
];

fn segments(lv: &Value) -> impl Iterator<Item = &(String, Value)> {
    let all = lv.as_object().into_iter().flatten();
    all.filter(|entry| is_segment(entry))
}

/// As `vg_summary` tells them from `segment_count`, a number.
fn is_segment((key, v): &(String, Value)) -> bool {
    key.starts_with("segment") && v.as_object().is_some()
}

/// The first type of a segment that is more than a place on a disk.
fn odd_type(lv: &Value) -> Option<String> {
    let mut types = segments(lv).filter_map(|(_, s)| s.get_str("type"));
    types.find(|t| *t != "striped").map(Into::into)
}

/// The extents of a volume whose segments are linear or striped.
fn volume(name: &str, lv: &Value, pvs: &BTreeMap<&str, u64>, extent: u64) -> Result<u64, String> {
    // autorewritten
    flags(lv, name, &["READ", "WRITE", "VISIBLE"])?;
    if hidden(lv) {
        return Err(format!("{name} is hidden: it is a part of another volume"));
    }
    let mut size = 0u64;
    let mut count = 0;
    for (key, seg) in segments(lv) {
        count += 1;
        let at = format!("{name}'s {key}");
        // They follow each other without a gap.
        if *key != format!("segment{count}") || number(seg, &at, "start_extent")? != size {
            return Err(format!("{at} isn't in its place"));
        }
        let end = size.checked_add(segment(&at, seg, pvs, extent)?);
        size = end.ok_or_else(|| format!("{name} is too big"))?;
    }
    let mut others = fields(lv, name)?.iter().filter(|entry| !is_segment(entry));
    if let Some((k, _)) = others.find(|(k, _)| !LV_KEYS.contains(&k.as_str())) {
        return Err(format!("{name}: {k} isn't known"));
    }
    if count == 0 || number(lv, name, "segment_count")? != count {
        return Err(format!("{name} doesn't have the segments it should"));
    }
    Ok(size)
}

/// The extents of the segment SEG, all of them on PVS.  AT names it in errors.
fn segment(at: &str, seg: &Value, pvs: &BTreeMap<&str, u64>, extent: u64) -> Result<u64, String> {
    // autorewritten
    known(seg, at, &SEGMENT_KEYS)?;
    text_of(seg, at, "type")?;
    let extents = number(seg, at, "extent_count")?;
    let stripes = number(seg, at, "stripe_count")?;
    // For each stripe a PV and its first extent there.
    let places = seg.get_arr("stripes").map_or(&[][..], Vec::as_slice);
    if extents == 0
        || stripes == 0
        || extents % stripes != 0
        || places.len() as u64 != stripes.saturating_mul(2)
    {
        return Err(format!("{at} doesn't add up"));
    }
    if stripes > 1 {
        // In sectors; LVM takes no less than 4 KiB, and no more than an
        // extent.
        let size = number(seg, at, "stripe_size")?;
        if !size.is_power_of_two() || !(8..=extent).contains(&size) {
            return Err(format!("{at} can't have stripes of {size} sectors"));
        }
    }
    for place in places.chunks(2) {
        let pv = place[0].as_str().unwrap_or_default();
        let first = place[1].as_u64();
        let end = first.and_then(|first| first.checked_add(extents / stripes));
        let there = pvs.get(pv).zip(end).is_some_and(|(all, end)| end <= *all);
        if !there {
            return Err(format!(
                "{at} is on extents of {pv} that the group doesn't have"
            ));
        }
    }
    Ok(extents)
}

fn hidden(lv: &Value) -> bool {
    !(flag(lv, "READ") && flag(lv, "VISIBLE"))
}

/// When and where V was made: LVM writes both or, for what is as old as LVM 2
/// itself, neither.
fn made(v: &Value, of: &str) -> Result<(), String> {
    if v.get("creation_time").is_some() || v.get("creation_host").is_some() {
        number(v, of, "creation_time")?;
        text_of(v, of, "creation_host")?;
    }
    Ok(())
}

fn fields<'a>(v: &'a Value, of: &str) -> Result<&'a [(String, Value)], String> {
    match v {
        Value::Obj(all) => Ok(all),
        _ => Err(format!("{of} isn't a section")),
    }
}

fn known(v: &Value, of: &str, keys: &[&str]) -> Result<(), String> {
    let mut all = fields(v, of)?.iter();
    match all.find(|(k, _)| !keys.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{of}: {k} isn't known")),
        None => Ok(()),
    }
}

/// A flag LVM needs to know of to use the group rightly is one we need to
/// know of too.
fn flags(v: &Value, of: &str, allowed: &[&str]) -> Result<(), String> {
    // autorewritten
    if v.get("status").is_none() {
        return Err(format!("{of} has no status"));
    }
    for (key, allowed) in [("status", allowed), ("flags", &[])] {
        let Some(list) = v.get(key) else { continue };
        let list = list.as_array();
        let list = list.ok_or_else(|| format!("{of}: {key} isn't a list"))?;
        let mut names = list.iter().map(|f| f.as_str().unwrap_or_default());
        if let Some(f) = names.find(|f| !allowed.contains(f)) {
            return Err(format!("{of} has the flag {f}, which isn't known"));
        }
    }
    Ok(())
}

fn flag(v: &Value, name: &str) -> bool {
    let all = v.arr_at(&["status"]);
    all.iter().any(|f| f.as_str() == Some(name))
}

fn number(v: &Value, of: &str, key: &str) -> Result<u64, String> {
    v.get_u64(key).ok_or_else(|| format!("{of} has no {key}"))
}

fn text_of<'a>(v: &'a Value, of: &str, key: &str) -> Result<&'a str, String> {
    v.get_str(key).ok_or_else(|| format!("{of} has no {key}"))
}

/// Six characters, five times four, six.
fn id<'a>(v: &'a Value, of: &str) -> Result<&'a str, String> {
    let id = text_of(v, of, "id")?;
    if super::volumes::is_lvm_id(id) {
        Ok(id)
    } else {
        Err(format!("{of}'s id has the wrong form: {id}"))
    }
}

fn name_ok(name: &str) -> bool {
    let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'.' | b'-');
    (1..=127).contains(&name.len())
        && name.bytes().all(ok)
        && !name.starts_with('-')
        && !matches!(name, "." | "..")
}

/// `i-want-my-lvm`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LvmCommands {
    /// Of the `pvcreate` lines: `vgcreate` has them again, if it is there.
    pub pvs: Vec<String>,
    pub groups: Vec<LvmGroup>,
    /// Every one named, also where Mindi lost its `lvcreate` line.
    pub volumes: Vec<LvmVolume>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LvmGroup {
    pub name: String,
    pub extent_bytes: Option<u64>,
    pub pvs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LvmVolume {
    pub group: String,
    pub name: String,
    pub size: Option<LvmSize>,
}

/// `-l`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LvmSize {
    Extents(u64),
    /// Of the group, rounded down.
    Percent(u8),
}

/// The commands in `i-want-my-lvm`; the rest of it is talk.
///
/// # Errors
///
/// A command that isn't understood.
pub fn commands(text: &[u8]) -> Result<LvmCommands, NotUnderstood> {
    const WHAT: &str = "i-want-my-lvm";
    let mut out = LvmCommands::default();
    for l in lines(WHAT, text) {
        let (n, line) = l?;
        command(&mut out, line).ok_or_else(|| bad(WHAT, n, line))?;
    }
    Ok(out)
}

fn command(out: &mut LvmCommands, line: &str) -> Option<()> {
    // autorewritten
    let words: Vec<_> = line.split_ascii_whitespace().collect();
    let command = match &words[..] {
        ["#", "lvm", command @ ..] | ["#", "echo", "y", "|", "lvm", command @ ..] => command,
        ["(mkfs", "-t", "foo", device, "or", ..] => {
            let (group, name) = device.strip_prefix("/dev/")?.split_once('/')?;
            // Mindi loses the `lvcreate` line of some, but not this one.
            return volume_named(out, group, name, None);
        }
        _ => return Some(()),
    };
    let (verb, rest) = command.split_first()?;
    match *verb {
        "vgchange" | "vgscan" => Some(()),
        "pvcreate" => {
            let devices = rest.iter().filter(|w| w.starts_with('/'));
            out.pvs.extend(devices.map(ToString::to_string));
            Some(())
        }
        "vgcreate" => vgcreate(out, rest),
        "lvcreate" => lvcreate(out, rest),
        _ => None,
    }
}

/// `vg0 -l 0 -p 0 -s 4.00m /dev/sda2`.
fn vgcreate(out: &mut LvmCommands, words: &[&str]) -> Option<()> {
    // autorewritten
    let mut words = words.iter().copied();
    let mut group = LvmGroup {
        name: words.next().filter(|name| name_ok(name))?.into(),
        extent_bytes: None,
        pvs: Vec::new(),
    };
    while let Some(word) = words.next() {
        match word {
            "-l" | "-p" => _ = words.next()?,
            "-s" => group.extent_bytes = Some(extent(words.next()?)?),
            _ if word.starts_with('/') => group.pvs.push(word.into()),
            _ => return None,
        }
    }
    let new = out.groups.iter().all(|g| g.name != group.name);
    new.then(|| out.groups.push(group))
}

/// `-i 2 -I 64 -r auto -l 89%VG -n root vg0`.
fn lvcreate(out: &mut LvmCommands, words: &[&str]) -> Option<()> {
    // autorewritten
    let (mut size, mut name, mut group) = (None, None, None);
    let mut words = words.iter().copied();
    while let Some(word) = words.next() {
        match word {
            "-l" => size = Some(lv_size(words.next()?)?),
            "-n" => name = Some(words.next()?),
            "-i" | "-I" | "-r" => _ = words.next()?,
            _ if !word.starts_with('-') && group.is_none() => group = Some(word),
            _ => return None,
        }
    }
    volume_named(out, group?, name?, Some(size?))
}

/// Adds the volume.  If a line before named it, nothing changes, but a SIZE
/// (so an `lvcreate`) is refused.
fn volume_named(
    out: &mut LvmCommands,
    group: &str,
    name: &str,
    size: Option<LvmSize>,
) -> Option<()> {
    // autorewritten
    if !name_ok(group) || !name_ok(name) || out.volumes.len() > VOLUMES_MAX {
        return None;
    }
    let mut known = out.volumes.iter();
    if known.any(|v| v.group == group && v.name == name) {
        // Made twice?
        return size.is_none().then_some(());
    }
    out.volumes.push(LvmVolume {
        group: group.into(),
        name: name.into(),
        size,
    });
    Some(())
}

/// `4.00m`: what `vgdisplay` shows, with its unit cut to a letter.
fn extent(text: &str) -> Option<u64> {
    // autorewritten
    let (whole, part) = text.split_once('.')?;
    // An extent is a power of two or a multiple of 128 KiB, so a part of a
    // unit would have been shown rounded.
    let unit: u64 = match part.strip_prefix('0')?.trim_start_matches('0') {
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    unit.checked_mul(digits(whole)?).filter(|&n| n > 0)
}

/// `89%VG`, or extents where that would be 0.
fn lv_size(text: &str) -> Option<LvmSize> {
    match text.strip_suffix("%VG") {
        Some(p) => digits(p).filter(|&p| p <= 100).map(LvmSize::Percent),
        None => digits(text).map(LvmSize::Extents),
    }
}

/// An unsigned number, without the `+` that `parse` takes.
fn digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.parse().ok().filter(|_| !text.starts_with('+'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Small;
    use crate::layout::gather::fixture;

    const VG: &str = "rl_rocky10-lvm";
    // The ids of `real`, below.
    const GROUP_ID: &str = "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0";
    const PV_ID: &str = "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";
    const SWAP_ID: &str = "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8";
    const ROOT_ID: &str = "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q";

    /// The volumes `swap` and `root`, in this order, on `pv0`.
    fn real() -> String {
        let files = fixture::load("rlvm").files;
        match &files["etc/lvm/backup/rl_rocky10-lvm"] {
            Small::Bytes(b) => String::from_utf8(b.clone()).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    /// `real`, each FROM replaced by its TO where it is first.
    fn real_but(changes: &[(&str, &str)]) -> String {
        changes.iter().fold(real(), |text, (from, to)| {
            assert!(text.contains(from), "{from}");
            text.replacen(from, to, 1)
        })
    }

    /// `real` with other volumes: the group is the last thing in it, and they
    /// are the last thing in the group.
    fn real_with(volumes: &str) -> String {
        let text = real();
        let (before, _) = text.split_once("logical_volumes {").unwrap();
        format!("{before}logical_volumes {{\n{volumes}}}\n}}\n")
    }

    /// The Nth of many volumes.  Of an odd one little is checked, so it can
    /// be short and have MORE.
    fn odd_volume(n: usize, more: &str) -> String {
        format!(
            "lv{n} {{\nsegment1 {{\ntype = \"thin\"\n}}\n\
             id = \"aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-{n:06}\"\n{more}}}\n"
        )
    }

    fn keys(count: usize) -> String {
        let all: Vec<_> = (0..count).map(|i| format!("k{i} = 1\n")).collect();
        all.concat()
    }

    fn parse(text: &str) -> Result<VgText, NotUnderstood> {
        backup(VG, text.as_bytes())
    }

    /// Why TEXT as a whole is refused.
    fn refusal(text: &str) -> String {
        let e = parse(text).map(|vg| vg.odd).unwrap_err();
        assert_eq!(e.what, "/etc/lvm/backup/rl_rocky10-lvm");
        assert_eq!(e.line, 0, "{}", e.text);
        e.text
    }

    /// The bytes of each volume.
    fn sizes(vg: &VgText) -> Vec<u64> {
        let all = vg.group.get_arr("logical_volumes").unwrap().iter();
        all.map(|lv| lv.get_u64("size_bytes").unwrap()).collect()
    }

    #[test]
    fn the_real_group() {
        // autorewritten
        let vg = parse(&real()).unwrap();
        assert_eq!(vg.odd, []);
        let text = |path: &[&str]| vg.group.str_at(path).unwrap();
        let number = |path: &[&str]| vg.group.u64_at(path).unwrap();
        assert_eq!(text(&["id"]), GROUP_ID);
        assert_eq!(number(&["seqno"]), 3);
        assert_eq!(number(&["extent_size_bytes"]), 4 << 20);
        let pv = |key| ["physical_volumes", "0", key];
        assert_eq!(text(&pv("id")), PV_ID);
        assert_eq!(number(&pv("pe_start_bytes")), 1 << 20);
        assert_eq!(number(&pv("pe_count")), 3839);
        let swap = ("swap", SWAP_ID, 410, 0);
        let root = ("root", ROOT_ID, 3429, 410);
        for (i, (name, id, extents, first)) in [("0", swap), ("1", root)] {
            let lv = |key| ["logical_volumes", i, key];
            assert_eq!((text(&lv("name")), text(&lv("id"))), (name, id));
            assert_eq!(number(&lv("size_bytes")), extents << 22);
            let segment = ["logical_volumes", i, "segments", "0"];
            assert_eq!(number(&[&segment[..], &["extent_count"]].concat()), extents);
            assert_eq!(number(&[&segment[..], &["stripes", "1"]].concat()), first);
        }
    }

    /// Each change of `real` is refused, and for this reason.
    fn refused(cases: &[(&str, &str, &str)]) {
        for (from, to, why) in cases {
            assert_eq!(refusal(&real_but(&[(from, to)])), *why, "{from} -> {to}");
        }
    }

    #[test]
    fn what_vg_summary_would_pass_over_is_refused() {
        // autorewritten
        #[rustfmt::skip]
        refused(&[
            ("version = 1", "version = 2", "version isn't known"),
            ("contents = \"Text", "contents = \"Next", "contents isn't known"),
            ("rl_rocky10-lvm {", "other {", "other isn't known"),
            ("rl_rocky10-lvm {", "description {", "the group isn't in it"),
            ("creation_host = \"rocky10-lvm\"", "lock = 1", "the file has no creation_host"),
            ("creation_host = \"rocky10-lvm\"", "", "the file has no creation_host"),
            ("creation_time = 1793957150", "", "the file has no creation_time"),
        ]);
        let e = backup("other", real().as_bytes()).unwrap_err();
        assert_eq!(e.what, "/etc/lvm/backup/other");
        assert_eq!(e.text, "rl_rocky10-lvm isn't known");
        let more = real() + "more {\nid = \"a\"\nseqno = 1\n}\n";
        assert_eq!(refusal(&more), "more isn't known");
    }

    #[test]
    fn a_group_that_is_not_understood() {
        // autorewritten
        #[rustfmt::skip]
        refused(&[
            ("max_lv = 0", "something = 0", "rl_rocky10-lvm: something isn't known"),
            ("status =", "tags =", "rl_rocky10-lvm has no status"),
            ("flags = []", "flags = 0", "rl_rocky10-lvm: flags isn't a list"),
            ("flags = []", "flags = [\"NEW\"]", "rl_rocky10-lvm has the flag NEW, which isn't known"),
            ("flags = []", "flags = [1]", "rl_rocky10-lvm has the flag , which isn't known"),
            ("\"RESIZEABLE\"", "\"CLUSTERED\"", "rl_rocky10-lvm has the flag CLUSTERED, which isn't known"),
            ("format = \"lvm2\"", "format = \"lvm1\"", "rl_rocky10-lvm isn't a volume group"),
            ("format = \"lvm2\"", "", "rl_rocky10-lvm has no format"),
            ("Wfc2aK-2Gx5", "Wfc2aK2Gx5", "rl_rocky10-lvm's id has the wrong form: Wfc2aK2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0"),
            ("max_lv = 0", "lock_type = \"sanlock\"", "rl_rocky10-lvm is shared between machines"),
            ("max_lv = 0", "lock_type = 0", "rl_rocky10-lvm is shared between machines"),
            ("seqno = 3", "", "rl_rocky10-lvm has no seqno"),
            ("seqno = 3", "seqno = -3", "rl_rocky10-lvm has no seqno"),
            ("max_lv = 0", "", "rl_rocky10-lvm has no max_lv"),
            ("max_pv = 0", "", "rl_rocky10-lvm has no max_pv"),
            ("max_lv = 0", "max_lv = 1", "rl_rocky10-lvm has more volumes than its limit, 1"),
            ("metadata_copies = 0", "metadata_copies = \"0\"", "rl_rocky10-lvm has no metadata_copies"),
            ("extent_size = 8192", "", "rl_rocky10-lvm has no extent_size"),
            ("extent_size = 8192", "extent_size = 0", "rl_rocky10-lvm has no extent size"),
            ("extent_size = 8192", "extent_size = 9223372036854775807", "rl_rocky10-lvm has no extent size"),
            ("physical_volumes {", "physical_volumes = 1 tags {", "physical_volumes isn't a section"),
            ("physical_volumes {", "tags {", "rl_rocky10-lvm has no physical volume"),
            ("logical_volumes {", "logical_volumes = 1 tags {", "logical_volumes isn't a section"),
        ]);
        let named = real().replace("rl_rocky10-lvm {", "\"../x\" {");
        let e = backup("../x", named.as_bytes()).unwrap_err();
        assert_eq!(e.text, "../x isn't a volume group");
    }

    #[test]
    fn a_pv_that_is_not_understood() {
        // autorewritten
        #[rustfmt::skip]
        refused(&[
            ("pv0 {", "\"../pv0\" {", "../pv0 isn't a name for a physical volume"),
            ("pv0 {", "pv0 {\nnew = 1", "pv0: new isn't known"),
            ("\"ALLOCATABLE\"", "\"MISSING\"", "pv0 has the flag MISSING, which isn't known"),
            (PV_ID, GROUP_ID, "pv0's id is there twice"),
            ("device = \"/dev/vda3\"", "", "pv0 has no device"),
            ("pe_count = 3839", "", "pv0 has no pe_count"),
            ("pe_count = 3839", "pe_count = 9007199254740991", "pv0 is too big"),
            ("pe_start = 2048", "pe_start = 9223372036854775807", "pv0 is too big"),
            ("pe_start = 2048", "", "pv0 is too big"),
            ("dev_size = 31451136", "dev_size = 9223372036854775807", "pv0 is too big"),
            ("dev_size = 31451136", "", "pv0 has no dev_size"),
        ]);
    }

    #[test]
    fn a_volume_that_is_not_understood() {
        // autorewritten
        #[rustfmt::skip]
        refused(&[
            ("swap {", "\"../x\" {", "../x isn't a name for a volume"),
            ("swap {", "\"\" {", " isn't a name for a volume"),
            ("swap {", "\".\" {", ". isn't a name for a volume"),
            ("swap {", "\"..\" {", ".. isn't a name for a volume"),
            ("swap {", "-swap {", "-swap isn't a name for a volume"),
            (SWAP_ID, "", "swap's id has the wrong form: "),
            (SWAP_ID, "Kz85h6/WNR2", "swap's id has the wrong form: Kz85h6/WNR2"),
            ("Kz85h6-WNR2", "Kz85h_-WNR2", "swap's id has the wrong form: Kz85h_-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8"),
            (SWAP_ID, GROUP_ID, "swap's id is there twice"),
            (SWAP_ID, PV_ID, "swap's id is there twice"),
            (ROOT_ID, SWAP_ID, "root's id is there twice"),
            ("creation_time = 1793888212", "", "swap has no creation_time"),
            ("creation_time = 1793888212", "origin = \"x\"", "swap has no creation_time"),
            ("creation_host = \"localhost.localdomain\"", "", "swap has no creation_host"),
            ("\"VISIBLE\"", "\"LOCKED\"", "swap has the flag LOCKED, which isn't known"),
            ("segment_count = 1", "segment_count = 1\norigin = \"x\"", "swap: origin isn't known"),
            ("segment_count = 1", "segment_count = 1\nsegment9 = 1", "swap: segment9 isn't known"),
            ("segment_count = 1", "segment_count = 2", "swap doesn't have the segments it should"),
            ("segment_count = 1", "", "swap has no segment_count"),
        ]);
        let long = format!("{} {{", "a".repeat(128));
        let why = refusal(&real_but(&[("swap {", &long)]));
        assert!(why.ends_with("a isn't a name for a volume"), "{why}");
        let id = "id = \"aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaaa\"";
        let empty =
            format!("lv {{\n{id}\nstatus = [\"READ\", \"VISIBLE\"]\nsegment_count = 0\n}}\n");
        assert_eq!(
            refusal(&real_with(&empty)),
            "lv doesn't have the segments it should"
        );
    }

    #[test]
    fn a_segment_that_is_not_understood() {
        // autorewritten
        let nowhere = "swap's segment1 is on extents of pv0 that the group doesn't have";
        #[rustfmt::skip]
        refused(&[
            ("segment1 {", "segment2 {", "swap's segment2 isn't in its place"),
            ("segment1 {", "segment01 {", "swap's segment01 isn't in its place"),
            ("start_extent = 0", "start_extent = 1", "swap's segment1 isn't in its place"),
            ("start_extent = 0", "", "swap's segment1 has no start_extent"),
            ("stripe_count = 1", "stripe_count = 1\nnew = 1", "swap's segment1: new isn't known"),
            ("type = \"striped\"", "", "swap's segment1 has no type"),
            ("extent_count = 410", "", "swap's segment1 has no extent_count"),
            ("extent_count = 410", "extent_count = 0", "swap's segment1 doesn't add up"),
            ("extent_count = 410", "extent_count = 9223372036854775807", nowhere),
            ("stripe_count = 1", "", "swap's segment1 has no stripe_count"),
            ("stripe_count = 1", "stripe_count = 0", "swap's segment1 doesn't add up"),
            ("stripe_count = 1", "stripe_count = 2", "swap's segment1 doesn't add up"),
            ("stripe_count = 1", "stripe_count = 9223372036854775807", "swap's segment1 doesn't add up"),
            ("\"pv0\", 0", "\"pv0\"", "swap's segment1 doesn't add up"),
            ("\"pv0\", 0", "\"pv1\", 0", "swap's segment1 is on extents of pv1 that the group doesn't have"),
            ("\"pv0\", 0", "0, 0", "swap's segment1 is on extents of  that the group doesn't have"),
            // The PV has 3839, and `swap` wants 410 of them.
            ("\"pv0\", 0", "\"pv0\", 3430", nowhere),
            ("\"pv0\", 0", "\"pv0\", 18446744073709551615", nowhere),
        ]);
    }

    /// The first of two faults is told, wherever they are in the text: of the
    /// group before its PVs, of these before its volumes.
    #[test]
    fn which_of_two_faults_is_told() {
        // autorewritten
        // In the order they are looked for.
        #[rustfmt::skip]
        let faults = [
            ("creation_time = 1793957150", "", "the file has no creation_time"),
            ("version = 1", "version = 2", "version isn't known"),
            ("max_pv = 0", "new = 0", "rl_rocky10-lvm: new isn't known"),
            ("\"RESIZEABLE\"", "\"NEW\"", "rl_rocky10-lvm has the flag NEW, which isn't known"),
            (", \"WRITE\"", "", "rl_rocky10-lvm is read-only, which can't be made again"),
            ("format = \"lvm2\"", "", "rl_rocky10-lvm has no format"),
            ("Wfc2aK-", "", "rl_rocky10-lvm's id has the wrong form: 2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0"),
            ("flags = []", "lock_type = 1", "rl_rocky10-lvm is shared between machines"),
            ("seqno = 3", "", "rl_rocky10-lvm has no seqno"),
            ("max_lv = 0", "max_lv = 1", "rl_rocky10-lvm has more volumes than its limit, 1"),
            ("metadata_copies = 0", "metadata_copies = []", "rl_rocky10-lvm has no metadata_copies"),
            ("extent_size = 8192", "", "rl_rocky10-lvm has no extent_size"),
            ("device =", "new =", "pv0: new isn't known"),
            ("\"ALLOCATABLE\"", "\"MISSING\"", "pv0 has the flag MISSING, which isn't known"),
            ("Opv0gf-", "", "pv0's id has the wrong form: 8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9"),
            ("\"/dev/vda3\"", "3", "pv0 has no device"),
            ("pe_count = 3839", "", "pv0 has no pe_count"),
            ("Kz85h6-", "", "swap's id has the wrong form: WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8"),
            ("creation_host = \"localhost.localdomain\"", "", "swap has no creation_host"),
            ("\"WRITE\", \"VISIBLE\"", "\"VISIBLE\", 1", "swap has the flag , which isn't known"),
            ("start_extent = 0", "", "swap's segment1 has no start_extent"),
            ("# linear", "\nnew = 1", "swap's segment1: new isn't known"),
            ("type = \"striped\"", "", "swap's segment1 has no type"),
            ("extent_count = 410", "extent_count = 0", "swap's segment1 doesn't add up"),
            ("\"pv0\", 0", "\"pv1\", 0", "swap's segment1 is on extents of pv1 that the group doesn't have"),
            ("segment_count = 1", "segment_count = 2\nnew = 1", "swap: new isn't known"),
            ("segment_count = 1", "segment_count = 2", "swap doesn't have the segments it should"),
            ("c5h20L-", "", "root's id has the wrong form: RMof-HjoR-2AVL-cOiQ-6du2-fdr27q"),
        ];
        for (n, first) in faults.iter().enumerate() {
            let later = faults[n + 1..].iter().filter(|later| later.0 != first.0);
            for later in later {
                let text = real_but(&[(first.0, first.1), (later.0, later.1)]);
                assert_eq!(refusal(&text), first.2, "before {}", later.2);
            }
        }
    }

    #[test]
    fn only_comments_can_have_any_bytes() {
        // autorewritten
        let line_of = |text: &[u8]| {
            let e = backup(VG, text).unwrap_err();
            (e.line, e.text)
        };
        let not_text = |n| (n, "it isn't text".to_owned());
        parse(&real_but(&[("#", "# \u{e9}\u{1b}")])).unwrap();
        // In Latin-1, and with the end of a DOS line.
        backup(VG, &[b"# \xe9 \"\r\n", real().as_bytes()].concat()).unwrap();
        assert_eq!(
            line_of(b"a = 1\n# \xe9\nb = \"\xe9\"\nc = \x1b\n"),
            not_text(3)
        );
        assert_eq!(line_of(b"a = 1\r\n"), not_text(1));
        assert_eq!(line_of(b"a = \"\\\"#\xe9\"\n"), not_text(1));
        let host = ("rocky10-lvm\"\t#", "rocky\u{1b}\"\t#");
        assert_eq!(line_of(real_but(&[host]).as_bytes()), not_text(8));

        // A `#` in a string, also after a quote in it, is no comment.
        let odd = real_but(&[("\"rocky10-lvm\"", "\"a # \\\" # b\" # c")]);
        let vg = parse(&odd).unwrap().group;
        assert_eq!(vg.get_str("creation_host"), Some("a # \" # b"));
        // This string ends with a backslash.
        let odd = real_but(&[("\"rocky10-lvm\"", "\"ab\\\\\" # \u{1b}")]);
        let vg = parse(&odd).unwrap().group;
        assert_eq!(vg.get_str("creation_host"), Some("ab\\"));
    }

    #[test]
    fn a_text_cut_short_is_refused() {
        let good = real();
        for n in 0..good.rfind('}').unwrap() {
            assert!(parse(&good[..n]).is_err(), "{n}");
        }
        assert_eq!(refusal(""), "the file has no creation_time");
        assert_eq!(refusal("a = \"b"), "unterminated string");
    }

    /// Older and newer LVM than the real one's, and what it seldom writes.
    #[test]
    fn what_other_groups_have_is_fine() {
        // autorewritten
        let ids = "device_id_type = \"sys_wwid\"\ndevice_id = \"naa.5\"\ndevice =";
        for changes in [
            &[("device =", ids)][..],
            &[(
                "max_lv = 0",
                "max_lv = 0\nlock_type = \"none\"\nsystem_id = \"\"",
            )],
            &[("max_lv = 0", "max_lv = 2")],
            &[("metadata_copies = 0", "")],
            &[("flags = []", "")],
            &[
                ("creation_time = 1793888212", ""),
                ("creation_host = \"localhost.localdomain\"", ""),
            ],
            // The last that fits.
            &[("\"pv0\", 0", "\"pv0\", 3429")],
            &[("Kz85h6-WNR2", "Kz85!#-WNR2")],
            &[("swap {", "\"a+b_c.d-E9\" {")],
        ] {
            let vg = parse(&real_but(changes)).unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(sizes(&vg), [410 << 22, 3429 << 22], "{changes:?}");
            assert_eq!(vg.odd, []);
        }
        let name = "a".repeat(127);
        parse(&real_but(&[("swap {", &format!("{name} {{"))])).unwrap();

        // A group without volumes.
        assert_eq!(sizes(&parse(&real_with("")).unwrap()), []);
        let text = real();
        let (before, _) = text.split_once("logical_volumes {").unwrap();
        assert_eq!(sizes(&parse(&format!("{before}}}")).unwrap()), []);
    }

    #[test]
    fn segments_follow_each_other() {
        // autorewritten
        // `swap` with a second one, put where its section ends.
        let two = |start: u32, extents: u32| {
            let second = format!(
                "segment2 {{\nstart_extent = {start}\nextent_count = {extents}\n\
                 type = \"striped\"\nstripe_count = 1\nstripes = [\"pv0\", 0]\n}}\n}}\nroot {{"
            );
            real_but(&[
                ("segment_count = 1", "segment_count = 2"),
                ("}\n\n\t\troot {", &second),
            ])
        };
        assert_eq!(
            sizes(&parse(&two(410, 90)).unwrap()),
            [500 << 22, 3429 << 22]
        );
        for start in [0, 409, 411] {
            assert_eq!(
                refusal(&two(start, 90)),
                "swap's segment2 isn't in its place"
            );
        }
        assert_eq!(refusal(&two(410, 0)), "swap's segment2 doesn't add up");
    }

    #[test]
    fn stripes_have_a_size_that_lvm_takes() {
        // autorewritten
        let striped = |stripes: &str| {
            let two = ("\"pv0\", 0", "\"pv0\", 0,\n\"pv0\", 205");
            real_but(&[("stripe_count = 1", stripes), two])
        };
        for size in [8, 128, 8192] {
            let vg = parse(&striped(&format!("stripe_count = 2\nstripe_size = {size}")));
            assert_eq!(sizes(&vg.unwrap()), [410 << 22, 3429 << 22]);
        }
        for size in [0, 4, 100, 16384] {
            assert_eq!(
                refusal(&striped(&format!("stripe_count = 2\nstripe_size = {size}"))),
                format!("swap's segment1 can't have stripes of {size} sectors")
            );
        }
        assert_eq!(
            refusal(&striped("stripe_count = 2")),
            "swap's segment1 has no stripe_size"
        );
        // 411 extents aren't two halves, and each half has its own place.
        let good = striped("stripe_count = 2\nstripe_size = 128");
        let odd = good.replacen("extent_count = 410", "extent_count = 411", 1);
        assert_eq!(refusal(&odd), "swap's segment1 doesn't add up");
        parse(&good.replacen("\"pv0\", 205", "\"pv0\", 3634", 1)).unwrap();
        assert_eq!(
            refusal(&good.replacen("\"pv0\", 205", "\"pv0\", 3635", 1)),
            "swap's segment1 is on extents of pv0 that the group doesn't have"
        );
    }

    #[test]
    fn what_cannot_be_written_to_is_said_so() {
        // autorewritten
        for flag in [", \"WRITE\"", "\"READ\", "] {
            assert_eq!(
                refusal(&real_but(&[(flag, "")])),
                "rl_rocky10-lvm is read-only, which can't be made again"
            );
        }
        let volume = "[\"READ\", \"WRITE\", \"VISIBLE\"]";
        for flags in ["[\"READ\", \"WRITE\"]", "[\"WRITE\", \"VISIBLE\"]"] {
            // Of its segments nothing is said.
            assert_eq!(
                refusal(&real_but(&[(volume, flags), ("start_extent = 0", "")])),
                "swap is hidden: it is a part of another volume"
            );
        }
        // `pvchange -xn`, `vgchange -xn` and `lvchange -pr`: `load` does it.
        parse(&real_but(&[
            ("\"RESIZEABLE\", ", ""),
            ("\"ALLOCATABLE\"", ""),
            (volume, "[\"READ\", \"VISIBLE\"]"),
        ]))
        .unwrap();
    }

    #[test]
    fn other_kinds_of_volume_are_named() {
        // autorewritten
        let pool = ("\"striped\"", "\"thin-pool\"\nmetadata = \"x\"");
        let vg = parse(&real_but(&[pool, ("\"VISIBLE\"", "\"SOMETHING\"")])).unwrap();
        assert_eq!(vg.odd, [("swap".into(), "thin-pool".into())]);
        // LVM itself writes `striped`, with one stripe.
        let vg = parse(&real_but(&[("\"striped\"", "\"linear\"")])).unwrap();
        assert_eq!(vg.odd, [("swap".into(), "linear".into())]);

        // Its parts are hidden, and not what is wrong with the group: neither
        // before it nor after it, nor do they count for the limit.
        let part =
            "part {\nid = \"aaaaaa-aaaa-aaaa-aaaa-aaaa-aaaa-aaaaaa\"\nstatus = [\"READ\"]\n}\n";
        for both in [
            part.to_owned() + &odd_volume(1, ""),
            odd_volume(1, "") + part,
        ] {
            let vg = parse(&real_with(&both)).unwrap();
            assert_eq!(vg.odd, [("lv1".into(), "thin".into())]);
        }
        assert_eq!(
            refusal(&real_with(part)),
            "part is hidden: it is a part of another volume"
        );
        let limited = ("max_lv = 0", "max_lv = 1");
        parse(&real_but(&[
            limited,
            (", \"VISIBLE\"", ""),
            ("\"striped\"", "\"raid1\""),
        ]))
        .unwrap();

        // Its id and its times count like any other's.
        let again = odd_volume(1, "") + &odd_volume(1, "").replace("lv1", "lv2");
        assert_eq!(refusal(&real_with(&again)), "lv2's id is there twice");
        let timed = odd_volume(1, "creation_time = 1\n");
        assert_eq!(refusal(&real_with(&timed)), "lv1 has no creation_host");
        // `vg_summary` multiplies the extents of any volume: the first of these
        // would be a small number again.
        for count in ["2251799813685249", "9223372036854775807"] {
            let extents = format!("extent_count = {count}");
            let text = real_but(&[
                ("\"striped\"", "\"thin\""),
                ("extent_count = 410", &extents),
            ]);
            assert_eq!(refusal(&text), "swap is too big");
        }
        // Their sum would be 0 in 64 bits.
        let half = "{\nextent_count = 9223372036854775807\n}\n";
        let sum = format!("segment2 {half}segment3 {half}segment4 {{\nextent_count = 2\n}}\n");
        assert_eq!(refusal(&real_with(&odd_volume(1, &sum))), "lv1 is too big");
    }

    /// Each of these took minutes, or was a panic.
    #[test]
    fn a_crowded_or_endless_file_is_refused() {
        // autorewritten
        const CROWDED: &str = "it has too many entries in one section";
        assert_eq!(refusal(&(keys(200_000) + &real())), CROWDED);
        let inside = format!("{}seqno", keys(200_000));
        assert_eq!(refusal(&real_but(&[("seqno", &inside)])), CROWDED);
        // Sections count too, and a `}` too many starts no new count.
        let sections = "a {\n}\n".repeat(KEYS_MAX);
        assert_eq!(refusal(&(sections.clone() + "} b = 1")), CROWDED);
        assert_eq!(refusal(&(sections + "}")), "unexpected '}'");
        // `segment1`, `id` and `text` are three of them; what is in `segment1`
        // isn't one, nor does the `}` in `text` end the section.
        let volume = |count: usize| {
            let more = format!("text = \"}}\\\\\"\n{}", keys(count - 3));
            real_with(&odd_volume(1, &more))
        };
        parse(&volume(4200)).unwrap();
        assert_eq!(refusal(&volume(4201)), CROWDED);

        // In a text it is no key.
        let long = format!("description = \"{}\"\n#", "={ \\\" ".repeat(5000));
        parse(&real_but(&[("description", &long)])).unwrap();
    }

    #[test]
    fn a_group_has_only_so_many_volumes_and_segments() {
        // autorewritten
        let volumes = |count: usize, more: &str| -> String {
            (0..count).map(|n| odd_volume(n, more)).collect()
        };
        let vg = parse(&real_with(&volumes(VOLUMES_MAX, ""))).unwrap();
        assert_eq!(vg.odd.len(), VOLUMES_MAX);
        assert_eq!(
            refusal(&real_with(&volumes(VOLUMES_MAX + 1, ""))),
            "it has too many volumes"
        );

        // All that is in a volume counts, not only its segments.
        let most = volumes(SEGMENTS_MAX / 64, &keys(62));
        parse(&real_with(&most)).unwrap();
        let one_more = most.replacen("k0 = 1", "k0 = 1 more = 1", 1);
        assert_eq!(refusal(&real_with(&one_more)), "it has too many segments");
    }

    fn volume(group: &str, name: &str, size: Option<LvmSize>) -> LvmVolume {
        LvmVolume {
            group: group.into(),
            name: name.into(),
            size,
        }
    }

    #[test]
    fn the_real_commands() {
        // autorewritten
        let all = fixture::load("rlvm").records;
        let Small::Bytes(text) = &all["tmp/i-want-my-lvm"] else {
            panic!("{all:?}");
        };
        let c = commands(text).unwrap();
        assert_eq!(c.pvs, ["/dev/vda3"]);
        let group = LvmGroup {
            name: VG.into(),
            extent_bytes: Some(4 << 20),
            pvs: vec!["/dev/vda3".into()],
        };
        assert_eq!(c.groups, [group]);
        // Mindi lost their sizes, as the design says it does.
        assert_eq!(
            c.volumes,
            [volume(VG, "swap", None), volume(VG, "root", None)]
        );
        let Small::Bytes(text) = &fixture::load("deb").records["tmp/i-want-my-lvm"] else {
            panic!();
        };
        assert_eq!(commands(text).unwrap(), LvmCommands::default());
    }

    #[test]
    fn the_commands_mindi_can_write() {
        // autorewritten
        let c = commands(
            b"# lvm vgchange -an\r\n\
              # echo y | lvm pvcreate -ff /dev/sda2 /dev/sdb1\n\
              # lvm vgscan\n\
              # lvm vgcreate vg0 -l 0 -p 0 -s 32.00m /dev/sda2 /dev/sdb1 \n\
              # lvm vgcreate vg1\n\
              # echo y | lvm lvcreate -l 89%VG -n root vg0\n\
              # echo y | lvm lvcreate  -i 2 -I 64 -r auto -l 12 -n swap vg0\n\
              (mkfs -t foo /dev/vg0/root or something like that)\n\
              (mkfs -t foo /dev/vg1/root or something like that)\n",
        )
        .unwrap();
        let disks = vec!["/dev/sda2".to_owned(), "/dev/sdb1".to_owned()];
        assert_eq!(c.pvs, disks);
        let group = |name: &str, extent_bytes, pvs| LvmGroup {
            name: name.into(),
            extent_bytes,
            pvs,
        };
        assert_eq!(
            c.groups,
            [
                group("vg0", Some(32 << 20), disks),
                group("vg1", None, vec![])
            ]
        );
        assert_eq!(
            c.volumes,
            [
                volume("vg0", "root", Some(LvmSize::Percent(89))),
                volume("vg0", "swap", Some(LvmSize::Extents(12))),
                volume("vg1", "root", None),
            ]
        );
    }

    #[test]
    fn what_is_no_command_is_talk() {
        // autorewritten
        for talk in [
            "",
            "#",
            "#lvm x",
            "lvm vgremove x",
            "# echo n | lvm x",
            "(mkfs -t foo a",
        ] {
            let c = commands(talk.as_bytes()).unwrap();
            assert_eq!(c, LvmCommands::default(), "{talk}");
        }
    }

    #[test]
    fn a_command_not_understood_is_shown() {
        // autorewritten
        for bad in [
            "# lvm",
            "# echo y | lvm",
            "# lvm lvconvert x",
            "# echo y | lvm vgremove x",
            "# lvm vgcreate",
            "# lvm vgcreate -s 4.00m",
            "# lvm vgcreate a -s",
            "# lvm vgcreate a -l",
            "# lvm vgcreate a -s 4 /dev/a",
            "# lvm vgcreate a -x /dev/a",
            "# lvm vgcreate a b",
            "# echo y | lvm lvcreate -l 4 a",
            "# echo y | lvm lvcreate -n a b",
            "# echo y | lvm lvcreate -l 4 -n a",
            "# echo y | lvm lvcreate -l 4 -n a b c",
            "# echo y | lvm lvcreate -l 4 -n a -x b",
            "# echo y | lvm lvcreate -l 4 -n a/b c",
            "# echo y | lvm lvcreate -l 4 -n a b/c",
            // The last one counts, but each has to be a size.
            "# echo y | lvm lvcreate -l x -l 4 -n a b",
            "(mkfs -t foo /dev/a or something like that)",
            "(mkfs -t foo /dev/a/b/c or something like that)",
            "(mkfs -t foo a/b or something like that)",
            "  # lvm x  ",
            "# lvm vgscan \u{1b}[2J",
        ] {
            let e = commands(format!("\n{bad}\n# lvm worse\n").as_bytes()).unwrap_err();
            assert_eq!((&*e.what, e.line, &*e.text), ("i-want-my-lvm", 2, bad));
        }
        // The first bad line is told, be it a command or no text at all.
        let e = commands(b"# lvm x\n\xff\n").unwrap_err();
        assert_eq!((e.line, &*e.text), (1, "# lvm x"));
        assert_eq!(commands(b"\xff\n# lvm x\n").unwrap_err().line, 1);
    }

    #[test]
    fn nothing_is_made_twice() {
        // autorewritten
        for twice in [
            "# lvm vgcreate a -s 4.00m\n# lvm vgcreate a",
            "# lvm lvcreate -l 4 -n a b\n# lvm lvcreate -l 4 -n a b",
            // Nor after it was only named.
            "(mkfs -t foo /dev/b/a or\n# lvm lvcreate -l 4 -n a b",
        ] {
            assert_eq!(commands(twice.as_bytes()).unwrap_err().line, 2, "{twice}");
        }
        // The same name in another group is another volume.
        let c = commands(b"# lvm lvcreate -l 4 -n a b\n# lvm lvcreate -l 4 -n a c\n").unwrap();
        assert_eq!(c.volumes.len(), 2);
        // Of an option given twice the last one counts.
        let c = commands(
            b"# lvm vgcreate g -s 4.00m -s 8.00m\n\
              # lvm lvcreate -l 4 -n a -l 5%VG -n b g\n",
        )
        .unwrap();
        assert_eq!(c.groups[0].extent_bytes, Some(8 << 20));
        assert_eq!(c.volumes, [volume("g", "b", Some(LvmSize::Percent(5)))]);
    }

    #[test]
    fn an_extent_is_whole_units() {
        // autorewritten
        for (text, bytes) in [
            ("128.00k", 128 << 10),
            ("04.0m", 4 << 20),
            ("1.00g", 1 << 30),
            ("16777215.0t", 16_777_215 << 40),
        ] {
            let c = commands(format!("# lvm vgcreate a -s {text}").as_bytes()).unwrap();
            assert_eq!(c.groups[0].extent_bytes, Some(bytes), "{text}");
        }
        for text in [
            "4",
            "4m",
            "4.m",
            ".0m",
            "4.0",
            "4.00M",
            "4.00\u{e9}",
            "+4.00m",
            "4.50m",
            "4.05m",
            "4.0.0m",
            "0.00m",
            "16777217.0t",
            "99999999999999999999.00m",
        ] {
            let line = format!("# lvm vgcreate a -s {text}");
            assert_eq!(commands(line.as_bytes()).unwrap_err().text, line);
        }
    }

    #[test]
    fn a_volume_has_a_percentage_or_extents() {
        // autorewritten
        for (text, size) in [
            ("0", LvmSize::Extents(0)),
            ("18446744073709551615", LvmSize::Extents(u64::MAX)),
            ("0%VG", LvmSize::Percent(0)),
            ("0100%VG", LvmSize::Percent(100)),
        ] {
            let c = commands(format!("# lvm lvcreate -l {text} -n a b").as_bytes()).unwrap();
            assert_eq!(c.volumes, [volume("b", "a", Some(size))], "{text}");
        }
        for text in [
            "-4",
            "+5",
            "18446744073709551616",
            "%VG",
            "+5%VG",
            "101%VG",
            "256%VG",
            "5%FREE",
        ] {
            let line = format!("# lvm lvcreate -l {text} -n a b");
            assert_eq!(commands(line.as_bytes()).unwrap_err().text, line);
        }
    }

    #[test]
    fn endless_volumes_are_refused() {
        let line = |n| format!("(mkfs -t foo /dev/vg0/lv{n} or something like that)\n");
        let mut text: String = (0..=VOLUMES_MAX).map(line).collect();
        assert_eq!(commands(text.as_bytes()).unwrap().volumes.len(), 4097);
        text.push_str(&line(VOLUMES_MAX + 1));
        assert_eq!(commands(text.as_bytes()).unwrap_err().line, 4098);
    }
}
