//! What a dump says that can't fit: a filesystem bigger than the device it's
//! on (`problems`), an XFS mkfs.xfs won't make (`xfs_counts`), a volume group
//! whose sizes can't be counted (`vg_impossible`), a partition past its
//! target's table (`past_target`).
//!
//! A filesystem is bigger than its device when its superblock says more
//! blocks than the partition, LV, md array or LUKS mapping under it has.  No
//! source system made that; the dump is inconsistent (a device truncated
//! since, a superblock misread, or a filesystem grown past its partition),
//! and load would run a mkfs that can't fit (mke2fs ... 65536k on 28 MiB) or
//! make something else than the source had.  The kernel refuses such a
//! filesystem too: ext4's "block count exceeds size of device", XFS's
//! "filesystem size mismatch", btrfs's device `total_bytes` check, swapon's
//! "swap area shorter than signature indicates", md's "device too small".
//!
//! Each device's size is its own entry's (bytes; a partition's sectors are
//! the disk's logical sectors), and a filesystem is held to the device whose
//! entry holds it: inside LUKS, LVM or md that's the mapping's dm or md
//! device, smaller than the partition under it, and a zvol's its volsize.
//! Smaller than its device is normal and never said.  What has no size of its
//! own in the dump (UFS, ZFS, bcachefs) isn't checked, nor is an LVM PV.
//!
//! What load doesn't make (`unmade`: a guest's filesystem in a raw volume,
//! say) is held to its device too, but not to what a mkfs makes.  What a thin
//! pool's own devices show isn't theirs (`on_pools`), and is held to neither.

use super::codes::{Problem, ProblemCode};
use crate::json::Value;
use crate::report::human;

/// A dump's number in any spelling dump writes (a number, decimal text,
/// 0x-hex text): `Value::get_u64_lenient`, load's one rule.
fn u(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

/// What the content C needs of the device it's on, in bytes, and what that
/// is, as said to the user.  None where the dump doesn't say, or it isn't
/// checked.  A sum or product past 2^64 is the largest size there is, never
/// wrapped round to a small one.
fn needs(c: &Value) -> Option<(u64, String)> {
    // autorewritten
    match c.get_str("type").unwrap_or("") {
        "btrfs" => btrfs_needs(c),
        "crypto_LUKS" => luks_needs(c),
        "linux_raid_member" => md_member_needs(c),
        // v0 swap has no last_page: its header is a bitmap.
        "swap" if c.get_str("version") == Some("0") => None,
        // An ISO 9660 volume (a hybrid image) may start in one partition
        // and run past it; load doesn't make one.
        "" | "iso9660" => None,
        kind => {
            let blocks = || Some(u(c, "blocks")?.saturating_mul(u(c, "block_size")?));
            Some((u(c, "size_bytes").or_else(blocks)?, kind.to_string()))
        }
    }
}

/// A btrfs's own `total_bytes` is all its devices' together; this device's
/// is in its device item.  Without that, the total serves only where there is
/// one device, or the dump gives no count of them.
fn btrfs_needs(c: &Value) -> Option<(u64, String)> {
    let one_device = u(c, "num_devices").is_none_or(|n| n <= 1);
    let bytes = c
        .get("device")
        .and_then(|item| u(item, "total_bytes"))
        .or_else(|| u(c, "total_bytes").filter(|_| one_device))?;
    Some((bytes, "btrfs (its device item's total_bytes)".into()))
}

/// A LUKS container runs to its payload's end where the payload's size is
/// fixed; a dynamic one needs at least a sector past the payload's start.
fn luks_needs(c: &Value) -> Option<(u64, String)> {
    let segment = c.at(&["segments", "0"]);
    let in_segment = |k: &str| segment.and_then(|s| u(s, k));
    let start = in_segment("offset").or_else(|| u(c, "data_offset_bytes"))?;
    let (payload, what) = match in_segment("size") {
        Some(size) => (size, format!("payload {} at {}", human(size), human(start))),
        None => (512, format!("payload at {}", human(start))),
    };
    Some((start.saturating_add(payload), format!("LUKS container ({what})")))
}

/// An md member with a v1 superblock runs to its data area's end (the
/// kernel's `super_1_load` refuses a smaller device); 0.90's superblock has
/// only the size each member gives the array.
fn md_member_needs(c: &Value) -> Option<(u64, String)> {
    let size = |k: &str| u(c, k).filter(|&n| n > 0);
    if let Some((start, data)) = u(c, "data_offset_bytes").zip(size("data_size_bytes")) {
        let what = format!("md member (data {} at {})", human(data), human(start));
        return Some((start.saturating_add(data), what));
    }
    Some((size("component_size_bytes")?, "md member (component size)".into()))
}

/// The device's name as the plan gives it: a dm device with its mapping's.
pub(super) fn named(d: &Value) -> String {
    let name = d.get_str("name").unwrap_or("?");
    match d.str_at(&["dm", "dm_name"]) {
        Some(mapping) if mapping != name => format!("{name} ({mapping})"),
        _ => name.to_string(),
    }
}

/// That the content C of DEV, of SIZE bytes, is bigger than DEV, as said to
/// the user.  None where it fits, or what it needs isn't known.  A device of
/// unknown size (or 0, an empty drive's) holds anything.
fn past_device(dev: &str, size: Option<u64>, c: &Value) -> Option<String> {
    let size = size.filter(|&s| s > 0)?;
    let (need, what) = needs(c).filter(|&(need, _)| need > size)?;
    Some(format!(
        "{dev}: the dump's {what} is {} ({need} bytes), bigger than {dev} itself, {} ({size} bytes): the dump is inconsistent (a device truncated since, a superblock misread, or a filesystem grown past its partition), and load won't make what can't fit; check the source and dump it again",
        human(need),
        human(size)
    ))
}

/// Why mkfs.xfs can't make the XFS C of DEV again, whatever the device's
/// size, as said to the user; None for any other content.  Its counts don't
/// fit each other (`xfs_misfit`), or its log doesn't fit its group
/// (`xfs_log_misfit`), which mkfs.xfs finds only once the disk is wiped.
/// Sizes past 64 PiB, `from_json` refuses first (layout.rs
/// `impossible_numbers`).
pub(super) fn xfs_counts(dev: &str, c: &Value) -> Option<String> {
    // autorewritten
    if c.get_str("type") != Some("xfs") {
        return None;
    }
    if let Some(what) = xfs_misfit(c) {
        return Some(format!(
            "{dev}: the dump's xfs has {what}: mkfs.xfs makes no such XFS; the dump is damaged, or the superblock was; check the source and dump it again"
        ));
    }
    let what = xfs_log_misfit(c)?;
    Some(format!(
        "{dev}: the dump's xfs has {what}: mkfs.xfs (xfsprogs 5.19 and newer) makes no such log, and fails on it only once the disk is wiped; the dump is damaged, or an older mkfs.xfs or xfs_growfs left the XFS so; load can't make it again"
    ))
}

/// The XFS C's count K, in blocks; 0 is as good as none.
fn xfs_blocks(c: &Value, k: &str) -> Option<u64> {
    u(c, k).filter(|&n| n > 0)
}

/// The blocks of the XFS C's log where that is internal, as it is unless the
/// dump says otherwise.  An external one is on a device of its own, and in no
/// allocation group.
fn xfs_internal_log(c: &Value) -> Option<u64> {
    xfs_blocks(c, "log_blocks").filter(|_| c.get_bool("log_internal") != Some(false))
}

/// The first of the XFS C's counts that doesn't fit another:
/// - an allocation group bigger than the whole filesystem (mkfs.xfs: "agsize
///   too big");
/// - an internal log bigger than an allocation group: it lives in one;
/// - a stripe width that doesn't fit the stripe unit (`xfs_stripe_misfit`).
///
/// A single group bigger than its filesystem is no misfit: load makes it the
/// filesystem's size (commands.rs `xfs_group_past_fs`).  The log is held to
/// that size, and so is the group itself (`xfs_one_group_misfit`).
fn xfs_misfit(c: &Value) -> Option<String> {
    // autorewritten
    let log = xfs_internal_log(c);
    if let Some((ag, blocks, block_size)) = super::commands::xfs_group_past_fs(c) {
        return xfs_more("log_blocks", log, "blocks", Some(blocks))
            .or_else(|| xfs_stripe_misfit(c))
            .or_else(|| xfs_one_group_misfit(c, ag, blocks, block_size));
    }
    let ag = xfs_blocks(c, "ag_blocks");
    xfs_more("ag_blocks", ag, "blocks", xfs_blocks(c, "blocks"))
        .or_else(|| xfs_more("log_blocks", log, "ag_blocks", ag))
        .or_else(|| xfs_stripe_misfit(c))
}

/// That an XFS's COUNT, called NAME, is more than MOST, called BOUND.  None
/// where the dump lacks either.
fn xfs_more(name: &str, count: Option<u64>, bound: &str, most: Option<u64>) -> Option<String> {
    let (count, most) = count.zip(most).filter(|(count, most)| count > most)?;
    Some(format!("{name} {count}, more than its {bound} {most}"))
}

/// A stripe width that isn't a whole number of stripe units (the kernel's "SB
/// stripe unit/width mismatch"); a width of 0 beside a unit is one too.
fn xfs_stripe_misfit(c: &Value) -> Option<String> {
    let (unit, width) = xfs_blocks(c, "stripe_unit").zip(u(c, "stripe_width"))?;
    (width == 0 || width % unit != 0)
        .then(|| format!("stripe_width {width}, which isn't a multiple of its stripe_unit {unit}"))
}

/// Why mkfs.xfs makes no single group of all the BLOCKS (of `BLOCK_SIZE`
/// bytes) of the XFS C, whose own group is AG blocks: they aren't a whole
/// number of stripe units (mkfs.xfs rounds the group up to one, past the
/// filesystem: "agsize too big"), or are under its least group, 16 MiB.
fn xfs_one_group_misfit(c: &Value, ag: u64, blocks: u64, block_size: u64) -> Option<String> {
    // autorewritten
    let why = match xfs_blocks(c, "stripe_unit") {
        Some(unit) if blocks % unit != 0 => format!("aren't a multiple of its stripe_unit {unit}"),
        _ if blocks.saturating_mul(block_size) < super::fit::XFS_AG_MIN_BYTES => {
            "are under the 16 MiB mkfs.xfs makes a group of".into()
        }
        _ => return None,
    };
    Some(format!(
        "one allocation group of ag_blocks {ag}, more than its blocks {blocks}, and those {blocks} blocks, the group load makes, {why}"
    ))
}

/// An internal log of the XFS C bigger than mkfs.xfs makes room for in the
/// group it puts it in (commands.rs `xfs_log_room`): past what that group's
/// headers, reserves and, in group 0, the root directory's inode chunk leave,
/// which mkfs.xfs refuses; or past the end of a short last group of two, and
/// it fails writing that group.
fn xfs_log_misfit(c: &Value) -> Option<String> {
    // autorewritten
    let log = xfs_internal_log(c)?;
    let place = super::commands::xfs_log_room(c)?;
    let group = format!("group {} of {}", place.group, place.made.groups);
    if log > place.room {
        let kept = if place.group == 0 { ", reserves and the root directory's inode chunk" } else { " and reserves" };
        return Some(format!(
            "an internal log of log_blocks {log}, more than the {} blocks mkfs.xfs makes room for in {group}, the one it puts the log in: {} blocks less its headers{kept}",
            place.room, place.made.ag
        ));
    }
    (log > place.fits).then(|| {
        format!(
            "an internal log of log_blocks {log}, more than the {} blocks past the headers of {group}, the one mkfs.xfs puts the log in: the short last group, of {} blocks",
            place.fits, place.group_blocks
        )
    })
}

/// Why load can't work with volume group VG's sizes, which are counts of
/// extents in the dump, as said to the user:
/// - A thin pool or thin LV has no known size where the dump doesn't give
///   the extent size (lvmtext.rs `vg_summary` writes null for one that is
///   past 2^64 bytes).
/// - Extents that together are past 2^64 bytes: those of one LV's segments,
///   of all the LVs' striped segments, or of all the PVs.  `from_json` holds
///   each number to 64 PiB (layout.rs `impossible_numbers`), not a group's
///   sum of hundreds of them.
///
/// `thin_of`, fit.rs `resize_vg` and `fill_lv_at` ask it before they add any
/// of them up.
pub(crate) fn vg_impossible(vg: &Value) -> Option<String> {
    // autorewritten
    let extent_size = u(vg, "extent_size_bytes");
    let vg_name = vg.get_str("name").unwrap_or("?");
    let lvs = vg.arr_at(&["logical_volumes"]);
    for lv in lvs {
        let segments = lv.arr_at(&["segments"]);
        let lv_name = format!("{vg_name}/{}", lv.get_str("name").unwrap_or("?"));
        let thin = segments.iter().any(|s| matches!(s.get_str("type"), Some("thin-pool" | "thin")));
        if thin && extent_size.is_none() {
            return Some(format!(
                "the dump doesn't give {vg_name}'s extent size (extent_size_bytes), so the size of {lv_name} isn't known"
            ));
        }
        if extents_overflow(segments, "extent_count", extent_size) {
            return Some(past_all_disks(&format!("the extent_count of {lv_name}'s segments")));
        }
    }
    // (Only striped segments, linear ones among them, take the PVs' extents;
    // the other kinds, a RAID's or a thin LV's, lie on other LVs.)
    let striped = lvs
        .iter()
        .flat_map(|lv| lv.arr_at(&["segments"]))
        .filter(|s| s.get_str("type") == Some("striped"));
    if extents_overflow(striped, "extent_count", extent_size) {
        return Some(past_all_disks(&format!("the extent_count of {vg_name}'s logical volumes")));
    }
    if extents_overflow(vg.arr_at(&["physical_volumes"]), "pe_count", extent_size) {
        return Some(past_all_disks(&format!("the pe_count of {vg_name}'s physical volumes")));
    }
    None
}

/// Whether the extents that ENTRIES count in KEY are together past 2^64
/// bytes.  Where the extent size isn't known, or is 0, an extent is taken as a
/// byte: no sum in bytes is less than its count.
fn extents_overflow<'a>(
    entries: impl IntoIterator<Item = &'a Value>,
    key: &str,
    extent_size: Option<u64>,
) -> bool {
    // autorewritten
    entries
        .into_iter()
        .filter_map(|e| u(e, key))
        .try_fold(0, u64::checked_add)
        .and_then(|extents| extents.checked_mul(extent_size.unwrap_or(1).max(1)))
        .is_none()
}

fn past_all_disks(counts: &str) -> String {
    format!(
        "{counts} together is past 2^64 bytes, which no disk has: the dump is damaged, or the group's metadata was"
    )
}

/// The partitions of LAYOUT that end past where the table sfdisk makes on
/// their target lets them (`table_end`): sfdisk refuses such a table, after
/// the disk was wiped.  PAIRS: a source disk, its target's path and bytes, and
/// where its table ends when that moves (`Mapping::new_end`).
///
/// A partition the dump has past its own disk's end (a disk image cut short, a
/// disk that shows less than it did) can still be made on a target that holds
/// it.  A target smaller than its source is refused, or fitted, elsewhere; the
/// other systems' tables are written as they were (write-table).
pub(crate) fn past_target(
    layout: &super::layout::Layout,
    pairs: &[(String, String, u64, Option<u64>)],
) -> Vec<Problem> {
    // autorewritten
    let mut out = Vec::new();
    if crate::other::Family::of_layout(&layout.v).is_some() {
        return out;
    }
    for (src, path, bytes, new_end) in pairs {
        let Some(disk) = layout.disk(src).filter(|d| d.size_bytes <= *bytes) else {
            continue;
        };
        match table_end(disk, path, *bytes, *new_end) {
            Err(no_table) => out.push(no_table),
            Ok(end) => {
                let after_last = end.after_last();
                // (from_json holds each number to 64 PiB: no sum wraps.)
                let past = disk.parts.iter().filter(|p| p.start_lba.saturating_add(p.sectors) > after_last);
                out.extend(past.map(|p| partition_past_end(disk, path, p, &end)));
            }
        }
    }
    out
}

/// Where the partitions of a target's table must end.  Numbers alone, as most
/// disks need no more: `said` words them once a partition is past them.
enum TableEnd {
    /// MBR, or a disk with no table: the end of the disk, of SECTORS.
    Disk { sectors: u64 },
    /// GPT with a last-lba line in its script (`commands::gpt_last_lba`): the
    /// dump's last usable LBA, or where it is MOVED to with the table's end.
    Script { last: u64, moved: bool },
    /// GPT with none: the last usable LBA sfdisk gives it on a disk of
    /// SECTORS, before the backup's entries and header.
    Sfdisk { last: u64, sectors: u64, entry_sectors: u64 },
}

impl TableEnd {
    /// The sector after the last one a partition may have.
    fn after_last(&self) -> u64 {
        match self {
            Self::Disk { sectors } => *sectors,
            Self::Script { last, .. } | Self::Sfdisk { last, .. } => last + 1,
        }
    }

    /// What this end of DISK's table is, as said to the user.
    fn said(&self, disk: &super::layout::Disk) -> String {
        // autorewritten
        let sector_size = disk.sector_size;
        let (last, why) = match *self {
            Self::Disk { sectors } => {
                let on_source = disk.size_bytes / sector_size;
                return format!("the end of the disk ({on_source} sectors of {sector_size} bytes on the source, {sectors} here)");
            }
            Self::Script { last, moved: false } => {
                (last, ", the dump's last usable LBA, which a target of the source's size keeps".to_string())
            }
            // (`gpt_last_lba` keeps the dump's own partitions inside this one.)
            Self::Script { last, moved: true } => (last, ", the last usable LBA its table keeps here".to_string()),
            Self::Sfdisk { last, sectors, entry_sectors } => {
                (last, format!(": {}", less_the_backup(sectors, sector_size, entry_sectors)))
            }
        };
        format!("the last its GPT can use here (sector {last}{why})")
    }
}

/// What sfdisk's own last usable LBA of a GPT is reckoned from.  Both messages
/// give it in brackets: that a partition is past that LBA (`TableEnd::said`),
/// and that the dump's last usable LBA is (`table_end`).
fn less_the_backup(sectors: u64, sector_size: u64, entry_sectors: u64) -> String {
    format!("{sectors} sectors of {sector_size} bytes, less the backup GPT's header and its {entry_sectors} sectors of entries")
}

/// Where the table of DISK ends on its target PATH, of BYTES.  sfdisk takes no
/// last-lba line past its own last usable LBA: Err, that no such table can be
/// made.
fn table_end(disk: &super::layout::Disk, path: &str, bytes: u64, new_end: Option<u64>) -> Result<TableEnd, Problem> {
    // autorewritten
    use super::commands::{gpt_entry_sectors, gpt_last_lba, sfdisk_last_usable};
    let sectors = bytes / disk.sector_size;
    let Some(gpt) = disk.table.as_ref().filter(|t| t.kind == super::layout::TableKind::Gpt) else {
        return Ok(TableEnd::Disk { sectors });
    };
    let entry_sectors = gpt_entry_sectors(gpt.entry_count, disk.sector_size);
    let own = sfdisk_last_usable(sectors, entry_sectors);
    let Some(last) = gpt_last_lba(disk, gpt, new_end) else {
        return Ok(TableEnd::Sfdisk { last: own, sectors, entry_sectors });
    };
    if last <= own {
        return Ok(TableEnd::Script { last, moved: new_end.is_some() });
    }
    let text = format!(
        "{} -> {path}: the dump's GPT ends its usable sectors at {last}, past {own}, the last sfdisk gives a GPT of {} entries here ({}): the dump is damaged, or that disk's table was, and sfdisk makes no such table; a target that holds it takes it",
        disk.name,
        gpt.entry_count.unwrap_or(128),
        less_the_backup(sectors, disk.sector_size, entry_sectors)
    );
    Err(Problem::new(ProblemCode::LayoutInconsistent, text)
        .with("disk", disk.name.as_str())
        .with("last_usable_lba", last))
}

/// That the partition P of DISK ends past END, its table's on the target PATH.
/// P is given by its name; one with none, by its number, in the text and the
/// fields alike.
fn partition_past_end(disk: &super::layout::Disk, path: &str, p: &super::layout::Part, end: &TableEnd) -> Problem {
    // autorewritten
    let (called, key, id) = if p.name.is_empty() {
        (format!("number {}", p.number), "number", Value::from(p.number))
    } else {
        (p.name.clone(), "dev", Value::from(p.name.as_str()))
    };
    let text = format!(
        "{} -> {path}: the dump's partition {called} has {} sectors from sector {}, which end past {}: the dump is damaged, or that disk's table was, and sfdisk makes no such partition; a target that holds it takes it",
        disk.name,
        p.sectors,
        p.start_lba,
        end.said(disk)
    );
    Problem::new(ProblemCode::LayoutInconsistent, text).with("disk", disk.name.as_str()).with(key, id)
}

/// Every device of the dump V that load refuses V for (`refusals`), as the
/// plan's problems.
pub fn problems(v: &Value) -> Vec<Problem> {
    refusals(v)
        .into_iter()
        .map(|(dev, why)| Problem::new(ProblemCode::LayoutInconsistent, why).with("dev", dev))
        .collect()
}

/// Marks in the dump OUT as refused by load whatever `problems` will refuse
/// it for: a content bigger than its device, or an XFS mkfs.xfs won't make
/// again (an older mkfs.xfs's log, say, or one `xfs_growfs` left so).
pub(crate) fn warn(sys: &crate::sys::Sys, out: &Value) {
    for (_, why) in refusals(out) {
        sys.warn_refused(format!("{why}; bko-holt load refuses this layout; its files are backed up as usual"), None);
    }
}

/// Each device of the dump V that load refuses V for, and why; one check for
/// `problems` and `warn`.  That is an XFS that load makes and mkfs.xfs doesn't
/// (`xfs_counts`), and a filesystem, swap, LUKS container or md member bigger
/// than its device (`past_device`), whether load makes it or not, but not one
/// that a thin pool's own device shows (`on_pools`).
fn refusals(v: &Value) -> Vec<(String, String)> {
    // autorewritten
    let (unmade, on_pools) = (unmade(v), on_pools(v));
    // (The very same entry: another device may hold an equal one.)
    let among = |list: &[&Value], c: &Value| list.iter().any(|x| std::ptr::eq(*x, c));
    let mut out = Vec::new();
    for Device { name, size, content } in devices(v) {
        let Some(c) = content.filter(|c| !c.is_null()) else {
            continue;
        };
        let counts = xfs_counts(&name, c).filter(|_| !among(&unmade, c));
        let past = past_device(&name, size, c).filter(|_| !among(&on_pools, c));
        out.extend(counts.into_iter().chain(past).map(|why| (name.to_string(), why)));
    }
    out
}

/// What the dump V has on its thin pools' own devices (layout.rs
/// `thin_pool_own`: a pool's `_tdata` and `_tmeta`, its `-tpool`, the pool LV
/// and the sub-LVs under them).  The start of a pool's data is the chunk
/// written first into it, so they show the superblock of the thin LV that was
/// written first; that one is bigger than all of them in a pool that promises
/// more than it has, as thin pools do.  Nothing is wrong with such a dump, and
/// load makes nothing there: the thin LV is an entry of its own, held to its
/// own size.
fn on_pools(v: &Value) -> Vec<&Value> {
    v.arr_at(&["storage", "dm_devices"])
        .iter()
        .filter(|d| super::layout::thin_pool_own(v, d))
        .filter_map(|d| d.get("content"))
        .collect()
}

/// The contents in the dump V that load doesn't make: commands.rs `format`
/// passes over each.  So nothing a mkfs asks of one is asked of them, nor that
/// their numbers are ones a device has (layout.rs `impossible_numbers`); only
/// that each fits its device (`past_device`), but for a thin pool's.  One that
/// is passed over for two reasons is in the list twice.  They are
/// - what a thin pool's own devices show, a thin LV's (`on_pools`);
/// - what `format` makes nothing of for its kind (`passed_over`): NTFS and
///   exFAT, whose device comes back empty, swap on a system other than Linux,
///   and what another system has beside `FreeBSD`;
/// - some of what is on a disk or its partitions (`unmade_on_disk`), and on a
///   dm device or its partitions (`unmade_on_dms`).
pub(super) fn unmade(v: &Value) -> Vec<&Value> {
    // autorewritten
    let family = crate::other::Family::of_layout(v);
    let mut out = on_pools(v);
    let contents = devices(v).into_iter().filter_map(|d| d.content);
    out.extend(contents.filter(|c| super::commands::passed_over(c, family, false)));
    for d in v.arr_at(&["storage", "disks"]) {
        out.extend(unmade_on_disk(v, family, d));
    }
    out.extend(unmade_on_dms(v));
    out
}

/// What load doesn't make on the disk D of the dump V, of the system FAMILY:
/// - What a ZFS volume holds, or its partitions (a virtual machine's disk):
///   the volume comes back empty.  Not a LUKS container on the volume itself,
///   say (Ubuntu's keystore), which assemble makes.  A RAM disk's likewise.
/// - The leftover on a whole disk under an MBR table
///   (`Builder::leftover_under_table`).
/// - A raw partition's, which comes back as the bytes it was.
/// - The FAT of an unmounted ESP, written as it was (`esp_image`).
fn unmade_on_disk<'a>(v: &Value, family: Option<crate::other::Family>, d: &'a Value) -> Vec<&'a Value> {
    // autorewritten
    use super::commands::{Builder, MADE_BY_ASSEMBLE, passed_over};
    let emptied = crate::rawpart::unmapped_kind(d);
    let assembled = |c: &Value| MADE_BY_ASSEMBLE.contains(&c.get_str("type").unwrap_or(""));
    let leftover = || super::layout::disk_in(d).is_ok_and(|disk| Builder::leftover_under_table(v, &disk));
    let whole = d
        .get("content")
        .filter(|c| !c.is_null() && !assembled(c))
        .filter(|_| emptied || leftover());
    let on_partitions = partitions(d).filter_map(|p| {
        let whatever = emptied || given(p, "raw_partition");
        let imaged = p.get("esp_image").is_some();
        p.get("content").filter(|c| whatever || passed_over(c, family, imaged))
    });
    whole.into_iter().chain(on_partitions).collect()
}

/// What load doesn't make on the dm devices of the dump V:
/// - A raw volume's, and its partitions', which come back as the bytes they
///   were, whatever they are.
/// - What crypttab makes anew at each boot (`Layout::random_key_crypt`).
/// - GNOME OS's /usr, a dm-verity device over raw partitions.
fn unmade_on_dms(v: &Value) -> Vec<&Value> {
    // autorewritten
    let dms = v.arr_at(&["storage", "dm_devices"]);
    let is = |d: &Value, key: &str, what: &str| d.str_at(&["dm", key]) == Some(what);
    let gnomeos = super::gnomeos::of(v).is_some();
    // (Only a Layout can say whose key is random.  It takes a copy of the
    // dump, so it's made only where a device may have one: few dumps do.)
    let layout = dms
        .iter()
        .any(|d| is(d, "crypt_type", "PLAIN"))
        .then(|| super::layout::Layout { v: v.clone(), disks: Vec::new() });
    let new_at_boot = |d: &Value| {
        let name = d.get_str("name").unwrap_or("");
        layout.as_ref().is_some_and(|l| l.random_key_crypt(name).is_some())
    };
    let mut out = Vec::new();
    for d in dms {
        let raw = given(d, "raw_volume");
        if raw || new_at_boot(d) || (gnomeos && is(d, "target", "verity")) {
            out.extend(d.get("content"));
        }
        if raw {
            out.extend(partitions(d).filter_map(|p| p.get("content")));
        }
    }
    out
}

/// A device of the dump, its size in bytes (None where the dump gives none),
/// and what it holds.
struct Device<'a> {
    /// Most are the dump's own text, not copied.
    name: std::borrow::Cow<'a, str>,
    size: Option<u64>,
    content: Option<&'a Value>,
}

/// Every device of the dump V but its RAM disks, in its order: each disk, md
/// array, dm device and softraid volume, then its partitions; each followed by
/// the GELI provider on it.
fn devices(v: &Value) -> Vec<Device<'_>> {
    // autorewritten
    let mut out = Vec::new();
    for section in ["disks", "md_arrays", "dm_devices", "softraid_volumes"] {
        for d in v.arr_at(&["storage", section]) {
            if d.get_str("kind") == Some("ram") {
                continue;
            }
            out.push(Device { name: named(d).into(), size: u(d, "size_bytes"), content: d.get("content") });
            out.extend(geli_provider(d));
            let sector = u(d, "logical_sector_size").unwrap_or(512).max(512);
            for p in partitions(d) {
                let by_sectors = || Some(u(p, "sectors")?.saturating_mul(sector));
                out.push(Device {
                    name: p.get_str("name").unwrap_or("?").into(),
                    size: u(p, "size_bytes").or_else(by_sectors),
                    content: p.get("content"),
                });
                out.extend(geli_provider(p));
            }
        }
    }
    out
}

/// The partitions of the device D, its table's and then its BSD label's.
fn partitions(d: &Value) -> impl Iterator<Item = &Value> {
    d.arr_at(&["partitions"]).iter().chain(d.arr_at(&["label_partitions"]))
}

/// The GELI provider (`FreeBSD`'s) on the disk or partition D, where it has
/// one: its content is held to its provsize.
fn geli_provider(d: &Value) -> Option<Device<'_>> {
    let geli = d.get("geli").filter(|g| !g.is_null())?;
    let name = geli
        .get_str("provider")
        .map_or_else(|| format!("{}.eli", d.get_str("name").unwrap_or("?")).into(), Into::into);
    Some(Device { name, size: u(geli, "provsize"), content: geli.get("content") })
}

/// Whether D has a K that isn't null.
fn given(d: &Value, k: &str) -> bool {
    d.get(k).is_some_and(|x| !x.is_null())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::layout::{Layout, disk_in, impossible_numbers};
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;

    const M: u64 = 1 << 20;
    const G: u64 = 1 << 30;
    /// No problems, or no names: a `Problem` equals a `&str` that is its text,
    /// so a list of either compares with this one.
    const NONE: [&str; 0] = [];

    fn json(text: &str) -> Value {
        parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
    }

    /// The object V with each (key, JSON text) of CHANGES put in it.
    fn with(mut v: Value, changes: &[(&str, &str)]) -> Value {
        for (key, text) in changes {
            v.put(key, json(text));
        }
        v
    }

    /// A dump whose storage has SECTIONS, and MORE beside it.
    fn dump(sections: &str, more: &str) -> Value {
        json(&format!(r#"{{"storage": {{{sections}}}{more}}}"#))
    }

    /// An ext4 of BYTES.
    fn ext4(bytes: u64) -> String {
        format!(r#"{{"type": "ext4", "size_bytes": {bytes}}}"#)
    }

    /// The devices `problems` names, in its order.
    fn refused(v: &Value) -> Vec<String> {
        problems(v).iter().map(|p| p.str_field("dev").unwrap().to_string()).collect()
    }

    // ---- What a content needs of its device ----

    #[test]
    fn a_number_is_read_in_every_spelling_of_a_dump() {
        // autorewritten
        for (text, number) in [
            ("7", Some(7)),
            (r#""7""#, Some(7)),
            (r#""0x1f""#, Some(31)),
            ("18446744073709551615", Some(u64::MAX)),
            (r#""0X1f""#, None),
            (r#""dynamic""#, None),
            ("-1", None),
            ("null", None),
        ] {
            assert_eq!(u(&json(&format!(r#"{{"n": {text}}}"#)), "n"), number, "{text}");
        }
        assert_eq!(u(&json("{}"), "n"), None);
    }

    #[test]
    fn what_each_content_needs() {
        // autorewritten
        let device_item = "btrfs (its device item's total_bytes)";
        for (content, bytes, what) in [
            // Any filesystem: its bytes, or else its blocks.
            (r#""type": "ext4", "size_bytes": 5000, "blocks": 9, "block_size": 1024"#, 5000, "ext4"),
            (r#""type": "ext2", "blocks": 9, "block_size": 1024"#, 9216, "ext2"),
            (r#""type": "vfat", "size_bytes": "0x200""#, 512, "vfat"),
            (r#""type": "swap", "version": "1", "size_bytes": 8192"#, 8192, "swap"),
            (r#""type": "swap", "size_bytes": 8192"#, 8192, "swap"),
            // A btrfs: its device item's, or its own where that's its only device.
            (r#""type": "btrfs", "total_bytes": 90, "num_devices": 2, "device": {"total_bytes": 40}"#, 40, device_item),
            (r#""type": "btrfs", "total_bytes": 90, "num_devices": 1, "device": {}"#, 90, device_item),
            (r#""type": "btrfs", "total_bytes": 90"#, 90, device_item),
            // LUKS: to its payload's end, or a sector of it.
            (r#""type": "crypto_LUKS", "segments": [{"offset": "4096", "size": "1024"}]"#, 5120, "LUKS container (payload 1 KiB at 4 KiB)"),
            (r#""type": "crypto_LUKS", "segments": [{"offset": "4096", "size": "dynamic"}]"#, 4608, "LUKS container (payload at 4 KiB)"),
            (r#""type": "crypto_LUKS", "segments": [{"offset": "4096"}], "data_offset_bytes": 9"#, 4608, "LUKS container (payload at 4 KiB)"),
            (r#""type": "crypto_LUKS", "data_offset_bytes": 2048"#, 2560, "LUKS container (payload at 2 KiB)"),
            // md: its data area, or else the size it gives the array.
            (r#""type": "linux_raid_member", "data_offset_bytes": 1024, "data_size_bytes": 2048, "component_size_bytes": 9"#, 3072, "md member (data 2 KiB at 1 KiB)"),
            (r#""type": "linux_raid_member", "data_offset_bytes": 0, "data_size_bytes": 1"#, 1, "md member (data 1 B at 0 B)"),
            (r#""type": "linux_raid_member", "data_offset_bytes": 1024, "data_size_bytes": 0, "component_size_bytes": 9"#, 9, "md member (component size)"),
            (r#""type": "linux_raid_member", "data_size_bytes": 2048, "component_size_bytes": 9"#, 9, "md member (component size)"),
        ] {
            assert_eq!(needs(&json(&format!("{{{content}}}"))), Some((bytes, what.to_string())), "{content}");
        }
    }

    #[test]
    fn what_isnt_held_to_its_device() {
        // autorewritten
        for content in [
            r#""type": "ufs""#,
            r#""type": "LVM2_member", "device_size": 999"#,
            r#""type": "ext4", "blocks": 9"#,
            r#""type": "ext4", "block_size": 1024"#,
            r#""type": "swap", "version": "0", "size_bytes": 999"#,
            r#""type": "iso9660", "size_bytes": 999"#,
            r#""type": "", "size_bytes": 999"#,
            r#""size_bytes": 999"#,
            // All its devices' bytes together.
            r#""type": "btrfs", "total_bytes": 999, "num_devices": 2"#,
            r#""type": "crypto_LUKS", "segments": [{"size": "999"}]"#,
            r#""type": "linux_raid_member", "component_size_bytes": 0"#,
            r#""type": "linux_raid_member", "data_offset_bytes": 1024"#,
        ] {
            assert_eq!(needs(&json(&format!("{{{content}}}"))), None, "{content}");
        }
    }

    /// Sizes that add or multiply past 2^64 bytes, a crafted dump's, are the
    /// largest there is, not wrapped round to a small one.
    #[test]
    fn a_need_past_u64_is_the_largest_there_is() {
        for content in [
            r#""type": "ext4", "blocks": 9223372036854775807, "block_size": 4096"#,
            r#""type": "crypto_LUKS", "segments": [{"offset": "4096", "size": "18446744073709551615"}]"#,
            r#""type": "crypto_LUKS", "data_offset_bytes": 18446744073709551615"#,
            r#""type": "linux_raid_member", "data_offset_bytes": 1024, "data_size_bytes": 18446744073709551615"#,
        ] {
            assert_eq!(needs(&json(&format!("{{{content}}}"))).map(|(bytes, _)| bytes), Some(u64::MAX), "{content}");
        }
    }

    #[test]
    fn a_dm_device_is_named_with_its_mapping() {
        // autorewritten
        for (device, name) in [
            (r#"{"name": "vda1"}"#, "vda1"),
            (r#"{"name": "dm-0", "dm": {"dm_name": "vg0-root"}}"#, "dm-0 (vg0-root)"),
            (r#"{"name": "root", "dm": {"dm_name": "root"}}"#, "root"),
            (r#"{"dm": {"dm_name": "root"}}"#, "? (root)"),
            ("{}", "?"),
        ] {
            assert_eq!(named(&json(device)), name);
        }
    }

    /// A full 64 MiB ext4 on a 28 MiB vda2: the dump this check was made for.
    #[test]
    fn a_content_bigger_than_its_device() {
        // autorewritten
        let content = json(&ext4(64 * M));
        assert_eq!(
            past_device("vda2", Some(28 * M), &content).as_deref(),
            Some(
                "vda2: the dump's ext4 is 64 MiB (67108864 bytes), bigger than vda2 itself, 28 MiB (29360128 bytes): the dump is inconsistent (a device truncated since, a superblock misread, or a filesystem grown past its partition), and load won't make what can't fit; check the source and dump it again"
            )
        );
        assert!(past_device("vda2", Some(64 * M - 1), &content).is_some());
        assert_eq!(past_device("vda2", Some(64 * M), &content), None);
        // A device of no known size.
        assert_eq!(past_device("vda2", Some(0), &content), None);
        assert_eq!(past_device("vda2", None, &content), None);
    }

    // ---- XFS counts ----

    /// A 16 MiB XFS of four groups, with CHANGES.
    fn xfs(changes: &[(&str, &str)]) -> Value {
        let base = r#"{"type": "xfs", "block_size": 4096, "blocks": 4096, "ag_count": 4, "ag_blocks": 1024, "log_blocks": 100}"#;
        with(json(base), changes)
    }

    /// One whose single group of 32 MiB is past its 16 MiB, with CHANGES.
    fn one_group(changes: &[(&str, &str)]) -> Value {
        with(xfs(&[("ag_count", "1"), ("ag_blocks", "8192"), ("log_blocks", "1024")]), changes)
    }

    #[test]
    fn xfs_counts_that_fit() {
        // autorewritten
        for content in [
            xfs(&[]),
            xfs(&[("ag_blocks", "4096")]),
            xfs(&[("stripe_unit", "16"), ("stripe_width", "48")]),
            xfs(&[("stripe_unit", "16"), ("stripe_width", "16")]),
            xfs(&[("stripe_unit", "0"), ("stripe_width", "24")]),
            xfs(&[("stripe_unit", "16")]),
            // Not a group's: an external log.
            xfs(&[("log_internal", "false"), ("log_blocks", "9999")]),
            // A count of 0 is none.
            xfs(&[("blocks", "0")]),
            xfs(&[("ag_blocks", "0"), ("log_blocks", "9999")]),
            // One group past its filesystem is made the filesystem's size, up
            // to a group of 1 TiB.
            one_group(&[]),
            one_group(&[("ag_blocks", "268435456")]),
            one_group(&[("stripe_unit", "16"), ("stripe_width", "32")]),
            one_group(&[("log_internal", "false"), ("log_blocks", "9999")]),
            // Not an XFS.
            xfs(&[("type", r#""ext4""#), ("ag_blocks", "9999")]),
            xfs(&[("type", "null"), ("ag_blocks", "9999")]),
        ] {
            assert_eq!(xfs_counts("vda1", &content), None, "{}", content.compact());
        }
    }

    #[test]
    fn xfs_counts_no_mkfs_makes() {
        // autorewritten
        let group = "one allocation group of ag_blocks 8192, more than its blocks";
        let made = "blocks, the group load makes,";
        let width_24 = "stripe_width 24, which isn't a multiple of its stripe_unit 16";
        let stripes_24 = [("stripe_unit", "16"), ("stripe_width", "24")];
        for (content, what) in [
            (xfs(&[("ag_blocks", "4097")]), "ag_blocks 4097, more than its blocks 4096".to_string()),
            (xfs(&[("log_blocks", "1025")]), "log_blocks 1025, more than its ag_blocks 1024".into()),
            (xfs(&[("log_blocks", "1025"), ("log_internal", "true")]), "log_blocks 1025, more than its ag_blocks 1024".into()),
            (xfs(&stripes_24), width_24.into()),
            (xfs(&[("stripe_unit", "16"), ("stripe_width", "0")]), "stripe_width 0, which isn't a multiple of its stripe_unit 16".into()),
            // The first of several: the group, the log, the stripes.
            (with(xfs(&stripes_24), &[("ag_blocks", "4097"), ("log_blocks", "4098")]), "ag_blocks 4097, more than its blocks 4096".into()),
            (with(xfs(&stripes_24), &[("log_blocks", "1025")]), "log_blocks 1025, more than its ag_blocks 1024".into()),
            // A group past its filesystem that isn't the only one, or isn't
            // known to be, or is past 1 TiB (a damaged superblock).
            (one_group(&[("ag_count", "2")]), "ag_blocks 8192, more than its blocks 4096".into()),
            (one_group(&[("ag_count", "null")]), "ag_blocks 8192, more than its blocks 4096".into()),
            (one_group(&[("ag_blocks", "268435457")]), "ag_blocks 268435457, more than its blocks 4096".into()),
            // The only one, which is made the filesystem's size.
            (one_group(&[("log_blocks", "4097")]), "log_blocks 4097, more than its blocks 4096".into()),
            (one_group(&stripes_24), width_24.into()),
            (
                one_group(&[("blocks", "4100"), ("stripe_unit", "16"), ("stripe_width", "32")]),
                format!("{group} 4100, and those 4100 {made} aren't a multiple of its stripe_unit 16"),
            ),
            (
                one_group(&[("blocks", "4095")]),
                format!("{group} 4095, and those 4095 {made} are under the 16 MiB mkfs.xfs makes a group of"),
            ),
            // The first of several: the log, the stripes, their unit, 16 MiB.
            (with(one_group(&stripes_24), &[("blocks", "4095"), ("log_blocks", "4096")]), "log_blocks 4096, more than its blocks 4095".into()),
            (with(one_group(&stripes_24), &[("blocks", "4095")]), width_24.into()),
            (
                one_group(&[("blocks", "4095"), ("stripe_unit", "16")]),
                format!("{group} 4095, and those 4095 {made} aren't a multiple of its stripe_unit 16"),
            ),
        ] {
            assert_eq!(
                xfs_counts("dm-0 (vg0-x)", &content),
                Some(format!(
                    "dm-0 (vg0-x): the dump's xfs has {what}: mkfs.xfs makes no such XFS; the dump is damaged, or the superblock was; check the source and dump it again"
                )),
                "{}",
                content.compact()
            );
        }
    }

    /// The biggest log that mkfs.xfs 6.13.0 and 6.18.0 take in the group they
    /// put it in is no problem, and a block more is refused, before the wipe.
    #[test]
    fn an_xfs_log_mkfs_makes_no_room_for() {
        // autorewritten
        let features = ("features", r#"["crc", "finobt", "reflink", "sparse"]"#);
        let of = |blocks, groups, ag| xfs(&[("blocks", blocks), ("ag_count", groups), ("ag_blocks", ag), features]);
        let log_of = |content: &Value, blocks: u64| with(content.clone(), &[("log_blocks", &blocks.to_string())]);
        let in_group_0 = |blocks| format!("group 0 of 1, the one it puts the log in: {blocks} blocks less its headers, reserves and the root directory's inode chunk");
        let makes_room = "blocks mkfs.xfs makes room for in";
        // Two groups of 8192 blocks, but the last has only 5120.
        let short_last = || of("13312", "2", "8192");
        let past_short_last = "blocks past the headers of group 1 of 2, the one mkfs.xfs puts the log in: the short last group, of 5120 blocks";
        let refusal = |log: u64, most: u64, what: &str| {
            Some(format!(
                "vda1: the dump's xfs has an internal log of log_blocks {log}, more than the {most} {what}: mkfs.xfs (xfsprogs 5.19 and newer) makes no such log, and fails on it only once the disk is wiped; the dump is damaged, or an older mkfs.xfs or xfs_growfs left the XFS so; load can't make it again"
            ))
        };
        for (content, most, what) in [
            (of("4096", "1", "4096"), 4053, format!("{makes_room} {}", in_group_0(4096))),
            // One group past its filesystem, made its size.
            (of("4096", "1", "8192"), 4053, format!("{makes_room} {}", in_group_0(4096))),
            // A 1 MiB stripe unit: twice it for the root inode chunk.
            (
                with(of("4096", "1", "4096"), &[("stripe_unit", "256"), ("stripe_width", "512")]),
                3573,
                format!("{makes_room} {}", in_group_0(4096)),
            ),
            // A last group of 10 MiB, which mkfs.xfs leaves out.
            (of("10752", "2", "8192"), 8149, format!("{makes_room} {}", in_group_0(8192))),
            (
                of("16384", "4", "4096"),
                4085,
                format!("{makes_room} group 2 of 4, the one it puts the log in: 4096 blocks less its headers and reserves"),
            ),
            (short_last(), 5114, past_short_last.into()),
        ] {
            assert_eq!(xfs_counts("vda1", &log_of(&content, most)), None, "{what}");
            assert_eq!(xfs_counts("vda1", &log_of(&content, most + 1)), refusal(most + 1, most, &what));
            let external = with(log_of(&content, most + 1), &[("log_internal", "false")]);
            assert_eq!(xfs_counts("vda1", &external), None, "{what}");
        }
        // In the short last one, a log is held first to what mkfs.xfs makes
        // room for in a whole one.
        let whole = format!("{makes_room} group 1 of 2, the one it puts the log in: 8192 blocks less its headers and reserves");
        for (log, most, what) in [(8181, 5114, past_short_last), (8182, 8181, &whole)] {
            assert_eq!(xfs_counts("vda1", &log_of(&short_last(), log)), refusal(log, most, what));
        }
    }

    // ---- Volume group sizes ----

    /// The volume group vg0 with an extent size of EXTENT (JSON), the LVs LVS
    /// (each a name and its segments' types and extents), and PVs of PVS
    /// extents.
    fn vg(extent: &str, lvs: &[(&str, &[(&str, u64)])], pvs: &[u64]) -> Value {
        // autorewritten
        let segment = |(kind, n): &(&str, u64)| format!(r#"{{"type": "{kind}", "extent_count": {n}}}"#);
        let list = |items: Vec<String>| items.join(", ");
        let lv = |(name, segments): &(&str, &[(&str, u64)])| {
            format!(r#"{{"name": "{name}", "segments": [{}]}}"#, list(segments.iter().map(segment).collect()))
        };
        let pv = |n: &u64| format!(r#"{{"pe_count": {n}}}"#);
        json(&format!(
            r#"{{"name": "vg0", "extent_size_bytes": {extent}, "logical_volumes": [{}], "physical_volumes": [{}]}}"#,
            list(lvs.iter().map(lv).collect()),
            list(pvs.iter().map(pv).collect())
        ))
    }

    /// Half of 2^64 bytes, in extents of 4 MiB.
    const HALF: u64 = 1 << 41;

    #[test]
    fn volume_groups_load_can_count() {
        // autorewritten
        for group in [
            json("{}"),
            vg("4194304", &[("a", &[("striped", HALF), ("striped", HALF - 1)])], &[HALF, HALF - 1]),
            // No extent size, and no thin LV that needs it.
            vg("null", &[("a", &[("striped", 100)])], &[u64::MAX]),
            // An extent size of 0 is one given.
            vg("0", &[("a", &[("thin", 100)])], &[u64::MAX]),
            // Only the striped segments of several LVs are added up.
            vg("4194304", &[("a", &[("raid1", HALF)]), ("b", &[("thin", HALF)]), ("c", &[("striped", HALF)])], &[]),
        ] {
            assert_eq!(vg_impossible(&group), None, "{}", group.compact());
        }
    }

    #[test]
    fn volume_groups_load_cant_count() {
        // autorewritten
        let unknown = |lv: &str| {
            format!("the dump doesn't give vg0's extent size (extent_size_bytes), so the size of vg0/{lv} isn't known")
        };
        let past = |what: &str| {
            format!("the {what} together is past 2^64 bytes, which no disk has: the dump is damaged, or the group's metadata was")
        };
        let a_past: &[(&str, u64)] = &[("raid1", HALF), ("raid1", HALF)];
        let half: &[(&str, u64)] = &[("striped", HALF)];
        for (group, why) in [
            (vg("null", &[("a", &[("striped", 1)]), ("p", &[("thin-pool", 1)])], &[]), unknown("p")),
            (vg("null", &[("t", &[("striped", 1), ("thin", 1)])], &[]), unknown("t")),
            (vg("4194304", &[("a", a_past)], &[]), past("extent_count of vg0/a's segments")),
            (vg("4194304", &[("a", half), ("b", half)], &[]), past("extent_count of vg0's logical volumes")),
            (vg("4194304", &[], &[HALF, HALF]), past("pe_count of vg0's physical volumes")),
            // Counts past 2^64 themselves, whatever the size of an extent.
            (vg("null", &[], &[u64::MAX, 1]), past("pe_count of vg0's physical volumes")),
            (vg("0", &[], &[u64::MAX, 1]), past("pe_count of vg0's physical volumes")),
            // The first of several: each LV in turn, all of them, the PVs.
            (vg("null", &[("t", &[("thin", u64::MAX), ("thin", 1)])], &[]), unknown("t")),
            (vg("null", &[("a", &[("raid1", u64::MAX), ("raid1", 1)]), ("t", &[("thin", 1)])], &[]), past("extent_count of vg0/a's segments")),
            (vg("4194304", &[("b", half), ("c", half), ("a", a_past)], &[HALF, HALF]), past("extent_count of vg0/a's segments")),
            (vg("4194304", &[("b", half), ("c", half)], &[HALF, HALF]), past("extent_count of vg0's logical volumes")),
        ] {
            assert_eq!(vg_impossible(&group), Some(why), "{}", group.compact());
        }
        // A group and an LV with no names.
        let nameless = json(r#"{"logical_volumes": [{"segments": [{"type": "thin"}]}]}"#);
        assert_eq!(
            vg_impossible(&nameless).as_deref(),
            Some("the dump doesn't give ?'s extent size (extent_size_bytes), so the size of ?/? isn't known")
        );
    }

    // ---- Partitions past the target's table ----

    /// A disk NAME of BYTES in sectors of SS bytes, with the partition table
    /// TABLE (JSON) and PARTS, each a name, a number, a start and sectors.
    fn disk(name: &str, bytes: u64, ss: u64, table: &str, parts: &[(&str, u32, u64, u64)]) -> Value {
        // autorewritten
        let parts: Vec<String> = parts
            .iter()
            .map(|(name, number, start, sectors)| {
                format!(r#"{{"name": "{name}", "number": {number}, "start_lba": {start}, "sectors": {sectors}, "type": "0x83"}}"#)
            })
            .collect();
        json(&format!(
            r#"{{"name": "{name}", "size_bytes": {bytes}, "logical_sector_size": {ss}, "partition_table": {table}, "partitions": [{}]}}"#,
            parts.join(", ")
        ))
    }

    fn layout(disks: &[Value]) -> Layout {
        Layout { v: json("{}"), disks: disks.iter().map(|d| disk_in(d).unwrap()).collect() }
    }

    /// `past_target` of the one disk D on /dev/sdq, of BYTES.  A bigger target
    /// moves the table's end to its own.
    fn onto(d: &Value, bytes: u64) -> Vec<Problem> {
        let moved = (Some(bytes) != d.get_u64("size_bytes")).then_some(bytes);
        past_target(&layout(std::slice::from_ref(d)), &[("sda".into(), "/dev/sdq".into(), bytes, moved)])
    }

    /// The problem of a partition of sda past END.
    fn past_end(called: &str, start: u64, sectors: u64, end: &str) -> String {
        format!(
            "sda -> /dev/sdq: the dump's partition {called} has {sectors} sectors from sector {start}, which end past {end}: the dump is damaged, or that disk's table was, and sfdisk makes no such partition; a target that holds it takes it"
        )
    }

    /// What is said of a partition that ends a sector past LAST, on a disk of
    /// SIZE bytes in sectors of SS bytes with the partition table TABLE, onto a
    /// target of TARGET bytes.  Asserts that one that ends at LAST fits there.
    fn sector_more(size: u64, ss: u64, table: &str, last: u64, target: u64) -> String {
        let to = |end: u64| disk("sda", size, ss, table, &[("sda1", 1, 40, end - 40 + 1)]);
        assert_eq!(onto(&to(last), target), NONE, "{table} {size} {ss}: {last} on {target}");
        let p = onto(&to(last + 1), target);
        assert_eq!(p.len(), 1, "{table} {size} {ss}: {last} on {target}");
        p[0].text.clone()
    }

    #[test]
    fn an_mbr_partition_past_the_end_of_the_disk() {
        // autorewritten
        for (size, ss) in [(M, 512), (M, 4096), (16 << 40, 512), (1 << 50, 4096)] {
            let n = size / ss;
            for table in [r#"{"type": "dos"}"#, "null"] {
                for (target, here) in [(size, n), (size + ss, n + 1), (size + ss - 1, n)] {
                    assert_eq!(
                        sector_more(size, ss, table, here - 1, target),
                        past_end("sda1", 40, here - 40 + 1, &format!("the end of the disk ({n} sectors of {ss} bytes on the source, {here} here)"))
                    );
                }
            }
        }
    }

    #[test]
    fn a_gpt_partition_past_the_last_usable_sector() {
        // autorewritten
        // sfdisk's own last usable LBA, before the backup's entries (128 of
        // them where the dump doesn't say) and header.
        for (size, ss, table, entries) in [
            (M, 512, r#"{"type": "gpt"}"#, 32),
            (M, 4096, r#"{"type": "gpt"}"#, 4),
            (16 << 40, 512, r#"{"type": "gpt"}"#, 32),
            (M, 512, r#"{"type": "gpt", "entry_count": 4}"#, 1),
        ] {
            for target in [size, size + ss] {
                let here = target / ss;
                let last = here - 1 - entries - 1;
                let end = format!("the last its GPT can use here (sector {last}: {here} sectors of {ss} bytes, less the backup GPT's header and its {entries} sectors of entries)");
                assert_eq!(sector_more(size, ss, table, last, target), past_end("sda1", 40, last - 40 + 2, &end));
            }
        }
        // The dump's own, on a target of the source's size.
        for last in [2000, 2014] {
            let table = format!(r#"{{"type": "gpt", "last_usable_lba": {last}, "backup_lba": 2047}}"#);
            let end = format!("the last its GPT can use here (sector {last}, the dump's last usable LBA, which a target of the source's size keeps)");
            assert_eq!(sector_more(M, 512, &table, last, M), past_end("sda1", 40, last - 40 + 2, &end));
            // On a bigger one that moves, and takes in what was past it.
            assert_eq!(onto(&disk("sda", M, 512, &table, &[("sda1", 1, 40, last)]), 2 * M), NONE);
        }
        // A sector more isn't enough for that: the last usable LBA goes where
        // the partition ends, and takes in its last sector.
        let table = r#"{"type": "gpt", "last_usable_lba": 2000, "backup_lba": 2047}"#;
        assert_eq!(onto(&disk("sda", M, 512, table, &[("sda1", 1, 40, 2010 - 40 + 1)]), M + 512), NONE);
    }

    /// A GPT whose last usable LBA is past sfdisk's own is no table at all on
    /// a target of the source's size, whatever its partitions.
    #[test]
    fn a_gpt_that_ends_past_sfdisks_own_last_sector() {
        // autorewritten
        for (entries, count) in [("null", 128), ("128", 128), ("127", 127)] {
            let table = format!(r#"{{"type": "gpt", "last_usable_lba": 2015, "entry_count": {entries}}}"#);
            let d = disk("sda", M, 512, &table, &[("sda1", 1, 40, 8), ("sda2", 2, 48, 9999)]);
            let text = format!("sda -> /dev/sdq: the dump's GPT ends its usable sectors at 2015, past 2014, the last sfdisk gives a GPT of {count} entries here (2048 sectors of 512 bytes, less the backup GPT's header and its 32 sectors of entries): the dump is damaged, or that disk's table was, and sfdisk makes no such table; a target that holds it takes it");
            let want = Problem::new(ProblemCode::LayoutInconsistent, text).with("disk", "sda").with("last_usable_lba", 2015u64);
            assert_eq!(onto(&d, M), [want]);
        }
        let d = disk("sda", M, 512, r#"{"type": "gpt", "last_usable_lba": 2015}"#, &[("sda1", 1, 40, 8)]);
        assert_eq!(onto(&d, 2 * M), NONE);
    }

    /// Every partition past the end is said, in the pairs' order, with its
    /// name, or its number where it has none.
    #[test]
    fn which_partitions_are_past_their_target() {
        // autorewritten
        let dos = r#"{"type": "dos"}"#;
        let sda = disk("sda", M, 512, dos, &[("sda1", 1, 40, 2009), ("sda2", 2, 40, 2008), ("", 3, 2048, 1)]);
        let sdb = disk("sdb", M, 512, r#"{"type": "gpt", "last_usable_lba": 2015}"#, &[]);
        let sdc = disk("sdc", M, 512, dos, &[("sdc1", 1, u64::MAX, 2)]);
        let mut l = layout(&[sda, sdb, sdc]);
        let to = |src: &str, bytes: u64| (src.to_string(), "/dev/sdq".to_string(), bytes, None);
        let pairs = [to("sdc", M), to("sdx", M), to("sdb", M), to("sda", M)];

        let p = past_target(&l, &pairs);
        assert!(p.iter().all(|p| p.code == ProblemCode::LayoutInconsistent));
        let fields: Vec<String> = p
            .iter()
            .map(|p| p.fields.iter().map(|(k, v)| format!("{k}={}", v.compact())).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(
            fields,
            [
                r#"disk="sdc" dev="sdc1""#,
                r#"disk="sdb" last_usable_lba=2015"#,
                r#"disk="sda" dev="sda1""#,
                r#"disk="sda" number=3"#,
            ]
        );
        let end = "the end of the disk (2048 sectors of 512 bytes on the source, 2048 here)";
        assert_eq!(p[2].text, past_end("sda1", 40, 2009, end));
        assert_eq!(p[3].text, past_end("number 3", 2048, 1, end));

        // A target smaller than its source is another check's.
        assert_eq!(past_target(&l, &[to("sda", M - 1)]), NONE);
        // Another system's table is written as it was.
        l.v = json(r#"{"os": {"family": "freebsd"}}"#);
        assert_eq!(past_target(&l, &pairs), NONE);
    }

    // ---- The walk over a dump ----

    /// Every device is held to its own size, and refused in the dump's order.
    #[test]
    fn every_device_is_held_to_its_own_size() {
        // autorewritten
        let big = ext4(9 * M);
        // Each device of SIZE bytes, each GELI provider of PROVSIZE.
        let v = |size: u64, provsize: u64| {
            let device = |name: &str, more: &str| format!(r#"{{"name": "{name}", "size_bytes": {size}, "content": {big}{more}}}"#);
            let geli = |provider: &str| format!(r#", "geli": {{{provider} "provsize": {provsize}, "content": {big}}}"#);
            let parts = format!(
                r#", "label_partitions": [{}], "partitions": [{}, {}]"#,
                device("vda1a", ""),
                device("vda1", &geli(r#""provider": "gpt/x.eli","#)),
                device("vda2", r#", "geli": null"#)
            );
            dump(
                &format!(
                    r#""softraid_volumes": [{}], "dm_devices": [{}], "md_arrays": [{}], "disks": [{}, {}, {}]"#,
                    device("sd2", ""),
                    device("dm-0", r#", "dm": {"dm_name": "root"}"#),
                    device("md0", &format!(r#", "partitions": [{}]"#, device("md0p1", ""))),
                    device("vda", &(geli("") + &parts)),
                    device("ram0", r#", "kind": "ram""#),
                    device("vdb", r#", "kind": "disk""#)
                ),
                "",
            )
        };
        let (size, provsize) = (8 * M, 9 * M - 1);
        let small = v(size, provsize);
        let all = ["vda", "vda.eli", "vda1", "gpt/x.eli", "vda2", "vda1a", "vdb", "md0", "md0p1", "dm-0 (root)", "sd2"];
        assert_eq!(refused(&small), all);
        for p in problems(&small) {
            let dev = p.str_field("dev").unwrap();
            let own = if dev.contains(".eli") { provsize } else { size };
            let why = past_device(dev, Some(own), &json(&big)).unwrap();
            assert_eq!(p, Problem::new(ProblemCode::LayoutInconsistent, why).with("dev", dev));
        }
        // Each as big as what it holds.
        assert_eq!(refused(&v(9 * M, 9 * M)), NONE);
    }

    /// A partition's size is its bytes, or else its sectors, which are the
    /// disk's logical ones, 512 bytes at least.
    #[test]
    fn a_partitions_size() {
        // autorewritten
        let v = |sector: &str, size: &str| {
            dump(
                &format!(
                    r#""disks": [{{"name": "vda", "logical_sector_size": {sector}, "content": null, "partitions": [{{"name": "vda1", {size}, "content": {}}}]}}]"#,
                    ext4(4096)
                ),
                "",
            )
        };
        for (sector, size, holds_it) in [
            ("512", r#""sectors": 8"#, true),
            ("512", r#""sectors": 7"#, false),
            ("4096", r#""sectors": 1"#, true),
            ("null", r#""sectors": 8"#, true),
            ("null", r#""sectors": 7"#, false),
            ("1", r#""sectors": 8"#, true),
            ("4096", r#""sectors": 8, "size_bytes": 4095"#, false),
            ("512", r#""sectors": 7, "size_bytes": 4096"#, true),
            // More bytes than there are: the most there are.
            ("4096", r#""sectors": 4503599627370497"#, true),
            ("512", r#""number": 1"#, true),
        ] {
            assert_eq!(refused(&v(sector, size)).is_empty(), holds_it, "{sector} {size}");
        }
    }

    /// A device with no name is still said, as "?".
    #[test]
    fn a_device_with_no_name() {
        let big = ext4(4096);
        let v = dump(
            &format!(
                r#""disks": [{{"size_bytes": 512, "content": {big}, "geli": {{"provsize": 512, "content": {big}}}, "partitions": [{{"size_bytes": 512, "content": {big}}}]}}]"#
            ),
            "",
        );
        assert_eq!(refused(&v), ["?", "?.eli", "?"]);
    }

    /// The labels of the contents that load doesn't make, sorted.
    fn unmade_labels(v: &Value) -> Vec<&str> {
        let mut labels: Vec<&str> = unmade(v).iter().filter_map(|c| c.get_str("label")).collect();
        labels.sort_unstable();
        labels.dedup();
        labels
    }

    /// A content of type KIND labelled LABEL, as an entry's member.
    fn holds(kind: &str, label: &str) -> String {
        format!(r#""content": {{"type": "{kind}", "label": "{label}"}}"#)
    }

    #[test]
    fn what_load_doesnt_make_on_a_disk() {
        // autorewritten
        let disk = |own: &str, link: &str, table: &str| {
            let parts = [
                holds("xfs", "plain"),
                holds("xfs", "raw") + r#", "raw_partition": {"image": "x"}"#,
                holds("xfs", "not-raw") + r#", "raw_partition": null"#,
                holds("vfat", "fat"),
                holds("vfat", "esp") + r#", "esp_image": []"#,
                holds("ext4", "esp-ext4") + r#", "esp_image": []"#,
                holds("crypto_LUKS", "luks"),
                holds("ntfs", "ntfs"),
            ];
            format!(
                r#""disks": [{{"name": "sda", "links": ["{link}"], "partition_table": {{"type": "{table}"}}, {}, "partitions": [{{"number": 1, "start_lba": 1, "sectors": 1, "type": "x", {}}}], "label_partitions": [{{{}}}]}}]"#,
                holds(own, "whole"),
                parts.join(r#"}, {"number": 1, "start_lba": 1, "sectors": 1, "type": "x", "#),
                holds("exfat", "labelled") + r#", "raw_partition": {}"#
            )
        };
        let zvol = "/dev/zvol/tank/vm";
        let always = ["esp", "labelled", "ntfs", "raw"];
        let all_parts = ["esp", "esp-ext4", "fat", "labelled", "luks", "not-raw", "ntfs", "plain", "raw"];
        let also_whole = |parts: &[&'static str]| [parts, &["whole"]].concat();
        let mounted = r#", "mounts": [{"device": "sda", "target": "/x"}]"#;
        for (what, sections, want) in [
            ("a GPT disk", disk("xfs", "", "gpt"), always.to_vec()),
            ("a leftover under an MBR", disk("xfs", "", "dos"), also_whole(&always)),
            ("no leftover: it's mounted", disk("xfs", "", "dos") + mounted, always.to_vec()),
            ("a container under an MBR", disk("crypto_LUKS", "", "dos"), always.to_vec()),
            ("a zvol", disk("xfs", zvol, "gpt"), also_whole(&all_parts)),
            ("a container on a zvol", disk("crypto_LUKS", zvol, "gpt"), all_parts.to_vec()),
        ] {
            assert_eq!(unmade_labels(&dump(&sections, "")), want, "{what}");
        }
    }

    #[test]
    fn what_load_doesnt_make_on_a_dm_device() {
        // autorewritten
        let dm = |more: &str| {
            format!(r#""dm_devices": [{{"name": "dm-0", {}, "partitions": [{{{}}}]{more}}}]"#, holds("xfs", "own"), holds("xfs", "part"))
        };
        let crypt = |kind: &str, key: &str| {
            dm(&format!(r#", "dm": {{"dm_name": "tmp", "target": "crypt", "crypt_type": "{kind}"}}"#))
                + &format!(r#", "crypttab": [{{"name": "tmp", "key_file": "{key}", "options": ["plain", "tmp=xfs"]}}]"#)
        };
        let target = |target: &str| dm(&format!(r#", "dm": {{"target": "{target}"}}"#));
        let layer = |layer: &str| dm(&format!(r#", "dm": {{"target": "lvm", "vg": "vg0", "lv": "p", "lv_layer": "{layer}"}}"#));
        let gnomeos = r#", "boot": {"sysupdate": {"gnomeos": {}}}"#;
        for (what, sections, more, want) in [
            ("an LV", dm(""), "", &[][..]),
            ("a raw volume", dm(r#", "raw_volume": {"image": "x"}"#), "", &["own", "part"]),
            ("a raw volume of null", dm(r#", "raw_volume": null"#), "", &[]),
            ("crypttab's own", crypt("PLAIN", "/dev/urandom"), "", &["own"]),
            ("one with a key", crypt("PLAIN", "/etc/key"), "", &[]),
            ("LUKS", crypt("LUKS2", "/dev/urandom"), "", &[]),
            ("GNOME OS's /usr", target("verity"), gnomeos, &["own"]),
            ("GNOME OS's /home", target("linear"), gnomeos, &[]),
            ("another system's /usr", target("verity"), "", &[]),
            ("a thin pool's data", layer("tdata"), "", &["own"]),
            ("a snapshot's origin", layer("real"), "", &[]),
        ] {
            assert_eq!(unmade_labels(&dump(&sections, more)), want, "{what}");
        }
    }

    /// What `format` makes nothing of for its kind, wherever it is.
    #[test]
    fn what_load_doesnt_make_for_its_kind() {
        // autorewritten
        let sections = |kind: &str| {
            let on = |k: &str| holds(kind, k);
            format!(
                r#""disks": [{{{}, "geli": {{{}}}, "partitions": [{{{}}}]}}], "md_arrays": [{{{}}}], "dm_devices": [{{{}}}]"#,
                on("a disk"),
                on("a geli"),
                on("a partition"),
                on("an array"),
                on("an lv")
            )
        };
        let freebsd = r#", "os": {"family": "freebsd"}"#;
        for (kind, more, passed_over) in [
            ("ext4", "", false),
            ("ntfs", "", true),
            ("exfat", "", true),
            ("vfat", "", false),
            ("swap", "", false),
            ("swap", freebsd, true),
            ("ufs", freebsd, false),
            ("ext4", freebsd, true),
        ] {
            let want = if passed_over { vec!["a disk", "a geli", "a partition", "an array", "an lv"] } else { vec![] };
            assert_eq!(unmade_labels(&dump(&sections(kind), more)), want, "{kind}{more}");
        }
    }

    /// What load doesn't make is held to its device's size, but not to what
    /// mkfs.xfs makes, nor to numbers a device has; a thin pool's own device,
    /// which shows the thin LV first written in it, not to its size either.
    #[test]
    fn what_load_doesnt_make_is_held_to_its_size_alone() {
        // autorewritten
        // Bigger than its device of 512 MiB, more bytes than any device has,
        // and a width no mkfs.xfs makes; then the last alone.
        let past = xfs(&[("blocks", "1152921504606846976"), ("stripe_unit", "16"), ("stripe_width", "24")]).compact();
        let odd = xfs(&[("stripe_unit", "16"), ("stripe_width", "24")]).compact();
        let v = |more: &str, content: &str| {
            dump(&format!(r#""dm_devices": [{{"name": "dm-0", "size_bytes": {}, "content": {content}{more}}}]"#, 512 * M), "")
        };
        let pool = r#", "dm": {"target": "lvm", "vg": "vg0", "lv": "p", "lv_layer": "tpool"}"#;
        for (what, more, content, says, impossible) in [
            ("an LV", "", &past, &["mkfs.xfs makes no such XFS", "bigger than dm-0"][..], true),
            ("an LV", "", &odd, &["mkfs.xfs makes no such XFS"], false),
            ("a raw volume", r#", "raw_volume": {}"#, &past, &["bigger than dm-0"], false),
            ("a raw volume", r#", "raw_volume": {}"#, &odd, &[], false),
            ("a thin pool", pool, &past, &[], false),
            ("a thin pool", pool, &odd, &[], false),
        ] {
            let v = v(more, content);
            let p = problems(&v);
            assert_eq!(p.len(), says.len(), "{what}: {p:?}");
            assert!(p.iter().zip(says).all(|(p, says)| p.contains(says)), "{what}: {p:?}");
            assert_eq!(impossible_numbers(&v).is_some(), impossible, "{what}: {content}");
        }
    }

    /// What a thin LV of 2 GiB may hold, each kind filling it.
    fn of_2_gib() -> [String; 6] {
        [
            ext4(2 * G),
            xfs(&[("blocks", "524288"), ("ag_blocks", "131072"), ("log_blocks", "2560")]).compact(),
            format!(r#"{{"type": "btrfs", "total_bytes": {0}, "num_devices": 1, "device": {{"total_bytes": {0}}}}}"#, 2 * G),
            format!(r#"{{"type": "swap", "version": "1", "size_bytes": {}}}"#, 2 * G),
            format!(r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "{M}", "size": "{}"}}]}}"#, 2 * G - M),
            format!(r#"{{"type": "linux_raid_member", "data_offset_bytes": {M}, "data_size_bytes": {}}}"#, 2 * G - M),
        ]
    }

    /// The pool's own devices, and the raid1 images under them, are held to no
    /// size, here and where load is asked about a disk's older table
    /// (trial.rs `says`); the thin LV and every other LV to their own.
    #[test]
    fn a_thin_pools_own_devices_are_held_to_no_size() {
        // autorewritten
        // Name dm-DM, its GiB, its LV, layer and holder.
        type Lv = (u8, u64, &'static str, &'static str, &'static str);
        let pool: [Lv; 5] = [
            (0, 1, "pool_tdata_rimage_0", "null", r#""dm-2""#),
            (1, 1, "pool_tmeta", r#""tmeta""#, r#""dm-3""#),
            (2, 1, "pool_tdata", r#""tdata""#, r#""dm-3""#),
            (3, 1, "pool-tpool", r#""tpool""#, r#""dm-4""#),
            (4, 1, "pool", r#""pool""#, ""),
        ];
        let others: [Lv; 4] = [
            (5, 1, "thin", "null", ""),
            (6, 1, "r_rimage_0", "null", r#""dm-7""#),
            (7, 1, "r", "null", ""),
            (8, 1, "data-real", r#""real""#, r#""dm-9""#),
        ];
        for content in of_2_gib() {
            let entry = |(dm, gib, lv, layer, holder): &Lv| {
                format!(
                    r#"{{"name": "dm-{dm}", "size_bytes": {}, "holders": [{holder}], "content": {content}, "dm": {{"target": "lvm", "vg": "vg0", "lv": "{lv}", "lv_layer": {layer}}}}}"#,
                    gib * G
                )
            };
            let storage = |lvs: &[Lv]| {
                let entries: Vec<String> = lvs.iter().map(entry).collect();
                dump(&format!(r#""disks": [], "dm_devices": [{}]"#, entries.join(", ")), "")
            };
            assert_eq!(refused(&storage(&[&pool[..], &others].concat())), ["dm-5", "dm-6", "dm-7", "dm-8"], "{content}");

            for (thin_gib, want) in [(2, &[][..]), (1, &["dm-5"])] {
                let v = storage(&[&pool[..], &[(5, thin_gib, "thin", "null", "")]].concat());
                assert_eq!(refused(&v), want, "{thin_gib} GiB: {content}");
                let said = crate::load::trial::says(v.get("storage").unwrap().clone()).unwrap();
                let too_big: Vec<&str> =
                    said.refuses.iter().filter(|r| r.contains(", bigger than ")).filter_map(|r| r.split(':').next()).collect();
                assert_eq!(too_big, want, "{thin_gib} GiB: {content}: {said:?}");
            }
        }
    }

    /// `warn` marks in the dump just what `problems` refuses, in its order,
    /// and warns of it.
    #[test]
    fn what_load_refuses_is_marked_in_the_dump() {
        // autorewritten
        let marked = |v: &Value| {
            let tree = Tree::new("sizes-warn");
            let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
            warn(&sys, v);
            let marks = sys.restore_refused().unwrap_or_default();
            assert!(marks.iter().all(|m| m.get("accept").is_some_and(Value::is_null)));
            let texts: Vec<String> = marks.iter().map(|m| m.get_str("text").unwrap().to_string()).collect();
            assert_eq!(sys.warnings(), texts);
            texts
        };
        let sections = |width: &str| {
            format!(
                r#""disks": [{{"name": "sda", "size_bytes": 4096, "content": null, "partitions": [{{"name": "sda1", "size_bytes": 16777216, "content": {}}}]}}], "md_arrays": [{{"name": "md0", "size_bytes": 16777215, "content": {}}}]"#,
                xfs(&[("stripe_unit", "16"), ("stripe_width", width)]).compact(),
                xfs(&[("stripe_unit", "16"), ("stripe_width", width)]).compact()
            )
        };
        let v = dump(&sections("24"), "");
        assert_eq!(refused(&v), ["sda1", "md0", "md0"]);
        let refusals: Vec<String> = problems(&v)
            .iter()
            .map(|p| format!("{}; bko-holt load refuses this layout; its files are backed up as usual", p.text))
            .collect();
        assert_eq!(marked(&v), refusals);
        assert!(refusals[1].contains("stripe_width 24") && refusals[2].contains("bigger than md0"), "{refusals:?}");
        assert_eq!(marked(&dump(&sections("32"), "")).len(), 1);
        assert_eq!(marked(&json("{}")), NONE);
    }
}
