//! Whether the files may not fit on the file systems that the layout has: from the
//! records alone only that they may not.  docs/design/mondo-layout.md, "Room".

use super::assemble;
use super::btrfs;
use super::facts::Facts;
use super::left;
use super::make::{Words, Work};
use super::show::size;
use super::{Answers, OpenKind, Whence};
use crate::json::{Obj, Value};
use crate::render::plain;
use crate::room::{BTRFS, Fits, Holds, Need, PER_SET, Volume, on, rough};

const GIB: u64 = 1 << 30;

/// A file system of the layout that files go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// As fstab has it: `/boot`.
    pub at: String,
    /// Where it is mounted besides.
    pub also: Vec<String>,
    /// `ext4 on data/root`.
    pub called: String,
    pub volume: Volume,
    /// What it holds with nothing on it, or nearly.
    pub holds: Holds,
    /// What was in use during the backup, by Mondo's log.
    pub used: Option<u64>,
    /// What makes it larger on a larger disk, for bko-holt's `--fit`:
    /// `vda=fill-lv`.
    pub fit: Option<String>,
}

/// Why the files can need more room than they took.
pub(crate) const WHY: &str = "a file with several names (hard links) comes back as one file for each of \
                       Mondo's sets that has a name of it";

/// What the files of a backup take on a file system of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub place: Place,
    pub need: Need,
}

impl Fill {
    pub fn fits(&self) -> Fits {
        self.need.fits(self.place.holds)
    }

    /// One line for the user.
    pub fn text(&self) -> String {
        // autorewritten
        let (need, holds) = (self.need, self.place.holds);
        let most = if need.by_most(holds) {
            let most = size(need.most);
            format!(", and up to {most} with their directories and attributes")
        } else {
            String::new()
        };
        let inodes = if need.fits_files(holds) == Fits::Yes {
            String::new()
        } else {
            format!(
                ".  They are {} files, directories and links, and it has about {} inodes",
                need.files, holds.files
            )
        };
        let fits = match self.fits() {
            Fits::Yes => "they fit",
            Fits::Unsure if self.place.volume.is_btrfs() => {
                "whether they fit can't be told beforehand"
            }
            Fits::Unsure => "that is too close to say whether they fit",
            Fits::No => "they don't fit",
        };
        format!(
            "{}: the files take about {}{most}, and it holds {}{inodes}: {fits}",
            self.place.named(),
            size(need.likely),
            size(holds.bytes)
        )
    }

    /// What to do where it isn't certain that they fit.
    pub fn remedy(&self) -> Option<String> {
        // autorewritten
        let (place, need) = (&self.place, self.need);
        // No larger disk helps against these, so they come first.
        if need.fits_files(place.holds) != Fits::Yes {
            return Some(more_inodes(&place.mounted(), need.files));
        }
        if self.fits() == Fits::Yes {
            return None;
        }
        let gain = gain(need, place.holds.bytes, &place.volume);
        Some(place.remedy(Some(gain)))
    }

    pub fn json(&self) -> Value {
        // autorewritten
        let (place, need, holds) = (&self.place, self.need, self.place.holds);
        let fits = match self.fits() {
            Fits::Yes => "yes",
            Fits::Unsure => "unsure",
            Fits::No => "no",
        };
        Obj::new()
            .set("mounted_at", place.at.as_str())
            .set("also_mounted_at", place.also.clone())
            .set("on", place.called.as_str())
            .set("needs_bytes", need.likely)
            .set("needs_at_least_bytes", need.least)
            .set("needs_at_most_bytes", need.most)
            .set("holds_bytes", holds.bytes)
            .set("needs_inodes", need.files)
            // `u64::MAX` is no limit, or none that is known.
            .set("holds_inodes", Some(holds.files).filter(|n| *n != u64::MAX))
            .set("fits", fits)
            .set("fit", place.fit.as_deref())
            .set("remedy", self.remedy())
            .build()
    }
}

impl Place {
    /// `/ (ext4 on data/root)`.
    pub fn named(&self) -> String {
        format!("{} ({})", self.mounted(), plain(&self.called))
    }

    /// `/`, or `/ and /srv`.
    fn mounted(&self) -> String {
        let all = std::iter::once(&self.at).chain(&self.also);
        let all: Vec<String> = all.map(|at| plain(at)).collect();
        all.join(" and ")
    }

    /// What helps where the files don't fit; GAIN is how much larger the disk has to
    /// be, where that is known.
    pub fn remedy(&self, gain: Option<u64>) -> String {
        // autorewritten
        let at = self.mounted();
        let Some(fit) = &self.fit else {
            return format!(
                "a larger disk alone doesn't help {at}: bko-mondo knows no `--fit` that makes it \
                 larger.  The files can be restored by themselves: mount a larger, empty file \
                 system, and give its mount point to `bko-mondo unpack --target DIR`, without \
                 --layout"
            );
        };
        let disk = match gain.map(size) {
            Some(gain) => format!("a disk that is at least {gain} larger than the old one"),
            None => "a larger disk".into(),
        };
        format!(
            "restore onto {disk}, with `--fit {}` in each `bko-holt load` command: {at} gets the \
             new room",
            plain(fit)
        )
    }
}

/// What helps where the file system at AT has too few inodes for so many FILES.  With the
/// number that a layout has it is made on a larger disk too (`ext_resized` in
/// holt/src/load/fit.rs).
pub fn more_inodes(at: &str, files: u64) -> String {
    let n = files.saturating_add(files / 10);
    format!(
        "a larger disk alone doesn't help: {at} needs a file system with more inodes.  The files \
         can be restored by themselves: make a file system that is large enough and has at least \
         {n} inodes (for ext4 `mkfs.ext4 -N {n}`), mount it, and give its mount point to \
         `bko-mondo unpack --target DIR`, without --layout"
    )
}

/// How much larger a disk has to be for NEED on a file system that holds HOLDS: with
/// something to spare, in whole GiB.  V is that file system.
pub fn gain(need: Need, holds: u64, v: &Volume) -> u64 {
    let need = need.most.max(need.likely);
    let lacks = need.saturating_sub(holds);
    // The new room is a file system's too, and it isn't to be full at once.
    let share = if v.is_btrfs() { 7 } else { 20 };
    let spare = lacks / share + need / 100 * 4;
    lacks.saturating_add(spare).div_ceil(GIB).max(1) * GIB
}

/// The file systems of LAYOUT that fstab mounts, or that were mounted by hand, the root
/// first.
pub fn places(facts: &Facts, layout: &Value) -> Vec<Place> {
    // autorewritten
    let by_hand = layout.arr_at(&["storage", "backup_sources"]).iter();
    let by_hand = by_hand.map(|s| (s.get_str("path"), s.get_str("device")));
    let fstab = layout.arr_at(&["storage", "fstab"]).iter();
    let fstab = fstab.filter(|l| !btrfs::passed_over(layout, l));
    let fstab = fstab.map(|l| (l.get_str("file"), l.get_str("resolves_to")));
    // The later ones first: of two on one place the later one is what is seen.
    let mut all: Vec<(&str, &str, Place)> = by_hand
        .chain(fstab)
        .rev()
        .filter_map(|(at, device)| {
            let (at, device) = (at.filter(|at| at.starts_with('/'))?, device?);
            let place = place(facts, layout, device, at)?;
            Some((at.trim_matches('/'), device, place))
        })
        .collect();
    all.sort_by_key(|(at, ..)| *at);
    all.dedup_by_key(|(at, ..)| *at);
    // One that is mounted twice has its room once.
    let mut each: Vec<(&str, Place)> = Vec::new();
    for (_, device, p) in all {
        if let Some((_, first)) = each.iter_mut().find(|(d, _)| *d == device) {
            first.also.push(p.at);
            first.volume.at.extend(p.volume.at);
        } else {
            each.push((device, p));
        }
    }
    each.into_iter().map(|(_, p)| p).collect()
}

/// The file system on the device NAME, mounted at AT.
fn place(facts: &Facts, layout: &Value, name: &str, at: &str) -> Option<Place> {
    // autorewritten
    let (device, bytes) = device(layout, name)?;
    let content = device.get("content")?;
    let kind = content.get_str("type")?;
    let on = match (device.str_at(&["dm", "vg"]), device.str_at(&["dm", "lv"])) {
        (Some(vg), Some(lv)) => format!("{vg}/{lv}"),
        _ => name.into(),
    };
    // A btrfs that writes its data twice has half the room.
    let bytes = bytes / copies(layout, content);
    let (total, used) = by_df(facts, at, bytes).unzip();
    let volume = volume_of(kind, content, at);
    let most = if volume.is_btrfs() {
        u64::MAX
    } else {
        total.unwrap_or(bytes)
    };
    let (files, most_files) = inodes_of(kind, content, bytes);
    Some(Place {
        at: at.into(),
        also: Vec::new(),
        called: format!("{kind} on {on}"),
        holds: Holds {
            bytes: new_holds(&volume, content, bytes, total),
            most,
            files,
            most_files,
        },
        volume,
        used,
        fit: fit(layout, name, at),
    })
}

/// What the file system at AT had in all, and what was in use, by the last sound row that
/// `df` has of it.  `None` too where it can't be of a device of so many BYTES.
fn by_df(facts: &Facts, at: &str, bytes: u64) -> Option<(u64, u64)> {
    let mut rows = facts.df.here()?.iter();
    let row = rows.rfind(|r| r.target == at && r.used <= r.total)?;
    let [total, used] = [row.total, row.used].map(|kib| kib.saturating_mul(1024));
    // `df` can't be of a file system that the user gave another size.  What it leaves
    // out are the file system's own tables, at most a tenth or so.
    let possible = bytes / 100 * 85..=bytes;
    possible.contains(&total).then_some((total, used))
}

/// The partition or the volume NAME, and its size.
fn device<'a>(layout: &'a Value, name: &str) -> Option<(&'a Value, u64)> {
    // autorewritten
    if let Some(volume) = by_name(layout.arr_at(&["storage", "dm_devices"]), name) {
        return Some((volume, volume.get_u64("size_bytes")?));
    }
    let mut disks = layout.arr_at(&["storage", "disks"]).iter();
    disks.find_map(|disk| {
        let part = by_name(disk.arr_at(&["partitions"]), name)?;
        let sector = disk.get_u64("logical_sector_size")?;
        Some((part, part.get_u64("sectors")?.checked_mul(sector)?))
    })
}

/// The first of ALL that has this NAME.
fn by_name<'a>(all: &'a [Value], name: &str) -> Option<&'a Value> {
    all.iter().find(|v| v.get_str("name") == Some(name))
}

/// How often the file system with CONTENT writes the data of a file.
fn copies(layout: &Value, content: &Value) -> u64 {
    // autorewritten
    let Some(uuid) = content.get_str("uuid") else {
        return 1;
    };
    let mut all = layout.arr_at(&["storage", "btrfs"]).iter();
    let own = all.find(|b| b.get_str("uuid") == Some(uuid));
    let data = own.map_or(&[][..], |b| b.arr_at(&["allocation_profiles", "data"]));
    if data.iter().any(|p| p.as_str() == Some("dup")) {
        2
    } else {
        1
    }
}

const MIB: u64 = 1 << 20;
const TIB: u64 = 1 << 40;

/// The file system CONTENT of a KIND, mounted at AT.
fn volume_of(kind: &str, content: &Value, at: &str) -> Volume {
    // autorewritten
    let cluster = content.get_u64("sectors_per_cluster");
    let cluster = cluster.map(|n| n.saturating_mul(512));
    let block = content.get_u64("block_size").or(cluster).unwrap_or(4096);
    let inode = content.get_u64("inode_size");
    let features = content.arr_at(&["features"]).iter();
    let features: Vec<&str> = features.filter_map(Value::as_str).collect();
    // An older ext4 can be without extents, as ext3 is.
    let old_ext4 = kind == "ext4" && !features.is_empty() && !features.contains(&"extent");
    let usual = Volume::new(kind, block);
    Volume {
        at: vec![at.trim_matches('/').as_bytes().to_vec()],
        inode: inode.unwrap_or(usual.inode),
        inode_least: inode.unwrap_or(usual.inode_least),
        packs: features.contains(&"inline_data"),
        map: usual.map || old_ext4,
        ..usual
    }
}

/// How many files and directories fit on a file system of a KIND with CONTENT, on a device
/// of so many BYTES: for certain, and at most.
fn inodes_of(kind: &str, content: &Value, bytes: u64) -> (u64, u64) {
    // autorewritten
    // An ext has up to 11 of its own, and lost+found.
    const OWN: u64 = 12;
    match (kind, content.get_u64("inodes")) {
        // mke2fs rounds up to what fills blocks.
        ("ext2" | "ext3" | "ext4", Some(n)) => (n.saturating_sub(OWN), n.saturating_add(n / 50)),
        ("ext2" | "ext3" | "ext4", None) => {
            // In each group mke2fs rounds down.
            let n = usual_inodes(bytes);
            ((n - n / 100).saturating_sub(OWN), u64::MAX)
        }
        // No more than a share of its room, which mkfs.xfs takes by the size.
        ("xfs", _) => {
            let percent = if bytes < TIB {
                25
            } else if bytes < 50 * TIB {
                5
            } else {
                1
            };
            let inode = content.get_u64("inode_size").unwrap_or(512).max(1);
            (bytes / 100 * percent / inode, u64::MAX)
        }
        _ => (u64::MAX, u64::MAX),
    }
}

/// How many inodes mke2fs makes on a device of so many BYTES, by the shares that its own
/// mke2fs.conf has.
fn usual_inodes(bytes: u64) -> u64 {
    // autorewritten
    let bytes_for_each = if bytes < 512 * MIB {
        4 << 10
    } else if bytes < 4 * TIB {
        16 << 10
    } else if bytes < 16 * TIB {
        32 << 10
    } else {
        64 << 10
    };
    bytes / bytes_for_each
}

/// How many blocks mke2fs takes for the journal of a file system of so many BLOCKS
/// (`ext2fs_default_journal_size`).
fn journal(blocks: u64) -> u64 {
    // autorewritten
    // Both in units of 1024 blocks.
    let units = match blocks / 1024 {
        0..2 => 0,
        2..32 => 1,
        32..256 => 4,
        256..512 => 8,
        512..4096 => 16,
        4096..8192 => 32,
        8192..16_384 => 64,
        16_384..32_768 => 128,
        _ => 256,
    };
    units * 1024
}

/// What the file system V with CONTENT has for files when it is new, on a device of so
/// many BYTES: at least.  TOTAL is what `df` said that the old one had in all.  The new
/// one can have less: a newer mkfs makes a larger journal or log.
fn new_holds(v: &Volume, content: &Value, bytes: u64, total: Option<u64>) -> u64 {
    // autorewritten
    match v.kind.as_str() {
        "ext2" | "ext3" | "ext4" => ext_holds(v, content, bytes, total),
        "xfs" => xfs_holds(v.block, bytes, total),
        "f2fs" => f2fs_holds(bytes, total),
        "btrfs" | "nilfs2" => {
            let all = total.unwrap_or(bytes);
            all.saturating_sub(v.kept(all))
        }
        // FAT has its root among the data.
        _ => total.unwrap_or(bytes / 100 * 98).saturating_sub(v.block),
    }
}

fn ext_holds(v: &Volume, content: &Value, bytes: u64, total: Option<u64>) -> u64 {
    // autorewritten
    let features = content.arr_at(&["features"]);
    // Where nobody says what it has, only an ext2 is without a journal.
    let journals = if features.is_empty() {
        v.kind != "ext2"
    } else {
        features.iter().any(|f| f.as_str() == Some("has_journal"))
    };
    let journal = if journals {
        journal(bytes / v.block).saturating_mul(v.block)
    } else {
        0
    };
    let inodes = content.get_u64("inodes");
    let inodes = inodes.unwrap_or_else(|| usual_inodes(bytes));
    let all = bytes
        .saturating_sub(journal)
        .saturating_sub(inodes.saturating_mul(v.inode));
    // Where `df` doesn't help: its maps, and the room for them to grow.
    let less = all.saturating_sub(bytes / 100 + MIB);
    let all = total.filter(|t| *t <= all).unwrap_or(less);
    // lost+found; and with extents it keeps some from root too, and doesn't say so.
    let kept = if v.map {
        MIB
    } else {
        v.block.saturating_mul(4096)
    };
    all - kept.min(all / 50)
}

fn xfs_holds(block: u64, bytes: u64, total: Option<u64>) -> u64 {
    // autorewritten
    // Of the log `df` never tells.
    let log = (bytes / 2048).max(64 * MIB).max(block.saturating_mul(2660));
    let all = bytes.saturating_sub(log);
    let all = total.map_or(all, |t| t.min(all));
    // For its trees it keeps 2 % with blocks of 4 KiB, and more with smaller ones.
    let per_mille = (84_000 / block).max(13);
    let trees = (all / 1000).saturating_mul(per_mille);
    // And some so that it can write when it is full.
    let full = block.saturating_mul(8192).min(all / 20) + 5 * MIB;
    all.saturating_sub(trees).saturating_sub(full)
}

/// From knowledge of mkfs.f2fs: it looks for the smallest number of segments that its
/// cleaner can do with, and has tables besides.  `df` counts all of that as room, and as
/// used.
fn f2fs_holds(bytes: u64, total: Option<u64>) -> u64 {
    const SEGMENT: u64 = 2 * MIB;
    let segments = bytes / SEGMENT;
    let cleaner = ((2 * segments).isqrt() + 16) * SEGMENT;
    let tables = bytes / 100 * 3;
    let all = total.unwrap_or(bytes);
    all.saturating_sub(cleaner).saturating_sub(tables)
}

/// The words for bko-holt's `--fit` that make the file system on the device NAME,
/// mounted at AT, larger on a larger disk: `fit::one_raw` and `fit::pick_lv` in
/// holt/src/load/fit.rs.  `None`: there are none, or it isn't certain.
fn fit(layout: &Value, name: &str, at: &str) -> Option<String> {
    // autorewritten
    let (device, bytes) = device(layout, name)?;
    let content = device.get("content")?;
    // It makes these larger, and the first ones only where they fill their device.
    let grows = match content.get_str("type")? {
        "ext2" | "ext3" | "ext4" | "xfs" => {
            let blocks = content.get_u64("blocks")?;
            blocks.checked_mul(content.get_u64("block_size")?)? == bytes
        }
        "btrfs" | "f2fs" | "nilfs2" => true,
        _ => false,
    };
    if !grows {
        return None;
    }
    let Some(dm) = device.get("dm") else {
        return Some(format!("{}=fill", filled_disk(layout, name)?));
    };
    // Of a group on that partition alone, the volume at `/`.
    let [part] = device.arr_at(&["slaves"]) else {
        return None;
    };
    let disk = filled_disk(layout, part.as_str()?)?;
    let groups = layout.arr_at(&["storage", "lvm", "volume_groups"]);
    let group = by_name(groups, dm.get_str("vg")?)?;
    let one_pv = group.arr_at(&["physical_volumes"]).len() == 1;
    let grows = at == "/" && one_pv && can_grow(group, dm.get_str("lv")?);
    grows.then(|| format!("{disk}=fill-lv"))
}

/// The disk that has the partition PART, if that takes the new room of a larger one: the
/// largest partition alone changes.
fn filled_disk<'a>(layout: &'a Value, part: &str) -> Option<&'a str> {
    // autorewritten
    let mut disks = layout.arr_at(&["storage", "disks"]).iter();
    let disk = disks.find(|d| by_name(d.arr_at(&["partitions"]), part).is_some())?;
    let parts = disk.arr_at(&["partitions"]);
    let sectors = |p: &Value| p.get_u64("sectors").unwrap_or(0);
    let most = parts.iter().map(sectors).max()?;
    let mut largest = parts.iter().filter(|p| sectors(p) == most);
    let alone = largest.next()?.get_str("name") == Some(part) && largest.next().is_none();
    // An extended partition isn't moved, nor what is in it.
    let extended = |p: &Value| matches!(p.get_str("type"), Some("0x05" | "0x0f" | "0x85"));
    if alone && !parts.iter().any(extended) {
        disk.get_str("name")
    } else {
        None
    }
}

/// Whether the volume LV of GROUP is in one piece after the other, and no snapshot has to
/// do with it.
fn can_grow(group: &Value, lv: &str) -> bool {
    // autorewritten
    let volumes = group.arr_at(&["logical_volumes"]);
    let own = by_name(volumes, lv).map_or(&[][..], |v| v.arr_at(&["segments"]));
    let linear = |s: &Value| {
        s.get_str("type") == Some("striped") && s.get_u64("stripe_count").unwrap_or(1) == 1
    };
    let of_snapshot = |s: &Value| {
        s.get_str("type") == Some("snapshot")
            && [s.get_str("origin"), s.get_str("cow_store")].contains(&Some(lv))
    };
    let mut all = volumes.iter().flat_map(|v| v.arr_at(&["segments"]));
    !own.is_empty() && own.iter().all(linear) && !all.any(of_snapshot)
}

/// The open point's code, which `run` looks for.
pub(super) const CODE: &str = "may_not_fit";

/// Warns where the files may not fit, by a rough count.
pub(super) fn plan(work: &mut Work<'_>, layout: &mut Value, answers: &Answers) {
    // autorewritten
    let names = &work.facts.names;
    let places = places(work.facts, layout);
    let volumes: Vec<&Volume> = places.iter().map(|p| &p.volume).collect();
    let needs = rough(names, &volumes);
    let short: Vec<(&Place, u64)> = places
        .iter()
        .zip(needs)
        .filter(|(p, need)| *need > p.holds.bytes)
        .collect();
    if short.is_empty() {
        return;
    }

    let all: Vec<String> = short.iter().map(|(p, need)| too_small(p, *need)).collect();
    let what = format!(
        "the files may not fit on {}",
        all.join(".  And they may not fit on ")
    );

    let mut why = WHY.to_string();
    // On which of them the files of a mounted image come to lie.
    let place_of = |dir: &str| {
        let i = on(volumes.iter().copied(), dir.trim_matches('/').as_bytes())?;
        places.get(i)
    };
    let images = left::images_with_files(work.facts);
    let mut with_images = images.iter().filter_map(|(dir, _)| place_of(dir));
    if with_images.any(|p| short.iter().any(|(s, _)| *s == p)) {
        why += ".  And what was in a mounted image, as a snap is one, comes back as files beside \
                the image";
    }
    // The last one can be small, and is in none of the counts.
    let sets = names.sets.values().sum::<u64>() + 1;
    let each = size(PER_SET);
    why += &format!(".  There are {sets} sets, and most hold about {each} each");
    if short.iter().any(|(p, _)| p.volume.is_btrfs()) {
        why += &format!(".  But {BTRFS}");
    }

    let mut remedies: Vec<String> = short.iter().map(|(p, _)| p.remedy(None)).collect();
    remedies.dedup();
    let risk = format!(
        "`unpack` stops for want of room, with the disks already erased.  Before that, \
         `bko-mondo check --layout FILE` counts how much room the files need: it reads the \
         whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, {}",
        remedies.join(".  And ")
    );

    work.marks.open(
        CODE,
        OpenKind::Possible,
        Vec::new(),
        (Whence::Derived, "the number of sets"),
        Words {
            what,
            why,
            risk,
            ..Words::default()
        },
    );
    assemble::opened(layout, work, answers);
}

/// `/ (ext4 on vda2).  It holds ...`: a place that may be too small for so much NEED.
fn too_small(p: &Place, need: u64) -> String {
    // autorewritten
    let holds = size(p.holds.bytes);
    let holds = match p.used {
        Some(used) => format!("{holds}, of which {} were in use", size(used)),
        None => format!("about {holds}"),
    };
    format!(
        "{}.  It holds {holds}, and restored they may take about {}",
        p.named(),
        size(need)
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testing::*;
    use super::super::{Found, gather::fixture};
    use super::*;

    const MIB: u64 = 1 << 20;
    const TIB: u64 = 1 << 40;
    const EXT4: &str = r#"{"type": "ext4"}"#;

    /// The real backup NAME.
    fn real(name: &str) -> Facts {
        super::super::facts::read(&fixture::load(name))
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    /// The open point of F, its text and what it leads to.
    fn point(f: &Facts) -> Option<(String, String)> {
        let v = made(f, &[]);
        let mut open = v.arr_at(&["mondo", "open"]).iter();
        let o = open.find(|o| o.get_str("code") == Some(CODE))?;
        let get = |k| o.get_str(k).unwrap().to_string();
        Some((get("what"), get("risk")))
    }

    fn sets(f: &mut Facts, dir: &str, n: u64) {
        f.names.sets.insert(vec![dir.into()], n);
    }

    /// The one of ALL that is mounted at AT.
    fn of<'a>(all: &'a [Place], at: &str) -> &'a Place {
        all.iter().find(|p| p.at == at).unwrap()
    }

    /// What F's layout has at `/`.
    fn root(f: &Facts) -> Place {
        of(&places(f, &made(f, &[])), "/").clone()
    }

    /// V's value at the JSON pointer PATH, to change it.
    fn at_mut<'a>(v: &'a mut Value, path: &str) -> &'a mut Value {
        let steps: Vec<&str> = path.split('/').skip(1).collect();
        v.at_mut(&steps).unwrap()
    }

    /// Adds ONE to the list that V has at PATH.
    fn push(v: &mut Value, path: &str, one: Value) {
        at_mut(v, path).as_array_mut().unwrap().push(one);
    }

    /// `vda1` and `vda2`, of 10000 MiB each and with CONTENT, and what is mounted of them:
    /// fstab's lines and what the user mounted by hand, each as (AT, DEVICE).
    fn two(content: &str, fstab: &[(&str, &str)], by_hand: &[(&str, &str)]) -> Value {
        // autorewritten
        let part =
            |n| format!(r#"{{"name": "vda{n}", "sectors": 20480000, "content": {content}}}"#);
        let list = |all: &[(&str, &str)], keys: [&str; 2]| {
            let one = |(at, device): &(&str, &str)| {
                Obj::new().set(keys[0], *at).set(keys[1], *device).build()
            };
            Value::Arr(all.iter().map(one).collect())
        };
        let disks = format!(
            r#"[{{"name": "vda", "logical_sector_size": 512, "partitions": [{}, {}]}}]"#,
            part(1),
            part(2)
        );
        let storage = Obj::new()
            .set("disks", json(&disks))
            .set("fstab", list(fstab, ["file", "resolves_to"]))
            .set("backup_sources", list(by_hand, ["path", "device"]));
        Obj::new().set("storage", storage).build()
    }

    // What is said of one file system.

    /// What the restored elementary8 had, by its record: all, and the files alone.  And
    /// two that never were.
    #[test]
    fn how_full_it_gets_is_told_with_what_to_do() {
        // autorewritten
        let place = root(&real("elementary8"));
        let fill = |likely, least| Fill {
            place: place.clone(),
            need: Need {
                likely,
                least,
                most: likely,
                ..Need::default()
            },
        };
        for (likely, least, text, fits) in [
            (
                13_396_553_728,
                13_247_111_168,
                "12.5 GiB, and it holds 11.4 GiB: they don't fit",
                "no",
            ),
            (
                12_000_000_000,
                12_000_000_000,
                "11.2 GiB, and it holds 11.4 GiB: that is too close to say whether they fit",
                "unsure",
            ),
            (
                11_000_000_000,
                11_000_000_000,
                "10.2 GiB, and it holds 11.4 GiB: they fit",
                "yes",
            ),
        ] {
            let f = fill(likely, least);
            let start = "/ (ext4 on data/root): the files take about ";
            assert_eq!(f.text(), format!("{start}{text}"));
            assert_eq!(f.remedy().is_some(), fits != "yes");
            let doc = f.json();
            assert_eq!(doc.get_str("fits"), Some(fits));
            assert_eq!(doc.get_u64("needs_bytes"), Some(likely));
            assert_eq!(doc.get_u64("needs_at_least_bytes"), Some(least));
            assert_eq!(doc.get_u64("holds_bytes"), Some(12_263_636_992));
            assert_eq!(doc.get_str("mounted_at"), Some("/"));
            assert_eq!(doc.get_str("fit"), Some("vda=fill-lv"));
            assert_eq!(doc.get_str("remedy"), f.remedy().as_deref());
        }
        let want = "restore onto a disk that is at least 2 GiB larger than the old one, with `--fit \
                    vda=fill-lv` in each `bko-holt load` command: / gets the new room";
        assert_eq!(fill(13_396_553_728, 13_247_111_168).remedy().unwrap(), want);
    }

    /// Where only what directories and attributes can take is too much, and where the
    /// inodes are.
    #[test]
    fn what_else_can_be_too_little_is_told_too() {
        // autorewritten
        let place = root(&real("elementary8"));
        let files = place.holds.files;
        let need = Need {
            likely: 11_000_000_000,
            least: 11_000_000_000,
            most: 12_000_000_000,
            files,
            least_files: files,
        };
        let fill = |need| Fill {
            place: place.clone(),
            need,
        };
        let close = fill(need);
        let text = "/ (ext4 on data/root): the files take about 10.2 GiB, and up to 11.2 GiB \
                    with their directories and attributes, and it holds 11.4 GiB: that is too \
                    close to say whether they fit";
        assert_eq!(close.text(), text);
        assert!(close.remedy().unwrap().contains("at least 1 GiB"));
        let doc = close.json();
        assert_eq!(doc.get_u64("needs_at_most_bytes"), Some(12_000_000_000));
        assert_eq!(doc.get_u64("needs_inodes"), Some(files));
        assert_eq!(doc.get_u64("holds_inodes"), Some(files));

        // One more is too close, and so many more are too many.
        let with = |files| {
            fill(Need {
                files,
                least_files: files,
                most: need.likely,
                ..need
            })
        };
        assert_eq!(with(files).fits(), Fits::Yes);
        for (more, fits, end) in [
            (
                files + 1,
                Fits::Unsure,
                "that is too close to say whether they fit",
            ),
            (place.holds.most_files + 1, Fits::No, "they don't fit"),
        ] {
            let fill = with(more);
            assert_eq!(fill.fits(), fits);
            let want = format!(
                "/ (ext4 on data/root): the files take about 10.2 GiB, and it holds 11.4 GiB.  \
                 They are {more} files, directories and links, and it has about {files} inodes: \
                 {end}"
            );
            assert_eq!(fill.text(), want);
            assert_eq!(fill.remedy(), Some(more_inodes("/", more)));
        }
        // They come first, also where the bytes don't fit.
        let both = fill(Need {
            likely: TIB,
            least: TIB,
            files: files + 1,
            ..need
        });
        assert_eq!(both.remedy(), Some(more_inodes("/", files + 1)));
    }

    /// A name can come from the backup: a line for the user has nothing in it that moves the
    /// cursor.  The JSON has it as it is, and every key even where there is no value.
    #[test]
    fn odd_names_are_plain_in_the_text_and_whole_in_the_json() {
        // autorewritten
        let holds = Holds {
            bytes: 0,
            most: u64::MAX,
            files: u64::MAX,
            most_files: u64::MAX,
        };
        let mut place = Place {
            at: "/a\tb".into(),
            also: vec!["/c\td".into()],
            called: "ext4 on e\tf".into(),
            volume: Volume::new("ext4", 4096),
            holds,
            used: None,
            fit: Some("g\th=fill".into()),
        };
        assert_eq!(place.named(), "/a?b and /c?d (ext4 on e?f)");
        let want = "restore onto a larger disk, with `--fit g?h=fill` in each `bko-holt load` \
                    command: /a?b and /c?d gets the new room";
        assert_eq!(place.remedy(None), want);
        let doc = |place: &Place| {
            let need = Need::default();
            let place = place.clone();
            Fill { place, need }.json().compact()
        };
        let want = json(
            r#"{"mounted_at": "/a\tb", "also_mounted_at": ["/c\td"], "on": "ext4 on e\tf",
                "needs_bytes": 0, "needs_at_least_bytes": 0, "needs_at_most_bytes": 0,
                "holds_bytes": 0, "needs_inodes": 0, "holds_inodes": null, "fits": "yes",
                "fit": "g\th=fill", "remedy": null}"#,
        );
        assert_eq!(doc(&place), want.compact());
        place.fit = None;
        assert!(json(&doc(&place)).get("fit").unwrap().is_null());
        let want = "a larger disk alone doesn't help /a?b and /c?d: bko-mondo knows no `--fit` that \
                    makes it larger.  The files can be restored by themselves: mount a larger, \
                    empty file system, and give its mount point to `bko-mondo unpack --target \
                    DIR`, without --layout";
        assert_eq!(place.remedy(Some(GIB)), want);
    }

    #[test]
    fn a_tenth_more_inodes_than_files_are_asked_for() {
        let want = "a larger disk alone doesn't help: /srv needs a file system with more inodes.  \
                    The files can be restored by themselves: make a file system that is large \
                    enough and has at least 1100 inodes (for ext4 `mkfs.ext4 -N 1100`), mount it, \
                    and give its mount point to `bko-mondo unpack --target DIR`, without --layout";
        assert_eq!(more_inodes("/srv", 1000), want);
        assert!(more_inodes("/", u64::MAX).contains(&format!("-N {}`", u64::MAX)));
    }

    #[test]
    fn a_disk_that_is_larger_by_the_gain_is_enough() {
        // autorewritten
        let need = |likely| Need {
            likely,
            least: likely,
            most: likely + likely / 50,
            ..Need::default()
        };
        let (ext4, btrfs) = (Volume::new("ext4", 4096), Volume::new("btrfs", 4096));
        // Of elementary8.
        assert_eq!(gain(need(13_396_553_728), 12_263_636_992, &ext4), 2 * GIB);
        for likely in [1, GIB, 50 * GIB - 1, 50 * GIB, 7000 * GIB + 5] {
            for old in [likely, likely - likely / 7, likely / 3] {
                // Of new room the file system takes some for itself.
                let new = old + gain(need(likely), old, &ext4) / 1000 * 984;
                // A btrfs keeps an eighth of it.
                let more = gain(need(likely), old, &btrfs);
                let on_btrfs = old + more - btrfs.kept(more);
                for (bytes, most) in [(new, new), (on_btrfs, u64::MAX)] {
                    let holds = Holds {
                        bytes,
                        most,
                        files: 0,
                        most_files: 0,
                    };
                    assert_eq!(need(likely).fits(holds), Fits::Yes, "{likely} {holds:?}");
                }
            }
        }
        // Even for nothing it is one GiB, and what is likely counts where it is more.
        assert_eq!(gain(Need::default(), 0, &ext4), GIB);
        let likely = Need {
            likely: 100 * GIB,
            ..Need::default()
        };
        // 100, a 20th or a 7th of them, and 4 % of the whole.
        assert_eq!(gain(likely, 0, &ext4), 109 * GIB);
        assert_eq!(gain(likely, 0, &btrfs), 119 * GIB);
    }

    // Which there are.

    #[test]
    fn of_two_on_one_place_the_later_one_is_seen() {
        // autorewritten
        let on = |fstab: &[(&str, &str)], by_hand: &[(&str, &str)]| -> Vec<String> {
            let all = places(&Facts::default(), &two(EXT4, fstab, by_hand));
            all.iter().map(Place::named).collect()
        };
        let (first, second) = (["/srv (ext4 on vda1)"], ["/srv (ext4 on vda2)"]);
        assert_eq!(on(&[("/srv", "vda1"), ("/srv", "vda2")], &[]), second);
        assert_eq!(on(&[("/srv", "vda2"), ("/srv", "vda1")], &[]), first);
        // fstab's comes after what was mounted by hand.
        assert_eq!(on(&[("/srv", "vda2")], &[("/srv", "vda1")]), second);
        assert_eq!(on(&[("/srv", "vda1")], &[("/srv", "vda2")]), first);
        // A slash more is no other place, and is kept.
        let slash = on(&[("/srv/", "vda2")], &[("/srv", "vda1")]);
        assert_eq!(slash, ["/srv/ (ext4 on vda2)"]);
        // What isn't there hides nothing.
        assert_eq!(on(&[("/srv", "vda1"), ("/srv", "vda9")], &[]), first);
        assert_eq!(on(&[("none", "vda1"), ("srv", "vda2")], &[]), [""; 0]);
    }

    /// Its room is there once, whatever is in either place.
    #[test]
    fn what_is_mounted_twice_is_one_place() {
        // autorewritten
        let mut f = deb();
        let mut v = made(&f, &[]);
        let lines = at(&v, "/storage/fstab").as_array().unwrap().iter();
        let mut root = lines.filter(|l| l.get_str("file") == Some("/"));
        let mut again = root.next().unwrap().clone();
        set(&mut again, "/file", "/srv/x");
        push(&mut v, "/storage/fstab", again);
        let all = places(&f, &v);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].named(), "/ and /srv/x (ext4 on vda3)");
        assert!(all[0].volume.has(b"") && all[0].volume.has(b"srv/x"));
        let names = &mut f.names;
        names.sets = [(vec![String::new(), "srv/x".to_string()], 3)].into();
        let volumes: Vec<&Volume> = all.iter().map(|p| &p.volume).collect();
        assert_eq!(rough(names, &volumes), [3 * PER_SET, 0]);
        let mut fill = Fill {
            place: all[0].clone(),
            need: Need::default(),
        };
        let doc = fill.json();
        let also = doc.arr_at(&["also_mounted_at"]).iter();
        assert_eq!(
            also.map(Value::as_str).collect::<Vec<_>>(),
            [Some("/srv/x")]
        );
        fill.need.files = 10_000_000;
        let want = more_inodes("/ and /srv/x", 10_000_000);
        assert_eq!(fill.remedy(), Some(want));
    }

    /// The root is the first, whatever comes first in fstab.  The others go by their bytes, in
    /// which `-` is before `/`.
    #[test]
    fn they_are_in_the_order_of_their_paths() {
        // autorewritten
        let lines = [
            ("/a/b", "vda1"),
            ("/a-b", "vda1"),
            ("/x", "vda2"),
            ("/", "vda2"),
        ];
        let all = places(&Facts::default(), &two(EXT4, &lines, &[]));
        let named: Vec<String> = all.iter().map(Place::named).collect();
        let want = ["/ and /x (ext4 on vda2)", "/a-b and /a/b (ext4 on vda1)"];
        assert_eq!(named, want);
    }

    /// bko-holt doesn't mount a `noauto` line where the layout says what was mounted, and
    /// this wasn't.
    #[test]
    fn a_line_that_is_not_mounted_is_no_place() {
        let lines = [("/", "vda1"), ("/srv", "vda2")];
        for (by_hand, want) in [(&[("/", "vda1")][..], 1), (&[], 2)] {
            let mut v = two(EXT4, &lines, by_hand);
            at_mut(&mut v, "/storage/fstab/1").put("options", "noauto");
            assert_eq!(places(&Facts::default(), &v).len(), want);
        }
    }

    #[test]
    fn a_device_has_the_size_that_the_layout_says() {
        // autorewritten
        let v = json(
            r#"{"storage": {
              "dm_devices": [{"name": "a", "size_bytes": 5}, {"name": "b"}],
              "disks": [
                {"logical_sector_size": 512, "partitions": [
                  {"name": "a", "sectors": 1}, {"name": "b", "sectors": 1}, {"name": "c"},
                  {"name": "d", "sectors": 18446744073709551615}, {"name": "e", "sectors": 3}]},
                {"logical_sector_size": 4096, "partitions": [
                  {"name": "c", "sectors": 2}, {"name": "d", "sectors": 3}, {"name": "e", "sectors": 4}]}
            ]}}"#,
        );
        let size = |name| device(&v, name).map(|(_, bytes)| bytes);
        // A volume comes before a partition of the same name, even one without a size.
        assert_eq!((size("a"), size("b")), (Some(5), None));
        // A partition without a size, or with one that can't be, is passed over.
        assert_eq!((size("c"), size("d")), (Some(2 * 4096), Some(3 * 4096)));
        assert_eq!((size("e"), size("f")), (Some(3 * 512), None));
    }

    #[test]
    fn a_place_is_as_large_as_df_says_or_a_little_less_than_its_device() {
        // autorewritten
        let mut f = ubuefi();
        let v = made(&f, &[]);
        let before = root(&f);
        let bytes = device(&v, "vda2").unwrap().1;
        let mut with = |total, used| {
            f.df = Found::Here(Vec::new());
            free(&mut f, "/dev/vda2", "/", total, used, 10);
            of(&places(&f, &v), "/").clone()
        };
        let kib = bytes / 1024 / 100 * 97;
        let by_df = with(kib, 5000);
        // But for the 16 MiB that an ext4 keeps for itself.
        assert_eq!(by_df.holds.bytes, kib * 1024 - 16 * MIB);
        assert_eq!(by_df.holds.most, kib * 1024);
        assert_eq!(by_df.used, Some(5000 << 10));
        // Another size than the file system has by now, or one that can't be.
        for (total, used) in [(bytes / 1024 / 2, 5), (bytes / 1024 + 1, 5), (99, 100)] {
            let without = with(total, used);
            // Its journal has 64 MiB, and an inode 256 bytes.
            let own = 64 * MIB + 999_744 * 256;
            let own = own + bytes / 100 + MIB + 16 * MIB;
            assert_eq!(without.holds.bytes, bytes - own, "{total} {used}");
            assert_eq!((without.holds.most, without.used), (bytes, None));
            assert_eq!((&without.at, &without.fit), (&before.at, &before.fit));
        }
    }

    /// The last row of a place that can be is the one that counts, if its size is right: at
    /// least 85 % of the device, and no more than all of it.
    #[test]
    fn a_row_of_df_must_be_of_this_file_system() {
        // autorewritten
        const ALL: u64 = 10_000 << 10;
        const LEAST: u64 = 8500 << 10;
        let v = two(EXT4, &[("/srv", "vda1")], &[]);
        for (rows, want) in [
            (&[(ALL, 1)][..], Some((ALL, 1))),
            (&[(ALL + 1, 1)], None),
            (&[(LEAST, 1)], Some((LEAST, 1))),
            (&[(LEAST - 1, 1)], None),
            (&[(ALL, 1), (LEAST, 2)], Some((LEAST, 2))),
            // More in use than there is.
            (&[(ALL, 1), (LEAST, LEAST + 1)], Some((ALL, 1))),
            (&[(ALL, 1), (LEAST, LEAST)], Some((LEAST, LEAST))),
            // It was mounted over, by another one.
            (&[(ALL, 1), (LEAST - 1, 2)], None),
        ] {
            let mut f = Facts::default();
            for (total, used) in rows {
                free(&mut f, "/dev/vda1", "/srv", *total, *used, 0);
            }
            free(&mut f, "/dev/vda1", "/srv/", LEAST, 3, 0);
            let p = places(&f, &v).swap_remove(0);
            let bytes = want.map(|(total, used)| (total << 10, used << 10));
            assert_eq!(p.used, bytes.map(|b| b.1), "{rows:?}");
            assert_eq!(p.holds.most, bytes.map_or(ALL << 10, |b| b.0), "{rows:?}");
        }
    }

    /// `/` and `/home` are subvolumes of one btrfs, and have its room once; what was
    /// mounted by hand too.
    #[test]
    fn a_btrfs_is_one_place_whatever_is_mounted_of_it() {
        // autorewritten
        let mut f = on_btrfs(&[
            ("/", "subvol=@", "subvolid=256,subvol=/@"),
            ("/home", "subvol=@home", "subvolid=257,subvol=/@home"),
            ("/srv/x", "", "subvolid=258,subvol=/@x"),
        ]);
        let v = made(&f, &[]);
        let all = places(&f, &v);
        let whole = of(&all, "/").clone();
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(whole.also, ["/home", "/srv/x"]);
        assert_eq!(whole.called, "btrfs on vda3");
        let total = 13_775_872 * 1024;
        assert_eq!(whole.holds.bytes, total - total / 8);
        // It can hold more than it shows.
        assert_eq!((whole.holds.most, whole.holds.files), (u64::MAX, u64::MAX));
        assert_eq!(whole.fit.as_deref(), Some("vda=fill"));
        assert_eq!(whole.used, Some(1_932_948 << 10));
        // Twice as much for all data.
        let rows = here(&mut f.df).iter_mut();
        rows.filter(|d| d.device == "/dev/vda3")
            .for_each(|d| d.total /= 2);
        assert_eq!(root(&f).holds.bytes, total / 2 - total / 16);
        // Without `df` it goes by the layout.
        here(&mut f.df).clear();
        assert_eq!(of(&places(&f, &v), "/").holds.bytes, whole.holds.bytes);

        // Never a `No`, and never a `Yes` that isn't sure.
        let fill = |likely, most| Fill {
            place: whole.clone(),
            need: Need {
                likely,
                least: likely,
                most,
                ..Need::default()
            },
        };
        assert_eq!(fill(5 * GIB, 6 * GIB).fits(), Fits::Yes);
        assert_eq!(fill(10 * GIB, 12 * GIB).fits(), Fits::Unsure);
        let much = fill(50 * GIB, 60 * GIB);
        assert_eq!(much.fits(), Fits::Unsure);
        let end = "and it holds 11.5 GiB: whether they fit can't be told beforehand";
        assert!(much.text().ends_with(end), "{}", much.text());
        assert!(much.remedy().unwrap().contains("`--fit vda=fill`"));
    }

    /// One that has all data twice on its one device has half the room.  Two copies on two
    /// devices are another thing.
    #[test]
    fn a_btrfs_with_all_data_twice_has_half_the_room() {
        // autorewritten
        let own = r#"{"type": "btrfs", "uuid": "u"}"#;
        let nameless = r#"{"type": "btrfs"}"#;
        // It keeps an eighth.
        let (whole, half) = (8750 * MIB, 4375 * MIB);
        for (content, listed, want) in [
            (own, r#""uuid": "u", "data": ["single"]"#, whole),
            (own, r#""uuid": "u", "data": ["dup"]"#, half),
            (own, r#""uuid": "u", "data": ["single", "dup"]"#, half),
            (own, r#""uuid": "u", "data": ["raid1"]"#, whole),
            (own, r#""uuid": "x", "data": ["dup"]"#, whole),
            (own, r#""data": ["dup"]"#, whole),
            (nameless, r#""data": ["dup"]"#, whole),
        ] {
            let mut v = two(content, &[("/", "vda1")], &[]);
            let mut one = json(&format!("{{{listed}}}"));
            let data = one.get("data").unwrap().clone();
            one.put("allocation_profiles", Obj::new().set("data", data));
            at_mut(&mut v, "/storage").put("btrfs", vec![one]);
            let all = places(&Facts::default(), &v);
            assert_eq!(all[0].holds.bytes, want, "{content} {listed}");
        }
    }

    // What they hold.

    #[test]
    fn a_volume_is_as_its_content_says() {
        // autorewritten
        let of = |f: &Facts, at: &str| of(&places(f, &made(f, &[])), at).volume.clone();
        let esp = of(&ubuefi(), "/boot/efi");
        assert_eq!((esp.kind.as_str(), esp.block), ("vfat", 4096));
        let xfs = of(&rlvm(), "/");
        assert_eq!((xfs.kind.as_str(), xfs.inode), ("xfs", 512));
        // Of its whole device, as mkfs.xfs has it, 25 % can be inodes.
        let bytes = 3_511_296 * 4096;
        assert_eq!(root(&rlvm()).holds.files, bytes / 100 * 25 / 512);
        let ext4 = of(&deb(), "/");
        assert_eq!((ext4.block, ext4.inode), (4096, 256));
        assert!(!ext4.map && !ext4.packs);
        assert!(of(&real("devuan6"), "/").map);

        let volume = |kind, content| volume_of(kind, &json(content), "/x/");
        for (content, want) in [
            (r#"{"inode_size": 1024}"#, (1024, 1024)),
            ("{}", (512, 256)),
        ] {
            let v = volume("xfs", content);
            assert_eq!((v.inode, v.inode_least), want);
        }
        // An ext4 that was an ext3 once finds its blocks as that does.
        let v = volume("ext4", r#"{"features": ["has_journal", "inline_data"]}"#);
        assert!(v.map && v.packs && v.has(b"x"));
        // Where nobody says what it has, it is as they are made.
        assert!(!volume("ext4", "{}").map && volume("ext3", "{}").map);
        for (content, block) in [
            (r#"{"sectors_per_cluster": 16}"#, 8192),
            (r#"{"sectors_per_cluster": 16, "block_size": 1024}"#, 1024),
            (r#"{"block_size": 0}"#, 1),
            ("{}", 4096),
        ] {
            assert_eq!(volume("vfat", content).block, block, "{content}");
        }
    }

    #[test]
    fn a_file_system_has_so_many_inodes() {
        // autorewritten
        for (kind, content, bytes, want) in [
            ("ext4", r#"{"inodes": 65536}"#, 1, (65_524, 66_846)),
            ("ext4", "{}", 400 * MIB, (101_364, u64::MAX)),
            // It is by the device that mke2fs decides, not by what is left of it.
            ("ext4", "{}", GIB / 2 - 1, (129_749, u64::MAX)),
            ("ext4", "{}", GIB / 2, (32_429, u64::MAX)),
            ("ext2", "{}", GIB, (64_869, u64::MAX)),
            ("ext3", "{}", 4 * TIB - 1, (265_751_089, u64::MAX)),
            ("ext4", "{}", 4 * TIB, (132_875_539, u64::MAX)),
            ("ext4", "{}", 5 * TIB, (166_094_427, u64::MAX)),
            ("ext4", "{}", 16 * TIB - 1, (531_502_190, u64::MAX)),
            ("ext4", "{}", 16 * TIB, (265_751_090, u64::MAX)),
            ("ext4", "{}", 20 * TIB, (332_188_865, u64::MAX)),
            ("xfs", "{}", 100 * 512, (25, u64::MAX)),
            ("xfs", "{}", TIB - 1, (TIB / 100 * 25 / 512, u64::MAX)),
            ("xfs", "{}", TIB, (TIB / 100 * 5 / 512, u64::MAX)),
            (
                "xfs",
                "{}",
                50 * TIB - 1,
                ((TIB / 2 - 1) * 5 / 512, u64::MAX),
            ),
            ("xfs", "{}", 50 * TIB, (TIB / 2 / 512, u64::MAX)),
            (
                "xfs",
                r#"{"inode_size": 1024}"#,
                100 * TIB,
                (TIB / 1024, u64::MAX),
            ),
            // That can't be, and is no reason to stop.
            ("xfs", r#"{"inode_size": 0}"#, 100, (25, u64::MAX)),
            ("vfat", "{}", GIB, (u64::MAX, u64::MAX)),
            ("btrfs", "{}", GIB, (u64::MAX, u64::MAX)),
        ] {
            let got = inodes_of(kind, &json(content), bytes);
            assert_eq!(got, want, "{kind} {content} {bytes}");
        }
    }

    #[test]
    fn a_journal_is_as_large_as_mke2fs_makes_it() {
        // autorewritten
        for (blocks, want) in [
            (2047, 0),
            (2048, 1024),
            (32_767, 1024),
            (32_768, 4096),
            (262_143, 4096),
            (262_144, 8192),
            (524_287, 8192),
            (524_288, 16_384),
            (3_443_968, 16_384),
            ((4 << 20) - 1, 16_384),
            (4 << 20, 32_768),
            ((8 << 20) - 1, 32_768),
            (8 << 20, 65_536),
            (13_107_200, 65_536),
            (16 << 20, 131_072),
            ((32 << 20) - 1, 131_072),
            (32 << 20, 262_144),
            (52_428_800, 262_144),
        ] {
            assert_eq!(journal(blocks), want, "{blocks}");
        }
    }

    /// What a new one of a KIND holds.
    fn holds(kind: &str, content: &str, bytes: u64, total: Option<u64>) -> u64 {
        let content = json(content);
        new_holds(&volume_of(kind, &content, "/"), &content, bytes, total)
    }

    /// A journal is counted where there is one, or where nobody says.
    #[test]
    fn what_a_new_ext_keeps_goes_by_its_features() {
        // autorewritten
        let new =
            |kind, features| holds(kind, &format!(r#"{{"features": {features}}}"#), GIB, None);
        let without = new("ext4", r#"["extent"]"#);
        for features in ["[]", "null", r#"["has_journal", "extent"]"#] {
            let less = without - new("ext4", features);
            // 32 MiB, but for the 2 % of it that weren't taken off.
            assert!((31 * MIB..=32 * MIB).contains(&less), "{features}: {less}");
        }
        assert!(new("ext2", "[]") > new("ext3", "[]") + 31 * MIB);

        // With extents it keeps 16 MiB, and else room for lost+found.
        for (kind, features, kept) in [
            ("ext2", "[]", 1),
            ("ext3", r#"["has_journal"]"#, 1),
            ("ext4", r#"["has_journal"]"#, 1),
            ("ext4", r#"["has_journal", "extent"]"#, 16),
        ] {
            let content = format!(r#"{{"features": {features}, "inodes": 65536}}"#);
            let of = |total| holds(kind, &content, GIB, Some(total));
            assert_eq!(of(900 * MIB), (900 - kept) * MIB, "{kind} {features}");
            // `df` is believed up to what the journal and 16 MiB of inodes leave.
            let journal = if kind == "ext2" { 0 } else { 32 };
            let left = (1024 - 16 - journal) * MIB;
            assert_eq!(of(left), left - kept * MIB, "{kind} {features}");
            let by_device = left - GIB / 100 - MIB;
            assert_eq!(of(left + 1), by_device - kept * MIB, "{kind} {features}");
        }
    }

    /// An XFS's log grows with its device, and its trees with smaller blocks.
    #[test]
    fn what_a_new_xfs_keeps_goes_by_its_size_and_its_blocks() {
        // autorewritten
        // 1 TiB, with a log of 512 MiB, 2 % for the trees, 32 MiB and 5 MiB.
        let all = TIB - GIB / 2;
        let kept = all / 1000 * 20 + 37 * MIB;
        assert_eq!(holds("xfs", "{}", TIB, None), all - kept);
        // `df` doesn't tell of the log.
        assert_eq!(holds("xfs", "{}", TIB, Some(TIB)), all - kept);
        // With the largest blocks 1.3 %, and 8192 of them.
        let kept = all / 1000 * 13 + 517 * MIB;
        assert_eq!(
            holds("xfs", r#"{"block_size": 65536}"#, TIB, None),
            all - kept
        );
        // The log has 2660 blocks at least.
        let all = 10 * GIB - 2660 * 65_536;
        let kept = all / 1000 * 13 + all / 20 + 5 * MIB;
        let content = r#"{"block_size": 65536}"#;
        assert_eq!(holds("xfs", content, 10 * GIB, None), all - kept);
    }

    /// The real ones: what `df` had in all is more than there is for files.
    #[test]
    fn an_f2fs_and_a_nilfs2_keep_some_for_their_cleaners() {
        // autorewritten
        for (kind, kib, less) in [
            // 6727 segments, of which mkfs.f2fs keeps some 130, and 3 % for its tables.
            (
                "f2fs",
                13_773_824,
                131 * 2 * MIB + 27_551_744 * 512 / 100 * 3,
            ),
            ("nilfs2", 13_770_748, 13_770_748 * 1024 / 100 * 8),
        ] {
            let mut f = deb();
            root_is(&mut f, kind, "rw");
            let root = root(&f);
            assert_eq!(root.holds.bytes, kib * 1024 - less, "{kind}");
            // No file takes less there than its blocks.
            assert_eq!(root.holds.most, kib * 1024, "{kind}");
            assert_eq!(root.fit.as_deref(), Some("vda=fill"), "{kind}");
        }
    }

    /// What mke2fs 1.47.2, mkfs.xfs 6.13.0 and mkfs.fat made on files of these sizes, by
    /// `statfs`, in KiB: the device, the whole and what was free.  Of what an ext4 says is
    /// free its last 2 % or 16 MiB can't be written to; one large file took the last column,
    /// in whole MiB.  A 0 is a number that nobody has.
    const MADE: &str = "
        kind inode   inodes block     device      total       free     took
        xfs    512        0  4096     307200     241664     221360   221248
        xfs    512        0  4096     409600     344064     316692        0
        xfs    512        0  4096     524288     458752     423440   422912
        xfs    512        0  4096    1048576     983040     931112   930816
        xfs    512        0  4096    2097152    2031616    1959628  1958976
        xfs    512        0  4096    5242880    5177344    5045112  5044672
        xfs    512        0  4096   14680064   14614528   14301592        0
        xfs    512        0  4096   52428800   52363264   51327552        0
        xfs    512        0  4096  943718400  943257600  925163532        0
        xfs    512        0  4096 2147483648 2146435072 2105303188        0
        xfs    512        0  1024     307200     241664     213675        0
        xfs    512        0  1024    1048576     983040     894632        0
        xfs    512        0  1024   52428800   52363264   48088227        0
        xfs    512        0  2048    5242880    5177344    4960334        0
        xfs    512        0 16384    1048576     983040     917328        0
        xfs    512        0 16384   52428800   52363264   51579024        0
        xfs    512        0 32768    1048576     965216     899424        0
        xfs    512        0 65536    5242880    5078400    4754560        0
        ext4   256    16384  1024      65536      56037      55991    54272
        ext4   256    16384  4096      65536      57300      57148        0
        ext4   256    76912  1024     307200     277623     277534   273408
        ext4   256    32768  4096     524288     498900     498748   487424
        ext4   256    65536  4096    1048576     996780     996500   979968
        ext4   256   400192  4096    1048576     910976     910696        0
        ext4   256   131072  4096    2097152    1992552    1992016  1975296
        ext4   256   327680  4096    5242880    5074592    5073288  5056512
        ext4   512   327680  4096    5242880    4992672    4991372        0
        ext4   256   917504  1024   14680064   14376032   14375506        0
        ext4   256 13107200  4096  209715200  205314024  205311948        0
        ext3   256    62464  4096     999424     966120     966076        0
        ext2   256    32768  4096     524288     515668     515644   515072
        vfat     0        0   512     524288     516204     516203        0
        vfat     0        0  4096     307200     306572     306568        0
        vfat     0        0  2048     102400     102182     102182        0";

    #[test]
    fn a_new_file_system_holds_at_least_so_much() {
        // autorewritten
        let mut rows = 0;
        for row in MADE.trim().lines().skip(1) {
            let (kind, numbers) = row.trim().split_once(' ').unwrap();
            let numbers = numbers.split_whitespace().map(|n| n.parse().unwrap());
            let numbers: Vec<u64> = numbers.collect();
            let [inode, inodes, block, device, total, free, took] = numbers[..] else {
                panic!("{row}");
            };
            let mut content = Obj::new()
                .set("block_size", block)
                .set("inode_size", inode)
                .set_some("inodes", Some(inodes).filter(|n| *n > 0));
            match kind {
                "ext4" => content.put("features", vec!["has_journal", "extent"]),
                "ext3" => content.put("features", vec!["has_journal"]),
                _ => {}
            }
            let content = content.build();
            let v = volume_of(kind, &content, "/");
            // The old one by `df`, the same with a journal that an older mkfs made
            // smaller, and none.
            for df in [Some(total), Some((total + 50_000).min(device)), None] {
                let holds = new_holds(&v, &content, device * 1024, df.map(|t| t * 1024));
                let holds = holds / 1024;
                let full = holds / 103 * 100; // with this `Need::fits` says yes
                let of_it = df.is_none_or(|t| t == total);
                let sure = if of_it { holds } else { full };
                assert!(sure <= free, "{row}, {df:?}: {sure}");
                assert!(took == 0 || full <= took, "{row}, {df:?}: {full}");
                // Nor is it so little that a restore that fits is called too close.
                let least = free - free / 100 * 4 - 5000;
                assert!(holds >= least, "{row}, {df:?}: {holds}");
            }
            rows += 1;
        }
        assert_eq!(rows, 34);
    }

    // What makes them larger.

    const PARTS: &str = "/storage/disks/0/partitions";
    const VG: &str = "/storage/lvm/volume_groups/0";
    /// The volume `root` in it.
    const LV: &str = "/storage/lvm/volume_groups/0/logical_volumes/1";

    fn changed(v: &Value, change: fn(&mut Value)) -> Value {
        let mut v = v.clone();
        change(&mut v);
        v
    }

    /// Layouts, and the word for the file system at `/`.  They are bko-holt's to say:
    /// each was put to `fit_each` in holt/src/load/fit.rs, with a disk 8 GiB larger.
    pub(crate) fn fits() -> Vec<(&'static str, Value, Option<&'static str>)> {
        // autorewritten
        let (deb, lvm) = (made(&deb(), &[]), made(&rlvm(), &[]));
        assert_eq!(at(&lvm, &format!("{LV}/name")).as_str(), Some("root"));
        let none = |name, v: &Value, change| (name, changed(v, change), None);
        vec![
            ("a partition", deb.clone(), Some("vda=fill")),
            ("a volume", lvm.clone(), Some("vda=fill-lv")),
            none("one block less than its device", &deb, |v| {
                let path = format!("{PARTS}/2/content/blocks");
                let n = at(v, &path).as_u64().unwrap();
                set(v, &path, n - 1);
            }),
            none("not the largest", &deb, |v| {
                let n = at(v, &format!("{PARTS}/2/sectors")).as_u64().unwrap();
                set(v, &format!("{PARTS}/1/sectors"), n + 8);
            }),
            none("as large as another", &deb, |v| {
                let n = at(v, &format!("{PARTS}/2/sectors")).clone();
                set(v, &format!("{PARTS}/1/sectors"), n);
            }),
            none("as large as one after it", &deb, |v| {
                let mut one = at(v, &format!("{PARTS}/2")).clone();
                set(&mut one, "/name", "vda9");
                push(v, PARTS, one);
            }),
            none("striped", &lvm, |v| {
                set(v, &format!("{LV}/segments/0/stripe_count"), 2u64);
            }),
            none("of another kind", &lvm, |v| {
                set(v, &format!("{LV}/segments/0/type"), "thin");
            }),
            none("with a snapshot", &lvm, |v| {
                push(
                    v,
                    &format!("{VG}/logical_volumes"),
                    snapshot("root", "swap"),
                );
            }),
            none("on two disks", &lvm, |v| {
                let path = format!("{VG}/physical_volumes");
                let one = at(v, &format!("{path}/0")).clone();
                push(v, &path, one);
            }),
        ]
    }

    /// A volume that is a snapshot of ORIGIN and keeps what changes in COW.
    fn snapshot(origin: &str, cow: &str) -> Value {
        json(&format!(
            r#"{{"name": "s", "segments": [{{"type": "snapshot", "origin": "{origin}",
                "cow_store": "{cow}", "extent_count": 1}}]}}"#
        ))
    }

    /// The word for the volume `root` of V, mounted at AT.
    fn fit_of_root(v: &Value, at: &str) -> Option<String> {
        let mut all = v.arr_at(&["storage", "dm_devices"]).iter();
        let own = all.find(|d| d.str_at(&["dm", "lv"]) == Some("root"));
        fit(v, own.unwrap().get_str("name").unwrap(), at)
    }

    #[test]
    fn only_words_that_bko_holt_takes_are_named() {
        for (name, v, want) in fits() {
            let all = places(&deb(), &v);
            assert_eq!(of(&all, "/").fit.as_deref(), want, "{name}");
        }
        // `fill-lv` grows the root's volume, and no other.
        let v = made(&rlvm(), &[]);
        assert_eq!(fit_of_root(&v, "/").as_deref(), Some("vda=fill-lv"));
        assert_eq!(fit_of_root(&v, "/home"), None);
    }

    /// What bko-holt may not make larger gets no word.
    #[test]
    fn nor_is_there_a_word_where_it_is_not_certain() {
        // autorewritten
        let v = made(&deb(), &[]);
        assert_eq!(fit(&v, "vda3", "/srv").as_deref(), Some("vda=fill"));
        for kind in ["0x05", "0x0f", "0x85"] {
            let mut v = v.clone();
            set(&mut v, &format!("{PARTS}/1/type"), kind);
            assert_eq!(fit(&v, "vda3", "/"), None, "{kind}");
        }
        // It says that it is a volume, but not of what.
        let mut odd = v.clone();
        at_mut(&mut odd, &format!("{PARTS}/2")).put("dm", Value::Null);
        assert_eq!(fit(&odd, "vda3", "/"), None);

        let v = made(&rlvm(), &[]);
        for (name, v) in [
            (
                "a volume that keeps a snapshot's changes",
                changed(&v, |v| {
                    push(
                        v,
                        &format!("{VG}/logical_volumes"),
                        snapshot("swap", "root"),
                    );
                }),
            ),
            (
                "a volume with nothing in it",
                changed(&v, |v| {
                    set(v, &format!("{LV}/segments"), Value::Arr(Vec::new()));
                }),
            ),
            (
                "on two partitions",
                changed(&v, |v| {
                    let all = v.arr_at(&["storage", "dm_devices"]).len();
                    for i in 0..all {
                        push(v, &format!("/storage/dm_devices/{i}/slaves"), "vda2".into());
                    }
                }),
            ),
            (
                "one of its pieces is striped",
                changed(&v, |v| {
                    let mut one = at(v, &format!("{LV}/segments/0")).clone();
                    set(&mut one, "/stripe_count", 2u64);
                    push(v, &format!("{LV}/segments"), one);
                }),
            ),
        ] {
            assert_eq!(fit_of_root(&v, "/"), None, "{name}");
        }
        // Another volume's snapshot is no hindrance, nor is a number that nobody gave.
        let v = changed(&v, |v| {
            push(v, &format!("{VG}/logical_volumes"), snapshot("swap", "x"));
            set(v, &format!("{LV}/segments/0/stripe_count"), Value::Null);
        });
        assert_eq!(fit_of_root(&v, "/").as_deref(), Some("vda=fill-lv"));
    }

    // The open point.

    /// The whole backup whose files didn't fit on a disk of the old size: 12794 MiB
    /// were in use on a larger one.
    #[test]
    fn the_real_one_that_did_not_fit_is_warned_of() {
        let f = real("elementary8");
        let (what, risk) = point(&f).unwrap();
        let want = "the files may not fit on / (ext4 on data/root).  It holds 11.4 GiB, of which 9.8 \
                    GiB were in use, and restored they may take about 13.2 GiB";
        assert_eq!(what, want);
        assert!(risk.contains("`--fit vda=fill-lv`"), "{risk}");
        assert_eq!(made(&f, &[]).get_str("format"), Some(assemble::DRAFT));
    }

    #[test]
    fn those_that_did_fit_are_not() {
        // autorewritten
        for name in [
            "deb",
            "ubuefi",
            "rlvm",
            "debian12",
            "debian13",
            "debian13-4kn",
            "debian13-old",
            "debian13-sv",
            "devuan6",
            "fedora44",
            "fedora44-uefi",
            "kali",
            "mint22",
            "mint22-ext4",
            "mx25",
            "neon24",
            "rocky10-lvm",
            "rocky10-old",
            "ubuntu24-uefi",
            "ubuntu26-uefi",
            "zorin18",
            "zorin18-ext4",
        ] {
            assert_eq!(point(&real(name)), None, "{name}");
        }
    }

    #[test]
    fn the_warning_names_each_that_may_be_too_small() {
        // autorewritten
        let mut f = rlvm();
        sets(&mut f, "", 40);
        assert_eq!(point(&f), None);
        sets(&mut f, "boot", 45);
        assert_eq!(point(&f), None);
        sets(&mut f, "boot", 46);
        let (what, risk) = point(&f).unwrap();
        assert!(what.starts_with("the files may not fit on /boot (xfs on vda2).  It holds"));
        assert!(!what.contains("And they"), "{what}");
        assert!(risk.contains("a larger disk alone doesn't help /boot"));
        // Those two, and the last one.
        let why = told(&made(&f, &[]), CODE, "why").to_string();
        let end = format!("{WHY}.  There are 87 sets, and most hold about 20 MiB each");
        assert_eq!(why, end);
        // The big files alone are enough.
        f.names.big_bytes = [(String::new(), TIB)].into();
        let (what, risk) = point(&f).unwrap();
        assert!(what.contains("on / (xfs on rl_rocky10-lvm/root).  It holds"));
        assert!(what.contains("about 1 TiB.  And they may not fit on /boot (xfs on vda2)."));
        let both = "/ gets the new room.  And a larger disk alone doesn't help /boot";
        assert!(risk.contains(both), "{risk}");
        // What two have between them is nobody's.
        f.names.big_bytes.clear();
        f.names.sets = [(vec![String::new(), "boot".into()], 100_000)].into();
        assert_eq!(point(&f), None);
    }

    #[test]
    fn what_just_fits_is_not_warned_of() {
        let mut f = rlvm();
        let room = root(&f).holds.bytes;
        f.names.big_bytes = [(String::new(), room)].into();
        assert_eq!(point(&f), None);
        f.names.big_bytes = [(String::new(), room + 1)].into();
        assert!(point(&f).is_some());
    }

    /// They are in sets as all other files, and take room below the mount point.
    #[test]
    fn what_was_in_mounted_snaps_counts_and_is_a_reason() {
        // autorewritten
        let mut f = ubuefi();
        sets(&mut f, "usr", 700);
        let why = |f: &Facts| told(&made(f, &[]), CODE, "why").to_string();
        assert_eq!(point(&f), None);
        let snap = "/var/lib/snapd/snaps/core24_1643.snap /snap/core24/1643 squashfs ro,nodev";
        mount(&mut f, snap);
        below(&mut f, "snap/core24/1643", 9000);
        assert_eq!(point(&f), None);
        sets(&mut f, "snap/core24/1643", 200);
        let (what, _) = point(&f).unwrap();
        let start = "the files may not fit on / (ext4 on vda2)";
        assert!(what.starts_with(start), "{what}");
        let snaps = ".  And what was in a mounted image, as a snap is one, comes back as files \
                     beside the image.  There are 901 sets";
        assert!(why(&f).contains(snaps), "{}", why(&f));
        // Not where it is another file system that is too small.
        let mut esp = f.clone();
        esp.names.sets = [(vec!["boot/efi".into()], 900)].into();
        assert!(why(&esp).starts_with(&format!("{WHY}.  There are")));
        // Not of too many others.
        f.names.sets.remove(&vec!["snap/core24/1643".to_string()]);
        sets(&mut f, "usr", 900);
        f.names.below.remove("snap/core24/1643");
        assert!(why(&f).starts_with(&format!("{WHY}.  There are")));
    }

    #[test]
    fn a_btrfs_that_may_be_too_small_is_warned_of_with_what_is_unknown() {
        // autorewritten
        let mut f = on_btrfs(&[("/", "subvol=@", "subvolid=256,subvol=/@")]);
        assert_eq!(point(&f), None);
        sets(&mut f, "usr", 900);
        let (what, risk) = point(&f).unwrap();
        let start = "the files may not fit on / (btrfs on vda3)";
        assert!(what.starts_with(start), "{what}");
        assert!(risk.contains("`--fit vda=fill`"), "{risk}");
        let v = made(&f, &[]);
        assert!(told(&v, CODE, "why").ends_with(&format!(".  But {BTRFS}")));
    }
}
