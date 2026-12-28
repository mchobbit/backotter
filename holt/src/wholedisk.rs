//! A disk that holds a filesystem, swap, a RAID member or a PV itself, with
//! what is left of a partition table over or under it: the dump has what is
//! on the disk and no table, so that a restore brings back just that
//! (`settle`, from `report::devices`; Linux only).
//!
//! The table counts for nothing only when nothing can use it: the kernel
//! shows no partition of it, and either its primary GPT is damaged or gone
//! (the kernel takes no other), or it lists no partition and the disk is in
//! use as a whole.  Whatever else is there, a signature may be an older
//! system's: the table stays, and with it dump's warning and load's refusal
//! (load/unmakeable.rs, load/unrecognised.rs).  So does one whose copy at the
//! disk's end lists partitions, on a disk in no use, unless what is there is
//! newer than it (`newer_than_gpt`): dump says that it has neither (`beside`).
//! And so does one over or under what load would refuse the layout for, or
//! make nothing of: load itself is asked (`put_back`, `crate::load::trial`).
//! A disk in no use then comes back with an empty table, as it did before this
//! module, or can be left out, and one in use is refused as before.
//!
//! A FAT's first sector is an MBR to whoever reads it as one, and
//! `mkfs.vfat -I` puts an entry in it for a partition from sector 0.  Such a
//! disk keeps its table in the dump, marked `whole_disk`: a bko-holt older
//! than this module refuses it as ever, where without the table it would
//! run mkfs.fat with no `-I`, which stops there with the disks wiped.
//! `Layout::from_json` takes the mark (`fat_layout`).  dump says what an
//! older GPT under it still lists, as it does of the others (`warn_idle`).
//!
//! And an MBR with boot code and no partition on a disk with nothing else:
//! the dump has the code, and load writes the sector back.

use crate::blockdev::Kind;
use crate::bootcode::BootKind;
use crate::bytes::{ByteSource, is_zero, sub};
use crate::json::{Obj, Value};
use crate::load::trial::{self, Says};
use crate::mounts::{self, FstabEntry};
use crate::parttable::{self, Table, Unshown};
use crate::probe::{self, Content, misc};
use crate::report::{self, Dev};
use crate::sys::Sys;

/// In a dump's `tool.features`: the bko-holt that made it has this module.
pub(crate) const FEATURE: &str = "whole_disk_content";

/// The filesystems on more than one device, each with a superblock, of which
/// a mount names one.
const MULTI: [&str; 2] = ["btrfs", "bcachefs"];

/// Whether the dump V is an older bko-holt's, so that one made now may have
/// what is on a disk where V has a table alone.  Not one of another system
/// (`Family`), nor of a disk read from outside its own (`os.read_offline`):
/// this module has no part in those yet.
pub(crate) fn older(v: &Value) -> bool {
    let features = v.at(&["tool", "features"]).and_then(Value::as_array);
    !features.is_some_and(|f| f.iter().any(|x| x.as_str() == Some(FEATURE)))
        && crate::other::Family::of_layout(v).is_none()
        && v.at(&["os", "read_offline"]) != Some(&Value::Bool(true))
}

/// What the kernel has on the disk D of DEVS as a whole: the types of
/// content that explain it (a `None`: nothing this knows does).
fn uses(sys: &Sys, devs: &[Dev], d: &Dev) -> Vec<Option<&'static str>> {
    let path = d.b.dev_path();
    let mut out = Vec::new();
    let mountinfo = sys.read("/proc/self/mountinfo").unwrap_or_default();
    for m in mounts::parse_mountinfo(&mountinfo) {
        if m.devno == d.b.devno || m.source == path {
            out.push(mounted_as(&m.fstype));
        }
    }
    let swaps = sys.read("/proc/swaps").unwrap_or_default();
    if mounts::parse_swaps(&swaps).iter().any(|s| s.file == path) {
        out.push(Some("swap"));
    }
    // Of one on more than one device, a mount names one, and not always by its
    // /dev path.
    for fs in MULTI {
        if !report::fs_members(sys, fs, std::slice::from_ref(&d.b.name)).is_empty() {
            out.push(mounted_as(fs));
        }
    }
    for h in &d.b.holders {
        let over = devs.iter().find(|x| x.b.name == *h);
        let dm = over.and_then(|x| x.b.dm_uuid.as_deref()).unwrap_or("");
        out.push(match over.map(|x| x.b.kind) {
            Some(Kind::Md) => Some("linux_raid_member"),
            Some(Kind::Dm) if dm.starts_with("LVM-") => Some("LVM2_member"),
            Some(Kind::Dm) if dm.starts_with("CRYPT-LUKS") => Some("crypto_LUKS"),
            _ => None,
        });
    }
    out
}

/// The use a mount of FSTYPE is (`uses`).
fn mounted_as(fstype: &str) -> Option<&'static str> {
    match fstype {
        "ext2" | "ext3" | "ext4" => Some("ext"),
        "xfs" => Some("xfs"),
        "btrfs" => Some("btrfs"),
        "f2fs" => Some("f2fs"),
        "bcachefs" => Some("bcachefs"),
        "nilfs2" => Some("nilfs2"),
        "jfs" => Some("jfs"),
        "vfat" | "msdos" => Some("vfat"),
        _ => None,
    }
}

/// What uses the disk D of DEVS, whose signatures are FOUND, as a whole: what
/// the kernel has on it, or else the automounts that wait for it.  (Of a disk
/// that is held, FOUND may have what is inside: the filesystem of an md array,
/// at a member's start.)
fn used(sys: &Sys, devs: &[Dev], d: &Dev, found: &[Content]) -> Vec<Option<&'static str>> {
    let now = uses(sys, devs, d);
    if now.is_empty() {
        waiting(sys, devs, d, found)
    } else {
        now
    }
}

/// The uses of the disk D of DEVS, whose signatures are FOUND, that fstab's
/// automounts still waiting at their mount point have, as `uses` gives them:
/// the dump mounts each one after `settle` (report.rs, `trigger_automounts`),
/// and backs it up as in use.  D's are those whose line names it, as that
/// resolves it, or another device of a filesystem on D too (`shared`); or,
/// where that finds no device, one of FOUND, which DEVS lacks of a disk with
/// a GPT.
fn waiting(sys: &Sys, devs: &[Dev], d: &Dev, found: &[Content]) -> Vec<Option<&'static str>> {
    let fstab = sys.read("/etc/fstab").unwrap_or_default();
    let mountinfo = sys.read("/proc/self/mountinfo").unwrap_or_default();
    let mi = mounts::parse_mountinfo(&mountinfo);
    let mut out = Vec::new();
    for e in mounts::parse_fstab(&fstab) {
        if e.waiting_at(&mi).is_none() {
            continue;
        }
        match report::resolve_early(sys, devs, &mi, &e.spec) {
            Some(n) if n != d.b.name => out.extend(shared(sys, devs, &n, found, &e).map(Some)),
            None if by_tag(found, &e.spec).is_none() => {}
            _ => out.push(mounts_of(found, &e)),
        }
    }
    out
}

/// The type of what the automount line E mounts of the device it names, whose
/// signatures are FOUND, as `mounted_as` gives it.  Of type `auto`, that of
/// the one it names by a tag, or of the only one there: mount can't tell,
/// either, which of several it is.
fn mounts_of(found: &[Content], e: &FstabEntry) -> Option<&'static str> {
    let only = match found {
        [c] if e.vfstype == "auto" => Some(c),
        _ => None,
    };
    let named = by_tag(found, &e.spec).or(only);
    mounted_as(&e.vfstype).or(named.and_then(|c| mounted_as(&c.kind)))
}

/// The type of the btrfs or bcachefs that the automount line E mounts of the
/// device N of DEVS, where one of FOUND, a disk's signatures, is another
/// device of it: of its UUID, and no copy of N's own part.
fn shared(
    sys: &Sys,
    devs: &[Dev],
    n: &str,
    found: &[Content],
    e: &FstabEntry,
) -> Option<&'static str> {
    if !found.iter().any(|c| MULTI.contains(&c.kind.as_str())) {
        return None;
    }
    let dev = devs.iter().find(|x| x.b.name == n)?;
    let there = signatures(&sys.open_dev(&dev.b.dev_path())?);
    let kind = mounts_of(&there, e)?;
    let on = there.iter().find(|t| t.kind == kind)?;
    // (Other types have no member ID: equal, as a copy's are.)
    let other = |c: &Content| {
        c.kind == kind && c.uuid == on.uuid && report::member_id(c) != report::member_id(on)
    };
    found.iter().any(other).then_some(kind)
}

/// The one of FOUND that the fstab spec SPEC names by its UUID or label, or by
/// udev's link of that.  Of an md member no other than itself: udev looks no
/// further, and the array's filesystem is there too.
pub(crate) fn by_tag<'a>(found: &'a [Content], spec: &str) -> Option<&'a Content> {
    let own = if member(found) { 1 } else { found.len() };
    let has = |key: &str, v: &str| {
        found.iter().take(own).find(|c| match key {
            "UUID" => c.uuid.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(v)),
            "LABEL" => c.label.as_deref() == Some(v),
            _ => false,
        })
    };
    if let Some((key, name)) = report::link_tag(spec) {
        return has(key, &name);
    }
    let (key, val) = spec.split_once('=')?;
    let (blkid, systemd) = report::tag_value(val);
    blkid
        .and_then(|v| has(key, v))
        .or_else(|| has(key, systemd))
}

/// Whether FOUND, a disk's signatures, has an md member's, which is the first
/// one looked for (`probe_all`).
fn member(found: &[Content]) -> bool {
    found.first().is_some_and(|c| c.kind == "linux_raid_member")
}

/// The signatures on SRC, a disk or array as a whole, less what a GPT left
/// of an older FAT (`parttable::under_gpt`) or swap (`misc::swap_fits`).
pub(crate) fn signatures(src: &dyn ByteSource) -> Vec<Content> {
    let mut found = probe::probe_all(src);
    found.retain(|c| match c.kind.as_str() {
        "swap" => misc::swap_fits(src, c),
        kind => !parttable::under_gpt(src, kind),
    });
    found
}

/// Whether the first sector of SRC is no MBR (no 0x55AA ends it) but the
/// header of what FOUND has there: LUKS's, an XFS's superblock or an md 1.1
/// one.  It reads as code to `bootcode::identify`, and is none.
fn headed(src: &dyn ByteSource, found: &[Content]) -> bool {
    let first = src.read_at(0, 512);
    !matches!(sub(&first, 510, 2), [0x55, 0xaa])
        && found.iter().any(|c| {
            matches!(c.kind.as_str(), "crypto_LUKS" | "xfs")
                || c.kind == "linux_raid_member" && c.version.as_deref() == Some("1.1")
        })
}

/// Whether content of type KIND explains USE (`uses`).
fn explains(kind: &str, used: Option<&str>) -> bool {
    used.is_some_and(|u| kind == u || u == "ext" && matches!(kind, "ext2" | "ext3" | "ext4"))
}

/// A disk read as one that is zero up to byte TO.
struct Blank<'a> {
    src: &'a dyn ByteSource,
    to: u64,
}

impl ByteSource for Blank<'_> {
    fn size(&self) -> u64 {
        self.src.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut out = self.src.read_at(offset, len);
        let n = usize::try_from(self.to.saturating_sub(offset)).unwrap_or(usize::MAX);
        out.iter_mut().take(n).for_each(|b| *b = 0);
        out
    }
}

/// The first of FOUND, what SRC holds, that is newer than the GPT that was
/// there: its signature is, in part at least, where the GPT's first copy was
/// (the protective MBR, the header and 16 KiB of entries: sectors 0 to 33, or
/// 0 to 5 where a sector, SS, is 4 KiB).  Writing the GPT would have destroyed
/// it, as with those bytes blank it isn't read the same.  One elsewhere
/// (btrfs's at 64 KiB, JFS's at 32 KiB, an md 0.90's near the end) may be what
/// the disk held before it was partitioned.  (So may one in the protective
/// MBR's boot code, which stays as it was: XFS's.  It reads as code, and
/// `content` leaves such a disk alone.)
fn newer_than_gpt(src: &dyn ByteSource, ss: u64, found: &[Content]) -> Option<usize> {
    let to = 2 * ss + 128 * 128;
    let spared = probe::probe_all(&Blank { src, to });
    let spared: Vec<Value> = spared.iter().map(Content::to_json).collect();
    found.iter().position(|c| !spared.contains(&c.to_json()))
}

/// What the disk D of DEVS, whose first bytes and end SRC reads, holds
/// itself, if the table it has counts for nothing; and whether nothing uses
/// it (`used`).  (Whether load does better with that than with the table is
/// `put_back`'s to say.)
fn content(sys: &Sys, devs: &[Dev], d: &Dev, src: &dyn ByteSource) -> Option<(Vec<Content>, bool)> {
    let table = d.table.as_ref()?;
    let mut found = signatures(src);
    let used = used(sys, devs, d, &found);
    let dead = match table {
        Table::Gpt { gpt, .. } if gpt.primary_ok => {
            if !gpt.parts.is_empty() || used.is_empty() {
                return None;
            }
            true
        }
        Table::Gpt { .. } => true,
        // The protective MBR a GPT left, no copy of which is there: one that
        // can't be read may be, and list partitions, so on a disk in no use,
        // what is there may be older than they are.
        Table::Mbr(m) => {
            !m.parts.is_empty()
                && m.parts.iter().all(|p| p.ptype == 0xee)
                && matches!(
                    parttable::unshown(src, d.ss(), d.b.size_bytes),
                    Some((Unshown::Lost, _))
                )
                && !(used.is_empty() && parttable::gpt_unread(src, d.ss()))
        }
    };
    // A boot loader there, or code nothing names, would be lost; a LUKS
    // header or an md 1.1 superblock that took the place of an MBR is none.
    let code = d.boot_code.as_ref().map_or(BootKind::None, |b| b.kind);
    if !dead || code != BootKind::None && !headed(src, &found) {
        return None;
    }
    // What is in use is what is there: any other signature is older.
    if !used.is_empty() {
        let at = |u: &Option<&str>| found.iter().position(|c| explains(&c.kind, *u));
        let first = at(used.first()?)?;
        if used.iter().any(|u| at(u) != Some(first)) {
            return None;
        }
        let c = found.remove(first);
        found.insert(0, c);
    } else if matches!(table, Table::Gpt { gpt, .. } if !gpt.parts.is_empty()) {
        // In no use, over partitions that the GPT's copy at the disk's end
        // lists: only what is newer than the GPT can be all there is.  On an
        // md member that may be the array's filesystem: it stays a member.
        let first = newer_than_gpt(src, d.ss(), &found)?;
        // DECISION(older-gpt-under-file-system): a disk with a file system on the whole of it, over
        // an older GPT, comes back with the file system only. Alternative: keep the old table.
        // User, 2026-12-24.
        if !member(&found) {
            let c = found.remove(first);
            found.insert(0, c);
        }
    }
    (!found.is_empty()).then_some((found, used.is_empty()))
}

/// The types of what the disk D of DEVS, which SRC reads and whose table
/// `content` keeps, holds itself in no use, beside a GPT that lists
/// partitions, none of which the kernel shows.  Either may be what is wanted,
/// and the dump has neither (report.rs, `warn_unshown`).  None where a ZFS
/// pool has D, or may have it: that is `warn_over_gpt`'s to say.
fn beside(sys: &Sys, devs: &[Dev], d: &Dev, src: &dyn ByteSource) -> Vec<String> {
    let found = match &d.table {
        Some(Table::Gpt { gpt, .. }) if !gpt.parts.is_empty() => signatures(src),
        _ => return Vec::new(),
    };
    if !used(sys, devs, d, &found).is_empty() || in_pool(sys, d, &found) != Ok(None) {
        return Vec::new();
    }
    found.into_iter().map(|c| c.kind).collect()
}

/// Whether SRC, a disk with the table T, holds a FAT and nothing else, whose
/// first sector is what makes T: no entry in it, or one for a partition
/// from sector 0 (`mkfs.vfat -I`'s), and the zeros of an MBR between its
/// disk signature and its entries (bytes 444 and 445), as load writes them
/// (`fat_mbr`): a boot message that runs into them isn't one's.
pub(crate) fn is_fat(src: &dyn ByteSource, t: &Table) -> bool {
    let Table::Mbr(m) = t else { return false };
    let sector = src.read_at(0, 512);
    let entries = sub(&sector, 446, 64);
    let own = match m.parts.as_slice() {
        [] => is_zero(entries),
        [p] => p.number == 1 && p.start == 0 && is_zero(sub(entries, 16, 48)),
        _ => false,
    };
    let code = crate::bootcode::identify(&m.boot_code).kind;
    let found = probe::probe_all(src);
    own && is_zero(sub(&sector, 444, 2))
        && matches!(code, BootKind::None | BootKind::Unknown | BootKind::Windows)
        && matches!(found.as_slice(), [c] if c.kind == "vfat")
}

/// Whether the disk D of DEVS has an MBR with boot code and no entry, and
/// nothing else that SRC, udev or the kernel's tables show: code that needs
/// no other sector, and no filesystem's (NTFS, exFAT: no probe knows them).
/// Load zeroes the disk's head and end and writes back the sector alone, so
/// all else there is zero (`rest_zero`): a loader that keeps more of itself
/// after the MBR (GRUB4DOS's grldr.mbr, Plop) isn't, nor are the partitions
/// of a table whose entries were wiped, from sector 63 or 2048.
fn code_only(sys: &Sys, devs: &[Dev], d: &Dev, src: &dyn ByteSource) -> bool {
    let Some(Table::Mbr(m)) = &d.table else {
        return false;
    };
    let sector = src.read_at(0, 512);
    m.parts.is_empty()
        && is_zero(sub(&sector, 444, 66))
        && d.contents.is_empty()
        && d.b.udev.get("ID_FS_TYPE").is_none()
        && uses(sys, devs, d).is_empty()
        // A boot sector's jump over its BPB, and the name in it.
        && !matches!(sub(&sector, 3, 8), b"NTFS    " | b"EXFAT   " | b"-FVE-FS-" | b"ReFS\0\0\0\0")
        && !(matches!(sector.first(), Some(0xeb | 0xe9)) && sub(&sector, 3, 8).iter().all(|b| (0x20..0x7f).contains(b)))
        && d.boot_code.as_ref().is_some_and(|b| {
            matches!(
                b.kind,
                BootKind::Unknown | BootKind::Windows | BootKind::Syslinux
            )
        })
        && rest_zero(src)
}

/// Whether SRC, a disk, is all zero past its first 512 bytes where load
/// zeroes it (load/commands.rs, `zero_disk`): the rest of its first
/// `ZERO_HEAD` bytes, and its last `ZERO_TAIL`.  A read that comes back
/// short isn't.
fn rest_zero(src: &dyn ByteSource) -> bool {
    use crate::load::commands::{ZERO_HEAD, ZERO_TAIL};
    let size = src.size();
    let head = ZERO_HEAD.min(size);
    let tail = size.saturating_sub(ZERO_TAIL).max(head);
    let zero = |at: u64, end: u64| {
        let len = usize::try_from(end.saturating_sub(at)).unwrap_or(usize::MAX);
        len == 0 || src.read_exact_at(at, len).is_some_and(|b| is_zero(&b))
    };
    size >= 512 && zero(512, head) && zero(tail, size)
}

/// The imported ZFS pool that has the disk D itself as a device, where FOUND,
/// D's signatures, has a pool's label: its mounts name no device.  (For what
/// is said of D alone: `uses` doesn't know it, so what the dump takes of D
/// goes by the signatures.)
///
/// # Errors
///
/// That zpool gives no answer, though ZFS is loaded: a pool may have D.
pub(crate) fn in_pool(sys: &Sys, d: &Dev, found: &[Content]) -> Result<Option<String>, String> {
    if !found.iter().any(|c| c.kind == "zfs_member") {
        return Ok(None);
    }
    let pools = crate::load::target::imported_pools(None, sys)?;
    let has = pools.into_iter().find(|p| p.devices.contains(&d.b.name));
    Ok(has.map(|p| p.name))
}

/// How many partitions the GPT on the disk D, which SRC reads, lists, or what
/// is left of one.
fn listed(d: &Dev, src: &dyn ByteSource) -> usize {
    parttable::read_gpt(src, d.ss()).map_or(0, |g| g.parts.len())
}

/// Of the md member on the disk D of DEVS that FOUND, what D holds, has first:
/// whose it is, if an array of its UUID runs here without D (it was taken out
/// or failed; or D is a copy of a disk that is in it, or that disk by another
/// path).
pub(crate) fn of_running(sys: &Sys, devs: &[Dev], d: &Dev, found: &[Content]) -> Option<String> {
    let uuid = found.first().filter(|_| member(found))?.uuid.as_ref()?;
    let running = |h: &&String| devs.iter().any(|a| a.b.kind == Kind::Md && a.b.name == **h);
    let a = devs
        .iter()
        .filter(|x| x.b.name != d.b.name)
        .filter_map(|x| Some((x, x.b.holders.iter().find(running)?)))
        .find(|(x, _)| {
            let src = sys.open_dev(&x.b.dev_path());
            let c = src.and_then(|s| probe::md::probe(&s));
            c.is_some_and(|c| c.uuid.as_ref() == Some(uuid))
        })
        .map(|(_, a)| a)?;
    Some(format!(
        "it is of {a}, which runs without this disk (a stale member, or a copy of one)"
    ))
}

/// The md array that holds D and isn't started: the scan (`blockdev::scan`)
/// leaves it out of DEVS, having no size.  Not firmware RAID's container,
/// which never is: the arrays in it hold the disk too.
pub(crate) fn unstarted<'a>(sys: &Sys, devs: &[Dev], d: &'a Dev) -> Option<&'a str> {
    let md = |h: &str, f: &str| sys.read_trim(&format!("/sys/block/{h}/md/{f}"));
    let mut held = d.b.holders.iter().map(String::as_str);
    held.find(|h| {
        !devs.iter().any(|x| x.b.name == *h)
            && md(h, "array_state").is_some()
            && !md(h, "metadata_version").is_some_and(|v| v.starts_with("external:"))
    })
}

/// Says of each md array that isn't started (`unstarted`) that the dump lacks
/// it, with those of DEVS it holds.  Not of one that has a device IS_SAID says
/// has its warning: what is on it isn't in the backup.
pub(crate) fn warn_unstarted(sys: &Sys, devs: &[Dev], is_said: impl Fn(&str) -> bool) {
    #[cfg(test)]
    if as_before::on() {
        return;
    }
    let mut arrays: Vec<(&str, Vec<&str>)> = Vec::new();
    for d in devs {
        let Some(a) = unstarted(sys, devs, d) else {
            continue;
        };
        match arrays.iter_mut().find(|(x, _)| *x == a) {
            Some((_, on)) => on.push(&d.b.name),
            None => arrays.push((a, vec![&d.b.name])),
        }
    }
    arrays.retain(|(_, on)| !on.iter().any(|d| is_said(d)));
    for (a, on) in arrays {
        sys.warn(format!(
            "{a}: an md array that is assembled but not started (on {}): this dump has neither it nor what is on it, and a restore makes neither; {}",
            on.join(", "),
            again(sys, &format!("start it (`mdadm --run /dev/{a}`)"))
        ));
    }
}

/// What to do for an md array that the dump lacks: HOW to start it, then dump
/// again; but where the backup is the system's own partitions, that gets it
/// into none.
fn again(sys: &Sys, how: &str) -> String {
    if crate::report::has_own_tree(sys) {
        format!("if it holds data, {}", crate::load::unbacked::ANOTHER_WAY)
    } else {
        format!("if that is what is wanted, {how} and dump again")
    }
}

/// What messages call D, a whole disk or an md array.
pub(crate) fn thing(d: &Dev) -> &'static str {
    if d.b.kind == Kind::Md {
        "array"
    } else {
        "disk"
    }
}

/// Says what the dump lacks of the disk D of DEVS, which holds FOUND itself,
/// in no use: the partitions that what is left of an older GPT there lists
/// (LISTED of them), which may be what is wanted; and an md member's array,
/// whatever that GPT lists, and with no table at all: a restore makes nothing
/// of a member alone; and that a closed LUKS container doesn't come back, nor
/// what is in it.  Of a disk that a pool has, only where the dump takes
/// something older for what is on it; where zpool doesn't say, not that
/// nothing uses it.
fn warn_idle(sys: &Sys, devs: &[Dev], d: &Dev, listed: usize, found: &[Content], made: bool) {
    let Some(first) = found.first() else { return };
    let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
    let (name, kinds, thing) = (&d.b.name, kinds.join(" and "), thing(d));
    let pool = in_pool(sys, d, found);
    if let Ok(Some(pool)) = pool {
        let first = &first.kind;
        if first != "zfs_member" {
            sys.warn(format!(
                "{name}: {kinds} is on the {thing} itself, in use by the ZFS pool {pool}, and this dump takes the {thing} for {first}, an older one's remains most likely, so a restore may not bring the pool back on it; clear that signature on the source (`wipefs /dev/{name}` lists what is on the {thing}; `wipefs -b -f -o OFFSET /dev/{name}` for only the {first} lines, never another's, clears one and keeps a copy of it in root's home) and dump again"
            ));
        }
        return;
    }
    let by = match pool {
        Err(why) => format!("a ZFS pool perhaps ({why})"),
        Ok(_) => "nothing here".into(),
    };
    let on = format!("{name}: {kinds} is on the {thing} itself, in use by {by}");
    let running = of_running(sys, devs, d, found);
    let closed = first.kind == "crypto_LUKS";
    if listed == 0 {
        match running {
            Some(it_is) => sys.warn(format!(
                "{on}: {it_is}, so a restore makes nothing of it; if it belongs in that array, put it back there and dump again"
            )),
            None if member(found) => sys.warn(format!(
                "{on}: its array isn't running, so this dump has neither the array nor what is on it, and a restore makes neither; {}",
                again(sys, "start it")
            )),
            // (`Builder::closed_luks_note` says so at the restore.)
            None if closed => sys.warn(format!(
                "{on}: a LUKS container that is closed, so this dump has nothing of what is in it, and a restore brings back neither that nor the container, not even its header; if that is what is wanted, open it, mount what is in it, and dump again"
            )),
            None if !made => sys.warn(format!(
                "{on}: a restore makes nothing of it, so the {thing} comes back with nothing on it"
            )),
            None => {}
        }
        return;
    }
    let array = match running {
        Some(it_is) => format!("; {it_is}"),
        None if member(found) => ", nor the array, which isn't running (if that is what is wanted, start it and dump again)".into(),
        None if closed => ", nor what is in the LUKS container, which is closed, and a restore doesn't bring that back, not even its header (if that is what is wanted, open it, mount what is in it, and dump again)".into(),
        None if !made => ", and a restore makes nothing of that".into(),
        None => String::new(),
    };
    sys.warn(format!(
        "{on}, and what is left of an older GPT lists {listed} partition{}, which the kernel doesn't show: this dump has {} and not the table{array}; if the partitions are what is wanted, repair the table (the backup copy is at the {thing}'s end) and dump again",
        if listed == 1 { "" } else { "s" },
        first.kind,
    ));
}

/// A disk or array whose table `content` found to count for nothing.
struct Took {
    /// Its place in DEVS.
    at: usize,
    /// What DEVS doesn't have of it now: its table and what goes with that,
    /// or, once swapped (`swap`), what it holds itself.
    other: (Option<Table>, Option<u64>, Vec<Content>),
    idle: bool,
    /// Load makes something of what it holds (`Says::makes`).
    made: bool,
}

impl Took {
    /// Swaps what DEVS has of it, its table or what it holds itself, for the
    /// other of the two.
    fn swap(&mut self, devs: &mut [Dev]) {
        if let Some(d) = devs.get_mut(self.at) {
            std::mem::swap(&mut d.table, &mut self.other.0);
            std::mem::swap(&mut d.first_partition_lba, &mut self.other.1);
            std::mem::swap(&mut d.contents, &mut self.other.2);
        }
    }
}

fn kinds_of(found: &[Content]) -> impl Iterator<Item = String> {
    found.iter().map(|c| c.kind.clone())
}

/// What load says of the storage of DEVS as they are, whose contents are of
/// KINDS.
fn ask(sys: &Sys, devs: &[Dev], kinds: &[String]) -> Option<Says> {
    trial::says(sys.quietly(|| report::storage_alone(sys, devs, kinds)))
}

/// Whether load does better by the disks and arrays ON with their older tables
/// (KEPT, what it says then) than with what each holds itself in the table's
/// place (TAKEN).  It does where it refuses nothing more for the tables, and
/// something for the contents; or makes nothing of one, and dump has no words
/// for it (`warn_idle` has of a closed LUKS container and of an md member whose
/// array doesn't run).
fn better_kept(on: &[&Dev], kept: Option<&Says>, taken: Option<&Says>) -> bool {
    let Some(taken) = taken else { return true };
    let Some(kept) = kept else { return false };
    let more = |a: &Says, b: &Says| a.refuses.difference(&b.refuses).next().is_some();
    let lost = |d: &&Dev| {
        let first = d.contents.first().map_or("", |c| c.kind.as_str());
        !matches!(first, "crypto_LUKS" | "linux_raid_member") && !taken.makes(&d.b.name)
    };
    !more(kept, taken) && (more(taken, kept) || on.iter().any(lost))
}

/// What the content C is one part of, where others may be on other disks: a
/// volume group, a pool, a filesystem on several devices or an XFS with its
/// log on another.
fn part_of(c: &Content) -> Option<(&str, String)> {
    let get = |k: &str| {
        let v = c.details.0.iter().find(|(x, _)| x == k)?.1.as_str()?;
        Some(v.to_string())
    };
    let (kind, id) = match c.kind.as_str() {
        "LVM2_member" => ("LVM2_member", get("vg_uuid")),
        "xfs_external_log" => ("xfs", get("filesystem_uuid")),
        k @ ("zfs_member" | "btrfs" | "bcachefs" | "xfs") => (k, c.uuid.clone()),
        _ => return None,
    };
    Some((kind, id?.to_lowercase()))
}

/// The places in DEVS of TOOK: each alone, and then all that are parts of one
/// thing (`part_of`), one of which without the others load refuses either way.
fn sets(devs: &[Dev], took: &[Took]) -> Vec<Vec<usize>> {
    // autoreviewed: original kept
    let mut sets: Vec<Vec<usize>> = took.iter().map(|t| vec![t.at]).collect();
    let mut wholes: Vec<((&str, String), Vec<usize>)> = Vec::new();
    for t in took {
        let first = devs.get(t.at).and_then(|d| d.contents.first());
        let Some(of) = first.and_then(part_of) else {
            continue;
        };
        match wholes.iter_mut().find(|(x, _)| *x == of) {
            Some((_, on)) => on.push(t.at),
            None => wholes.push((of, vec![t.at])),
        }
    }
    sets.extend(
        wholes
            .into_iter()
            .map(|(_, on)| on)
            .filter(|on| on.len() > 1),
    );
    sets
}

/// What load says of the storage of DEVS, whose contents are of KINDS, with
/// those AT their places given the other of what TOOK has of each: their tables.
fn ask_kept(
    sys: &Sys,
    devs: &mut [Dev],
    took: &mut [Took],
    at: &[usize],
    kinds: &[String],
) -> Option<Says> {
    let mut swap = |devs: &mut [Dev]| {
        let of = took.iter_mut().filter(|t| at.contains(&t.at));
        of.for_each(|t| t.swap(devs));
    };
    swap(devs);
    let says = ask(sys, devs, kinds);
    swap(devs);
    says
}

/// Whether the content C is one device of a filesystem on several.
pub(crate) fn on_several(c: &Content) -> bool {
    let several =
        |(k, v): &(String, Value)| k.ends_with("_devices") && v.as_u64().is_some_and(|n| n > 1);
    c.details.0.iter().any(several)
}

/// Gives each of TOOK its table in DEVS again where load does better by that
/// (`better_kept`): what load can't make would have it refuse the whole layout,
/// with no option for a disk that has no table.  One in use keeps what it holds
/// as `hidden`, for the mounts and lines of fstab that name that.
fn put_back(sys: &Sys, devs: &mut [Dev], took: &mut Vec<Took>) {
    let on = took.iter().filter_map(|t| devs.get(t.at));
    let kinds: Vec<String> = on.flat_map(|d| kinds_of(&d.contents)).collect();
    // One at a time, what is in use last: the table of another (a copy with the
    // same UUID) may be all it takes, and with that gone load may say more.
    loop {
        let taken = ask(sys, devs, &kinds);
        let mut each = sets(devs, took);
        each.sort_by_key(|at| took.iter().any(|t| at.contains(&t.at) && !t.idle));
        let back = each.into_iter().find(|at| {
            let kept = ask_kept(sys, devs, took, at, &kinds);
            let on: Vec<&Dev> = at.iter().filter_map(|i| devs.get(*i)).collect();
            better_kept(&on, kept.as_ref(), taken.as_ref())
        });
        let Some(back) = back else {
            for t in took.iter_mut() {
                let name = devs.get(t.at).map_or("", |d| &d.b.name);
                t.made = taken.as_ref().is_some_and(|s| s.makes(name));
            }
            return;
        };
        for t in took.iter_mut().filter(|t| back.contains(&t.at)) {
            t.swap(devs);
            if let Some(d) = devs.get_mut(t.at).filter(|_| !t.idle) {
                d.hidden = t.other.2.first().cloned();
            }
        }
        took.retain(|t| !back.contains(&t.at));
    }
}

/// Gives each of TOOK that has a pool's label its table in DEVS again, on a
/// system whose backup is its own tree: load makes no other disk there, and
/// leaves it out with its pool by either (`Layout::leave_out_disks`), whether
/// that is imported or not.
fn put_back_pools(devs: &mut [Dev], took: &mut Vec<Took>) {
    took.retain_mut(|t| {
        let on = devs.get(t.at).map_or(&[][..], |d| &d.contents);
        let pool = on.iter().any(|c| c.kind == "zfs_member");
        if pool {
            t.swap(devs);
        }
        !pool
    });
}

/// Whether load would make what the disk D of DEVS holds itself, FOUND, if
/// the dump had that and no table; and had it too of the disks and arrays that
/// hold other parts of it (`part_of`) under a table of theirs.
fn would_make(sys: &Sys, devs: &[Dev], d: &Dev, found: &[Content]) -> bool {
    let mut devs = devs.to_vec();
    let took = |at, found: Vec<Content>| Took {
        at,
        other: (None, None, found),
        idle: true,
        made: false,
    };
    let of = found.first().and_then(part_of);
    let part = |x: &Dev| {
        let whole = matches!(x.b.kind, Kind::Disk | Kind::Md) && x.table.is_some();
        let name = Some(x.b.name.as_str());
        let whole = whole && !devs.iter().any(|p| p.b.parent.as_deref() == name);
        let src = sys.open_dev(&x.b.dev_path()).filter(|_| whole)?;
        let on = signatures(&src);
        (of.is_some() && on.first().and_then(part_of) == of).then_some(on)
    };
    let mut takes = Vec::new();
    for (at, x) in devs.iter().enumerate() {
        if x.b.name == d.b.name {
            takes.push(took(at, found.to_vec()));
        } else if let Some(on) = part(x) {
            takes.push(took(at, on));
        }
    }
    takes.iter_mut().for_each(|t| t.swap(&mut devs));
    let kinds: Vec<String> = kinds_of(found).collect();
    let taken = ask(sys, &devs, &kinds);
    let at: Vec<usize> = takes.iter().map(|t| t.at).collect();
    let kept = ask_kept(sys, &mut devs, &mut takes, &at, &kinds);
    let on: Vec<&Dev> = at.iter().filter_map(|i| devs.get(*i)).collect();
    !better_kept(&on, kept.as_ref(), taken.as_ref())
}

/// What to do about FOUND, which the disk D of DEVS holds itself and the dump
/// lacks, if any of it is wanted, where load wouldn't make it with the table
/// gone either.
pub(crate) fn way(sys: &Sys, devs: &[Dev], d: &Dev, found: &[Content]) -> Option<String> {
    if would_make(sys, devs, d, found) {
        return None;
    }
    let one = |c: &Content| would_make(sys, devs, d, std::slice::from_ref(c));
    let (n, thing) = (&d.b.name, thing(d));
    Some(match found {
        [_, _, ..] if found.iter().any(one) => format!(
            "if one of these is wanted, clear the others on the source, and what is left of the table (`wipefs /dev/{n}` lists what is on the {thing}; `wipefs -b -f -o OFFSET /dev/{n}` clears one and keeps a copy of it in root's home)"
        ),
        [c, ..] if c.kind == "zfs_member" => match in_pool(sys, d, found) {
            Err(_) => "if a pool on it is wanted, make zpool work".into(),
            Ok(_) => "if that is wanted, import its pool (`zpool import` lists those that can be)".into(),
        },
        [c, ..] if c.kind == "LVM2_member" => "if that is wanted, have every disk of its volume group here, with the group's volumes active (`vgchange -ay`)".into(),
        [c, ..] if c.kind == "xfs_external_log" => "it is the log of an XFS that isn't here, of which a restore makes nothing: if that is wanted, attach the disk that filesystem is on".into(),
        _ => "bko-holt load can't make that again: if anything on it is wanted, copy it to a filesystem that load makes".into(),
    })
}

/// Gives each disk and md array of DEVS that holds something itself that,
/// and no table (`content`), unless load does better with the table
/// (`put_back`); and marks a FAT's (`is_fat`), an MBR's with nothing but its
/// code (`code_only`), and one that is kept with something `beside` it.  And
/// says what the dump lacks of one that holds something in no use
/// (`warn_idle`): of an md member on a disk with no table too; and of an array
/// that isn't started (`warn_unstarted`).  OWN_TREE: the system's backup is its
/// own tree (load/unbacked.rs `own_tree_id`), where the report says that, once
/// it has what else is beside the tree (load/apart.rs).
pub(crate) fn settle(sys: &Sys, devs: &mut [Dev], own_tree: bool) {
    #[cfg(test)]
    if as_before::on() {
        return;
    }
    let whole = |d: &Dev| matches!(d.b.kind, Kind::Disk | Kind::Md) && !d.b.name.starts_with("zd");
    let shown = |devs: &[Dev], d: &Dev| {
        let of = |p: &Dev| p.b.parent.as_deref() == Some(d.b.name.as_str());
        devs.iter().any(of)
    };
    let mut took = Vec::new();
    // Kept open: what couldn't be read of one is said below (`warn_unread`).
    let mut srcs = Vec::new();
    for at in 0..devs.len() {
        let Some(d) = devs.get(at).filter(|d| whole(d) && d.table.is_some()) else {
            continue;
        };
        if shown(devs, d) {
            continue;
        }
        let Some(src) = sys.open_dev(&d.b.dev_path()) else {
            continue;
        };
        let fat = d.b.kind == Kind::Disk
            && d.b.holders.is_empty()
            && d.table.as_ref().is_some_and(|t| is_fat(&src, t));
        if fat {
            continue;
        }
        if let Some((found, idle)) = content(sys, devs, d, &src) {
            let mut t = Took {
                at,
                other: (None, None, found),
                idle,
                made: false,
            };
            t.swap(devs);
            took.push(t);
        }
        srcs.push((at, src));
    }
    if own_tree {
        put_back_pools(devs, &mut took);
    }
    if !took.is_empty() {
        put_back(sys, devs, &mut took);
    }
    for i in 0..devs.len() {
        let Some(d) = devs.get(i).filter(|d| whole(d)) else {
            continue;
        };
        let name = d.b.name.clone();
        let kids: Vec<&Dev> = devs
            .iter()
            .filter(|p| p.b.parent.as_deref() == Some(name.as_str()))
            .collect();
        let taken = took.iter().find(|t| t.at == i);
        // An md member in no use, on a disk of which the kernel shows no
        // partition (one that has some may have been a member before).
        let idle_member = |found: &[Content]| {
            kids.is_empty() && member(found) && used(sys, devs, d, found).is_empty()
        };
        if d.table.is_none() && taken.is_none() {
            if idle_member(&d.contents) {
                warn_idle(sys, devs, d, 0, &d.contents, false);
            }
            continue;
        }
        let open = srcs.iter().position(|(at, _)| *at == i);
        let open = open.map(|n| srcs.swap_remove(n).1);
        let Some(src) = open.or_else(|| sys.open_dev(&d.b.dev_path())) else {
            continue;
        };
        let own = |t: &Table| is_fat(&src, t);
        let fat = d.b.kind == Kind::Disk
            && kids
                .iter()
                .all(|k| k.b.start_sectors == Some(0) && k.b.holders.is_empty())
            && d.b.holders.is_empty()
            && d.table.as_ref().is_some_and(own);
        let code = d.b.kind == Kind::Disk && kids.is_empty() && code_only(sys, devs, d, &src);
        let whole = !fat && kids.is_empty();
        let beside = if whole && taken.is_none() {
            beside(sys, devs, d, &src)
        } else {
            Vec::new()
        };
        match taken {
            Some(t) if t.idle => warn_idle(sys, devs, d, listed(d, &src), &d.contents, t.made),
            Some(_) => {}
            // Its table stays, and the dump has that alone (or an MBR's disk's
            // member too, which makes no array either).
            // (A pool's: `warn_over_gpt`'s to say.)
            None if kids.is_empty() && beside.is_empty() => {
                let found = signatures(&src);
                if idle_member(&found) && in_pool(sys, d, &found) == Ok(None) {
                    warn_idle(sys, devs, d, 0, &found, false);
                }
            }
            // (`warn_unshown`'s to say.)
            None => {}
        }
        // A FAT is in use by its partition from sector 0 too.
        let idle = |x: &Dev| used(sys, devs, x, &signatures(&src)).is_empty();
        if fat && idle(d) && kids.iter().all(|k| idle(k)) {
            warn_idle(sys, devs, d, listed(d, &src), &signatures(&src), true);
        }
        // (`examine` read no signatures over a GPT.)
        sys.warn_unread(&d.b.dev_path(), &src);
        let Some(d) = devs.get_mut(i) else { continue };
        d.fat_itself = fat;
        d.code_only = code;
        d.beside = beside;
    }
    if !own_tree {
        warn_unstarted(sys, devs, |_| false);
    }
}

/// What `partition_table` of the disk that is a FAT itself (T, from SS-byte
/// sectors) has besides an MBR's header: the mark, and the entry.
pub(crate) fn fat_mark(o: &mut Value, t: &Table, ss: u64) {
    let (Value::Obj(o), Table::Mbr(m)) = (o, t) else {
        return;
    };
    let entries: Vec<Value> = m
        .parts
        .iter()
        .map(|p| parttable::entry_json(p, ss, m.disk_signature))
        .collect();
    o.push(("whole_disk".into(), Value::Bool(true)));
    o.push(("entries".into(), entries.into()));
}

/// Whether D, a disk of a dump, is a FAT itself (`fat_mark`).
pub(crate) fn marked_fat(d: &Value) -> bool {
    d.at(&["partition_table", "whole_disk"])
        .and_then(Value::as_bool)
        == Some(true)
        && d.at(&["content", "type"]).and_then(Value::as_str) == Some("vfat")
}

/// The dump V as load takes it: a disk that is a FAT itself has no table and
/// no partition, its content the bytes that make one of its first sector
/// (`mbr`), and what the dump ties to the partition from sector 0 is tied to
/// the disk.
pub(crate) fn fat_layout(v: &mut Value) {
    let mut renamed: Vec<(String, String)> = Vec::new();
    for d in v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if !marked_fat(d) {
            continue;
        }
        let name = d.get_str("name").unwrap_or_default().to_string();
        for p in d
            .get("partitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(p) = p.get_str("name") {
                renamed.push((p.to_string(), name.clone()));
            }
        }
        let get = |k: &str| {
            d.at(&["partition_table", k])
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mbr = Obj::new()
            .set("disk_signature", get("disk_signature"))
            .set("entries", get("entries"))
            .build();
        if let Some(Value::Obj(c)) = d.get_mut("content") {
            c.push(("mbr".into(), mbr));
        }
        d.put("partition_table", Value::Null);
        d.put("partitions", Vec::<Value>::new());
    }
    if renamed.is_empty() {
        return;
    }
    if let Some(s) = v.get_mut("storage") {
        rename(s, None, &renamed);
    }
}

/// Gives every device of V (a value of the key KEY) its name by RENAMED.
fn rename(v: &mut Value, key: Option<&str>, renamed: &[(String, String)]) {
    match v {
        Value::Obj(o) => {
            for (k, x) in o.iter_mut() {
                let k = k.clone();
                rename(x, Some(&k), renamed);
            }
        }
        Value::Arr(a) => {
            for x in a.iter_mut() {
                rename(x, key, renamed);
            }
            if key == Some("devices") {
                a.dedup();
            }
        }
        Value::Str(s) if matches!(key, Some("device" | "devices" | "resolves_to" | "slaves")) => {
            if let Some((_, to)) = renamed.iter().find(|(from, _)| from == s) {
                *s = to.clone();
            }
        }
        _ => {}
    }
}

/// The first sector of D, a disk of a dump, where its table is an MBR with
/// boot code and no partition and nothing else is there (`code_only`).
pub(crate) fn code_sector(d: &Value) -> Option<Vec<u8>> {
    let code = d.at(&["boot_code", "code_b64"]).and_then(Value::as_str)?;
    let table = d.get("partition_table")?;
    let bare = |k: &str| d.get(k).and_then(Value::as_array).is_none_or(Vec::is_empty);
    if !matches!(table.get_str("type"), Some("dos" | "mbr"))
        || !bare("partitions")
        || !bare("label_partitions")
        || !d.get("content").is_none_or(Value::is_null)
    {
        return None;
    }
    let mut s = crate::bytes::unbase64(code).filter(|c| c.len() == 440)?;
    s.extend(signature(table)?);
    s.resize(510, 0);
    s.extend([0x55, 0xaa]);
    Some(s)
}

/// The disk signature of T, as an MBR has it.
fn signature(t: &Value) -> Option<[u8; 4]> {
    let s = t.get_str("disk_signature")?;
    Some(u32::from_str_radix(s, 16).ok()?.to_le_bytes())
}

/// Bytes 440 to 509 of the first sector of the FAT C on a whole disk
/// (`fat_layout`) of SRC bytes in sectors of SS: the disk signature and the
/// entries, as the source's, on a target of any size.  The FAT keeps the
/// source's size there (load/commands.rs, `fat_disk_kib`), and so does an
/// entry for all of it, as on the source, and as mkfs.fat 4.2's own entry
/// follows the FAT's size, not the disk's.
pub(crate) fn fat_mbr(c: &Value, src: u64, ss: u64) -> Option<Vec<u8>> {
    let mbr = c.get("mbr")?;
    let src = src.checked_div(ss)?;
    let entries = mbr.get("entries").and_then(Value::as_array)?;
    let mut out = signature(mbr)?.to_vec();
    out.extend([0, 0]);
    out.extend(crate::load::writetable::pmbr_area(entries, src, src).bytes);
    Some(out)
}

/// Dumps as a bko-holt older than `settle` made them: load still refuses
/// those.
#[cfg(test)]
pub(crate) mod as_before {
    use crate::json::Value;
    use std::cell::Cell;

    thread_local!(static ON: Cell<bool> = const { Cell::new(false) });

    pub(crate) fn on() -> bool {
        ON.get()
    }

    /// F's dump, made as before.
    pub(crate) fn dumps(f: impl FnOnce() -> Value) -> Value {
        ON.set(true);
        let v = f();
        ON.set(false);
        unmarked(v)
    }

    /// The dump V without the features an older one doesn't name.
    pub(crate) fn unmarked(mut v: Value) -> Value {
        if let Some(Value::Obj(tool)) = v.at_mut(&["tool"]) {
            tool.retain(|(k, _)| k != "features");
        }
        v
    }
}
