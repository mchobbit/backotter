//! Whether the files may not fit on the file systems that the layout has: from the
//! records alone only that they may not.  docs/design/mondo-layout.md, "Room".

use super::assemble;
use super::btrfs;
use super::facts::Facts;
use super::left;
use super::make::{Words, Work};
use super::show::size;
use super::tables::DfRow;
use super::{Answers, OpenKind, Whence};
use crate::json::{Obj, Value};
use crate::render::plain;
use crate::room::{BTRFS, Fits, Holds, Need, PER_SET, Volume, on, rough};

const GIB: u64 = 1 << 30;

/// The open point's code, which `run` looks for.
pub(super) const CODE: &str = "may_not_fit";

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
        let (need, holds) = (self.need, self.place.holds);
        let fits = match self.fits() {
            Fits::Yes => "they fit",
            Fits::Unsure if self.place.volume.is_btrfs() => {
                "whether they fit can't be told beforehand"
            }
            Fits::Unsure => "that is too close to say whether they fit",
            Fits::No => "they don't fit",
        };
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
        format!(
            "{}: the files take about {}{most}, and it holds {}{inodes}: {fits}",
            self.place.named(),
            size(need.likely),
            size(holds.bytes)
        )
    }

    /// What to do where it isn't certain that they fit.
    pub fn remedy(&self) -> Option<String> {
        let holds = self.place.holds;
        if self.need.fits_files(holds) != Fits::Yes {
            return Some(more_inodes(&self.place.mounted(), self.need.files));
        }
        (self.fits() != Fits::Yes).then(|| self.place.remedy(self.larger_by()))
    }

    /// How much larger than the old one the disk has to be, in bytes: the number that
    /// `remedy` has.  `None`: the files fit, or a larger disk alone doesn't help.
    fn larger_by(&self) -> Option<u64> {
        let holds = self.place.holds;
        let helps = self.place.fit.is_some() && self.need.fits_files(holds) == Fits::Yes;
        let short = self.fits() != Fits::Yes;
        (helps && short).then(|| gain(self.need, holds.bytes, &self.place.volume))
    }

    pub fn json(&self) -> Value {
        let fits = match self.fits() {
            Fits::Yes => "yes",
            Fits::Unsure => "unsure",
            Fits::No => "no",
        };
        self.place
            .json()
            .set("needs_bytes", self.need.likely)
            .set("needs_at_least_bytes", self.need.least)
            .set("needs_at_most_bytes", self.need.most)
            .set("needs_inodes", self.need.files)
            .set("fits", fits)
            .set("larger_by_bytes", self.larger_by())
            .set("remedy", self.remedy())
            .build()
    }
}

impl Place {
    /// What the layout alone says of it: `layout --check` has this much, and `check
    /// --layout` adds what the files need.
    pub fn json(&self) -> Obj {
        let also = self.also.iter().map(|at| at.as_str().into());
        let files = self.holds.files;
        Obj::new()
            .set("mounted_at", self.at.as_str())
            .set("also_mounted_at", Value::Arr(also.collect()))
            .set("on", self.called.as_str())
            .set("holds_bytes", self.holds.bytes)
            .set("holds_inodes", Some(files).filter(|&n| n != u64::MAX))
            .set("fit", self.fit.as_deref())
    }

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
        let at = self.mounted();
        let Some(fit) = &self.fit else {
            return format!(
                "a larger disk alone doesn't help {at}: bko-mondo knows no `--fit` that makes it \
                 larger.  The files can be restored by themselves: mount a larger, empty file \
                 system, and give its mount point to `bko-mondo unpack --target DIR`, without \
                 --layout"
            );
        };
        let disk = gain.map_or_else(
            || "a larger disk".into(),
            |g| {
                format!(
                    "a disk that is at least {} larger than the old one",
                    size(g)
                )
            },
        );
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
    let more = lacks / share + need / 100 * 4;
    lacks.saturating_add(more).div_ceil(GIB).max(1) * GIB
}

/// The file systems of LAYOUT that fstab mounts, or that were mounted by hand, the root
/// first.
pub fn places(facts: &Facts, layout: &Value) -> Vec<Place> {
    let fstab = layout.arr_at(&["storage", "fstab"]).iter();
    let fstab = fstab.filter(|l| !btrfs::passed_over(layout, l));
    let fstab = fstab.map(|l| (l.get_str("file"), l.get_str("resolves_to")));
    let by_hand = layout.arr_at(&["storage", "backup_sources"]).iter();
    let by_hand = by_hand.map(|l| (l.get_str("path"), l.get_str("device")));
    let mut all: Vec<(&str, Place)> = by_hand
        .chain(fstab)
        .filter_map(|(at, device)| {
            let (at, device) = (at.filter(|f| f.starts_with('/'))?, device?);
            Some((device, place(facts, layout, device, at)?))
        })
        .collect();
    all.sort_by(|(_, a), (_, b)| a.volume.at.cmp(&b.volume.at));
    // Of two on one place the later one is what is seen.
    all.reverse();
    all.dedup_by(|(_, a), (_, b)| a.volume.at == b.volume.at);
    all.reverse();
    // One that is mounted twice has its room once.
    let mut each: Vec<(&str, Place)> = Vec::new();
    for (device, p) in all {
        if let Some((_, first)) = each.iter_mut().find(|(d, _)| *d == device) {
            first.also.push(p.at);
            first.volume.at.extend(p.volume.at);
        } else {
            each.push((device, p));
        }
    }
    each.into_iter().map(|(_, p)| p).collect()
}

/// How many files and directories fit on a file system of a KIND with CONTENT, on a device
/// of so many BYTES: for certain, and at most.
fn inodes_of(kind: &str, content: &Value, bytes: u64) -> (u64, u64) {
    match (kind, content.get_u64("inodes")) {
        // It has up to 11 of its own, and lost+found.  mke2fs rounds up to what fills
        // blocks.
        ("ext2" | "ext3" | "ext4", Some(n)) => (n.saturating_sub(12), n.saturating_add(n / 50)),
        ("ext2" | "ext3" | "ext4", None) => {
            // In each group mke2fs rounds down.
            let n = usual_inodes(bytes);
            ((n - n / 100).saturating_sub(12), u64::MAX)
        }
        // No more than a share of its room, which mkfs.xfs takes by the size.
        ("xfs", _) => {
            let share = match bytes / GIB {
                0..1024 => 25,
                1024..51_200 => 5,
                _ => 1,
            };
            let size = content.get_u64("inode_size").unwrap_or(512).max(1);
            (bytes / 100 * share / size, u64::MAX)
        }
        _ => (u64::MAX, u64::MAX),
    }
}

/// How many inodes mke2fs makes on a device of so many BYTES, by the shares that its own
/// mke2fs.conf has.
fn usual_inodes(bytes: u64) -> u64 {
    let share = match bytes / GIB {
        0 if bytes < GIB / 2 => 4096,
        0..4096 => 16 << 10,
        4096..16_384 => 32 << 10,
        _ => 64 << 10,
    };
    bytes / share
}

/// How many blocks mke2fs takes for the journal of a file system of so many BLOCKS
/// (`ext2fs_default_journal_size`).
fn journal(blocks: u64) -> u64 {
    match blocks >> 10 {
        0..2 => 0,
        2..32 => 1 << 10,
        32..256 => 4 << 10,
        256..512 => 8 << 10,
        512..4096 => 16 << 10,
        4096..8192 => 32 << 10,
        8192..16_384 => 64 << 10,
        16_384..32_768 => 128 << 10,
        _ => 256 << 10,
    }
}

/// What the file system V with CONTENT has for files when it is new, on a device of so
/// many BYTES: at least.  TOTAL is what `df` said that the old one had in all.  The new
/// one can have less: a newer mkfs makes a larger journal or log.
fn new_holds(v: &Volume, content: &Value, bytes: u64, total: Option<u64>) -> u64 {
    const MIB: u64 = 1 << 20;
    match v.kind.as_str() {
        "ext2" | "ext3" | "ext4" => {
            let features = content.arr_at(&["features"]);
            let has = |f: &str| features.iter().any(|x| x.as_str() == Some(f));
            let journal = if has("has_journal") || features.is_empty() && v.kind != "ext2" {
                journal(bytes / v.block).saturating_mul(v.block)
            } else {
                0
            };
            let inodes = content.get_u64("inodes");
            let inodes = inodes.unwrap_or_else(|| usual_inodes(bytes));
            let own = journal.saturating_add(inodes.saturating_mul(v.inode));
            let all = bytes.saturating_sub(own);
            // Without `df`: its maps, and the room for them to grow.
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
        "xfs" => {
            // Of the log `df` never tells.
            let log = (bytes >> 11)
                .max(64 * MIB)
                .max(v.block.saturating_mul(2660));
            let all = bytes.saturating_sub(log);
            let all = total.map_or(all, |t| t.min(all));
            // For its trees it keeps 2 % with blocks of 4 KiB, and more with smaller ones.
            // And some so that it can write when it is full.
            let trees = (all / 1000).saturating_mul((84_000 / v.block).max(13));
            let full = v.block.saturating_mul(8192).min(all / 20);
            all.saturating_sub(trees).saturating_sub(full + 5 * MIB)
        }
        "btrfs" | "nilfs2" => {
            let all = total.unwrap_or(bytes);
            all.saturating_sub(v.kept(all))
        }
        // From knowledge of mkfs.f2fs: it looks for the smallest number of segments, of 2 MiB,
        // that its cleaner can do with, and has tables besides.  `df` counts all of that as
        // room, and as used.
        "f2fs" => {
            let segments = bytes / (2 * MIB);
            let own = ((2 * segments).isqrt() + 16) * 2 * MIB;
            let all = total.unwrap_or(bytes);
            all.saturating_sub(own).saturating_sub(bytes / 100 * 3)
        }
        // FAT has its root among the data.
        _ => {
            let all = total.unwrap_or(bytes / 100 * 98);
            all.saturating_sub(v.block)
        }
    }
}

/// The file system CONTENT of a KIND, mounted at AT.
fn volume_of(kind: &str, content: &Value, at: &str) -> Volume {
    let features = content.arr_at(&["features"]).iter();
    let features: Vec<&str> = features.filter_map(Value::as_str).collect();
    let cluster = content.get_u64("sectors_per_cluster");
    let cluster = cluster.map(|n| n.saturating_mul(512));
    let block = content.get_u64("block_size").or(cluster).unwrap_or(4096);
    let usual = Volume::new(kind, block);
    let inode = content.get_u64("inode_size");
    Volume {
        at: vec![at.trim_matches('/').as_bytes().to_vec()],
        inode: inode.unwrap_or(usual.inode),
        inode_least: inode.unwrap_or(usual.inode_least),
        packs: features.contains(&"inline_data"),
        // An older ext4 can be without extents, as ext3 is.
        map: usual.map || kind == "ext4" && !features.is_empty() && !features.contains(&"extent"),
        ..usual
    }
}

fn place(facts: &Facts, layout: &Value, name: &str, at: &str) -> Option<Place> {
    let (device, bytes) = device(layout, name)?;
    let content = device.get("content")?;
    let kind = content.get_str("type")?;
    let dm = |key| device.str_at(&["dm", key]);
    let called = match (dm("vg"), dm("lv")) {
        (Some(vg), Some(lv)) => format!("{vg}/{lv}"),
        _ => name.into(),
    };
    // A btrfs that writes its data twice has half the room.
    let copies = copies(layout, content);
    let bytes = bytes / copies;
    // `df` can't be of a file system that the user gave another size.  What it leaves
    // out are the file system's own tables, at most a tenth or so.
    let row = facts.df.here().into_iter().flatten();
    let mut row = row.filter(|r| r.target == at && r.used <= r.total);
    let row = row.next_back().filter(|r| {
        let total = r.total.saturating_mul(1024);
        total <= bytes && total >= bytes / 100 * 85
    });
    let kib = |of: fn(&DfRow) -> u64| row.map(|r| of(r).saturating_mul(1024));
    let total = kib(|r| r.total);
    let volume = volume_of(kind, content, at);
    let holds = new_holds(&volume, content, bytes, total);
    let (files, most_files) = inodes_of(kind, content, bytes);
    Some(Place {
        at: at.into(),
        also: Vec::new(),
        called: format!("{kind} on {called}"),
        holds: Holds {
            bytes: holds,
            most: if volume.is_btrfs() {
                u64::MAX
            } else {
                total.unwrap_or(bytes)
            },
            files,
            most_files,
        },
        volume,
        used: kib(|r| r.used),
        fit: fit(layout, name, at),
    })
}

/// How often the file system with CONTENT writes the data of a file.
fn copies(layout: &Value, content: &Value) -> u64 {
    let uuid = content.get_str("uuid");
    let mut all = layout.arr_at(&["storage", "btrfs"]).iter();
    let own = all.find(|b| uuid.is_some() && b.get_str("uuid") == uuid);
    let data = own.map(|b| b.arr_at(&["allocation_profiles", "data"]));
    let twice = data.is_some_and(|d| d.iter().any(|p| p.as_str() == Some("dup")));
    1 + u64::from(twice)
}

/// The partition or the volume NAME, and its size.
fn device<'a>(layout: &'a Value, name: &str) -> Option<(&'a Value, u64)> {
    let is = |d: &&Value| d.get_str("name") == Some(name);
    let mut volumes = layout.arr_at(&["storage", "dm_devices"]).iter();
    if let Some(v) = volumes.find(is) {
        return Some((v, v.get_u64("size_bytes")?));
    }
    layout.arr_at(&["storage", "disks"]).iter().find_map(|d| {
        let part = d.arr_at(&["partitions"]).iter().find(is)?;
        let sector = d.get_u64("logical_sector_size")?;
        Some((part, part.get_u64("sectors")?.checked_mul(sector)?))
    })
}

/// The words for bko-holt's `--fit` that make the file system on the device NAME,
/// mounted at AT, larger on a larger disk: `fit::one_raw` and `fit::pick_lv` in
/// holt/src/load/fit.rs.  `None`: there are none, or it isn't certain.
fn fit(layout: &Value, name: &str, at: &str) -> Option<String> {
    let (own, bytes) = device(layout, name)?;
    let content = own.get("content")?;
    // It makes these larger, and the first ones only where they fill their device.
    match content.get_str("type")? {
        "ext2" | "ext3" | "ext4" | "xfs" => {
            let blocks = content.get_u64("blocks")?;
            if blocks.checked_mul(content.get_u64("block_size")?)? != bytes {
                return None;
            }
        }
        "btrfs" | "f2fs" | "nilfs2" => {}
        _ => return None,
    }
    let volume = own.get("dm").is_some();
    let part = if volume {
        let [on] = own.arr_at(&["slaves"]) else {
            return None;
        };
        on.as_str()?
    } else {
        name
    };
    // The largest partition of its disk alone changes.
    let has = |d: &&Value| {
        let mut parts = d.arr_at(&["partitions"]).iter();
        parts.any(|p| p.get_str("name") == Some(part))
    };
    let disk = layout.arr_at(&["storage", "disks"]).iter().find(has)?;
    let parts = disk.arr_at(&["partitions"]);
    let sectors = |p: &Value| p.get_u64("sectors").unwrap_or(0);
    let most = parts.iter().map(sectors).max()?;
    let mut largest = parts.iter().filter(|p| sectors(p) == most);
    let one = largest.next()?.get_str("name") == Some(part) && largest.next().is_none();
    // An extended partition isn't moved, nor what is in it.
    let extended = |p: &Value| matches!(p.get_str("type"), Some("0x05" | "0x0f" | "0x85"));
    if !one || parts.iter().any(extended) {
        return None;
    }
    let disk = disk.get_str("name")?;
    if !volume {
        return Some(format!("{disk}=fill"));
    }
    // Of a group on this partition alone, the volume at `/`, if it is in one piece
    // after the other.
    let (vg, lv) = (own.str_at(&["dm", "vg"])?, own.str_at(&["dm", "lv"])?);
    let named = |v: &&Value, n: &str| v.get_str("name") == Some(n);
    let mut groups = layout.arr_at(&["storage", "lvm", "volume_groups"]).iter();
    let group = groups.find(|g| named(g, vg))?;
    let volumes = group.arr_at(&["logical_volumes"]);
    let segments = volumes.iter().find(|v| named(v, lv))?;
    let segments = segments.arr_at(&["segments"]);
    let plain = |s: &Value| {
        s.get_str("type") == Some("striped") && s.get_u64("stripe_count").unwrap_or(1) == 1
    };
    let origin = volumes.iter().flat_map(|v| v.arr_at(&["segments"]));
    let mut origin = origin.filter(|s| s.get_str("type") == Some("snapshot"));
    let grows = at == "/"
        && group.arr_at(&["physical_volumes"]).len() == 1
        && !segments.is_empty()
        && segments.iter().all(plain)
        && !origin.any(|s| [s.get_str("origin"), s.get_str("cow_store")].contains(&Some(lv)));
    grows.then(|| format!("{disk}=fill-lv"))
}

/// Warns where the files may not fit, by a rough count.
pub(super) fn plan(work: &mut Work<'_>, layout: &mut Value, answers: &Answers) {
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
    let one = |(p, need): &(&Place, u64)| {
        let holds = size(p.holds.bytes);
        let holds = match p.used {
            Some(used) => format!("{holds}, of which {} were in use", size(used)),
            None => format!("about {holds}"),
        };
        format!(
            "{}.  It holds {holds}, and restored they may take about {}",
            p.named(),
            size(*need)
        )
    };
    let all: Vec<String> = short.iter().map(one).collect();
    let mut remedies: Vec<String> = short.iter().map(|(p, _)| p.remedy(None)).collect();
    remedies.dedup();
    // The last one can be small, and is in none of the counts.
    let sets = names.sets.values().sum::<u64>() + 1;
    // On which of them the files of a mounted image come to lie.
    let at = |dir: &str| on(volumes.iter().copied(), dir.trim_matches('/').as_bytes());
    let images = left::images_with_files(work.facts);
    let images = images.iter().filter_map(|(dir, _)| places.get(at(dir)?));
    let snaps = if images
        .into_iter()
        .any(|p| short.iter().any(|(s, _)| *s == p))
    {
        ".  And what was in a mounted image, as a snap is one, comes back as files beside the image"
    } else {
        ""
    };
    let trees = if short.iter().any(|(p, _)| p.volume.is_btrfs()) {
        format!(".  But {BTRFS}")
    } else {
        String::new()
    };
    let words = Words {
        what: format!(
            "the files may not fit on {}",
            all.join(".  And they may not fit on ")
        ),
        why: format!(
            "{WHY}{snaps}.  There are {sets} sets, and most hold about {} each{trees}",
            size(PER_SET)
        ),
        risk: format!(
            "`unpack` stops for want of room, with the disks already erased.  Before that, \
             `bko-mondo check --layout FILE` counts how much room the files need: it reads the \
             whole backup, about as long as `unpack`, and writes nothing.  If they don't fit, {}",
            remedies.join(".  And ")
        ),
        ..Words::default()
    };
    work.marks.open(
        CODE,
        OpenKind::Possible,
        Vec::new(),
        (Whence::Derived, "the number of sets"),
        words,
    );
    assemble::opened(layout, work, answers);
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testing::*;
    use super::super::{Found, gather::fixture};
    use super::*;

    /// The real backup NAME.
    fn real(name: &str) -> Facts {
        super::super::facts::read(&fixture::load(name))
    }

    /// The open point of F with the answers SET, its text and what it leads to.
    fn point(f: &Facts, set: &[&str]) -> Option<(String, String)> {
        let v = made(f, set);
        let mut open = v.arr_at(&["mondo", "open"]).iter();
        let o = open.find(|o| o.get_str("code") == Some(CODE))?;
        let get = |k| o.get_str(k).unwrap().to_string();
        Some((get("what"), get("risk")))
    }

    fn sets(f: &mut Facts, dir: &str, n: u64) {
        f.names.sets.insert(vec![dir.into()], n);
    }

    fn of<'a>(all: &'a [Place], at: &str) -> &'a Place {
        all.iter().find(|p| p.at == at).unwrap()
    }

    /// They are in sets as all other files, and take room below the mount point.
    #[test]
    fn what_was_in_mounted_snaps_counts_and_is_a_reason() {
        let mut f = ubuefi();
        sets(&mut f, "usr", 700);
        let why = |f: &Facts| told(&made(f, &[]), CODE, "why").to_string();
        assert_eq!(point(&f, &[]), None);
        let snap = "/var/lib/snapd/snaps/core24_1643.snap /snap/core24/1643 squashfs ro,nodev";
        mount(&mut f, snap);
        below(&mut f, "snap/core24/1643", 9000);
        assert_eq!(point(&f, &[]), None);
        sets(&mut f, "snap/core24/1643", 200);
        let (what, _) = point(&f, &[]).unwrap();
        assert!(
            what.starts_with("the files may not fit on / (ext4 on vda2)"),
            "{what}"
        );
        let snaps = "comes back as files beside the image";
        assert!(why(&f).contains(snaps));
        // Not of too many others.
        f.names.sets.remove(&vec!["snap/core24/1643".to_string()]);
        sets(&mut f, "usr", 900);
        f.names.below.remove("snap/core24/1643");
        assert!(why(&f).contains(WHY) && !why(&f).contains(snaps));
    }

    /// The whole backup whose files didn't fit on a disk of the old size: 12794 MiB
    /// were in use on a larger one.
    #[test]
    fn the_real_one_that_did_not_fit_is_warned_of() {
        let (what, risk) = point(&real("elementary8"), &[]).unwrap();
        let want = "the files may not fit on / (ext4 on data/root).  It holds 11.4 GiB, of which 9.8 \
                    GiB were in use, and restored they may take about 13.2 GiB";
        assert_eq!(what, want);
        assert!(risk.contains("`--fit vda=fill-lv`"), "{risk}");
        let v = made(&real("elementary8"), &[]);
        assert_eq!(v.get_str("format"), Some(assemble::DRAFT));
    }

    #[test]
    fn those_that_did_fit_are_not() {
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
            assert_eq!(point(&real(name), &[]), None, "{name}");
        }
    }

    #[test]
    fn a_place_is_as_large_as_df_says_or_a_little_less_than_its_device() {
        let mut f = ubuefi();
        let v = made(&f, &[]);
        let root = of(&places(&f, &v), "/").clone();
        let bytes = device(&v, "vda2").unwrap().1;
        f.df = Found::Here(Vec::new());
        free(&mut f, "/dev/vda2", "/", bytes / 1024 / 100 * 97, 5000, 10);
        let by_df = of(&places(&f, &v), "/").clone();
        // But for the 16 MiB that an ext4 keeps for itself.
        let total = bytes / 1024 / 100 * 97 * 1024;
        assert_eq!(by_df.holds.bytes, total - (16 << 20));
        assert_eq!(by_df.holds.most, total);
        assert_eq!(by_df.used, Some(5000 << 10));
        // Another size than the file system has by now, or one that can't be.
        for (total, used) in [(bytes / 1024 / 2, 5), (bytes / 1024 + 1, 5), (99, 100)] {
            f.df = Found::Here(Vec::new());
            free(&mut f, "/dev/vda2", "/", total, used, 10);
            let without = of(&places(&f, &v), "/").clone();
            // Its journal has 64 MiB, and an inode 256 bytes.
            let own = (64 << 20) + 999_744 * 256;
            let own = own + bytes / 100 + (1 << 20) + (16 << 20);
            assert_eq!(without.holds.bytes, bytes - own, "{total} {used}");
            assert_eq!((without.holds.most, without.used), (bytes, None));
            assert_eq!((&without.at, &without.fit), (&root.at, &root.fit));
        }
    }

    /// A journal is counted where there is one, or where nobody says; and an XFS's log grows
    /// with its device.
    #[test]
    fn what_a_new_one_keeps_goes_by_its_kind() {
        const GIB: u64 = 1 << 30;
        let holds = |kind: &str, more: &str, bytes: u64| {
            let inode = if kind == "xfs" { 512 } else { 256 };
            let text = format!(r#"{{"block_size": 4096, "inode_size": {inode}{more}}}"#);
            let content = crate::json::parse(&text).unwrap();
            new_holds(&volume_of(kind, &content, "/"), &content, bytes, None)
        };
        let without = holds("ext4", r#", "features": ["extent"]"#, GIB);
        for more in ["", r#", "features": ["has_journal", "extent"]"#] {
            let less = without - holds("ext4", more, GIB);
            // 32 MiB, but for the 2 % of it that weren't taken off.
            assert!((31 << 20..=32 << 20).contains(&less), "{more}: {less}");
        }
        let ext2 = holds("ext2", "", GIB);
        assert!(ext2 > holds("ext3", "", GIB) + (31 << 20));
        // 1 TiB, with a log of 512 MiB, 2 % for the trees, 32 MiB and 5 MiB.
        let all = 1024 * GIB - GIB / 2;
        assert_eq!(
            holds("xfs", "", 1024 * GIB),
            all - all / 1000 * 20 - (37 << 20)
        );
    }

    /// What mke2fs 1.47.2, mkfs.xfs 6.13.0 and mkfs.fat made on files of these sizes, by
    /// `statfs`, in KiB: the device, the whole and what was free.  Of what an ext4 says is
    /// free its last 2 % or 16 MiB can't be written to; one large file took the last column,
    /// in whole MiB.
    #[test]
    fn a_new_file_system_holds_at_least_so_much() {
        const X: (&str, u64, u64) = ("xfs", 512, 0);
        const E: &str = "ext4";
        for ((kind, inode, inodes), block, device, total, free, took) in [
            (X, 4096, 307_200, 241_664, 221_360, 221_248),
            (X, 4096, 409_600, 344_064, 316_692, 0),
            (X, 4096, 524_288, 458_752, 423_440, 422_912),
            (X, 4096, 1_048_576, 983_040, 931_112, 930_816),
            (X, 4096, 2_097_152, 2_031_616, 1_959_628, 1_958_976),
            (X, 4096, 5_242_880, 5_177_344, 5_045_112, 5_044_672),
            (X, 4096, 14_680_064, 14_614_528, 14_301_592, 0),
            (X, 4096, 52_428_800, 52_363_264, 51_327_552, 0),
            (X, 4096, 943_718_400, 943_257_600, 925_163_532, 0),
            (X, 4096, 2_147_483_648, 2_146_435_072, 2_105_303_188, 0),
            (X, 1024, 307_200, 241_664, 213_675, 0),
            (X, 1024, 1_048_576, 983_040, 894_632, 0),
            (X, 1024, 52_428_800, 52_363_264, 48_088_227, 0),
            (X, 2048, 5_242_880, 5_177_344, 4_960_334, 0),
            (X, 16_384, 1_048_576, 983_040, 917_328, 0),
            (X, 16_384, 52_428_800, 52_363_264, 51_579_024, 0),
            (X, 32_768, 1_048_576, 965_216, 899_424, 0),
            (X, 65_536, 5_242_880, 5_078_400, 4_754_560, 0),
            ((E, 256, 16_384), 1024, 65_536, 56_037, 55_991, 54_272),
            ((E, 256, 16_384), 4096, 65_536, 57_300, 57_148, 0),
            ((E, 256, 76_912), 1024, 307_200, 277_623, 277_534, 273_408),
            ((E, 256, 32_768), 4096, 524_288, 498_900, 498_748, 487_424),
            ((E, 256, 65_536), 4096, 1_048_576, 996_780, 996_500, 979_968),
            ((E, 256, 400_192), 4096, 1_048_576, 910_976, 910_696, 0),
            (
                (E, 256, 131_072),
                4096,
                2_097_152,
                1_992_552,
                1_992_016,
                1_975_296,
            ),
            (
                (E, 256, 327_680),
                4096,
                5_242_880,
                5_074_592,
                5_073_288,
                5_056_512,
            ),
            ((E, 512, 327_680), 4096, 5_242_880, 4_992_672, 4_991_372, 0),
            (
                (E, 256, 917_504),
                1024,
                14_680_064,
                14_376_032,
                14_375_506,
                0,
            ),
            (
                (E, 256, 13_107_200),
                4096,
                209_715_200,
                205_314_024,
                205_311_948,
                0,
            ),
            (("ext3", 256, 62_464), 4096, 999_424, 966_120, 966_076, 0),
            (
                ("ext2", 256, 32_768),
                4096,
                524_288,
                515_668,
                515_644,
                515_072,
            ),
            (("vfat", 0, 0), 512, 524_288, 516_204, 516_203, 0),
            (("vfat", 0, 0), 4096, 307_200, 306_572, 306_568, 0),
            (("vfat", 0, 0), 2048, 102_400, 102_182, 102_182, 0),
        ] {
            let has = match kind {
                "ext4" => r#", "features": ["has_journal", "extent"]"#,
                "ext3" => r#", "features": ["has_journal"]"#,
                _ => "",
            };
            let n = if inodes == 0 {
                String::new()
            } else {
                format!(r#", "inodes": {inodes}"#)
            };
            let content = format!(r#"{{"block_size": {block}, "inode_size": {inode}{has}{n}}}"#);
            let content = crate::json::parse(&content).unwrap();
            let v = volume_of(kind, &content, "/");
            let name = format!("{kind} {block} {device}");
            // The old one by `df`, the same with a journal that an older mkfs made
            // smaller, and none.
            for df in [Some(total), Some((total + 50_000).min(device)), None] {
                let holds = new_holds(&v, &content, device * 1024, df.map(|t| t * 1024));
                let kib = holds / 1024;
                let full = kib / 103 * 100; // with this `Need::fits` says yes
                let of_it = df.is_none_or(|t| t == total);
                let holds = if of_it { kib } else { full };
                assert!(holds <= free, "{name}, {df:?}: {holds} of {free}");
                assert!(took == 0 || full <= took, "{name}, {df:?}: {full}, {took}");
                // Nor is it so little that a restore that fits is called too close.
                let least = free - free / 100 * 4 - 5000;
                assert!(kib >= least, "{name}, {df:?}: {kib} of {free}");
            }
        }
    }

    #[test]
    fn a_journal_is_as_large_as_mke2fs_makes_it() {
        for (blocks, want) in [
            (2047, 0),
            (2048, 1024),
            (32_768, 4096),
            (262_143, 4096),
            (262_144, 8192),
            (524_288, 16_384),
            (3_443_968, 16_384),
            (4 << 20, 32_768),
            (13_107_200, 65_536),
            (16 << 20, 131_072),
            (52_428_800, 262_144),
        ] {
            assert_eq!(journal(blocks), want, "{blocks}");
        }
    }

    #[test]
    fn the_warning_names_each_that_may_be_too_small() {
        let mut f = rlvm();
        sets(&mut f, "", 40);
        assert_eq!(point(&f, &[]), None);
        sets(&mut f, "boot", 45);
        assert_eq!(point(&f, &[]), None);
        sets(&mut f, "boot", 46);
        let (what, risk) = point(&f, &[]).unwrap();
        assert!(what.starts_with("the files may not fit on /boot (xfs on vda2).  It holds"));
        assert!(!what.contains("And on"), "{what}");
        assert!(risk.contains("a larger disk alone doesn't help /boot"));
        // The big files alone are enough.
        f.names.big_bytes = [(String::new(), 1 << 40)].into();
        let (what, _) = point(&f, &[]).unwrap();
        assert!(what.contains("on / (xfs on rl_rocky10-lvm/root).  It holds"));
        assert!(what.contains("about 1 TiB.  And they may not fit on /boot (xfs on vda2)."));
        // What two have between them is nobody's.
        f.names.big_bytes.clear();
        f.names.sets = [(vec![String::new(), "boot".into()], 100_000)].into();
        assert_eq!(point(&f, &[]), None);
    }

    /// Layouts, and the word for the file system at `/`.  They are bko-holt's to say:
    /// each was put to `fit_each` in holt/src/load/fit.rs, with a disk 8 GiB larger.
    pub(crate) fn fits() -> Vec<(&'static str, Value, Option<&'static str>)> {
        const VG: &str = "/storage/lvm/volume_groups/0";
        let (deb, lvm) = (made(&deb(), &[]), made(&rlvm(), &[]));
        let with = |v: &Value, change: &dyn Fn(&mut Value)| {
            let mut v = v.clone();
            change(&mut v);
            v
        };
        let root = format!("{VG}/logical_volumes/1");
        assert_eq!(at(&lvm, &format!("{root}/name")).as_str(), Some("root"));
        let push = |v: &mut Value, path: &str, one: Value| {
            let mut all = at(v, path).as_array().unwrap().clone();
            all.push(one);
            set(v, path, Value::Arr(all));
        };
        vec![
            ("a partition", deb.clone(), Some("vda=fill")),
            ("a volume", lvm.clone(), Some("vda=fill-lv")),
            (
                "one block less than its device",
                with(&deb, &|v| {
                    let path = "/storage/disks/0/partitions/2/content/blocks";
                    let n = at(v, path).as_u64().unwrap();
                    set(v, path, n - 1);
                }),
                None,
            ),
            (
                "not the largest",
                with(&deb, &|v| {
                    let path = "/storage/disks/0/partitions";
                    let n = at(v, &format!("{path}/2/sectors")).as_u64().unwrap();
                    set(v, &format!("{path}/1/sectors"), n + 8);
                }),
                None,
            ),
            (
                "as large as another",
                with(&deb, &|v| {
                    let path = "/storage/disks/0/partitions";
                    let n = at(v, &format!("{path}/2/sectors")).as_u64().unwrap();
                    set(v, &format!("{path}/1/sectors"), n);
                }),
                None,
            ),
            (
                "as large as one after it",
                with(&deb, &|v| {
                    let path = "/storage/disks/0/partitions";
                    let mut one = at(v, &format!("{path}/2")).clone();
                    set(&mut one, "/name", "vda9");
                    push(v, path, one);
                }),
                None,
            ),
            (
                "striped",
                with(&lvm, &|v| {
                    set(v, &format!("{root}/segments/0/stripe_count"), 2u64);
                }),
                None,
            ),
            (
                "of another kind",
                with(&lvm, &|v| {
                    set(v, &format!("{root}/segments/0/type"), "thin");
                }),
                None,
            ),
            (
                "with a snapshot",
                with(&lvm, &|v| {
                    let snapshot = r#"{"name": "s", "segments": [{"type": "snapshot",
                        "origin": "root", "cow_store": "swap", "extent_count": 1}]}"#;
                    let one = crate::json::parse(snapshot).unwrap();
                    push(v, &format!("{VG}/logical_volumes"), one);
                }),
                None,
            ),
            (
                "on two disks",
                with(&lvm, &|v| {
                    let path = format!("{VG}/physical_volumes");
                    let one = at(v, &format!("{path}/0")).clone();
                    push(v, &path, one);
                }),
                None,
            ),
        ]
    }

    #[test]
    fn only_words_that_bko_holt_takes_are_named() {
        for (name, v, want) in fits() {
            let all = places(&deb(), &v);
            assert_eq!(of(&all, "/").fit.as_deref(), want, "{name}");
        }
        // `fill-lv` grows the root's volume, and no other.
        let v = made(&rlvm(), &[]);
        let name = at(&v, "/storage/dm_devices").as_array().unwrap().iter();
        let mut name = name.filter(|d| d.str_at(&["dm", "lv"]) == Some("root"));
        let name = name.next().unwrap().get_str("name").unwrap();
        assert_eq!(fit(&v, name, "/").as_deref(), Some("vda=fill-lv"));
        assert_eq!(fit(&v, name, "/home"), None);
    }

    #[test]
    fn a_disk_that_is_larger_by_the_gain_is_enough() {
        let need = |likely| Need {
            likely,
            least: likely,
            most: likely + likely / 50,
            ..Need::default()
        };
        let ext4 = Volume::new("ext4", 4096);
        // Of elementary8.
        assert_eq!(gain(need(13_396_553_728), 12_263_636_992, &ext4), 2 * GIB);
        for likely in [1, GIB, 50 * GIB - 1, 50 * GIB, 7000 * GIB + 5] {
            for holds in [likely, likely - likely / 7, likely / 3] {
                // Of new room the file system takes some for itself.
                let new = holds + gain(need(likely), holds, &ext4) / 1000 * 984;
                let fits = need(likely).fits(Holds {
                    bytes: new,
                    most: new,
                    files: 0,
                    most_files: 0,
                });
                assert_eq!(fits, Fits::Yes, "{likely} {holds}");
                // A btrfs keeps an eighth of it.
                let btrfs = Volume::new("btrfs", 4096);
                let more = gain(need(likely), holds, &btrfs);
                let holds = Holds {
                    bytes: holds + more - btrfs.kept(more),
                    most: u64::MAX,
                    files: 0,
                    most_files: 0,
                };
                assert_eq!(need(likely).fits(holds), Fits::Yes, "{likely} {holds:?}");
            }
        }
    }

    /// `/` and `/home` are subvolumes of one btrfs, and have its room once; what was
    /// mounted by hand too.
    #[test]
    fn a_btrfs_is_one_place_whatever_is_mounted_of_it() {
        let mut f = on_btrfs(&[
            ("/", "subvol=@", "subvolid=256,subvol=/@"),
            ("/home", "subvol=@home", "subvolid=257,subvol=/@home"),
            ("/srv/x", "", "subvolid=258,subvol=/@x"),
        ]);
        let v = made(&f, &[]);
        let all = places(&f, &v);
        let root = of(&all, "/").clone();
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(root.also, ["/home", "/srv/x"]);
        assert_eq!(root.called, "btrfs on vda3");
        let total = 13_775_872 * 1024;
        assert_eq!(root.holds.bytes, total - total / 8);
        // It can hold more than it shows.
        assert_eq!((root.holds.most, root.holds.files), (u64::MAX, u64::MAX));
        assert_eq!(root.fit.as_deref(), Some("vda=fill"));
        assert_eq!(root.used, Some(1_932_948 << 10));
        // Twice as much for all data.
        for d in here(&mut f.df)
            .iter_mut()
            .filter(|d| d.device == "/dev/vda3")
        {
            d.total /= 2;
        }
        let half = of(&places(&f, &made(&f, &[])), "/").holds.bytes;
        assert_eq!(half, total / 2 - total / 16);
        // Without `df` it goes by the layout.
        here(&mut f.df).clear();
        assert_eq!(of(&places(&f, &v), "/").holds.bytes, root.holds.bytes);

        // Never a `No`, and never a `Yes` that isn't sure.
        let fill = |likely, most| Fill {
            place: root.clone(),
            need: Need {
                likely,
                least: likely,
                most,
                ..Need::default()
            },
        };
        assert_eq!(fill(5 * GIB, 6 * GIB).fits(), Fits::Yes);
        let much = fill(50 * GIB, 60 * GIB);
        assert_eq!(much.fits(), Fits::Unsure);
        let end = "and it holds 11.5 GiB: whether they fit can't be told beforehand";
        assert!(much.text().ends_with(end), "{}", much.text());
        assert!(much.remedy().unwrap().contains("`--fit vda=fill`"));
        assert_eq!(fill(10 * GIB, 12 * GIB).fits(), Fits::Unsure);
    }

    #[test]
    fn a_btrfs_that_may_be_too_small_is_warned_of_with_what_is_unknown() {
        let mut f = on_btrfs(&[("/", "subvol=@", "subvolid=256,subvol=/@")]);
        assert_eq!(point(&f, &[]), None);
        sets(&mut f, "usr", 900);
        let (what, risk) = point(&f, &[]).unwrap();
        assert!(
            what.starts_with("the files may not fit on / (btrfs on vda3)"),
            "{what}"
        );
        assert!(risk.contains("`--fit vda=fill`"), "{risk}");
        let v = made(&f, &[]);
        assert!(told(&v, CODE, "why").ends_with(BTRFS));
    }

    /// The real ones: what `df` had in all is more than there is for files.
    #[test]
    fn an_f2fs_and_a_nilfs2_keep_some_for_their_cleaners() {
        for (kind, total, less) in [
            // 6727 segments, of which mkfs.f2fs keeps some 130, and 3 % for its tables.
            (
                "f2fs",
                13_773_824_u64,
                131 * (2 << 20) + (27_551_744 * 512 / 100 * 3),
            ),
            ("nilfs2", 13_770_748, 13_770_748 * 1024 / 100 * 8),
        ] {
            let mut f = deb();
            root_is(&mut f, kind, "rw");
            let v = made(&f, &[]);
            let root = of(&places(&f, &v), "/").clone();
            assert_eq!(root.holds.bytes, total * 1024 - less, "{kind}");
            // No file takes less there than its blocks.
            assert_eq!(root.holds.most, total * 1024, "{kind}");
            assert_eq!(root.fit.as_deref(), Some("vda=fill"), "{kind}");
        }
    }

    /// What the restored elementary8 had, by its record: all, and the files alone.  And
    /// two that never were.
    #[test]
    fn how_full_it_gets_is_told_with_what_to_do() {
        let f = real("elementary8");
        let place = of(&places(&f, &made(&f, &[])), "/").clone();
        let fill = |likely, least| Fill {
            place: place.clone(),
            need: Need {
                likely,
                least,
                most: likely,
                ..Need::default()
            },
        };
        let start = "/ (ext4 on data/root): the files take about ";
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
            assert_eq!(f.text(), format!("{start}{text}"));
            let doc = f.json();
            assert_eq!(doc.get_str("fits"), Some(fits));
            assert_eq!(doc.get_u64("needs_bytes"), Some(likely));
            assert_eq!(doc.get_u64("holds_bytes"), Some(12_263_636_992));
            assert_eq!(doc.get_str("mounted_at"), Some("/"));
            assert_eq!(doc.get_str("fit"), Some("vda=fill-lv"));
            assert_eq!(doc.get_str("remedy").is_some(), fits != "yes");
            assert_eq!(f.remedy().is_some(), fits != "yes");
            // The number is there with the sentence that has it, and is the same.
            let more = doc.get_u64("larger_by_bytes");
            assert_eq!(more.is_some(), fits != "yes");
            assert!(more.is_none_or(|n| {
                let least = format!("at least {} larger", size(n));
                f.remedy().unwrap().contains(&least)
            }));
        }
        let short = fill(13_396_553_728, 13_247_111_168);
        assert_eq!(short.json().get_u64("larger_by_bytes"), Some(2 * GIB));
        // Where no `--fit` makes it larger a larger disk is no help, whatever its size.
        let mut stays = short;
        stays.place.fit = None;
        let doc = stays.json();
        assert!(doc.get("larger_by_bytes").unwrap().is_null());
        assert!(doc.get_str("remedy").unwrap().contains("doesn't help"));
        let want = "restore onto a disk that is at least 2 GiB larger than the old one, with `--fit \
                    vda=fill-lv` in each `bko-holt load` command: / gets the new room";
        assert_eq!(fill(13_396_553_728, 13_247_111_168).remedy().unwrap(), want);
    }

    /// Where only what directories and attributes can take is too much, and where the
    /// inodes are.
    #[test]
    fn what_else_can_be_too_little_is_told_too() {
        let f = real("elementary8");
        let place = of(&places(&f, &made(&f, &[])), "/").clone();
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
        let text = "/ (ext4 on data/root): the files take about 10.2 GiB, and up to 11.2 GiB \
                    with their directories and attributes, and it holds 11.4 GiB: that is too \
                    close to say whether they fit";
        assert_eq!(fill(need).text(), text);
        assert!(fill(need).remedy().unwrap().contains("at least 1 GiB"));
        let doc = fill(need).json();
        assert_eq!(doc.get_u64("needs_at_most_bytes"), Some(12_000_000_000));
        let of = |k| doc.get_u64(k);
        assert_eq!(of("needs_inodes"), Some(files));
        assert_eq!(of("holds_inodes"), Some(files));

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
        assert_eq!(with(files + 1).fits(), Fits::Unsure);
        let many = with(place.holds.most_files + 1);
        assert_eq!(many.fits(), Fits::No);
        let text = many.text();
        let start = "/ (ext4 on data/root): the files take about 10.2 GiB, and it holds 11.4 GiB.  \
                     They are ";
        assert!(text.starts_with(start), "{text}");
        let end = format!("and it has about {files} inodes: they don't fit");
        assert!(text.ends_with(&end), "{text}");
        let remedy = many.remedy().unwrap();
        assert!(remedy.starts_with("a larger disk alone doesn't help: / needs"));
        assert!(many.json().get("larger_by_bytes").unwrap().is_null());
    }

    #[test]
    fn a_file_system_has_so_many_inodes() {
        const TIB: u64 = 1 << 40;
        let content = |n: &str| crate::json::parse(n).unwrap();
        let none = content("{}");
        for (kind, content, bytes, want) in [
            ("ext4", content(r#"{"inodes": 65536}"#), 1, (65_524, 66_846)),
            ("ext4", none.clone(), 400 << 20, (101_364, u64::MAX)),
            // It is by the device that mke2fs decides, not by what is left of it.
            ("ext4", none.clone(), (GIB / 2) - 1, (129_749, u64::MAX)),
            ("ext4", none.clone(), GIB / 2, (32_429, u64::MAX)),
            ("ext2", none.clone(), GIB, (64_869, u64::MAX)),
            ("ext4", none.clone(), 5 * TIB, (166_094_427, u64::MAX)),
            ("ext4", none.clone(), 20 * TIB, (332_188_865, u64::MAX)),
            ("xfs", none.clone(), 100 * 512, (25, u64::MAX)),
            ("xfs", none.clone(), TIB, (TIB / 100 * 5 / 512, u64::MAX)),
            (
                "xfs",
                content(r#"{"inode_size": 1024}"#),
                100 * TIB,
                (TIB / 1024, u64::MAX),
            ),
            ("vfat", none.clone(), GIB, (u64::MAX, u64::MAX)),
            ("btrfs", none, GIB, (u64::MAX, u64::MAX)),
        ] {
            let got = inodes_of(kind, &content, bytes);
            assert_eq!(got, want, "{kind} {bytes}");
        }
    }

    #[test]
    fn a_volume_is_as_its_content_says() {
        let of = |f: &Facts, at: &str| {
            let all = places(f, &made(f, &[]));
            all.into_iter().find(|p| p.at == at).unwrap().volume
        };
        let esp = of(&ubuefi(), "/boot/efi");
        assert_eq!((esp.kind.as_str(), esp.block), ("vfat", 4096));
        let root = of(&rlvm(), "/");
        assert_eq!((root.kind.as_str(), root.inode), ("xfs", 512));
        // Of its whole device, as mkfs.xfs has it, 25 % can be inodes.
        let (f, v) = (rlvm(), made(&rlvm(), &[]));
        let bytes = 3_511_296 * 4096;
        let root = places(&f, &v).swap_remove(0);
        assert_eq!(root.holds.files, bytes / 100 * 25 / 512);
        let root = of(&deb(), "/");
        assert_eq!((root.block, root.inode), (4096, 256));
        let content = |c| crate::json::parse(c).unwrap();
        let of_xfs = |c| volume_of("xfs", &content(c), "/");
        let v = [of_xfs(r#"{"inode_size": 1024}"#), of_xfs("{}")];
        let v = v.map(|v| (v.inode, v.inode_least));
        assert_eq!(v, [(1024, 1024), (512, 256)]);
        assert!(!root.map && !root.packs);
        assert!(of(&real("devuan6"), "/").map);
        // An ext4 that was an ext3 once finds its blocks as that does.
        let content = crate::json::parse(r#"{"features": ["has_journal", "inline_data"]}"#);
        let v = volume_of("ext4", &content.unwrap(), "/x/");
        assert!(v.map && v.packs && v.has(b"x"));
    }

    /// Its room is there once, whatever is in either place.
    #[test]
    fn what_is_mounted_twice_is_one_place() {
        let mut f = deb();
        let mut v = made(&f, &[]);
        let path = "/storage/fstab";
        let mut lines = at(&v, path).as_array().unwrap().clone();
        let root = lines.iter().find(|l| l.get_str("file") == Some("/"));
        let mut again = root.unwrap().clone();
        set(&mut again, "/file", "/srv/x");
        lines.push(again);
        set(&mut v, path, Value::Arr(lines));
        let all = places(&f, &v);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].named(), "/ and /srv/x (ext4 on vda3)");
        assert!(all[0].volume.has(b"") && all[0].volume.has(b"srv/x"));
        let names = &mut f.names;
        names.sets = [(vec![String::new(), "srv/x".to_string()], 3)].into();
        let volumes: Vec<&Volume> = all.iter().map(|p| &p.volume).collect();
        assert_eq!(rough(names, &volumes), [3 * PER_SET, 0]);
        let need = Need::default();
        let doc = Fill {
            place: all[0].clone(),
            need,
        };
        let doc = doc.json();
        let also = doc.arr_at(&["also_mounted_at"]);
        assert_eq!(
            also.iter().map(|a| a.as_str()).collect::<Vec<_>>(),
            [Some("/srv/x")]
        );
    }
}
