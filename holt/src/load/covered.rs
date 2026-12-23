//! What load says of a filesystem that another mount hid when the dump was
//! made (`crate::covered`), and of the one that hid it: WARNING notes,
//! `not_restored`.  The backup has the files that were seen, not those of the
//! hidden one, and load mounts by fstab, not by which was on top.  So of two
//! at one place, /srv:
//!
//!   - fstab's line names the one that was on top, or fstab has none for
//!     /srv (then the mount stage mounts the backup's own source,
//!     load/unlisted.rs): that gets its files back, and the hidden one comes
//!     back empty (`covered`);
//!   - the line names the hidden one: that is mounted, and gets the files of
//!     the other, which comes back empty itself (`covered`, and `covering`
//!     for the one that was on top);
//!   - fstab has a line for each: the later one is on top, as when the
//!     restored system boots;
//!   - a ZFS dataset whose mountpoint is /srv is mounted after fstab's
//!     lines: it is on top.
//!
//! One hidden below a directory that was covered (/srv/data, by a mount at
//! /srv) is mounted in its place again, on the other's directory, and gets
//! what that one had there.  A system whose backup is its own tree has its
//! own partition mounted at the place, whatever hid it.
//!
//! Only words: what is made, mounted and restored stays as it is, and none of
//! these is `only_copy`'s or `--accept-empty`'s (load/unbacked.rs), which are
//! for what was mounted nowhere.

use super::codes::{Note, NoteCode};
use super::commands::{Builder, Cmd};
use crate::covered::{self, Cover};
use crate::json::Value;

/// PATH without its trailing slashes, `/` kept.
fn trim(p: &str) -> &str {
    match p.trim_end_matches('/') {
        "" => "/",
        t => t,
    }
}

/// The entry of ENTRIES (`storage.mounts`) that cover C is; None: it isn't a
/// disk's (a tmpfs, an automount).
fn entry_of<'v>(entries: &'v [Value], c: &Cover) -> Option<&'v Value> {
    let is = |e: &&Value, k: &str, v: &str| e.get_str(k) == Some(v);
    entries.iter().rev().find(|e| {
        is(e, "target", &c.target)
            && is(e, "source", &c.source)
            && is(e, "fstype", &c.fstype)
            && is(e, "root", &c.root)
    })
}

/// The mount, of ENTRIES, that was seen at the mount point AT; None: no
/// disk's was, or only a directory of the one that hid it.
fn seen<'v>(entries: &'v [Value], found: &[(usize, Cover)], at: &str) -> Option<&'v Value> {
    let is = |e: &Value| e.get_str("target") == Some(at);
    match found.iter().find(|(i, _)| is(&entries[*i])) {
        Some((_, c)) if c.target == at => entry_of(entries, c),
        Some(_) => None,
        None => entries.iter().rev().find(|e| is(e)),
    }
}

impl Builder<'_> {
    /// The hidden mounts of the dump whose files the backup doesn't have.
    fn hidden_mounts(&self) -> Vec<(usize, Cover)> {
        if self.fam.is_some() || self.layout.v.at(&["storage", "backup_sources"]).is_none() {
            return Vec::new();
        }
        covered::of_dump(&self.layout.v)
    }

    /// What hid the mount at AT of the filesystem on DEVICE (of a btrfs, its
    /// subvolume SUBVOL), where the backup has none of its files for that;
    /// and whether it was a directory of the same filesystem, so that the
    /// backup has that one's.
    pub(crate) fn hidden_by(
        &self,
        at: &str,
        device: &str,
        subvol: Option<&str>,
    ) -> Option<(Cover, bool)> {
        let entries = self.layout.v.arr_at(&["storage", "mounts"]);
        let bare = |s: Option<&str>| s.map(|s| s.trim_matches('/').to_string());
        let found = self.hidden_mounts().into_iter().find(|(i, _)| {
            let e = &entries[*i];
            e.get_str("target").map(trim) == Some(trim(at))
                && e.get_str("device") == Some(device)
                && bare(covered::subvol(e)) == bare(subvol)
        });
        found.map(|(i, c)| {
            let part = c.part_of(&entries[i]);
            (c, part)
        })
    }

    /// Whether the backup has the files of a filesystem on DEVS because it
    /// was mounted over a backup source's place: `covered_notes` says where
    /// they go.
    pub(crate) fn read_as_cover(&self, devs: &[String]) -> bool {
        let v = &self.layout.v;
        let entries = v.arr_at(&["storage", "mounts"]);
        let found = self.hidden_mounts();
        v.arr_at(&["storage", "backup_sources"])
            .iter()
            .filter_map(|b| b.get_str("from"))
            .filter(|f| {
                found
                    .iter()
                    .any(|(i, _)| entries[*i].get_str("target") == Some(*f))
            })
            .filter_map(|f| seen(entries, &found, f)?.get_str("device"))
            .any(|d| devs.iter().any(|x| x == d))
    }

    /// Whether the format stage makes the filesystem of E (an entry of
    /// `storage.mounts`) again.
    fn is_made(&self, e: &Value) -> bool {
        let v = &self.layout.v;
        if e.get_str("fstype") == Some("zfs") {
            return v
                .arr_at(&["storage", "zfs", "tools", "datasets"])
                .iter()
                .any(|d| d.get_str("name") == e.get_str("source"));
        }
        covered::devices(v, e)
            .into_iter()
            .filter_map(|d| self.names.dev(d))
            .any(|d| self.filesystems.iter().any(|(f, _, _)| *f == d))
    }

    /// Whether the format stage leaves the partition of E empty: an NTFS or
    /// exFAT, but one the target holds still.
    fn is_left_empty(&self, e: &Value) -> bool {
        let d = e.get_str("device").unwrap_or_default();
        self.left_empty(d).is_some()
            && self.names.dev(d).is_some()
            && !self.names.mapping.windows_found.iter().any(|x| x == d)
    }

    /// Whether E is a subvolume of a btrfs that --reformat makes another
    /// type of: the new filesystem has none, and only one mount.
    fn is_folded(&self, e: &Value) -> bool {
        let c = self.layout.content(e.get_str("device").unwrap_or_default());
        c.is_some_and(|c| c.get_str("reformatted_from") == Some("btrfs"))
            && covered::subvol(e).is_some_and(|sv| !sv.trim_matches('/').is_empty())
    }

    /// How the filesystem of E comes back where no files of the backup go
    /// onto it.
    fn comes_empty(&self, e: &Value) -> &'static str {
        if self.is_left_empty(e) {
            "isn't made again, its partition left EMPTY"
        } else if self.is_folded(e) {
            "isn't made again (--reformat)"
        } else if covered::is_esp(&self.layout.v, e) {
            "is made anew without the files it had"
        } else {
            "is made anew, EMPTY"
        }
    }

    /// Whether C, a command of the mount stage, mounts the filesystem of E
    /// (of a btrfs, the same subvolume, or its place where --reformat left
    /// it that one mount).
    fn mounts_it(&self, c: &Cmd, e: &Value) -> bool {
        let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        let (what, at) = match argv[..] {
            ["zfs", "mount", .., ds] => (ds, ""),
            ["mount", .., dev, at] => (dev, at),
            _ => return false,
        };
        if e.get_str("fstype") == Some("zfs") {
            return e.get_str("source").is_some_and(|s| self.zname(s) == what);
        }
        let devs = covered::devices(&self.layout.v, e);
        if !devs
            .iter()
            .any(|d| self.names.dev(d).as_deref() == Some(what))
        {
            return false;
        }
        let Some(sv) = covered::subvol(e) else {
            return true;
        };
        if self.is_folded(e) {
            return at.strip_prefix(&self.opts.target).map(trim) == e.get_str("target");
        }
        let opts = argv.iter().skip_while(|a| **a != "-o").nth(1);
        self.subvol_of(devs[0], opts.unwrap_or(&"")) == sv.trim_matches('/')
    }

    /// The subvolume that a mount of the btrfs on source device DEV with the
    /// options OPTS shows, without its slashes ("": the top level).
    fn subvol_of(&self, dev: &str, opts: &str) -> String {
        let opt = |k: &str| opts.split(',').find_map(|o| o.strip_prefix(k));
        if let Some(sv) = opt("subvol=") {
            return sv.trim_matches('/').to_string();
        }
        let fs = self.btrfs_fs_on(dev).unwrap_or(Value::Null);
        let id = opt("subvolid=").and_then(|i| i.parse().ok());
        let id = id.or_else(|| fs.at(&["default_subvolume", "id"])?.as_u64());
        let all = fs.arr_at(&["subvolumes"]).iter();
        all.filter(|s| s.get_u64("id") == id)
            .find_map(|s| s.get_str("path"))
            .map(|p| p.trim_start_matches("<FS_TREE>/").trim_matches('/'))
            .unwrap_or_default()
            .to_string()
    }

    /// The filesystem of E as a note's subject has it: its device (an LV as
    /// VG/LV) or dataset, and what is on it.
    fn subject(&self, e: &Value) -> (String, String) {
        if e.get_str("fstype") == Some("zfs") {
            let ds = e.get_str("source").unwrap_or_default();
            return (ds.to_string(), "the ZFS dataset".into());
        }
        let dev = e.get_str("device").unwrap_or_default();
        let c = self.layout.content(dev);
        let of = |k: &str| c.and_then(|c| c.get_str(k));
        let ty = of("reformatted_from").or(of("type"));
        let ty = ty.or(e.get_str("fstype")).unwrap_or_default();
        let label = of("label").map(|l| format!(" \"{l}\"")).unwrap_or_default();
        let shown = self.lv_name(dev).unwrap_or_else(|| dev.to_string());
        let sv = covered::subvol(e).unwrap_or_default().trim_matches('/');
        if sv.is_empty() {
            (shown, format!("its {ty}{label}"))
        } else {
            (shown, format!("subvolume {sv} of its {ty}{label}"))
        }
    }

    /// The same, named within a sentence.
    fn named(&self, e: &Value) -> String {
        match self.subject(e) {
            (ds, what) if e.get_str("fstype") == Some("zfs") => format!("{what} {ds}"),
            (dev, what) => format!("{} on {dev}", what.replacen("its ", "the ", 1)),
        }
    }

    /// The notes of the filesystems the dump found hidden, and of those that
    /// hid them (the module doc).  MS: the mount stage's mounts, in order,
    /// so the last at a path is on top there.
    pub(crate) fn covered_notes(&mut self, ms: &[(String, Cmd)]) {
        let found = self.hidden_mounts();
        if found.is_empty() {
            return;
        }
        let layout = self.layout;
        let v = &layout.v;
        let entries = v.arr_at(&["storage", "mounts"]);
        let mut notes = Vec::new();
        for group in covered::groups(entries, &found) {
            let e = group[0].0;
            let devs = covered::devices(v, e);
            let devs: Vec<String> = devs.iter().map(ToString::to_string).collect();
            // (An own-tree system's data disk has `unbacked_note`'s.)
            if (self.is_made(e) || self.is_left_empty(e)) && !self.said_unbacked(&devs) {
                notes.push(self.covered_note(&group, ms));
            }
        }
        let mut covers: Vec<&Value> = Vec::new();
        for e in found.iter().filter_map(|(_, c)| entry_of(entries, c)) {
            if !covers.iter().any(|x| covered::same(x, e)) {
                covers.push(e);
            }
        }
        for e in covers {
            if self.is_made(e) {
                notes.extend(self.covering_note(e, &found, ms));
            }
        }
        for n in notes {
            self.coded_note(n);
        }
    }

    /// A `not_restored` note, WHAT it is of E, with TEXT.
    fn covered_coded(&self, e: &Value, what: &str, text: String) -> Note {
        let devs = covered::devices(&self.layout.v, e);
        let device = devs.first().copied().or(e.get_str("source"));
        let n = Note::new(NoteCode::NotRestored, text)
            .with("device", device.unwrap_or_default())
            .with("what", what);
        let line = self.layout.arr(&["storage", "fstab"]).iter().find(|l| {
            let opts = l.get_str("options").unwrap_or_default();
            l.get_str("resolves_to").is_some_and(|r| devs.contains(&r))
                && covered::subvol(e)
                    .is_none_or(|sv| self.subvol_of(devs[0], opts) == sv.trim_matches('/'))
        });
        match line.and_then(|l| l.get_str("file")) {
            Some(file) => n.with("mount", file),
            None => n,
        }
    }

    /// The note of a filesystem that was hidden at each of AT (its mounts,
    /// and what hid each): empty, or with the files that were seen in its
    /// place, where the mount stage (MS) mounts it.
    fn covered_note(&self, at: &[(&Value, &Cover)], ms: &[(String, Cmd)]) -> Note {
        let v = &self.layout.v;
        let e = at[0].0;
        let (shown, what) = self.subject(e);
        let places: Vec<String> = at
            .iter()
            .map(|(e, c)| {
                let target = e.get_str("target").unwrap_or_default();
                format!(
                    "at {target}{}, with {} mounted over {}",
                    covered::directory(e),
                    c.name(v),
                    c.over(target)
                )
            })
            .collect();
        // Where it is on top now, but for a place the backup has nothing of
        // (what hid it was left out of the dump).
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        let read = |p: &str| {
            sources
                .iter()
                .any(|b| b.get_str("path").map(trim) == Some(p))
        };
        let hidden = |p: &str| at.iter().any(|(e, _)| e.get_str("target") == Some(p));
        let gets: Vec<&str> = on_top(ms)
            .into_iter()
            .filter(|(p, c)| self.mounts_it(c, e) && (read(p) || !hidden(p)))
            .map(|(p, _)| p)
            .collect();
        let part = at
            .iter()
            .find(|(e, c)| c.part_of(e))
            .map(|(_, c)| c.root.as_str());
        let gets_it = gets.join(" and ");
        let (fate, them, then) = if gets.is_empty() {
            (
                self.comes_empty(e).to_string(),
                if part.is_some() {
                    "the rest of what was on it"
                } else {
                    "what was on it"
                },
                String::new(),
            )
        } else {
            (
                match part {
                    Some(dir) => format!("is made anew without the files it had outside {dir}"),
                    None => "is made anew without the files it had".to_string(),
                },
                "those",
                format!(
                    "; the restore mounts it at {gets_it}, and what the backup has under {gets_it}, the files that were seen in its place, goes onto it"
                ),
            )
        };
        let ways = match covered::own_tree(v, e) {
            None => {
                "if it holds data, unmount what hides it or mount it elsewhere, then dump and back up again (or back it up another way)"
            }
            Some((_, _, true)) => "unmount what hides it, then dump and back up again",
            Some(_) => "if it holds data, back it up another way",
        };
        let text = format!(
            "{shown}: WARNING: {what} {fate}: it was mounted {}, when the dump was made, so no backup of files has {them}, and whatever the target holds there is erased{then}; {ways} before restoring onto that disk",
            places.join(", and ")
        );
        self.covered_coded(e, "covered", text)
    }

    /// The note of a filesystem that hid another (E, of FOUND's covers) and
    /// whose files the backup has at that place, where the mount stage (MS)
    /// mounts another there.
    fn covering_note(
        &self,
        e: &Value,
        found: &[(usize, Cover)],
        ms: &[(String, Cmd)],
    ) -> Option<Note> {
        let v = &self.layout.v;
        let entries = v.arr_at(&["storage", "mounts"]);
        let tops = on_top(ms);
        let top = |p: &str| tops.iter().find(|(x, _)| *x == p).map(|(_, c)| *c);
        // The places of the backup that have its files.
        let held: Vec<(&str, &str)> = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter_map(|b| Some((trim(b.get_str("path")?), b.get_str("from")?)))
            .filter(|(_, f)| seen(entries, found, f).is_some_and(|x| covered::same(x, e)))
            .collect();
        if held
            .iter()
            .any(|(p, _)| top(p).is_some_and(|c| self.mounts_it(c, e)))
        {
            return None;
        }
        let tree = covered::own_tree(v, e);
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let has_line = |p: &str, of: &dyn Fn(&Value) -> bool| {
            fstab
                .iter()
                .any(|l| l.get_str("file").map(trim) == Some(p) && of(l))
        };
        let mounted = held.iter().find_map(|(p, f)| Some((*p, *f, Some(top(p)?))));
        // Where nothing is mounted: without a line for the place,
        // load/unlisted.rs says why, and where the files go.
        let (path, from, on) = mounted.or_else(|| {
            held.iter()
                .find(|(p, _)| tree.is_some() || has_line(p, &|_| true))
                .map(|(p, f)| (*p, *f, None))
        })?;
        let hid: Vec<&Value> = found
            .iter()
            .map(|(i, _)| &entries[*i])
            .filter(|h| h.get_str("target") == Some(from))
            .collect();
        let onto = hid
            .iter()
            .copied()
            .find(|h| on.is_none_or(|c| self.mounts_it(c, h)));
        let over = onto.or(hid.first().copied()).map(|h| self.named(h));
        let over = over.map(|h| format!("over {h} ")).unwrap_or_default();
        let goes = if on.is_none() && tree.is_none() {
            format!("mounts nothing at {path}, so they don't go back on it")
        } else {
            let its = |l: &Value| match (l.get_str("resolves_to"), onto) {
                (Some(r), Some(h)) => covered::devices(v, h).contains(&r),
                _ => false,
            };
            let by = if tree.is_none() && has_line(path, &its) {
                format!(" (fstab's line for {path})")
            } else {
                String::new()
            };
            let onto = onto.map(|h| self.subject(h).0);
            let onto = onto.unwrap_or_else(|| "another filesystem".into());
            format!("mounts {onto} there{by}, and they go onto that")
        };
        let ways = if tree.is_none() {
            "to have them on it again, mount it elsewhere, then dump and back up again before restoring onto that disk, or copy them onto it afterwards"
        } else {
            "unmount it, then dump and back up again, and back it up another way, before restoring onto that disk"
        };
        let (shown, what) = self.subject(e);
        let text = format!(
            "{shown}: WARNING: {what} {}, and whatever the target holds there is erased: it was mounted {over}at {from} when the dump was made, so the backup has its files under {path}, but the restore {goes}; {ways}",
            self.comes_empty(e)
        );
        Some(self.covered_coded(e, "covering", text))
    }
}

/// Of MS, the mount stage's mounts, the one on top at each path.
fn on_top(ms: &[(String, Cmd)]) -> Vec<(&str, &Cmd)> {
    let mut out: Vec<(&str, &Cmd)> = Vec::new();
    for (p, c) in ms {
        let p = trim(p);
        match out.iter_mut().find(|(x, _)| *x == p) {
            Some(x) => x.1 = c,
            None => out.push((p, c)),
        }
    }
    out
}
