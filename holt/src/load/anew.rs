//! What a stage may make anew without --erase (docs/design/layload.md, "The
//! marks").  A stage's row knows what is there by its UUID: not who made it,
//! nor whether anything was put into it since.  A restore finished by hand
//! after load's partition stage, or after a stage of load's that stopped,
//! looks there like load's own half-made one, and an md array made again
//! gives back the old system it held before the partition stage.  So load
//! goes by the contents: as a partition, assemble or format stage ends,
//! stops or fails, the targets' marks (`LEFT`) get the SHA-256 of what each
//! disk, partition and file system there holds, and without --erase it is
//! wiped or made anew only while it holds just that.

use super::codes::{Problem, ProblemCode};
use super::commands::{Built, Cmd, Names, lv_ends, md_layout_name, md_parity};
use super::layout::{Disk, Layout};
use super::plan::WouldRun;
use super::status::{self, disk_says};
use super::target::{self, Mapping, System};
use super::{Options, Stage};
use crate::bytes::{ByteSource, FileSource, OffsetSource, Sha256};
use crate::json::Value;
use crate::other::Family;
use crate::probe::md::{self, State};
use crate::sys::Sys;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The marks (`status::disk_marks`) of what load left on each target, one
/// content a line: `OLDER` than this session's partition stage, `MADE` by
/// load, `BEGUN` or `HELD`.  Once a stage from mount on has ended well only the
/// disk's own line stays, and `BY_HAND`: what is there is in use, whoever made
/// it.  None on a disk this session's load made nothing on.  (In `RUN_DIR`: a
/// reboot forgets them.)
pub(crate) const LEFT: &str = "left";

const OLDER: &str = "older";
const MADE: &str = "made";
/// An array, container or volume group that an assemble stage had made when
/// it stopped.
const BEGUN: &str = "begun";
/// A member of an array that an assemble stage had made anew when it ended or
/// stopped, of members that weren't `whole_arrays`'.  Which of a mirror's
/// halves is read is chance, so no SHA-256 of a file system on it says
/// whether that is older: it is while the members hold what they held.
const HELD: &str = "held";

/// A line of its own, without a content: no format stage has ended since the
/// partition stage.
const DUE: &str = "due";
/// Two more: a boot or close stage has ended with files there that this
/// session's load didn't copy; and the boot stage has.  They show only while
/// they are mounted.
const BY_HAND: &str = "by-hand";
const BOOTED: &str = "booted";

/// What the `LEFT` marks of a run's targets say, all of them together: a
/// content is known on whichever disk it is.
#[derive(Debug, Clone, Default)]
pub(crate) struct Left {
    /// A mark of a disk that is surely its own: this session's load made
    /// something there.
    pub(crate) here: bool,
    /// `DUE` in such a one.
    pub(crate) due: bool,
    /// So with `BY_HAND` and `BOOTED`.
    by_hand: bool,
    pub(crate) booted: bool,
    /// The SHA-256 of each content, by what its line calls it.
    older: BTreeSet<String>,
    made: BTreeSet<String>,
    /// None once assemble has ended or format begins: from then on a restore
    /// may be in one.
    begun: BTreeSet<String>,
    held: BTreeSet<String>,
}

pub(crate) fn left(mapping: &Mapping, system: &System, sys: &Sys) -> Left {
    // autorewritten
    let mut out = Left::default();
    let targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    for (says, sure) in targets.filter_map(|t| disk_says(LEFT, t, system, sys)) {
        out.here |= sure;
        for line in says.lines() {
            match line.split_once(' ') {
                Some((OLDER, sha)) => _ = out.older.insert(sha.into()),
                Some((MADE, sha)) => _ = out.made.insert(sha.into()),
                Some((BEGUN, sha)) => _ = out.begun.insert(sha.into()),
                Some((HELD, sha)) => _ = out.held.insert(sha.into()),
                None if line == DUE => out.due |= sure,
                None if line == BY_HAND => out.by_hand |= sure,
                None if line == BOOTED => out.booted |= sure,
                // (The disk's own line, for one.)
                _ => {}
            }
        }
    }
    out
}

/// Whether this session's load made something on one of the targets.
pub(crate) fn here(mapping: &Mapping, system: &System, sys: &Sys) -> bool {
    let mut targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    targets.any(|t| disk_says(LEFT, t, system, sys).is_some())
}

impl Left {
    /// Whether F is load's own, to wipe or make anew.  (What is only `HELD`
    /// isn't.)
    fn knows(&self, f: &Found) -> bool {
        f.is_of(&self.older) || f.is_of(&self.made) || f.is_of(&self.begun)
    }

    /// The marks' lines.
    fn text(&self) -> String {
        // autorewritten
        let flags = [
            (DUE, self.due),
            (BY_HAND, self.by_hand),
            (BOOTED, self.booted),
        ];
        let contents = [
            (OLDER, &self.older),
            (MADE, &self.made),
            (BEGUN, &self.begun),
            (HELD, &self.held),
        ];
        let set = flags.into_iter().filter(|(_, is)| *is);
        let mut lines: Vec<String> = set.map(|(line, _)| format!("{line}\n")).collect();
        for (what, shas) in contents {
            lines.extend(shas.iter().map(|sha| format!("{what} {sha}\n")));
        }
        lines.concat()
    }
}

/// Somewhere STAGE (assemble or format) makes something, or (partition) no
/// later stage does: the node, the source's name of it ("": a file system's,
/// or a partition's that the source hasn't), the source disks it is on, and
/// `volumes_in` it.
struct Place {
    stage: Stage,
    node: String,
    dev: String,
    disks: Vec<String>,
    volumes: Option<Vec<(u64, u64)>>,
}

impl Place {
    /// Whether it is, or may be, on one of the source disks DISKS.
    fn on(&self, disks: &[String]) -> bool {
        self.disks.is_empty() || self.disks.iter().any(|d| disks.contains(d))
    }
}

fn names<'a>(layout: &'a Layout, mapping: &'a Mapping) -> Names<'a> {
    Names {
        layout,
        mapping,
        made: BTreeMap::new(),
        nowhere: std::cell::RefCell::default(),
    }
}

/// The source disk D and its partitions, a BSD disklabel's too, each with its
/// node on the target.
fn devs<'a>(layout: &'a Layout, names: &Names<'_>, d: &'a Disk) -> Vec<(&'a str, String)> {
    // autorewritten
    let label = layout
        .device(&d.name)
        .and_then(|v| v.get("label_partitions"))
        .and_then(Value::as_array);
    let label = label.into_iter().flatten();
    std::iter::once(d.name.as_str())
        .chain(d.parts.iter().map(|p| p.name.as_str()))
        .chain(label.filter_map(|p| p.get_str("name")))
        .filter_map(|dev| Some((dev, names.dev(dev)?)))
        .collect()
}

/// The disks and partitions, and the file systems format makes.  (Not what
/// assemble makes on what it made: it shows in the partition.)
fn places(layout: &Layout, mapping: &Mapping, system: &System, built: &Built) -> Vec<Place> {
    // autorewritten
    let names = names(layout, mapping);
    let assembled = |node: &str| {
        let mut commands = built.stage(Stage::Assemble).iter();
        commands.any(|c| names_node(c, node))
    };
    let formatted = |node: &str| built.filesystems.iter().any(|f| f.0 == node);
    let mut out: Vec<Place> = Vec::new();
    for (src, tgt) in &mapping.pairs {
        let Some(d) = layout.disk(src) else { continue };
        let named = devs(layout, &names, d).into_iter();
        // And those that are there: somebody may have added one.
        let there = system.disk(tgt).map_or(&[][..], |t| &t.parts);
        for (dev, node) in named.chain(there.iter().map(|p| ("", p.dev_path()))) {
            if out.iter().any(|p| p.node == node) {
                continue;
            }
            let stage = if assembled(&node) {
                Stage::Assemble
            } else if formatted(&node) {
                continue; // below
            } else {
                Stage::Partition
            };
            out.push(Place {
                stage,
                node,
                dev: dev.into(),
                disks: vec![d.name.clone()],
                volumes: volumes_in(layout, dev),
            });
        }
    }
    for (node, _, _) in &built.filesystems {
        let commands = built.stage(Stage::Format).iter();
        let making = commands.filter(|c| names_node(c, node));
        out.push(Place {
            stage: Stage::Format,
            node: node.clone(),
            dev: String::new(),
            disks: making.flat_map(|c| c.on.clone()).collect(),
            volumes: Some(Vec::new()),
        });
    }
    out
}

/// `places`' nodes that are on the targets themselves, not in what assemble
/// makes there, each with its stage.
pub(crate) fn on_the_disks(
    layout: &Layout,
    mapping: &Mapping,
    system: &System,
    built: &Built,
) -> Vec<(Stage, String)> {
    // autorewritten
    let names = names(layout, mapping);
    let disks = mapping.pairs.iter().filter_map(|(src, _)| layout.disk(src));
    let own: Vec<String> = disks
        .flat_map(|d| devs(layout, &names, d))
        .map(|(_, node)| node)
        .collect();
    places(layout, mapping, system, built)
        .into_iter()
        .filter(|p| p.stage != Stage::Format || own.contains(&p.node))
        .map(|p| (p.stage, p.node))
        .collect()
}

/// Where what is in the arrays and containers on the source's device DEV
/// starts, and in the logical volumes there, and where these end (`lv_ends`):
/// from a byte on so many.  None: load can't tell where one of them is.
fn volumes_in(layout: &Layout, dev: &str) -> Option<Vec<(u64, u64)>> {
    // autorewritten
    let of_group = |x: &String| {
        let content = layout.content(x);
        content.and_then(|c| c.get_str("type")) == Some("LVM2_member")
    };
    let mut out = Vec::new();
    // How much of a volume: a container's data in one is further in.
    let mut head = HEAD;
    let all = ["dm_devices", "md_arrays"].map(|list| layout.arr(&["storage", list]));
    let names = all.into_iter().flatten().filter_map(|x| x.get_str("name"));
    for x in names.filter(|x| *x != dev) {
        let Some(way) = way_up(layout, dev, x, 0) else {
            continue;
        };
        let under = &way[..way.len() - 1];
        if let Some(group) = under.iter().position(of_group) {
            // In a volume of that group's, so from its start on.
            let (at, len) = down(layout, &way[group + 1..], (0, HEAD))?;
            head = head.max(at.checked_add(len)?);
        } else {
            out.push(down(layout, &way, (0, HEAD))?);
        }
    }
    for vg in layout.arr(&["storage", "lvm", "volume_groups"]) {
        let pvs = vg.get("physical_volumes").and_then(Value::as_array);
        for pv in pvs.into_iter().flatten() {
            let on = pv.get_str("device").unwrap_or_default();
            let Some(way) = way_up(layout, dev, on, 0) else {
                continue;
            };
            for (_, at, len) in lv_ends(vg, pv, head) {
                out.push(down(layout, &way, (at, len))?);
            }
        }
    }
    Some(out)
}

/// The source's devices from DEV up to X, which is on it, DEPTH below
/// another.  None: it isn't.
fn way_up(layout: &Layout, dev: &str, x: &str, depth: usize) -> Option<Vec<String>> {
    // autorewritten
    if x == dev {
        return Some(vec![x.into()]);
    }
    // (A damaged dump's devices may be on each other.)
    if depth >= 8 {
        return None;
    }
    let on = layout.slaves(x);
    let mut on = on.iter();
    let mut way = on.find_map(|under| way_up(layout, dev, under, depth + 1))?;
    way.push(x.into());
    Some(way)
}

/// Where the PART (from a byte on so many) of the last device of WAY
/// (`way_up`) is on its first.
fn down(layout: &Layout, way: &[String], part: (u64, u64)) -> Option<(u64, u64)> {
    let mut steps = way.windows(2).rev();
    steps.try_fold(part, |part, step| below(layout, &step[1], &step[0], part))
}

/// Where the part of the source's array or container X (or volume) is on
/// UNDER, one of those it is on: in an array of stripes, all of the rows that
/// it is in.
fn below(layout: &Layout, x: &str, under: &str, (at, len): (u64, u64)) -> Option<(u64, u64)> {
    // autorewritten
    let Some(c) = layout.content(under) else {
        // (A hidden volume, one half of another or a pool's: as far in.)
        return Some((at, len));
    };
    let (start, at, len) = match c.get_str("type")? {
        "crypto_LUKS" => {
            let segment = c.at(&["segments", "0"]);
            let start = segment.and_then(|s| s.get_u64_lenient("offset"));
            (start.unwrap_or(data_offset(c)), at, len)
        }
        "linux_raid_member" if c.get_str("level") == Some("raid1") => (data_offset(c), at, len),
        "linux_raid_member" => {
            let (at, len) = rows(layout, x, c, (at, len))?;
            (data_offset(c), at, len)
        }
        _ => return None,
    };
    Some((start.checked_add(at)?, len))
}

/// The rows that a part of the array of stripes X is in, on a member with the
/// content C: from a byte of its data on so many.
fn rows(layout: &Layout, x: &str, c: &Value, (at, len): (u64, u64)) -> Option<(u64, u64)> {
    // autorewritten
    let chunk = c.get_u64("chunk_size").filter(|n| *n > 0)?;
    let last = at.checked_add(len)?.checked_sub(1)?;
    let first = md_row(c, at / chunk)?;
    let end = md_row(c, last / chunk)?.checked_add(1)?;
    if c.get_str("level") == Some("raid0") {
        // Where its smallest member ends, a raid0 goes on on the others.
        let members = layout.slaves(x);
        let sizes = members
            .iter()
            .map(|m| layout.content(m)?.get_u64("data_size_bytes"));
        let smallest = sizes.collect::<Option<Vec<u64>>>()?.into_iter().min()?;
        if end > smallest / chunk {
            return None;
        }
    }
    let rows = end.checked_sub(first)?;
    Some((first.checked_mul(chunk)?, rows.checked_mul(chunk)?))
}

/// The row that chunk N is in, or its first copy, on each member of an array
/// of stripes that one with the content C is of.
fn md_row(c: &Value, n: u64) -> Option<u64> {
    // autorewritten
    let disks = c.get_u64("raid_disks")?;
    let row = |parity| n.checked_div(disks.checked_sub(parity)?);
    match c.get_str("level")? {
        "raid0" => row(0),
        "raid4" | "raid5" => row(1),
        "raid6" => row(2),
        "raid10" => {
            // As in `md_layout_name`: near copies, and offset ones a row on.
            let how = c.get_u64("layout")?;
            let near = how & 0xff;
            let offset = how & 0x10000 != 0;
            let rows = if offset { (how >> 8) & 0xff } else { 1 };
            n.checked_mul(near)?.checked_div(disks)?.checked_mul(rows)
        }
        _ => None,
    }
}

/// Whether the member at PLACE of an array with the content C has parity in
/// ROW, not data.  None: the array has none, or in places load doesn't know.
fn is_parity(c: &Value, place: u64, row: u64) -> Option<bool> {
    let parity = md_parity(c.get_str("level")?) as u64;
    let disks = c.get_u64("raid_disks").filter(|n| *n > parity)?;
    let turn = row % disks;
    // The first one's place (a RAID6's second is the next).
    let first = match c.get_u64("layout")? {
        _ if parity == 0 => return None,
        _ if c.get_str("level") == Some("raid4") => disks - 1,
        0 | 2 => disks - 1 - turn,
        1 | 3 => turn,
        4 => 0,
        5 => disks - parity,
        _ => return None,
    };
    Some((0..parity).any(|n| place == (first + n) % disks))
}

/// PARTS of DEV, a member of an array with the content C, without the parity
/// in them: md writes that anew in a resync, whatever the array holds.
fn without_parity(dev: &dyn ByteSource, c: &Value, parts: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    let place = md::state(dev).and_then(|s| s.place());
    // (md's chunks are of a page at least.)
    let chunk = c.get_u64("chunk_size").filter(|n| *n >= 4096);
    let (Some(place), Some(chunk)) = (place, chunk) else {
        return parts;
    };
    let start = data_offset(c);
    if is_parity(c, place as u64, 0).is_none() || start >= dev.size() {
        return parts;
    }
    let mut out = Vec::new();
    for (from, len) in parts {
        let end = from.saturating_add(len).min(dev.size());
        let mut at = from;
        while at < end {
            let row = at.checked_sub(start).map(|n| n / chunk);
            let next = row.map_or(start, |n| start + (n + 1) * chunk).min(end);
            if row.and_then(|n| is_parity(c, place as u64, n)) != Some(true) {
                out.push((at, next - at));
            }
            at = next;
        }
    }
    out
}

/// Whether the command C has NODE among its words, or in a script, or
/// OpenBSD's or NetBSD's raw device of it.
fn names_node(c: &Cmd, node: &str) -> bool {
    // autorewritten
    if node.is_empty() {
        return false;
    }
    let raw = node.replacen("/dev/", "/dev/r", 1);
    // /dev/vdb1 doesn't name /dev/vdb, nor /dev/mapper/a-b /dev/mapper/a.
    let goes_on =
        |rest: &str| rest.starts_with(|x: char| x.is_alphanumeric() || "/._-".contains(x));
    let within = |text: &str, n: &str| {
        let mut all = text.match_indices(n);
        all.any(|(i, _)| !goes_on(&text[i + n.len()..]))
    };
    c.argv.iter().any(|w| within(w, node) || within(w, &raw))
}

/// How much of a place is looked at: a file system's superblock and its
/// first files.  Of a container more, for what is in it: LUKS2's header is
/// 16 MiB, and LVM's volumes start behind 1 MiB of its own (`volumes_in`
/// what is further in).
const HEAD: u64 = 8 << 20;
const CONTAINER_HEAD: u64 = 48 << 20;

#[cfg(test)]
thread_local! {
    /// Less than that, for a sample whose volumes are further in.
    pub(crate) static SHORT_HEAD: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// The nodes read so far (`found`, `no_file_system`), each time they were.
    static READ: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn container_head() -> u64 {
    #[cfg(test)]
    if let Some(len) = SHORT_HEAD.get() {
        return len;
    }
    CONTAINER_HEAD
}

/// What a place holds: its kind (blkid's TYPE), and the SHA-256 of how it
/// begins, None where it can't be read.
struct Found {
    kind: String,
    sha: Option<String>,
    content: Value,
    /// An md member's.
    array: Option<State>,
    /// Of a mirror's member: the SHA-256 of what the array holds, where it is
    /// read from this one.
    half: Option<String>,
}

impl Found {
    /// Whether it's one of the contents SHAS.
    fn is_of(&self, shas: &BTreeSet<String>) -> bool {
        self.sha.as_ref().is_some_and(|s| shas.contains(s))
    }
}

/// What is on NODE, with VOLUMES in it (`volumes_in`).  None: nothing that is
/// recognised, so nothing a stage could take from anybody, or swap, or no
/// such node (it's in what isn't open).
fn found(sys: &Sys, fam: Option<Family>, node: &str, volumes: &[(u64, u64)]) -> Option<Found> {
    // autorewritten
    let path = status::read_path(sys, fam, node);
    if !sys.exists(&path) {
        return None;
    }
    #[cfg(test)]
    READ.with_borrow_mut(|all| all.push(node.into()));
    // Linux keeps a cache for each device, and a partition's doesn't show
    // what was written through the container on it.
    let dev = match fam {
        None => FileSource::open_direct(&sys.p(&path)).ok(),
        Some(_) => sys.open_dev(&path),
    };
    let Some(dev) = dev else {
        return Some(Found {
            kind: "unreadable".into(),
            sha: None,
            content: Value::Null,
            array: None,
            half: None,
        });
    };
    let (kind, content, sha) = held_by(&dev, volumes)?;
    let member = kind == "linux_raid_member";
    let mirror = member && content.get_str("level") == Some("raid1");
    let half = mirror.then(|| half_of(&dev, &content)).flatten();
    let array = member.then(|| md::state(&dev)).flatten();
    Some(Found {
        kind,
        sha,
        content,
        array,
        half,
    })
}

/// The SHA-256 of what a mirror holds, as its member DEV has it, whose
/// superblock says CONTENT.
fn half_of(dev: &dyn ByteSource, content: &Value) -> Option<String> {
    // autorewritten
    let start = data_offset(content);
    let size = content.get_u64("component_size_bytes").filter(|n| *n > 0);
    let array = OffsetSource {
        inner: dev,
        start,
        len: size.unwrap_or(dev.size().saturating_sub(start)),
    };
    let (_, _, sha) = held_by(&array, &[])?;
    sha
}

/// What DEV holds, for `found`: the kind, what its probe says, and the SHA-256.
fn held_by(
    dev: &dyn ByteSource,
    volumes: &[(u64, u64)],
) -> Option<(String, Value, Option<String>)> {
    // autorewritten
    let softraid = || {
        let at = crate::other::softraid::META_OFFSET;
        dev.read_at(at, 8) == b"marcCRAM"
    };
    let (kind, content) = match crate::probe::probe_all(dev).into_iter().next() {
        Some(c) if c.kind == "swap" => return None,
        Some(c) => (c.kind.clone(), c.to_json()),
        None if softraid() => ("softraid".into(), Value::Null),
        None => return None,
    };
    let head = (0, HEAD);
    // Its own head, and those of VOLUMES that aren't all in that.
    let container = |from: u64| {
        let len = container_head();
        let end = from.saturating_add(len);
        let beyond = |(at, n): &(u64, u64)| *at < from || at.saturating_add(*n) > end;
        let mut parts = vec![(from, len)];
        parts.extend(volumes.iter().filter(|x| beyond(x)));
        parts
    };
    let parts = match kind.as_str() {
        // What is in the array: md writes to the superblock before it
        // whenever the array is started or stopped.
        "linux_raid_member" => without_parity(dev, &content, container(data_offset(&content))),
        "crypto_LUKS" | "LVM2_member" => container(0),
        // Their first use need not show in the head: only in an F2FS's
        // checkpoints, and in a FAT12's or FAT16's behind its reserved
        // sectors.
        "f2fs" => {
            let (from, len) = crate::probe::f2fs::checkpoints(dev).unwrap_or_default();
            vec![head, (from, len.min(CONTAINER_HEAD))]
        }
        "vfat" => {
            let n = |k: &str| content.get_u64(k).unwrap_or(0);
            let reserved = n("reserved_sectors") * n("bytes_per_sector");
            vec![head, (reserved, HEAD)]
        }
        _ => vec![head],
    };
    // (A RAID4's last member is all parity: what it is says enough.)
    let sha = if parts.is_empty() {
        Some(Sha256::new().hex())
    } else {
        sha_of(dev, &parts)
    };
    Some((kind, content, sha))
}

/// Where the data of the md member CONTENT starts.
fn data_offset(content: &Value) -> u64 {
    content.get_u64("data_offset_bytes").unwrap_or(0)
}

/// The SHA-256 of PARTS of DEV, each from a byte on so many, or of what there
/// is of them.  None: there is nothing, or some of it can't be read.
fn sha_of(dev: &dyn ByteSource, parts: &[(u64, u64)]) -> Option<String> {
    // autorewritten
    let mut sha = Sha256::new();
    for &(from, len) in parts {
        let end = from.saturating_add(len).min(dev.size());
        let mut at = from;
        while at < end {
            let n = (end - at).min(1 << 20);
            sha.update(&dev.read_exact_at(at, usize::try_from(n).ok()?)?);
            at += n;
        }
    }
    (!sha.is_empty()).then(|| sha.hex())
}

/// The stages that take what is there: partition all of it.
const TAKING: [Stage; 3] = [Stage::Partition, Stage::Assemble, Stage::Format];

/// `left`, and on Haiku, which sees a new table's partitions only after a
/// restart, that what is on a disk is older while that is as its partition
/// stage left it, which its restart mark tells (`status::recorded_heads`),
/// until format begins (two mkfs may write the same).
fn known(layout: &Layout, mapping: &Mapping, system: &System, built: &Built, sys: &Sys) -> Left {
    // autorewritten
    let mut out = left(mapping, system, sys);
    if sys.exists(&status::format_began_marker()) {
        return out;
    }
    let as_left = |src: &str, tgt: &str| {
        let was = status::recorded_heads(layout, src, tgt, sys)?;
        let record = sys.read(&target::table_record(tgt))?;
        let ss = layout.disk(src)?.sector_size;
        Some(target::partition_heads(&record, tgt, ss, sys)? == was)
    };
    let pairs = mapping.pairs.iter();
    let same = pairs.filter(|(src, tgt)| as_left(src, tgt) == Some(true));
    let disks: Vec<String> = same.map(|(src, _)| src.clone()).collect();
    if !disks.is_empty() {
        let there = looked_at(&TAKING, layout, mapping, system, built, sys).into_iter();
        let older = there.filter(|(p, _)| p.on(&disks));
        out.older.extend(older.filter_map(|(_, f)| f.sha));
    }
    out
}

/// Each place of the stages OF that holds something, and what.
fn looked_at(
    of: &[Stage],
    layout: &Layout,
    mapping: &Mapping,
    system: &System,
    built: &Built,
    sys: &Sys,
) -> Vec<(Place, Found)> {
    // autorewritten
    let fam = Family::of_layout(&layout.v);
    places(layout, mapping, system, built)
        .into_iter()
        .filter(|p| of.contains(&p.stage))
        .filter_map(|p| {
            let volumes = p.volumes.as_deref().unwrap_or_default();
            let f = found(sys, fam, &p.node, volumes)?;
            Some((p, f))
        })
        .collect()
}

/// Whether NODE is a disk or a partition of one: it's there whatever is open.
fn plain(system: &System, node: &str) -> bool {
    let mut disks = system.disks.iter();
    disks.any(|t| t.path() == node || t.parts.iter().any(|p| p.dev_path() == node))
}

/// The first file system there that is older than this session's partition
/// stage: format is due, whatever it looks like.
pub(crate) fn older(
    layout: &Layout,
    mapping: &Mapping,
    system: &System,
    built: &Built,
    sys: &Sys,
) -> Option<String> {
    // autorewritten
    let known = known(layout, mapping, system, built, sys);
    if known.older.is_empty() && known.held.is_empty() {
        return None;
    }
    let of = [Stage::Assemble, Stage::Format];
    let there = looked_at(&of, layout, mapping, system, built, sys);
    let (members, file_systems): (Vec<_>, Vec<_>) = there
        .into_iter()
        .partition(|(p, _)| p.stage == Stage::Assemble);
    let mut file_systems = file_systems.into_iter();
    if let Some((p, _)) = file_systems.find(|(_, f)| f.is_of(&known.older)) {
        return Some(p.node);
    }
    // The disks with an array's member that is as it was when it was made:
    // the next read of the array may show another half than this one.
    let held = members.into_iter().filter(|(_, f)| f.is_of(&known.held));
    let held: Vec<String> = held.flat_map(|(p, _)| p.disks).collect();
    if held.is_empty() {
        return None;
    }
    places(layout, mapping, system, built)
        .into_iter()
        .filter(|p| p.stage == Stage::Format && p.on(&held))
        .map(|p| p.node)
        .find(|node| !plain(system, node) && sys.exists(node))
}

fn older_text(node: &str) -> String {
    format!("what is on {node} is older than this session's partition stage")
}

/// The mount stage's, where NODE is `older`: mounted, it would count as made.
pub(crate) fn older_problem(node: &str) -> Problem {
    let text = format!("{}: format makes it anew", older_text(node));
    Problem::new(ProblemCode::Other, text)
}

/// The assemble or format stage of this session's that began and didn't end
/// (`status::unfinished_marker`).
pub(crate) fn unfinished(layout: &Layout, mapping: &Mapping, sys: &Sys) -> Option<Stage> {
    [Stage::Assemble, Stage::Format]
        .into_iter()
        .find(|s| status::unfinished_here(*s, layout, mapping, sys))
}

fn unfinished_text(s: Stage) -> String {
    format!(
        "this session's {} stage stopped or failed before its end",
        s.name()
    )
}

/// Whether something that assemble made is closed.
fn closed(built: &Built, sys: &Sys) -> bool {
    built.filesystems.iter().any(|f| !sys.exists(&f.0))
}

/// The mount stage's, while an assemble or format stage is `unfinished`, and
/// what to run instead: nothing else shows what that didn't come to, and
/// mounted, all of it would count as made.
pub(crate) fn unfinished_problem(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
) -> Option<(Problem, String)> {
    // autorewritten
    let s = unfinished(layout, mapping, sys)?;
    let again = WouldRun {
        remaking: vec![s],
        ..Default::default()
    };
    let refused = problems(layout, opts, system, sys, mapping, built, &again);
    let erase: Vec<String> = refused
        .iter()
        .filter_map(|p| Some(format!("--erase /dev/{}", p.str_field("target")?)))
        .collect();
    let mut way = format!("--only {}", s.name());
    if s == Stage::Format && closed(built, sys) {
        way = format!("--only open, then {way}");
    }
    let mut then = format!("run {way} again");
    if !erase.is_empty() {
        way = format!("--only partition with {}", erase.join(" "));
        then = format!("to start again, run {way}, which wipes it first");
    }
    let text = format!(
        "{}, and what it didn't come to may be missing; {then}",
        unfinished_text(s)
    );
    Some((Problem::new(ProblemCode::Other, text), way))
}

/// Why a run that would run WOULD may not, without --erase naming the disk:
/// it would make anew what load doesn't know (`Left`), as a restore may be
/// in it.  A problem per target.  (Asked again as each stage's turn comes.)
pub(crate) fn problems(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
    would: &WouldRun,
) -> Vec<Problem> {
    // autorewritten
    let takes = |s: &Stage| would.partition || would.remaking.contains(s);
    let taking: Vec<Stage> = TAKING.into_iter().filter(takes).collect();
    // (Not root, the disks can't be read and the plan is refused for that.)
    if !sys.privileged || taking.is_empty() {
        return Vec::new();
    }
    let targets: Vec<_> = mapping
        .pairs
        .iter()
        .filter_map(|(src, tgt)| Some((src, layout.disk(src)?, system.disk(tgt)?)))
        .filter(|(_, _, t)| !t.blank() && !target::is_erased(opts, t, sys))
        .filter(|(_, _, t)| !refused_already(mapping, &t.b.name))
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }
    let known = known(layout, mapping, system, built, sys);
    let mut there = looked_at(&taking, layout, mapping, system, built, sys);
    // What another disk has in a node of that name isn't the target's (the
    // plan is refused for the node: target::bystander_problems).
    let disks: Vec<&str> = mapping.pairs.iter().map(|(_, t)| t.as_str()).collect();
    let others = target::elsewhere(opts, system, sys, &disks, &built.made);
    there.retain(|(p, _)| others.iter().all(|e| e.node != p.node));
    let stopped = unfinished(layout, mapping, sys);
    let whole = whole_arrays(layout, mapping, built, sys, &known, &there);
    // An array made again as it was holds what it held.
    let again = |p: &Place| {
        !would.partition
            && p.stage == Stage::Assemble
            && whole.contains(&p.dev)
            && !p.disks.iter().any(|d| built.empties(p.stage, d))
    };
    // Where assemble makes only such ones first, whether format is due shows
    // once they are there: it asks then.
    let arrays_first = takes(&Stage::Assemble) && {
        let mut all = places(layout, mapping, system, built);
        all.retain(|p| p.stage == Stage::Assemble);
        !all.is_empty() && all.iter().all(again)
    };
    there.retain(|(p, f)| {
        let asked_later = arrays_first && p.stage == Stage::Format;
        !known.knows(f) && !again(p) && !asked_later
    });
    // Both read the disks, for an answer that is the same for each target:
    // once, and only where a refusal needs it.
    let (was_older, was_without) = (OnceCell::new(), OnceCell::new());
    let older = || was_older.get_or_init(|| older(layout, mapping, system, built, sys));
    let without = || was_without.get_or_init(|| no_file_system(layout, built, sys));
    let mut out = Vec::new();
    for (src, d, t) in targets {
        let on = std::slice::from_ref(src);
        let Some((p, f)) = there.iter().find(|(p, _)| p.on(on)) else {
            continue;
        };
        let (path, what) = (t.path(), format!("{} ({})", p.node, f.kind));
        if would.partition {
            let text = format!(
                "{src} -> {path}: as far as load can tell, a restore may be in {what}; give --erase {path} to wipe it"
            );
            let ours = t.is_ours(d, &target::layout_uuids(layout));
            let problem = Problem::new(ProblemCode::EraseRequired, text)
                .with("disk", src)
                .with("target", &t.b.name)
                .with("ours", ours)
                .with("same_identity", target::same_identity(d, &t.b));
            out.push(problem);
            continue;
        }
        let stage = p.stage.name();
        let open = match p.stage {
            // (It ended, and no format stage has begun.)
            Stage::Assemble if known.due && known.made.is_empty() => {
                "--only open, then --only format"
            }
            Stage::Format if !closed(built, sys) => "--only mount",
            _ => "--only open, then --only mount",
        };
        let go_on = match stuck(p.stage, stopped, older, without) {
            // Format asks itself, once what assemble made is open.
            Some(why) if p.stage == Stage::Assemble && stopped != Some(Stage::Assemble) => {
                format!(
                    "{why}; to go on, run --only open, then --only format and the stages after it"
                )
            }
            Some(why) => format!("{why}, so there is no going on with it"),
            None => format!("to go on with it, run {open} and the stages after it"),
        };
        let text = format!(
            "{src} -> {path}: {stage} would make {what} anew, and as far as load can tell a restore may be in it; {go_on}; to start again, run --only partition with --erase {path}, which wipes it first"
        );
        let problem = Problem::new(ProblemCode::RemakeAfterRestore, text)
            .with("disk", src)
            .with("target", &t.b.name)
            .with("stage", stage);
        out.push(problem);
    }
    out
}

/// Whether the plan refuses target TGT anyway: it isn't refused twice.
fn refused_already(mapping: &Mapping, tgt: &str) -> bool {
    let codes = [
        ProblemCode::NotBlank,
        ProblemCode::Held,
        ProblemCode::InUse,
        ProblemCode::UseUnknown,
    ];
    let mut all = mapping.problems.iter();
    all.any(|p| codes.contains(&p.code) && p.str_field("target") == Some(tgt))
}

/// Why mount wouldn't take what is there either, which stage AT would make
/// anew.  STOPPED: the `unfinished` stage.  OLDER and WITHOUT: what `older`
/// and `no_file_system` say, each asked only if nothing before it answers.
fn stuck<'a>(
    at: Stage,
    stopped: Option<Stage>,
    older: impl FnOnce() -> &'a Option<String>,
    without: impl FnOnce() -> &'a Option<String>,
) -> Option<String> {
    // autorewritten
    if let Some(s) = stopped {
        return Some(unfinished_text(s));
    }
    if let Some(node) = older() {
        return Some(older_text(node));
    }
    if at != Stage::Format {
        return None;
    }
    // Where assemble made what a file system was in anew (with --erase),
    // beside one that is there still.
    let node = without().as_ref()?;
    Some(format!("there is no file system on {node}"))
}

/// The first node there that format makes a file system on and that has none.
fn no_file_system(layout: &Layout, built: &Built, sys: &Sys) -> Option<String> {
    let fam = Family::of_layout(&layout.v);
    let has_none = |node: &&String| {
        #[cfg(test)]
        READ.with_borrow_mut(|all| all.push((*node).clone()));
        status::kind_at(sys, fam, node).is_none()
    };
    let mut nodes = built.filesystems.iter().map(|f| &f.0);
    nodes.find(|n| sys.exists(n) && has_none(n)).cloned()
}

/// The members (the source's names) of the dump's arrays that hold what they
/// hold now when they are made again: each member the dump has is there, and
/// they agree (`State::agree`).  Made again, md takes them all for the same:
/// where one dropped out, or was put in since, it would read from that one
/// too.  They agree as well after an assemble stage did so (`HELD`, or it
/// was killed): then only those are that were as that stage began.
/// With parity to compute they don't agree: a resync is due, or a member is
/// being rebuilt.  Once that is done, one made again is resynced from its data,
/// which stays; but in a RAID6 with one place empty mdadm rebuilds a member
/// from the others, over what it holds, so that is none of these.
fn whole_arrays(
    layout: &Layout,
    mapping: &Mapping,
    built: &Built,
    sys: &Sys,
    known: &Left,
    there: &[(Place, Found)],
) -> BTreeSet<String> {
    // autorewritten
    let mut whole = BTreeSet::new();
    let began = status::assemble_began(layout, mapping, sys);
    let was_whole = |dev: &str| {
        let began = began.as_ref();
        began.is_none_or(|b| b.whole.iter().any(|x| x == dev))
    };
    // The state of the dump's member M, which DEV was: None if that isn't
    // there, or isn't as it was.
    let state = |dev: &str, m: &Value| {
        let (_, f) = there.iter().find(|(p, _)| p.dev == dev)?;
        let state = f.array.as_ref()?;
        let as_it_was = was_whole(dev) && !f.is_of(&known.held);
        (as_it_was && same_member(layout, dev, m, f, state)).then_some(state)
    };
    for array in layout.arr(&["storage", "md_arrays"]) {
        let members = array.arr_at(&["md", "members"]).iter();
        let members: Vec<(&str, &Value)> = members
            .filter_map(|m| Some((m.get_str("device")?, m)))
            .filter(|(dev, _)| !built.md_left_out.iter().any(|x| x == dev))
            .collect();
        let level = array.str_at(&["md", "level"]);
        let places = members.iter().filter_map(|(_, m)| m.get_str("slot"));
        let places = places.filter(|slot| slot.parse::<u64>().is_ok()).count() as u64;
        let disks = array.at(&["md", "raid_disks"]).and_then(Value::as_u64);
        if level == Some("raid6") && disks == Some(places + 1) {
            continue;
        }
        // (None as soon as one isn't there.)
        let states: Option<Vec<&State>> = members.iter().map(|(dev, m)| state(dev, m)).collect();
        if states.is_some_and(|all| State::agree(&all)) {
            whole.extend(members.iter().map(|(dev, _)| (*dev).to_string()));
        }
    }
    whole
}

/// Whether F, whose superblock says STATE, is the member of the dump's array
/// that DEV was, M there.
fn same_member(layout: &Layout, dev: &str, m: &Value, f: &Found, state: &State) -> bool {
    // autorewritten
    let Some(was) = layout.content(dev) else {
        return false;
    };
    // (What the dump lacks is no difference.)
    let same = |k: &&str| was.get(k).is_none_or(|x| f.content.get(k) == Some(x));
    let level = was.get_str("level").unwrap_or_default();
    let how = |c: &Value| md_layout_name(level, c.get_u64("layout")?);
    // (None: a hot spare, or a journal.)
    let place = m.get_str("slot").and_then(|x| x.parse::<usize>().ok());
    // Each member of a mirror holds it all, whichever it is.
    let stripes = || {
        ["raid_disks", "chunk_size"].iter().all(same)
            && how(was) == how(&f.content)
            && place == state.place()
    };
    was.get_str("uuid") == f.content.get_str("uuid")
        && data_offset(was) == data_offset(&f.content)
        && same(&"level")
        && place.is_some() == state.place().is_some()
        && (level == "raid1" || stripes())
}

/// What was there as a partition, assemble or format stage began, for the
/// `LEFT` marks at its end.
pub(crate) struct Before {
    known: Left,
    there: Vec<(Place, Found)>,
    /// Of what was there, what load didn't know: --erase lets the stage make
    /// it anew all the same, but until it has, it isn't load's.  (None:
    /// something that can't be read.)
    unknown: BTreeSet<Option<String>>,
    /// Some of that was where assemble or format makes something.
    over_unknown: bool,
    /// `whole_arrays`.
    pub(crate) agreed: BTreeSet<String>,
    /// Those, and the members of the arrays that were open.
    whole: BTreeSet<String>,
}

impl Before {
    pub(crate) fn look(
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        built: &Built,
        sys: &Sys,
    ) -> Self {
        let known = known(layout, mapping, system, built, sys);
        Self::with(known, layout, mapping, system, built, sys)
    }

    /// The same once what an earlier attempt of assemble left has come down
    /// (exec.rs, `undo_assemble`): what that changed of load's own is its own
    /// still.
    pub(crate) fn undone(
        self,
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        built: &Built,
        sys: &Sys,
    ) -> Self {
        // autorewritten
        let was_own = |p: &Place| {
            let mut all = self.there.iter();
            all.any(|(q, f)| q.node == p.node && self.known.knows(f))
        };
        let now = looked_at(&[Stage::Assemble], layout, mapping, system, built, sys);
        let own = now.into_iter().filter(|(p, _)| was_own(p));
        let mut known = self.known.clone();
        known.begun.extend(own.filter_map(|(_, f)| f.sha));
        Self::with(known, layout, mapping, system, built, sys)
    }

    fn with(
        known: Left,
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        built: &Built,
        sys: &Sys,
    ) -> Self {
        // autorewritten
        let there = looked_at(&TAKING, layout, mapping, system, built, sys);
        let agreed = whole_arrays(layout, mapping, built, sys, &known, &there);
        let mut whole = agreed.clone();
        for array in layout.arr(&["storage", "md_arrays"]) {
            let name = array.get_str("name").unwrap_or_default();
            let mut made = built.made.iter();
            if made.any(|(src, node)| src == name && sys.exists(node)) {
                let members = array.at(&["md", "members"]).and_then(Value::as_array);
                let members = members.into_iter().flatten();
                whole.extend(members.filter_map(|m| Some(m.get_str("device")?.into())));
            }
        }
        let mut unknown = BTreeSet::new();
        let mut over_unknown = false;
        for (p, f) in there.iter().filter(|(_, f)| !known.knows(f)) {
            unknown.insert(f.sha.clone());
            over_unknown |= p.stage != Stage::Partition;
        }
        Self {
            known,
            there,
            unknown,
            over_unknown,
            agreed,
            whole,
        }
    }

    /// Whether the stage that began then has changed nothing: what was there
    /// still is, as it was, and nothing else.
    pub(crate) fn still(
        &self,
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        built: &Built,
        sys: &Sys,
    ) -> bool {
        // autorewritten
        let now = looked_at(&TAKING, layout, mapping, system, built, sys);
        // (What can't be read may have changed.)
        let all_in = |some: &[(Place, Found)], all: &[(Place, Found)]| {
            some.iter().all(|(p, f)| {
                let mut all = all.iter();
                f.sha.is_some() && all.any(|(q, g)| p.node == q.node && f.sha == g.sha)
            })
        };
        all_in(&self.there, &now) && all_in(&now, &self.there)
    }

    /// The marks' lines as stage S begins: partition has the leave to wipe
    /// all that is there.
    pub(crate) fn begins(&self, s: Stage) -> String {
        if s == Stage::Partition {
            return self.wiped().text();
        }
        let mut left = self.known.clone();
        left.begun.clear();
        left.text()
    }

    fn wiped(&self) -> Left {
        let there = self.there.iter();
        Left {
            due: true,
            older: there.filter_map(|(_, f)| f.sha.clone()).collect(),
            ..Left::default()
        }
    }

    /// The marks' lines after stage S, at its end (ENDED) or where it stopped
    /// or failed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn after(
        &self,
        s: Stage,
        ended: bool,
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        built: &Built,
        sys: &Sys,
    ) -> String {
        // autorewritten
        let mut left = match s {
            Stage::Partition => self.wiped(),
            Stage::Format if ended => Left::default(),
            _ => self.known.clone(),
        };
        if ended || s == Stage::Format {
            left.begun.clear();
        }
        for (p, f) in looked_at(&TAKING, layout, mapping, system, built, sys) {
            // (What an earlier place has added counts: two may hold the same.)
            let new = !left.knows(&f) && !self.unknown.contains(&f.sha);
            let Some(sha) = f.sha else { continue };
            match (s, p.stage) {
                (Stage::Partition, _) => _ = left.older.insert(sha),
                // An array holds what it held, and so may a volume.  That is
                // older where all assemble began over was load's own, else
                // somebody may have had it open before.
                (Stage::Assemble, Stage::Format) if new && !self.over_unknown => {
                    left.older.insert(sha);
                }
                (Stage::Assemble, Stage::Assemble) => {
                    if f.array.is_some() && !self.whole.contains(&p.dev) {
                        left.held.insert(sha.clone());
                        // (As above, whichever half is read.)
                        if !self.over_unknown {
                            left.older.extend(f.half);
                        }
                    }
                    // Run again, assemble makes anew what it had made when it
                    // stopped, where what is put into that since shows.
                    if new && !ended && p.volumes.is_some() {
                        left.begun.insert(sha);
                    }
                }
                // What format ended with is made, whoever made it.
                (Stage::Format, Stage::Format) if new || ended => _ = left.made.insert(sha),
                // An XFS's log too, in a partition of its own.
                (Stage::Format, Stage::Partition) if new => _ = left.made.insert(sha),
                _ => {}
            }
        }
        left.text()
    }
}

/// Tests only: what is on the targets is as they were when this session's
/// partition stage ended.
#[cfg(test)]
pub(crate) fn all_older(layout: &Layout, opts: &Options, sys: &Sys) {
    // autorewritten
    let p = super::plan::check(layout, opts, sys);
    let (m, system) = (&p.mapping, &p.system);
    let was = Before::look(layout, m, system, &p.built, sys);
    let marks = was.begins(Stage::Partition);
    for (path, text) in status::disk_marks(LEFT, &marks, m, system, sys) {
        let path = sys.p(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// The targets (source, target, its path) that this session's load made
/// something on and copied nothing onto.
fn not_copied<'a>(
    mapping: &'a Mapping,
    system: &System,
    sys: &Sys,
) -> Vec<(&'a String, &'a String, String)> {
    // autorewritten
    let mut out = Vec::new();
    for (src, tgt) in &mapping.pairs {
        let Some(t) = system.disk(tgt) else { continue };
        let made = disk_says(LEFT, t, system, sys).is_some();
        if made && status::copied_onto(tgt, system, sys).is_none() {
            out.push((src, tgt, t.path()));
        }
    }
    out
}

/// Whether files are in the tree, mounted now, that no copy of this session's
/// load brought, on a disk it made anew.
pub(crate) fn by_hand(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
) -> bool {
    // autorewritten
    if not_copied(mapping, system, sys).is_empty() {
        return false;
    }
    let now = target::prepare(layout, opts, sys).system;
    a_file(&now, sys, &opts.target, built).is_some()
}

/// The marks once stage S, from mount on, has ended well, of the targets that
/// this session's load made something on; FOUND: it began over files
/// `by_hand`.
pub(crate) fn settled(
    s: Stage,
    found: bool,
    mapping: &Mapping,
    system: &System,
    sys: &Sys,
) -> Vec<(String, String)> {
    // autorewritten
    let was = left(mapping, system, sys);
    let by_hand = (found || was.by_hand) && !not_copied(mapping, system, sys).is_empty();
    let now = Left {
        by_hand,
        booted: by_hand && (s == Stage::Boot || was.booted),
        ..Left::default()
    };
    // (A mark for each of these targets, in their order.)
    let targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    let marks = status::disk_marks(LEFT, &now.text(), mapping, system, sys);
    let marks = marks.into_iter().zip(targets);
    marks
        .filter(|(_, t)| disk_says(LEFT, t, system, sys).is_some())
        .map(|(mark, _)| mark)
        .collect()
}

/// Why this run's copy may not begin: files are there that no copy of this
/// session's load brought, on a disk it made anew, and a copy deletes
/// nothing.  A problem for each such target; SYSTEM as it is now.
pub(crate) fn copy_problems(
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
) -> Vec<Problem> {
    // autorewritten
    let targets = not_copied(mapping, system, sys);
    if opts.repo.is_none() || targets.is_empty() {
        return Vec::new();
    }
    let was = left(mapping, system, sys);
    let (what, then) = if let Some(file) = a_file(system, sys, &opts.target, built) {
        (
            format!("{file} is there, and this session's load didn't copy it"),
            "go on with --only boot, then --only close",
        )
    } else if was.by_hand {
        (
            "this session's load didn't copy the files that are there".into(),
            if was.booted {
                "nothing is left to do"
            } else {
                "go on with --only open, --only mount, --only boot, then --only close"
            },
        )
    } else {
        return Vec::new();
    };
    targets
        .into_iter()
        .map(|(src, tgt, path)| {
            let text = format!(
                "{src} -> {path}: {what}; a copy deletes nothing, so files of two backups might be there; if the backup was copied by hand, {then}; to start again, run --only partition with --erase {path}, which wipes it first"
            );
            Problem::new(ProblemCode::OtherSnapshot, text)
                .with("disk", src)
                .with("target", tgt)
                .with("snapshot", Value::Null)
                .with("given", opts.snapshot.as_str())
        })
        .collect()
}

/// A file in the file systems format made that are mounted under TARGET.
/// Not one at the top of one whose name starts with a dot, as mkfs and mount
/// leave some (.nilfs, .sujournal).
fn a_file(system: &System, sys: &Sys, target: &str, built: &Built) -> Option<String> {
    // autorewritten
    let real = |node: &str| {
        let p = sys.p(node);
        std::fs::canonicalize(&p).unwrap_or(p)
    };
    let made: Vec<PathBuf> = built.filesystems.iter().map(|x| real(&x.0)).collect();
    let mounts: Vec<PathBuf> = system.mounts.iter().map(|m| sys.p(&m.target)).collect();
    let under_target = |dir: &str| {
        let below = dir.strip_prefix(target);
        below.is_some_and(|x| x.is_empty() || x.starts_with('/'))
    };
    let mut under = system.mounts.iter().filter(|m| {
        under_target(&m.target)
            && !target::hidden_in(&system.mounts, m)
            && (built.datasets.contains(&m.source) || made.contains(&real(&m.source)))
    });
    let file = under.find_map(|m| first_file(&sys.p(&m.target), &mounts, true))?;
    let shown = file.strip_prefix(sys.root()).unwrap_or(&file);
    Some(format!("/{}", shown.display()))
}

/// The first file (with something in it) or symlink in DIR or below, not in
/// MOUNTS; TOP: DIR is the top of a file system.
fn first_file(dir: &Path, mounts: &[PathBuf], top: bool) -> Option<PathBuf> {
    // autorewritten
    let mut below = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.filter_map(Result::ok) {
        let Ok(kind) = e.file_type() else { continue };
        if top && e.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = e.path();
        let holds_something = || e.metadata().is_ok_and(|m| m.len() > 0);
        if kind.is_symlink() || kind.is_file() && holds_something() {
            return Some(path);
        }
        if kind.is_dir() && !mounts.contains(&path) {
            below.push(path);
        }
    }
    below.iter().find_map(|d| first_file(d, mounts, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// What a file system whose label is NAME holds.
    fn fs(name: &str) -> Vec<u8> {
        let mut img = crate::probe::ext::sample::image(0, 0, 0, name);
        img.truncate(8 << 10);
        img
    }

    /// Where the data starts on `member`.
    const DATA: usize = 16 << 10;

    /// The only member of a mirror that holds `fs` NAME.  (What is behind
    /// that on it isn't the array's.)
    fn member(name: &str) -> Vec<u8> {
        use crate::probe::md::sample;
        let mut img = sample::v1(DATA, 4096, "deb13:0", 1, 0, 0);
        sample::v1_of(&mut img, 4096, 17, &[0]);
        let inside = fs(name);
        for (at, len) in [(80, inside.len()), (128, DATA)] {
            img[4096 + at..][..8].copy_from_slice(&(len as u64 / 512).to_le_bytes());
        }
        [img, inside, vec![7; 512]].concat()
    }

    /// The SHA-256 a mark has for `fs` NAME, or ("md:NAME") for `member` NAME.
    fn sha(name: &str) -> String {
        let bytes = match name.strip_prefix("md:") {
            Some(name) => member(name).split_off(DATA),
            None => fs(name),
        };
        crate::bytes::sha256_hex(&bytes)
    }

    /// TEXT's lines, sorted, a name for each SHA-256 (`sha`).
    fn named(text: &str) -> Vec<String> {
        // autorewritten
        let mut text = text.to_string();
        for name in ["a", "b", "c"] {
            for name in [name.to_string(), format!("md:{name}")] {
                text = text.replace(&sha(&name), &name);
            }
        }
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        lines.sort();
        lines
    }

    const FORMAT: &[Stage] = &[Stage::Format];
    const ASSEMBLE: &[Stage] = &[Stage::Assemble];
    const TARGET: &str = "/mnt/bko-target";

    /// A run onto vdb, which has its partitions: /boot is on vdb1, / in the
    /// array md127, which assemble makes on vdb3.  What vdb2 and the disk
    /// itself hold is the partition stage's alone.
    struct Run {
        t: Tree,
        s: Sys,
        lay: Layout,
        m: Mapping,
        sy: System,
        b: Built,
    }

    impl Run {
        fn new(name: &str) -> Self {
            // autorewritten
            let content = crate::probe::probe_all(&crate::bytes::MemSource(member("a")));
            let mut v = crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap();
            crate::load::layout::for_each_device_mut(&mut v, |d| {
                if d.get_str("name") == Some("vda3") {
                    d.put("content", content[0].to_json());
                }
            });
            let array =
                r#"[{"name": "md0", "md": {"members": [{"device": "vda3", "slot": "0"}]}}]"#;
            let array = crate::json::parse(array).unwrap();
            v.at_mut(&["storage"]).unwrap().put("md_arrays", array);
            let step = |argv: &[&str]| Cmd {
                on: vec!["vda".into()],
                ..Cmd::new(argv)
            };
            let lay = Layout::from_json(v).unwrap();
            let m = Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            };
            let t = Tree::new(name);
            t.file("/dev/vdb", vec![0; 512]);
            Self {
                s: Sys::new(t.root(), Box::new(FakeRunner::default()), true),
                t,
                sy: System {
                    disks: vec![disk("vdb", &["vdb1", "vdb2", "vdb3"])],
                    mounts: Vec::new(),
                    pools: Vec::new(),
                    pvs: Vec::new(),
                    devs: Vec::new(),
                    swaps: Vec::new(),
                },
                b: Built {
                    stages: vec![
                        (
                            Stage::Assemble,
                            vec![step(&["mdadm", "--create", "/dev/md127", "/dev/vdb3"])],
                        ),
                        (
                            Stage::Format,
                            vec![
                                step(&["mke2fs", "/dev/vdb1"]),
                                step(&["mke2fs", "/dev/md127"]),
                            ],
                        ),
                    ],
                    filesystems: ["/dev/vdb1", "/dev/md127"]
                        .map(|node| (node.into(), "ext2".into(), None))
                        .into(),
                    made: Vec::new(),
                    datasets: Vec::new(),
                    md_left_out: Vec::new(),
                    ..crate::load::commands::build(&lay, &opts(&[]), &m)
                },
                lay,
                m,
            }
        }

        /// NODE holds `fs` or `member` NAME, or ("") isn't there.
        fn put(&self, node: &str, name: &str) {
            match name.strip_prefix("md:") {
                _ if name.is_empty() => _ = std::fs::remove_file(self.t.p(node)),
                Some(name) => _ = self.t.file(node, member(name)),
                None => _ = self.t.file(node, fs(name)),
            }
        }

        /// So vdb1, vdb2, vdb3 and md127.
        fn there(&self, names: [&str; 4]) {
            let nodes = ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3", "/dev/md127"];
            for (node, name) in nodes.into_iter().zip(names) {
                self.put(node, name);
            }
        }

        /// vdb's mark says SAYS.
        fn mark(&self, says: &str) {
            for (path, text) in status::disk_marks(LEFT, says, &self.m, &self.sy, &self.s) {
                self.t.file(&path, text);
            }
        }

        /// So these lines, each content by its name (`sha`).
        fn marked(&self, lines: &[&str]) {
            let line = |l: &&str| match l.split_once(' ') {
                Some((kind, name)) => format!("{kind} {}\n", sha(name)),
                None => format!("{l}\n"),
            };
            self.mark(&lines.iter().map(line).collect::<String>());
        }

        /// Stage S began and didn't end.
        fn unfinished(&self, s: Stage) {
            let text = status::restore_mark_text(&self.lay, &self.m);
            self.t.file(&status::unfinished_marker(s), text);
        }

        /// The dump, where KEY of what vda3 held is IS, or isn't there.
        fn dump_with(&self, key: &str, is: Option<&Value>) -> Layout {
            // autorewritten
            let mut v = self.lay.v.clone();
            crate::load::layout::for_each_device_mut(&mut v, |d| {
                let of_vda3 = d.get_str("name") == Some("vda3");
                if let Some(Value::Obj(c)) = d.get_mut("content").filter(|_| of_vda3) {
                    c.retain(|(k, _)| k != key);
                    c.extend(is.map(|is| (key.to_string(), is.clone())));
                }
            });
            Layout::from_json(v).unwrap()
        }

        fn before(&self) -> Before {
            Before::look(&self.lay, &self.m, &self.sy, &self.b, &self.s)
        }

        fn after(&self, was: &Before, s: Stage, ended: bool) -> Vec<String> {
            named(&was.after(s, ended, &self.lay, &self.m, &self.sy, &self.b, &self.s))
        }

        fn older(&self) -> Option<String> {
            older(&self.lay, &self.m, &self.sy, &self.b, &self.s)
        }

        /// `problems`, with ARGS, of a run that makes REMAKING anew (none: one
        /// whose partition stage runs).
        fn refused(&self, remaking: &[Stage], args: &[&str]) -> Vec<Problem> {
            let would = WouldRun {
                partition: remaking.is_empty(),
                remaking: remaking.to_vec(),
                ..WouldRun::default()
            };
            let o = opts(args);
            problems(&self.lay, &o, &self.sy, &self.s, &self.m, &self.b, &would)
        }

        /// Stage S is refused for WHAT, and the refusal says `GO_ON`: the marks
        /// say MARKS, a stage is UNFINISHED, and that is THERE on vdb1, vdb3
        /// and md127 ("0": nothing is on it).
        fn goes_on(
            &self,
            s: Stage,
            what: &str,
            marks: &[&str],
            unfinished: Option<Stage>,
            there: [&str; 3],
            go_on: &str,
        ) {
            // autorewritten
            self.marked(marks);
            let [boot, member, root] = there;
            self.there([boot, "", member, root.trim_matches('0')]);
            if root == "0" {
                self.t.file("/dev/md127", [0; 4096]);
            }
            for s in [Stage::Assemble, Stage::Format] {
                let _ = std::fs::remove_file(self.t.p(&status::unfinished_marker(s)));
            }
            if let Some(s) = unfinished {
                self.unfinished(s);
            }
            let stage = s.name();
            let want = format!(
                r#"{{"code":"remake_after_restore","text":"vda -> /dev/vdb: {stage} would make {what} anew, and as far as load can tell a restore may be in it; {go_on}; to start again, run --only partition with --erase /dev/vdb, which wipes it first","disk":"vda","target":"vdb","stage":"{stage}"}}"#
            );
            let all = self.refused(&[s], &[]);
            let all: Vec<String> = all.iter().map(|p| p.to_json().compact()).collect();
            assert_eq!(all, [want], "{marks:?} {there:?}");
        }
    }

    fn disk(name: &str, parts: &[&str]) -> target::TargetDisk {
        // autorewritten
        let dev = |name: &str| crate::blockdev::BlockDev {
            name: name.into(),
            size_bytes: 1 << 34,
            ..Default::default()
        };
        target::TargetDisk {
            b: dev(name),
            parts: parts.iter().map(|p| dev(p)).collect(),
            table: None,
            signatures: Vec::new(),
            uuids: Vec::new(),
            in_use: Vec::new(),
            hard_use: Vec::new(),
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: Vec::new(),
        }
    }

    fn opts(args: &[&str]) -> Options {
        let all = [&["l.json", "--map", "vda=vdb"], args].concat();
        let all: Vec<String> = all.into_iter().map(String::from).collect();
        match crate::load::parse_args(&all).unwrap() {
            crate::load::Parsed::Run(o) => o,
            crate::load::Parsed::Help => unreachable!(),
        }
    }

    /// Blank space and swap are nothing; OpenBSD's softraid metadata, which
    /// no probe knows, is something.
    #[test]
    fn what_is_on_a_node() {
        // autorewritten
        let t = Tree::new("load-anew-found");
        let mut chunk = vec![0u8; 64 << 10];
        let at = usize::try_from(crate::other::softraid::META_OFFSET).unwrap();
        chunk[at..at + 8].copy_from_slice(b"marcCRAM");
        t.file("/dev/rsd1a", chunk)
            .file("/dev/vdb1", vec![0u8; 64 << 10])
            .file("/dev/vdb2", crate::probe::misc::sample::swap(16, ""));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let kind = |fam, node| found(&s, fam, node, &[]).map(|f| f.kind);
        let softraid = kind(Some(Family::OpenBsd), "/dev/sd1a");
        assert_eq!(softraid.as_deref(), Some("softraid"));
        for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
            assert_eq!(kind(None, node), None, "{node}");
        }
    }

    /// Where a group's volumes are in what it is on: in a container, in the
    /// array that is on and on that one's members, and in an array of stripes.
    #[test]
    fn where_the_volumes_are_in_a_container() {
        // autorewritten
        // In MiB, and so many.
        let at = |guest: &str, dev: &str| {
            let file = format!(
                "{}/tests/corpus/{guest}/src.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let v = crate::json::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
            mib(&Layout::from_json(v).unwrap(), dev).unwrap()
        };
        let stack = |dev| at("debian13-stack", dev);
        let volumes = [
            (1, 8),
            (7168, 1),
            (7169, 8),
            (9216, 1),
            (9217, 8),
            (10240, 1),
        ];
        let from = |start: u64| volumes.map(|(x, len)| (start + x, len));
        assert_eq!(stack("dm-0"), volumes);
        assert_eq!(stack("md1"), [&[(16, 8)], &from(16)[..]].concat());
        // (The container, and then the array, show first.)
        assert_eq!(stack("vda3"), [&[(25, 8), (9, 8)], &from(25)[..]].concat());
        assert_eq!(stack("vdb3"), stack("vda3"));
        assert_eq!(
            at("rocky10-raid5", "md127"),
            [(1, 8), (28652, 1), (28653, 8), (30696, 1)]
        );
    }

    /// `volumes_in` DEV, in MiB.
    fn mib(lay: &Layout, dev: &str) -> Option<Vec<(u64, u64)>> {
        let all = volumes_in(lay, dev)?.into_iter();
        Some(all.map(|(at, len)| (at >> 20, len >> 20)).collect())
    }

    /// What is in a container or an array in another, or in one in a volume,
    /// starts further in than the outer one's own head goes; and nothing
    /// tells where a volume is whose group is in another's volume.
    #[test]
    fn where_things_are_in_a_container_in_another() {
        // autorewritten
        use crate::load::layout::sample;
        let at = |l: &str| {
            let v = crate::json::parse(l).unwrap();
            mib(&Layout::from_json(v).unwrap(), "vda3")
        };
        // Device X (the first of that name) holds CONTENT, and one more is there.
        let holds = |l: &str, x: &str, content: &str| {
            let name = format!(r#"{{"name": "{x}", "#);
            l.replacen(&name, &format!(r#"{name}"content": {{{content}}}, "#), 1)
        };
        let with = |l: &str, list: &str, x: &str| {
            let list = format!(r#""{list}": ["#);
            let l = l.replacen(&list, &format!("{list}{{{x}}}, "), 1);
            l.replacen("}, ]", "}]", 1)
        };
        let luks = r#""type": "crypto_LUKS", "segments": {"0": {"offset": "16777216"}}"#;
        let mirror =
            r#""type": "linux_raid_member", "level": "raid1", "data_offset_bytes": 135266304"#;

        let l = holds(&sample::luks_keyfile(), "vda3", luks);
        assert_eq!(at(&l).unwrap(), [(16, 8)]);
        let array = r#""name": "md0", "md": {"members": [{"device": "dm-1"}]}, "x": 0"#;
        let l = with(&holds(&l, "dm-1", mirror), "md_arrays", array);
        assert_eq!(at(&l).unwrap(), [(16, 8), (145, 8)]);

        let l = sample::fittable_lvm(false);
        let ends = |head| [(1, head), (13008, 1), (13009, head), (13520, 1)];
        assert_eq!(at(&l).unwrap(), ends(8));
        // (A group on what the dump can't name may be in any partition that
        // it doesn't know.)
        let on = r#"["ALLOCATABLE"], "device": "vda3""#;
        let nowhere = l.replacen(on, r#"["ALLOCATABLE"]"#, 1);
        assert_eq!(at(&nowhere), Some(Vec::new()));
        let nowhere = Layout::from_json(crate::json::parse(&nowhere).unwrap()).unwrap();
        assert_eq!(mib(&nowhere, "").unwrap(), ends(8));
        let crypt = r#""name": "dm-9", "slaves": ["dm-0"]"#;
        let l = with(&holds(&l, "dm-0", luks), "dm_devices", crypt);
        assert_eq!(at(&l).unwrap(), ends(24));
        // (One half of a mirrored volume under it.)
        let half = r#""name": "dm-8", "slaves": ["vda3"]"#;
        let on_half = |l: &str| l.replacen(r#""slaves": ["vda3"]"#, r#""slaves": ["dm-8"]"#, 2);
        assert_eq!(
            at(&with(&on_half(&l), "dm_devices", half)).unwrap(),
            ends(24)
        );
        let l = holds(&l, "dm-9", r#""type": "LVM2_member""#);
        let inner = r#""name": "dm-10", "slaves": ["dm-9"]"#;
        assert_eq!(at(&with(&l, "dm_devices", inner)), None);
    }

    /// ubuntu26-raid's layout, once CHANGE has changed what the members of
    /// its array hold, vda2 to vdd2.
    fn array_of_four(mut change: impl FnMut(usize, &mut Value)) -> Layout {
        // autorewritten
        // (Built in: the root tests run in a guest that has no corpus.)
        let file = include_str!("../../tests/corpus/ubuntu26-raid/src.json");
        let mut v = crate::json::parse(file).unwrap();
        let mut n = 0;
        crate::load::layout::for_each_device_mut(&mut v, |d| {
            let of = |c: &&mut Value| c.get_str("type") == Some("linux_raid_member");
            if let Some(c) = d.get_mut("content").filter(of) {
                change(n, c);
                n += 1;
            }
        });
        assert_eq!(n, 4);
        Layout::from_json(v).unwrap()
    }

    /// In an array of stripes a volume is in whole rows of chunks, here of
    /// 512 KiB: where depends on the level, and load can't tell in one that
    /// isn't in stripes, nor in a raid0 where its smallest member has ended.
    #[test]
    fn where_the_volumes_are_in_an_array_of_stripes() {
        // autorewritten
        let half = 512 << 10;
        // The volumes are from 1 MiB on and from 2049 on, up to 30697: the
        // rows of these, with as many chunks of data in each, and so many.
        let two = [(1, 8), (2048, 1), (2049, 8), (30696, 1)];
        let three = [(0, 6), (1365, 1), (1366, 6), (20464, 1)];
        let four = [(0, 5), (1024, 1), (1024, 5), (15348, 1)];
        // (Each row's copy is the next one.)
        let four_offset = [(0, 9), (2048, 1), (2048, 9), (30696, 1)];
        for (level, how, smallest, first, want) in [
            ("raid10", 0x102, 0, 8, Some(two)),
            ("raid10", 0x201, 0, 4, Some(four)),
            ("raid10", 0x10201, 0, 7, Some(four_offset)),
            ("raid4", 0, 0, 6, Some(three)),
            ("raid5", 2, 0, 6, Some(three)),
            ("raid6", 2, 0, 8, Some(two)),
            ("raid0", 0, 15349, 4, Some(four)),
            ("raid0", 0, 15348, 0, None),
            ("linear", 0, 15349, 0, None),
        ] {
            let lay = array_of_four(|i, c| {
                c.put("level", level);
                c.put("layout", how);
                let rows = if i == 2 { smallest } else { 31000 };
                c.put("data_size_bytes", rows * half);
            });
            // (The members' data is from 9 MiB on, and there the array starts.)
            let want = want.map(|x| {
                let rows = x.map(|(row, n)| ((18 + row) * half, n * half));
                [&[(18 * half, first * half)], &rows[..]].concat()
            });
            for dev in ["vda2", "vdd2"] {
                assert_eq!(volumes_in(&lay, dev), want, "{level} {how:x} {dev}");
            }
        }
    }

    /// The same in mdadm's own arrays: what is written into a part shows
    /// there on a member.
    #[test]
    #[ignore = "root only: loop devices and mdadm"]
    fn a_real_array_has_its_parts_there() {
        // autorewritten
        let sh = |a: &str| {
            let o = std::process::Command::new("sh").args(["-c", a]).output();
            let o = o.unwrap();
            assert!(o.status.success(), "{a}: {o:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        let node = format!("/dev/md/bkotest{}", std::process::id());
        for how in [
            "raid0",
            "raid4",
            "raid5 --layout=ls",
            "raid5 --layout=ra",
            "raid5 --layout=parity-first",
            "raid6",
            "raid10 --layout=n2",
            "raid10 --layout=n3",
            "raid10 --layout=o2",
            "raid10 --layout=o3",
            "raid10 --layout=f2",
        ] {
            let dir = crate::testutil::TempDir::new("anew-real");
            let loops = [0, 1, 2, 3].map(|i| {
                let img = dir.path().join(format!("{i}.img"));
                let file = std::fs::File::create(&img).unwrap();
                file.set_len(24 << 20).unwrap();
                crate::testutil::Loop::new(&img)
            });
            let all = loops.each_ref().map(|l| l.0.as_str());
            sh(&format!(
                "mdadm --create {node} --run --assume-clean --metadata=1.2 --bitmap=none --chunk=64K --raid-devices=4 --level={how} {}",
                all.join(" ")
            ));
            let dev = |i: usize| FileSource::open_direct(Path::new(all[i])).unwrap();
            let lay = array_of_four(|i, c| *c = crate::probe::probe_all(&dev(i))[0].to_json());
            let size: u64 = sh(&format!("blockdev --getsize64 {node}"))
                .trim()
                .parse()
                .unwrap();
            let mut n = 1u64;
            for len in [1u64, 100, 128, 1000, 2048].repeat(6) {
                n = n.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                let at = (n >> 20) % (size / 512 - len);
                let there = || {
                    ["vda2", "vdb2", "vdc2", "vdd2"]
                        .iter()
                        .enumerate()
                        .map(|(i, m)| {
                            let (from, part) =
                                below(&lay, "md0", m, (at * 512, len * 512)).unwrap();
                            assert!(part <= len * 512 + ((4 * 64) << 10), "{how}");
                            sha_of(&dev(i), &[(from, part)]).unwrap()
                        })
                        .collect::<Vec<_>>()
                };
                let was = there();
                sh(&format!(
                    "dd if=/dev/urandom of={node} bs=512 count=1 seek={} oflag=direct status=none",
                    at + (n >> 40) % len
                ));
                assert_ne!(there(), was, "{how} {at} {len}");
            }
            sh(&crate::load::open::stop_md(&node));
        }
    }

    /// An F2FS's checkpoints and a FAT16's first FAT belong to what is there
    /// also where many segments to a zone, or many reserved sectors, put them
    /// past the first 8 MiB.
    #[test]
    fn the_first_use_shows_further_in() {
        // autorewritten
        use crate::bytes::MemSource;
        let sha = |img: &[u8]| held_by(&MemSource(img.to_vec()), &[]).unwrap().2.unwrap();
        let mut f2fs = crate::probe::f2fs::sample::image("", 0);
        for (at, block) in [(76, 4096u32), (80, 5120)] {
            f2fs[1024 + at..][..4].copy_from_slice(&block.to_le_bytes());
        }
        f2fs.resize(24 << 20, 0);
        let mut fat = crate::probe::fat::sample::fat16(65535, 1, "");
        fat[14..16].copy_from_slice(&40000u16.to_le_bytes());
        for (img, changes, not) in [
            (f2fs, [16 << 20, (20 << 20) - 1], Some(20 << 20)),
            (fat, [40000 * 512 + 6, 40000 * 512 + (128 << 9)], None),
        ] {
            let changed = |at: usize| {
                let mut img = img.clone();
                img[at] ^= 1;
                sha(&img)
            };
            for at in changes {
                assert_ne!(changed(at), sha(&img), "{at}");
            }
            // Where its files are is no matter.
            assert!(not.is_none_or(|at| changed(at) == sha(&img)));
        }
    }

    #[test]
    fn a_command_names_a_node() {
        // autorewritten
        for (w, node, want) in [
            (&["mke2fs", "/dev/vdb1"][..], "/dev/vdb1", true),
            (&["mke2fs", "/dev/vdb12"], "/dev/vdb1", false),
            (&["mke2fs", "/dev/vdb1"], "/dev/vdb", false),
            (&["sh", "-c", "dd of='/dev/vdb' bs=1"], "/dev/vdb", true),
            (
                &["mount", "/dev/mapper/a", "/dev/mapper/a-b"],
                "/dev/mapper/a",
                true,
            ),
            (&["mount", "/dev/mapper/a-b"], "/dev/mapper/a", false),
            (&["newfs", "/dev/rsd1a"], "/dev/sd1a", true),
            (&["mount", "/mnt/dev/vdb1"], "/dev/vdb1", true),
            (&["mount", "/dev/vdb1\u{e9}"], "/dev/vdb1", false),
            (&["cp", "/dev/vdb1.x", "/dev/vdb1_x"], "/dev/vdb1", false),
            (&["true", ""], "", false),
        ] {
            assert_eq!(names_node(&Cmd::new(w), node), want, "{w:?} {node}");
        }
    }

    /// Only a mark that is surely the disk's own says that a stage is due or
    /// how the tree came about; a content counts from any.
    #[test]
    fn what_the_marks_say() {
        // autorewritten
        let mut r = Run::new("load-anew-marks");
        let flags = |r: &Run| {
            let l = left(&r.m, &r.sy, &r.s);
            [l.here, l.due, l.booted, here(&r.m, &r.sy, &r.s)]
        };
        assert_eq!(flags(&r), [false; 4]);
        let was = r.before();
        assert_eq!(
            was.after(Stage::Assemble, false, &r.lay, &r.m, &r.sy, &r.b, &r.s),
            ""
        );

        let contents = ["begun md:a", "held md:b", "made a", "made c", "older b"];
        r.marked(&[&["by-hand", "due", "booted"], &contents[..]].concat());
        assert_eq!(flags(&r), [true; 4]);
        let text = r.before();
        let text = text.after(Stage::Assemble, false, &r.lay, &r.m, &r.sy, &r.b, &r.s);
        let mut made = [sha("a"), sha("c")];
        made.sort();
        let want = [
            "due".into(),
            "by-hand".into(),
            "booted".into(),
            format!("older {}", sha("b")),
            format!("made {}", made[0]),
            format!("made {}", made[1]),
            format!("begun {}", sha("md:a")),
            format!("held {}", sha("md:b")),
        ];
        assert_eq!(text, want.map(|l: String| l + "\n").concat());

        // Lines that are no mark of ours, and what isn't trimmed.
        let a = sha("a");
        r.mark(&format!("due {a}\nnewer {a}\nDue\n due\nmade  {a}\n"));
        assert_eq!(flags(&r), [true, false, false, true]);
        r.put("/dev/vdb1", "a");
        assert_eq!(r.refused(FORMAT, &[]).len(), 1);

        // Another disk has the same serial.
        r.sy.disks.push(disk("vdc", &[]));
        for d in ["vdb", "vdc"] {
            r.t.file(&format!("/sys/block/{d}/serial"), "S\n");
        }
        r.marked(&["due", "booted", "made a"]);
        assert_eq!(flags(&r), [false, false, false, true]);
        assert_eq!(r.refused(FORMAT, &[]).len(), 0);
    }

    /// A node is assemble's if a step of that names it, else format's if it is
    /// a file system's, else the partition stage's, and so is one the source
    /// hasn't; md127 isn't on the disk.
    #[test]
    fn whose_the_places_are() {
        // autorewritten
        let mut r = Run::new("load-anew-places");
        r.sy.disks = vec![disk("vdb", &["vdb1", "vdb3", "vdb4"])];
        let places = on_the_disks(&r.lay, &r.m, &r.sy, &r.b);
        let want = [
            (Stage::Partition, "/dev/vdb"),
            (Stage::Partition, "/dev/vdb2"),
            (Stage::Assemble, "/dev/vdb3"),
            (Stage::Partition, "/dev/vdb4"),
            (Stage::Format, "/dev/vdb1"),
        ];
        assert_eq!(places, want.map(|(s, node)| (s, node.to_string())));
    }

    /// What the marks say after a stage, by what they said before it, and what
    /// was on vdb1, vdb2, vdb3 and md127 before and after it.
    #[test]
    fn what_a_stage_leaves() {
        // autorewritten
        use Stage::{Assemble, Format, Partition};
        const NONE: [&str; 4] = ["", "", "", ""];
        let r = Run::new("load-anew-stages");
        // (ENDED, or it stopped.)
        for (marks, was, s, ended, is, want) in [
            // Whoever's it was, partition had the leave to wipe it.
            (
                &["by-hand", "booted", "made a", "held md:b"][..],
                ["a", "", "md:a", ""],
                Partition,
                true,
                ["", "c", "", ""],
                &["due", "older a", "older c", "older md:a"][..],
            ),
            // The array gives back what it held, and so do its members.
            (
                &["due", "older b", "older md:b"],
                ["", "", "md:b", ""],
                Assemble,
                true,
                ["", "", "md:b", "b"],
                &["due", "older b", "older md:b"],
            ),
            (
                &["due"],
                NONE,
                Assemble,
                true,
                ["c", "a", "md:b", ""],
                &["due", "held md:b", "older b", "older c"],
            ),
            (
                &["due", "begun a"],
                NONE,
                Assemble,
                false,
                ["", "", "md:b", ""],
                &["begun a", "begun md:b", "due", "held md:b", "older b"],
            ),
            (
                &["made a"],
                NONE,
                Assemble,
                true,
                ["a", "", "", "b"],
                &["made a", "older b"],
            ),
            // (What is no array's member isn't held.)
            (&[], NONE, Assemble, false, ["", "", "a", ""], &["begun a"]),
            // Somebody may have used what it began over.
            (
                &[],
                ["a", "", "", ""],
                Assemble,
                false,
                ["a", "", "md:b", "c"],
                &["begun md:b", "held md:b"],
            ),
            // (But a partition that no later stage makes says nothing of that.)
            (
                &[],
                ["", "a", "", ""],
                Assemble,
                true,
                ["", "a", "", "c"],
                &["older c"],
            ),
            // What was there may hold a restore until format has ended.
            (
                &["due", "older b", "begun md:b"],
                ["a", "", "md:b", "b"],
                Format,
                false,
                ["a", "", "md:b", "c"],
                &["due", "made c", "older b"],
            ),
            (
                &["due", "older b", "begun md:b"],
                ["a", "", "md:b", "b"],
                Format,
                true,
                ["a", "c", "md:b", "b"],
                &["made a", "made b", "made c"],
            ),
            (
                &[],
                ["", "a", "", ""],
                Format,
                true,
                ["", "a", "md:b", "c"],
                &["made c"],
            ),
        ] {
            r.marked(marks);
            r.there(was);
            let before = r.before();
            r.there(is);
            let about = format!("{marks:?} {was:?} {s:?} {ended} {is:?}");
            assert_eq!(r.after(&before, s, ended), want, "{about}");
        }
    }

    /// The members of an array that was open aren't held, whatever they say:
    /// it wasn't made anew.
    #[test]
    fn an_open_arrays_members_are_whole() {
        // autorewritten
        let mut r = Run::new("load-anew-open");
        r.b.made = vec![("md0".into(), "/dev/md127".into())];
        for (md, want) in [("a", &["older c"][..]), ("", &["held md:c", "older c"])] {
            r.there(["", "", "", md]);
            r.marked(&["older a"]);
            let before = r.before();
            assert!(before.agreed.is_empty());
            r.there(["", "", "md:c", "c"]);
            let mut want = want.to_vec();
            want.push("older a");
            want.sort_unstable();
            assert_eq!(r.after(&before, Stage::Assemble, true), want, "{md}");
        }
    }

    /// Not begun, so refused later: an array on which load can't tell where the
    /// volumes are.
    #[test]
    fn a_volume_nobody_can_place_is_not_begun() {
        let mut r = Run::new("load-anew-unplaced");
        r.lay = r.dump_with("level", Some(&"linear".into()));
        let before = r.before();
        r.put("/dev/vdb3", "md:a");
        let left = r.after(&before, Stage::Assemble, false);
        assert_eq!(left, ["held md:a", "older a"]);
    }

    /// As a stage begins; and whether one that stopped changed anything, what
    /// can't be read counting as changed.
    #[test]
    fn what_was_there_as_a_stage_begins() {
        // autorewritten
        let r = Run::new("load-anew-begins");
        r.marked(&["due", "booted", "begun md:a", "held md:b", "made c"]);
        r.there(["a", "", "md:a", ""]);
        let was = r.before();
        assert_eq!(was.agreed, BTreeSet::from(["vda3".to_string()]));
        let begins = |s| named(&was.begins(s));
        assert_eq!(begins(Stage::Partition), ["due", "older a", "older md:a"]);
        for s in [Stage::Assemble, Stage::Format] {
            assert_eq!(begins(s), ["booted", "due", "held md:b", "made c"]);
        }
        let still = |was: &Before| was.still(&r.lay, &r.m, &r.sy, &r.b, &r.s);
        for (there, want) in [
            (["a", "", "md:a", ""], true),
            (["b", "", "md:a", ""], false),
            (["", "", "md:a", ""], false),
            (["", "a", "md:a", ""], false),
            (["a", "", "md:a", "c"], false),
        ] {
            r.there(there);
            assert_eq!(still(&was), want, "{there:?}");
        }
        r.there(["", "", "", ""]);
        assert!(still(&r.before()));
        r.t.symlink("/dev/vdb1", "/nowhere");
        assert!(!still(&r.before()));
    }

    /// What an earlier attempt made of load's own content is load's own still
    /// once that attempt is undone, but nobody else's is.
    #[test]
    fn what_undoing_an_assemble_changed() {
        // autorewritten
        let r = Run::new("load-anew-undone");
        for (marks, want) in [
            (&["older md:a"][..], &["begun md:b", "older md:a"][..]),
            (&[], &[]),
        ] {
            r.marked(marks);
            r.there(["", "", "md:a", ""]);
            let was = r.before();
            r.there(["", "", "md:b", ""]);
            let was = was.undone(&r.lay, &r.m, &r.sy, &r.b, &r.s);
            assert_eq!(r.after(&was, Stage::Assemble, false), want);
        }
    }

    /// The refusal of a run that would wipe the target: for what the marks
    /// don't know, but not where the target is named, blank, refused already
    /// or can't be read.
    #[test]
    fn what_partition_may_not_wipe() {
        // autorewritten
        let mut r = Run::new("load-anew-wipe");
        r.there(["", "a", "md:b", ""]);
        let all = |r: &Run, args: &[&str]| -> Vec<String> {
            let all = r.refused(&[], args).into_iter();
            all.map(|p| p.to_json().compact()).collect()
        };
        let want = r#"{"code":"erase_required","text":"vda -> /dev/vdb: as far as load can tell, a restore may be in /dev/vdb2 (ext2); give --erase /dev/vdb to wipe it","disk":"vda","target":"vdb","ours":false,"same_identity":false}"#;
        assert_eq!(all(&r, &[]), [want]);
        r.marked(&["made a"]);
        let of_member = want.replace("vdb2 (ext2)", "vdb3 (linux_raid_member)");
        assert_eq!(all(&r, &[]), [of_member]);
        r.marked(&["made a", "older md:b"]);
        assert_eq!(all(&r, &[]).len(), 0);
        r.marked(&[]);
        assert_eq!(all(&r, &["--erase", "/dev/vdb"]).len(), 0);
        for (code, tgt, want) in [
            (ProblemCode::NotBlank, "vdb", 0),
            (ProblemCode::Held, "vdb", 0),
            (ProblemCode::InUse, "vdb", 0),
            (ProblemCode::UseUnknown, "vdb", 0),
            (ProblemCode::ReadOnly, "vdb", 1),
            (ProblemCode::Held, "vdc", 1),
        ] {
            r.m.problems = [Problem::new(code, "").with("target", tgt)]
                .into_iter()
                .collect();
            assert_eq!(all(&r, &[]).len(), want, "{code:?} {tgt}");
        }
        r.m.problems = crate::load::codes::Problems::default();
        r.s = Sys::new(r.t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(all(&r, &[]).len(), 0);
        r.s = Sys::new(r.t.root(), Box::new(FakeRunner::default()), true);
        r.sy.disks = vec![disk("vdb", &[])];
        assert_eq!(all(&r, &[]).len(), 0);
    }

    /// What the refusal of a format stage, over /boot, says of going on with
    /// what is there (`Run::goes_on`).
    #[test]
    fn how_to_go_on_without_format() {
        // autorewritten
        let r = Run::new("load-anew-no-format");
        for (marks, unfinished, there, go_on) in [
            (
                &[][..],
                None,
                ["a", "", "b"],
                "to go on with it, run --only mount and the stages after it",
            ),
            (
                &[],
                None,
                ["a", "", ""],
                "to go on with it, run --only open, then --only mount and the stages after it",
            ),
            (
                &["older b"],
                Some(Stage::Format),
                ["a", "", "b"],
                "this session's format stage stopped or failed before its end, so there is no going on with it",
            ),
            (
                &["older b"],
                None,
                ["a", "", "b"],
                "what is on /dev/md127 is older than this session's partition stage, so there is no going on with it",
            ),
            (
                &[],
                None,
                ["a", "", "0"],
                "there is no file system on /dev/md127, so there is no going on with it",
            ),
        ] {
            r.goes_on(
                Stage::Format,
                "/dev/vdb1 (ext2)",
                marks,
                unfinished,
                there,
                go_on,
            );
        }
    }

    /// So of an assemble stage, over the array's member.
    #[test]
    fn how_to_go_on_without_assemble() {
        // autorewritten
        let r = Run::new("load-anew-no-assemble");
        let member = "/dev/vdb3 (linux_raid_member)";
        for (marks, unfinished, there, go_on) in [
            (
                &["due", "held md:a"][..],
                None,
                ["", "md:a", ""],
                "to go on with it, run --only open, then --only format and the stages after it",
            ),
            (
                &["due", "held md:a", "made c"],
                None,
                ["", "md:a", ""],
                "to go on with it, run --only open, then --only mount and the stages after it",
            ),
            (
                &["held md:a"],
                None,
                ["", "md:a", ""],
                "to go on with it, run --only open, then --only mount and the stages after it",
            ),
            (
                &["held md:a"],
                None,
                ["", "md:a", "a"],
                "what is on /dev/md127 is older than this session's partition stage; to go on, run --only open, then --only format and the stages after it",
            ),
            (
                &["held md:a"],
                Some(Stage::Format),
                ["", "md:a", "0"],
                "this session's format stage stopped or failed before its end; to go on, run --only open, then --only format and the stages after it",
            ),
            // (No member was whole as that began.)
            (
                &[],
                Some(Stage::Assemble),
                ["", "md:a", ""],
                "this session's assemble stage stopped or failed before its end, so there is no going on with it",
            ),
        ] {
            r.goes_on(Stage::Assemble, member, marks, unfinished, there, go_on);
        }
    }

    /// However many targets are refused, a place is read no more often than
    /// for one: what the refusal says of going on is the same for all.  And
    /// only what that needs is read.
    #[test]
    fn each_place_is_read_once_for_all_targets() {
        // The array and /boot are on three disks, with a member on each.
        let mut r = Run::new("load-anew-reads");
        let mut v = r.lay.v.clone();
        let disks = v.at_mut(&["storage", "disks"]);
        let disks = disks.and_then(Value::as_array_mut).unwrap();
        for (src, tgt) in [("vdy", "vdc"), ("vdz", "vdd")] {
            let mut d = disks[0].clone();
            d.put("name", Value::from(src));
            let parts = d.get_mut("partitions").and_then(Value::as_array_mut);
            let parts = parts.unwrap();
            parts.drain(..2);
            parts[0].put("name", format!("{src}3"));
            disks.push(d);
            r.m.pairs.push((src.into(), tgt.into()));
            r.sy.disks.push(disk(tgt, &[&format!("{tgt}3")]));
            r.b.stages[0].1[0].argv.push(format!("/dev/{tgt}3"));
        }
        r.lay = Layout::from_json(v).unwrap();
        for c in r.b.stages.iter_mut().flat_map(|(_, all)| all) {
            c.on = ["vda", "vdy", "vdz"].map(String::from).into();
        }
        // The marks, a stage that didn't end, and what is on md127 ("0":
        // nothing); what all refusals say, and how often vdb1 and md127 are
        // read: once to see what the stage would take, once for `older` where
        // the marks have such lines, and once for `no_file_system` where that
        // has to be asked.
        for (marks, unfinished, root, says, reads) in [
            (
                &["older b"][..],
                None,
                "b",
                "what is on /dev/md127 is older than",
                [2, 2],
            ),
            (
                &["older c"],
                None,
                "0",
                "there is no file system on /dev/md127",
                [3, 3],
            ),
            (
                &[],
                None,
                "0",
                "there is no file system on /dev/md127",
                [2, 2],
            ),
            (
                &["older c"],
                None,
                "b",
                "to go on with it, run --only mount",
                [3, 3],
            ),
            (
                &["older b"],
                Some(Stage::Format),
                "b",
                "this session's format stage stopped or failed",
                [1, 1],
            ),
            // (Nobody is refused.)
            (&["older a", "older b"], None, "b", "", [1, 1]),
        ] {
            r.marked(marks);
            r.there(["a", "", "", root.trim_matches('0')]);
            if root == "0" {
                r.t.file("/dev/md127", [0; 4096]);
            }
            if let Some(s) = unfinished {
                r.unfinished(s);
            }
            READ.take();
            let all = r.refused(FORMAT, &[]);
            let _ = std::fs::remove_file(r.t.p(&status::unfinished_marker(Stage::Format)));
            let read = READ.take();
            let times = |node: &str| read.iter().filter(|n| *n == node).count();
            let targets: Vec<_> = all.iter().filter_map(|p| p.str_field("target")).collect();
            let want: &[&str] = if says.is_empty() {
                &[]
            } else {
                &["vdb", "vdc", "vdd"]
            };
            assert_eq!(targets, want, "{marks:?} {root}");
            let texts: Vec<String> = all.iter().map(|p| p.to_json().compact()).collect();
            assert!(texts.iter().all(|t| t.contains(says)), "{texts:?}");
            assert_eq!(
                ["/dev/vdb1", "/dev/md127"].map(times),
                reads,
                "{marks:?} {root}"
            );
        }

        // Assemble doesn't ask `no_file_system`, which would read md127 again.
        let members = ["/dev/vdb3", "/dev/vdc3", "/dev/vdd3"];
        r.marked(&["held md:a", "made c"]);
        r.there(["", "", "", ""]);
        for node in members {
            r.put(node, "md:a");
        }
        r.t.file("/dev/md127", [0; 4096]);
        READ.take();
        assert_eq!(r.refused(ASSEMBLE, &[]).len(), 3);
        let mut want = [members, members].concat();
        want.push("/dev/md127");
        assert_eq!(READ.take(), want);
    }

    /// An array made again as it was isn't refused, nor is format before that
    /// is there; but both are where its member isn't the dump's as it was, or
    /// where the step doesn't keep what it holds.
    #[test]
    fn an_array_that_holds_what_it_held() {
        // autorewritten
        const BOTH: &[Stage] = &[Stage::Assemble, Stage::Format];
        let mut r = Run::new("load-anew-again");
        r.there(["b", "", "md:a", ""]);
        let nodes = |r: &Run, of: &[Stage]| -> Vec<String> {
            let all = r.refused(of, &[]).into_iter();
            all.map(|p| p.split_whitespace().nth(6).unwrap().to_string())
                .collect()
        };
        assert_eq!(nodes(&r, ASSEMBLE).len(), 0);
        assert_eq!(nodes(&r, BOTH).len(), 0);
        assert_eq!(nodes(&r, FORMAT), ["/dev/vdb1"]);

        // (What is in md127 tells nothing of what assemble is about.)
        r.t.file("/dev/md127", [0; 4096]);
        for (key, is) in [
            ("uuid", Value::from("another")),
            ("data_offset_bytes", Value::from(1u64 << 20)),
            ("level", Value::from("raid10")),
        ] {
            let dump = r.dump_with(key, Some(&is));
            let as_it_was = std::mem::replace(&mut r.lay, dump);
            assert_eq!(nodes(&r, BOTH), ["/dev/vdb3"], "{key}");
            assert!(r.refused(BOTH, &[])[0].contains("; to go on with it, run "));
            r.lay = as_it_was;
        }

        // Assemble began with it whole, or not.
        let marker = status::unfinished_marker(Stage::Assemble);
        for (whole, want) in [(vec!["vda3".to_string()], 0), (Vec::new(), 1)] {
            let began = status::AssembleBegan {
                open: Vec::new(),
                whole,
            };
            let text = status::assemble_unfinished_text(&r.lay, &r.m, &began);
            r.t.file(&marker, text);
            assert_eq!(nodes(&r, ASSEMBLE).len(), want);
        }
        std::fs::remove_file(r.t.p(&marker)).unwrap();

        let luks = Cmd {
            on: vec!["vda".into()],
            ..Cmd::new(&["cryptsetup", "luksFormat", "/dev/vdb3"])
        };
        r.b.stages[0].1.push(luks);
        assert_eq!(nodes(&r, BOTH), ["/dev/vdb3"]);
        r.b.stages[0].1.pop();
        r.b.md_left_out = vec!["vda3".into()];
        assert_eq!(nodes(&r, BOTH), ["/dev/vdb3"]);
        // Assemble makes nothing.
        r.b.stages[0].1.clear();
        assert_eq!(nodes(&r, BOTH), ["/dev/vdb1"]);
    }

    /// A member of stripes is made again only in its place in the same ones; of
    /// a mirror it may be any, but no spare.  What the dump doesn't say is no
    /// difference.
    #[test]
    fn a_member_as_the_dump_has_it() {
        // autorewritten
        let mut r = Run::new("load-anew-member");
        let slot = |lay: &Layout, slot: &str| {
            let mut v = lay.v.clone();
            let member = ["storage", "md_arrays", "0", "md", "members", "0"];
            v.at_mut(&member).unwrap().put("slot", slot);
            Layout::from_json(v).unwrap()
        };
        let made_again = |r: &Run| r.refused(ASSEMBLE, &[]).is_empty();
        for (level, name, other_place) in [(1i32, "raid1", true), (5, "raid5", false)] {
            let mut img = member("a");
            img[4096 + 72..][..4].copy_from_slice(&level.to_le_bytes());
            r.t.file("/dev/vdb3", &img);
            let content = &crate::probe::probe_all(&crate::bytes::MemSource(img))[0].to_json();
            assert_eq!(content.get_str("level"), Some(name));
            for key in ["level", "raid_disks", "chunk_size", "layout"] {
                r.lay = r.dump_with(key, content.get(key));
            }
            assert!(made_again(&r), "{name}");
            let another = r.dump_with("chunk_size", Some(&4096u64.into()));
            let unsaid = r.dump_with("chunk_size", None);
            let dump = std::mem::replace(&mut r.lay, another);
            assert_eq!(made_again(&r), other_place, "{name}: another chunk size");
            r.lay = unsaid;
            assert!(made_again(&r), "{name}: a chunk size nobody knows");
            for (is, want) in [("1", other_place), ("spare", false)] {
                r.lay = slot(&dump, is);
                assert_eq!(made_again(&r), want, "{name} {is}");
            }
            r.lay = dump;
        }
    }

    /// An array with parity is made again only once that is all computed: until
    /// then a resync is due.  Never a RAID6 with one place empty, one of whose
    /// members mdadm would rebuild.
    #[test]
    fn an_array_with_parity_that_holds_what_it_held() {
        let mut r = Run::new("load-anew-parity");
        for (level, name, disks, due, want) in [
            (5i32, "raid5", 1u64, false, true),
            (5, "raid5", 1, true, false),
            (5, "raid5", 2, false, true),
            (6, "raid6", 1, false, true),
            (6, "raid6", 2, false, false),
            (6, "raid6", 3, false, true),
        ] {
            let mut img = member("a");
            img[4096 + 72..][..4].copy_from_slice(&level.to_le_bytes());
            if due {
                img[4096 + 208..][..8].copy_from_slice(&2048u64.to_le_bytes());
            }
            r.t.file("/dev/vdb3", &img);
            let content = &crate::probe::probe_all(&crate::bytes::MemSource(img))[0].to_json();
            for key in ["level", "raid_disks", "chunk_size", "layout"] {
                r.lay = r.dump_with(key, content.get(key));
            }
            let mut v = r.lay.v.clone();
            let md = v.at_mut(&["storage", "md_arrays", "0", "md"]).unwrap();
            md.put("level", name);
            md.put("raid_disks", disks);
            r.lay = Layout::from_json(v).unwrap();
            let refused = r.refused(ASSEMBLE, &[]);
            assert_eq!(
                refused.is_empty(),
                want,
                "{name} {disks} {due}: {refused:?}"
            );
        }
    }

    /// Where the parity is: as md's `raid5_compute_sector` has it, and as a
    /// resync of mdadm's own arrays showed.
    #[test]
    fn where_the_parity_is() {
        // (The places of the first rows.)
        for (level, layout, want) in [
            ("raid4", 0, ["3", "3", "3", "3", "3"]),
            ("raid5", 0, ["3", "2", "1", "0", "3"]),
            ("raid5", 1, ["0", "1", "2", "3", "0"]),
            ("raid5", 2, ["3", "2", "1", "0", "3"]),
            ("raid5", 3, ["0", "1", "2", "3", "0"]),
            ("raid5", 4, ["0"; 5]),
            ("raid5", 5, ["3"; 5]),
            ("raid6", 0, ["03", "23", "12", "01", "03"]),
            ("raid6", 1, ["01", "12", "23", "03", "01"]),
            ("raid6", 2, ["03", "23", "12", "01", "03"]),
            ("raid6", 3, ["01", "12", "23", "03", "01"]),
            ("raid6", 4, ["01"; 5]),
            ("raid6", 5, ["23"; 5]),
        ] {
            let c = format!(r#"{{"level": "{level}", "raid_disks": 4, "layout": {layout}}}"#);
            let c = crate::json::parse(&c).unwrap();
            for (row, want) in (0..).zip(want) {
                let there = (0..4).filter(|place| is_parity(&c, *place, row) == Some(true));
                let there: String = there.map(|place| place.to_string()).collect();
                assert_eq!(there, want, "{level} {layout} {row}");
            }
        }
        for (level, disks, layout) in [
            ("raid10", 4, 258),
            ("raid1", 2, 0),
            ("raid6", 4, 8),
            ("raid5", 1, 2),
            ("raid6", 0, 2),
        ] {
            let c = format!(r#"{{"level": "{level}", "raid_disks": {disks}, "layout": {layout}}}"#);
            assert_eq!(
                is_parity(&crate::json::parse(&c).unwrap(), 0, 0),
                None,
                "{c}"
            );
        }
    }

    /// A resync changes no member for the marks: its parity isn't looked at, all
    /// of the data is.
    #[test]
    fn a_members_parity_is_not_looked_at() {
        use crate::bytes::MemSource;
        use crate::probe::md::sample;
        const CHUNK: usize = 4096;
        // The second of three, in the layout left-symmetric: parity in the rows
        // 1, 4 and so on.
        let mut img = sample::v1(DATA, 4096, "deb13:0", 5, 1, 1);
        sample::v1_of(&mut img, 4096, 17, &[0, 1, 2]);
        for (at, n) in [(76, 2u32), (88, CHUNK as u32 / 512), (92, 3)] {
            img[4096 + at..][..4].copy_from_slice(&n.to_le_bytes());
        }
        img[4096 + 128..][..8].copy_from_slice(&(DATA as u64 / 512).to_le_bytes());
        img.resize(DATA + 7 * CHUNK + 100, 3);
        // (A volume from the end of the fifth row on, beyond the head.)
        SHORT_HEAD.set(Some(3 * CHUNK as u64 + 10));
        let volume = [((DATA + 5 * CHUNK - 9) as u64, 2 * CHUNK as u64)];
        let sha = |img: &[u8]| {
            held_by(&MemSource(img.to_vec()), &volume)
                .unwrap()
                .2
                .unwrap()
        };
        for (at, seen) in [
            (0, true),
            (CHUNK - 1, true),
            (CHUNK, false),
            (2 * CHUNK - 1, false),
            (2 * CHUNK, true),
            (3 * CHUNK + 9, true),
            (3 * CHUNK + 10, false), // past the head
            (5 * CHUNK - 9, false),  // parity
            (5 * CHUNK, true),
            (7 * CHUNK - 10, true),
            (7 * CHUNK - 9, false),
        ] {
            let mut changed = img.clone();
            changed[DATA + at] ^= 1;
            assert_eq!(sha(&changed) != sha(&img), seen, "{at}");
        }
        // A RAID4's last is all parity, and is known as well.
        img[4096 + 72..][..4].copy_from_slice(&4u32.to_le_bytes());
        img[4096 + 76..][..4].copy_from_slice(&0u32.to_le_bytes());
        let last = |mut img: Vec<u8>| {
            img[4096 + 160..][..4].copy_from_slice(&2u32.to_le_bytes());
            sha(&img)
        };
        let mut changed = img.clone();
        changed[DATA + 5] ^= 1;
        assert_eq!(last(changed.clone()), last(img.clone()));
        assert_ne!(sha(&changed), sha(&img));
        SHORT_HEAD.set(None);
    }

    /// The same in mdadm's own arrays, made of members that don't agree: the
    /// resync writes to them, and what the marks know them by stays.
    #[test]
    #[ignore = "root only: loop devices and mdadm"]
    fn a_real_resync_changes_no_member_for_the_marks() {
        use crate::bytes::MemSource;
        let sh = |a: &str| {
            let o = std::process::Command::new("sh").args(["-c", a]).output();
            let o = o.unwrap();
            assert!(o.status.success(), "{a}: {o:?}");
        };
        let node = format!("/dev/md/bkotest{}", std::process::id());
        let layouts = ["la", "ra", "ls", "rs", "parity-first", "parity-last"];
        let of = |level: &'static str| layouts.map(|l| format!("{level} --layout={l}"));
        let all = [
            vec!["raid4 --force".to_string()],
            of("raid5 --force").into(),
            of("raid6").into(),
        ];
        for how in all.concat() {
            let dir = crate::testutil::TempDir::new("anew-resync");
            let loops = [0, 1, 2, 3, 4].map(|i| {
                let img = dir.path().join(format!("{i}.img"));
                sh(&format!("head -c 24M /dev/urandom >{}", img.display()));
                crate::testutil::Loop::new(&img)
            });
            let devs = loops.each_ref().map(|l| l.0.as_str());
            let read = |d| {
                let dev = FileSource::open_direct(Path::new(d)).unwrap();
                dev.read_at(0, dev.size() as usize)
            };
            let before = devs.map(read);
            sh(&format!(
                "mdadm --create {node} --run --metadata=1.2 --bitmap=none --chunk=64K --raid-devices=5 --level={how} {}",
                devs.join(" ")
            ));
            // (It may be over before the first look, so what was in the array is
            // put together: the superblock of now, and the data from before.)
            sh(&format!(
                "cd /sys/class/block/$(basename $(readlink -f {node}))/md; for i in $(seq 600); do [ \"$(cat resync_start)\" = none ] && [ \"$(cat sync_action)\" = idle ] && exit; sleep 0.1; done; exit 1"
            ));
            let after = devs.map(read);
            sh(&crate::load::open::stop_md(&node));
            let mut written = 0;
            for (d, (mut was, is)) in devs.iter().zip(before.into_iter().zip(after)) {
                let probed = crate::probe::probe_all(&MemSource(is.clone()));
                let start = data_offset(&probed[0].to_json()) as usize;
                written += usize::from(was[start..] != is[start..]);
                was[..start].copy_from_slice(&is[..start]);
                let sha = |img| held_by(&MemSource(img), &[]).unwrap().2.unwrap();
                assert_eq!(sha(was), sha(is), "{how} {d}");
            }
            assert!(written > 0, "{how}: no parity written");
        }
    }

    /// A place that no step tells the disk of may be on any; and what is on
    /// another disk, under the name of a node to make, is no target's.
    #[test]
    fn which_disk_a_place_is_on() {
        // autorewritten
        let mut r = Run::new("load-anew-disk");
        r.marked(&["held md:a"]);
        r.there(["", "", "md:a", "b"]);
        assert_eq!(r.older().as_deref(), Some("/dev/md127"));
        for c in &mut r.b.stages[1].1 {
            c.on = vec!["vdz".into()];
        }
        assert_eq!(r.older(), None);
        assert_eq!(r.refused(FORMAT, &[]).len(), 0);
        for c in &mut r.b.stages[1].1 {
            c.on.clear();
        }
        assert_eq!(r.refused(FORMAT, &[]).len(), 1);
        r.b.made = vec![("md0".into(), "/dev/md127".into())];
        assert_eq!(r.refused(FORMAT, &[]).len(), 1);
        r.sy.disks.push(disk("md127", &[]));
        assert_eq!(r.refused(FORMAT, &[]).len(), 0);
    }

    /// What mount is refused for: a file system older than the partition
    /// stage, by its content, or as the array it is on is held, wherever the
    /// next read comes from; and a stage that didn't end.
    #[test]
    fn what_mount_waits_for() {
        // autorewritten
        let mut r = Run::new("load-anew-mount");
        for (marks, there, want) in [
            (&[][..], ["a", "", "md:a", "a"], None),
            (&["older a"], ["b", "a", "md:a", ""], None),
            (&["older a"], ["b", "a", "md:a", "a"], Some("/dev/md127")),
            (&["held md:a"], ["b", "", "md:a", "c"], Some("/dev/md127")),
            (&["held md:a"], ["b", "", "md:a", ""], None),
            (&["held md:a"], ["b", "", "md:b", "c"], None),
            (
                &["held md:a", "older b"],
                ["b", "", "md:a", "c"],
                Some("/dev/vdb1"),
            ),
        ] {
            r.marked(marks);
            r.there(there);
            assert_eq!(r.older().as_deref(), want, "{marks:?} {there:?}");
        }
        let text =
            "what is on /dev/x is older than this session's partition stage: format makes it anew";
        assert_eq!(
            older_problem("/dev/x").to_json(),
            Problem::new(ProblemCode::Other, text).to_json()
        );

        let o = opts(&[]);
        let waits = |r: &Run| {
            let p = unfinished_problem(&r.lay, &o, &r.sy, &r.s, &r.m, &r.b);
            p.map(|(p, way)| (p.to_json().compact(), way))
        };
        let want = |stage: &str, then: &str, way: &str| {
            let text = format!(
                r#"{{"code":"other","text":"this session's {stage} stage stopped or failed before its end, and what it didn't come to may be missing; {then}"}}"#
            );
            Some((text, way.to_string()))
        };
        assert_eq!(waits(&r), None);
        r.marked(&["made a", "made md:a"]);
        r.there(["a", "", "md:a", "a"]);
        r.unfinished(Stage::Format);
        assert_eq!(unfinished(&r.lay, &r.m, &r.s), Some(Stage::Format));
        let again = want("format", "run --only format again", "--only format");
        assert_eq!(waits(&r), again);
        r.put("/dev/md127", "");
        let way = "--only open, then --only format";
        assert_eq!(waits(&r), want("format", &format!("run {way} again"), way));
        r.put("/dev/vdb1", "c");
        let way = "--only partition with --erase /dev/vdb";
        let then = format!("to start again, run {way}, which wipes it first");
        assert_eq!(waits(&r), want("format", &then, way));
        r.unfinished(Stage::Assemble);
        assert_eq!(unfinished(&r.lay, &r.m, &r.s), Some(Stage::Assemble));
        let again = want("assemble", "run --only assemble again", "--only assemble");
        assert_eq!(waits(&r), again);
        r.m.pairs[0].1 = "vdc".into();
        assert_eq!(waits(&r), None);
    }

    /// On Haiku what is there as the partition stage left it is older without
    /// a mark, until format begins.
    #[test]
    fn what_a_restart_leaves_is_older() {
        // autorewritten
        let r = Run::new("load-anew-restart");
        r.there(["a", "", "", ""]);
        let raw = format!("{}/raw", crate::other::haiku::dir_of("vdb"));
        r.t.file(&raw, vec![1; 4096]);
        let record = "partition 1 1 4\n";
        r.t.file(&target::table_record("vdb"), record);
        let heads = target::partition_heads(record, "vdb", 512, &r.s).unwrap();
        let boot = crate::sys::BootId::parse(&"0".repeat(32)).unwrap();
        let heads = [("vdb".to_string(), heads)];
        let mark = status::restart_mark_text(&r.lay, &r.m, &boot, None, &heads);
        r.t.file(&status::restart_marker(), mark);
        assert_eq!(r.older().as_deref(), Some("/dev/vdb1"));
        r.t.file(&status::format_began_marker(), "");
        assert_eq!(r.older(), None);
        std::fs::remove_file(r.t.p(&status::format_began_marker())).unwrap();
        r.t.file(&raw, vec![2; 4096]);
        assert_eq!(r.older(), None);
    }

    /// Which file under the target shows that somebody copied a backup there.
    #[test]
    fn a_file_that_load_didnt_copy() {
        // autorewritten
        const ROOT: (&str, &str) = ("/dev/md127", "");
        let mut r = Run::new("load-anew-file");
        r.b.datasets = vec!["pool/home".into()];
        r.marked(&["made a"]);
        r.t.symlink("/dev/mapper/root", "../md127");
        r.put("/dev/md127", "a");
        for (files, mounts, want) in [
            (&["/etc/fstab"][..], &[ROOT][..], Some("/etc/fstab")),
            (
                &["/etc/fstab"],
                &[("/dev/mapper/root", "")],
                Some("/etc/fstab"),
            ),
            (&["/etc/fstab"], &[("pool/home", "")], Some("/etc/fstab")),
            (&["/etc/fstab"], &[("/dev/vdc1", "")], None),
            (&["/etc/fstab"], &[], None),
            // mkfs' and mount's own, and what is empty.
            (&["/.nilfs", "/.a/b", "/etc/empty"], &[ROOT], None),
            (&["/etc/.pwd.lock"], &[ROOT], Some("/etc/.pwd.lock")),
            (&["/etc/link"], &[ROOT], Some("/etc/link")),
            (&["/a/b/c", "/a/z"], &[ROOT], Some("/a/z")),
            // Another file system is mounted there, or beside the target.
            (&["/boot/x"], &[ROOT, ("/dev/vdc1", "/boot")], None),
            (
                &["/boot/x"],
                &[ROOT, ("/dev/vdb1", "/boot")],
                Some("/boot/x"),
            ),
            (&["/x"], &[ROOT, ("/dev/vdc1", "")], None),
            (&["-b/x"], &[("/dev/md127", "-b")], None),
        ] {
            for dir in [TARGET, "/mnt/bko-target-b"] {
                let _ = std::fs::remove_dir_all(r.t.p(dir));
            }
            r.t.dir(TARGET);
            for f in files {
                let path = format!("{TARGET}{f}");
                match f.rsplit('/').next() {
                    Some("link") => _ = r.t.symlink(&path, "/nowhere"),
                    Some("empty") => _ = r.t.file(&path, ""),
                    _ => _ = r.t.file(&path, "x"),
                }
            }
            // (Each is mounted on the one before.)
            r.sy.mounts = (1u32..)
                .zip(mounts)
                .map(|(parent, (source, at))| crate::mounts::Mount {
                    id: parent + 1,
                    parent,
                    source: (*source).into(),
                    target: format!("{TARGET}{at}"),
                    ..Default::default()
                })
                .collect();
            let o = opts(&["--repo", "/srv/r", "--password-file", "/k/pw"]);
            let all = copy_problems(&o, &r.sy, &r.s, &r.m, &r.b);
            let want = want.map(|f| {
                format!("vda -> /dev/vdb: {TARGET}{f} is there, and this session's load didn't copy it; a copy deletes nothing, so files of two backups might be there; if the backup was copied by hand, go on with --only boot, then --only close; to start again, run --only partition with --erase /dev/vdb, which wipes it first")
            });
            let texts: Vec<&str> = all.iter().map(|p| p.text.as_str()).collect();
            assert_eq!(
                texts,
                Vec::from_iter(want.as_deref()),
                "{files:?} {mounts:?}"
            );
        }
    }

    /// In a list without mount IDs (the other systems') too, a file in what is
    /// mounted over the target's file system isn't one in it.
    #[test]
    fn a_file_over_the_targets_is_not_in_them_off_linux() {
        const ROOT: &str = "/dev/md127";
        let mut r = Run::new("load-anew-over");
        r.put(ROOT, "a");
        r.t.file(&format!("{TARGET}/x"), "x");
        for (over, want) in [(&[][..], true), (&["/dev/vdz1"], false), (&["/dev/vdz1", ROOT], true)] {
            r.sy.mounts = std::iter::once(&ROOT)
                .chain(over)
                .map(|source| crate::mounts::Mount {
                    source: (*source).into(),
                    target: TARGET.into(),
                    ..Default::default()
                })
                .collect();
            let file = a_file(&r.sy, &r.s, TARGET, &r.b);
            assert_eq!(file, want.then(|| format!("{TARGET}/x")), "{over:?}");
        }
    }

    /// The marks of a boot stage that ended over files copied by hand, and
    /// what a copy after that is told.
    #[test]
    fn a_backup_copied_by_hand_stays() {
        // autorewritten
        let r = Run::new("load-anew-by-hand");
        let settle = |s, found| settled(s, found, &r.m, &r.sy, &r.s);
        // Load made nothing there.
        assert_eq!(settle(Stage::Boot, true), []);
        for (marks, s, found, want) in [
            (&["due", "older a"][..], Stage::Mount, false, &[][..]),
            (&["older a"], Stage::Close, true, &["by-hand"]),
            (&["older a"], Stage::Boot, true, &["booted", "by-hand"]),
            (&["by-hand"], Stage::Boot, false, &["booted", "by-hand"]),
            (
                &["by-hand", "booted"],
                Stage::Close,
                false,
                &["booted", "by-hand"],
            ),
            (&["booted"], Stage::Close, false, &[]),
        ] {
            r.marked(marks);
            let marks = settle(s, found);
            assert_eq!(marks.len(), 1);
            assert!(marks[0].1.starts_with("disk vdb "));
            let lines: Vec<String> = named(&marks[0].1)
                .into_iter()
                .filter(|l| !l.starts_with("disk "))
                .collect();
            assert_eq!(lines, want, "{s:?} {found}");
        }

        let told = |args: &[&str]| -> Vec<String> {
            let all = copy_problems(&opts(args), &r.sy, &r.s, &r.m, &r.b);
            all.iter().map(|p| p.to_json().compact()).collect()
        };
        let repo = [
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--snapshot",
            "ab12",
        ];
        let want = |then: &str| {
            format!(
                r#"{{"code":"other_snapshot","text":"vda -> /dev/vdb: this session's load didn't copy the files that are there; a copy deletes nothing, so files of two backups might be there; if the backup was copied by hand, {then}; to start again, run --only partition with --erase /dev/vdb, which wipes it first","disk":"vda","target":"vdb","snapshot":null,"given":"ab12"}}"#
            )
        };
        r.marked(&["by-hand"]);
        let open = "go on with --only open, --only mount, --only boot, then --only close";
        assert_eq!(told(&repo), [want(open)]);
        assert_eq!(told(&[]).len(), 0);
        r.marked(&["by-hand", "booted"]);
        assert_eq!(told(&repo), [want("nothing is left to do")]);
        // Load's own copy is there.
        for (path, text) in status::disk_marks(status::COPIED, "snapshot ab12\n", &r.m, &r.sy, &r.s)
        {
            r.t.file(&path, text);
        }
        assert_eq!(told(&repo).len(), 0);
        let marks = settle(Stage::Boot, true);
        assert!(!marks[0].1.contains("by-hand") && !marks[0].1.contains("booted"));
    }

    /// A device that logs what is read of it, from which byte on and how much,
    /// and whose read number FAILS (from 0) fails.
    struct Logged {
        bytes: Vec<u8>,
        reads: std::cell::RefCell<Vec<(u64, usize)>>,
        fails: Option<usize>,
    }

    impl ByteSource for Logged {
        fn size(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
            // autorewritten
            let mut reads = self.reads.borrow_mut();
            reads.push((at, len));
            if self.fails == Some(reads.len() - 1) {
                return Vec::new();
            }
            let bytes = self
                .bytes
                .iter()
                .skip(usize::try_from(at).unwrap())
                .take(len);
            bytes.copied().collect()
        }
    }

    /// The parts are read in their order, a MiB at most at a time, as far as
    /// the device goes; no hash of what can't all be read, or of nothing.
    #[test]
    fn what_is_hashed() {
        // autorewritten
        const MIB: usize = 1 << 20;
        let dev = |fails| Logged {
            bytes: (0..=250).cycle().take(2 * MIB + 9).collect(),
            reads: std::cell::RefCell::default(),
            fails,
        };
        let parts = [(7, u64::MAX), (3 << 20, 5), (1, 0), (2, 3)];
        let whole = dev(None);
        let hash = [&whole.bytes[7..], &whole.bytes[2..5]].concat();
        let hash = crate::bytes::sha256_hex(&hash);
        assert_eq!(sha_of(&whole, &parts), Some(hash));
        let reads = [
            (7, MIB),
            (7 + MIB as u64, MIB),
            (7 + 2 * MIB as u64, 2),
            (2, 3),
        ];
        assert_eq!(*whole.reads.borrow(), reads);
        for n in 0..reads.len() {
            let d = dev(Some(n));
            assert_eq!(sha_of(&d, &parts), None);
            assert_eq!(*d.reads.borrow(), reads[..=n]);
        }
        assert_eq!(sha_of(&dev(None), &parts[1..3]), None);
    }

    /// Of a container its head from where its data starts, then the volumes
    /// that aren't all in that; of a node that can't be opened only that
    /// something is there.
    #[test]
    fn what_is_looked_at_of_a_container() {
        // autorewritten
        use crate::bytes::MemSource;
        const KIB: u64 = 1 << 10;
        SHORT_HEAD.set(Some(4 * KIB));
        let mut luks =
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", "");
        luks.resize(64 << 10, 5);
        let from = DATA as u64;
        for (img, from) in [(luks, 0), (member("a"), from)] {
            let volumes = [
                (from + 3 * KIB, 2 * KIB),
                (from + KIB, 3 * KIB),
                (from.saturating_sub(KIB), KIB),
                (from + 6 * KIB, 1),
            ];
            let dev = MemSource(img);
            let (_, _, sha) = held_by(&dev, &volumes).unwrap();
            let mut parts = vec![(from, 4 * KIB), volumes[0], volumes[2], volumes[3]];
            if from == 0 {
                parts.remove(2);
            }
            assert!(sha.is_some());
            assert_eq!(sha, sha_of(&dev, &parts), "{from}");
        }
        SHORT_HEAD.set(None);

        let t = Tree::new("load-anew-unreadable");
        t.symlink("/dev/vdb1", "/nowhere");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(
            found(&s, None, "/dev/vdb1", &[]).unwrap().kind,
            "unreadable"
        );
    }

    /// Where a part of what is on vda2 is there, by what the dump says vda2
    /// holds.  None: load can't tell, or the numbers go too far.
    #[test]
    fn where_a_part_is_below() {
        // autorewritten
        let luks = |offset: &str| {
            format!(
                r#"{{"type": "crypto_LUKS", "data_offset_bytes": 3, "segments": {{"0": {{"offset": {offset}}}}}}}"#
            )
        };
        let raid = |level: &str, more: &str| {
            format!(
                r#"{{"type": "linux_raid_member", "level": "{level}", "data_offset_bytes": 100, "raid_disks": 4, "layout": 258{more}}}"#
            )
        };
        let chunk = r#", "chunk_size": 10"#;
        let max = u64::MAX;
        for (content, part, want) in [
            ("null".to_string(), (5, 6), Some((5, 6))),
            (luks(r#""0x10""#), (5, 6), Some((21, 6))),
            (luks("16"), (5, 6), Some((21, 6))),
            (luks("null"), (5, 6), Some((8, 6))),
            (luks("16"), (max, 6), None),
            (raid("raid1", ""), (5, 6), Some((105, 6))),
            (raid("raid5", ""), (5, 6), None),
            (raid("raid5", r#", "chunk_size": 0"#), (5, 6), None),
            (raid("raid5", chunk), (29, 1), Some((100, 10))),
            (raid("raid5", chunk), (29, 2), Some((100, 20))),
            (raid("raid5", chunk), (30, 30), Some((110, 10))),
            (raid("raid5", chunk), (0, 0), None),
            (raid("raid5", chunk), (max, 1), None),
            (raid("raid10", chunk), (20, 20), Some((110, 10))),
            // (A member of it says no size.)
            (raid("raid0", chunk), (0, 1), None),
            (r#"{"type": "LVM2_member"}"#.into(), (5, 6), None),
            ("{}".into(), (5, 6), None),
        ] {
            let lay = array_of_four(|i, c| {
                if i == 0 {
                    *c = crate::json::parse(&content).unwrap();
                }
            });
            assert_eq!(below(&lay, "md0", "vda2", part), want, "{content} {part:?}");
        }
    }
}
