//! LVM: groups, volumes and their `dm_devices`, with and without
//! `/etc/lvm/backup`.

use super::disks::split;
use super::facts::Facts;
use super::fdisk::Disk;
use super::lvm::{LvmGroup, LvmSize, LvmVolume, VgText};
use super::make::{MADE_UP, Words, Work, device as is_device, lvm_name, made_hex};
use super::mountlist::{MountRow, RowSize};
use super::{Bad, Found, Whence, refs, refuse, show::size};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The name device-mapper gives LV: a `-` of LVM's names is doubled, so that
/// the one between them can be told.
pub(super) fn dm_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// The other way.  `None`: it isn't a name LVM makes.
pub(super) fn undo(dm: &str) -> Option<(String, String)> {
    // autorewritten
    // The one between them is the odd one of a run, and the last of it: LV
    // names don't start with one.  So it is the first that is in no pair.
    let mut between = dm.find('-')?;
    while dm[between + 1..].starts_with('-') {
        between += 2 + dm[between + 2..].find('-')?;
    }
    let part = |p: &str| p.replace("--", "-");
    let (vg, lv) = (part(&dm[..between]), part(&dm[between + 1..]));
    (lvm_name(&vg) && lvm_name(&lv)).then_some((vg, lv))
}

/// udev's links to mapped devices by their names.  The hardware is not in
/// them: `/dev/disk/by-id/dm-name-X` is `/dev/mapper/X` on any disk.
pub(super) const BY_NAME: &str = "/dev/disk/by-id/dm-name-";

/// PATH, or `/dev/mapper/X` for the link by that name.
pub(super) fn unlinked(path: &str) -> Cow<'_, str> {
    match path.strip_prefix(BY_NAME) {
        Some(name) => format!("/dev/mapper/{name}").into(),
        None => path.into(),
    }
}

/// Group and volume of a path to one.
pub(super) fn lv_of(path: &str) -> Option<(String, String)> {
    let path = unlinked(path);
    match path.strip_prefix("/dev/")?.split_once('/')? {
        ("mapper", dm) => undo(dm),
        (vg, lv) if lvm_name(vg) && lvm_name(lv) => Some((vg.into(), lv.into())),
        _ => None,
    }
}

/// Whether two paths name one device: an LV has two.
pub(super) fn same(a: &str, b: &str) -> bool {
    a == b || lv_of(a).is_some_and(|lv| lv_of(b) == Some(lv))
}

/// What is equal for two paths if they are the `same`: an LV's group and
/// name, else the path alone.
pub(super) fn one_name(path: &str) -> (String, String) {
    lv_of(path).unwrap_or_else(|| (String::new(), path.into()))
}

/// A character of LVM's ids.  It makes none with the last two, but takes them.
pub(super) fn id_letter(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#')
}

pub(super) fn is_lvm_id(id: &str) -> bool {
    let lengths = id.split('-').map(str::len);
    lengths.eq([6, 4, 4, 4, 4, 4, 6]) && id.bytes().all(|b| b == b'-' || id_letter(b))
}

/// A volume group as the records name it, before it is known to be needed.
#[derive(Debug, Clone)]
pub(super) struct Group<'a> {
    pub name: String,
    /// Its PVs by their devices, `vda3`.
    pub pvs: Vec<String>,
    file: &'a Found<VgText>,
    commands: Option<&'a LvmGroup>,
}

impl Group<'_> {
    /// Whether the device at PATH is an LV of this group.
    pub(super) fn has(&self, path: &str) -> bool {
        lv_of(path).is_some_and(|(vg, _)| vg == self.name)
    }
}

fn rows(facts: &Facts) -> &[MountRow] {
    facts.mountlist.here().map_or(&[], Vec::as_slice)
}

fn is_pv(r: &MountRow) -> bool {
    r.mount == "lvm"
}

/// The rows of the mountlist that are LVs.  Their size says so.
fn lv_rows(facts: &Facts) -> impl Iterator<Item = (String, String)> {
    let lvs = rows(facts)
        .iter()
        .filter(|r| r.size == RowSize::Lvm && !is_pv(r));
    lvs.filter_map(|r| lv_of(&r.device))
}

/// The LVs `i-want-my-lvm` names.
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
    // autorewritten
    let mut all: BTreeSet<_> = lv_rows(facts).collect();
    let listed = listed(facts).iter();
    all.extend(listed.map(|v| (v.group.clone(), v.name.clone())));
    for (vg, file) in &facts.lvm_backups {
        let Some(text) = file.here() else { continue };
        let lvs = text.group.arr_at(&["logical_volumes"]).iter();
        let names = lvs.filter_map(|lv| lv.get_str("name"));
        all.extend(names.map(|lv| (vg.clone(), lv.to_string())));
    }
    all
}

/// The live groups.  A file in `/etc/lvm/backup` alone doesn't make one: it
/// stays when the group is gone.
pub(super) fn groups(facts: &Facts) -> Vec<Group<'_>> {
    // autorewritten
    static ABSENT: Found<VgText> = Found::Absent;
    let commands = facts.lvm_commands.here().map_or(&[][..], |c| &c.groups);
    let mut names: BTreeSet<String> = commands.iter().map(|g| g.name.clone()).collect();
    names.extend(lv_rows(facts).map(|(vg, _)| vg));
    if names.is_empty() {
        // Then the first file does with a PV that is still there.
        let live = |file| pvs_in(file).iter().any(|pv| row_of(facts, pv).is_some());
        let mut files = facts.lvm_backups.iter();
        names.extend(files.find(|(_, file)| live(file)).map(|(vg, _)| vg.clone()));
    }
    let only = names.len() == 1;
    let group = |name: String| {
        let file = facts.lvm_backups.get(&name).unwrap_or(&ABSENT);
        let commands = commands.iter().find(|g| g.name == name);
        Group {
            pvs: devices(facts, file, commands, only),
            name,
            file,
            commands,
        }
    };
    names.into_iter().map(group).collect()
}

/// The PVs of a group by their devices, each once: those of its FILE, then
/// those of its COMMANDS.  If neither has one, all there are, if it is the ONLY
/// group.
fn devices(
    facts: &Facts,
    file: &Found<VgText>,
    commands: Option<&LvmGroup>,
    only: bool,
) -> Vec<String> {
    // autorewritten
    let mut all: Vec<&str> = Vec::new();
    for pv in pvs_in(file) {
        let row = row_of(facts, pv).map(|r| r.device.as_str());
        // Mindi leaves out a device without a number in its name.
        let hint = pv.get_str("device_hint");
        let hint = hint.and_then(|h| h.strip_prefix("/dev/"));
        let whole = hint.filter(|h| is_device(h) && split(h).is_none());
        all.extend(row.or(whole));
    }
    all.extend(commands.iter().flat_map(|c| &c.pvs).map(String::as_str));
    if all.is_empty() && only {
        all.extend(pv_rows(facts).map(|r| r.device.as_str()));
    }
    let names = all.into_iter().map(|d| d.trim_start_matches("/dev/"));
    let mut once = BTreeSet::new();
    names.filter(|d| once.insert(*d)).map(Into::into).collect()
}

fn pvs_in(file: &Found<VgText>) -> &[Value] {
    file.here()
        .map_or(&[], |text| text.group.arr_at(&["physical_volumes"]))
}

fn pv_rows(facts: &Facts) -> impl Iterator<Item = &MountRow> {
    rows(facts).iter().filter(|r| is_pv(r))
}

/// The row of the mountlist for PV, one of a file, by its id.
fn row_of<'a>(facts: &'a Facts, pv: &Value) -> Option<&'a MountRow> {
    let id = pv.get_str("id")?;
    pv_rows(facts).find(|r| r.id.as_deref().unwrap_or_default() == id)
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

/// A PV of a file or a device, the first of a run of its extents, and how
/// many they are.
type Run = (String, u64, u64);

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
        let mut once = BTreeSet::new();
        let devices = self.runs.iter().map(|(device, _, _)| device);
        devices.filter(|d| once.insert(*d)).cloned().collect()
    }
}

/// The groups on the layout's disks.
///
/// # Errors
///
/// `records_disagree`, `disk_unreadable`, `whole_disk`, `lvm_segment`,
/// `lvm_stale`, or a file that isn't understood.
pub(super) fn plan(work: &mut Work<'_>, groups: &[Group<'_>]) -> Result<(), Refusal> {
    // autorewritten
    let mut all = Vec::new();
    let mut owner = BTreeMap::new();
    for g in groups {
        for pv in &g.pvs {
            if let Some(other) = owner.insert(pv, &g.name) {
                let text = format!(
                    "/dev/{} is a part of the volume group {other} by one record, but of {} by \
                     another",
                    show(pv.as_bytes()),
                    g.name
                );
                return Err(Refusal::new("records_disagree", text));
            }
        }
        // All its disks go together.
        let mut disks = g.pvs.iter().map(|pv| split(pv).map_or(&pv[..], |s| s.0));
        if let Some(disk) = disks.find(|d| work.skipped.contains(*d)) {
            let said = work.marks.away.get(disk).copied().flatten();
            work.marks.away.insert(g.name.clone(), said);
            continue;
        }
        if g.pvs.is_empty() {
            no_disk(work, g)?;
            continue;
        }
        on_partitions(work, g)?;
        let (value, volumes) = match g.file {
            Found::Here(text) => from_file(work, g, text)?,
            Found::Bad(Bad::NotUnderstood(n)) => return Err(n.clone().into()),
            Found::Absent | Found::Bad(Bad::Unreadable { .. }) => made_up(work, g)?,
        };
        work.volumes.groups.push(value);
        all.extend(volumes);
    }
    number(work, &all);
    for (k, lv) in work.volumes.lvs.iter().enumerate() {
        let by_group = format!("{}/{}", lv.vg, lv.volume);
        let path = format!("/storage/dm_devices/{k}/name");
        work.marks.value(path, Whence::Derived, &by_group);
        for name in [lv.name.clone(), format!("mapper/{}", lv.dm_name), by_group] {
            work.lv_names.insert(name, lv.name.clone());
        }
    }
    Ok(())
}

/// Refuses G if one of its PVs is no partition of a disk that is made.
fn on_partitions(work: &Work<'_>, g: &Group<'_>) -> Result<(), Refusal> {
    // autorewritten
    if let Some(pv) = g.pvs.iter().find(|pv| split(pv).is_none()) {
        let used = format!("the volume group {}", g.name);
        return Err(whole_disk(&format!("/dev/{pv}"), &used));
    }
    if let Some(pv) = g.pvs.iter().find(|pv| work.part(pv).is_none()) {
        let text = format!(
            "the records name /dev/{} as a part of the volume group {}, but no partition table \
             has it",
            show(pv.as_bytes()),
            g.name
        );
        return Err(Refusal::new("disk_unreadable", text));
    }
    Ok(())
}

/// A group that no record has a disk of.
fn no_disk(work: &mut Work<'_>, g: &Group<'_>) -> Result<(), Refusal> {
    // autorewritten
    let in_file = g.file.here().map(|t| t.group.arr_at(&["physical_volumes"]));
    if let Some(pv) = in_file.and_then(<[_]>::first) {
        return Err(lost_pv(g, pv));
    }
    let facts = work.facts;
    let on_it: Vec<&MountRow> = rows(facts).iter().filter(|r| g.has(&r.device)).collect();
    if let Some(row) = on_it.iter().find(|r| refuse::needed(facts, &r.mount)) {
        let text = format!(
            "the records name the volume group {}, with {}, but none says which disks it is on",
            g.name,
            show(row.mount.as_bytes())
        );
        return Err(Refusal::new("disk_unreadable", text));
    }
    let what = format!("the volume group {} isn't made", g.name);
    let why = "no record says which disks it is on, and nothing on it is in the backup";
    refs::not_made(work, what, why, &on_it, None);
    work.marks.away(&g.name);
    Ok(())
}

/// `dm-N` as the source had it, where the size alone says which it is; the
/// rest get the numbers left, in their order.
fn number(work: &mut Work<'_>, all: &[Volume]) {
    // autorewritten
    let rows = work.facts.partitions.here().into_iter().flatten();
    let dm: Vec<(u32, u64)> = rows
        .filter_map(|(n, kib)| Some((n.strip_prefix("dm-")?.parse().ok()?, kib.checked_mul(1024)?)))
        .collect();
    let mut numbered: BTreeMap<u32, &Volume> = BTreeMap::new();
    let mut rest = Vec::new();
    for v in all {
        let as_big = all.iter().filter(|o| o.bytes == v.bytes).count();
        let mut fits = dm.iter().filter(|(_, bytes)| *bytes == v.bytes);
        match (as_big, fits.next(), fits.next()) {
            (1, Some((n, _)), None) if !numbered.contains_key(n) => {
                numbered.insert(*n, v);
            }
            _ => rest.push(v),
        }
    }
    let free = (0..).filter(|n| !numbered.contains_key(n));
    let free: Vec<u32> = free.take(rest.len()).collect();
    numbered.extend(free.into_iter().zip(rest));
    let lv = |(n, v): (u32, &Volume)| Lv {
        name: format!("dm-{n}"),
        vg: v.vg.clone(),
        volume: v.lv.clone(),
        dm_name: dm_name(&v.vg, &v.lv),
        bytes: v.bytes,
        slaves: v.slaves(),
    };
    work.volumes.lvs = numbered.into_iter().map(lv).collect();
}

pub(super) fn whole_disk(device: &str, used: &str) -> Refusal {
    let device = show(device.as_bytes());
    let text = format!("{device} is a whole disk without partitions, used for {used}");
    Refusal::new("whole_disk", text)
}

/// LVM's own rule for the size of an extent.
fn extent_size(bytes: u64) -> bool {
    bytes >= 1024 && (bytes.is_power_of_two() || bytes % (128 << 10) == 0)
}

/// VOLUMES and their sizes, exactly, and where each lies.
fn listing(volumes: &[Volume], extent: u64) -> String {
    // autorewritten
    let one = |v: &Volume| {
        let run = |(device, first, count): &Run| {
            let place = format!("from extent {first} of {device}");
            if v.runs.len() == 1 {
                place
            } else {
                format!("{count} {place}")
            }
        };
        let runs: Vec<String> = v.runs.iter().map(run).collect();
        format!(
            "{} {}, {} extents, {}",
            v.lv,
            size(v.bytes),
            v.bytes / extent.max(1),
            runs.join(" and ")
        )
    };
    volumes.iter().map(one).collect::<Vec<_>>().join("; ")
}

fn stale(group: &str, why: &str) -> Refusal {
    Refusal::new(
        "lvm_stale",
        format!("/etc/lvm/backup/{group} isn't the volume group as it was at the backup: {why}"),
    )
}

fn unclear(group: &str, what: &str) -> Refusal {
    let text = format!("/etc/lvm/backup/{group} isn't understood: {what}");
    Refusal::new("not_understood", text)
}

fn number_of(v: &Value, key: &str, group: &str) -> Result<u64, Refusal> {
    v.get_u64(key).ok_or_else(|| {
        let what = v.get_str("name").unwrap_or(group);
        unclear(group, &format!("{what} has no usable {key}"))
    })
}

/// The group as its file has it, once nothing speaks against the file.
fn from_file(
    work: &mut Work<'_>,
    g: &Group<'_>,
    text: &VgText,
) -> Result<(Value, Vec<Volume>), Refusal> {
    // autorewritten
    if let Some((lv, kind)) = text.odd.first() {
        let (lv, kind) = (show(lv.as_bytes()), show(kind.as_bytes()));
        let text = format!(
            "the volume {}/{lv} is of the type {kind}; only linear and striped ones can be made",
            g.name
        );
        return Err(Refusal::new("lvm_segment", text));
    }
    let extent = number_of(&text.group, "extent_size_bytes", &g.name)?;
    if !extent_size(extent) {
        return Err(unclear(&g.name, &format!("extents of {extent} bytes")));
    }
    let source = format!("/etc/lvm/backup/{}", g.name);
    let mut value = text.group.clone();
    if value.get("metadata_copies").is_none_or(Value::is_null) {
        value.put("metadata_copies", 0u64);
        let text =
            format!("{source} has no metadata_copies, as with an LVM of before 2010: 0 is taken");
        work.marks.note("lvm_old", text);
    }

    // By the file's own names for them, as the volumes have them.
    let mut pvs: BTreeMap<&str, Pv> = BTreeMap::new();
    let mut values = Vec::new();
    for p in text.group.arr_at(&["physical_volumes"]) {
        let pv = find_pv(work, g, p, extent)?;
        values.push(with_device(p, &pv.device));
        pvs.insert(p.get_str("name").unwrap_or(""), pv);
    }
    value.put("physical_volumes", Value::Arr(values));
    let lvs = text.group.arr_at(&["logical_volumes"]).iter();
    let volumes = lvs
        .map(|lv| place(lv, &g.name, extent, &mut pvs))
        .collect::<Result<Vec<_>, _>>()?;

    let sure = check_volumes(work.facts, g, text, extent, &volumes)?;
    let path = format!("/storage/lvm/volume_groups/{}", work.volumes.groups.len());
    if sure {
        let by = ["mountlist", "fdisk"];
        work.marks.checked(path.clone(), Whence::File, &source, &by);
    } else {
        let volumes = listing(&volumes, extent);
        unchecked(work, &g.name, &volumes, (path.clone(), &source));
    }
    odd_starts(work, &value, &path, &source);
    Ok((value, volumes))
}

/// A PV of the file on its device.
struct Pv {
    device: String,
    /// How many it has.
    extents: u64,
    /// The runs in use: where each begins, and its end.
    taken: BTreeMap<u64, u64>,
}

impl Pv {
    /// Takes COUNT extents from FIRST on.  `false`: they aren't all there, or
    /// not free.
    fn take(&mut self, first: u64, count: u64) -> bool {
        // autorewritten
        let end = first.checked_add(count).filter(|e| *e <= self.extents);
        let Some(end) = end else { return false };
        // No two overlap, so of those that begin before END the last one also
        // ends last.
        let last = self.taken.range(..end).next_back();
        if last.is_some_and(|(_, e)| *e > first) {
            return false;
        }
        self.taken.insert(first, end);
        true
    }
}

/// LVM's label is in the first four sectors, and what follows it is on the next
/// page.
const LVM_LABEL: u64 = 4096;

/// Where the PV P of the file is, by its id, if the partition there has the
/// file's size and room for its extents.
fn find_pv(work: &Work<'_>, g: &Group<'_>, p: &Value, extent: u64) -> Result<Pv, Refusal> {
    // autorewritten
    let lost = || lost_pv(g, p);
    let number = |key| number_of(p, key, &g.name);
    let id = p.get_str("id").unwrap_or("");
    let mut rows = rows(work.facts).iter().filter(|r| is_pv(r));
    let row = rows.find(|r| r.id.as_deref() == Some(id));
    let device = row.ok_or_else(lost)?.device.trim_start_matches("/dev/");
    let size = number("dev_size_bytes")?;
    let (i, j) = work.part(device).ok_or_else(lost)?;
    let disk = &work.disks[i];
    let there = disk.parts[j].sectors.checked_mul(disk.sector);
    if there.is_none_or(|t| size / 1024 != t / 1024) {
        let there = there.unwrap_or(0);
        let why = format!("there {device} has {size} bytes, but the partition has {there}");
        return Err(stale(&g.name, &why));
    }

    let start = number("pe_start_bytes")?;
    let extents = number("pe_count")?;
    let end = extents
        .checked_mul(extent)
        .and_then(|n| n.checked_add(start));
    let why = if start < LVM_LABEL {
        "its extents begin where LVM has its own label on"
    } else if start % disk.sector != 0 {
        "its extents begin inside a sector of"
    } else if end.is_none_or(|e| e > size) {
        "its extents don't fit on"
    } else {
        return Ok(Pv {
            device: device.into(),
            extents,
            taken: BTreeMap::new(),
        });
    };
    Err(stale(&g.name, &format!("{why} {device}")))
}

/// The volume LV of the file, once its extents are taken from PVS.
fn place(
    lv: &Value,
    group: &str,
    extent: u64,
    pvs: &mut BTreeMap<&str, Pv>,
) -> Result<Volume, Refusal> {
    // autorewritten
    let name = lv.get_str("name").unwrap_or("");
    let (mut runs, count) = extents(lv, group)?;
    for (device, first, count) in &mut runs {
        let pv = pvs.get_mut(device.as_str());
        let pv = pv.and_then(|pv| pv.take(*first, *count).then_some(pv));
        let not_free = || stale(group, &format!("{name} is on extents that aren't free"));
        device.clone_from(&pv.ok_or_else(not_free)?.device);
    }
    let bytes = count.checked_mul(extent);
    Ok(Volume {
        vg: group.into(),
        lv: name.into(),
        bytes: bytes.ok_or_else(|| stale(group, "its sizes"))?,
        runs,
    })
}

/// The extents an LV's segments take, by the file's names for the PVs, and how
/// many in all.
fn extents(lv: &Value, group: &str) -> Result<(Vec<Run>, u64), Refusal> {
    // autorewritten
    let bad = || {
        let what = lv.get_str("name").unwrap_or("a volume");
        unclear(group, &format!("the segments of {what}"))
    };
    let (mut runs, mut total) = (Vec::new(), 0u64);
    for s in lv.arr_at(&["segments"]) {
        let count = number_of(s, "extent_count", group)?;
        // For each stripe a PV, and its first extent there.
        let places = s.arr_at(&["stripes"]);
        let stripes = places.len() as u64 / 2;
        if stripes == 0 || places.len() % 2 != 0 || count == 0 || count % stripes != 0 {
            return Err(bad());
        }
        for place in places.chunks(2) {
            let (Some(pv), Some(first)) = (place[0].as_str(), place[1].as_u64()) else {
                return Err(bad());
            };
            runs.push((pv.to_string(), first, count / stripes));
        }
        total = total.checked_add(count).ok_or_else(bad)?;
    }
    Ok((runs, total))
}

/// A PV of the file that no row of the mountlist has.
fn lost_pv(g: &Group<'_>, pv: &Value) -> Refusal {
    // autorewritten
    // Mindi leaves out a device without a number in its name.
    let whole = |path: &&str| {
        let device = path.strip_prefix("/dev/");
        device.is_some_and(|d| split(d).is_none())
    };
    let by_commands = g.commands.into_iter().flat_map(|c| &c.pvs);
    let mut paths = by_commands
        .map(String::as_str)
        .chain(pv.get_str("device_hint"));
    if let Some(disk) = paths.find(whole) {
        return whole_disk(disk, &format!("the volume group {}", g.name));
    }
    let id = show(pv.get_str("id").unwrap_or("?").as_bytes());
    let why = format!("the mountlist has no physical volume {id}");
    stale(&g.name, &why)
}

/// PV with `device` after its hint, as holt has it.
fn with_device(pv: &Value, device: &str) -> Value {
    // autorewritten
    let mut o = Obj::new();
    for (k, v) in pv.as_object().into_iter().flatten() {
        o.put(k, v.clone());
        if k == "device_hint" {
            o.put("device", device);
        }
    }
    // Last, if there is no hint.
    o.put("device", device);
    o.build()
}

/// Where LVM has the first extent, unless it was told otherwise or the disk
/// asks for more: since 2.02.73, of 2010.
const LVM_START: u64 = 1 << 20;

/// An open point for each PV of the GROUP at PATH, from the file SOURCE, that has
/// its first extent where LVM usually doesn't.  Nothing else in a backup has
/// the number, and any that fits will do for `load`: so that is all that
/// can show that it is a wrong one.
fn odd_starts(work: &mut Work<'_>, group: &Value, path: &str, source: &str) {
    // autorewritten
    for (i, pv) in group.arr_at(&["physical_volumes"]).iter().enumerate() {
        let start = pv.get_u64("pe_start_bytes");
        let Some(start) = start.filter(|s| *s != LVM_START) else {
            continue;
        };
        let device = pv.get_str("device").unwrap_or_default();
        let words = Words {
            what: format!(
                "LVM's room for volumes on {device} begins {start} bytes from its start, as \
                 {source} has it"
            ),
            why: format!("LVM's usual is {LVM_START}, and nothing else in the backup says it"),
            risk: "the volumes lie elsewhere on the disk than they did.  Their files are the \
                   same, but can be slower to read and write"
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
    let from = (Whence::File, source);
    work.marks.guess("lvm_unchecked", vec![path], from, words);
}

/// Whether some size proves the file; `lvm_stale` if one speaks against it.
fn check_volumes(
    facts: &Facts,
    g: &Group<'_>,
    text: &VgText,
    extent: u64,
    volumes: &[Volume],
) -> Result<bool, Refusal> {
    // autorewritten
    let bytes_of = |lv: &str| volumes.iter().find(|v| v.lv == lv).map(|v| v.bytes);
    let lacks = |lv: &str, by: &str| stale(&g.name, &format!("it lacks {lv}, which {by} has"));
    // Without volumes there is nothing to prove.
    let mut sure = volumes.is_empty();

    for (vg, lv) in lv_rows(facts).filter(|(vg, _)| *vg == g.name) {
        bytes_of(&lv).ok_or_else(|| lacks(&format!("{vg}/{lv}"), "the mountlist"))?;
    }

    let pvs = text.group.arr_at(&["physical_volumes"]).iter();
    let all: u64 = pvs.filter_map(|p| p.get_u64("pe_count")).sum();
    for LvmVolume { name, size, .. } in listed(facts).iter().filter(|v| v.group == g.name) {
        let have = bytes_of(name).ok_or_else(|| lacks(name, "i-want-my-lvm"))? / extent;
        let right = match *size {
            None => true,
            Some(LvmSize::Extents(n)) => {
                sure = true;
                n == have
            }
            // Too coarse to prove anything, but enough to see it is far off.
            Some(LvmSize::Percent(p)) => {
                have.saturating_mul(100).checked_div(all) == Some(u64::from(p))
            }
        };
        if !right {
            let why = format!("there {name} has {have} extents, which isn't i-want-my-lvm's size");
            return Err(stale(&g.name, &why));
        }
    }

    for (dm, bytes) in seen(facts) {
        let Some((_, lv)) = undo(&dm).filter(|(vg, _)| *vg == g.name) else {
            continue;
        };
        let have = bytes_of(&lv).ok_or_else(|| lacks(&lv, "the log"))?;
        if have != bytes {
            let why = format!("there {lv} has {have} bytes, but in the log {bytes}");
            return Err(stale(&g.name, &why));
        }
        sure = true;
    }
    Ok(sure)
}

/// An id in LVM's form for NAME.
fn lvm_id(facts: &Facts, name: &str) -> String {
    const LETTERS: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let hex = made_hex(facts, name);
    let mut letters = (0..hex.len()).step_by(2).map(|i| {
        let byte = usize::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
        char::from(LETTERS[byte % LETTERS.len()])
    });
    let parts = [6, 4, 4, 4, 4, 4, 6].map(|n| letters.by_ref().take(n).collect::<String>());
    parts.join("-")
}

/// Where a new id is, below its group, and what it is told of with: whose it
/// is, and the id.
type NewId = (String, String);

/// Where the first extent of a new PV is: LVM's usual.
const FIRST_EXTENT: u64 = 1 << 20;

/// The group without a file: what `vgcreate` and `lvcreate` would make of the
/// names and sizes that are known.
fn made_up(work: &mut Work<'_>, g: &Group<'_>) -> Result<(Value, Vec<Volume>), Refusal> {
    // autorewritten
    let facts = work.facts;
    let extent = g.commands.and_then(|c| c.extent_bytes);
    let extent = extent.filter(|e| extent_size(*e)).unwrap_or(4 << 20);
    let id = lvm_id(facts, &g.name);
    let mut ids: Vec<NewId> = vec![("id".into(), format!("{} {id}", g.name))];
    let (pvs, mut free) = made_pvs(work, g, extent, &mut ids)?;

    let all = free
        .iter()
        .fold(0, |sum: u64, f| sum.saturating_add(f.extents));
    let (mut lvs, mut volumes) = (Vec::new(), Vec::new());
    for (lv, count) in sizes(work, g, extent, all) {
        let Some((segments, runs)) = lay(&mut free, count) else {
            let text = format!(
                "the volumes of {} are bigger than its disks: {lv} needs {count} extents of \
                 {extent} bytes, and the group has {all}",
                g.name
            );
            return Err(Refusal::new("records_disagree", text));
        };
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
    guesses(work, &g.name, extent, (&volumes, &free), &ids);
    let value = Obj::new()
        .set("name", g.name.as_str())
        .set("id", id)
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
    Ok((value, volumes))
}

/// A new PV while volumes are laid on it.
struct Free {
    /// `pv0`.
    name: String,
    device: String,
    /// The first extent that is free, as are all after it.
    next: u64,
    /// How many it has.
    extents: u64,
}

/// The PVs of G as `pvcreate` would make them.  An id that the mountlist has
/// stays; each new one is added to IDS.
fn made_pvs(
    work: &Work<'_>,
    g: &Group<'_>,
    extent: u64,
    ids: &mut Vec<NewId>,
) -> Result<(Vec<Obj>, Vec<Free>), Refusal> {
    // autorewritten
    let (mut pvs, mut free) = (Vec::new(), Vec::new());
    for (n, device) in g.pvs.iter().enumerate() {
        let part = work.part(device);
        let (i, j) = part.ok_or_else(|| whole_disk(device, &g.name))?;
        let disk = &work.disks[i];
        let bytes = disk.parts[j].sectors.saturating_mul(disk.sector);
        let extents = bytes.saturating_sub(FIRST_EXTENT) / extent;
        let path = format!("/dev/{device}");
        let mut rows = rows(work.facts).iter();
        let row = rows.find(|r| is_pv(r) && r.device == path);
        let old = row.and_then(|r| r.id.clone()).filter(|id| is_lvm_id(id));
        let id = old.unwrap_or_else(|| {
            let id = lvm_id(work.facts, &format!("{}/{device}", g.name));
            ids.push((format!("physical_volumes/{n}/id"), format!("{device} {id}")));
            id
        });
        let name = format!("pv{n}");
        pvs.push(
            Obj::new()
                .set("name", name.as_str())
                .set("id", id)
                .set("device_hint", path)
                .set("device", device.as_str())
                .set("dev_size_bytes", bytes)
                .set("pe_start_bytes", FIRST_EXTENT)
                .set("pe_count", extents)
                .set("status", vec!["ALLOCATABLE"]),
        );
        free.push(Free {
            name,
            device: device.clone(),
            next: 0,
            extents,
        });
    }
    Ok((pvs, free))
}

/// What of GROUP is a guess: how VOLUMES lie on PVS, in extents of EXTENT
/// bytes, and IDS.
fn guesses(
    work: &mut Work<'_>,
    group: &str,
    extent: u64,
    (volumes, pvs): (&[Volume], &[Free]),
    ids: &[NewId],
) {
    // autorewritten
    let at = format!("/storage/lvm/volume_groups/{}", work.volumes.groups.len());
    let why = format!("the backup has no /etc/lvm/backup/{group} that can be read");

    let room = |f: &Free| format!("{} holds {} extents, from 1 MiB on", f.device, f.extents);
    let room: Vec<String> = pvs.iter().map(room).collect();
    let change = |v: &Volume| format!("{group}/{}.extents={}", v.lv, v.bytes / extent);
    let words = Words {
        what: format!(
            "the volumes of {group} lie one after the other, with the sizes that are known, in \
             extents of {}: {}.  {}",
            size(extent),
            listing(volumes, extent),
            room.join(", ")
        ),
        why: why.clone(),
        risk: "a volume may be too small for its files, and stripes are gone".into(),
        change: volumes.iter().map(change).collect(),
        ..Words::default()
    };
    let paths = ["physical_volumes", "logical_volumes"].map(|k| format!("{at}/{k}"));
    let from = (Whence::Derived, "the mountlist and the log");
    work.marks.guess("lvm_layout", paths.into(), from, words);

    let named: Vec<&str> = ids.iter().map(|(_, named)| named.as_str()).collect();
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
    let mut paths: Vec<String> = ids.iter().map(|(id, _)| format!("{at}/{id}")).collect();
    let lvs = (0..volumes.len()).map(|k| format!("{at}/logical_volumes/{k}"));
    for made in lvs.chain([at.clone()]) {
        paths.extend(["creation_host", "creation_time"].map(|k| format!("{made}/{k}")));
    }
    paths.push(format!("{at}/seqno"));
    let from = (Whence::Derived, MADE_UP);
    work.marks.guess("lvm_uuids", paths, from, words);
}

/// The LVs of G and their extents, of ALL it has; one without a size is asked
/// for.
fn sizes(work: &mut Work<'_>, g: &Group<'_>, extent: u64, all: u64) -> Vec<(String, u64)> {
    // autorewritten
    let facts = work.facts;
    let (log, group) = (seen(facts), work.volumes.groups.len());
    let mut lvs = Vec::new();
    for (k, lv) in lv_names(facts, &g.name, &log).into_iter().enumerate() {
        let mut commands = listed(facts).iter();
        let command = commands.find(|v| v.group == g.name && v.name == lv);
        let told = command.and_then(|v| v.size);
        let known = match (log.get(&dm_name(&g.name, &lv)), told) {
            (Some(bytes), _) => Some(bytes.div_ceil(extent)),
            (None, Some(LvmSize::Extents(n))) => Some(n),
            _ => None,
        };
        let known = known.filter(|n| *n > 0);

        let name = format!("{}/{lv}.extents", g.name);
        // Asked for also where it is known: else it would be refused as an
        // answer to nothing.
        let given = work.asked.number(&name);
        if let Some(n) = given {
            let at = format!("/storage/lvm/volume_groups/{group}/logical_volumes/{k}/size_bytes");
            let known = known.map(|n| n.to_string());
            let backup = known.as_deref().map(|n| (n, "the log"));
            work.marks.answered(&name, at, &n.to_string(), backup);
        }
        let count = given.or(known);
        if count.is_none() {
            let (mut about, mut offer) = (String::new(), None);
            if let Some(LvmSize::Percent(p)) = told {
                about = format!(", only that it had {p}% of the group's {all}");
                // Rounded down there, so one more is enough.
                offer = Some((all.saturating_mul(u64::from(p) + 1) / 100).to_string());
            }
            let vg = &g.name;
            let why = format!("how many extents of {extent} bytes {vg}/{lv} had{about}");
            work.marks.need(name, why, offer);
        }
        lvs.push((lv, count));
    }
    // While they are asked for, a share of what is free: the rest must not
    // fail for want of them, so that all is asked for at once.
    let counts = lvs.iter().filter_map(|(_, count)| *count);
    let left = all.saturating_sub(counts.fold(0, u64::saturating_add));
    let missing = lvs.iter().filter(|(_, count)| count.is_none()).count() as u64;
    let share = (left / missing.max(1)).max(1);
    lvs.into_iter()
        .map(|(lv, count)| (lv, count.unwrap_or(share)))
        .collect()
}

/// The names of GROUP's LVs, each once: those of the commands, then the
/// mountlist's, then those `seen` in the LOG.
fn lv_names(facts: &Facts, group: &str, log: &BTreeMap<String, u64>) -> Vec<String> {
    // autorewritten
    let by_commands = listed(facts).iter().filter(|v| v.group == group);
    let by_log = log.keys().filter_map(|dm| undo(dm));
    let others = lv_rows(facts).chain(by_log).filter(|(vg, _)| vg == group);
    let all = by_commands
        .map(|v| v.name.clone())
        .chain(others.map(|(_, lv)| lv));
    let mut once = BTreeSet::new();
    all.filter(|lv| lvm_name(lv) && once.insert(lv.clone()))
        .collect()
}

/// COUNT extents from the free ones: a segment for each PV they are on.
/// `None`: there aren't as many.
fn lay(free: &mut [Free], count: u64) -> Option<(Vec<Obj>, Vec<Run>)> {
    // autorewritten
    let (mut segments, mut runs, mut done) = (Vec::new(), Vec::new(), 0);
    for pv in free {
        let n = (count - done).min(pv.extents - pv.next);
        if n == 0 {
            continue;
        }
        let stripe = vec![pv.name.as_str().into(), pv.next.into()];
        segments.push(
            Obj::new()
                .set("start_extent", done)
                .set("extent_count", n)
                .set("type", "striped")
                .set("stripe_count", 1u64)
                .set("stripes", Value::Arr(stripe)),
        );
        runs.push((pv.device.clone(), pv.next, n));
        pv.next += n;
        done += n;
    }
    (done == count).then_some((segments, runs))
}

#[cfg(test)]
mod tests {
    use super::super::fdisk::TableKind;
    use super::super::gather::fixture;
    use super::super::mountlist::RowSize;
    use super::super::testing::{data_group as second_group, *};
    use super::super::{NotUnderstood, Small, facts};
    use super::*;
    use crate::json;

    const VG: &str = "rl_rocky10-lvm";
    const PV2: &str = "aaaaaa-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";
    /// The layout's first group.
    const FIRST: &str = "/storage/lvm/volume_groups/0";

    /// `rlvm` where the log has no volume, so that nothing proves the file.
    fn unproven() -> Facts {
        let mut f = rlvm();
        here(&mut f.fdisk).truncate(2);
        f
    }

    /// `rlvm` without the file.
    fn no_file() -> Facts {
        let mut f = rlvm();
        f.lvm_backups.clear();
        f
    }

    /// `rlvm` with a second PV on vdb; root goes on there.
    fn two_pvs() -> Facts {
        // autorewritten
        let mut f = rlvm();
        row(&mut f, &format!("/dev/vdb1 lvm lvm 1048576 {PV2}"));
        small_vdb(&mut f);
        here(&mut f.fdisk)[2].bytes += 10 << 22;
        here(&mut f.partitions)[5].1 += 10 << 12;
        let g = group(&mut f);
        let pv = format!(
            r#"{{"name": "pv1", "id": "{PV2}", "device_hint": "/dev/sdx9",
             "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255,
             "status": ["ALLOCATABLE"]}}"#
        );
        add(g, &["physical_volumes"], &pv);
        let segment = r#"{"start_extent": 3429, "extent_count": 10, "type": "striped",
             "stripe_count": 1, "stripes": ["pv1", 0]}"#;
        add(g, &["logical_volumes", "1", "segments"], segment);
        set(g, "/logical_volumes/1/size_bytes", 3439u64 << 22);
        f
    }

    /// `deb` with a group on vdb that holds /data, with so many FILES.
    fn data_group(files: u64) -> Facts {
        // autorewritten
        let mut f = deb();
        row(&mut f, &format!("/dev/vdb1 lvm lvm 1048576 {PV2}"));
        let id = "11111111-2222-3333-4444-555555555555";
        row(&mut f, &format!("/dev/mapper/data-all /data ext4 lvm {id}"));
        line(&mut f, "/dev/data/all /data ext4 defaults 2");
        below(&mut f, "data", files);
        small_vdb(&mut f);
        here(&mut f.fdisk).push(no_table("/dev/mapper/data-all", 200 << 22));
        f
    }

    /// F with the group `data` on vdb too, and its volumes LVS, of one size.  It
    /// comes before F's own, and nothing in it is needed.
    fn with_data(mut f: Facts, lvs: &[&str]) -> Facts {
        second_group(&mut f, "data", lvs);
        let groups = &mut here(&mut f.lvm_commands).groups;
        groups.push(vgcreate("data", &["/dev/vdb1"]));
        f
    }

    /// Gives vdb one partition, of 1 GiB.
    fn small_vdb(f: &mut Facts) {
        let vdb = &mut here(&mut f.fdisk)[1];
        let part = ["1 2048 2097152 8e"];
        *vdb = disk("/dev/vdb", vdb.bytes, TableKind::Dos, "11223344", &part);
    }

    /// Adds what JSON says to the list at PATH.
    fn add(v: &mut Value, path: &[&str], json: &str) {
        let list = v.at_mut(path).and_then(Value::as_array_mut).unwrap();
        list.push(json::parse(json).unwrap());
    }

    fn vgcreate(name: &str, pvs: &[&str]) -> LvmGroup {
        LvmGroup {
            name: name.into(),
            extent_bytes: None,
            pvs: pvs.iter().map(ToString::to_string).collect(),
        }
    }

    fn sized(f: &mut Facts, volume: usize, size: LvmSize) {
        here(&mut f.lvm_commands).volumes[volume].size = Some(size);
    }

    /// The paths of V's open point CODE.
    fn paths<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let point = all.find(|o| o.get_str("code") == Some(code)).unwrap();
        let paths = point.arr_at(&["paths"]).iter();
        paths.filter_map(Value::as_str).collect()
    }

    /// V's `dm_devices`, each as `NAME LV`.
    fn numbered(v: &Value) -> Vec<String> {
        let all = v.arr_at(&["storage", "dm_devices"]).iter();
        let one = |d: &Value| {
            let lv = d.str_at(&["dm", "lv"]).unwrap();
            format!("{} {lv}", d.get_str("name").unwrap())
        };
        all.map(one).collect()
    }

    /// The groups of F, each as `NAME: PVS`.
    fn live(f: &Facts) -> Vec<String> {
        let one = |g: &Group<'_>| format!("{}: {}", g.name, g.pvs.join(" "));
        groups(f).iter().map(one).collect()
    }

    // Names.

    #[test]
    fn device_mappers_names_go_both_ways() {
        // autorewritten
        let long = "x".repeat(127);
        for (vg, lv, dm) in [
            (VG, "root", "rl_rocky10--lvm-root"),
            ("a", "b", "a-b"),
            ("a-b", "c-d", "a--b-c--d"),
            ("a--b", "c", "a----b-c"),
            // The odd one is the last of its run: no LV's name starts with one.
            ("a-", "b", "a---b"),
            (&long, &long, &format!("{long}-{long}")),
        ] {
            assert_eq!(dm_name(vg, lv), dm);
            assert_eq!(undo(dm), Some((vg.into(), lv.into())), "{dm}");
        }
        // LVM makes neither, but the first odd run is where they are parted.
        assert_eq!(undo("a-b-c"), Some(("a".into(), "b-c".into())));
        assert_eq!(undo("a-b---c"), Some(("a".into(), "b--c".into())));
        for no in ["luks", "a--b", "-a", "a-", "a---", "--a-b", "a-..", ""] {
            assert_eq!(undo(no), None, "{no}");
        }
        assert_eq!(undo(&format!("{long}x-a")), None);
        assert_eq!(undo(&format!("a-{long}x")), None);
    }

    #[test]
    fn a_volume_is_the_same_by_each_of_its_paths() {
        // autorewritten
        let link = format!("{BY_NAME}a--b-c");
        assert_eq!(unlinked(&link), "/dev/mapper/a--b-c");
        assert_eq!(unlinked("/dev/vda1"), "/dev/vda1");
        let all = ["/dev/a-b/c", "/dev/mapper/a--b-c", &link];
        for a in all {
            assert_eq!(lv_of(a), Some(("a-b".into(), "c".into())), "{a}");
            assert_eq!(one_name(a), ("a-b".into(), "c".into()), "{a}");
            assert!(all.iter().all(|b| same(a, b)), "{a}");
            assert!(!same(a, "/dev/a-b/d") && !same(a, "/dev/vda1"), "{a}");
        }
        let luks = format!("{BY_NAME}luks");
        for no in [
            "/dev/vda1",
            "/dev/mapper/luks",
            "/dev/a/b/c",
            "/dev/-a/b",
            "a/b",
            &luks,
        ] {
            assert_eq!(lv_of(no), None, "{no}");
            assert_eq!(one_name(no), (String::new(), no.into()));
            assert!(same(no, no) && !same(no, "/dev/vda2"), "{no}");
        }
    }

    /// LVM's alphabet for ids has `!` and `#` too.
    #[test]
    fn an_id_can_have_every_character_lvm_takes() {
        // autorewritten
        let id = "Kz85h6-WNR2-UxAH-wJ!T-jz#A-43Kh-iCVpV8";
        assert!(is_lvm_id(id));
        let odd = [id.replace('!', "?"), id.replace('-', ""), format!("{id}-")];
        assert!(!odd.iter().any(|no| is_lvm_id(no)));
        assert!(!is_lvm_id(&id[1..]) && !is_lvm_id(""));
        let mut f = rlvm();
        set(group(&mut f), "/logical_volumes/0/id", id);
        let path = format!("{FIRST}/logical_volumes/0/id");
        assert_eq!(at(&made(&f, &[]), &path).as_str(), Some(id));
    }

    // What the records say.

    #[test]
    fn a_file_makes_a_group_only_where_nothing_else_does() {
        // autorewritten
        let mut f = rlvm();
        let same_pv = f.lvm_backups[VG].clone();
        f.lvm_backups.insert("old".into(), same_pv);
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3"]);
        // By its volumes in the mountlist alone.
        f.lvm_commands = Found::Absent;
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3"]);
        // By a PV in it: one group, though two files have it.
        here(&mut f.mountlist).truncate(1);
        assert_eq!(live(&f), ["old: vda3"]);
        set(group(&mut f), "/physical_volumes/0/id", PV2);
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3"]);
        here(&mut f.mountlist).clear();
        assert!(live(&f).is_empty());
    }

    #[test]
    fn a_groups_disks_are_the_files_then_the_commands() {
        // autorewritten
        let hint = "/physical_volumes/1/device_hint";
        let mut f = two_pvs();
        here(&mut f.lvm_commands).groups = vec![vgcreate(VG, &["/dev/vdc1", "/dev/vda3"])];
        set(group(&mut f), hint, "/dev/vdb");
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3 vdb1 vdc1"]);
        // The hint is for what Mindi leaves out, a device without a number.
        here(&mut f.mountlist).pop();
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3 vdb vdc1"]);
        set(group(&mut f), hint, "/dev/vdb1");
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3 vdc1"]);

        // With neither every PV is the only group's, but not one of two groups'.
        let mut f = no_file();
        here(&mut f.lvm_commands).groups = vec![vgcreate(VG, &[])];
        assert_eq!(live(&f), ["rl_rocky10-lvm: vda3"]);
        here(&mut f.lvm_commands).groups.push(vgcreate("a", &[]));
        assert_eq!(live(&f), ["a: ", "rl_rocky10-lvm: "]);
    }

    #[test]
    fn every_record_can_name_a_volume() {
        // autorewritten
        let mut f = rlvm();
        here(&mut f.lvm_commands).volumes = vec![volume("listed")];
        row(&mut f, "/dev/data/all /data ext4 lvm");
        // Its size says that this is none.
        row(&mut f, "/dev/data/part /part ext4 4");
        let known: Vec<String> = known(&f).iter().map(|(g, l)| format!("{g}/{l}")).collect();
        let own = ["listed", "root", "swap"].map(|lv| format!("{VG}/{lv}"));
        assert_eq!(known[0], "data/all");
        assert_eq!(known[1..], own);
    }

    #[test]
    fn a_size_in_the_mountlist_is_no_volumes() {
        let mut f = rlvm();
        here(&mut f.mountlist)[1].size = RowSize::Kib(4);
        // It isn't taken for an LV then, but the device is still found.
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    // The group from its file.

    #[test]
    fn the_file_is_taken_when_every_size_agrees() {
        // autorewritten
        let v = made(&rlvm(), &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let pv = at(&v, &format!("{FIRST}/physical_volumes/0"));
        assert_eq!(pv.get_str("device"), Some("vda3"));
        let keys = pv.as_object().unwrap().iter().map(|(k, _)| k.as_str());
        let keys: Vec<&str> = keys.collect();
        assert_eq!(keys[..4], ["name", "id", "device_hint", "device"]);
        assert_eq!(numbered(&v), ["dm-0 root", "dm-1 swap"]);
        let c = at(&v, "/storage/disks/0/partitions/2/content");
        assert_eq!(c.get_str("uuid"), Some(PV));
    }

    type Change = fn(&mut Facts);

    #[test]
    fn a_file_older_than_the_disks_is_refused() {
        // autorewritten
        let cases: &[(Change, &str)] = &[
            (
                |f| here(&mut f.fdisk)[2].bytes += 4 << 20,
                "there root has 14382268416 bytes, but in the log 14386462720",
            ),
            (
                |f| here(&mut f.fdisk).push(no_table("/dev/mapper/rl_rocky10--lvm-new", 1 << 30)),
                "it lacks new, which the log has",
            ),
            (
                |f| row(f, "/dev/mapper/rl_rocky10--lvm-new /srv xfs lvm"),
                "it lacks rl_rocky10-lvm/new, which the mountlist has",
            ),
            (
                |f| here(&mut f.lvm_commands).volumes.push(volume("new")),
                "it lacks new, which i-want-my-lvm has",
            ),
            (
                |f| sized(f, 1, LvmSize::Extents(3428)),
                "there root has 3429 extents, which isn't i-want-my-lvm's size",
            ),
            (
                |f| sized(f, 1, LvmSize::Percent(90)),
                "isn't i-want-my-lvm's size",
            ),
            (
                |f| sized(f, 1, LvmSize::Percent(50)),
                "isn't i-want-my-lvm's size",
            ),
            // In whole KiB.
            (
                |f| {
                    let size = 16_102_981_632u64 + 1024;
                    set(group(f), "/physical_volumes/0/dev_size_bytes", size);
                },
                "there vda3 has 16102982656 bytes, but the partition has 16102981632",
            ),
            (
                |f| {
                    let size = 16_102_980_000u64;
                    set(group(f), "/physical_volumes/0/dev_size_bytes", size);
                },
                "there vda3 has 16102980000 bytes, but the partition has 16102981632",
            ),
            (
                |f| set(group(f), "/physical_volumes/0/pe_count", 3840u64),
                "its extents don't fit on vda3",
            ),
            (
                |f| set(group(f), "/physical_volumes/0/pe_start_bytes", 2048u64),
                "its extents begin where LVM has its own label on vda3",
            ),
            (
                |f| set(group(f), "/physical_volumes/0/id", PV2),
                "the mountlist has no physical volume aaaaaa",
            ),
            // Nor has any other record a disk of it.
            (
                |f| {
                    here(&mut f.mountlist).remove(0);
                    f.lvm_commands = Found::Absent;
                },
                "the mountlist has no physical volume Opv0gf",
            ),
            (
                |f| set(group(f), "/logical_volumes/1/segments/0/stripes/0", "pv1"),
                "root is on extents that aren't free",
            ),
        ];
        for (change, text) in cases {
            let mut f = rlvm();
            change(&mut f);
            refused(&f, &[], "lvm_stale", text);
        }
        let mut f = rlvm();
        let size = 16_102_981_632u64 + 1023;
        set(group(&mut f), "/physical_volumes/0/dev_size_bytes", size);
        // The right percent, rounded down.
        sized(&mut f, 1, LvmSize::Percent(89));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    /// The kernel makes no volume there.
    #[test]
    fn extents_that_begin_inside_a_sector_are_refused() {
        // autorewritten
        let mut f = rlvm();
        let disk = vda(&mut f);
        disk.sector_size = Some(4096);
        for p in &mut disk.parts {
            (p.start, p.sectors) = (p.start / 8, p.sectors / 8);
        }
        made(&f, &[]);
        let start = (1u64 << 20) - 512;
        set(group(&mut f), "/physical_volumes/0/pe_start_bytes", start);
        refused(&f, &[], "lvm_stale", "begin inside a sector of vda3");
    }

    #[test]
    fn no_two_volumes_have_one_extent() {
        // autorewritten
        // Where swap, of 410 extents, and root, of 3429, begin on 3839.
        for (swap, root, free) in [
            (0u64, 410u64, true),
            (3429, 0, true),
            (0, 409, false),
            (0, 411, false),
            (3429, 1, false),
            (3430, 0, false),
            (100, 0, false),
            (0, u64::MAX, false),
        ] {
            let mut f = rlvm();
            let g = group(&mut f);
            set(g, "/logical_volumes/0/segments/0/stripes/1", swap);
            set(g, "/logical_volumes/1/segments/0/stripes/1", root);
            if free {
                assert_eq!(open(&made(&f, &[])), ["xfs_features"], "{swap} {root}");
            } else {
                refused(&f, &[], "lvm_stale", "is on extents that aren't free");
            }
        }
    }

    #[test]
    fn stripes_count_as_one_segment() {
        // autorewritten
        let striped = |count: u64, stripes: &str| {
            let mut f = two_pvs();
            let segments = format!(
                r#"[{{"start_extent": 0, "extent_count": {count}, "type": "striped",
                 "stripe_count": 2, "stripe_size": 128, "stripes": {stripes}}}]"#
            );
            let segments = json::parse(&segments).unwrap();
            set(group(&mut f), "/logical_volumes/0/segments", segments);
            f
        };
        let two = r#"["pv0", 0, "pv1", 20]"#;
        let v = made(&striped(410, two), &[]);
        assert_eq!(
            at(&v, "/storage/dm_devices/1/slaves").compact(),
            r#"["vda3","vdb1"]"#
        );
        for (count, stripes) in [
            (411, two),
            (0, two),
            (410, "[]"),
            (410, r#"["pv0"]"#),
            (410, r#"["pv0", 0, "pv1"]"#),
            (410, r#"["pv0", "pv1"]"#),
            (410, "[0, 0]"),
        ] {
            let f = striped(count, stripes);
            refused(&f, &[], "not_understood", "the segments of swap");
        }
    }

    #[test]
    fn other_kinds_of_volume_and_odd_files_are_refused() {
        // autorewritten
        let mut f = rlvm();
        if let Some(Found::Here(t)) = f.lvm_backups.get_mut(VG) {
            t.odd = vec![("root".into(), "thin".into())];
        }
        let text = "rl_rocky10-lvm/root is of the type thin";
        refused(&f, &[], "lvm_segment", text);

        let mut f = rlvm();
        let n = NotUnderstood {
            what: "/etc/lvm/backup/rl_rocky10-lvm".into(),
            line: 7,
            text: "?".into(),
        };
        let bad = Found::Bad(Bad::NotUnderstood(n));
        f.lvm_backups.insert(VG.into(), bad);
        refused(&f, &[], "not_understood", "line 7");

        for (path, text) in [
            ("/extent_size_bytes", "rl_rocky10-lvm has no usable extent"),
            ("/physical_volumes/0/pe_count", "pv0 has no usable pe_count"),
            (
                "/logical_volumes/1/segments/0/extent_count",
                "rl_rocky10-lvm has no usable extent_count",
            ),
        ] {
            let mut f = rlvm();
            set(group(&mut f), path, "?");
            refused(&f, &[], "not_understood", text);
        }
        let mut f = rlvm();
        set(group(&mut f), "/extent_size_bytes", 1000u64);
        refused(&f, &[], "not_understood", "extents of 1000 bytes");
        for right in [1024, 4096, 128 << 10, 384 << 10, 4 << 20] {
            assert!(extent_size(right), "{right}");
        }
        for wrong in [0, 512, 1025, 3 << 10, (128 << 10) + 1, 192 << 10] {
            assert!(!extent_size(wrong), "{wrong}");
        }
    }

    /// LVM 2.02.66 wrote no `metadata_copies`.
    #[test]
    fn a_file_of_an_old_lvm_is_taken() {
        // autorewritten
        let new = fixture::load("rlvm");
        let mut old = fixture::load("rlvm");
        let path = format!("etc/lvm/backup/{VG}");
        let Some(Small::Bytes(file)) = old.files.get_mut(&path) else {
            panic!();
        };
        let text = String::from_utf8(file.clone()).unwrap();
        *file = text.replace("metadata_copies = 0", "").into();
        assert_ne!(*file, text.into_bytes());
        let [old, new] = [old, new].map(|b| made(&facts::read(&b), &[]));
        assert_eq!(old.get("storage"), new.get("storage"));
        assert_eq!(open(&old), open(&new));
        assert!(notes(&old).contains(&"lvm_old") && !notes(&new).contains(&"lvm_old"));
    }

    // Whether the file is as new as the disks.

    #[test]
    fn a_file_that_nothing_confirms_is_a_guess() {
        // autorewritten
        let mut f = unproven();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["lvm_unchecked", "xfs_features"]);
        assert_eq!(paths(&v, "lvm_unchecked"), [FIRST]);
        assert_eq!(
            told(&v, "lvm_unchecked", "what"),
            "the volumes of rl_rocky10-lvm are as /etc/lvm/backup/rl_rocky10-lvm has them: \
             swap 1.6 GiB, 410 extents, from extent 0 of vda3; \
             root 13.4 GiB, 3429 extents, from extent 410 of vda3"
        );
        // A percent is too coarse for it.
        sized(&mut f, 1, LvmSize::Percent(89));
        assert_eq!(open(&made(&f, &[])), ["lvm_unchecked", "xfs_features"]);
        sized(&mut f, 1, LvmSize::Extents(3429));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    #[test]
    fn a_volume_on_two_disks_is_told_of_with_both() {
        let mut f = two_pvs();
        here(&mut f.fdisk).truncate(2);
        let v = made(&f, &[]);
        let text = told(&v, "lvm_unchecked", "what");
        let root = "3439 extents, 3429 from extent 410 of vda3 and 10 from extent 0 of vdb1";
        assert!(text.ends_with(root), "{text}");
    }

    #[test]
    fn a_block_of_the_log_that_is_not_understood_says_nothing() {
        // autorewritten
        let fault = || {
            Some(NotUnderstood {
                what: "the log's fdisk section".into(),
                line: 1,
                text: "?".into(),
            })
        };
        let mut f = rlvm();
        let root = &mut here(&mut f.fdisk)[2];
        (root.bytes, root.fault) = (1, fault());
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        here(&mut f.fdisk)[3].fault = fault();
        assert_eq!(open(&made(&f, &[])), ["lvm_unchecked", "xfs_features"]);
    }

    /// Only that it is an odd one can show that it is wrong.
    #[test]
    fn a_group_that_begins_where_lvm_has_none_begin_is_told_of() {
        // autorewritten
        let path = "/physical_volumes/0/pe_start_bytes";
        // As a flipped bit has it, as LVM had it before 2010, and the least.
        for start in [2008 * 512, 384 * 512, 4096u64] {
            let mut f = rlvm();
            set(group(&mut f), path, start);
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["lvm_start", "xfs_features"]);
            let path = format!("{FIRST}{path}");
            assert_eq!(at(&v, &path).as_u64(), Some(start));
            assert_eq!(paths(&v, "lvm_start"), [path]);
            let what = format!(
                "LVM's room for volumes on vda3 begins {start} bytes from its start, as \
                 /etc/lvm/backup/rl_rocky10-lvm has it"
            );
            assert_eq!(told(&v, "lvm_start", "what"), what);
        }
    }

    // The group without its file.

    #[test]
    fn without_the_file_the_group_is_made_up() {
        // autorewritten
        for gone in [Found::Absent, bad("set 3 is damaged")] {
            let mut f = rlvm();
            f.lvm_backups = BTreeMap::from([(VG.into(), gone)]);
            let v = made(&f, &[]);
            assert_eq!(v, made(&f, &[]));
            assert_eq!(open(&v), ["lvm_layout", "lvm_uuids", "xfs_features"]);
            let g = at(&v, FIRST);
            assert_eq!(g.get_u64("extent_size_bytes"), Some(4 << 20));
            // Known from the mountlist, so it stays.
            assert_eq!(g.arr_at(&["physical_volumes"])[0].get_str("id"), Some(PV));
            let lvs = g.arr_at(&["logical_volumes"]);
            assert_eq!(lvs[0].get_str("name"), Some("swap"));
            assert_eq!(lvs[1].get_u64("size_bytes"), Some(14_382_268_416));
            // Each new id is named, and no other.
            let id = |o: &Value| o.get_str("id").unwrap().to_string();
            let (group, swap, root) = (id(g), id(&lvs[0]), id(&lvs[1]));
            assert!([&group, &swap, &root].iter().all(|id| is_lvm_id(id)));
            assert!(group != swap && swap != root);
            assert_eq!(
                told(&v, "lvm_uuids", "what"),
                format!(
                    "new LVM ids: {VG} {group}; swap {swap}; root {root}.  LVM will show {VG} and \
                     its volumes as made by bko-mondo at the time 0, in version 1"
                )
            );
            assert_eq!(
                told(&v, "lvm_layout", "what"),
                "the volumes of rl_rocky10-lvm lie one after the other, with the sizes that are \
                 known, in extents of 4 MiB: swap 1.6 GiB, 410 extents, from extent 0 of vda3; \
                 root 13.4 GiB, 3429 extents, from extent 410 of vda3.  vda3 holds 3839 extents, \
                 from 1 MiB on"
            );
            let lists = ["physical_volumes", "logical_volumes"].map(|k| format!("{FIRST}/{k}"));
            assert_eq!(paths(&v, "lvm_layout"), lists);
        }
    }

    #[test]
    fn every_value_that_is_made_up_is_named() {
        // autorewritten
        // No id of LVM's: the PV gets a new one too.
        let mut f = no_file();
        here(&mut f.mountlist)[0].id = Some("short".into());
        let v = made(&f, &[]);
        let id = at(&v, &format!("{FIRST}/physical_volumes/0/id")).as_str();
        let id = id.filter(|id| is_lvm_id(id)).unwrap();
        let what = told(&v, "lvm_uuids", "what");
        assert!(what.contains(&format!("; vda3 {id}; swap ")), "{what}");
        let all = [
            "id",
            "physical_volumes/0/id",
            "logical_volumes/0/id",
            "logical_volumes/1/id",
            "logical_volumes/0/creation_host",
            "logical_volumes/0/creation_time",
            "logical_volumes/1/creation_host",
            "logical_volumes/1/creation_time",
            "creation_host",
            "creation_time",
            "seqno",
        ];
        assert_eq!(paths(&v, "lvm_uuids"), all.map(|p| format!("{FIRST}/{p}")));
    }

    /// The ids too: they are the same each time.
    #[test]
    fn a_made_up_group_is_written_as_the_file_would_be() {
        // autorewritten
        let v = made(&no_file(), &[]);
        assert_eq!(
            at(&v, FIRST).compact(),
            concat!(
                r#"{"name":"rl_rocky10-lvm","id":"neQwvB-aoPe-elUp-Ab93-HSZA-xnpG-B4Z3Qt","#,
                r#""seqno":1,"format":"lvm2","status":["RESIZEABLE","READ","WRITE"],"#,
                r#""flags":[],"extent_size_bytes":4194304,"max_lv":0,"max_pv":0,"#,
                r#""metadata_copies":0,"physical_volumes":["#,
                r#"{"name":"pv0","id":"Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9","#,
                r#""device_hint":"/dev/vda3","device":"vda3","dev_size_bytes":16102981632,"#,
                r#""pe_start_bytes":1048576,"pe_count":3839,"status":["ALLOCATABLE"]}],"#,
                r#""logical_volumes":["#,
                r#"{"name":"swap","id":"66nj5S-dthN-0OLZ-l5Q4-bfUK-cKeK-QPDcdN","#,
                r#""status":["READ","WRITE","VISIBLE"],"flags":[],"size_bytes":1719664640,"#,
                r#""creation_host":"bko-mondo","creation_time":0,"segments":["#,
                r#"{"start_extent":0,"extent_count":410,"type":"striped","#,
                r#""stripe_count":1,"stripes":["pv0",0]}]},"#,
                r#"{"name":"root","id":"bl7YOw-VT70-Iqnq-AKAr-MX5h-3z3p-xyguT2","#,
                r#""status":["READ","WRITE","VISIBLE"],"flags":[],"size_bytes":14382268416,"#,
                r#""creation_host":"bko-mondo","creation_time":0,"segments":["#,
                r#"{"start_extent":0,"extent_count":3429,"type":"striped","#,
                r#""stripe_count":1,"stripes":["pv0",410]}]}],"#,
                r#""creation_host":"bko-mondo","creation_time":0}"#
            )
        );
    }

    #[test]
    fn a_made_up_group_has_the_extents_of_its_vgcreate() {
        // autorewritten
        // The last is no size LVM takes.
        for (recorded, taken) in [(1 << 20, 1 << 20), (512, 4 << 20)] {
            let mut f = no_file();
            here(&mut f.lvm_commands).groups[0].extent_bytes = Some(recorded);
            let g = made(&f, &[]);
            let g = at(&g, FIRST);
            assert_eq!(g.get_u64("extent_size_bytes"), Some(taken));
            let root = &g.arr_at(&["logical_volumes"])[1];
            assert_eq!(root.get_u64("size_bytes"), Some(14_382_268_416));
        }
    }

    #[test]
    fn a_volume_without_a_size_is_asked_for() {
        // autorewritten
        let swap = "rl_rocky10-lvm/swap.extents=410";
        let mut f = no_log(no_file());
        sized(&mut f, 1, LvmSize::Percent(89));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        let names: Vec<&str> = s.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            ["rl_rocky10-lvm/swap.extents", "rl_rocky10-lvm/root.extents"]
        );
        assert_eq!(s.needs[0].offer, None);
        assert_eq!(s.needs[1].offer.as_deref(), Some("3455"));
        assert_eq!(
            s.needs[1].why,
            "how many extents of 4194304 bytes rl_rocky10-lvm/root had, only that it had 89% of \
             the group's 3839"
        );
        let v = made(&f, &[swap, "rl_rocky10-lvm/root.extents=3429"]);
        let root = format!("{FIRST}/logical_volumes/1/size_bytes");
        assert_eq!(at(&v, &root).as_u64(), Some(14_382_268_416));
        assert_eq!(from(&v, &root), "user");
        let much = [swap, "rl_rocky10-lvm/root.extents=3430"];
        refused(&f, &much, "records_disagree", "bigger than its disks");
        // The commands' own number will do.
        sized(&mut f, 0, LvmSize::Extents(410));
        sized(&mut f, 1, LvmSize::Extents(3429));
        assert_eq!(at(&made(&f, &[]), &root).as_u64(), Some(14_382_268_416));
    }

    #[test]
    fn what_a_first_group_lacks_does_not_hide_what_a_second_one_does() {
        // autorewritten
        let mut f = with_data(no_file(), &["a", "b"]);
        f.lvm_backups.clear();
        for lv in ["a", "b"] {
            row(&mut f, &format!("/dev/data/{lv} /{lv} xfs lvm"));
        }
        here(&mut f.fdisk).retain(|d| !d.device.starts_with("/dev/mapper/"));
        let s = stopped(&f, &["vdb.use=yes"]);
        let names: Vec<&str> = s.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "data/a.extents",
                "data/b.extents",
                "rl_rocky10-lvm/swap.extents",
                "rl_rocky10-lvm/root.extents"
            ]
        );
    }

    #[test]
    fn the_logs_size_goes_before_the_commands_and_an_answer_before_both() {
        // autorewritten
        let root = format!("{FIRST}/logical_volumes/1/size_bytes");
        let mut f = no_file();
        sized(&mut f, 1, LvmSize::Extents(5));
        let v = made(&f, &[]);
        assert_eq!(at(&v, &root).as_u64(), Some(14_382_268_416));
        // Against the log's size it is an answer to accept.
        let answer = ["rl_rocky10-lvm/root.extents=3000"];
        let v = made(&f, &answer);
        assert_eq!(at(&v, &root).as_u64(), Some(3000 << 22));
        assert_eq!(paths(&v, "overruled"), [root]);
        let what = told(&v, "overruled", "what");
        assert!(what.ends_with("the backup says 3429"), "{what}");
        // With the file there is nothing to set.
        refused(&rlvm(), &answer, "usage", "nothing");
        // A part of an extent takes a whole one.
        here(&mut f.fdisk)[2].bytes += 1;
        let text = "root needs 3430 extents of 4194304 bytes, and the group has 3839";
        refused(&f, &[], "records_disagree", text);
    }

    // The groups, their disks and their numbers.

    #[test]
    fn dm_numbers_are_the_sources_where_the_size_tells() {
        // autorewritten
        let mut f = rlvm();
        let n = here(&mut f.partitions);
        (n[5].0, n[6].0) = ("dm-1".into(), "dm-0".into());
        here(&mut f.swaps).clear();
        let v = made(&f, &[]);
        assert_eq!(numbered(&v), ["dm-0 swap", "dm-1 root"]);
        assert_eq!(from(&v, "/storage/dm_devices/0/name"), "derived");
        // Without them, in the order of the file.
        f.partitions = Found::Absent;
        assert_eq!(numbered(&made(&f, &[])), ["dm-0 swap", "dm-1 root"]);

        // Two of one size, and a size that two numbers have, tell nothing.
        for (lvs, numbers, want) in [
            ("a", "dm-5", "dm-5 a"),
            ("a", "dm-5 dm-6", "dm-2 a"),
            ("a b", "dm-5", "dm-2 a, dm-3 b"),
        ] {
            let lvs: Vec<&str> = lvs.split(' ').collect();
            let mut f = with_data(rlvm(), &lvs);
            let numbers = numbers.split(' ').map(|n| (n.to_string(), 100 << 12));
            here(&mut f.partitions).extend(numbers);
            let all = numbered(&made(&f, &["vdb.use=yes"]));
            assert_eq!(all[..2], ["dm-0 root", "dm-1 swap"]);
            assert_eq!(all[2..].join(", "), want);
        }
    }

    #[test]
    fn a_place_among_the_groups_counts_only_those_that_are_made() {
        // autorewritten
        let mut f = with_data(rlvm(), &["a"]);
        f.lvm_backups.remove(VG);
        let second = "/storage/lvm/volume_groups/1";
        for (set, group) in [(&[][..], FIRST), (&["vdb.use=yes"], second)] {
            let v = made(&f, set);
            assert_eq!(at(&v, group).get_str("name"), Some(VG));
            assert_eq!(paths(&v, "lvm_uuids")[0], format!("{group}/id"));
            let pvs = format!("{group}/physical_volumes");
            assert_eq!(paths(&v, "lvm_layout")[0], pvs);
        }
    }

    #[test]
    fn a_second_groups_file_is_told_of_at_its_own_place() {
        let v = made(&with_data(unproven(), &["a"]), &["vdb.use=yes"]);
        let second = "/storage/lvm/volume_groups/1";
        assert_eq!(paths(&v, "lvm_unchecked"), [second]);
        assert_eq!(at(&v, second).get_str("name"), Some(VG));
    }

    #[test]
    fn a_group_without_volumes_needs_no_proof() {
        let v = made(&with_data(rlvm(), &[]), &["vdb.use=yes"]);
        assert_eq!(at(&v, FIRST).get_str("name"), Some("data"));
        assert!(!open(&v).contains(&"lvm_unchecked"));
    }

    #[test]
    fn a_group_brings_all_its_disks() {
        // autorewritten
        let both = r#"["vda3","vdb1"]"#;
        let v = made(&two_pvs(), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        assert_eq!(open(&v), ["xfs_features"]);
        // By the id, not by the file's hint.
        let pv = at(&v, &format!("{FIRST}/physical_volumes/1"));
        assert_eq!(pv.get_str("device"), Some("vdb1"));
        assert_eq!(at(&v, "/storage/dm_devices/0/slaves").compact(), both);
        refused(&two_pvs(), &["vdb.use=no"], "usage", "vdb");

        // Without the file: over both in their order.
        let mut f = two_pvs();
        f.lvm_backups.clear();
        here(&mut f.lvm_commands).groups = vec![vgcreate(VG, &["/dev/vda3", "/dev/vdb1"])];
        here(&mut f.fdisk)[2].bytes = 3600 << 22;
        here(&mut f.partitions)[5].1 = 3600 << 12;
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, &format!("{FIRST}/logical_volumes/1/segments")).compact(),
            concat!(
                r#"[{"start_extent":0,"extent_count":3429,"type":"striped","#,
                r#""stripe_count":1,"stripes":["pv0",410]},"#,
                r#"{"start_extent":3429,"extent_count":171,"type":"striped","#,
                r#""stripe_count":1,"stripes":["pv1",0]}]"#
            )
        );
        assert_eq!(at(&v, "/storage/dm_devices/0/slaves").compact(), both);
    }

    #[test]
    fn a_disk_with_two_runs_of_a_volume_is_named_once() {
        // autorewritten
        let mut f = rlvm();
        let g = group(&mut f);
        set(g, "/logical_volumes/1/segments/0/extent_count", 3000u64);
        let rest = r#"{"start_extent": 3000, "extent_count": 429, "type": "striped",
             "stripe_count": 1, "stripes": ["pv0", 3410]}"#;
        add(g, &["logical_volumes", "1", "segments"], rest);
        let v = made(&f, &[]);
        let slaves = at(&v, "/storage/dm_devices/0/slaves");
        assert_eq!(slaves.compact(), r#"["vda3"]"#);
    }

    #[test]
    fn two_groups_on_one_pv_are_refused() {
        // autorewritten
        let text = "/dev/vda3 is a part of the volume group rl_rocky10-lvm by one record, but of \
                    rm_rocky10-lvm by another";
        let mut f = rlvm();
        here(&mut f.lvm_commands).groups[0].name = "rm_rocky10-lvm".into();
        refused(&f, &[], "records_disagree", text);
        // Also on a disk that isn't made.
        let mut f = data_group(0);
        here(&mut f.lvm_commands).groups = ["data", "two"]
            .map(|vg| vgcreate(vg, &["/dev/vdb1"]))
            .into();
        refused(&f, &[], "records_disagree", "/dev/vdb1 is a part of");
    }

    #[test]
    fn a_pv_on_a_whole_disk_is_refused() {
        // autorewritten
        // Mindi leaves it out of the mountlist: only the file has it.
        let mut f = two_pvs();
        here(&mut f.mountlist).pop();
        here(&mut f.fdisk)[1] = no_table("/dev/vdb", 10_737_418_240);
        set(group(&mut f), "/physical_volumes/1/device_hint", "/dev/vdb");
        refused(&f, &[], "whole_disk", "/dev/vdb");
        // The first disk of an old RAID controller: no plain name.
        let mut f = rlvm();
        f.lvm_commands = Found::Absent;
        here(&mut f.mountlist).remove(0);
        set(
            group(&mut f),
            "/physical_volumes/0/device_hint",
            "/dev/cciss/c0d0",
        );
        refused(&f, &[], "whole_disk", "/dev/cciss/c0d0 is a whole disk");
        // By vgcreate's line.
        let mut f = no_file();
        here(&mut f.lvm_commands).groups = vec![vgcreate(VG, &["/dev/vda3", "/dev/vdb"])];
        refused(&f, &[], "whole_disk", "/dev/vdb");
    }

    #[test]
    fn a_data_group_without_files_stays_out_with_its_disk() {
        // autorewritten
        let v = made(&data_group(9), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 2);
        let device = at(&v, "/storage/fstab/5/resolves_to");
        assert_eq!(device.as_str(), Some("dm-0"));

        let v = made(&data_group(0), &[]);
        assert_eq!(v.arr_at(&["storage", "disks"]).len(), 1);
        assert_eq!(v.arr_at(&["storage", "lvm", "volume_groups"]).len(), 0);
        assert_eq!(open(&v), ["disk_left_out", "ext_features"]);
        let v = made(&data_group(0), &["vdb.use=yes"]);
        assert!(open(&v).contains(&"mount_empty"));
    }

    #[test]
    fn a_group_that_no_record_has_a_disk_of_is_left_out_if_it_can_be() {
        // autorewritten
        let mut f = data_group(0);
        here(&mut f.mountlist).remove(3);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["disk_left_out", "ext_features"]);
        // The line of fstab that has no device for it.
        assert_eq!(paths(&v, "disk_left_out"), ["/storage/fstab/5/resolves_to"]);

        let mut f = data_group(9);
        here(&mut f.mountlist).remove(3);
        let text = "the volume group data, with /data, but none says which disks it is on";
        refused(&f, &[], "disk_unreadable", text);
        let mut f = no_file();
        f.lvm_commands = Found::Absent;
        here(&mut f.mountlist).remove(0);
        let text = "the volume group rl_rocky10-lvm, with /, but none says which disks";
        refused(&f, &[], "disk_unreadable", text);
    }

    #[test]
    fn a_volume_that_nothing_mounts_is_made_empty() {
        let mut f = rlvm();
        here(&mut f.mountlist).pop();
        here(&mut f.fstab).pop();
        f.swaps = Found::Here(Vec::new());
        assert_eq!(open(&made(&f, &[])), ["empty_lv", "xfs_features"]);
    }
}
