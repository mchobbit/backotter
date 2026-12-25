//! LVM: groups, volumes and their `dm_devices`, with and without
//! `/etc/lvm/backup`.

use super::disks::split;
use super::facts::Facts;
use super::fdisk::Disk;
use super::lvm::{LvmGroup, LvmSize, LvmVolume, VgText};
use super::make::{MADE_UP, Words, Work, device as is_device, lvm_name, made_hex};
use super::mountlist::MountRow;
use super::{Bad, Found, Whence, refs, refuse, show::size};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// A volume group as the records name it, before it is known to be needed.
#[derive(Debug, Clone)]
pub(super) struct Group<'a> {
    pub name: String,
    /// Its PVs by their devices, `vda3`.
    pub pvs: Vec<String>,
    file: &'a Found<VgText>,
    commands: Option<&'a LvmGroup>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Volumes {
    /// `storage.lvm.volume_groups[]`.
    pub groups: Vec<Value>,
    /// In the order of `storage.dm_devices[]`.
    pub lvs: Vec<Lv>,
}

#[derive(Debug, Clone)]
pub(super) struct Lv {
    /// `dm-0`.
    pub name: String,
    pub vg: String,
    pub volume: String,
    pub dm_name: String,
    pub bytes: u64,
    /// The PVs it lies on.
    pub slaves: Vec<String>,
}

/// The name device-mapper gives LV: a `-` of LVM's names is doubled, so that
/// the one between them can be told.
pub(super) fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// The other way.  `None`: it isn't a name LVM makes.
pub(super) fn undo(dm: &str) -> Option<(String, String)> {
    // The one between them is the odd one of a run, and the last of it: LV
    // names don't start with one.
    let (mut at, mut run) = (None, 0);
    for (i, b) in dm.bytes().chain([0]).enumerate() {
        if b == b'-' {
            run += 1;
        } else if run % 2 == 1 {
            at = Some(i - 1);
            break;
        } else {
            run = 0;
        }
    }
    let at = at?;
    let part = |p: &str| p.replace("--", "-");
    let (vg, lv) = (part(dm.get(..at)?), part(dm.get(at + 1..)?));
    (lvm_name(&vg) && lvm_name(&lv)).then_some((vg, lv))
}

/// udev's links to mapped devices by their names.  The hardware is not in
/// them: `/dev/disk/by-id/dm-name-X` is `/dev/mapper/X` on any disk.
pub(super) const BY_NAME: &str = "/dev/disk/by-id/dm-name-";

/// PATH, or `/dev/mapper/X` for the link by that name.
pub(super) fn unlinked(path: &str) -> Cow<'_, str> {
    let name = path.strip_prefix(BY_NAME);
    name.map_or(Cow::Borrowed(path), |n| format!("/dev/mapper/{n}").into())
}

/// Group and volume of a path to one.
pub(super) fn lv_of(path: &str) -> Option<(String, String)> {
    let path = unlinked(path);
    let name = path.strip_prefix("/dev/")?;
    match name.split_once('/')? {
        ("mapper", dm) => undo(dm),
        (vg, lv) if lvm_name(vg) && lvm_name(lv) => Some((vg.into(), lv.into())),
        _ => None,
    }
}

/// Whether two paths name one device: an LV has two.
pub(super) fn same(a: &str, b: &str) -> bool {
    a == b || lv_of(a).is_some_and(|a| lv_of(b) == Some(a))
}

/// What is equal for two paths if they are the `same`: an LV's group and
/// name, else the path alone.
pub(super) fn one_name(path: &str) -> (String, String) {
    lv_of(path).unwrap_or_else(|| (String::new(), path.into()))
}

fn rows(facts: &Facts) -> &[MountRow] {
    facts.mountlist.here().map_or(&[], |r| r)
}

fn is_pv(r: &MountRow) -> bool {
    r.mount == "lvm"
}

/// The rows of the mountlist that are LVs.  Their size says so.
fn lv_rows(facts: &Facts) -> impl Iterator<Item = (String, String)> {
    let lvm = |r: &&MountRow| r.size == super::mountlist::RowSize::Lvm && !is_pv(r);
    rows(facts)
        .iter()
        .filter(lvm)
        .filter_map(|r| lv_of(&r.device))
}

fn listed(facts: &Facts) -> &[LvmVolume] {
    facts.lvm_commands.here().map_or(&[], |c| &c.volumes)
}

/// The LVs fdisk lists, and their bytes.
fn seen(facts: &Facts) -> BTreeMap<String, u64> {
    let lv = |d: &Disk| Some((d.device.strip_prefix("/dev/mapper/")?.to_string(), d.bytes));
    let disks = facts.fdisk.here().into_iter().flatten();
    disks.filter(|d| d.fault.is_none()).filter_map(lv).collect()
}

/// Every LV some record names, by group and name.
pub(super) fn known(facts: &Facts) -> BTreeSet<(String, String)> {
    let mut all: BTreeSet<_> = lv_rows(facts).collect();
    all.extend(
        listed(facts)
            .iter()
            .map(|v| (v.group.clone(), v.name.clone())),
    );
    for (vg, text) in &facts.lvm_backups {
        for lv in text
            .here()
            .into_iter()
            .flat_map(|t| t.group.arr_at(&["logical_volumes"]))
        {
            all.extend(lv.get_str("name").map(|lv| (vg.clone(), lv.to_string())));
        }
    }
    all
}

/// The live groups.  A file in `/etc/lvm/backup` alone doesn't make one: it
/// stays when the group is gone.
pub(super) fn groups(facts: &Facts) -> Vec<Group<'_>> {
    static ABSENT: Found<VgText> = Found::Absent;
    let commands = facts.lvm_commands.here().map_or(&[][..], |c| &c.groups);
    let mut names: BTreeSet<String> = commands.iter().map(|g| g.name.clone()).collect();
    names.extend(lv_rows(facts).map(|(vg, _)| vg));
    let pvs: Vec<&MountRow> = rows(facts).iter().filter(|r| is_pv(r)).collect();
    let id_of = |r: &MountRow| r.id.clone().unwrap_or_default();
    for (name, text) in &facts.lvm_backups {
        let ids = text
            .here()
            .map_or(&[][..], |t| t.group.arr_at(&["physical_volumes"]));
        let mine = |r: &&&MountRow| ids.iter().any(|p| p.get_str("id") == Some(&id_of(r)));
        if names.is_empty() && pvs.iter().any(|r| mine(&r)) {
            names.insert(name.clone());
        }
    }
    let device = |r: &MountRow| r.device.trim_start_matches("/dev/").to_string();
    let only = names.len() == 1;
    let of = |name: String| {
        let file = facts.lvm_backups.get(&name).unwrap_or(&ABSENT);
        let commands = commands.iter().find(|g| g.name == name);
        let mut mine: Vec<String> = Vec::new();
        if let Some(t) = file.here() {
            for p in t.group.arr_at(&["physical_volumes"]) {
                let row = pvs.iter().find(|r| p.get_str("id") == Some(&id_of(r)));
                // Mindi leaves out a device without a number in its name.
                let hint = p
                    .get_str("device_hint")
                    .and_then(|h| h.strip_prefix("/dev/"));
                let whole = hint.filter(|h| is_device(h) && split(h).is_none());
                mine.extend(row.map(|r| device(r)).or(whole.map(Into::into)));
            }
        }
        for p in commands.iter().flat_map(|c| &c.pvs) {
            mine.push(p.trim_start_matches("/dev/").to_string());
        }
        if mine.is_empty() && only {
            mine.extend(pvs.iter().map(|r| device(r)));
        }
        let mut once = BTreeSet::new();
        mine.retain(|p| once.insert(p.clone()));
        Group {
            name,
            pvs: mine,
            file,
            commands,
        }
    };
    names.into_iter().map(of).collect()
}

impl Group<'_> {
    /// Whether the device at PATH is an LV of this group.
    pub(super) fn has(&self, path: &str) -> bool {
        lv_of(path).is_some_and(|(vg, _)| vg == self.name)
    }
}

fn stale(group: &str, why: &str) -> Refusal {
    Refusal::new(
        "lvm_stale",
        format!("/etc/lvm/backup/{group} isn't the volume group as it was at the backup: {why}"),
    )
}

/// One LV before it has a `dm-N`.
struct Volume {
    vg: String,
    lv: String,
    bytes: u64,
    /// On which devices it lies, and where.
    runs: Vec<Run>,
}

impl Volume {
    /// Its devices, each once.
    fn slaves(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for (device, _, _) in &self.runs {
            if !all.contains(device) {
                all.push(device.clone());
            }
        }
        all
    }
}

/// The groups on the layout's disks.
///
/// # Errors
///
/// `lvm_segment`, `lvm_stale`, `whole_disk`, or a file that isn't understood.
pub(super) fn plan(work: &mut Work<'_>, groups: &[Group<'_>]) -> Result<(), Refusal> {
    let mut all = Vec::new();
    let mut owner = BTreeMap::new();
    for g in groups {
        for p in &g.pvs {
            if let Some(other) = owner.insert(p, &g.name) {
                let text = format!(
                    "/dev/{} is a part of the volume group {other} by one record, but of {} by \
                     another",
                    show(p.as_bytes()),
                    g.name
                );
                return Err(Refusal::new("records_disagree", text));
            }
        }
        let here = |p: &String| work.part(p).is_some();
        let disk = |p: &String| split(p).map_or(p.clone(), |s| s.0.to_string());
        let skipped = |d: &String| work.skipped.contains(d);
        // All its disks go together.
        if let Some(d) = g.pvs.iter().map(disk).find(skipped) {
            let of = work.marks.away.get(&d).copied().flatten();
            work.marks.away.insert(g.name.clone(), of);
            continue;
        }
        if g.pvs.is_empty() {
            no_disk(work, g)?;
            continue;
        }
        if let Some(p) = g.pvs.iter().find(|p| split(p).is_none()) {
            return Err(whole_disk(
                &format!("/dev/{p}"),
                &format!("the volume group {}", g.name),
            ));
        }
        if let Some(p) = g.pvs.iter().find(|p| !here(p)) {
            return Err(Refusal::new(
                "disk_unreadable",
                format!(
                    "the records name /dev/{} as a part of the volume group {}, but no \
                     partition table has it",
                    show(p.as_bytes()),
                    g.name
                ),
            ));
        }
        let (value, lvs) = match g.file {
            Found::Here(text) => from_file(work, g, text)?,
            Found::Bad(Bad::NotUnderstood(n)) => return Err(n.clone().into()),
            Found::Absent | Found::Bad(Bad::Unreadable { .. }) => made_up(work, g)?,
        };
        work.volumes.groups.push(value);
        all.extend(lvs);
    }
    number(work, &all);
    for l in &work.volumes.lvs {
        let paths = [
            l.name.clone(),
            format!("mapper/{}", l.dm_name),
            format!("{}/{}", l.vg, l.volume),
        ];
        let all = paths.into_iter().map(|p| (p, l.name.clone()));
        work.lv_names.extend(all);
    }
    for (k, lv) in work.volumes.lvs.clone().iter().enumerate() {
        let path = format!("/storage/dm_devices/{k}/name");
        work.marks
            .value(path, Whence::Derived, &format!("{}/{}", lv.vg, lv.volume));
    }
    Ok(())
}

/// A group that no record has a disk of.
fn no_disk(work: &mut Work<'_>, g: &Group<'_>) -> Result<(), Refusal> {
    let listed = |t: &VgText| t.group.arr_at(&["physical_volumes"]).first().cloned();
    if let Some(p) = &g.file.here().and_then(listed) {
        return Err(lost_pv(g, p));
    }
    let facts = work.facts;
    let on: Vec<&MountRow> = rows(facts).iter().filter(|r| g.has(&r.device)).collect();
    let mut mounts = on.iter().map(|r| r.mount.as_str());
    if let Some(m) = mounts.find(|m| refuse::needed(facts, m)) {
        return Err(Refusal::new(
            "disk_unreadable",
            format!(
                "the records name the volume group {}, with {}, but none says which disks it is on",
                g.name,
                show(m.as_bytes())
            ),
        ));
    }
    let what = format!("the volume group {} isn't made", g.name);
    let why = "no record says which disks it is on, and nothing on it is in the backup";
    refs::not_made(work, what, why, &on, None);
    work.marks.away(&g.name);
    Ok(())
}

/// `dm-N` as the source had it, where the size alone says which it is; the
/// rest get the numbers left, in their order.
fn number(work: &mut Work<'_>, all: &[Volume]) {
    let rows = work.facts.partitions.here().into_iter().flatten();
    let dm: Vec<(u32, u64)> = rows
        .filter_map(|(n, kib)| Some((n.strip_prefix("dm-")?.parse().ok()?, kib.checked_mul(1024)?)))
        .collect();
    let mut taken: BTreeMap<u32, usize> = BTreeMap::new();
    for (i, v) in all.iter().enumerate() {
        let twins = all.iter().filter(|o| o.bytes == v.bytes).count();
        let mut fits = dm.iter().filter(|(_, b)| *b == v.bytes);
        if let (1, Some((n, _)), None) = (twins, fits.next(), fits.next()) {
            taken.entry(*n).or_insert(i);
        }
    }
    let have: BTreeSet<usize> = taken.values().copied().collect();
    let mut free = 0;
    for i in (0..all.len()).filter(|i| !have.contains(i)) {
        while taken.contains_key(&free) {
            free += 1;
        }
        taken.insert(free, i);
    }
    let lv = |(n, i): (u32, usize)| {
        let v = &all[i];
        Lv {
            name: format!("dm-{n}"),
            vg: v.vg.clone(),
            volume: v.lv.clone(),
            dm_name: dm_name(&v.vg, &v.lv),
            bytes: v.bytes,
            slaves: v.slaves(),
        }
    };
    work.volumes.lvs = taken.into_iter().map(lv).collect();
}

fn number_of(v: &Value, key: &str, group: &str) -> Result<u64, Refusal> {
    v.get_u64(key).ok_or_else(|| {
        let what = v.get_str("name").unwrap_or(group);
        Refusal::new(
            "not_understood",
            format!("/etc/lvm/backup/{group} isn't understood: {what} has no usable {key}"),
        )
    })
}

/// A PV of a file or a device, the first of a run of its extents, and how
/// many they are.
type Run = (String, u64, u64);

/// The extents an LV's segments take, and how many in all.
fn extents(lv: &Value, group: &str) -> Result<(Vec<Run>, u64), Refusal> {
    let bad = || {
        let what = lv.get_str("name").unwrap_or("a volume");
        Refusal::new(
            "not_understood",
            format!("/etc/lvm/backup/{group} isn't understood: the segments of {what}"),
        )
    };
    let (mut all, mut total) = (Vec::new(), 0u64);
    for s in lv.arr_at(&["segments"]) {
        let count = number_of(s, "extent_count", group)?;
        let stripes = s.arr_at(&["stripes"]);
        let n = u64::try_from(stripes.len() / 2).unwrap_or(0);
        if n == 0 || stripes.len() % 2 != 0 || count == 0 || count % n != 0 {
            return Err(bad());
        }
        for pair in stripes.chunks(2) {
            let (Some(pv), Some(first)) = (pair[0].as_str(), pair[1].as_u64()) else {
                return Err(bad());
            };
            all.push((pv.to_string(), first, count / n));
        }
        total = total.checked_add(count).ok_or_else(bad)?;
    }
    Ok((all, total))
}

/// Of a PV: its device, how many extents it has, and those in use, each run
/// with its end.
type Used = (String, u64, Vec<(u64, u64)>);

/// LVM's label is in the first four sectors, and what follows it is on the next
/// page.
const LVM_LABEL: u64 = 4096;
/// Where LVM has the first extent, unless it was told otherwise or the disk
/// asks for more: since 2.02.73, of 2010.
const LVM_START: u64 = 1 << 20;

/// How many extents of EXTENT bytes the PV P has, if DEVICE, with sectors of SECTOR
/// bytes, has room for them.
fn pv_extents(
    p: &Value,
    group: &str,
    extent: u64,
    device: &str,
    sector: u64,
) -> Result<u64, Refusal> {
    let number = |key| number_of(p, key, group);
    let (size, start) = (number("dev_size_bytes")?, number("pe_start_bytes")?);
    let count = number("pe_count")?;
    let end = count.checked_mul(extent).and_then(|n| n.checked_add(start));
    let why = if start < LVM_LABEL {
        "its extents begin where LVM has its own label on"
    } else if start % sector != 0 {
        "its extents begin inside a sector of"
    } else if end.is_none_or(|e| e > size) {
        "its extents don't fit on"
    } else {
        return Ok(count);
    };
    Err(stale(group, &format!("{why} {device}")))
}

/// The group as its file has it, once nothing speaks against the file.
fn from_file(
    work: &mut Work<'_>,
    g: &Group<'_>,
    text: &VgText,
) -> Result<(Value, Vec<Volume>), Refusal> {
    if let Some((lv, kind)) = text.odd.first() {
        let (lv, kind) = (show(lv.as_bytes()), show(kind.as_bytes()));
        let text = format!(
            "the volume {}/{lv} is of the type {kind}; only linear and striped ones can be made",
            g.name
        );
        return Err(Refusal::new("lvm_segment", text));
    }
    let facts = work.facts;
    let source = format!("/etc/lvm/backup/{}", g.name);
    let extent = number_of(&text.group, "extent_size_bytes", &g.name)?;
    if !extent_size(extent) {
        return Err(Refusal::new(
            "not_understood",
            format!("{source} isn't understood: extents of {extent} bytes"),
        ));
    }
    let mut value = text.group.clone();
    if value.get("metadata_copies").is_none_or(Value::is_null) {
        value.put("metadata_copies", 0u64);
        let text = format!(
            "/etc/lvm/backup/{} has no metadata_copies, as with an LVM of before 2010: 0 is taken",
            g.name
        );
        work.marks.note("lvm_old", text);
    }
    // Its PVs, and where each of them is.
    let mut used: BTreeMap<String, Used> = BTreeMap::new();
    let mut pvs = Vec::new();
    for p in text.group.arr_at(&["physical_volumes"]) {
        let id = p.get_str("id").unwrap_or("");
        let row = rows(facts).iter().filter(|r| is_pv(r));
        let row = row.into_iter().find(|r| r.id.as_deref() == Some(id));
        let Some(row) = row else {
            return Err(lost_pv(g, p));
        };
        let device = row.device.trim_start_matches("/dev/").to_string();
        let size = number_of(p, "dev_size_bytes", &g.name)?;
        let (i, j) = work.part(&device).ok_or_else(|| lost_pv(g, p))?;
        let disk = &work.disks[i];
        let there = disk.parts[j].sectors.checked_mul(disk.sector);
        if there.is_none_or(|t| size / 1024 != t / 1024) {
            return Err(stale(
                &g.name,
                &format!(
                    "there {device} has {size} bytes, but the partition has {}",
                    there.unwrap_or(0)
                ),
            ));
        }
        let count = pv_extents(p, &g.name, extent, &device, disk.sector)?;
        let name = p.get_str("name").unwrap_or("").to_string();
        used.insert(name, (device.clone(), count, Vec::new()));
        pvs.push(with_device(p, &device));
    }
    value.put("physical_volumes", Value::Arr(pvs));

    let mut volumes = Vec::new();
    for lv in text.group.arr_at(&["logical_volumes"]) {
        let name = lv.get_str("name").unwrap_or("").to_string();
        let (takes, total) = extents(lv, &g.name)?;
        let mut runs: Vec<Run> = Vec::new();
        for (pv, first, count) in takes {
            let no = || stale(&g.name, &format!("{name} is on extents that aren't free"));
            let (device, all, taken) = used.get_mut(&pv).ok_or_else(no)?;
            let end = first
                .checked_add(count)
                .filter(|e| e <= all)
                .ok_or_else(no)?;
            if taken.iter().any(|(a, b)| first < *b && *a < end) {
                return Err(no());
            }
            taken.push((first, end));
            runs.push((device.clone(), first, count));
        }
        volumes.push(Volume {
            vg: g.name.clone(),
            lv: name,
            bytes: total
                .checked_mul(extent)
                .ok_or_else(|| stale(&g.name, "its sizes"))?,
            runs,
        });
    }
    let sure = check_volumes(facts, g, text, extent, &volumes)?;
    let path = format!("/storage/lvm/volume_groups/{}", work.volumes.groups.len());
    if sure {
        work.marks
            .checked(path.clone(), Whence::File, &source, &["mountlist", "fdisk"]);
    } else {
        let volumes = listing(&volumes, extent);
        unchecked(work, &g.name, &volumes, (path.clone(), &source));
    }
    odd_starts(work, &value, &path, &source);
    Ok((value, volumes))
}

/// An open point for each PV of the GROUP at PATH, from the file SOURCE, that has
/// its first extent where LVM usually doesn't.  Nothing else in a backup has
/// the number, and any that fits will do for `load`: so that is all that
/// can show that it is a wrong one.
fn odd_starts(work: &mut Work<'_>, group: &Value, path: &str, source: &str) {
    for (i, p) in group.arr_at(&["physical_volumes"]).iter().enumerate() {
        let start = p.get_u64("pe_start_bytes");
        let Some(start) = start.filter(|s| *s != LVM_START) else {
            continue;
        };
        let device = p.get_str("device").unwrap_or_default();
        let words = Words {
            what: format!(
                "LVM's room for volumes on {device} begins {start} bytes from its start, as {source} has it"
            ),
            why: format!("LVM's usual is {LVM_START}, and nothing else in the backup says it"),
            risk:
                "the volumes lie elsewhere on the disk than they did.  Their files are the same, \
                   but can be slower to read and write"
                    .into(),
            ..Words::default()
        };
        let at = format!("{path}/physical_volumes/{i}/pe_start_bytes");
        let from = (Whence::File, source);
        work.marks.guess("lvm_start", vec![at], from, words);
    }
}

/// The VOLUMES of GROUP at PATH are SOURCE's, and nothing says that it is new.
fn unchecked(work: &mut Work<'_>, group: &str, volumes: &str, (path, source): (String, &str)) {
    let words = Words {
        what: format!("the volumes of {group} are as {source} has them: {volumes}"),
        why: "no size in the records confirms that the file is as new as the disks".into(),
        risk: "volumes as they once were: the files may not fit".into(),
        ..Words::default()
    };
    work.marks
        .guess("lvm_unchecked", vec![path], (Whence::File, source), words);
}

/// A PV of the file that no row of the mountlist has.
fn lost_pv(g: &Group<'_>, pv: &Value) -> Refusal {
    let hint = pv.get_str("device_hint").unwrap_or("").to_string();
    // Mindi leaves out a device without a number in its name.
    let listed = g.commands.iter().flat_map(|c| &c.pvs);
    let mut all = listed.chain([&hint]);
    if let Some(d) = all.find(|d| d.starts_with("/dev/") && split(&d[5..]).is_none()) {
        return whole_disk(d, &format!("the volume group {}", g.name));
    }
    let id = show(pv.get_str("id").unwrap_or("?").as_bytes());
    stale(
        &g.name,
        &format!("the mountlist has no physical volume {id}"),
    )
}

pub(super) fn whole_disk(device: &str, used: &str) -> Refusal {
    Refusal::new(
        "whole_disk",
        format!(
            "{} is a whole disk without partitions, used for {used}",
            show(device.as_bytes())
        ),
    )
}

/// PV with `device` after its hint, as holt has it.
fn with_device(pv: &Value, device: &str) -> Value {
    let mut o = Obj::new();
    for (k, v) in pv.as_object().into_iter().flatten() {
        o.put(k, v.clone());
        if k == "device_hint" {
            o.put("device", device);
        }
    }
    o.put("device", device);
    o.build()
}

/// Whether some size proves the file; `lvm_stale` if one speaks against it.
fn check_volumes(
    facts: &Facts,
    g: &Group<'_>,
    text: &VgText,
    extent: u64,
    volumes: &[Volume],
) -> Result<bool, Refusal> {
    let find = |lv: &str| volumes.iter().find(|v| v.lv == lv);
    let lacks = |lv: &str, by: &str| stale(&g.name, &format!("it lacks {lv}, which {by} has"));
    for (vg, lv) in lv_rows(facts).filter(|(vg, _)| *vg == g.name) {
        if find(&lv).is_none() {
            return Err(lacks(&format!("{vg}/{lv}"), "the mountlist"));
        }
    }
    let mut sure = false;
    let pvs = text.group.arr_at(&["physical_volumes"]).iter();
    let all: u64 = pvs.filter_map(|p| p.get_u64("pe_count")).sum();
    for v in listed(facts).iter().filter(|v| v.group == g.name) {
        let have = find(&v.name).ok_or_else(|| lacks(&v.name, "i-want-my-lvm"))?;
        let n = have.bytes / extent.max(1);
        let right = match v.size {
            None => true,
            Some(LvmSize::Extents(e)) => {
                sure = true;
                e == n
            }
            // Too coarse to prove anything, but enough to see it is far off.
            Some(LvmSize::Percent(p)) => {
                n.saturating_mul(100).checked_div(all) == Some(u64::from(p))
            }
        };
        if !right {
            let why = format!(
                "there {} has {n} extents, which isn't i-want-my-lvm's size",
                v.name
            );
            return Err(stale(&g.name, &why));
        }
    }
    for (dm, bytes) in seen(facts) {
        let Some((_, lv)) = undo(&dm).filter(|(vg, _)| *vg == g.name) else {
            continue;
        };
        let have = find(&lv).ok_or_else(|| lacks(&lv, "the log"))?;
        if have.bytes != bytes {
            let why = format!(
                "there {lv} has {} bytes, but in the log {bytes}",
                have.bytes
            );
            return Err(stale(&g.name, &why));
        }
        sure = true;
    }
    Ok(sure || volumes.is_empty())
}

/// LVM's own rule for the size of an extent.
fn extent_size(bytes: u64) -> bool {
    bytes >= 1024 && (bytes.is_power_of_two() || bytes % (128 << 10) == 0)
}

/// An id in LVM's form for NAME.
fn lvm_id(facts: &Facts, name: &str) -> String {
    const LETTERS: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let hex = made_hex(facts, name);
    let byte = |i: usize| usize::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or(0);
    let mut id = String::new();
    for i in 0..32 {
        if matches!(i, 6 | 10 | 14 | 18 | 22 | 26) {
            id.push('-');
        }
        id.push(char::from(LETTERS[byte(i) % LETTERS.len()]));
    }
    id
}

/// The group without a file: what `vgcreate` and `lvcreate` would make of the
/// names and sizes that are known.
fn made_up(work: &mut Work<'_>, g: &Group<'_>) -> Result<(Value, Vec<Volume>), Refusal> {
    let facts = work.facts;
    let extent = g.commands.and_then(|c| c.extent_bytes);
    let extent = extent.filter(|e| extent_size(*e)).unwrap_or(4 << 20);
    let (mut pvs, mut free) = (Vec::new(), Vec::new());
    // The new ids: where each is below the group, and how it is named.
    let group_id = lvm_id(facts, &g.name);
    let mut ids = vec![("id".to_string(), format!("{} {group_id}", g.name))];
    for (n, device) in g.pvs.iter().enumerate() {
        let (i, j) = work
            .part(device)
            .ok_or_else(|| whole_disk(device, &g.name))?;
        let disk = &work.disks[i];
        let bytes = disk.parts[j].sectors.saturating_mul(disk.sector);
        let count = bytes.saturating_sub(1 << 20) / extent;
        let row = rows(facts)
            .iter()
            .find(|r| is_pv(r) && r.device[5..] == **device);
        let id = row.and_then(|r| r.id.clone()).filter(|id| is_lvm_id(id));
        let name = format!("pv{n}");
        let id = id.unwrap_or_else(|| {
            let id = lvm_id(facts, &format!("{}/{device}", g.name));
            ids.push((format!("physical_volumes/{n}/id"), format!("{device} {id}")));
            id
        });
        pvs.push(
            Obj::new()
                .set("name", name.as_str())
                .set("id", id)
                .set("device_hint", format!("/dev/{device}"))
                .set("device", device.as_str())
                .set("dev_size_bytes", bytes)
                .set("pe_start_bytes", 1u64 << 20)
                .set("pe_count", count)
                .set("status", vec!["ALLOCATABLE"]),
        );
        free.push((name, device.clone(), 0, count));
    }
    let all: u64 = free.iter().map(|f| f.3).fold(0, u64::saturating_add);
    let (mut lvs, mut volumes) = (Vec::new(), Vec::new());
    for (lv, count) in sizes(work, g, extent, all) {
        let (segments, runs) = lay(&mut free, count).ok_or_else(|| {
            Refusal::new(
                "records_disagree",
                format!(
                    "the volumes of {} are bigger than its disks: {lv} needs {count} extents of \
                     {extent} bytes, and the group has {all}",
                    g.name
                ),
            )
        })?;
        let bytes = count.saturating_mul(extent);
        let id = lvm_id(facts, &format!("{}/{lv}", g.name));
        let at = format!("logical_volumes/{}/id", lvs.len());
        ids.push((at, format!("{lv} {id}")));
        lvs.push(
            Obj::new()
                .set("name", lv.as_str())
                .set("id", id)
                .set("status", vec!["READ", "WRITE", "VISIBLE"])
                .set("flags", Value::Arr(Vec::new()))
                .set("size_bytes", bytes)
                .set("creation_host", "bko-mondo")
                .set("creation_time", 0u64)
                .set("segments", segments),
        );
        volumes.push(Volume {
            vg: g.name.clone(),
            lv,
            bytes,
            runs,
        });
    }
    let value = Obj::new()
        .set("name", g.name.as_str())
        .set("id", group_id)
        .set("seqno", 1u64)
        .set("format", "lvm2")
        .set("status", vec!["RESIZEABLE", "READ", "WRITE"])
        .set("flags", Value::Arr(Vec::new()))
        .set("extent_size_bytes", extent)
        .set("max_lv", 0u64)
        .set("max_pv", 0u64)
        .set("metadata_copies", 0u64)
        .set("physical_volumes", pvs)
        .set("logical_volumes", lvs)
        .set("creation_host", "bko-mondo")
        .set("creation_time", 0u64)
        .build();
    let room: Vec<String> = free
        .iter()
        .map(|(_, device, _, all)| format!("{device} holds {all} extents, from 1 MiB on"))
        .collect();
    guesses(work, &g.name, (&volumes, &room.join(", ")), extent, &ids);
    Ok((value, volumes))
}

/// VOLUMES and their sizes, exactly, and where each lies.
fn listing(volumes: &[Volume], extent: u64) -> String {
    let one = |v: &Volume| {
        let n = v.bytes / extent.max(1);
        let many = v.runs.len() > 1;
        let run = |(device, first, count): &Run| {
            let how = if many {
                format!("{count} ")
            } else {
                String::new()
            };
            format!("{how}from extent {first} of {device}")
        };
        let runs: Vec<String> = v.runs.iter().map(run).collect();
        format!(
            "{} {}, {n} extents, {}",
            v.lv,
            size(v.bytes),
            runs.join(" and ")
        )
    };
    volumes.iter().map(one).collect::<Vec<_>>().join("; ")
}

/// What of GROUP is a guess: how VOLUMES lie, in extents of EXTENT bytes, for
/// which there is ROOM, and IDS, each with its place below the group.
fn guesses(
    work: &mut Work<'_>,
    group: &str,
    (volumes, room): (&[Volume], &str),
    extent: u64,
    ids: &[(String, String)],
) {
    let at = format!("/storage/lvm/volume_groups/{}", work.volumes.groups.len());
    let why = format!("the backup has no /etc/lvm/backup/{group} that can be read");
    let words = Words {
        what: format!(
            "the volumes of {group} lie one after the other, with the sizes that are known, in \
             extents of {}: {}.  {room}",
            size(extent),
            listing(volumes, extent)
        ),
        why: why.clone(),
        risk: "a volume may be too small for its files, and stripes are gone".into(),
        change: volumes
            .iter()
            .map(|v| format!("{group}/{}.extents={}", v.lv, v.bytes / extent.max(1)))
            .collect(),
        ..Words::default()
    };
    let from = (Whence::Derived, "the mountlist and the log");
    let paths = vec![
        format!("{at}/physical_volumes"),
        format!("{at}/logical_volumes"),
    ];
    work.marks.guess("lvm_layout", paths, from, words);
    let named: Vec<&str> = ids.iter().map(|(_, name)| name.as_str()).collect();
    let mut paths: Vec<String> = ids.iter().map(|(p, _)| format!("{at}/{p}")).collect();
    let lvs = (0..volumes.len()).map(|k| format!("{at}/logical_volumes/{k}"));
    for of in lvs.chain([at.clone()]) {
        paths.extend(["creation_host", "creation_time"].map(|k| format!("{of}/{k}")));
    }
    paths.push(format!("{at}/seqno"));
    let words = Words {
        what: format!(
            "new LVM ids: {}.  LVM will show {group} and its volumes as made by bko-mondo at the \
             time 0, in version 1",
            named.join("; ")
        ),
        why,
        risk: "what names one of the old ids doesn't find it".into(),
        ..Words::default()
    };
    work.marks
        .guess("lvm_uuids", paths, (Whence::Derived, MADE_UP), words);
}

/// A character of LVM's ids.  It makes none with the last two, but takes them.
pub(super) fn id_letter(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#')
}

pub(super) fn is_lvm_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([6, 4, 4, 4, 4, 4, 6]) && parts.concat().bytes().all(id_letter)
}

/// The LVs of G and their extents; one without a size is asked for.
fn sizes(work: &mut Work<'_>, g: &Group<'_>, extent: u64, all: u64) -> Vec<(String, u64)> {
    let facts = work.facts;
    let mut names: Vec<String> = Vec::new();
    let mut add = |n: &str| {
        if lvm_name(n) && !names.iter().any(|o| o == n) {
            names.push(n.into());
        }
    };
    let mine = |v: &&LvmVolume| v.group == g.name;
    listed(facts).iter().filter(mine).for_each(|v| add(&v.name));
    let rows = lv_rows(facts).filter(|(vg, _)| *vg == g.name);
    rows.for_each(|(_, lv)| add(&lv));
    let seen = seen(facts);
    let seen_lvs = seen
        .keys()
        .filter_map(|dm| undo(dm))
        .filter(|(vg, _)| *vg == g.name);
    seen_lvs.for_each(|(_, lv)| add(&lv));

    let (mut out, mut missing) = (Vec::new(), Vec::new());
    for lv in names {
        let command = listed(facts).iter().filter(mine).find(|v| v.name == lv);
        let by_log = seen.get(&dm_name(&g.name, &lv)).map(|b| b.div_ceil(extent));
        let known = by_log.or(match command.and_then(|v| v.size) {
            Some(LvmSize::Extents(n)) => Some(n),
            _ => None,
        });
        let known = known.filter(|n| *n > 0);
        let name = format!("{}/{lv}.extents", g.name);
        let given = work.asked.number(&name);
        if let Some(n) = given {
            let backup = known.map(|k| k.to_string());
            let backup = backup.as_deref().map(|b| (b, "the log"));
            let group = work.volumes.groups.len();
            let at = format!(
                "/storage/lvm/volume_groups/{group}/logical_volumes/{}",
                out.len()
            );
            work.marks
                .answered(&name, format!("{at}/size_bytes"), &n.to_string(), backup);
        }
        let n = given.or(known).unwrap_or_else(|| {
            let (mut about, mut offer) = (String::new(), None);
            if let Some(LvmSize::Percent(p)) = command.and_then(|v| v.size) {
                about = format!(", only that it had {p}% of the group's {all}");
                // Rounded down there, so one more is enough.
                offer = Some((all.saturating_mul(u64::from(p) + 1) / 100).to_string());
            }
            let why = format!(
                "how many extents of {extent} bytes {}/{lv} had{about}",
                g.name
            );
            work.marks.need(name, why, offer);
            missing.push(out.len());
            0
        });
        out.push((lv, n));
    }
    // While they are asked for, a share of what is free: the rest must not
    // fail for want of them, so that all is asked for at once.
    let known = out.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
    let share = u64::try_from(missing.len()).unwrap_or(1).max(1);
    let share = (all.saturating_sub(known) / share).max(1);
    for i in missing {
        out[i].1 = share;
    }
    out
}

/// COUNT extents from the free ones: a segment for each PV they are on.
fn lay(free: &mut [(String, String, u64, u64)], count: u64) -> Option<(Vec<Obj>, Vec<Run>)> {
    let (mut segments, mut runs, mut done) = (Vec::new(), Vec::new(), 0);
    for (pv, device, next, all) in free {
        let n = (count - done).min(*all - *next);
        if n == 0 {
            continue;
        }
        segments.push(
            Obj::new()
                .set("start_extent", done)
                .set("extent_count", n)
                .set("type", "striped")
                .set("stripe_count", 1u64)
                .set(
                    "stripes",
                    Value::Arr(vec![pv.as_str().into(), (*next).into()]),
                ),
        );
        runs.push((device.clone(), *next, n));
        *next += n;
        done += n;
    }
    (done == count).then_some((segments, runs))
}

#[cfg(test)]
mod tests {
    use super::super::fdisk::TableKind;
    use super::super::gather::fixture;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::super::{Small, facts};
    use super::*;
    use crate::json;

    const VG: &str = "rl_rocky10-lvm";

    #[test]
    fn device_mappers_names_go_both_ways() {
        for (vg, lv, dm) in [
            ("rl_rocky10-lvm", "root", "rl_rocky10--lvm-root"),
            ("a", "b", "a-b"),
            ("a-b", "c-d", "a--b-c--d"),
            ("a--b", "c", "a----b-c"),
        ] {
            assert_eq!(dm_name(vg, lv), dm);
            assert_eq!(undo(dm), Some((vg.into(), lv.into())), "{dm}");
        }
        // A name that ends in one: the odd one is the last of the run.
        assert_eq!(undo("a---b"), Some(("a-".into(), "b".into())));
        for no in ["luks", "a--b", "-a", "a-", ""] {
            assert_eq!(undo(no), None, "{no}");
        }
    }

    #[test]
    fn the_file_is_taken_when_every_size_agrees() {
        let v = made(&rlvm(), &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let pv = at(&v, "/storage/lvm/volume_groups/0/physical_volumes/0");
        assert_eq!(pv.get_str("device"), Some("vda3"));
        let dm = v.arr_at(&["storage", "dm_devices"]);
        assert_eq!(dm[0].str_at(&["dm", "lv"]), Some("root"));
        assert_eq!(dm[1].str_at(&["dm", "lv"]), Some("swap"));
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        assert_eq!(c.get_str("uuid"), Some(PV));
    }

    #[test]
    fn dm_numbers_are_the_sources_where_the_size_tells() {
        let mut f = rlvm();
        let n = here(&mut f.partitions);
        n[5].0 = "dm-1".into();
        n[6].0 = "dm-0".into();
        here(&mut f.swaps).clear();
        let v = made(&f, &[]);
        assert_eq!(at(&v, "/storage/dm_devices/0/dm/lv").as_str(), Some("swap"));
        // Without them, in the order of the file.
        f.partitions = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(at(&v, "/storage/dm_devices/0/dm/lv").as_str(), Some("swap"));
        assert_eq!(at(&v, "/storage/dm_devices/0/name").as_str(), Some("dm-0"));
    }

    type Change = fn(&mut Facts);

    #[test]
    fn a_file_older_than_the_disks_is_refused() {
        let cases: Vec<(Change, &str)> = vec![
            (|f| here(&mut f.fdisk)[2].bytes += 4 << 20, "in the log"),
            (
                |f| here(&mut f.fdisk).push(no_table("/dev/mapper/rl_rocky10--lvm-new", 1 << 30)),
                "it lacks new, which the log has",
            ),
            (
                |f| {
                    row(f, "/dev/mapper/rl_rocky10--lvm-new /srv xfs lvm");
                },
                "which the mountlist has",
            ),
            (
                |f| here(&mut f.lvm_commands).volumes.push(volume("new")),
                "which i-want-my-lvm has",
            ),
            (
                |f| here(&mut f.lvm_commands).volumes[1].size = Some(LvmSize::Extents(3428)),
                "isn't i-want-my-lvm's size",
            ),
            (
                |f| here(&mut f.lvm_commands).volumes[1].size = Some(LvmSize::Percent(50)),
                "isn't i-want-my-lvm's size",
            ),
            (
                |f| {
                    set(
                        group(f),
                        "/physical_volumes/0/dev_size_bytes",
                        16_102_980_000u64,
                    );
                },
                "but the partition has",
            ),
            (
                |f| set(group(f), "/physical_volumes/0/pe_count", 3840u64),
                "extents don't fit",
            ),
            (
                |f| set(group(f), "/logical_volumes/1/segments/0/stripes/1", 409u64),
                "aren't free",
            ),
            (
                |f| set(group(f), "/logical_volumes/1/segments/0/stripes/1", 411u64),
                "aren't free",
            ),
            (
                |f| {
                    let id = "aaaaaa-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";
                    set(group(f), "/physical_volumes/0/id", id);
                },
                "has no physical volume aaaaaa",
            ),
        ];
        for (change, text) in cases {
            let mut f = rlvm();
            change(&mut f);
            refused(&f, &[], "lvm_stale", text);
        }
        // Inside a sector of 4096 bytes: the kernel makes no volume there.
        let mut f = rlvm();
        let disk = &mut here(&mut f.fdisk)[0];
        disk.sector_size = Some(4096);
        for p in &mut disk.parts {
            (p.start, p.sectors) = (p.start / 8, p.sectors / 8);
        }
        made(&f, &[]);
        set(
            group(&mut f),
            "/physical_volumes/0/pe_start_bytes",
            (1u64 << 20) - 512,
        );
        refused(&f, &[], "lvm_stale", "begin inside a sector");
        let start = "/physical_volumes/0/pe_start_bytes";
        let mut f = rlvm();
        set(group(&mut f), start, 2048u64);
        refused(&f, &[], "lvm_stale", "LVM has its own label on vda3");
        // The right percent, rounded down.
        let mut f = rlvm();
        here(&mut f.lvm_commands).volumes[1].size = Some(LvmSize::Percent(89));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    /// Only that it is an odd one can show that it is wrong.
    #[test]
    fn a_group_that_begins_where_lvm_has_none_begin_is_told_of() {
        let at = "/storage/lvm/volume_groups/0/physical_volumes/0/pe_start_bytes";
        // As a flipped bit has it, as LVM had it before 2010, and the least.
        for start in [2008 * 512, 384 * 512, 4096u64] {
            let mut f = rlvm();
            set(group(&mut f), "/physical_volumes/0/pe_start_bytes", start);
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["lvm_start", "xfs_features"]);
            assert_eq!(super::super::testing::at(&v, at).as_u64(), Some(start));
            let text = told(&v, "lvm_start", "what");
            let want = format!("on vda3 begins {start} bytes from its start, as /etc/lvm/backup/");
            assert!(text.contains(&want), "{text}");
            let v = v.arr_at(&["mondo", "open"]).iter();
            let mut v = v.filter(|o| o.get_str("code") == Some("lvm_start"));
            assert_eq!(v.next().unwrap().arr_at(&["paths"]), [Value::from(at)]);
        }
        assert_eq!(open(&made(&rlvm(), &[])), ["xfs_features"]);
    }

    #[test]
    fn two_groups_on_one_pv_are_refused() {
        let mut f = rlvm();
        here(&mut f.lvm_commands).groups[0].name = "rm_rocky10-lvm".into();
        refused(
            &f,
            &[],
            "records_disagree",
            "/dev/vda3 is a part of the volume group",
        );
    }

    #[test]
    fn a_file_that_nothing_confirms_is_a_guess() {
        let mut f = rlvm();
        here(&mut f.fdisk).truncate(2);
        assert_eq!(open(&made(&f, &[])), ["lvm_unchecked", "xfs_features"]);
        here(&mut f.lvm_commands).volumes[1].size = Some(LvmSize::Extents(3429));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    /// LVM 2.02.66 wrote no `metadata_copies`.
    #[test]
    fn a_file_of_an_old_lvm_is_taken() {
        let mut b = fixture::load("rlvm");
        let path = format!("etc/lvm/backup/{VG}");
        let Some(Small::Bytes(t)) = b.files.get_mut(&path) else {
            panic!();
        };
        let text = String::from_utf8(t.clone()).unwrap();
        let old = text.replace("metadata_copies = 0", "");
        assert_ne!(old, text);
        *t = old.into();
        let (v, new) = (
            made(&facts::read(&b), &[]),
            made(&facts::read(&fixture::load("rlvm")), &[]),
        );
        assert_eq!(v.get("storage"), new.get("storage"));
        assert_eq!(open(&v), open(&new));
        assert!(notes(&v).contains(&"lvm_old") && !notes(&new).contains(&"lvm_old"));
    }

    #[test]
    fn other_kinds_of_volume_and_odd_files_are_refused() {
        let mut f = rlvm();
        if let Some(Found::Here(t)) = f.lvm_backups.values_mut().next() {
            t.odd = vec![("root".into(), "thin".into())];
        }
        refused(
            &f,
            &[],
            "lvm_segment",
            "rl_rocky10-lvm/root is of the type thin",
        );
        let mut f = rlvm();
        let n = super::super::NotUnderstood {
            what: "/etc/lvm/backup/rl_rocky10-lvm".into(),
            line: 7,
            text: "?".into(),
        };
        f.lvm_backups
            .insert(VG.into(), Found::Bad(Bad::NotUnderstood(n)));
        refused(&f, &[], "not_understood", "line 7");
        let mut f = rlvm();
        set(group(&mut f), "/extent_size_bytes", 1000u64);
        refused(&f, &[], "not_understood", "extents of 1000 bytes");
    }

    #[test]
    fn without_the_file_the_group_is_made_up() {
        for gone in [Found::Absent, bad("set 3 is damaged")] {
            let mut f = rlvm();
            f.lvm_backups = BTreeMap::from([(VG.into(), gone)]);
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["lvm_layout", "lvm_uuids", "xfs_features"]);
            let g = at(&v, "/storage/lvm/volume_groups/0");
            assert_eq!(g.get_u64("extent_size_bytes"), Some(4 << 20));
            // Known from the mountlist, so it stays.
            assert_eq!(g.arr_at(&["physical_volumes"])[0].get_str("id"), Some(PV));
            let lvs = g.arr_at(&["logical_volumes"]);
            assert_eq!(lvs[0].get_str("name"), Some("swap"));
            assert_eq!(lvs[1].get_u64("size_bytes"), Some(14_382_268_416));
            assert!(is_lvm_id(lvs[1].get_str("id").unwrap()));
            assert_eq!(v, made(&f, &[]));
            // Each new one is named, and no other.
            let ids = v.arr_at(&["mondo", "open"]).iter();
            let mut ids = ids.filter(|o| o.get_str("code") == Some("lvm_uuids"));
            let what = ids.next().unwrap().get_str("what").unwrap();
            let id = |o: &Value| o.get_str("id").unwrap().to_string();
            let want = format!(
                "new LVM ids: {VG} {}; swap {}; root {}.  LVM will show {VG} and its volumes as \
                 made by bko-mondo at the time 0, in version 1",
                id(g),
                id(&lvs[0]),
                id(&lvs[1])
            );
            assert_eq!(what, want);
        }
    }

    #[test]
    fn a_volume_without_a_size_is_asked_for() {
        let mut f = no_log(rlvm());
        f.lvm_backups.clear();
        here(&mut f.lvm_commands).volumes[1].size = Some(LvmSize::Percent(89));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        let names: Vec<&str> = s.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            ["rl_rocky10-lvm/swap.extents", "rl_rocky10-lvm/root.extents"]
        );
        assert_eq!(s.needs[1].offer.as_deref(), Some("3455"));
        let two = [
            "rl_rocky10-lvm/swap.extents=410",
            "rl_rocky10-lvm/root.extents=3429",
        ];
        let v = made(&f, &two);
        let g = at(&v, "/storage/lvm/volume_groups/0");
        assert_eq!(
            g.arr_at(&["logical_volumes"])[1].get_u64("size_bytes"),
            Some(14_382_268_416)
        );
        let much = [
            "rl_rocky10-lvm/swap.extents=410",
            "rl_rocky10-lvm/root.extents=3430",
        ];
        refused(&f, &much, "records_disagree", "bigger than its disks");

        // Against the log's size it is an answer to accept.
        let mut f = rlvm();
        f.lvm_backups.clear();
        let v = made(&f, &["rl_rocky10-lvm/root.extents=3000"]);
        assert!(open(&v).contains(&"overruled"));
        // With the file there is nothing to set.
        refused(
            &rlvm(),
            &["rl_rocky10-lvm/root.extents=3000"],
            "usage",
            "nothing",
        );
    }

    const PV2: &str = "aaaaaa-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";

    /// `rlvm` with a second PV on vdb; root goes on there.
    fn two_pvs() -> Facts {
        let mut f = rlvm();
        row(&mut f, &format!("/dev/vdb1 lvm lvm 1048576 {PV2}"));
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            10_737_418_240,
            TableKind::Dos,
            "11223344",
            &["1 2048 2097152 8e"],
        );
        here(&mut f.fdisk)[2].bytes += 10 << 22;
        here(&mut f.partitions)[5].1 += 10 << 12;
        let g = group(&mut f);
        let pv = format!(
            r#"{{"name": "pv1", "id": "{PV2}", "device_hint": "/dev/sdx9",
             "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255,
             "status": ["ALLOCATABLE"]}}"#
        );
        let pvs = g.at_mut(&["physical_volumes"]).unwrap();
        pvs.as_array_mut().unwrap().push(json::parse(&pv).unwrap());
        let segment = r#"{"start_extent": 3429, "extent_count": 10, "type": "striped",
             "stripe_count": 1, "stripes": ["pv1", 0]}"#;
        let segments = g.at_mut(&["logical_volumes", "1", "segments"]).unwrap();
        segments
            .as_array_mut()
            .unwrap()
            .push(json::parse(segment).unwrap());
        set(g, "/logical_volumes/1/size_bytes", 3439u64 << 22);
        f
    }

    #[test]
    fn a_group_brings_all_its_disks() {
        let v = made(&two_pvs(), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        assert_eq!(open(&v), ["xfs_features"]);
        // By the id, not by the file's hint.
        let pv = at(&v, "/storage/lvm/volume_groups/0/physical_volumes/1");
        assert_eq!(pv.get_str("device"), Some("vdb1"));
        assert_eq!(
            at(&v, "/storage/dm_devices/0/slaves").compact(),
            r#"["vda3","vdb1"]"#
        );
        refused(&two_pvs(), &["vdb.use=no"], "usage", "vdb");

        // Without the file: over both in their order.
        let mut f = two_pvs();
        f.lvm_backups.clear();
        here(&mut f.lvm_commands).groups[0].pvs = vec!["/dev/vda3".into(), "/dev/vdb1".into()];
        here(&mut f.fdisk)[2].bytes = 3600 << 22;
        here(&mut f.partitions)[5].1 = 3600 << 12;
        let v = made(&f, &[]);
        let lvs = at(
            &v,
            "/storage/lvm/volume_groups/0/logical_volumes/1/segments",
        );
        assert_eq!(lvs.as_array().unwrap().len(), 2);
        assert_eq!(
            at(&v, "/storage/dm_devices/0/slaves").compact(),
            r#"["vda3","vdb1"]"#
        );
    }

    #[test]
    fn a_pv_on_a_whole_disk_is_refused() {
        // Mindi leaves it out of the mountlist: only the file has it.
        let mut f = two_pvs();
        here(&mut f.mountlist).pop();
        here(&mut f.fdisk)[1] = no_table("/dev/vdb", 10_737_418_240);
        set(group(&mut f), "/physical_volumes/1/device_hint", "/dev/vdb");
        refused(&f, &[], "whole_disk", "/dev/vdb");
        // By vgcreate's line.
        let mut f = rlvm();
        f.lvm_backups.clear();
        here(&mut f.lvm_commands).groups[0].pvs = vec!["/dev/vda3".into(), "/dev/vdb".into()];
        refused(&f, &[], "whole_disk", "/dev/vdb");
        // No record says where it is.
        let mut f = rlvm();
        f.lvm_backups.clear();
        f.lvm_commands = Found::Absent;
        here(&mut f.mountlist).remove(0);
        refused(&f, &[], "disk_unreadable", "none says which disks");
    }

    /// `deb` with a group on vdb that holds /data.
    fn data_group(files: u64) -> Facts {
        let mut f = deb();
        row(&mut f, &format!("/dev/vdb1 lvm lvm 1048576 {PV2}"));
        let id = "11111111-2222-3333-4444-555555555555";
        row(&mut f, &format!("/dev/mapper/data-all /data ext4 lvm {id}"));
        line(&mut f, "/dev/data/all /data ext4 defaults 2");
        below(&mut f, "data", files);
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Dos,
            "11223344",
            &["1 2048 2097152 8e"],
        );
        here(&mut f.fdisk).push(no_table("/dev/mapper/data-all", 200 << 22));
        f
    }

    #[test]
    fn a_data_group_without_files_stays_out_with_its_disk() {
        let v = made(&data_group(9), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        assert_eq!(
            at(&v, "/storage/fstab/5/resolves_to").as_str(),
            Some("dm-0")
        );

        let v = made(&data_group(0), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 1);
        assert_eq!(v.arr_at(&["storage", "lvm", "volume_groups"]).len(), 0);
        assert_eq!(open(&v), ["disk_left_out", "ext_features"]);
        let v = made(&data_group(0), &["vdb.use=yes"]);
        assert!(open(&v).contains(&"mount_empty"));

        // One that no record has a disk of.
        let mut f = data_group(0);
        here(&mut f.mountlist).remove(3);
        assert_eq!(open(&made(&f, &[])), ["disk_left_out", "ext_features"]);
    }

    #[test]
    fn a_volume_that_nothing_mounts_is_made_empty() {
        let mut f = rlvm();
        here(&mut f.mountlist).pop();
        here(&mut f.fstab).pop();
        f.swaps = Found::Here(Vec::new());
        assert_eq!(open(&made(&f, &[])), ["empty_lv", "xfs_features"]);
    }

    #[test]
    fn stripes_count_as_one_segment() {
        let mut f = two_pvs();
        let g = group(&mut f);
        let lv = r#"[{"start_extent": 0, "extent_count": 410, "type": "striped",
             "stripe_count": 2, "stripe_size": 128, "stripes": ["pv0", 0, "pv1", 20]}]"#;
        set(g, "/logical_volumes/0/segments", json::parse(lv).unwrap());
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/dm_devices/1/slaves").compact(),
            r#"["vda3","vdb1"]"#
        );
        set(
            group(&mut f),
            "/logical_volumes/0/segments/0/extent_count",
            411u64,
        );
        refused(&f, &[], "not_understood", "the segments of swap");
    }

    #[test]
    fn a_size_in_the_mountlist_is_no_volumes() {
        let mut f = rlvm();
        here(&mut f.mountlist)[1].size = RowSize::Kib(4);
        // It isn't taken for an LV then, but the device is still found.
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    /// LVM's alphabet for ids has `!` and `#` too.
    #[test]
    fn an_id_can_have_every_character_lvm_takes() {
        let id = "Kz85h6-WNR2-UxAH-wJ!T-jz#A-43Kh-iCVpV8";
        assert!(is_lvm_id(id) && !is_lvm_id(&id.replace('!', "?")));
        let mut f = rlvm();
        set(group(&mut f), "/logical_volumes/0/id", id);
        let v = made(&f, &[]);
        let path = "/storage/lvm/volume_groups/0/logical_volumes/0/id";
        assert_eq!(at(&v, path).as_str(), Some(id));
    }
}
