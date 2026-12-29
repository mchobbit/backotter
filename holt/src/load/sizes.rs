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

    const M: u64 = 1 << 20;

    /// A dump with one 32 MiB disk vda whose partition vda1 is PART bytes
    /// and holds CONTENT, and DM (`dm_devices` entries).
    fn dump(part: u64, content: &str, dm: &str) -> Value {
        parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "logical_sector_size": 512, "content": null,
                "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": {}, "size_bytes": {part}, "content": {content}}}]}}],
              "md_arrays": [], "dm_devices": [{dm}]}}}}"#,
            32 * M,
            part / 512
        ))
        .unwrap()
    }

    fn ext4(blocks: u64) -> String {
        format!(
            r#"{{"type": "ext4", "block_size": 4096, "blocks": {blocks}, "size_bytes": {}}}"#,
            blocks * 4096
        )
    }

    /// The motivating dump: a full 64 MiB ext4 on a 28 MiB vda2.
    #[test]
    fn an_ext4_bigger_than_its_partition() {
        let p = problems(&dump(28 * M, &ext4(16384), ""));
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(
            (p[0].code, p[0].str_field("dev")),
            (ProblemCode::LayoutInconsistent, Some("vda1"))
        );
        assert!(p[0].starts_with("vda1: the dump's ext4 is 64 MiB (67108864 bytes), bigger than vda1 itself, 28 MiB (29360128 bytes): the dump is inconsistent"), "{}", p[0]);
        // Exactly the partition, and a little smaller: nothing to say.
        assert!(problems(&dump(28 * M, &ext4(7168), "")).is_empty());
        assert!(problems(&dump(28 * M, &ext4(7163), "")).is_empty());
        // One block over is over.
        assert_eq!(problems(&dump(28 * M, &ext4(7169), "")).len(), 1);
        // blocks and block_size alone are enough.
        assert_eq!(
            problems(&dump(
                28 * M,
                r#"{"type": "ext2", "block_size": 1024, "blocks": 30000}"#,
                ""
            ))
            .len(),
            1
        );
    }

    /// Bytes, not sectors: a partition with sectors only is the disk's
    /// logical sectors, 4 KiB on a 4Kn disk.
    #[test]
    fn a_partitions_sectors_are_the_disks_logical_sectors() {
        let v = |ss: u64, sectors: u64| {
            parse(&format!(
                r#"{{"storage": {{"disks": [{{"name": "nvme0n1", "size_bytes": {}, "logical_sector_size": {ss}, "content": null,
                    "partitions": [{{"name": "nvme0n1p1", "sectors": {sectors}, "content": {}}}]}}]}}}}"#,
                64 * M,
                ext4(4096)
            ))
            .unwrap()
        };
        // 4096 4 KiB sectors are 16 MiB: the 16 MiB ext4 fits.
        assert!(problems(&v(4096, 4096)).is_empty());
        // 4096 512-byte sectors are 2 MiB: it doesn't.
        assert_eq!(problems(&v(512, 4096)).len(), 1);
    }

    /// Every sized kind, each bigger than its 28 MiB partition.
    #[test]
    fn every_kind_with_a_size() {
        let big = 30 * M;
        for (c, what) in [
            (
                format!(
                    r#"{{"type": "xfs", "block_size": 4096, "blocks": {}, "size_bytes": {big}}}"#,
                    big / 4096
                ),
                "xfs is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "f2fs", "block_size": 4096, "blocks": {}, "size_bytes": {big}}}"#,
                    big / 4096
                ),
                "f2fs is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "vfat", "total_sectors": {}, "size_bytes": {big}}}"#,
                    big / 512
                ),
                "vfat is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "swap", "version": "1", "page_size": 4096, "last_page": {}, "size_bytes": {big}}}"#,
                    big / 4096 - 1
                ),
                "swap is 30 MiB",
            ),
            (
                format!(r#"{{"type": "jfs", "size_bytes": {big}}}"#),
                "jfs is 30 MiB",
            ),
            (
                format!(r#"{{"type": "nilfs2", "size_bytes": {big}}}"#),
                "nilfs2 is 30 MiB",
            ),
            (
                format!(r#"{{"type": "ntfs", "size_bytes": {big}}}"#),
                "ntfs is 30 MiB",
            ),
            (
                format!(r#"{{"type": "exfat", "size_bytes": {big}}}"#),
                "exfat is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "btrfs", "total_bytes": {big}, "num_devices": 1, "device": {{"devid": 1, "total_bytes": {big}}}}}"#
                ),
                "btrfs (its device item's total_bytes) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "{big}", "size": "dynamic"}}]}}"#
                ),
                "LUKS container (payload at 30 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "16777216", "size": "{}"}}]}}"#,
                    14 * M
                ),
                "LUKS container (payload 14 MiB at 16 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": {}, "data_size_bytes": {}}}"#,
                    2 * M,
                    28 * M
                ),
                "md member (data 28 MiB at 2 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "linux_raid_member", "metadata": "0.90", "component_size_bytes": {big}}}"#
                ),
                "md member (component size) is 30 MiB",
            ),
        ] {
            let p = problems(&dump(28 * M, &c, ""));
            assert_eq!(p.len(), 1, "{c}: {p:?}");
            assert!(
                p[0].starts_with(&format!("vda1: the dump's {what} ")),
                "{c}: {}",
                p[0]
            );
            // The same on a partition big enough for it is fine.
            assert!(problems(&dump(31 * M, &c, "")).is_empty(), "{c}");
        }
    }

    /// One device of a two-device btrfs: the filesystem's `total_bytes` is
    /// both, its device item's this one.
    #[test]
    fn a_btrfs_of_two_devices_is_held_to_its_own_device_item() {
        let c = format!(
            r#"{{"type": "btrfs", "total_bytes": {}, "num_devices": 2, "device": {{"devid": 1, "total_bytes": {}}}}}"#,
            56 * M,
            28 * M
        );
        assert!(problems(&dump(28 * M, &c, "")).is_empty());
        // Without a device item, the total says nothing about one device.
        let c = format!(
            r#"{{"type": "btrfs", "total_bytes": {}, "num_devices": 2}}"#,
            56 * M
        );
        assert!(problems(&dump(28 * M, &c, "")).is_empty());
    }

    /// Inside LUKS or LVM the filesystem is held to the mapping, smaller
    /// than the partition: one that fits the partition but not the mapping
    /// is over, and the partition's own content (LUKS) is fine.
    #[test]
    fn a_filesystem_on_a_mapping_is_held_to_the_mapping() {
        let luks =
            r#"{"type": "crypto_LUKS", "segments": [{"offset": "16777216", "size": "dynamic"}]}"#;
        let dm = |fs: &str| {
            format!(
                r#"{{"name": "dm-0", "kind": "dm", "size_bytes": {}, "slaves": ["vda1"], "content": {fs}, "dm": {{"dm_name": "cryptroot", "target": "crypt"}}}}"#,
                12 * M
            )
        };
        assert!(problems(&dump(28 * M, luks, &dm(&ext4(3072)))).is_empty());
        let p = problems(&dump(28 * M, luks, &dm(&ext4(4096))));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("dm-0 (cryptroot): the dump's ext4 is 16 MiB (16777216 bytes), bigger than dm-0 (cryptroot) itself, 12 MiB"), "{}", p[0]);
        // An LV: the same.
        let lv = format!(
            r#"{{"name": "dm-1", "kind": "dm", "size_bytes": {}, "slaves": ["vda1"], "content": {}, "dm": {{"dm_name": "vg0-root", "target": "linear"}}}}"#,
            8 * M,
            ext4(4096)
        );
        let pv = r#"{"type": "LVM2_member", "device_size": 29360128}"#;
        let p = problems(&dump(28 * M, pv, &lv));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("dm-1 (vg0-root): the dump's ext4 is 16 MiB"),
            "{}",
            p[0]
        );
    }

    /// md arrays and zvols are held to their own size; a GELI provider's
    /// content to its provsize.
    #[test]
    fn md_zvol_and_geli() {
        let v = parse(&format!(
            r#"{{"storage": {{
                "disks": [{{"name": "zd0", "size_bytes": {}, "links": ["/dev/zvol/rpool/swap"], "content": {{"type": "swap", "version": "1", "size_bytes": {}}}, "partitions": []}},
                          {{"name": "vtbd0", "size_bytes": {}, "logical_sector_size": 512, "content": null, "partitions": [
                             {{"name": "vtbd0p2", "size_bytes": {}, "content": null, "geli": {{"provider": "vtbd0p2.eli", "provsize": {}, "content": {}}}}}]}}],
                "md_arrays": [{{"name": "md0", "kind": "md", "size_bytes": {}, "content": {}, "partitions": []}}]}}}}"#,
            8 * M,
            9 * M,
            64 * M,
            16 * M,
            16 * M - 512,
            ext4(4096),
            10 * M,
            ext4(2560)
        ))
        .unwrap();
        let p = problems(&v);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[0].starts_with("zd0: the dump's swap is 9 MiB"),
            "{}",
            p[0]
        );
        assert!(p[1].starts_with("vtbd0p2.eli: the dump's ext4 is 16 MiB (16777216 bytes), bigger than vtbd0p2.eli itself, 16 MiB (16776704 bytes)"), "{}", p[1]);
    }

    /// What the dump gives no size for, and what isn't load's, isn't
    /// checked; nor is a device of unknown size.
    #[test]
    fn what_isnt_checked() {
        for c in [
            r#"{"type": "ufs"}"#,
            r#"{"type": "zfs_member"}"#,
            r#"{"type": "bcachefs"}"#,
            r#"{"type": "LVM2_member", "device_size": 999999999999}"#,
            r#"{"type": "swap", "version": "0", "size_bytes": 999999999999}"#,
            r#"{"type": "iso9660", "size_bytes": 999999999999}"#,
            r#"{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": 1048576, "data_size_bytes": 0}"#,
            "null",
        ] {
            assert!(problems(&dump(28 * M, c, "")).is_empty(), "{c}");
        }
        let v = parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "sr0", "size_bytes": 0, "content": {}}}]}}}}"#,
            ext4(4096)
        ))
        .unwrap();
        assert!(problems(&v).is_empty());
        let v = parse(&format!(r#"{{"storage": {{"disks": [{{"name": "ram0", "kind": "ram", "size_bytes": 4096, "content": {}}}]}}}}"#, ext4(4096))).unwrap();
        assert!(problems(&v).is_empty());
    }

    /// ext-audit 011: a crafted dump whose sizes add or multiply past
    /// 2^64 bytes (a LUKS2 segment's offset and size, an md member's data
    /// offset and size, blocks times block size, a partition's sectors)
    /// is held to the largest size there is, so it is reported, not
    /// wrapped round to a small one (nor a panic in a debug build).
    #[test]
    fn sizes_past_u64_are_too_big() {
        let max = u64::MAX;
        for c in [
            format!(
                r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "16777216", "size": "{max}"}}]}}"#
            ),
            format!(r#"{{"type": "crypto_LUKS", "data_offset_bytes": {max}}}"#),
            format!(
                r#"{{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": 1048576, "data_size_bytes": {max}}}"#
            ),
            format!(
                r#"{{"type": "ext4", "block_size": 4096, "blocks": {}}}"#,
                max / 2
            ),
        ] {
            let p = problems(&dump(28 * M, &c, ""));
            assert_eq!(p.len(), 1, "{c}: {p:?}");
            assert_eq!(p[0].code, ProblemCode::LayoutInconsistent, "{c}");
            assert!(
                p[0].contains(&format!("({max} bytes), bigger than vda1 itself")),
                "{}",
                p[0]
            );
        }
        // A partition of more sectors than bytes there are: the largest
        // size, so what it holds fits.
        let v = parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "size_bytes": {}, "logical_sector_size": 4096, "content": null,
                "partitions": [{{"name": "vda1", "sectors": {}, "content": {}}}]}}]}}}}"#,
            32 * M,
            max / 2,
            ext4(4096)
        ))
        .unwrap();
        assert!(problems(&v).is_empty());
    }

    /// What mkfs.xfs makes no XFS of, though every figure fits, is said with
    /// the field named, whatever the device's size (the review of og2
    /// c24ec14ded045932's fix: impossible AG, log and stripe sizes).
    #[test]
    fn an_xfs_no_mkfs_makes() {
        // A 16 MiB XFS of 4 AGs, with KV in place of its own.
        let xfs = |kv: &[(&str, &str)]| {
            let mut f = vec![("block_size", "4096"), ("blocks", "4096"), ("ag_blocks", "1024"), ("log_blocks", "100"), ("size_bytes", "16777216")];
            for &(k, v) in kv {
                f.retain(|&(o, _)| o != k);
                f.push((k, v));
            }
            let f: Vec<String> = f.iter().map(|(k, v)| format!(r#""{k}": {v}"#)).collect();
            format!(r#"{{"type": "xfs", {}}}"#, f.join(", "))
        };
        assert!(problems(&dump(28 * M, &xfs(&[("stripe_unit", "16"), ("stripe_width", "48")]), "")).is_empty());
        for part in [28 * M, 0] {
            for (kv, what) in [
                (&[("ag_blocks", "4097")][..], "ag_blocks 4097, more than its blocks 4096"),
                (&[("log_blocks", "1025")], "log_blocks 1025, more than its ag_blocks 1024"),
                (&[("stripe_unit", "16"), ("stripe_width", "24")], "stripe_width 24, which isn't a multiple of its stripe_unit 16"),
                (&[("stripe_unit", "16"), ("stripe_width", "0")], "stripe_width 0, which isn't a multiple of its stripe_unit 16"),
            ] {
                let p = problems(&dump(part, &xfs(kv), ""));
                assert_eq!(p.len(), 1, "{kv:?}: {p:?}");
                assert_eq!(p[0].str_field("dev"), Some("vda1"));
                assert!(p[0].starts_with(&format!("vda1: the dump's xfs has {what}: mkfs.xfs makes no such XFS")), "{}", p[0]);
            }
        }
        // An external log's size has nothing to do with the AGs'; one AG of
        // the whole; no stripe; an ext4 isn't asked.
        for kv in [
            &[("log_internal", "false"), ("log_blocks", "1025")][..],
            &[("ag_blocks", "4096")],
            &[("stripe_unit", "0"), ("stripe_width", "0")],
        ] {
            assert!(problems(&dump(28 * M, &xfs(kv), "")).is_empty(), "{kv:?}");
        }
        let ext4 = r#"{"type": "ext4", "block_size": 4096, "blocks": 4096, "ag_blocks": 9999}"#;
        assert!(problems(&dump(28 * M, ext4, "")).is_empty());
    }

    /// One allocation group bigger than its filesystem, as a superblock
    /// whose dblocks was written smaller by hand has it, is made the
    /// filesystem's size (commands.rs `xfs_group_past_fs`; the user's
    /// decision of 2026-12-23), so it is no problem; more groups than one,
    /// or none named, are refused as before.  The group load makes is held
    /// to what mkfs.xfs makes of a group that size: the log in it, a whole
    /// number of stripe units, 16 MiB at least.
    #[test]
    fn one_xfs_group_bigger_than_its_filesystem() {
        // A 16 MiB XFS of one 32 MiB group, with KV in place of its own.
        let xfs = |kv: &[(&str, &str)]| {
            let mut f = vec![
                ("block_size", "4096"),
                ("blocks", "4096"),
                ("ag_count", "1"),
                ("ag_blocks", "8192"),
                ("log_blocks", "1024"),
                ("size_bytes", "16777216"),
            ];
            for &(k, v) in kv {
                f.retain(|&(o, _)| o != k);
                f.push((k, v));
            }
            let f: Vec<String> = f.iter().map(|(k, v)| format!(r#""{k}": {v}"#)).collect();
            format!(r#"{{"type": "xfs", {}}}"#, f.join(", "))
        };
        for kv in [
            &[("ag_count", r#""1""#)][..],
            &[],
            &[("stripe_unit", "16"), ("stripe_width", "32")],
            &[("log_internal", "false"), ("log_blocks", "8000")],
            // One group of exactly the filesystem.
            &[("ag_blocks", "4096")],
        ] {
            assert!(problems(&dump(28 * M, &xfs(kv), "")).is_empty(), "{kv:?}");
        }
        let group = "one allocation group of ag_blocks 8192, more than its blocks";
        for (kv, what) in [
            (&[("ag_count", "2")][..], "ag_blocks 8192, more than its blocks 4096".to_string()),
            (&[("ag_count", "null")], "ag_blocks 8192, more than its blocks 4096".into()),
            (&[("log_blocks", "4097")], "log_blocks 4097, more than its blocks 4096".into()),
            (
                &[("blocks", "4100"), ("size_bytes", "16793600"), ("stripe_unit", "16"), ("stripe_width", "32")],
                format!("{group} 4100, and those 4100 blocks, the group load makes, aren't a multiple of its stripe_unit 16"),
            ),
            (
                &[("blocks", "4095"), ("size_bytes", "16773120")],
                format!("{group} 4095, and those 4095 blocks, the group load makes, are under the 16 MiB mkfs.xfs makes a group of"),
            ),
            // A stripe width the stripe unit doesn't divide, as before.
            (&[("stripe_unit", "16"), ("stripe_width", "24")], "stripe_width 24, which isn't a multiple of its stripe_unit 16".into()),
        ] {
            let p = problems(&dump(28 * M, &xfs(kv), ""));
            assert_eq!(p.len(), 1, "{kv:?}: {p:?}");
            assert_eq!(p[0].str_field("dev"), Some("vda1"));
            assert!(p[0].starts_with(&format!("vda1: the dump's xfs has {what}: mkfs.xfs makes no such XFS")), "{}", p[0]);
        }
        // A group past 1 TiB isn't made the filesystem's size: a damaged
        // superblock (F1 of the review of a2d4dc7c5).
        let p = problems(&dump(28 * M, &xfs(&[("ag_blocks", "268435457")]), ""));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("vda1: the dump's xfs has ag_blocks 268435457, more than its blocks 4096: mkfs.xfs makes no such XFS; the dump is damaged"), "{}", p[0]);
        // 1 TiB itself is.
        assert!(problems(&dump(28 * M, &xfs(&[("ag_blocks", "268435456")]), "")).is_empty());
    }

    /// The dump marks whatever `problems` refuses, and nothing else (F4 of
    /// 904f1d11's review): every XFS for its log or its counts, but not one in
    /// a raw volume or a leftover under an MBR table, which load doesn't make
    /// (finding 2 of d6823d906's), and every content bigger than its device,
    /// there too.
    #[test]
    fn what_load_refuses_is_marked_in_the_dump() {
        let xfs = |log: u64, more: &str| {
            format!(r#"{{"type": "xfs", "block_size": 4096, "blocks": 262144, "ag_count": 4, "ag_blocks": 65536, "log_blocks": {log}, "log_internal": true{more}}}"#)
        };
        let (big, fits) = (xfs(65530, ""), xfs(16384, ""));
        let v = |disk: &str, part: &str, dm: &str, fstab: &str| {
            parse(&format!(
                r#"{{"storage": {{"disks": [{{"name": "sda", "size_bytes": 4294967296, "logical_sector_size": 512, "partition_table": {{"type": "dos"}}, "content": {disk},
                    "partitions": [{part}]}}], "md_arrays": [], "dm_devices": [{dm}], "fstab": [{fstab}]}}}}"#
            ))
            .unwrap()
        };
        let part = |c: &str| format!(r#"{{"name": "sda1", "number": 1, "type": "0x83", "start_lba": 2048, "size_bytes": 2147483648, "content": {c}}}"#);
        let geli = format!(r#"{{"name": "sda2", "size_bytes": 2147483648, "content": null, "geli": {{"provider": "sda2.eli", "provsize": 2147483136, "content": {big}}}}}"#);
        let dm = |c: &str, more: &str| format!(r#"{{"name": "dm-0", "size_bytes": 2147483648, "content": {c}{more}}}"#);
        let raw = dm(&big, r#", "raw_volume": {"image": "x"}"#);
        let small = |v: &Value| parse(&v.compact().replace("2147483648", "536870912")).unwrap();
        for (what, v, n) in [
            ("a partition", v("null", &part(&big), "", ""), 1),
            ("a partition, GELI, an LV", v("null", &format!("{}, {geli}", part(&big)), &dm(&big, ""), ""), 3),
            ("a raw volume", v("null", &part(&fits), &raw, ""), 0),
            ("a leftover", v(&big, &part(&fits), "", ""), 0),
            // fstab names the whole disk: load makes what is on it.
            ("no leftover", v(&big, &part(&fits), "", r#"{"file": "/x", "resolves_to": "sda"}"#), 1),
            ("a leftover and a raw volume beside a partition", v(&big, &part(&big), &raw, ""), 1),
            ("a stripe width", v("null", &part(&xfs(16384, r#", "stripe_unit": 16, "stripe_width": 24"#)), "", ""), 1),
            ("an external log", v("null", &part(&big.replace("true", "false")), "", ""), 0),
            ("one that fits", v(&fits, &part(&fits), &dm(&fits, ""), ""), 0),
            // On a partition or an LV of 512 MiB.
            ("one bigger than its device", small(&v("null", &part(&fits), "", "")), 1),
            ("its log too", small(&v("null", &part(&big), "", "")), 2),
            ("one bigger than its raw volume", small(&v("null", "", &raw, "")), 1),
        ] {
            let t = crate::testutil::Tree::new("sizes-warn");
            let s = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            warn(&s, &v);
            let marks: Vec<String> =
                s.restore_refused().unwrap_or_default().iter().map(|m| m.get_str("text").unwrap().to_string()).collect();
            let load: Vec<String> =
                problems(&v).iter().map(|p| format!("{}; bko-holt load refuses this layout; its files are backed up as usual", p.text)).collect();
            assert_eq!((marks.len(), &marks), (n, &load), "{what}");
        }
    }

    /// What load doesn't make (`unmade`) is held to its device's size alone,
    /// as any other: an XFS not to what mkfs.xfs makes, and numbers in it that
    /// no device has don't refuse the layout, but for the size they say (what
    /// a thin pool's data shows, not for that either).
    /// Beside each, the same on the same device, but one that load does make.
    #[test]
    fn what_load_doesnt_make_is_held_to_its_devices_size_alone() {
        let disks = |d: &str| format!(r#""disks": [{d}]"#);
        let dms = |d: &str| disks("") + &format!(r#", "dm_devices": [{d}]"#);
        let part = |more: &str| disks(&format!(r#"{{"name": "sda", "size_bytes": 1073741824, "content": null, "partition_table": {{"type": "gpt"}}, "partitions": [{{"name": "sda1", "size_bytes": 536870912, "content": C{more}}}]}}"#));
        let mbr = disks(r#"{"name": "sda", "size_bytes": 536870912, "content": C, "partition_table": {"type": "dos"}, "partitions": [{"name": "sda1", "number": 1, "type": "0x83", "start_lba": 2048, "sectors": 2048, "content": null}]}"#);
        let mounted = format!(r#"{mbr}, "mounts": [{{"device": "sda", "target": "/x"}}]"#);
        let zd = |link: &str, own: &str, part: &str| disks(&format!(r#"{{"name": "zd0", "size_bytes": 536870912, "links": ["{link}"], "content": {own}, "partitions": [{{"name": "zd0p1", "size_bytes": 536870912, "content": {part}}}]}}"#));
        let lv = |more: &str| dms(&format!(r#"{{"name": "dm-0", "size_bytes": 536870912, "content": C{more}}}"#));
        let crypt = |key: &str| lv(r#", "dm": {"dm_name": "tmp", "target": "crypt", "crypt_type": "PLAIN"}"#) + &format!(r#", "crypttab": [{{"name": "tmp", "key_file": "{key}", "options": ["plain", "tmp=xfs"]}}]"#);
        let verity = r#", "dm": {"dm_name": "usr", "target": "verity", "crypt_type": "VERITY"}"#;
        let layer = |l: &str| lv(&format!(r#", "dm": {{"target": "lvm", "vg": "g", "lv": "p", "lv_layer": "{l}"}}"#));
        let zvol = "/dev/zvol/tank/vm";
        let gnomeos = r#", "boot": {"sysupdate": {"gnomeos": {}}}"#;
        let xfs = |blocks: u64, log: u64| format!(r#"{{"type": "xfs", "block_size": 4096, "blocks": {blocks}, "ag_count": 4, "ag_blocks": {}, "log_blocks": {log}, "log_internal": true}}"#, blocks / 4);
        let ext4 = |more: &str| format!(r#"{{"type": "ext4", "block_size": 4096, "blocks": 262144{more}}}"#);
        // Each with whether it is bigger than its device of 512 MiB, whether
        // mkfs.xfs makes none like it, and whether no device has a number of
        // it: a log mkfs.xfs has no room for, a filesystem of 1 GiB, one of
        // more bytes than there are, and one that fits by its size, but gives
        // such a number too.
        let contents = [
            (xfs(65536, 16380), false, true, false),
            (xfs(262_144, 2560), true, false, false),
            (ext4(""), true, false, false),
            (xfs(1 << 60, 2560), true, false, true),
            (ext4(r#", "size_bytes": 4096, "reserved_blocks": 1152921504606846976"#), false, false, true),
        ];
        for (what, unmade, made, boot) in [
            ("a raw volume", lv(r#", "raw_volume": {"image": "x"}"#), lv(r#", "raw_volume": null"#), ""),
            ("a raw partition", part(r#", "raw_partition": {"image": "x"}"#), part(""), ""),
            ("a zvol", zd(zvol, "C", "null"), zd("/dev/x", "C", "null"), ""),
            ("a zvol's partition", zd(zvol, "null", "C"), zd("/dev/x", "null", "C"), ""),
            ("a leftover", mbr, mounted, ""),
            ("a thin pool's data", layer("tdata"), layer("real"), ""),
            ("crypttab's /tmp", crypt("/dev/urandom"), crypt("/etc/key"), ""),
            ("GNOME OS's /usr", lv(verity), lv(""), gnomeos),
        ] {
            for (c, big, odd, past) in &contents {
                let v = |at: &str| parse(&format!(r#"{{"storage": {{{}}}{boot}}}"#, at.replace('C', c))).unwrap();
                let judged = |v: &Value| {
                    let t = crate::testutil::Tree::new("sizes-unmade");
                    let s = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
                    warn(&s, v);
                    let p = problems(v);
                    assert_eq!(p.len(), s.restore_refused().map_or(0, |r| r.len()), "{what}: {c}");
                    let of = |says: &str| p.iter().filter(|p| p.contains(says)).count();
                    let (size, mkfs) = (of(", bigger than "), of("mkfs.xfs"));
                    assert_eq!(p.len(), size + mkfs, "{what}: {c}: {p:?}");
                    (size == 1, mkfs == 1, crate::load::layout::impossible_numbers(v).is_some())
                };
                let big_there = *big && what != "a thin pool's data";
                assert_eq!(judged(&v(&unmade)), (big_there, false, false), "{what}: {c}");
                assert_eq!(judged(&v(&made)), (*big, *odd, *past), "{what}, made: {c}");
            }
        }
        // What format makes nothing of for its kind: NTFS and exFAT, swap on
        // a system other than Linux, and the FAT of an ESP kept as bytes
        // (over which it makes any other filesystem the dump found there), and
        // another system's beside FreeBSD.
        // Each is held to its size, a number of it no device has to nothing.
        let esp = r#", "esp_image": []"#;
        let freebsd = r#", "os": {"family": "freebsd"}"#;
        for (kind, more, os, made) in [
            ("ntfs", "", "", false),
            ("exfat", "", "", false),
            ("swap", "", "", true),
            ("swap", "", freebsd, false),
            ("vfat", "", "", true),
            ("vfat", esp, "", false),
            ("ufs", esp, freebsd, true),
            ("xfs", esp, "", true),
            ("xfs", esp, freebsd, false),
            ("ext4", "", freebsd, false),
        ] {
            for (size, n) in [(536_870_912, 0), (1_073_741_824, 1)] {
                let c = format!(r#"{{"type": "{kind}", "size_bytes": {size}, "offset": 1152921504606846976}}"#);
                let v = parse(&format!(r#"{{"storage": {{{}}}{os}}}"#, part(more).replace('C', &c))).unwrap();
                assert_eq!(
                    (problems(&v).len(), crate::load::layout::impossible_numbers(&v).is_some()),
                    (n, made),
                    "{c}{more}{os}"
                );
            }
        }
    }

    /// A thin pool's own devices show the thin LV written first into it, which
    /// is bigger than the pool where the pool promises more than it has: they
    /// are held to no size, by load, by the dump's marks or by what dump asks
    /// load of a disk's older table (trial.rs).  That is its _tdata, _tmeta,
    /// -tpool and the pool LV, and the raid1 images under them.  The thin LV
    /// itself is held to its own size, and so is every other LV.
    #[test]
    fn a_thin_pools_own_devices_are_held_to_no_size() {
        // Name, LV, layer, holders and GiB of vg0's: raid1 images under the
        // pool's data and under an LV in no pool, the pool's devices, a thin LV
        // and a thick snapshot's hidden origin.
        let stack = |thin: u64| {
            [
                ("dm-0", "pool_tdata_rimage_0", "", "dm-2", 1, true),
                ("dm-1", "pool_tmeta", "tmeta", "dm-3", 1, true),
                ("dm-2", "pool_tdata", "tdata", "dm-3", 1, true),
                ("dm-3", "pool-tpool", "tpool", "dm-4", 1, true),
                ("dm-4", "pool", "pool", "", 1, true),
                ("dm-5", "thin", "", "", thin, false),
                ("dm-6", "r_rimage_0", "", "dm-7", 1, false),
                ("dm-7", "r", "", "", 1, false),
                ("dm-8", "data-real", "real", "dm-9", 1, false),
            ]
        };
        const G: u64 = 1 << 30;
        let kinds = [
            format!(r#"{{"type": "ext4", "block_size": 4096, "blocks": {0}, "size_bytes": {1}}}"#, 2 * G / 4096, 2 * G),
            format!(r#"{{"type": "xfs", "block_size": 4096, "blocks": {0}, "size_bytes": {1}, "ag_count": 4, "ag_blocks": {2}, "log_blocks": 2560, "log_internal": true}}"#, 2 * G / 4096, 2 * G, G / 8192),
            format!(r#"{{"type": "btrfs", "total_bytes": {0}, "num_devices": 1, "device": {{"devid": 1, "total_bytes": {0}}}}}"#, 2 * G),
            format!(r#"{{"type": "swap", "version": "1", "size_bytes": {}}}"#, 2 * G),
            format!(r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "16777216", "size": "{}"}}]}}"#, 2 * G - (16 << 20)),
            format!(r#"{{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": 1048576, "data_size_bytes": {}}}"#, 2 * G - M),
        ];
        for c in &kinds {
            for (thin, pool_alone) in [(2, true), (2, false), (1, false)] {
                let (mut dms, mut want) = (Vec::new(), Vec::new());
                for (name, lv, layer, holder, gib, own) in stack(thin) {
                    if pool_alone && !own && name != "dm-5" {
                        continue;
                    }
                    let q = |s: &str| if s.is_empty() { String::new() } else { format!("\"{s}\"") };
                    let layer = if layer.is_empty() { "null".into() } else { q(layer) };
                    dms.push(format!(
                        r#"{{"name": "{name}", "size_bytes": {}, "holders": [{}], "content": {c}, "dm": {{"dm_name": "vg0-{lv}", "target": "lvm", "vg": "vg0", "lv": "{lv}", "lv_layer": {layer}}}}}"#,
                        gib * G,
                        q(holder)
                    ));
                    if !own && gib < 2 {
                        want.push(format!("{name} (vg0-{lv})"));
                    }
                }
                let v = parse(&format!(r#"{{"storage": {{"disks": [], "dm_devices": [{}]}}}}"#, dms.join(", "))).unwrap();
                let p = problems(&v);
                let got: Vec<&str> = p.iter().filter_map(|p| p.str_field("dev")).collect();
                assert_eq!(got, want, "{thin} GiB, {c}");
                assert!(p.iter().all(|p| p.contains(", bigger than ")), "{p:?}");
                let t = crate::testutil::Tree::new("sizes-thin-pool");
                let s = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
                warn(&s, &v);
                assert_eq!(s.restore_refused().map_or(0, |r| r.len()), want.len(), "{thin} GiB, {c}");
                if pool_alone {
                    // (A made-up LV: load has nothing that makes it.)
                    let said = crate::load::trial::says(v.get("storage").unwrap().clone()).unwrap();
                    assert!(!said.refuses.iter().any(|r| r.contains(", bigger than ")), "{c}: {said:?}");
                }
            }
        }
    }

    /// An internal log more than mkfs.xfs makes room for in the group it
    /// puts it in (commands.rs `xfs_log_room`; F2 of the review of
    /// a2d4dc7c5): the most mkfs.xfs 6.13.0 and 6.18.0 take is no problem,
    /// and a block more is refused here, before the wipe, not by mkfs.xfs
    /// after it.
    #[test]
    fn an_xfs_log_mkfs_makes_no_room_for() {
        // A 16 MiB XFS of one group, crc, finobt and reflink, sectors and
        // inodes of 512 bytes, its log the most mkfs.xfs takes, with KV in
        // place of its own.
        let xfs = |kv: &[(&str, &str)]| {
            let mut f = vec![
                ("block_size", "4096"),
                ("blocks", "4096"),
                ("ag_count", "1"),
                ("ag_blocks", "4096"),
                ("sector_size", "512"),
                ("inode_size", "512"),
                ("log_blocks", "4053"),
                ("size_bytes", "16777216"),
                ("features", r#"["crc", "finobt", "reflink", "sparse"]"#),
            ];
            for &(k, v) in kv {
                f.retain(|&(o, _)| o != k);
                f.push((k, v));
            }
            let f: Vec<String> = f.iter().map(|(k, v)| format!(r#""{k}": {v}"#)).collect();
            format!(r#"{{"type": "xfs", {}}}"#, f.join(", "))
        };
        // Four groups of 16 MiB; two of 32 MiB, the second 20 MiB; one of
        // 32 MiB and a 10 MiB one mkfs.xfs leaves out.
        let four = [("blocks", "16384"), ("size_bytes", "67108864"), ("ag_count", "4")];
        let two = [("blocks", "13312"), ("size_bytes", "54525952"), ("ag_count", "2"), ("ag_blocks", "8192")];
        let stub = [("blocks", "10752"), ("size_bytes", "44040192"), ("ag_count", "2"), ("ag_blocks", "8192")];
        let with = |base: &[(&'static str, &'static str)], log: &'static str| {
            let mut kv = base.to_vec();
            kv.push(("log_blocks", log));
            xfs(&kv)
        };
        for c in [
            xfs(&[]),
            // One group past its filesystem: made its size, the same room.
            xfs(&[("ag_blocks", "8192")]),
            // A 1 MiB stripe unit: twice it for the root inode chunk.
            xfs(&[("stripe_unit", "256"), ("stripe_width", "512"), ("log_blocks", "3573")]),
            with(&four, "4085"),
            with(&two, "5114"),
            with(&stub, "8149"),
            // An external log is no group's.
            xfs(&[("log_internal", "false"), ("log_blocks", "4096")]),
        ] {
            assert!(problems(&dump(0, &c, "")).is_empty(), "{c}");
        }
        // The most it takes, one less than the log, in group 0 of 1.
        let room = |n: u64, ag: u64| {
            format!("an internal log of log_blocks {n}, more than the {} blocks mkfs.xfs makes room for in group 0 of 1, the one it puts the log in: {ag} blocks less its headers, reserves and the root directory's inode chunk", n - 1)
        };
        for (c, what) in [
            (xfs(&[("log_blocks", "4054")]), room(4054, 4096)),
            (xfs(&[("stripe_unit", "256"), ("stripe_width", "512"), ("log_blocks", "3574")]), room(3574, 4096)),
            (with(&four, "4086"), "an internal log of log_blocks 4086, more than the 4085 blocks mkfs.xfs makes room for in group 2 of 4, the one it puts the log in: 4096 blocks less its headers and reserves".into()),
            (with(&two, "5115"), "an internal log of log_blocks 5115, more than the 5114 blocks past the headers of group 1 of 2, the one mkfs.xfs puts the log in: the short last group, of 5120 blocks".into()),
            (with(&stub, "8150"), room(8150, 8192)),
        ] {
            for part in [64 * M, 0] {
                let p = problems(&dump(part, &c, ""));
                assert_eq!(p.len(), 1, "{c}: {p:?}");
                assert_eq!(p[0].str_field("dev"), Some("vda1"));
                assert!(
                    p[0].starts_with(&format!("vda1: the dump's xfs has {what}: mkfs.xfs (xfsprogs 5.19 and newer) makes no such log, and fails on it only once the disk is wiped")),
                    "{}",
                    p[0]
                );
            }
        }
    }

    /// A volume group whose sizes load can't work with: a thin LV without
    /// the extent size, and extents that together are past 2^64 bytes, each
    /// said with the group, the LV and the field.
    #[test]
    fn a_volume_group_load_cant_count() {
        let vg = |ext: &str, segs: &str, pvs: &str| {
            parse(&format!(
                r#"{{"name": "vg0", {ext} "physical_volumes": [{pvs}],
                    "logical_volumes": [{{"name": "lv", "segments": [{segs}]}}]}}"#
            ))
            .unwrap()
        };
        let e = r#""extent_size_bytes": 4194304,"#;
        let seg = |kind: &str, n: u64| format!(r#"{{"type": "{kind}", "extent_count": {n}}}"#);
        let pv = |n: u64| format!(r#"{{"name": "/dev/vda2", "pe_count": {n}}}"#);
        assert_eq!(vg_impossible(&vg(e, &seg("striped", 1 << 30), &pv(1 << 30))), None);
        assert_eq!(vg_impossible(&vg("", &seg("striped", 100), &pv(100))), None);
        // Each 2^63 bytes in extents of 4 MiB: two are past 2^64.
        let half = 1u64 << 41;
        for (ext, segs, pvs, what) in [
            ("", seg("thin-pool", 100), pv(100), "the dump doesn't give vg0's extent size (extent_size_bytes), so the size of vg0/lv isn't known"),
            ("", seg("thin", 100), pv(100), "the dump doesn't give vg0's extent size"),
            (e, format!("{0}, {0}", seg("linear", half)), pv(1), "the extent_count of vg0/lv's segments together is past 2^64 bytes"),
            (e, seg("striped", 1), format!("{0}, {0}", pv(half)), "the pe_count of vg0's physical volumes together is past 2^64 bytes"),
        ] {
            let w = vg_impossible(&vg(ext, &segs, &pvs)).unwrap_or_default();
            assert!(w.starts_with(what), "{w}");
        }
        // Two LVs' striped extents together.
        let two = parse(&format!(
            r#"{{"name": "vg0", "extent_size_bytes": 4194304, "logical_volumes": [
                {{"name": "a", "segments": [{0}]}}, {{"name": "b", "segments": [{0}]}}]}}"#,
            seg("striped", half)
        ))
        .unwrap();
        let w = vg_impossible(&two).unwrap_or_default();
        assert!(w.starts_with("the extent_count of vg0's logical volumes together is past 2^64 bytes"), "{w}");
    }

    /// A partition that ends past where its target's table lets it is
    /// refused: on MBR the disk's end; on GPT the last usable LBA sfdisk
    /// gives the table there (the dump's on a target the source's size,
    /// else sfdisk's own before the backup's entries and header).  So is a
    /// GPT whose last usable LBA is past sfdisk's own.  A target that holds
    /// them takes them, and the big disks are as fine.
    #[test]
    fn a_partition_past_the_target() {
        // sda (DISK bytes of SS-byte sectors, partition table TABLE) with
        // sda1 SECTORS long from START, onto a target of TARGET bytes whose
        // table ends at NEW_END (`Mapping::new_end`).
        let of = |table: &str, disk: u64, ss: u64, start: u64, sectors: u64, target: u64, new_end: Option<u64>| {
            let l = crate::load::layout::Layout::from_json(
                parse(&format!(
                    r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}},
                        "storage": {{"disks": [{{"name": "sda", "size_bytes": {disk}, "logical_sector_size": {ss}, "partition_table": {table},
                          "partitions": [{{"name": "sda1", "number": 1, "start_lba": {start}, "sectors": {sectors}, "type": "x"}}]}}]}}}}"#
                ))
                .unwrap(),
            )
            .unwrap();
            past_target(&l, &[("sda".into(), "/dev/sdq".into(), target, new_end)])
        };
        let end = "the dump is damaged, or that disk's table was, and sfdisk makes no such partition; a target that holds it takes it";
        for (disk, ss) in [(32 * M, 512), (16 << 40, 512), (16 << 40, 4096), (1 << 50, 512), (1 << 50, 4096)] {
            let (total, more) = (disk / ss, Some(disk + (1 << 20)));
            // MBR: to the disk's last sector.
            let dos = r#"{"type": "dos"}"#;
            let all = total - 2048;
            assert!(of(dos, disk, ss, 2048, all, disk, None).is_empty(), "{disk} {ss}");
            let p = of(dos, disk, ss, 2048, all + 1, disk, None);
            assert_eq!(p.len(), 1, "{disk} {ss}");
            assert_eq!(p[0].str_field("dev"), Some("sda1"));
            assert!(
                p[0].starts_with(&format!("sda -> /dev/sdq: the dump's partition sda1 has {} sectors from sector 2048, which end past the end of the disk", all + 1)),
                "{}",
                p[0]
            );
            assert!(of(dos, disk, ss, 2048, all + 1, disk + ss, Some(disk + ss)).is_empty());
            // A target smaller than the source is refused as that.
            assert!(of(dos, disk, ss, 2048, all, disk - ss, None).is_empty());

            // GPT with no last usable LBA in the dump: sfdisk's own, before
            // the backup's 16 KiB of entries and its header.
            let gpt = r#"{"type": "gpt"}"#;
            let entries = 16384 / ss;
            let own = total - 2 - entries;
            let all = own + 1 - 2048;
            assert!(of(gpt, disk, ss, 2048, all, disk, None).is_empty(), "{disk} {ss}");
            let p = of(gpt, disk, ss, 2048, all + 1, disk, None);
            assert_eq!(p.len(), 1, "{disk} {ss}");
            assert_eq!(p[0].str_field("dev"), Some("sda1"));
            assert_eq!(
                p[0].text,
                format!(
                    "sda -> /dev/sdq: the dump's partition sda1 has {} sectors from sector 2048, which end past the last its GPT can use here (sector {own}: {total} sectors of {ss} bytes, less the backup GPT's header and its {entries} sectors of entries): {end}",
                    all + 1
                )
            );
            // A target a sector bigger moves the backup a sector on.
            assert!(of(gpt, disk, ss, 2048, all + 1, disk + ss, Some(disk + ss)).is_empty());
            assert_eq!(of(gpt, disk, ss, 2048, all + 2, disk + ss, Some(disk + ss)).len(), 1);

            // The dump's last usable LBA, kept on a target the same size.
            let last = own - 7;
            let kept = format!(r#"{{"type": "gpt", "last_usable_lba": {last}, "entry_count": 128, "backup_lba": {}}}"#, total - 1);
            let all = last + 1 - 2048;
            assert!(of(&kept, disk, ss, 2048, all, disk, None).is_empty());
            let p = of(&kept, disk, ss, 2048, all + 1, disk, None);
            assert_eq!(p.len(), 1, "{p:?}");
            assert!(
                p[0].ends_with(&format!(
                    "which end past the last its GPT can use here (sector {last}, the dump's last usable LBA, which a target of the source's size keeps): {end}"
                )),
                "{}",
                p[0]
            );
            // On a bigger one the table keeps the source's tail past it.
            assert!(of(&kept, disk, ss, 2048, all + 1, disk + (1 << 20), more).is_empty());

            // A last usable LBA past sfdisk's own: no table on a target the
            // same size, whatever its partitions; a bigger one takes it.
            let past = format!(r#"{{"type": "gpt", "last_usable_lba": {}, "entry_count": 128}}"#, own + 1);
            let p = of(&past, disk, ss, 2048, 2048, disk, None);
            assert_eq!(p.len(), 1, "{p:?}");
            assert_eq!(p[0].str_field("disk"), Some("sda"));
            assert_eq!(p[0].field("last_usable_lba").and_then(Value::as_u64), Some(own + 1));
            assert_eq!(
                p[0].text,
                format!(
                    "sda -> /dev/sdq: the dump's GPT ends its usable sectors at {}, past {own}, the last sfdisk gives a GPT of 128 entries here ({total} sectors of {ss} bytes, less the backup GPT's header and its {entries} sectors of entries): the dump is damaged, or that disk's table was, and sfdisk makes no such table; a target that holds it takes it",
                    own + 1
                )
            );
            assert_eq!(of(&past, disk, ss, 2048, all + 9, disk, None).len(), 1);
            assert!(of(&past, disk, ss, 2048, 2048, disk + (1 << 20), more).is_empty());
        }
        // The og2 review's case (util-linux 2.41.5: "The last usable GPT
        // sector is 65502, but 65530 is requested"): 32 MiB, the dump's last
        // usable LBA 65502, sda1 to sector 65530, in the backup's entries.
        let gpt = r#"{"type": "gpt", "last_usable_lba": 65502, "entry_count": 128, "backup_lba": 65535}"#;
        let p = of(gpt, 32 * M, 512, 2048, 63483, 32 * M, None);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("63483 sectors from sector 2048, which end past the last its GPT can use here (sector 65502,"), "{}", p[0]);
        // Fewer entries: less of the end is the backup's (4 of them, one
        // sector: sfdisk's own last usable LBA is 65533).
        let four = r#"{"type": "gpt", "entry_count": 4}"#;
        assert!(of(four, 32 * M, 512, 2048, 65534 - 2048, 32 * M, None).is_empty());
        assert_eq!(of(four, 32 * M, 512, 2048, 65535 - 2048, 32 * M, None).len(), 1);
        // A partition with no name: its number, in the text and the JSON,
        // no empty dev.
        let l = crate::load::layout::Layout::from_json(
            parse(
                r#"{"format": "bko-holt", "schema": 1, "os": {"id": "debian", "version_id": "13"},
                    "storage": {"disks": [{"name": "sda", "size_bytes": 33554432, "logical_sector_size": 512, "partition_table": {"type": "dos"},
                      "partitions": [{"name": "", "number": 1, "start_lba": 2048, "sectors": 65535, "type": "0x83"}]}]}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let p = past_target(&l, &[("sda".into(), "/dev/sdq".into(), 32 * M, None)]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].str_field("dev"), None);
        assert_eq!(p[0].field("number").and_then(Value::as_u64), Some(1));
        assert_eq!(p[0].str_field("disk"), Some("sda"));
        assert!(p[0].to_string().contains("the dump's partition number 1 has 65535 sectors"), "{}", p[0]);
    }
}
