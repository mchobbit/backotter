//! A filesystem that another mount hid where fstab, or whoever mounted it, had
//! it, while it was mounted at a second place too, where it could be read: a
//! disk with fstab's line for /srv/data, another mounted over /srv, and the
//! first once more at /mnt/old.  The backup has its files under /mnt/old, and
//! under /srv/data what the other has there.
//!
//! The mount stage goes by fstab, and mounts one filesystem once
//! (load/unlisted.rs): the first disk at /srv/data again, where it would get
//! the other's files, and its own would be left out (seen on a real guest,
//! 2026-12-24).  So the restore mounts such a filesystem where it was read,
//! and at its hidden place what was seen there: every file goes back onto the
//! filesystem that it came from (the user, 2026-12-24).  The restored fstab
//! is the source's all the same.
//!
//! `settle` sees to that before the plan is made, in a copy of the layout, so
//! that all of load goes by it: the hidden mount isn't in `storage.mounts`,
//! `storage.backup_sources` has what was seen at its place, or nothing, and
//! fstab's line for that place isn't mounted (`skips`), nor one that names
//! another filesystem where this one was read.  Only where the backup has all
//! of its files (`covered_by`'s `seen`: `all`).  A dump made before that was
//! recorded has two mounts at one place in their order; one below a covered
//! directory, or under a memory filesystem, is told by the order and by the
//! sizes (`guess`).  Of one that this would take for hidden, but that wasn't, as
//! `mount --move` had brought it there, a new dump says so.
//!
//! Where the boot stage needs what fstab has at the hidden place (`stays`:
//! /boot, an ESP, /usr), that is mounted there all the same, and where it was
//! read as well: what is put back at the one is at the other.  What was seen
//! where it was hidden, another's files, is left out of the restore, and of a
//! disk that hid it load/covered.rs has a WARNING.
//!
//! Not settled, and planned as before, with load/covered.rs's notes: a
//! filesystem that was read only where the boot stage needs another disk of
//! fstab's, or that --reformat makes another type, a ZFS dataset (it has a
//! mountpoint of its own), and a system that doesn't have fstab's tree, or
//! mounts nothing else (`unlisted::follows_mounts`).

use super::commands::{Builder, Cmd, safe_target_subpath};
use super::landing::Landing;
use super::layout::{Layout, find_device};
use super::shared::{self, glob_literal, glob_path, under_dir};
use super::unlisted::{BtrfsWay, Unlisted};
use crate::covered::{self, Cover, Hidden, Place, trim};
use crate::json::{Obj, Value};
use crate::transactional::HC_STATE;
use std::collections::BTreeSet;

/// On a line of `storage.fstab`, in load's own copy: the restore doesn't mount
/// it.
const SKIPPED: &str = "skipped";

/// The places that the boot stage's tools read and write in the restored
/// system: a directory and all below it, or (false) itself alone.  Not
/// /usr/local, nor /var, where they only need somewhere to write
/// (`for_the_boot`).
const BOOT: [(&str, bool); 9] = [
    ("/", false),
    ("/boot", true),
    ("/efi", true),
    ("/etc", true),
    ("/usr", true),
    ("/nix", false),
    ("/nix/store", false),
    ("/gnu", false),
    ("/gnu/store", false),
];

/// Where a system has its ESP, with a line in fstab for it or without one
/// (systemd's gpt-auto).
const ESPS: [&str; 3] = ["/boot/efi", "/efi", "/boot"];

/// Whether the restore doesn't mount L, a line of fstab in a settled layout.
pub(crate) fn skips(l: &Value) -> bool {
    l.get(SKIPPED).is_some()
}

/// Whether the boot stage needs at AT what the fstab of dump V has there: at one
/// of `BOOT`'s places, on an ESP, or where a system with transactional-update
/// notes which of its snapshots booted.
pub(crate) fn for_the_boot(v: &Value, at: &str) -> bool {
    let is_there = |(dir, below): &(&str, bool)| at == *dir || *below && under_dir(at, dir);
    let is_esp = |l: &Value| {
        let device = l.get_str("resolves_to").and_then(|d| find_device(v, d));
        l.get_str("file").map(trim) == Some(at) && device.is_some_and(super::unbacked::is_esp)
    };
    BOOT.iter().any(is_there) && !under_dir(at, "/usr/local")
        || v.arr_at(&["storage", "fstab"]).iter().any(is_esp)
        || under_dir(HC_STATE, at) && super::transactional::of(v).is_some()
}

/// The mount point of E, an entry of `storage.mounts`.
fn target(e: &Value) -> &str {
    trim(e.get_str("target").unwrap_or_default())
}

/// Whether E, an entry of `storage.mounts`, shows its whole filesystem (of a
/// btrfs, the whole subvolume).
fn is_whole(e: &Value) -> bool {
    covered::directory(e).is_empty()
}

/// A mount of the dump that another hid, whose filesystem comes back at
/// another place.
#[derive(Debug)]
pub(crate) struct Moved {
    /// Its place in the dump's `storage.mounts`, and its entry there, which a
    /// settled layout doesn't have, but where it stays.
    pub mount: usize,
    entry: Value,
    /// The restore mounts it there too (`stays`).
    stays: bool,
    /// What hid it; None: an older dump doesn't tell.
    pub by: Option<Cover>,
    /// It is told by the order or the sizes of an older dump's mounts.
    pub guessed: bool,
    /// Where it was read; empty: through other mounts of its btrfs.
    read: Vec<String>,
    /// Where one of those shows it (a btrfs's top level: nowhere).
    via: Option<String>,
    there: There,
}

/// What the backup has at the place where such a one was hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum There {
    /// Files of a mount that the dump lists, there or above.
    Mounts,
    /// Files that are no filesystem's to have back: a memory filesystem's, or a
    /// second copy (a bind of a directory).
    Foreign,
    /// Nothing: the dump names no source there.  (Whoever backed up `/` as it
    /// was has such files all the same, as of any memory filesystem.)
    Nothing,
}

/// The directory of such a place, which the mount stage makes.
#[derive(Debug)]
pub(crate) struct MovedDir {
    /// The mount that it is on.
    pub on: String,
    /// Its path in the restored system.
    pub at: String,
    /// The restore writes nothing there.
    pub bare: bool,
}

/// A mount that another hid, though its filesystem was seen elsewhere.
struct Found {
    /// Its place in `storage.mounts`.
    mount: usize,
    by: Option<Cover>,
    guessed: bool,
}

/// LAYOUT with each filesystem that was hidden, but read at another place, to
/// be mounted there (the module doc), and those; None: it has none.  HIDDEN,
/// the layout's hidden mounts, become the new one's.  (One that stays is still
/// among them.)
pub(crate) fn settle(layout: &Layout, hidden: &mut Hidden) -> Option<(Layout, Vec<Moved>)> {
    let v = &layout.v;
    if !settles(v) {
        return None;
    }
    let found = seen_elsewhere(v, hidden);
    if found.is_empty() {
        return None;
    }
    let entries = v.arr_at(&["storage", "mounts"]);
    let mut v = v.clone();
    hidden.record(&mut v);
    let bare = without(&v, |i| found.iter().any(|f| f.mount == i));
    let seen = hidden.again(&bare);
    let mut moved = Vec::new();
    let mut gone = Vec::new();
    for f in found {
        let e = &entries[f.mount];
        // (A union shows the files of one that was read nowhere else.)
        let shown = f.by.as_ref().is_some_and(|c| c.is_union_with(target(e)));
        let from = comes_from(&layout.v, &bare, &seen, e, f.guessed);
        let from = from.filter(|(read, via)| !shown || !read.is_empty() || via.is_some());
        // DECISION(hidden-disk-restored-where-read): a disk hidden at its place in fstab gets its
        // files back from where else they were read. Alternative: go by fstab alone, and leave them
        // out. User, 2026-12-24.
        if let Some((read, via)) = from {
            let stays = stays(&layout.v, e);
            if !stays {
                gone.push(f.mount);
            }
            moved.push(Moved {
                mount: f.mount,
                entry: e.clone(),
                stays,
                by: f.by,
                guessed: f.guessed,
                read,
                via,
                there: There::Nothing,
            });
        }
    }
    if moved.is_empty() {
        return None;
    }
    let mut to = without(&v, |i| gone.contains(&i));
    for m in &mut moved {
        m.there = put_right(&mut to, &bare, &seen, m);
        put_on_top(&mut to, m);
    }
    skip_lines(&mut to, &moved);
    *hidden = hidden.again(&to);
    let disks = layout.disks.clone();
    Some((Layout { v: to, disks }, moved))
}

/// Whether the restore of dump V goes by what was read where.
fn settles(v: &Value) -> bool {
    crate::other::Family::of_layout(v).is_none()
        && super::unlisted::follows_mounts(v)
        && v.at(&["storage", "backup_sources"]).is_some()
}

/// Whether the restore would mount the filesystem of E, a hidden mount of dump
/// V, at any other place that it were read at, and at its own what hides it.
pub(crate) fn puts_back(v: &Value, e: &Value) -> bool {
    settles(v) && is_made_again(v, e) && !stays(v, e)
}

/// Whether what E, a hidden mount of dump V, has on it can come back at another
/// place than fstab's: a whole filesystem that load makes again as it was.
fn is_made_again(v: &Value, e: &Value) -> bool {
    let device = e.get_str("device").and_then(|d| find_device(v, d));
    device.is_some_and(|d| {
        let ty = d.str_at(&["content", "type"]).unwrap_or_default();
        is_whole(e)
            && super::unbacked::FILLED.contains(&ty)
            && d.at(&["content", "reformatted_from"]).is_none()
            && d.get("esp_image").is_none()
    })
}

/// Whether the restore mounts the filesystem of E, a hidden mount of dump V, at
/// its own place all the same, as the boot stage needs it there: what fstab has
/// at one of its places, or the system's ESP.
fn stays(v: &Value, e: &Value) -> bool {
    let at = target(e);
    let lines = v.arr_at(&["storage", "fstab"]).iter();
    let mut lines = lines.filter(|l| l.get_str("file").map(trim) == Some(at));
    match covered::place(v, e, at) {
        Place::Its => for_the_boot(v, at),
        Place::Free => ESPS.contains(&at) && covered::is_esp(v, e),
        Place::Anothers => {
            let is_its = |l: &Value| {
                let on = falls_back_on(v, l);
                on.is_some_and(|x| covered::identity(x) == covered::identity(e))
            };
            let is_unknown = |l: &Value| l.get_str("resolves_to").is_none();
            for_the_boot(v, at) && lines.clone().all(is_unknown) && lines.any(is_its)
        }
    }
}

/// What L, a line of dump V's fstab that names no device the dump knows, mounts:
/// the last that was mounted there (`Builder::mounted_device_at`).
fn falls_back_on<'v>(v: &'v Value, l: &Value) -> Option<&'v Value> {
    let at = l.get_str("file").map(trim)?;
    let entries = v.arr_at(&["storage", "mounts"]).iter();
    let is_disks = |x: &&Value| x.get_str("device").is_some() && x.get("alias_of").is_none();
    let mut there = entries.filter(|x| target(x) == at && is_whole(x) && is_disks(x));
    there.rfind(|x| may_name(v, l, x))
}

/// Whether L, a line of dump V's fstab, can mount the filesystem of E: one that
/// names no device the dump knows mounts what was there
/// (`Builder::mounted_device_at`).
fn may_name(v: &Value, l: &Value, e: &Value) -> bool {
    let ty = l.get_str("type").unwrap_or_default();
    let fits = ty == "auto" || ty.split(',').any(|t| e.get_str("fstype") == Some(t));
    covered::names(v, l, e) || l.get_str("resolves_to").is_none() && fits
}

/// Dump V without the entries of `storage.mounts` at the places GONE.
fn without(v: &Value, gone: impl Fn(usize) -> bool) -> Value {
    let mut out = v.clone();
    if let Some(Value::Arr(all)) = out.at_mut(&["storage", "mounts"]) {
        let mut i = 0..;
        all.retain(|_| !i.next().is_some_and(&gone));
    }
    out
}

/// Those of the HIDDEN mounts of dump V whose filesystems a backup has all of
/// by another mount: not by the one that hid it (the same filesystem mounted
/// there again, or a view of what the place had).
fn seen_elsewhere(v: &Value, hidden: &Hidden) -> Vec<Found> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let is_there = |e: &Value, c: &Cover| {
        let at = e.get_str("target").unwrap_or_default();
        let there = hidden.seen_at(entries, at);
        there.is_some_and(|x| is_whole(x) && covered::identity(x) == covered::identity(e))
            || c.is_view_of(at)
    };
    let mut out = Vec::new();
    for (i, c) in &hidden.found {
        // (Of one that its place shows as well an older dump tells more than a
        // new one records.)
        if !c.seen.lost() && !is_there(&entries[*i], c) {
            out.push(Found {
                mount: *i,
                by: Some(c.clone()),
                guessed: hidden.guessed,
            });
        }
    }
    out.extend(guess(v, hidden));
    out
}

/// The places in the `storage.mounts` of dump V of those that it records as
/// hidden, or that load takes for that where it records none.
pub(crate) fn taken_for_hidden(v: &Value) -> Vec<usize> {
    let hidden = Hidden::of(v);
    let mut all: Vec<usize> = hidden.found.iter().map(|(i, _)| *i).collect();
    if settles(v) {
        all.extend(guess(v, &hidden).into_iter().map(|f| f.mount));
    }
    all
}

/// The mounts of V that were hidden (HIDDEN has the others) though it doesn't
/// say so, being made before it was recorded of one whose filesystem was read
/// at another place too: those `in_doubt`, of a filesystem with another mount
/// that isn't.  (A new one records of those that they weren't, `covered::warn`.)
/// Never `/`, which every backup is read from.
fn guess(v: &Value, hidden: &Hidden) -> Vec<Found> {
    let entries = v.arr_at(&["storage", "mounts"]);
    let sources = v.arr_at(&["storage", "backup_sources"]);
    let mut out = Vec::new();
    if !covered::is_older(v) {
        return out;
    }
    let is_one = |i: usize, e: &Value| {
        is_whole(e)
            && e.get_str("device").is_some()
            && e.get("alias_of").is_none()
            && !hidden.found.iter().any(|(k, _)| *k == i)
    };
    for (i, e) in entries.iter().enumerate() {
        let is_read = |s: &Value| {
            s.get_str("from") == e.get_str("target") && s.get_str("device") == e.get_str("device")
        };
        if target(e) == "/" || !is_one(i, e) || !sources.iter().any(is_read) || !in_doubt(v, i) {
            continue;
        }
        let its = |(k, x): &(usize, &Value)| {
            is_one(*k, x)
                && target(x) != target(e)
                && covered::identity(x) == covered::identity(e)
                && !in_doubt(v, *k)
        };
        let Some((_, other)) = entries.iter().enumerate().find(its) else {
            continue;
        };
        let by = over(entries, i);
        // (Moved there since: it was seen.)
        if by.is_some_and(|x| looks_more_like(e, other, x)) {
            continue;
        }
        out.push(Found {
            mount: i,
            by: by.map(Cover::by),
            guessed: true,
        });
    }
    out
}

/// Whether the mount at place I of the `storage.mounts` of V, a dump that
/// records no hidden ones, may have been hidden.  What is mounted later over a
/// directory above it hides it, but where one of the two was moved.  And what a
/// dump has of the size of a hidden one is of what was seen in its place, which
/// `storage.mounts` may not have.
pub(super) fn in_doubt(v: &Value, i: usize) -> bool {
    let entries = v.arr_at(&["storage", "mounts"]);
    over(entries, i).is_some() || fits(v, &entries[i]) == Some(false)
}

/// What was mounted later than the mount at place I of ENTRIES
/// (`storage.mounts`) over a directory above it: the first that a look-up
/// meets, on top there.
pub(super) fn over(entries: &[Value], i: usize) -> Option<&Value> {
    let at = target(&entries[i]);
    let above = |x: &&Value| target(x) != "/" && target(x) != at && under_dir(at, target(x));
    let over = entries.iter().skip(i + 1).filter(above);
    over.rev().min_by_key(|x| target(x).len())
}

/// The size of what was seen at the place of E, an entry of `storage.mounts`,
/// and the space used there.
fn size(e: &Value) -> Option<(u64, u64)> {
    Some((e.get_u64("size_bytes")?, e.get_u64("used_bytes")?))
}

/// Whether what was seen at E's place has the size of ITS rather than of
/// OTHER (entries of `storage.mounts`), and the space used on it.
fn looks_more_like(e: &Value, its: &Value, other: &Value) -> bool {
    let Some((bytes, used)) = size(e) else {
        return false;
    };
    let far = |x: &Value| size(x).map(|(b, u)| (b != bytes, u.abs_diff(used)));
    match (far(its), far(other)) {
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

/// Whether what was seen at E's place, an entry of dump V's `storage.mounts`,
/// can be the filesystem on its device, by the size: that takes up most of it (a
/// btrfs that keeps copies, a part).  None: the dump doesn't say, or has no
/// device for it (a share, a ZFS dataset).
fn fits(v: &Value, e: &Value) -> Option<bool> {
    let devices = covered::devices(v, e);
    if devices.is_empty() {
        return None;
    }
    let rooms = devices
        .into_iter()
        .map(|d| find_device(v, d)?.get_u64("size_bytes"));
    let room: u64 = rooms.sum::<Option<u64>>()?;
    let part = if e.get_str("fstype") == Some("btrfs") {
        8
    } else {
        2
    };
    let (bytes, _) = size(e)?;
    Some(bytes <= room && bytes > room / part)
}

/// Whether the restore mounts another filesystem than that of E at AT, where
/// that was read, by dump V's fstab: not a share, nor a memory filesystem.
fn mounts_another(v: &Value, at: &str, e: &Value) -> bool {
    let mut lines = v.arr_at(&["storage", "fstab"]).iter();
    lines.any(|l| {
        l.get_str("file").map(trim) == Some(at)
            && match l.get_str("resolves_to") {
                Some(_) => !covered::names(v, l, e),
                None => falls_back_on(v, l)
                    .is_some_and(|x| covered::identity(x) != covered::identity(e)),
            }
    })
}

/// Where the files of the filesystem of E, a hidden mount of dump V, come back:
/// the places where it was read, or how it shows through other mounts of its
/// btrfs.  BARE: the dump without the hidden mounts; SEEN: what was seen where;
/// GUESSED: the dump doesn't tell all of that.  None: the restore can't mount it
/// there, or not without harm.
fn comes_from(
    v: &Value,
    bare: &Value,
    seen: &Hidden,
    e: &Value,
    guessed: bool,
) -> Option<(Vec<String>, Option<String>)> {
    if !is_made_again(bare, e) {
        return None;
    }
    let entries = bare.arr_at(&["storage", "mounts"]);
    let sources = bare.arr_at(&["storage", "backup_sources"]).iter();
    let at = |s: &'_ Value| -> Option<(String, &Value)> {
        let x = seen.seen_at(entries, s.get_str("from")?)?;
        let i = entries.iter().position(|y| std::ptr::eq(x, y))?;
        let is_it = is_whole(x) && !(guessed && in_doubt(bare, i));
        is_it.then_some((trim(s.get_str("path")?).to_string(), x))
    };
    let all: Vec<(String, &Value)> = sources.filter_map(at).collect();
    let its = |x: &Value| covered::identity(x) == covered::identity(e);
    let read = all.iter().filter(|(_, x)| its(x)).map(|(p, _)| p.clone());
    let mut read: Vec<String> = read.collect();
    if !read.is_empty() {
        let left_out = bare.arr_at(&["storage", "zfs", "left_out_paths"]);
        let left_out = |p: &str| left_out.iter().any(|x| x.as_str().map(trim) == Some(p));
        read.retain(|p| {
            let is_taken = for_the_boot(v, p) && mounts_another(v, p, e);
            safe_target_subpath(p) && !left_out(p) && !is_taken
        });
        return (!read.is_empty()).then_some((read, None));
    }
    let sv = covered::subvol(e)?;
    if sv.is_empty() {
        // (Its subvolumes were read, each at its place.)
        return Some((read, None));
    }
    let of_it = |x: &Value| {
        x.get_str("fstype") == Some("btrfs") && covered::filesystem(x) == covered::filesystem(e)
    };
    let mounts = all.iter().filter(|(_, x)| of_it(x)).map(|(p, x)| {
        let (target, subvol) = (p.clone(), covered::subvol(x).unwrap_or_default());
        shared::Mount { target, subvol }
    });
    let mounts: Vec<shared::Mount> = mounts.collect();
    let via = shared::backup_path(&mounts, &shared::backup_mount_points(bare), &sv)?;
    Some((read, Some(via)))
}

/// Puts into the backup sources of TO, a copy of the dump, what was seen at the
/// place where M was hidden, instead of M's filesystem, and says what the backup
/// has there.  BARE and SEEN are `comes_from`'s.
fn put_right(to: &mut Value, bare: &Value, seen: &Hidden, m: &Moved) -> There {
    let entries = bare.arr_at(&["storage", "mounts"]);
    let (e, at) = (&m.entry, target(&m.entry));
    let there = seen.seen_at(entries, e.get_str("target").unwrap_or_default());
    let there = there.filter(|x| x.get("alias_of").is_none());
    let Some(Value::Arr(sources)) = to.at_mut(&["storage", "backup_sources"]) else {
        return There::Nothing;
    };
    let its = |s: &Value| {
        s.get_str("path").map(trim) == Some(at)
            && s.get_str("device") == e.get_str("device")
            && covered::source_subvol(bare, s) == covered::subvol(e)
    };
    let Some(k) = sources.iter().position(its) else {
        return There::Mounts;
    };
    if let Some(x) = there {
        sources[k] = source(at, x);
        return There::Mounts;
    }
    // (load's own copy of the dump has it back: `covered::put_back`.)
    let is_claim = sources.remove(k).get(covered::INSTEAD).is_some();
    // (What a listed mount above it has there is a part of that.)
    let listed = |c: &Cover| {
        let is_it = |x: &Value| {
            x.get_str("target") == Some(&c.target) && x.get_str("source") == Some(&c.source)
        };
        trim(&c.target) != at && entries.iter().any(is_it)
    };
    match m.by.as_ref() {
        Some(c) if listed(c) => There::Mounts,
        _ if is_claim => There::Nothing,
        _ => There::Foreign,
    }
}

/// Makes the mount by which M was read the last of those at its place in TO,
/// load's copy of the dump: load takes that for the one on top, but
/// `mount --move` puts one over what was mounted later.  Nor does that claim the
/// place any more (`covered::put_back`).
fn put_on_top(to: &mut Value, m: &Moved) {
    for at in &m.read {
        if let Some(Value::Arr(all)) = to.at_mut(&["storage", "mounts"]) {
            let is_seen = |x: &Value| {
                x.get("covered_by").is_none_or(Value::is_null)
                    && covered::identity(x) == covered::identity(&m.entry)
            };
            let one = all.iter().rposition(|x| target(x) == at && is_seen(x));
            let last = all.iter().rposition(|x| target(x) == at);
            if let (Some(one), Some(last)) = (one, last) {
                all[one..=last].rotate_left(1);
            }
        }
        if let Some(Value::Arr(sources)) = to.at_mut(&["storage", "backup_sources"]) {
            let its = |s: &&mut Value| s.get_str("path").map(trim) == Some(at);
            for s in sources.iter_mut().filter(its) {
                if let Some(own) = s.get(covered::INSTEAD).filter(|x| !x.is_null()) {
                    *s = own.clone();
                }
            }
        }
    }
}

/// The backup source that E, an entry of `storage.mounts`, is at AT.
fn source(at: &str, e: &Value) -> Value {
    Obj::new()
        .set("path", at)
        .set("from", e.get_str("target"))
        .set("device", e.get_str("device"))
        .set("fstype", e.get_str("fstype"))
        .set("source", e.get_str("source"))
        .set(
            "subvol",
            covered::subvol(e).map(|sv| covered::as_kernel(&sv)),
        )
        .build()
}

/// Marks the lines of fstab in TO, a copy of the dump, that the restore isn't
/// to mount: those of MOVED's filesystems where they were hidden, but for one
/// that stays there, and any others where they were read.
fn skip_lines(to: &mut Value, moved: &[Moved]) {
    let is_skipped = |l: &Value| {
        let at = |p: &str| l.get_str("file").map(trim) == Some(p);
        let is_one = |m: &Moved| {
            if covered::names(to, l, &m.entry) {
                at(target(&m.entry)) && !m.stays
            } else {
                m.read.iter().any(|p| at(p)) && !may_name(to, l, &m.entry)
            }
        };
        l.get_str("type") != Some("swap") && moved.iter().any(is_one)
    };
    let lines = to.arr_at(&["storage", "fstab"]).iter().map(is_skipped);
    let lines: Vec<bool> = lines.collect();
    if let Some(Value::Arr(fstab)) = to.at_mut(&["storage", "fstab"]) {
        for (l, _) in fstab.iter_mut().zip(lines).filter(|(_, skip)| *skip) {
            l.put(SKIPPED, true);
        }
    }
}

impl Builder<'_> {
    /// Whether the filesystem on DEVICE (of a btrfs, its subvolume SUBVOL)
    /// comes back where it was read while fstab has a line for it where it was
    /// hidden: `moved_notes` says so.
    pub(crate) fn is_moved(&self, device: &str, subvol: Option<&str>) -> bool {
        self.moved.iter().any(|m| {
            m.entry.get_str("device") == Some(device)
                && covered::subvol(&m.entry).as_deref() == subvol
                && (m.stays || self.moved_line(m).is_some())
        })
    }

    /// Whether the restore mounts one of `moved` at AT all the same: the backup
    /// has other files there.
    pub(crate) fn stays_at(&self, at: &str) -> bool {
        let mut all = self.moved.iter().filter(|m| m.stays);
        all.any(|m| target(&m.entry) == at)
    }

    /// Whether what the backup has at AT, where the plan mounts nothing, is left
    /// out of the restore with what else it has where one of `moved` stays.
    pub(crate) fn is_left_out_below(&self, at: &str) -> bool {
        let sources = self.layout.arr(&["storage", "backup_sources"]).iter();
        let sources = sources.filter_map(|s| s.get_str("path").map(trim));
        let stays = self.moved.iter().filter(|m| m.stays);
        // (What was mounted between the two goes back onto that.)
        let all = sources.chain(stays.map(|m| target(&m.entry)));
        let above = all.filter(|p| *p != at && under_dir(at, p));
        above
            .max_by_key(|p| p.len())
            .is_some_and(|p| self.stays_at(p))
    }

    /// Why the backup may not have all of the files of M, a mount of the btrfs on
    /// DEVS, at its mount point, or something else's with them; None: it has.
    /// By the dump as it is, not by load's copy, which hidden mounts aren't in.
    pub(crate) fn not_held(&self, devs: &[String], m: &shared::Mount) -> Option<String> {
        let (v, at) = (&self.dumped.v, trim(&m.target));
        if super::ostree::of(v).is_some() {
            return Some(
                "on an ostree system load doesn't share a mounted snapshot's files".into(),
            );
        }
        let device = |e: &Value| {
            e.get_str("device")
                .is_some_and(|d| devs.iter().any(|x| x == d))
        };
        let mut sources = v.arr_at(&["storage", "backup_sources"]).iter();
        let is_there = |e: &&Value| e.get_str("path").map(trim) == Some(at);
        let read = sources.find(is_there).filter(|e| {
            device(e) && e.get_str("subvol").map(covered::bare).as_deref() == Some(&m.subvol)
        });
        let Some(from) = read.and_then(|e| e.get_str("from")).map(trim) else {
            return Some("the dump doesn't say that the backup read it there".into());
        };
        let entries = v.arr_at(&["storage", "mounts"]);
        let mut its = entries.iter().enumerate().filter(|(_, e)| {
            // (What an automount shows is mounted over it.)
            target(e) == from && e.get_str("fstype") != Some("autofs")
        });
        let is_it = |e: &Value| {
            device(e) && is_whole(e) && covered::subvol(e).as_deref() == Some(&m.subvol)
        };
        let known = match (its.next(), its.next()) {
            (Some((i, e)), None) if is_it(e) => Some((i, e)),
            _ => None,
        };
        let Some((i, e)) = known else {
            return Some("the dump doesn't show it alone mounted there".into());
        };
        let device = e.get_str("device").unwrap_or_default();
        let is_hidden = self.is_hidden_at(from, device)
            || self.is_moved(device, Some(&m.subvol))
            || self.stays_at(at)
            || covered::is_older(v) && in_doubt(v, i);
        is_hidden.then(|| "another mount hid it when backed up, or may have".into())
    }

    /// Whether the restore mounts another filesystem at AT, though the backup has
    /// the files of one of `moved` there, that of ITS (`Unlisted::identity`).
    pub(crate) fn has_another(&self, (device, subvol): &(String, String), at: &str) -> bool {
        let is_it = |m: &&Moved| {
            m.entry.get_str("device") == Some(device)
                && covered::subvol(&m.entry).unwrap_or_default() == *subvol
        };
        let mut its = self.moved.iter().filter(is_it).peekable();
        its.peek().is_some() && its.all(|m| !m.read.iter().any(|p| p == at))
    }

    /// Whether U, a btrfs subvolume, is one of `moved`, and the backup has others'
    /// files where ON, a mount of the btrfs, would show it as well: ON was hidden,
    /// or may have been, or another subvolume was mounted there.
    pub(crate) fn isnt_read_by(&self, on: &shared::Mount, u: &Unlisted) -> bool {
        let is = |e: &Value, subvol: Option<&str>| {
            e.get_str("device") == Some(&u.device) && covered::subvol(e).as_deref() == subvol
        };
        let v = &self.layout.v;
        let entries = v.arr_at(&["storage", "mounts"]);
        let is_unsure = |(i, e): (usize, &Value)| {
            target(e) == trim(&on.target) && is(e, Some(&on.subvol)) && in_doubt(v, i)
        };
        let seen = self.hidden.seen_at(entries, &on.target);
        let by = self.hidden_by(&on.target, &u.device, Some(&on.subvol));
        let is_others = by.is_some() || seen.is_some_and(|e| !is(e, Some(&on.subvol)));
        let is_unsure = !is_others && entries.iter().enumerate().any(is_unsure);
        let mut its = self
            .moved
            .iter()
            .filter(|m| is(&m.entry, u.subvol.as_deref()));
        its.any(|m| is_others || m.guessed && is_unsure)
    }

    /// Whether U was hidden where it was mounted, or, by an older dump, may have
    /// been.
    pub(crate) fn may_be_hidden(&self, u: &Unlisted) -> bool {
        let v = &self.dumped.v;
        let is_it = |e: &Value| {
            target(e) == trim(&u.from)
                && e.get_str("device") == Some(&u.device)
                && covered::subvol(e) == u.subvol
        };
        let last = v.arr_at(&["storage", "mounts"]).iter().rposition(is_it);
        let by = self.hidden_by(&u.from, &u.device, u.subvol.as_deref());
        by.is_some() || covered::is_older(v) && last.is_some_and(|i| in_doubt(v, i))
    }

    /// The mount points at and below which the backup doesn't have U, if that is a
    /// btrfs subvolume that is one of `moved`, though another mount of the btrfs
    /// shows it there: those of anything else that was mounted.
    pub(crate) fn not_read_at(&self, u: &Unlisted) -> Vec<String> {
        let is_it =
            |e: &Value| e.get_str("device") == Some(&u.device) && covered::subvol(e) == u.subvol;
        let moved = self.moved.iter().map(|m| &m.entry);
        if !moved.clone().any(is_it) {
            return Vec::new();
        }
        let others = self.layout.arr(&["storage", "mounts"]).iter();
        let all = others.filter(|e| !is_it(e)).chain(moved);
        all.map(|e| target(e).to_string()).collect()
    }

    /// Whether AT, where the backup has a btrfs subvolume through another mount
    /// of the filesystem, is what gives the subvolume its own files back: where
    /// it stays the backup has others, and its own mounts, if it was read by any,
    /// load/unlisted.rs has left out for AT.
    pub(crate) fn has_its_own(&self, at: &str) -> bool {
        let is_left = |p: &String| {
            let way = self.unlisted_btrfs_ways.iter().find(|(x, _)| x == p);
            matches!(way, Some((_, BtrfsWay::Twice(x))) if x == at)
        };
        let mut all = self.moved.iter().filter(|m| m.stays);
        all.any(|m| match &m.via {
            Some(via) => via == at,
            None => !m.read.is_empty() && m.read.iter().all(is_left),
        })
    }

    /// Adds an ESP to MS, the mount stage's mounts, where it stays though no
    /// line of fstab has it there.
    pub(crate) fn mount_hidden_esps(&self, ms: &mut Vec<(String, Cmd)>) {
        for m in self.moved.iter().filter(|m| m.stays) {
            let at = target(&m.entry);
            let its = |(_, c): &&(String, Cmd)| self.mounts_it(c, &m.entry);
            if ms.iter().any(|(p, _)| trim(p) == at) {
                continue;
            }
            if let Some((_, c)) = ms.iter().find(its) {
                let mut c = c.clone();
                if let Some(dir) = c.argv.last_mut() {
                    *dir = format!("{}{at}", self.opts.target);
                }
                ms.push((at.to_string(), c));
            }
        }
    }

    /// fstab's line for the place where M was hidden, which the restore doesn't
    /// mount, if it names M's filesystem.
    fn moved_line(&self, m: &Moved) -> Option<&Value> {
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        lines.find(|l| {
            skips(l)
                && l.get_str("file").map(trim) == Some(target(&m.entry))
                && covered::names(&self.layout.v, l, &m.entry)
        })
    }

    /// Whether what the backup has where M was hidden is left out of the restore:
    /// it is no filesystem's to have back, or a share's, which the restored
    /// system's own mount would hide.  Not where one of MS, the mount stage's
    /// mounts, is there or below.
    fn leaves_out(&self, m: &Moved, ms: &[(String, Cmd)]) -> bool {
        let entries = self.layout.arr(&["storage", "mounts"]);
        let from = m.entry.get_str("target").unwrap_or_default();
        let seen = self.hidden.seen_at(entries, from);
        let share = seen.is_some_and(|x| x.get_str("device").is_none());
        (m.there == There::Foreign || share && self.moved_line(m).is_some())
            && !ms.iter().any(|(p, _)| under_dir(trim(p), target(&m.entry)))
    }

    /// The directories of `moved`'s places that the backup may not have, but only
    /// what was seen there: of the ones that `leaves_out`; and, for the restored
    /// fstab to mount them on, of those that something mounted over a directory
    /// above hid, unless that is mounted there for the restore by fstab too.  Not
    /// one that was on another of `moved`, which has it.  MS: the mount stage's
    /// mounts.
    fn dirs_of_moved(&self, ms: &[(String, Cmd)]) -> Vec<MovedDir> {
        let entries = self.layout.arr(&["storage", "mounts"]);
        let hand = self.unlisted_sources().into_iter().map(|u| u.path);
        let hand: Vec<String> = hand.collect();
        let above = |at: &str, p: &str| trim(p) != at && under_dir(at, trim(p));
        let mut out = Vec::new();
        for m in self.moved.iter().filter(|m| !m.stays) {
            let at = target(&m.entry);
            let left_out = self.leaves_out(m, ms);
            let on = ms.iter().filter(|(p, _)| above(at, p));
            let on = on.filter(|(p, _)| left_out || !hand.contains(p));
            let Some((on, c)) = on.max_by_key(|(p, _)| trim(p).len()) else {
                continue;
            };
            let has_it = |by: &Cover| {
                let was_there = |x: &Value| self.mounts_it(c, x);
                under_dir(trim(on), trim(&by.target))
                    && self.hidden.seen_at(entries, on).is_some_and(was_there)
            };
            let hid_above = m.by.as_ref().is_none_or(|by| above(at, &by.target));
            let is_wanted =
                hid_above && self.moved_line(m).is_some() && !m.by.as_ref().is_some_and(has_it);
            let on_another = hid_above && self.moved.iter().any(|o| above(at, target(&o.entry)));
            if !(left_out || is_wanted) || on_another || !safe_target_subpath(at) {
                continue;
            }
            let over_it = |p: &str| under_dir(at, trim(p)) && trim(p).len() > trim(on).len();
            out.push(MovedDir {
                on: on.clone(),
                at: at.to_string(),
                bare: left_out || ms.iter().any(|(p, _)| over_it(p)),
            });
        }
        out
    }

    /// The globs that leave out what the backup has where one of `moved` stays.
    /// What was mounted below that, and is again (MS: the mount stage's mounts),
    /// goes where it would without them.
    fn globs_where_one_stays(&self, ms: &[(String, Cmd)]) -> Vec<String> {
        let stays = self.moved.iter().filter(|m| m.stays);
        let stays: BTreeSet<&str> = stays.map(|m| target(&m.entry)).collect();
        if stays.is_empty() {
            return Vec::new();
        }
        let sources = self.layout.arr(&["storage", "backup_sources"]).iter();
        let read = sources.filter_map(|s| s.get_str("path").map(trim));
        let read: BTreeSet<&str> = read.collect();
        let again = ms.iter().map(|(p, _)| trim(p));
        let again: BTreeSet<&str> = again.filter(|p| read.contains(p)).collect();
        let before = self.tree_globs(ms);
        let mut out = Vec::new();
        for at in stays {
            let dir = glob_literal(at);
            out.extend([format!("!{dir}/**"), format!("!{dir}")]);
            for p in again.iter().filter(|p| **p != at && under_dir(p, at)) {
                let dir = glob_literal(p);
                out.extend([format!("{dir}/**"), dir.clone()]);
                let below = before.iter().filter(|g| under_dir(glob_path(g), &dir));
                out.extend(below.cloned());
            }
        }
        out
    }

    /// Says of each of `moved` that fstab has at its hidden place where it comes
    /// back, and what becomes of what was seen there.  Where that is left out of
    /// the restore (`moved_globs`), it is always said.  MS: the mount stage's
    /// mounts.
    pub(crate) fn moved_notes(&mut self, ms: &[(String, Cmd)]) {
        let is_out = |m: &Moved| !m.stays && self.leaves_out(m, ms);
        let is_out: Vec<bool> = self.moved.iter().map(is_out).collect();
        let mut globs = self.globs_where_one_stays(ms);
        for (m, _) in self.moved.iter().zip(&is_out).filter(|(_, out)| **out) {
            // (The directory is `dirs_of_moved`'s.)
            let at = glob_literal(target(&m.entry));
            globs.extend([format!("!{at}/**"), format!("!{at}")]);
        }
        self.moved_globs = globs;
        let landing = self.landing(ms, &self.tree_globs(ms));
        let mut notes: Vec<String> = Vec::new();
        for (m, out) in self.moved.iter().zip(is_out) {
            let line = self.moved_line(m);
            if out || m.stays || line.is_some() {
                let n = self.moved_note(m, line, ms, &landing);
                // (Mounted there twice, it was hidden twice.)
                if !notes.contains(&n) {
                    notes.push(n);
                }
            }
        }
        // fstab's lines for the places where they were read.
        for l in self.layout.arr(&["storage", "fstab"]) {
            let file = l.get_str("file").map_or("", trim);
            let own =
                |m: &Moved| target(&m.entry) == file && covered::names(&self.layout.v, l, &m.entry);
            if !skips(l) || self.moved.iter().any(own) {
                continue;
            }
            let here = |m: &&Moved| m.read.iter().any(|p| p == file);
            if let Some(m) = self.moved.iter().find(here) {
                let names = l.get_str("resolves_to").or(l.get_str("spec"));
                let back = match landing.home(&self.dir_of(&m.entry)) {
                    _ if landing.is_home(file) => {
                        format!(", and what the backup has under {file} goes back onto that")
                    }
                    Some(at) => format!(", and its files are restored at {at}"),
                    None => String::new(),
                };
                notes.push(format!(
                    "fstab's {file} ({}) isn't mounted for the restore: {} was mounted there when the source was dumped{back}; the restored fstab is the source's",
                    names.unwrap_or_default(),
                    self.named(&m.entry)
                ));
            }
        }
        self.notes.extend(notes);
        self.moved_dirs = self.dirs_of_moved(ms);
    }

    /// `moved_notes`' note of M, for whose hidden place fstab has LINE, which
    /// the restore doesn't mount, by LANDING.
    fn moved_note(
        &self,
        m: &Moved,
        line: Option<&Value>,
        ms: &[(String, Cmd)],
        landing: &Landing<'_>,
    ) -> String {
        let at = target(&m.entry);
        let what = self.named(&m.entry);
        let older = super::covered::as_shown(m.guessed);
        let by = m.by.as_ref().map(|c| {
            let over = trim(&c.target);
            let over = if over == at { "it" } else { over };
            format!(", with {} mounted over {over}", c.name(&self.layout.v))
        });
        let by = by.unwrap_or_default();
        let is_fstabs = m.stays && covered::place(&self.layout.v, &m.entry, at) != Place::Free;
        let hidden = if line.is_some() || is_fstabs {
            format!("fstab's {at} ({what}) was hidden when the source was dumped{older}{by}")
        } else {
            format!("{what} was mounted at {at} too when backed up, but hidden there{older}{by}")
        };
        let mounted = |p: &str| {
            let is_it = |(at, c): &(String, Cmd)| trim(at) == p && self.mounts_it(c, &m.entry);
            ms.iter().any(is_it)
        };
        let (how, but) = if m.stays {
            let how = "is mounted there for the restore all the same, as the boot stage needs it";
            (how, "and")
        } else {
            ("isn't mounted there for the restore", "but")
        };
        let back = match landing.home(&self.dir_of(&m.entry)) {
            Some(p) if mounted(&p) => format!(", {but} at {p}, where the backup has its files"),
            Some(p) => format!(", and its files come back at {p}, where the backup has them"),
            None if m.read.is_empty() && m.via.is_none() => {
                ", and its subvolumes come back where they were mounted, as the backup has them there"
                    .to_string()
            }
            None => String::new(),
        };
        let goes = self.goes_where(landing, at);
        let seen = match m.there {
            There::Nothing if m.stays => {
                format!(
                    "; what the backup has under {at} is the directory of the filesystem below, and {goes}"
                )
            }
            There::Nothing => String::new(),
            _ => format!("; what the backup has under {at} is what was seen there, and {goes}"),
        };
        let noauto = |l: &Value| {
            let opts = l.get_str("options").unwrap_or_default();
            opts.split(',').any(|o| o == "noauto")
        };
        let fstab = match line {
            Some(l) if noauto(l) => "; the restored fstab is the source's",
            Some(_) => "; the restored fstab is the source's, and mounts it there again",
            None => "",
        };
        format!("{hidden}: it {how}{back}{seen}{fstab}")
    }
}
