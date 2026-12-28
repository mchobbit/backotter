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
    let all = v.as_object().map(Vec::as_slice);
    all.ok_or_else(|| format!("{of} isn't a section"))
}

fn known(v: &Value, of: &str, keys: &[&str]) -> Result<(), String> {
    match fields(v, of)?
        .iter()
        .find(|(k, _)| !keys.contains(&k.as_str()))
    {
        Some((k, _)) => Err(format!("{of}: {k} isn't known")),
        None => Ok(()),
    }
}

/// A flag LVM needs to know of to use the group rightly is one we need to
/// know of too.
fn flags(v: &Value, of: &str, allowed: &[&str]) -> Result<(), String> {
    let none = Vec::new();
    for (key, allowed) in [("status", allowed), ("flags", &[])] {
        let list = match v.get(key) {
            Some(list) => list
                .as_array()
                .ok_or_else(|| format!("{of}: {key} isn't a list"))?,
            None if key == "flags" => &none,
            None => return Err(format!("{of} has no status")),
        };
        for f in list {
            let f = f.as_str().unwrap_or_default();
            if !allowed.contains(&f) {
                return Err(format!("{of} has the flag {f}, which isn't known"));
            }
        }
    }
    Ok(())
}

fn flag(v: &Value, name: &str) -> bool {
    let all = v.get("status").and_then(Value::as_array);
    all.into_iter().flatten().any(|f| f.as_str() == Some(name))
}

fn number(v: &Value, of: &str, key: &str) -> Result<u64, String> {
    let n = v.get(key).and_then(Value::as_u64);
    n.ok_or_else(|| format!("{of} has no {key}"))
}

fn text_of<'a>(v: &'a Value, of: &str, key: &str) -> Result<&'a str, String> {
    let t = v.get(key).and_then(Value::as_str);
    t.ok_or_else(|| format!("{of} has no {key}"))
}

/// Six characters, five times four, six.
fn id<'a>(v: &'a Value, of: &str) -> Result<&'a str, String> {
    let id = text_of(v, of, "id")?;
    let letters = id
        .bytes()
        .all(|b| b == b'-' || super::volumes::id_letter(b));
    let whole = letters && id.split('-').map(str::len).eq([6, 4, 4, 4, 4, 4, 6]);
    whole
        .then_some(id)
        .ok_or_else(|| format!("{of}'s id has the wrong form: {id}"))
}

fn name_ok(name: &str) -> bool {
    let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'.' | b'-');
    let whole = (1..=127).contains(&name.len()) && name.bytes().all(ok);
    whole && !name.starts_with('-') && !matches!(name, "." | "..")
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
    let words: Vec<_> = line.split_ascii_whitespace().collect();
    let command = match words[..] {
        ["#", "lvm", ..] => &words[2..],
        ["#", "echo", "y", "|", "lvm", ..] => &words[5..],
        ["(mkfs", "-t", "foo", device, "or", ..] => {
            let (group, name) = device.strip_prefix("/dev/")?.split_once('/')?;
            // Mindi loses the `lvcreate` line of some, but not this one.
            return volume_named(out, group, name, None);
        }
        _ => return Some(()),
    };
    match command.split_first()? {
        (&("vgchange" | "vgscan"), _) => Some(()),
        (&"pvcreate", rest) => {
            let devices = rest.iter().filter(|w| w.starts_with('/'));
            out.pvs.extend(devices.map(ToString::to_string));
            Some(())
        }
        (&"vgcreate", [name, rest @ ..]) => {
            let mut group = LvmGroup {
                name: name_ok(name).then(|| (*name).into())?,
                extent_bytes: None,
                pvs: Vec::new(),
            };
            let mut words = rest.iter();
            while let Some(&w) = words.next() {
                match w {
                    "-l" | "-p" => {
                        words.next()?;
                    }
                    "-s" => group.extent_bytes = Some(extent(words.next()?)?),
                    _ if w.starts_with('/') => group.pvs.push(w.into()),
                    _ => return None,
                }
            }
            let new = out.groups.iter().all(|g| g.name != group.name);
            new.then(|| out.groups.push(group))
        }
        (&"lvcreate", rest) => {
            let (mut size, mut name, mut group) = (None, None, None);
            let mut words = rest.iter();
            while let Some(&w) = words.next() {
                match w {
                    "-l" => size = Some(lv_size(words.next()?)?),
                    "-n" => name = Some(*words.next()?),
                    "-i" | "-I" | "-r" => {
                        words.next()?;
                    }
                    _ if !w.starts_with('-') && group.is_none() => group = Some(w),
                    _ => return None,
                }
            }
            volume_named(out, group?, name?, Some(size?))
        }
        _ => None,
    }
}

fn volume_named(
    out: &mut LvmCommands,
    group: &str,
    name: &str,
    size: Option<LvmSize>,
) -> Option<()> {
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
    let unit = match text.chars().next_back()? {
        'k' => 10,
        'm' => 20,
        'g' => 30,
        't' => 40,
        _ => return None,
    };
    let (whole, part) = text[..text.len() - 1]
        .split_once('.')
        .unwrap_or((text, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    // An extent is a power of two or a multiple of 128 KiB, so a part of a
    // unit would have been shown rounded.
    let whole =
        Some(whole).filter(|w| digits(w) && digits(part) && part.bytes().all(|b| b == b'0'));
    let n: u64 = whole?.parse().ok()?;
    n.checked_mul(1 << unit).filter(|&n| n > 0)
}

/// `89%VG`, or extents where that would be 0.
fn lv_size(text: &str) -> Option<LvmSize> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    match text.strip_suffix("%VG") {
        Some(p) => {
            let p = p.parse().ok().filter(|&n| n <= 100 && digits(p))?;
            Some(LvmSize::Percent(p))
        }
        None => Some(LvmSize::Extents(
            text.parse().ok().filter(|_| digits(text))?,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Small;
    use crate::layout::gather::fixture;

    const VG: &str = "rl_rocky10-lvm";

    fn real() -> String {
        let files = fixture::load("rlvm").files;
        match &files["etc/lvm/backup/rl_rocky10-lvm"] {
            Small::Bytes(b) => String::from_utf8(b.clone()).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    fn parse(text: &str) -> Result<VgText, NotUnderstood> {
        backup(VG, text.as_bytes())
    }

    #[test]
    fn the_real_group() {
        let vg = parse(&real()).unwrap();
        assert_eq!(vg.odd, []);
        let at = |path: &[&str]| {
            let v = path
                .iter()
                .try_fold(&vg.group, |v, k| match k.parse::<usize>() {
                    Ok(i) => v.as_array()?.get(i),
                    Err(_) => v.get(k),
                });
            v.cloned().unwrap_or_else(|| panic!("{path:?}"))
        };
        let text = |path: &[&str]| at(path).as_str().unwrap().to_owned();
        let number = |path: &[&str]| at(path).as_u64().unwrap();
        assert_eq!(text(&["id"]), "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0");
        assert_eq!(
            (number(&["seqno"]), number(&["extent_size_bytes"])),
            (3, 4 << 20)
        );
        let pv = |k| ["physical_volumes", "0", k];
        assert_eq!(text(&pv("id")), "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9");
        assert_eq!(
            (number(&pv("pe_start_bytes")), number(&pv("pe_count"))),
            (1 << 20, 3839)
        );
        for (i, name, id, extents, first) in [
            (
                "0",
                "swap",
                "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
                410,
                0,
            ),
            (
                "1",
                "root",
                "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
                3429,
                410,
            ),
        ] {
            let lv = |k| ["logical_volumes", i, k];
            assert_eq!(
                (text(&lv("name")), text(&lv("id"))),
                (name.into(), id.into())
            );
            assert_eq!(number(&lv("size_bytes")), extents << 22);
            let seg = |k| ["logical_volumes", i, "segments", "0", k];
            assert_eq!(number(&seg("extent_count")), extents);
            let stripes = ["logical_volumes", i, "segments", "0", "stripes", "1"];
            assert_eq!(number(&stripes), first);
        }
    }

    #[test]
    fn what_vg_summary_would_pass_over_is_refused() {
        let good = real();
        for (from, to) in [
            ("version = 1", "version = 2"),
            ("contents = \"Text", "contents = \"Next"),
            ("rl_rocky10-lvm {", "other {"),
            ("creation_host = \"rocky10-lvm\"", "lock = 1"),
            ("format = \"lvm2\"", "format = \"lvm1\""),
            ("\"RESIZEABLE\"", "\"CLUSTERED\""),
            ("\"ALLOCATABLE\"", "\"MISSING\""),
            ("\"VISIBLE\"", "\"LOCKED\""),
            ("flags = []", "flags = [\"NEW\"]"),
            ("max_lv = 0", "lock_type = \"sanlock\""),
            ("max_lv = 0", "something = 0"),
            ("extent_size = 8192", "extent_size = 0"),
            ("extent_size = 8192", "extent_size = 9223372036854775807"),
            ("pe_count = 3839", "pe_count = 9007199254740991"),
            ("dev_size = 31451136", "dev_size = 9223372036854775807"),
            ("max_lv = 0", "max_lv = 1"),
            ("Wfc2aK-2Gx5", "Wfc2aK2Gx5"),
            ("Kz85h6-WNR2", "Kz85h6/WNR2"),
            ("swap {", "\"../x\" {"),
            ("segment_count = 1", "segment_count = 2"),
            ("start_extent = 0", "start_extent = 1"),
            ("segment1 {", "segment2 {"),
            ("extent_count = 410", "extent_count = 0"),
            ("extent_count = 410", "extent_count = 9223372036854775807"),
            ("stripe_count = 1", "stripe_count = 2"),
            ("stripe_count = 1", "stripe_count = 0"),
            ("stripe_count = 1", "stripe_count = 1\nnew = 1"),
            ("\"pv0\", 0", "\"pv1\", 0"),
            ("\"pv0\", 0", "\"pv0\", 3430"),
            ("\"pv0\", 0", "\"pv0\", 18446744073709551615"),
            ("\"pv0\", 0", "\"pv0\""),
            ("creation_time = 1793888212", "origin = \"x\""),
            ("creation_time = 1793888212", ""),
            ("creation_host = \"localhost.localdomain\"", ""),
            ("creation_time = 1793957150", ""),
            ("creation_host = \"rocky10-lvm\"", ""),
            ("max_lv = 0", ""),
            ("metadata_copies = 0", "metadata_copies = \"0\""),
            ("device = \"/dev/vda3\"", ""),
            // An id there twice, and a name that is a path.
            (
                "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
                "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
            ),
            ("pv0 {", "\"../pv0\" {"),
        ] {
            assert!(good.contains(from), "{from}");
            let e = parse(&good.replacen(from, to, 1));
            let e = e.map(|_| ()).expect_err(to);
            assert_eq!(e.what, "/etc/lvm/backup/rl_rocky10-lvm");
        }
        assert!(backup("other", good.as_bytes()).is_err());
        let end = good.rfind('}').unwrap();
        for n in 0..end {
            assert!(parse(&good[..n]).is_err(), "{n}");
        }
        assert!(parse(&format!("{good}\nmore {{\nid = \"a\"\nseqno = 1\n}}\n")).is_err());
        assert!(parse(&good.replacen('#', "# \u{e9}\u{1b}", 1)).is_ok());
        assert!(parse(&good.replacen("rocky10-lvm\"\t#", "rocky\u{1b}\"\t#", 1)).is_err());
    }

    #[test]
    fn stripes_newer_keys_and_a_shared_locks_absence() {
        let text = real()
            .replace(
                "device = \"/dev/vda3\"",
                "device_id_type = \"sys_wwid\"\ndevice_id = \"naa.5\"\ndevice = \"/dev/vda3\"",
            )
            .replace(
                "max_lv = 0",
                "max_lv = 0\nlock_type = \"none\"\nsystem_id = \"\"",
            )
            .replacen("stripe_count = 1", "stripe_count = 2\nstripe_size = 128", 1)
            .replacen("\"pv0\", 0", "\"pv0\", 0,\n\"pv0\", 205", 1);
        let vg = parse(&text).unwrap_or_else(|e| panic!("{e:?}"));
        let lvs = vg
            .group
            .get("logical_volumes")
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(
            lvs[0].get("size_bytes").and_then(Value::as_u64),
            Some(410 << 22)
        );
        assert!(parse(&text.replace("stripe_size = 128", "")).is_err());
        assert!(parse(&text.replacen("extent_count = 410", "extent_count = 411", 1)).is_err());
    }

    #[test]
    fn what_cannot_be_written_to_is_said_so() {
        let good = real();
        // One flag of the group, then of its PV and of a volume.
        let (group, lv) = good.split_once("logical_volumes").unwrap();
        for (text, want) in [
            (group.replacen(", \"WRITE\"", "", 1), "read-only"),
            (group.replacen("\"READ\", ", "", 1), "read-only"),
        ] {
            let e = parse(&format!("{text}logical_volumes{lv}")).unwrap_err();
            assert!(e.text.contains(want), "{}", e.text);
        }
        let e = parse(&good.replacen(", \"VISIBLE\"", "", 1)).unwrap_err();
        assert!(e.text.contains("swap is hidden"), "{}", e.text);
        // `pvchange -xn`, `vgchange -xn` and `lvchange -pr`: `load` does it.
        let lv = lv.replacen("\"WRITE\", ", "", 1);
        let text = format!("{group}logical_volumes{lv}");
        let text = text.replacen("\"ALLOCATABLE\"", "", 1);
        parse(&text.replacen("\"RESIZEABLE\", ", "", 1)).unwrap();
    }

    #[test]
    fn stripes_have_a_size_that_lvm_takes() {
        for (size, ok) in [
            (4, false),
            (8, true),
            (100, false),
            (8192, true),
            (16384, false),
        ] {
            let two = format!("stripe_count = 2\nstripe_size = {size}");
            let text = real().replacen("stripe_count = 1", &two, 1);
            let text = text.replacen("\"pv0\", 0", "\"pv0\", 0,\n\"pv0\", 205", 1);
            assert_eq!(parse(&text).is_ok(), ok, "{size}");
        }
    }

    /// Each of these took minutes, or was a panic.
    #[test]
    fn a_crowded_or_endless_file_is_refused() {
        let key = |i: usize| format!("k{i} = 1\n");
        let keys = |n| (0..n).map(key).collect::<Vec<_>>().concat();
        let e = parse(&format!("{}{}", keys(200_000), real())).unwrap_err();
        assert!(e.text.contains("too many entries"), "{}", e.text);
        let text = real().replacen("seqno", &format!("{}seqno", keys(200_000)), 1);
        assert!(parse(&text).unwrap_err().text.contains("too many entries"));
        // In a text it is no key.
        let long = format!("description = \"{}\"", "={ \\\" ".repeat(5000));
        let at = real().find("description").unwrap();
        let end = at + real()[at..].find('\n').unwrap();
        parse(&format!("{}{long}{}", &real()[..at], &real()[end..])).unwrap();

        // `vg_summary` multiplies the extents of any volume.
        let thin = real().replacen("\"striped\"", "\"thin\"", 1);
        let text = thin.replacen("extent_count = 410", "extent_count = 9007199254740991", 1);
        assert!(parse(&text).unwrap_err().text.contains("too big"));
    }

    #[test]
    fn other_kinds_of_volume_are_named() {
        let text = real().replacen("\"striped\"", "\"thin-pool\"\nmetadata = \"x\"", 1);
        let text = text.replacen("\"VISIBLE\"", "\"SOMETHING\"", 1);
        let vg = parse(&text).unwrap();
        assert_eq!(vg.odd, [("swap".into(), "thin-pool".into())]);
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
        let all = fixture::load("rlvm").records;
        let Small::Bytes(text) = &all["tmp/i-want-my-lvm"] else {
            panic!("{all:?}");
        };
        let c = commands(text).unwrap();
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
        let c = commands(
            b"# lvm vgcreate vg0 -l 0 -p 0 -s 32.00m /dev/sda2 /dev/sdb1 \n\
              # echo y | lvm lvcreate -l 89%VG -n root vg0\n\
              # echo y | lvm lvcreate  -i 2 -I 64 -r auto -l 12 -n swap vg0\n\
              (mkfs -t foo /dev/vg0/root or something like that)\n",
        )
        .unwrap();
        assert_eq!(
            (c.groups[0].extent_bytes, c.groups[0].pvs.len()),
            (Some(32 << 20), 2)
        );
        let sizes = [Some(LvmSize::Percent(89)), Some(LvmSize::Extents(12))];
        assert_eq!(
            c.volumes,
            [
                volume("vg0", "root", sizes[0]),
                volume("vg0", "swap", sizes[1])
            ]
        );
        for bad in [
            "# lvm",
            "# lvm lvconvert x",
            "# echo y | lvm vgremove x",
            "# lvm vgcreate",
            "# lvm vgcreate -s 4.00m",
            "# lvm vgcreate a -s 4.50m /dev/a",
            "# lvm vgcreate a -s 4 /dev/a",
            "# lvm vgcreate a -s 99999999999999999.00t /dev/a",
            "# lvm vgcreate a b",
            "# echo y | lvm lvcreate -l 101%VG -n a b",
            "# echo y | lvm lvcreate -l 4 a",
            "# echo y | lvm lvcreate -l -4 -n a b",
            "# echo y | lvm lvcreate -l 4 -n a/b c",
            "(mkfs -t foo /dev/a or something like that)",
            "# lvm vgscan \u{1b}[2J",
        ] {
            assert_eq!(
                commands(format!("\n{bad}\n").as_bytes()).unwrap_err().line,
                2,
                "{bad}"
            );
        }
        let twice = "# echo y | lvm lvcreate -l 4 -n a b\n".repeat(2);
        assert!(commands(twice.as_bytes()).is_err());
    }
}
