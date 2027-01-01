//! What load says of the filesystems that a restore can't put their files
//! back on: WARNING notes, `not_restored`.  The backup has at a place the
//! files that were seen there, whatever filesystem they were on.  The restore
//! mounts there what fstab names, or else what was mounted by hand
//! (load/unlisted.rs), and that may be another one.  There are two such notes:
//!
//!   - `covered`: another mount hid the filesystem when the dump was made
//!     (`crate::covered`), so the backup has none of its files, or not all.
//!     It comes back empty; or, where the restore mounts it at the place where
//!     it was hidden, it gets the files of the one that hid it.
//!   - `covering`: the backup was read from the filesystem, but the restore
//!     mounts it at none of the places where it was.  Mostly it is one that hid
//!     another: a second disk over /srv, where fstab has the first.  But the
//!     line may name a third as well, or a share or a memory filesystem, which
//!     isn't mounted for the restore.  Its files go onto what is mounted there,
//!     or into the directory, or are left out of the restore where the boot
//!     stage needs the hidden one with its own files (load/elsewhere.rs); and it
//!     comes back empty itself.  One that was seen through a view of its own
//!     place (a bindfs, a union) counts as well: the backup's source there is
//!     that view, which no restore mounts.
//!
//! One that was hidden at one place, but read at another, is neither: it is
//! mounted where it was read, and gets its own files (load/elsewhere.rs).
//! Where it can't be, a `covering` says that it gets what was seen where it
//! was hidden, and where the backup has its files.
//!
//! Of two lines for one place the later one is on top, as when the restored
//! system boots; a ZFS dataset with that mountpoint is mounted after fstab's
//! lines.  One hidden below a directory that was covered (/srv/data, by a
//! mount at /srv) is mounted in its place again, on the other's directory,
//! and gets what that one had there.
//!
//! No `covering` is said
//!   - where something else has a note already: the mount by hand that
//!     load/unlisted.rs can't make, a btrfs that --reformat makes another type
//!     (its subvolumes are directories then);
//!   - where load can't tell what a command of the mount stage mounts;
//!   - on a system whose backup is its own tree, of one that hid no other: that
//!     tree's partitions are mounted, whatever hid them.
//!
//! The notes change nothing of what is made, mounted and restored.  But where a
//! target holds a `covered` one right now as the dump found it, the source's
//! own disk, the restore would erase the only copy of what no backup has:
//! `only_copy` refuses that, as of one that was mounted nowhere, unless
//! `--accept-empty` names it (load/unbacked.rs; the user's call of
//! 2026-12-24).

use super::codes::{Note, NoteCode};
use super::commands::{Builder, Cmd};
use super::landing::{Goes, Landing, There, Told};
use super::shared::under_dir;
use super::unbacked::{Lack, Unbacked};
use crate::covered::{self, Cover, Seen, trim};
use crate::json::Value;
use crate::mounts::below;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// By mount point, the mount stage's mount on top there.
type Tops<'a> = BTreeMap<&'a str, &'a Cmd>;

/// The hidden mounts of one filesystem (of a btrfs, one subvolume): entries of
/// `storage.mounts`, and what covers each.  Never empty.
type Group<'a> = Vec<(&'a Value, &'a Cover)>;

/// The directory of its filesystem that E, an entry of `storage.mounts`, shows
/// (FSROOT).
fn root(e: &Value) -> &str {
    e.get_str("root").unwrap_or("/")
}

/// Whether E, an entry of `storage.mounts`, was mounted at AT.
fn is_at(e: &Value, at: &str) -> bool {
    e.get_str("target").map(trim) == Some(trim(at))
}

/// What a text says beside what hid a mount, or that something did, where that
/// is GUESSED: an older dump doesn't record it, but has its mounts in order.
pub(super) fn as_shown(guessed: bool) -> &'static str {
    if guessed {
        " (as far as this older dump shows)"
    } else {
        ""
    }
}

impl Builder<'_> {
    /// The dump's `storage.mounts`, as load/elsewhere.rs settled them.
    fn mount_entries(&self) -> &[Value] {
        self.layout.v.arr_at(&["storage", "mounts"])
    }

    /// Those that another one hid, and what covers each.
    fn hidden_mounts(&self) -> impl DoubleEndedIterator<Item = (&Value, &Cover)> {
        let entries = self.mount_entries();
        let found = self.hidden.found.iter();
        found.map(|(i, cover)| (&entries[*i], cover))
    }

    /// The same by filesystem, less those that nothing is lost of.
    fn hidden_groups(&self) -> Vec<Group<'_>> {
        covered::groups(self.mount_entries(), &self.hidden.found)
    }

    /// What hid the mount at AT of the filesystem on DEVICE (of a btrfs, its
    /// subvolume SUBVOL); None too where that was mounted there once more, on
    /// top, and not only a directory of it.
    pub(crate) fn hidden_by(&self, at: &str, device: &str, subvol: Option<&str>) -> Option<&Cover> {
        // autorewritten
        let subvol = subvol.map(|name| name.trim_matches('/'));
        let is_it = |e: &Value| {
            e.get_str("device") == Some(device) && covered::subvol(e).as_deref() == subvol
        };
        let mut hidden = self.hidden_mounts();
        let (e, cover) = hidden.find(|(e, _)| is_at(e, at) && is_it(e))?;
        let on_top = self.hidden.seen_at(self.mount_entries(), at);
        let is_seen = on_top.is_some_and(|top| is_it(top) && under_dir(root(e), trim(root(top))));
        (!is_seen).then_some(cover)
    }

    /// Whether a filesystem on DEVICE was mounted at AT, but hidden there: what
    /// the backup has at AT isn't its files.
    pub(crate) fn is_hidden_at(&self, at: &str, device: &str) -> bool {
        let on_top = self.hidden.seen_at(self.mount_entries(), at);
        let on_top = on_top.map(covered::identity);
        self.hidden_mounts().any(|(e, _)| {
            e.get_str("device") == Some(device)
                && is_at(e, at)
                && on_top != Some(covered::identity(e))
        })
    }

    /// Whether the backup has the files of a filesystem on DEVS because it
    /// was mounted over a backup source's place: `covered_notes` says where
    /// they go.
    pub(crate) fn read_as_cover(&self, devs: &[String]) -> bool {
        self.hidden.has_read(&self.layout.v, devs)
    }

    /// Whether another mount hid the filesystem on DEV, or a subvolume of it,
    /// so that no backup has all of it.
    pub(crate) fn is_hidden(&self, dev: &str) -> bool {
        self.hidden_groups().iter().any(|group| {
            let e = group[0].0;
            covered::devices(&self.layout.v, e).contains(&dev) && self.is_ours(e)
        })
    }

    /// `covered::only_parts` of DEV, by the dump as it is.
    pub(super) fn only_parts(&self, dev: &str) -> Vec<&Value> {
        covered::only_parts(&self.dumped.v, dev, &self.hidden_groups())
    }

    /// `covered::lost_subvolumes` of DEV, by the dump as it is.
    pub(super) fn lost_subvolumes(&self, dev: &str) -> Vec<String> {
        covered::lost_subvolumes(&self.dumped.v, dev, &self.hidden_groups())
    }

    /// Whether the filesystem of E is one that a backup of this system is to
    /// have: any, but where the backup is the system's own tree, only that
    /// tree's.
    fn is_ours(&self, e: &Value) -> bool {
        covered::own_tree(&self.layout.v, e).is_none_or(|(_, _, of_it)| of_it)
    }
}

/// What C, a command of the mount stage, mounts (a device, a ZFS dataset),
/// with which options, and where; None: it isn't a plain mount.  Of a dataset
/// the command has neither options nor a place.
pub(super) fn mounted(c: &Cmd) -> Option<(&str, &str, &str)> {
    // autorewritten
    let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
    match argv[..] {
        ["zfs", "mount", .., dataset] => Some((dataset, "", "")),
        ["mount", .., device, at] => {
            let options = argv.iter().skip_while(|arg| **arg != "-o").nth(1);
            Some((device, options.unwrap_or(&""), at))
        }
        _ => None,
    }
}

impl Builder<'_> {
    /// Whether the format stage makes the filesystem of E (an entry of
    /// `storage.mounts`) again.
    pub(super) fn is_made(&self, e: &Value) -> bool {
        let v = &self.layout.v;
        if e.get_str("fstype") == Some("zfs") {
            let mut datasets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
            return datasets.any(|d| d.get_str("name") == e.get_str("source"));
        }
        let devices = covered::devices(v, e).into_iter();
        let mut here = devices.filter_map(|d| self.names.dev(d));
        here.any(|node| self.filesystems.iter().any(|(made, _, _)| *made == node))
    }

    /// Whether the format stage leaves the partition of E empty: an NTFS or
    /// exFAT, but one the target holds still.
    fn is_left_empty(&self, e: &Value) -> bool {
        let device = e.get_str("device").unwrap_or_default();
        let still_there = &self.names.mapping.windows_found;
        self.left_empty(device).is_some()
            && self.names.dev(device).is_some()
            && !still_there.iter().any(|d| d == device)
    }

    /// Whether E is a subvolume of a btrfs that --reformat makes another
    /// type of: the new filesystem has none, and only one mount.
    fn is_folded(&self, e: &Value) -> bool {
        let device = e.get_str("device").unwrap_or_default();
        let content = self.layout.content(device);
        content.is_some_and(|c| c.get_str("reformatted_from") == Some("btrfs"))
            && covered::subvol(e).is_some_and(|subvol| !subvol.is_empty())
    }

    /// How the filesystem of E comes back: with PART of its files, or WITH
    /// files of the backup that aren't its own.
    fn comes(&self, e: &Value, part: bool, with: bool) -> &'static str {
        // autorewritten
        if self.is_left_empty(e) {
            "isn't made again, its partition left EMPTY"
        } else if self.is_folded(e) && !with {
            "isn't made again (--reformat)"
        } else if part {
            "is made anew with only part of the files it had"
        } else if with || covered::is_esp(&self.layout.v, e) {
            // (The boot stage writes the boot loader into an ESP.)
            "is made anew without the files it had"
        } else {
            "is made anew, EMPTY"
        }
    }

    /// Whether C, a command of the mount stage, mounts the filesystem of E:
    /// of a btrfs, the same subvolume, or at the subvolume's place the one
    /// mount that --reformat left it.
    pub(super) fn mounts_it(&self, c: &Cmd, e: &Value) -> bool {
        // autorewritten
        let Some((what, options, at)) = mounted(c) else {
            return false;
        };
        if e.get_str("fstype") == Some("zfs") {
            let dataset = e.get_str("source");
            return dataset.is_some_and(|name| self.zname(name) == what);
        }
        let v = &self.layout.v;
        let devices = covered::devices(v, e);
        let is_what = |d: &&str| self.names.dev(d).as_deref() == Some(what);
        if !devices.iter().any(is_what) {
            return false;
        }
        match covered::subvol(e) {
            None => true,
            Some(_) if self.is_folded(e) => {
                at.strip_prefix(&self.opts.target).map(trim) == e.get_str("target")
            }
            Some(subvol) => covered::subvol_by(v, devices[0], options) == subvol,
        }
    }

    /// What C, a command of the mount stage, mounts, by its name on the
    /// source: a ZFS dataset, or a device, and of a btrfs its subvolume.  With
    /// the source's device, where it is on one.  None: load can't tell that here.
    pub(super) fn mounts_what(&self, c: &Cmd) -> Option<(String, Option<&str>)> {
        // autorewritten
        let v = &self.layout.v;
        let (what, options, _) = mounted(c)?;
        let datasets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
        let mut datasets = datasets.filter_map(|d| d.get_str("name"));
        if let Some(name) = datasets.find(|name| self.zname(name) == what) {
            return Some((format!("the ZFS dataset {name}"), None));
        }
        let lines = v.arr_at(&["storage", "fstab"]).iter();
        let entries = v.arr_at(&["storage", "mounts"]).iter();
        let mut devices = lines
            .filter_map(|l| l.get_str("resolves_to"))
            .chain(entries.filter_map(|e| e.get_str("device")));
        let device = devices.find(|d| self.names.dev(d).as_deref() == Some(what))?;
        let name = self.lv_name(device).unwrap_or_else(|| device.to_string());
        let content = self.layout.content(device);
        if content.and_then(|c| c.get_str("type")) == Some("btrfs") {
            let subvol = covered::subvol_by(v, device, options);
            if !subvol.is_empty() {
                return Some((format!("subvolume {subvol} of {name}"), Some(device)));
            }
        }
        Some((name, Some(device)))
    }

    /// The filesystem of E as a note's subject has it: its device (an LV as
    /// VG/LV) or dataset, and what is on it.
    pub(super) fn subject(&self, e: &Value) -> (String, String) {
        // autorewritten
        if e.get_str("fstype") == Some("zfs") {
            let dataset = e.get_str("source").unwrap_or_default();
            return (dataset.to_string(), "the ZFS dataset".into());
        }
        let device = e.get_str("device").unwrap_or_default();
        let shown = self.lv_name(device).unwrap_or_else(|| device.to_string());
        let content = self.layout.content(device);
        let of = |key: &str| content.and_then(|c| c.get_str(key));
        // What it was, whatever --reformat makes of it.
        let fstype = of("reformatted_from").or(of("type"));
        let fstype = fstype.or(e.get_str("fstype")).unwrap_or_default();
        let label = of("label").map(|l| format!(" \"{l}\"")).unwrap_or_default();
        let what = match covered::subvol(e) {
            Some(subvol) if !subvol.is_empty() => {
                format!("subvolume {subvol} of its {fstype}{label}")
            }
            _ => format!("its {fstype}{label}"),
        };
        (shown, what)
    }

    /// The same, named within a sentence; by its source where that is on
    /// none of the dump's disks (a share).
    pub(super) fn named(&self, e: &Value) -> String {
        // autorewritten
        let of = |key: &str| e.get_str(key).unwrap_or_default();
        let (shown, what) = self.subject(e);
        if of("fstype") == "zfs" {
            format!("{what} {shown}")
        } else if shown.is_empty() {
            format!("{} ({})", of("source"), of("fstype"))
        } else {
            format!("{} on {shown}", what.replacen("its ", "the ", 1))
        }
    }

    /// What tells the filesystem of the cover C from others, as `fs_of` does
    /// that of an entry of `storage.mounts`.
    pub(super) fn fs_over(&self, c: &Cover) -> String {
        match &c.device {
            Some(device) if c.fstype != "zfs" => self.fs_on(device),
            _ => format!("{} {}", c.fstype, c.source),
        }
    }
}

/// The subvolume that E, an entry of `storage.mounts`, shows; None: a btrfs's
/// top level, or another filesystem.
fn subvolume_of(e: &Value) -> Option<String> {
    covered::subvol(e).filter(|subvol| !subvol.is_empty())
}

/// What a text on the device of E calls what E shows.
fn it_or_subvolume(e: &Value) -> String {
    subvolume_of(e).map_or("it".into(), |subvol| format!("its subvolume {subvol}"))
}

/// PARTS (`only_parts`) by what they are of, as `it_or_subvolume` has that.
fn by_subvolume(parts: Vec<&Value>) -> Vec<(String, Vec<&Value>)> {
    // autorewritten
    let mut out: Vec<(String, Vec<&Value>)> = Vec::new();
    for e in parts {
        let what = it_or_subvolume(e);
        match out.iter_mut().find(|(known, _)| *known == what) {
            Some((_, its)) => its.push(e),
            None => out.push((what, vec![e])),
        }
    }
    out
}

impl Builder<'_> {
    /// What `only_copy_problems` says of DEV where a target holds it, for what
    /// load/seeds.rs says of a btrfs on a seed device; None: its filesystem isn't
    /// one that `is_hidden`.
    pub(crate) fn hidden_on(&self, dev: &str) -> Option<Unbacked> {
        let mut groups = self.hidden_groups();
        groups.retain(|group| {
            let e = group[0].0;
            covered::devices(&self.layout.v, e).contains(&dev) && self.is_ours(e)
        });
        (!groups.is_empty()).then(|| self.only_copy_of(dev.to_string(), groups))
    }

    /// What `only_copy_problems` says of DEV where a target holds it, on whose
    /// filesystem GROUPS were hidden (at least one).
    fn only_copy_of(&self, dev: String, mut groups: Vec<Group<'_>>) -> Unbacked {
        // autorewritten
        let v = &self.layout.v;
        // The whole filesystem first, then its subvolumes.
        groups.sort_by_key(|group| subvolume_of(group[0].0).is_some());
        let hidden: Group<'_> = groups.concat();
        let first = hidden[0].0;
        // What else of a btrfs the one answer gives up.
        let parts = by_subvolume(self.only_parts(&dev));
        let unmounted = self.lost_subvolumes(&dev);

        let lost = self.how_lost(&groups, &parts, &unmounted);
        let on = match lost.len() {
            _ if subvolume_of(first).is_none() => "it",
            1 => "that",
            _ => "those",
        };
        let has_some = !parts.is_empty() || hidden.iter().any(|(_, c)| c.seen != Seen::Nothing);
        let (none, copy) = if has_some {
            (
                format!("a backup of files has only part of what is on {on}"),
                "the only copy of the rest",
            )
        } else {
            (
                format!("no backup of files has what is on {on}"),
                "its only copy",
            )
        };
        // (Of the whole filesystem: NONE is of what was hidden.)
        let devices = covered::devices(v, first);
        // DECISION(hidden-fs-only-copy): a restore in place over a file system that another mount
        // hid at the backup is refused until --accept-empty. Alternative: only a note.
        // User, 2026-12-24.
        let lack = if has_some || self.hidden.has_any(v, &devices) {
            Lack::HiddenPart
        } else {
            Lack::Hidden
        };
        let then = if self.is_left_empty(first) {
            "erase it and leave its partition EMPTY"
        } else {
            "erase it and make it anew without those files"
        };
        let fstab = v.arr_at(&["storage", "fstab"]);
        let line_of = |(e, _): &(&Value, &Cover)| fstab.iter().find(|l| covered::names(v, l, e));
        let line = hidden.iter().find_map(line_of);
        let mount = line.and_then(|l| l.get_str("file")).unwrap_or_default();
        Unbacked {
            dev,
            mount: mount.to_string(),
            lack,
            why: format!("{}, so {none}", lost.join(", and ")),
            copy,
            then: then.to_string(),
            way: self.way_to_have(&hidden, &parts, &unmounted),
            accepted: "without them",
        }
    }

    /// Within a sentence, how no backup has all of a filesystem: each of GROUPS
    /// was hidden, of each of PARTS (`by_subvolume`) only directories were
    /// mounted, and the subvolumes UNMOUNTED not at all.
    fn how_lost(
        &self,
        groups: &[Group<'_>],
        parts: &[(String, Vec<&Value>)],
        unmounted: &[String],
    ) -> Vec<String> {
        // autorewritten
        let mut lost = Vec::new();
        for (i, group) in groups.iter().enumerate() {
            let what = it_or_subvolume(group[0].0);
            let places = self.hidden_places(group);
            lost.push(if i == 0 {
                let older = as_shown(self.hidden.guessed);
                format!("{what} was hidden when the dump was made{older}, mounted {places}")
            } else {
                format!("so was {what}, mounted {places}")
            });
        }
        for (what, its) in parts {
            let places = covered::parts_at(its);
            lost.push(format!(
                "{what} was mounted {places}, and the files beside that nowhere"
            ));
        }
        if !unmounted.is_empty() {
            let (names, are_many) = covered::name_subvolumes(unmounted);
            let were = if are_many { "were" } else { "was" };
            lost.push(format!("{names} {were} mounted nowhere"));
        }
        lost
    }

    /// Within a sentence, what to do for the next backup to have HIDDEN, and
    /// PARTS and UNMOUNTED (`how_lost`'s) too; None: there is no simple way.
    fn way_to_have(
        &self,
        hidden: &[(&Value, &Cover)],
        parts: &[(String, Vec<&Value>)],
        unmounted: &[String],
    ) -> Option<String> {
        // autorewritten
        let mut steps = vec![match covered::own_tree(&self.layout.v, hidden[0].0) {
            None => covered::ways(&self.dumped.v, hidden)?,
            Some(_) => "unmount what hides it".to_string(),
        }];
        let whole = parts.iter().map(|(what, _)| format!("mount {what} whole"));
        steps.extend(whole);
        if !unmounted.is_empty() {
            steps.push(format!("mount {}", covered::first_subvolumes(unmounted)));
        }
        Some(steps.join(" and "))
    }

    /// Where the filesystem of AT was mounted, and what hid it there.
    fn hidden_places(&self, at: &[(&Value, &Cover)]) -> String {
        let place = |(e, cover): &(&Value, &Cover)| {
            let target = e.get_str("target").unwrap_or_default();
            let directory = covered::directory(e);
            let (by, over) = (cover.name(&self.layout.v), cover.over(target));
            format!("at {target}{directory}, with {by} mounted over {over}")
        };
        let places: Vec<String> = at.iter().map(place).collect();
        places.join(", and ")
    }
}

impl Builder<'_> {
    /// The notes of the filesystems the dump found hidden, and of those that
    /// were read where the restore doesn't mount them (the module doc); and what
    /// is refused of the hidden ones, in `unbacked`.  MS: the mount stage's
    /// mounts, in order, so the last at a path is on top there.
    pub(crate) fn covered_notes(&mut self, ms: &[(String, Cmd)]) {
        // autorewritten
        let v = &self.layout.v;
        if self.fam.is_some() || v.at(&["storage", "backup_sources"]).is_none() {
            return;
        }
        let tops: Tops<'_> = ms.iter().map(|(at, c)| (trim(at), c)).collect();
        let landing = self.landing(ms, &self.tree_globs(ms));
        let mut notes = Vec::new();
        let mut told = Vec::new();
        // By device, what of it was hidden: --accept-empty takes a device.
        let mut lost: Vec<(String, Vec<Group<'_>>)> = Vec::new();
        for group in self.hidden_groups() {
            let e = group[0].0;
            let devices = covered::devices(v, e);
            let devices: Vec<String> = devices.iter().map(ToString::to_string).collect();
            // (An own-tree system's data disk has `unbacked_note`'s.)
            if !(self.is_made(e) || self.is_left_empty(e)) || self.said_unbacked(&devices) {
                continue;
            }
            notes.push(self.covered_note(&group, &tops, &landing, &mut told));
            if !self.is_ours(e) {
                continue;
            }
            for device in devices {
                match lost.iter_mut().find(|(known, _)| *known == device) {
                    Some((_, groups)) => groups.push(group.clone()),
                    None => lost.push((device, vec![group.clone()])),
                }
            }
        }
        for places in self.read_at() {
            notes.extend(self.covering_note(&places, &tops, &landing, &mut told));
        }
        let lost = lost.into_iter();
        let unbacked: Vec<Unbacked> = lost
            .map(|(device, groups)| self.only_copy_of(device, groups))
            .collect();
        self.unbacked.extend(unbacked);
        self.last.told.extend(told);
        // (Only now: `said_unbacked` goes by the notes of others.)
        for note in notes {
            self.coded_note(note);
        }
    }

    /// A `not_restored` note, WHAT it is of E, with TEXT.
    pub(super) fn covered_coded(&self, e: &Value, what: &str, text: String) -> Note {
        // autorewritten
        let v = &self.layout.v;
        let device = covered::devices(v, e).first().copied();
        let device = device.or(e.get_str("source")).unwrap_or_default();
        let note = Note::new(NoteCode::NotRestored, text)
            .with("device", device)
            .with("what", what);
        let mut fstab = v.arr_at(&["storage", "fstab"]).iter();
        let line = fstab.find(|l| covered::names(v, l, e));
        match line.and_then(|l| l.get_str("file")) {
            Some(file) => note.with("mount", file),
            None => note,
        }
    }

    /// The note of a filesystem that was hidden at each of AT (its mounts,
    /// and what hid each): how it comes back, and with which files where the
    /// mount stage mounts it (TOPS), by LANDING; TOLD gets that too.
    fn covered_note(
        &self,
        at: &[(&Value, &Cover)],
        tops: &Tops<'_>,
        landing: &Landing<'_>,
        told: &mut Vec<Told>,
    ) -> Note {
        // autorewritten
        let e = at[0].0;
        let gets = self.gets_files_at(at, tops, landing);
        told.extend(gets.iter().map(|(place, _)| Told {
            at: (*place).to_string(),
            there: There::On,
            of: None,
            onto: Some(self.fs_of(e)),
        }));
        // What hid it may have shown a part of it, and that goes back onto it.
        let gets_part =
            at.iter().any(|(_, by)| by.seen == Seen::Part) && gets.iter().any(|(_, hid)| *hid);
        let has_part = gets_part || !self.inner(e, tops).is_empty();

        let (shown, what) = self.subject(e);
        let comes = self.comes(e, has_part, !gets.is_empty());
        let places = self.hidden_places(at);
        let older = as_shown(self.hidden.guessed);
        let them = if at.iter().any(|(_, by)| by.seen != Seen::Nothing) {
            "the rest of what was on it"
        } else if gets.is_empty() {
            "what was on it"
        } else {
            "those"
        };
        let then = goes_onto_it(&gets);
        let ways = self.ways_to_back_it_up(at);
        let text = format!(
            "{shown}: WARNING: {what} {comes}: it was mounted {places}, when the dump was made{older}, so no backup of files has {them}, and whatever the target holds there is erased{then}; {ways} before restoring onto that disk"
        );
        self.covered_coded(e, "covered", text)
    }

    /// The places where the mount stage (TOPS) mounts the filesystem that was
    /// hidden at each of AT, and so what the backup has there goes onto it, by
    /// LANDING; each with whether it was hidden there.  Not one that the backup
    /// has nothing of (what hid it was left out of the dump), nor one whose files
    /// the restore leaves out.
    fn gets_files_at<'t>(
        &self,
        at: &[(&Value, &Cover)],
        tops: &Tops<'t>,
        landing: &Landing<'_>,
    ) -> Vec<(&'t str, bool)> {
        // autorewritten
        let sources = self.layout.v.arr_at(&["storage", "backup_sources"]);
        let mut gets = Vec::new();
        for (place, _) in tops.iter().filter(|(_, c)| self.mounts_it(c, at[0].0)) {
            let is_here = |s: &&Value| s.get_str("path").map(trim) == Some(place);
            let source = sources.iter().find(is_here);
            // Where that was when the dump was made.
            let from = source.and_then(|s| s.get_str("from")).unwrap_or(place);
            let was_hidden = at.iter().any(|(e, _)| e.get_str("target") == Some(from));
            let has_nothing = was_hidden && source.is_none();
            if !has_nothing && landing.goes(place) != Goes::Out {
                gets.push((*place, was_hidden));
            }
        }
        gets
    }

    /// What to do to have the filesystem that was hidden at each of AT in a
    /// backup, before a restore.
    fn ways_to_back_it_up(&self, at: &[(&Value, &Cover)]) -> String {
        // autorewritten
        let way = match covered::own_tree(&self.layout.v, at[0].0) {
            None => covered::ways(&self.dumped.v, at),
            Some((_, _, true)) => {
                return "unmount what hides it, then dump and back up again".to_string();
            }
            // (No backup of such a system has a disk beside its own tree.)
            Some((_, _, false)) => None,
        };
        match way {
            Some(way) => format!(
                "if it holds data, {way}, then dump and back up again (or back it up another way)"
            ),
            None => "if it holds data, back it up another way".to_string(),
        }
    }
}

/// What a `covered` note says of the files that go onto the filesystem at GETS
/// (`gets_files_at`), if there are any.
fn goes_onto_it(gets: &[(&str, bool)]) -> String {
    // autorewritten
    if gets.is_empty() {
        return String::new();
    }
    let files = if gets.iter().all(|(_, was_hidden)| *was_hidden) {
        "the files that were seen in its place"
    } else {
        "the files that were seen there without it"
    };
    let places: Vec<&str> = gets.iter().map(|(place, _)| *place).collect();
    let places = places.join(" and ");
    format!(
        "; the restore mounts it at {places}, and what the backup has under {places}, {files}, goes onto it"
    )
}

/// A place that a filesystem was read at.
struct Place<'v> {
    /// In the backup, and so in the restored system.
    path: &'v str,
    /// When the dump was made.
    from: &'v str,
    /// Its entry of `storage.mounts`.
    mount: &'v Value,
    /// Whether the backup source there is it, too: that goes by the order of
    /// the mounts, which `mount --move` leaves as it was.
    listed: bool,
}

/// What to do after the restore for files that go TO, to have them on their own
/// filesystem again.
fn by_hand_afterwards(to: &Goes<'_>) -> &'static str {
    if *to == Goes::Out {
        "restore them onto it by hand afterwards"
    } else {
        "copy them onto it afterwards"
    }
}

impl Builder<'_> {
    /// The filesystems (of a btrfs, the subvolumes) that the backup was read
    /// from, each with its places, also through a view of the place itself.  On
    /// a system whose backup is its own tree only where it hid another.
    fn read_at(&self) -> Vec<Vec<Place<'_>>> {
        // autorewritten
        let v = &self.layout.v;
        let entries = self.mount_entries();
        let is_own_tree = covered::tree_of(v).is_some();
        let has_hidden = |from: &str| {
            let mut lost = self.hidden_mounts().filter(|(_, cover)| cover.seen.lost());
            lost.any(|(e, _)| e.get_str("target") == Some(from))
        };
        let mut out: Vec<Vec<Place<'_>>> = Vec::new();
        let mut known = HashMap::new();
        for source in v.arr_at(&["storage", "backup_sources"]) {
            let (Some(path), Some(from)) = (source.get_str("path"), source.get_str("from")) else {
                continue;
            };
            let Some(seen) = self.hidden.seen_at(entries, from) else {
                continue;
            };
            if is_own_tree && !has_hidden(from) {
                continue;
            }
            for mount in std::iter::once(seen).chain(self.viewed_by(seen, from)) {
                let i = *known.entry(covered::identity(mount)).or_insert(out.len());
                if i == out.len() {
                    out.push(Vec::new());
                }
                let is_same = |key: &str| source.get_str(key) == mount.get_str(key);
                out[i].push(Place {
                    path: trim(path),
                    from,
                    mount,
                    listed: is_same("device") && is_same("source"),
                });
            }
        }
        out
    }

    /// The mount whose files TOP shows, if that is a view of its own place FROM:
    /// the last one below it, no such view, that nothing is lost of.
    fn viewed_by(&self, top: &Value, from: &str) -> Option<&Value> {
        if !covered::shows_its_place(top) {
            return None;
        }
        let below = self.hidden_mounts().rev();
        let mut seen = below.filter(|(_, cover)| !cover.seen.lost());
        let is_shown =
            |e: &Value| e.get_str("target") == Some(from) && !covered::shows_its_place(e);
        seen.find_map(|(e, _)| is_shown(e).then_some(e))
    }

    /// The directories of the btrfs that E is a mount of, below what E shows
    /// of it (FSROOTs), that the backup was read from and that the restore
    /// mounts where they were (TOPS).
    fn inner(&self, e: &Value, tops: &Tops<'_>) -> Vec<&str> {
        // autorewritten
        if e.get_str("fstype") != Some("btrfs") {
            return Vec::new();
        }
        let entries = self.mount_entries();
        let back = |source: &Value| {
            let seen = self.hidden.seen_at(entries, source.get_str("from")?)?;
            let top = tops.get(trim(source.get_str("path")?))?;
            let is_inside = seen.get_str("fstype") == Some("btrfs")
                && covered::filesystem(seen) == covered::filesystem(e)
                && below(root(e), root(seen));
            (is_inside && self.mounts_it(top, seen)).then(|| root(seen))
        };
        let sources = self.layout.v.arr_at(&["storage", "backup_sources"]);
        sources.iter().filter_map(back).collect()
    }

    /// Whether the mount stage's mount above the place P (TOPS) shows the very
    /// directory that was read there: a btrfs subvolume nested in the one that
    /// is mounted above it (`MicroOS`'s /etc).
    fn is_in_place(&self, p: &Place<'_>, tops: &Tops<'_>) -> bool {
        // autorewritten
        let v = &self.layout.v;
        let mut above = Path::new(p.path).ancestors().skip(1);
        let Some((at, c)) = above.find_map(|dir| tops.get_key_value(dir.to_str()?)) else {
            return false;
        };
        let Some((what, options, _)) = mounted(c) else {
            return false;
        };
        let mut devices = covered::devices(v, p.mount).into_iter();
        let Some(device) = devices.find(|d| self.names.dev(d).as_deref() == Some(what)) else {
            return false;
        };
        let subvol = if p.mount.get_str("fstype") == Some("btrfs") {
            covered::subvol_by(v, device, options)
        } else {
            String::new()
        };
        let rest = p.path.strip_prefix(at.trim_end_matches('/'));
        let shown = format!("/{subvol}{}", rest.unwrap_or_default());
        // (With no subvolume there are two slashes at its start.)
        trim(root(p.mount)) == shown.replacen("//", "/", 1)
    }

    /// The note of a filesystem that the backup was read from at PLACES, where
    /// the mount stage (TOPS) mounts it at none of them, so that its files go
    /// elsewhere, by LANDING; None: it does, or something else has a note (the
    /// module doc).  TOLD gets where they go.
    fn covering_note(
        &self,
        places: &[Place<'_>],
        tops: &Tops<'_>,
        landing: &Landing<'_>,
        told: &mut Vec<Told>,
    ) -> Option<Note> {
        // autorewritten
        let v = &self.layout.v;
        let e = places[0].mount;
        if self.is_mounted_at(places, tops) || !self.is_made(e) {
            return None;
        }
        // Its files come back from another place: a btrfs subvolume's from where
        // the one that it is in was read.
        if landing.home(&self.dir_of(e)).is_some() {
            return None;
        }
        let inner = self.inner(e, tops);
        if self.is_all_in(e, &inner) {
            return None;
        }
        let Some(place) = self.unsaid_place(places, tops) else {
            return self.swapped_note(places, tops, landing, told);
        };
        let Place { path, from, .. } = *place;
        let is_own_tree = covered::tree_of(v).is_some();
        let top = tops.get(path).copied();
        let onto = top.and_then(|c| self.mounts_what(c));
        let device = onto.as_ref().and_then(|(_, device)| *device);
        let is_by_line = !is_own_tree
            && device.is_some()
            && self
                .lines_for(path)
                .any(|l| l.get_str("resolves_to") == device);
        // (What else decides on the root is the system's own module.)
        let is_root = path == "/" && !is_own_tree;
        if is_root && !is_by_line {
            return None;
        }

        let to = landing.goes(path);
        let goes = match (&to, &onto) {
            // (Of one moved over another that is mounted at two places.)
            (Goes::Out, _) => "leaves those out".to_string(),
            (_, Some((name, _))) if is_by_line => {
                format!("mounts {name} there (fstab's line for {path}), and they go onto that")
            }
            (_, Some((name, _))) => format!("mounts {name} there, and they go onto that"),
            (Goes::On(above, Some(_)), None) if *above != "/" => {
                let on = self.name_of(landing.made_at(above));
                format!("mounts nothing at {path}, so they go onto {on}, not back on it")
            }
            (_, None) => format!("mounts nothing at {path}, so they don't go back on it"),
        };
        told.push(Told {
            at: path.to_string(),
            there: There::of(path, &to),
            of: Some(self.fs_of(e)),
            // (None for the root's too, also where the text names it, as its line
            // has it: load/landing.rs has a `mixed` note of that then.)
            onto: match &to {
                Goes::On(at, Some(dir)) if *at != "/" => Some(dir.fs().to_string()),
                _ => None,
            },
        });

        // Of several that it hid, the one that is mounted there now.
        let hid = self.hid(e, from);
        let is_top = |h: &&&Value| top.is_some_and(|c| self.mounts_it(c, h));
        let over = match hid.iter().find(is_top).or(hid.first()) {
            Some(h) => format!("over {} ", self.named(h)),
            None => String::new(),
        };
        let older = as_shown(self.hidden.guessed && !hid.is_empty());
        let (shown, what) = self.subject(e);
        let gets_others = tops.values().any(|c| self.mounts_it(c, e));
        let comes = self.comes(e, !inner.is_empty(), gets_others);
        let ways = self.ways_back(e, place, &to);
        let text = format!(
            "{shown}: WARNING: {what} {comes}, and whatever the target holds there is erased: it was mounted {over}at {from} when the dump was made{older}, so the backup has its files under {path}, but the restore {goes}; {ways}"
        );
        Some(self.covered_coded(e, "covering", text))
    }

    /// Whether the mount stage (TOPS) has the filesystem that was read at PLACES
    /// at one of them, or mounts there what load can't tell.
    fn is_mounted_at(&self, places: &[Place<'_>], tops: &Tops<'_>) -> bool {
        let e = places[0].mount;
        places.iter().any(|p| match tops.get(p.path) {
            Some(c) => self.mounts_it(c, e) || self.mounts_what(c).is_none(),
            None => self.is_in_place(p, tops),
        })
    }

    /// Whether E is a btrfs's top level whose subvolumes all have their files
    /// back (INNER, `inner`'s): nothing the dump lists is lost.
    fn is_all_in(&self, e: &Value, inner: &[&str]) -> bool {
        if root(e) != "/" || inner.is_empty() {
            return false;
        }
        let v = &self.layout.v;
        let subvolumes = covered::subvolumes(v, &covered::devices(v, e));
        let is_back = |s: &String| inner.iter().any(|dir| s == dir || below(dir, s));
        subvolumes.iter().all(is_back)
    }

    /// The one of PLACES that a `covering` is of: where the mount stage (TOPS)
    /// mounts another, else the first with nothing mounted that no other note is
    /// of.
    fn unsaid_place<'p, 'v>(
        &self,
        places: &'p [Place<'v>],
        tops: &Tops<'_>,
    ) -> Option<&'p Place<'v>> {
        let with_another = places.iter().find(|p| tops.contains_key(p.path));
        with_another.or_else(|| places.iter().find(|p| !self.has_other_note(p)))
    }

    /// Whether something else says why nothing is mounted at P: load/unlisted.rs
    /// does of a backup source without a line of fstab, and GNOME OS, which
    /// mounts no such filesystem, has a problem of each.
    fn has_other_note(&self, p: &Place<'_>) -> bool {
        let v = &self.layout.v;
        p.listed
            && p.mount.get_str("fstype") != Some("zfs")
            && covered::tree_of(v).is_none()
            && (super::unlisted::fstab_tree(v) || super::gnomeos::of(v).is_some())
            && self.lines_for(p.path).next().is_none()
    }

    /// The lines of fstab for PATH, but those that the restore doesn't mount:
    /// all of GNOME OS's.
    fn lines_for(&self, path: &str) -> impl Iterator<Item = &Value> {
        let v = &self.layout.v;
        let fstab = if super::gnomeos::of(v).is_some() {
            &[]
        } else {
            v.arr_at(&["storage", "fstab"])
        };
        let is_for = move |l: &&Value| l.get_str("file").map(trim) == Some(path);
        fstab.iter().filter(is_for).filter(|l| !self.skips(l))
    }

    /// What to do for the files of E, which was read at PLACE and which go TO, to
    /// be on it again.
    fn ways_back(&self, e: &Value, place: &Place<'_>, to: &Goes<'_>) -> String {
        // autorewritten
        let v = &self.layout.v;
        if covered::tree_of(v).is_some() {
            return "unmount it, then dump and back up again, and back it up another way, before restoring onto that disk".to_string();
        }
        if place.path == "/" {
            return "to have them on it again, correct that line, then dump and back up again before restoring onto that disk".to_string();
        }
        let by_hand = by_hand_afterwards(to);
        // At another place it is in the next backup, and that one's restore
        // mounts it there again.
        let is_movable = super::unlisted::follows_mounts(v)
            && covered::by_hand(v, e.get_str("fstype"), e.get_str("source"))
            && covered::directory(place.mount).is_empty();
        if is_movable {
            format!(
                "to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or {by_hand}"
            )
        } else {
            format!("to have them on it again, {by_hand}")
        }
    }

    /// What E hid where it was mounted at FROM: not itself, where it was mounted
    /// there twice, nor a view, which only shows.
    fn hid(&self, e: &Value, from: &str) -> Vec<&Value> {
        let own = covered::identity(e);
        let hidden = self.hidden_mounts().map(|(h, _)| h);
        hidden
            .filter(|h| h.get_str("target") == Some(from))
            .filter(|h| covered::identity(h) != own && !covered::shows_its_place(h))
            .collect()
    }

    /// The note of a filesystem that the backup was read from at PLACES, while
    /// the mount stage (TOPS) mounts it where another one hid it, so that it
    /// gets what was seen there; None: it isn't so.  (load/elsewhere.rs has
    /// it mounted where it was read, but for the places it names.)  LANDING and
    /// TOLD: `covering_note`'s.
    fn swapped_note(
        &self,
        places: &[Place<'_>],
        tops: &Tops<'_>,
        landing: &Landing<'_>,
        told: &mut Vec<Told>,
    ) -> Option<Note> {
        // autorewritten
        let Place {
            path, from, mount, ..
        } = places[0];
        let own = covered::identity(mount);
        let mut hidden = self.hidden_mounts();
        let (e, at, cover) = hidden.find_map(|(e, cover)| {
            let at = trim(e.get_str("target")?);
            let top = tops.get(at)?;
            let is_it = covered::identity(e) == own && self.mounts_it(top, mount);
            is_it.then_some((e, at, cover))
        })?;
        let to = landing.goes(path);
        let fs = self.fs_of(mount);
        told.push(Told {
            at: path.to_string(),
            there: There::of(path, &to),
            of: Some(fs.clone()),
            onto: None,
        });
        told.push(Told {
            at: at.to_string(),
            there: There::On,
            of: None,
            onto: Some(fs),
        });
        let goes = if to == Goes::Out {
            "leaves those out"
        } else {
            "puts those into the directory there"
        };
        let by_hand = by_hand_afterwards(&to);
        let ways = match covered::ways(&self.dumped.v, &[(e, cover)]) {
            Some(way) => format!(
                "{way}, then dump and back up again before restoring onto that disk, or {by_hand}"
            ),
            None => by_hand.to_string(),
        };
        let (shown, what) = self.subject(mount);
        let comes = self.comes(mount, false, true);
        let older = as_shown(self.hidden.guessed);
        let (by, over) = (cover.name(&self.layout.v), cover.over(at));
        let text = format!(
            "{shown}: WARNING: {what} {comes}, and whatever the target holds there is erased: it was mounted at {from} when the dump was made{older}, so the backup has its files under {path}, but the restore {goes}, and mounts it at {at}, where {by} was mounted over {over}: what was seen there goes onto it; to have its own on it again, {ways}"
        );
        Some(self.covered_coded(mount, "covering", text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::commands::{Built, build};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, parse_args};

    /// The partitions of the one disk, vda1 and on: type and label.  vda8 and vda9
    /// are one btrfs.
    const PARTS: &str = "ext4 system, ext4 old, ext4 new, ext4 third, btrfs pool, ntfs win, \
                         vfat ESP, btrfs tub, btrfs tub, ntfs still";

    /// A dump, but for its MOUNTS, SOURCES, LINES and PARTITIONS.
    const BARE: &str = "{'format':'bko-holt','schema':1,'os':{'id':'debian','version_id':'13'},
        'firmware':{'mode':'bios'},'boot':{'loader':{'name':'grub','firmware':'bios'},
            'grub':{'installed_platforms':['i386-pc'],'debconf':{'grub-pc/install_devices':'/dev/vda'}}},
        'storage':{'disks':[{'name':'vda','path':'/dev/vda','kind':'disk','size_bytes':21474836480,
                'partition_table':{'type':'dos','sector_size':512,'disk_signature':'bc000001'},
                'partitions':[PARTITIONS]}],
            'mounts':[MOUNTS],'covered_by_recorded':true,'backup_sources':[SOURCES],'fstab':[LINES],
            'btrfs':[{'uuid':'5','devices':['vda5'],'subvolumes':[
                    {'id':256,'path':'@a'},{'id':257,'path':'@a/in'},{'id':258,'path':'@b'}]},
                {'uuid':'8','devices':['vda9','vda8'],'subvolumes':[]}],
            'zfs':{'tools':{'datasets':[{'name':'tank/a'},{'name':'tank/c'}]}}}}";

    /// JSON written with ' for ".
    fn json(text: &str) -> Value {
        parse(&text.replace('\'', "\"")).unwrap()
    }

    /// The type of what is on DEV, and DEV as JSON (null: none of the disk's).
    fn device(dev: &str) -> (&str, String) {
        let Some(n) = dev.strip_prefix("vda") else {
            return (dev, "null".into());
        };
        let part = PARTS.split(", ").nth(n.parse::<usize>().unwrap() - 1);
        (part.unwrap().split_once(' ').unwrap().0, format!("'{dev}'"))
    }

    /// The keys that say what is mounted, of SPEC: DEV/ROOT (a btrfs's
    /// subvolume, another's directory), `tank/a`, `tmpfs`, `nas:/x` (a share), or
    /// `bindfs/srv` (a view of /srv).
    fn what(spec: &str) -> String {
        // autorewritten
        let (dev, root) = spec.split_once('/').unwrap_or((spec, ""));
        let (fstype, device) = device(dev);
        let (source, fstype, root) = match fstype {
            "tank" => (spec.into(), "zfs", ""),
            "nas:" => (spec.into(), "nfs4", ""),
            "bindfs" => (format!("/{root}"), "fuse.bindfs", ""),
            "tmpfs" => (spec.into(), fstype, ""),
            _ => (format!("/dev/{dev}"), fstype, root),
        };
        format!(
            "'source':'{source}','fstype':'{fstype}','device':{device},'root':'/{root}',\
             'super_options':'rw,subvol=/{root}'"
        )
    }

    /// The dump of CASE, `MOUNTS | FSTAB | EDITS`, the items of each separated by
    /// "; ".  Always there: vda1 at /, and a line for it.
    ///   - MOUNTS: `SPEC AT`, a backup source too, or `SPEC AT < SPEC AT [SEEN]`,
    ///     one that another hid (SPEC: `what`'s)
    ///   - FSTAB: `DEV AT [OPTIONS]`
    ///   - EDITS: `PATH JSON`, what to have at PATH, from `storage` or /; `-`: no key
    fn dump(case: &str) -> Value {
        // autorewritten
        let cells: Vec<&str> = case.split('|').map(str::trim).collect();
        let cell = |i: usize| cells.get(i).copied().unwrap_or_default();
        let (mut mounts, mut sources, mut lines) = (Vec::new(), Vec::new(), Vec::new());
        for item in format!("vda1 /; {}", cell(0)).split_terminator("; ") {
            let item: Vec<&str> = item.split(' ').collect();
            let (at, keys) = (item[1], what(item[0]));
            let mount = format!("'target':'{at}','path':'{at}','from':'{at}',{keys}");
            if let [_, _, _, by, over, seen @ ..] = &item[..] {
                let (seen, by) = (seen.first().unwrap_or(&"nothing"), what(by));
                let by = format!("'covered_by':{{'target':'{over}','seen':'{seen}',{by}}}");
                mounts.push(format!("{{{mount},{by}}}"));
            } else {
                mounts.push(format!("{{{mount}}}"));
                sources.push(format!("{{{mount}}}"));
            }
        }
        for item in format!("vda1 /; {}", cell(1)).split_terminator("; ") {
            let item: Vec<&str> = item.split(' ').collect();
            let (spec, at, (fstype, to)) = (item[0], item[1], device(item[0]));
            let options = item.get(2).unwrap_or(&"defaults");
            let line =
                format!("'spec':'{spec}','file':'{at}','type':'{fstype}','options':'{options}'");
            lines.push(format!("{{{line},'resolves_to':{to}}}"));
        }
        let mut partitions = Vec::new();
        for (part, n) in PARTS.split(", ").zip(1..) {
            let (fstype, label) = part.split_once(' ').unwrap();
            let ty = if fstype == "vfat" { "0xef" } else { "0x83" };
            let content = format!("'type':'{fstype}','label':'{label}','uuid':'{n}'");
            let place = format!("'start_lba':{},'sectors':2097152", n * 2_097_152);
            let part = format!("'name':'vda{n}','number':{n},'type':'{ty}',{place}");
            partitions.push(format!("{{{part},'content':{{{content}}}}}"));
        }
        let text = BARE.replace("MOUNTS", &mounts.join(","));
        let text = text.replace("SOURCES", &sources.join(","));
        let text = text.replace("LINES", &lines.join(","));
        let mut v = json(&text.replace("PARTITIONS", &partitions.join(",")));
        for edit in cell(2).split_terminator("; ") {
            let (path, new) = edit.split_once(' ').unwrap();
            let path = format!("storage/{path}").replace("storage//", "");
            let steps: Vec<&str> = path.split('/').collect();
            let (key, parent) = steps.split_last().unwrap();
            match v.at_mut(parent).unwrap() {
                Value::Obj(keys) if new == "-" => keys.retain(|(k, _)| k != key),
                object => object.put(key, json(new)),
            }
        }
        v
    }

    /// The plan of V, with the further ARGS, onto another disk.  The pool tank is
    /// pond there, and vda10's NTFS is there still.
    fn plan(v: Value, args: &str) -> Built {
        // autorewritten
        let args = format!("l.json --target /x {args}");
        let args: Vec<String> = args.split_whitespace().map(Into::into).collect();
        let Ok(Parsed::Run(options)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            pool_names: vec![("tank".into(), "pond".into())],
            windows_found: vec!["vda10".into(), "vda11".into()],
            ..Mapping::default()
        };
        build(&Layout::from_json(v).unwrap(), &options, &mapping)
    }

    /// What the plan B says, a line each: `WHAT MOUNT (DEVICE): TEXT` of its
    /// `not_restored` notes; what it refuses, `refused DEV MOUNT LACK: ...`; and
    /// all notes and problems, `note TEXT` and `problem TEXT`.
    fn said(b: &Built) -> Vec<String> {
        // autorewritten
        let mut said = Vec::new();
        let is_lost = |n: &&Note| n.code == NoteCode::NotRestored;
        for n in b.note_codes.iter().filter(is_lost) {
            let of = |key: &str| n.str_field(key).unwrap_or("-");
            let (what, mount, device) = (of("what"), of("mount"), of("device"));
            said.push(format!("{what} {mount} ({device}): {}", n.text));
        }
        for u in &b.unbacked {
            let mount = if u.mount.is_empty() { "-" } else { &u.mount };
            let (lack, way) = (u.lack.as_str(), u.way.as_deref().unwrap_or("-"));
            let what = format!("{}; {}; {}; {way}", u.why, u.copy, u.then);
            said.push(format!("refused {} {mount} {lack}: {what}", u.dev));
            assert!(u.accepted == "without them" || !lack.starts_with("hidden"));
        }
        said.extend(b.notes.iter().map(|text| format!("note {text}")));
        said.extend(b.problems.iter().map(|text| format!("problem {text}")));
        said
    }

    /// Whether TEXT is PATTERN, in which `...` stands for any text.
    fn fits(text: &str, pattern: &str) -> bool {
        let Some((start, rest)) = pattern.split_once("...") else {
            return text == pattern;
        };
        let Some(text) = text.strip_prefix(start) else {
            return false;
        };
        (0..=text.len()).any(|i| text.get(i..).is_some_and(|text| fits(text, rest)))
    }

    /// TABLE: how the lines of `said` that count begin, and then cases, each `dump`'s
    /// with a fourth cell, `plan`'s arguments.  Whether each plan says just the
    /// lines that are indented below it (`fits`); deeper: a line goes on.  `#` starts
    /// a remark.
    fn check(table: &str) {
        // autorewritten
        let table = table.trim().replace("\n        ", " ");
        let table = table.replace("\n    ", "\t");
        let mut cases = table.lines();
        let kinds: Vec<&str> = cases.next().unwrap().split(", ").collect();
        for case in cases.filter(|line| !line.starts_with('#')) {
            let (case, expected) = case.split_once('\t').unwrap_or((case, ""));
            let expected: Vec<&str> = expected.split_terminator('\t').collect();
            let args = case.split('|').nth(3).unwrap_or_default();
            let mut found = said(&plan(dump(case), args));
            found.retain(|line| kinds.iter().any(|kind| line.starts_with(kind)));
            let fit = found.len() == expected.len()
                && found
                    .iter()
                    .zip(&expected)
                    .all(|(text, line)| fits(text, line));
            assert!(fit, "{case}\nsays {found:#?}\nand not {expected:#?}");
        }
    }

    /// How it comes back, and where files of others go onto it.
    #[test]
    fn a_hidden_filesystem_comes_back_without_its_files() {
        // autorewritten
        let table = r#"
covered, astray, mixed
# What hid it is mounted there, unless fstab has a line for it.
vda2 /srv < vda3 /srv; vda3 /srv
    covered - (vda2): vda2: WARNING: its ext4 "old" is made anew, EMPTY: ... has what was on it, and
        whatever the target holds there is erased; if it holds data, mount one of the two elsewhere
        instead, then dump and back up again (or back it up another way) before ... that disk
vda2 /srv < vda3 /srv; vda3 /srv | vda2 /srv
    covered /srv (vda2): vda2: WARNING: its ext4 "old" is made anew without the files it had: it was
        mounted at /srv, with /dev/vda3 (ext4 "new") mounted over it, when the dump was made, so no
        backup of files has those, and whatever the target holds there is erased; the restore mounts
        it at /srv, and what the backup has under /srv, the files that were seen in its place, goes
        onto it; if it holds data, mount what hides it elsewhere instead, then dump and back up
        again (or back it up another way) before restoring onto that disk
# What hid it showed a part, which goes back only where it is mounted in that place.
vda2 /srv < vda3 /srv part; vda3 /srv; vda4 /o | vda2 /o
    covered /o (vda2): ... without the files it had: ... has the rest of what was on it, ...; the
        restore mounts it at /o, ..., the files that were seen there without it, goes onto it; ...
vda2 /srv < tmpfs /srv part; vda2/pub /pub < vda3 /pub; vda3 /pub
    covered - (vda2): vda2: WARNING: its ext4 "old" is made anew with only part of the files it had:
        it was mounted at /srv, with a tmpfs mounted over it, and at /pub (only its directory /pub),
        with /dev/vda3 (ext4 "new") mounted over it, ... has the rest of what was on it, ...; the
        restore mounts it at /srv, ... in its place, goes onto it; ..., mount it elsewhere, ...
vda2 /srv < vda3 /srv part; vda4 /a; vda3 /srv | vda2 /a; vda2 /var/srv
        | backup_sources/2/path '/var/srv/'
    covered /a (vda2): ... with only part of the files it had: ... the rest of what was on it, ...;
        the restore mounts it at /a and /var/srv, and what the backup has under /a and /var/srv, the
        files that were seen there without it, goes onto it; ...
vda2 /srv < vda3 /srv; vda3 /srv; vda2 /o/b < vda4 /o; vda4 /o | vda2 /srv; vda2 /o/b
    covered /srv (vda2): ... at /srv, with ... over it, and at /o/b, with ... mounted over /o, ...;
        the restore mounts it at /o/b and /srv, ..., the files that were seen in its place, goes ...
    astray - (vda4): ...
vda5 /p < vda3 /p subvolumes; vda3 /p; vda5/@a /a | vda5 /a subvol=@a
    covered - (vda5): ... with only part of the files it had: ... has the rest of what was on it, ...
# The boot stage writes into an ESP; an NTFS isn't made again.
vda7 /srv < vda3 /srv; vda3 /srv | | disks/0/partitions/2/content/label null;
        disks/0/partitions/6/dm {'target':'lvm','vg':'vg','lv':'efi'}
    covered - (vda7): vg/efi: WARNING: its vfat "ESP" is made anew without the files it had: it was
        mounted at /srv, with /dev/vda3 (ext4) mounted over it, ... has what was on it, ...
tank/b /a < vda3 /a; vda6 /srv < vda3 /srv; vda3 /srv
    covered - (vda6): vda6: WARNING: its ntfs "win" isn't made again, its partition left EMPTY: ...
# --reformat leaves a btrfs one mount.
vda5/@a /srv < vda3 /srv; vda3 /srv | vda5 /boot/x | disks/0/partitions/4/content/type 'ext4';
        disks/0/partitions/4/content/reformatted_from 'btrfs'
    covered - (vda5): vda5: WARNING: subvolume @a of its btrfs "pool" isn't made again (--reformat):
        it was mounted at /srv, with ... has what was on it, ... erased; if it holds data, ...
vda5/@a /b < vda3 /b; vda3 /b | vda5 /b/ | disks/0/partitions/4/content/reformatted_from 'btrfs'
    covered - (vda5): vda5: WARNING: subvolume @a of its btrfs "pool" is made anew without the files
        ... goes onto it; if it holds data, mount it elsewhere, ...
vda5 /b < vda3 /b; vda3 /b | | disks/0/partitions/4/content/reformatted_from 'btrfs'
    covered - (vda5): vda5: WARNING: its btrfs "pool" is made anew, EMPTY: ...
tank/a /srv < vda3 /srv; vda3 /srv | | zfs/tools/datasets/0/mountpoint '/srv'
    covered - (tank/a): tank/a: WARNING: the ZFS dataset is made anew without ... goes onto it; ...
vda8 /srv < vda3 /srv; vda3 /srv; vda5/@a /a | vda9 /srv; vda5 /a subvol=@a
    covered /srv (vda8): vda8: WARNING: its btrfs "tub" is made anew without ... goes onto it; ...
# The backup has nothing of its place, or that is left out.
vda2 /srv < vda3 /srv; vda3 /srv | vda6 /srv; vda2 /srv
    covered /srv (vda2): ..., EMPTY: ... erased; if it holds data, mount what hides it elsewhere ...
vda2 /srv < vda3 /srv; vda3 /srv | vda2 /srv | backup_sources/1/path '/b'
    covered /srv (vda2): ..., EMPTY: ... erased; if it holds data, ...
# On ostree, and beside a system whose backup is its own tree.
vda2 /b < vda3 /b; vda4 /b < vda3 /b; vda3 /b | vda2 /b | /boot/ostree {}
    covered /b (vda2): ... goes onto it; if it holds data, back it up another way before ...
    covered - (vda4): ...
vda2 /srv < vda3 /srv; vda3 /srv | vda2 /srv | /boot/tinyhat {}
    covered /srv (vda2): ..., EMPTY: ... erased; if it holds data, back it up another way ...
vda2 /srv < vda3 /srv; vda3 /srv | | /boot/tinyhat {}; disks/0/partitions/1/mounted_at ['/srv']
vda2 /srv < vda3 /srv; vda3 /srv; vda2 /mnt | | /boot/tinyhat {}
    covered - (vda2): ... erased; unmount what hides it, then dump and back up again before ...
"#;
        check(table);
    }

    /// Of what was read, when its files go elsewhere.
    #[test]
    fn what_was_read_goes_onto_what_is_mounted_there() {
        // autorewritten
        let table = r#"
covering, astray, mixed
vda3/sub /srv | | backup_sources/1/source '/dev/vda4'
    covering - (vda3): vda3: WARNING: its ext4 "new" is made anew, EMPTY, and whatever the target
        holds there is erased: it was mounted at /srv when the dump was made, so the backup has its
        files under /srv, but the restore mounts nothing at /srv, so they don't go back on it; to
        have them on it again, copy them onto it afterwards
vda3 /mnt; vda3 /srv | vda2 /srv/; nas: /mnt
    covering - (vda3): ... at /srv when ... under /srv, but the restore mounts vda2 there (fstab's
        line for /srv), and they go onto that; to have them on it again, mount it elsewhere instead,
        then dump and back up again before restoring onto that disk, or copy them onto it afterwards
    mixed / (vda1): vda1: WARNING: its ext4 "system" gets files that aren't its own: what the backup
        has under /mnt, of the ext4 "new" on vda3, goes onto it
# Into the directory of what is mounted above.
vda5/@a /a; vda5/@b /a/in | vda5 /a subvol=@a; nas: /a/in
    covering - (vda5): vda5: WARNING: subvolume @b of its btrfs "pool" is made anew without the
        files it had, and ... mounts nothing at /a/in, so they go onto subvolume @a of vda5, not
        back on it; to have ...
vda5 /a; vda5/@b /x | vda5 /a; nas: /x
    mixed / (vda1): ...
vda5/@a /srv | vda5 /b subvol=@a; vda5 /srv subvol=@b
        | disks/0/partitions/4/dm {'target':'lvm','vg':'vg','lv':'all'}
    covering /b (vda5): vg/all: WARNING: subvolume @a of its btrfs "pool" is made anew without
        the files it had, ... mounts subvolume @b of vg/all there (fstab's line for /srv), ...
vda5 /srv; vda5/@a /srv/@a; vda5/@a/in /in | vda2 /srv; vda5 /x subvol=@a; vda5 /y subvol=@a/in
        | backup_sources/2/path '/x'; backup_sources/3/path '/y'
    covering - (vda5): ... is made anew with only part of the files it had, and ... mounts vda2 ...
# Of two lines the later one counts; that of the root can only be wrong.
vda3 /srv | vda4 /var/srv; vda2 /var/srv | backup_sources/1/path '/var/srv/'
    covering - (vda3): ... at /srv when ... under /var/srv, but ... (fstab's line for /var/srv), ...
vda3 /srv | | fstab/0/resolves_to 'vda2'
    covering - (vda1): ... to have them on it again, correct that line, then dump and back up again
        before restoring onto that disk
    mixed / (vda2): ... has under /, of the ext4 "system" on vda1, goes onto it
vda2 / < vda1 / | | fstab/0/resolves_to 'vda2'
    covering - (vda1): ... over the ext4 "old" on vda2 at / when ... again, correct that line, ...
vda3 /srv | vda6 /srv
    covering - (vda3): ..., but the restore leaves those out; to have them on it again, mount it
        elsewhere instead, ... that disk, or restore them onto it by hand afterwards
tank/a /srv | vda9 /srv | zfs/tools/datasets/0/mountpoint '/b'
    covering - (tank/a): tank/a: WARNING: the ZFS dataset is made anew without the files it had,
        and ... mounts vda9 there (...; to have them on it again, copy them onto it afterwards
tank/a /srv | | /boot/sysupdate {'gnomeos':{}}; zfs/tools/datasets/0/mountpoint 'none'
    covering - (tank/a): ... anew, EMPTY, and ...; to have them on it again, copy them onto it ...
# Of several that it hid the one that is mounted there, or the first.
vda2 /srv < tmpfs /srv; vda3 /srv < tmpfs /srv; vda4 /srv | vda3 /srv
        | disks/0/partitions/2/content/label 'its own'
    covering - (vda4): ...: it was mounted over the ext4 "its own" on vda3 at /srv when the dump was
        made, so the backup has its files under /srv, but the restore mounts vda3 there (fstab's ...
tank/a /srv < vda3 /srv; vda3 /srv | nas: /srv | zfs/tools/datasets/0/mountpoint '/srv'
    covering - (vda3): ... over the ZFS dataset tank/a at /srv when ..., but the restore mounts the
        ZFS dataset tank/a there, and they go onto that; ...
nas:/x /srv < vda4 /srv; vda4 /srv | nas: /srv
    covering - (vda4): ... over nas:/x (nfs4) at /srv when ...
vda5/@a /a < vda5 /a; vda5/@b /a | vda5 /a subvol=@a
    covering - (vda5): ... over subvolume @a of the btrfs "pool" on vda5 at /a when ...
# Seen through a view of its place: the last one below that whose files aren't lost.
vda2 /b < bindfs/b /b all; vda3 /b < bindfs/b /b all; vda9 /a < tmpfs /a all; bindfs/b /b | vda4 /b
    covering - (vda3): ... over the ext4 "old" on vda2 at /b when ...
vda2 /a < tmpfs /a all; vda3 /b < tmpfs /b all; vda4 /b < tmpfs /b; bindfs/b /b | nas: /b
    covering - (vda3): ... over the ext4 "third" on vda4 at /b when ...
bindfs/b /b < tmpfs /b; vda3 /b < tmpfs /b; vda2 /b < tmpfs /b; vda4 /b | nas: /b
    covering - (vda4): ... over the ext4 "new" on vda3 at /b when ...
vda2 /srv < vda3 /srv; vda3 /srv | vda2 /srv | /boot/tinyhat {}
    covering - (vda3): ... back on it; unmount it, then dump and back up again, and back it up
        another way, before restoring onto that disk
# A top level whose subvolumes are all back, and the like: only load/landing.rs tells.
vda2/sub /srv < vda2 /srv; vda2 /srv | vda1 / | backup_sources/1/device 'vda4'
    astray - (vda2): vda2: ..., but what the backup has of it under /srv goes onto vda4; to have ...
vda5 /srv; vda5/@a /srv/@a; vda5/@b /srv/@b
        | vda5 /srv/@a subvol=@a; vda5 /srv/@b subvol=@b; nas: /srv
    astray - (vda5): ... made anew, but what the backup has of it under /srv goes into the directory
        there; to have that on it again, restore it there by hand afterwards
# Mounted where it was hidden; the first place where it was read is told.
vda2/sub /boot/x < vda3 /boot all; vda2/sub /srv; vda2/sub /z; vda3 /boot | vda2 /boot/x
        | backup_sources/1/path '/var/srv'; backup_sources/2/path '/var/z'
    covering /boot/x (vda2): ... without the files it had, and ...: it was mounted at /srv when the
        dump was made, so the backup has its files under /var/srv, but the restore puts those into
        the directory there, and mounts it at /boot/x, where /dev/vda3 (ext4 "new") was mounted over
        /boot: what was seen there goes onto it; to have its own on it again, mount what hides it
        elsewhere instead, then ... before restoring onto that disk, or copy them onto it afterwards
    astray - (vda3): vda3: ..., but what the backup has of it under /boot/x (if anything) goes ...
vda2 /a < vda3 /a; vda2 /srv | vda2 /a
    covering /a (vda2): ..., but the restore leaves those out, and mounts it at /a, where /dev/vda3
        (ext4 "new") was mounted over it: what was seen there goes onto it; to have its own on it
        again, unmount what hides it, then ... disk, or restore them onto it by hand afterwards
vda4 /mnt < tmpfs /mnt all; vda2/sub /mnt < vda3 /mnt all; vda2/sub /srv; vda3 /mnt | vda2 /mnt
    covering /mnt (vda2): ... where /dev/vda3 (ext4 "new") was mounted over it: ...; to have its own on it again, copy them onto it afterwards
    covering - (vda3): ... over the ext4 "old" on vda2 at /mnt when ...
"#;
        check(table);
    }

    /// What would be lost with the disk, its only copy.
    #[test]
    fn the_only_copy_of_what_was_hidden_is_refused() {
        // autorewritten
        let table = r#"
refused, problem btrfs, problem --
vda2 /srv < vda3 /srv; vda3 /srv; vda2 /mnt | vda2 /srv
    refused vda2 /srv hidden_part: it was hidden when the dump was made, mounted at /srv, with
        /dev/vda3 (ext4 "new") mounted over it, so no backup of files has what is on it; its only
        copy; erase it and make it anew without those files; mount what hides it elsewhere instead
vda2/sub /b < vda3 /b part; vda2 /a < tmpfs /a; vda4 /b < vda3 /b; vda3 /b | vda2 /b
        | /boot/ostree {}
    refused vda2 /b hidden_part: ... mounted at /b (only its directory /sub), with ... over it, and
        ..., so a backup of files has only part of what is on it; the only copy of the rest; ...; -
    refused vda4 - hidden: ...
vda6 /srv < tmpfs /srv; vda2 /srv | vda2 /srv
    refused vda6 - hidden: ... with a tmpfs mounted over it, so ...; erase it and leave its
        partition EMPTY; mount it elsewhere
vda5/@a /a < vda3 /a; vda3 /a; vda5 /srv < vda3 /srv; vda3 /srv; vda5/@b /b < tmpfs /b
        | vda5 /b subvol=@b; vda5 /a subvol=@a
    refused vda5 /a hidden: it was hidden when the dump was made, mounted at /srv, with /dev/vda3
        (ext4 "new") mounted over it, and so was its subvolume @a, mounted at /a, with ..., and so
        was its subvolume @b, mounted at /b, with a tmpfs mounted over it, so no backup of files has
        what is on it; ...
# What else of a btrfs was mounted nowhere, or in part.
vda5/@b /b < vda3 /b; vda3 /b | | btrfs/0/subvolumes [{'path':'1','properties':null},
        {'path':'2','properties':null},{'path':'3','properties':null},{'path':'4','properties':null},
        {'path':'5','properties':null},{'path':'6','properties':null}]
    refused vda5 - hidden: ... over it, and its subvolumes 1, 2, 3, 4, 5, 6 were mounted nowhere, so
        ...; mount one of the two elsewhere instead and mount its subvolumes 1, 2, 3, 4, 5 and 1 more
vda5/@b /b < vda3 /b; vda3 /b; vda5/@a/pub /a; vda5/@a/x /x; vda5/@a/in/x /y
        | | mounts/3/super_options 'subvol=/@a'; mounts/4/super_options 'subvol=/@a';
        mounts/5/super_options 'subvol=/@a/in'; btrfs/0/subvolumes/1/properties null
    refused vda5 - hidden_part: ... over it, and its subvolume @a was mounted at /a (only its
        directory /@a/pub) and at /x (only its directory /@a/x), and the files beside that nowhere,
        and its subvolume @a/in was ... nowhere, so a backup of files has only part of what is on
        those; ... and mount its subvolume @a whole and mount its subvolume @a/in whole
# Beside a system whose backup is its own tree only a disk that this has.
vda2 /srv < vda3 /srv; vda3 /srv; vda8 /b < vda3 /b; vda9 /mnt | | /boot/tinyhat {}
    refused vda8 - hidden_part: ...; unmount what hides it
    refused vda9 - hidden_part: ...; unmount what hides it
vda4 /a < tmpfs /a; vda8 /srv | | | --accept-empty vda8
    refused vda4 - hidden: ...; unmount what hides it or mount it elsewhere
    problem --accept-empty vda8: not an LV whose content the dump couldn't read; ...
# load/seeds.rs has the same words of a btrfs on a seed device.
vda8 /srv < vda3 /srv; vda3 /srv | | btrfs/1/seeds [{'uuid':'7','device':'vda4'}]
    refused vda8 - hidden: ...
    refused vda9 - hidden: ...
    problem btrfs 8 (vda9, vda8) is ... again; it was hidden when the dump was made, mounted at ...
vda3 /srv < vda9 /srv; vda9 /srv
        | | btrfs/1/seeds [{'uuid':'7','device':'vda4'}]; backup_sources/1/device null
    refused vda3 ...
    problem btrfs 8 ... all its files would go to vda9, vda8 alone...
"#;
        check(table);
    }

    /// An older dump doesn't record what hid what, but has the mounts in order.
    #[test]
    fn an_older_dump_is_guessed_at_and_nothing_said_without_need() {
        // autorewritten
        let table = r#"
cover, astray, mixed, refused
vda2 /srv; vda3 /srv | | covered_by_recorded -
    covered - (vda2): ... with /dev/vda3 (ext4 "new") mounted over it, when the dump was made (as
        far as this older dump shows), so no backup of files has those, ...
    covering - (vda3): ... over the ext4 "old" on vda2 at /srv when the dump was made (as far as
        this older dump shows), so ..., but the restore mounts vda2 there, and they go onto ...
    refused vda2 - hidden: it was hidden when the dump was made (as far as this older dump shows),
        mounted at /srv, with ...
vda2/sub /mnt; vda3 /mnt; vda2/sub /srv | vda2 /mnt | covered_by_recorded -
    covering - (vda3): ...
    covering /mnt (vda2): ...: it was mounted at /srv when the dump was made (as far as this older
        dump shows), so ...
    refused vda2 /mnt part: ...
# Mounted where it was, not made again, or told of by others.
vda3 /srv
vda3 /srv | | fstab null; backup_sources/0/device 'vda4'
tank/b /srv < vda3 /srv; vda3 /srv
vda10 /srv < tmpfs /srv
vda2 /srv < vda3 /srv all; vda3 /srv; vda2 /mnt
vda5/@a /a; vda5/@a/in /a/in | vda5 /a subvol=@a; nas: /a/in
vda3 /srv | vda2 /srv | /boot/tinyhat {}
vda3 /srv | vda2 /srv | /boot/sysupdate {'gnomeos':{}}
vda3 /srv | | /boot/ostree {}
vda3 /srv | nas: /srv | disks/0/partitions/2/content/type 'crypto_LUKS'
vda2 /srv < vda3 /srv; vda3 /srv | | disks/0/partitions/1/content/type 'crypto_LUKS'
"#;
        check(table);
    }

    /// What others ask, `hidden_by` and `is_hidden_at`: whether files go back on what
    /// is mounted at their place.
    #[test]
    fn what_was_hidden_at_a_place_gets_the_files_of_others() {
        // autorewritten
        let table = r#"
note the, note fstab
vda5/@b /srv; vda5/@a /srv < vda3 /srv | | mounts/1/target '/x'; mounts/2/target '/srv/';
        backup_sources/1/from '/srv/'; backup_sources/1/subvol '/@a/'
    note the btrfs on vda5 was mounted at /srv ... goes onto it: the files that were seen there,
        with /dev/vda3 (ext4 "new") mounted over /srv, and not its own, ...
vda5/@b /srv; vda5/@a /srv < vda3 /srv; vda5/@b /srv < tmpfs /srv
        | | mounts/1/target '/x'; backup_sources/1/subvol '/@b'
    note the btrfs on vda5 was mounted at /srv ... seen there, with a tmpfs mounted over it, and ...
vda5/@a/in /srv < vda5/@a /srv; vda5/@a /srv | | backup_sources/1/subvol '/@a'
    note the btrfs on vda5 was mounted at /srv ... so that its files go back on it; ...
vda4 /srv < vda3 /srv; vda3 /srv; vda2 /srv < tmpfs /srv
    note the ext4 on vda2 was mounted at /srv ... seen there, with a tmpfs mounted over it, and ...
vda2 /a < tmpfs /a; vda2 /srv < vda3 /srv | vda2 /srv | fstab/1/resolves_to null
    note fstab's /srv ... which the source had mounted there when it was dumped
vda4 /srv < vda3 /srv; vda2 /x < vda3 /x; vda2 /srv | vda2 /srv | fstab/1/resolves_to null
    note fstab's /srv ... when it was dumped, so that the backup's files under /srv go back on it
vda2 /srv < vda2 /srv; vda2 /srv | vda2 /srv | fstab/1/resolves_to null
    note fstab's /srv ... when it was dumped, so that the backup's files under /srv go back on it
"#;
        check(table);
    }

    /// Any key may lack, or have a value of another type: no panic.
    #[test]
    fn a_dump_may_be_damaged() {
        // autorewritten
        let mounts = "vda2 /srv < vda3 /srv; vda3 /srv; vda5/@a /a < vda5/@b /a; tank/a /c";
        let text = dump(&format!("{mounts} | vda2 /srv; vda5 /a subvol=@a; vda3 /c")).compact();
        let (start, storage) = text.split_at(text.find("\"mounts\"").unwrap());
        for new in ["null", "[]", "\"/\""] {
            for (at, _) in storage.match_indices("\":") {
                let (key, value) = storage.split_at(at + 2);
                // (What the key had goes to another.)
                let v = parse(&format!("{start}{key}{new},\"x\":{value}")).unwrap();
                if Layout::from_json(v.clone()).is_ok() {
                    plan(v, "");
                }
            }
        }
    }

    /// `mounted`: only a plain mount; its options are the word after the first -o.
    #[test]
    fn what_a_command_mounts() {
        // autorewritten
        for (line, says) in [
            ("mount /dev/a /t", Some(("/dev/a", "", "/t"))),
            ("mount -t xfs -o ro /dev/a /t", Some(("/dev/a", "ro", "/t"))),
            ("zfs mount -o ro tank/a", Some(("tank/a", "", ""))),
            ("zfs set mount tank/a", None),
            ("zfs mount", None),
            ("mount /t", None),
            ("mkdir -p /a /t", None),
        ] {
            let argv: Vec<&str> = line.split(' ').collect();
            assert_eq!(mounted(&Cmd::new(&argv)), says, "{line}");
        }
    }
}
