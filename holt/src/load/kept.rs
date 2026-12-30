//! Whose the files are that load keeps in `RUN_DIR` for the boot stage to put
//! back (`groups`), and when they go (layload.md, "The marks").
//!
//! There is one place for them, and several restores may be made in a
//! session.  A boot stage must neither put back another restore's files nor
//! lose its own, so a mark beside them, `kept.for` (`Mark`), says whose they
//! are.
//!
//! - Whose: a restore is a layout put onto disks (`Restore`).  A disk is told
//!   by its size, serial number and WWID, not by its name: one that came loose
//!   is back under another.  Only where it has neither number, or another disk
//!   has the same, does its name count too, and under another name it may or
//!   may not be the same one (`Same::Maybe`).
//! - When they go, but for what a boot stage has put back: once their tree has
//!   gone, or another restore needs the place.  That is after a partition or
//!   format stage has made their tree's disks anew (`made_anew`), after a
//!   restore stage's copy has ended, their own restore's too, or as another
//!   restore's boot stage begins (`take`).  Never as a partition, format or
//!   restore stage begins: one that fails first has changed nothing.  The
//!   atimes also go as their own restore's boot stage begins, where the tree is
//!   mounted elsewhere by then (`take`).
//! - In doubt: from the beginning of a partition or format stage to its end the
//!   mark says that it began (`Mark::since`).  Where the stage was killed, or
//!   failed part way, nothing tells whether the tree is another one by then.
//! - What is said: `take` says that another restore's files are discarded
//!   before they go, `made_anew` returns what to say once they have gone.  Where
//!   the tree they are of may still be there and has lost something by it, the
//!   mark has it too (`Mark::lost`), for that tree's own boot stage to say.

use super::RUN_DIR;
use super::layout::Layout;
use super::status;
use super::target::{Mapping, System};
use crate::sys::Sys;
use std::fmt;
use std::fmt::Write as _;

/// The group of load/nolabel.rs.
const NO_LABEL: &str = "which files of /boot and /etc/kernel had no SELinux label";

/// The group that every boot stage leaves, one that ended too, and the only
/// one with full paths in it: they begin with where the tree was mounted.
const ATIMES: &str = "the files' atimes";

/// The mark's file.
pub(crate) fn marker() -> String {
    format!("{RUN_DIR}/kept.for")
}

/// The files in groups, each with its name for a message.  A .new or .part
/// name is a file's while it is made.  A group's paths are in the order they
/// have to go in: first what says that the rest is whole, and a directory's
/// .new name before its own, for which `remove` needs it free.
///
/// A boot stage that stopped or failed leaves them, and one run again goes by
/// them, not by what the tree has now (audit cmds2-5).
pub(crate) fn groups() -> [(&'static str, Vec<String>); 8] {
    // autorewritten
    let in_run_dir = |names: &[&str]| names.iter().map(|n| format!("{RUN_DIR}/{n}")).collect();
    let grub = super::grubmeta::list_path();
    let no_label = super::nolabel::list_path();
    [
        // LVM's devices directory, and its parent's mtime (commands.rs,
        // `boot_stage`).
        (
            "LVM's devices file",
            in_run_dir(&[
                "lvm-devices.parent",
                "lvm-devices.parent.new",
                "lvm-devices.new",
                "lvm-devices",
            ]),
        ),
        // Of the files in GRUB's directory (load/grubmeta.rs).
        (
            "the metadata of GRUB's files",
            vec![format!("{grub}.new"), grub],
        ),
        // The list, .done after a boot stage that ended (load/nolabel.rs).
        (
            NO_LABEL,
            vec![
                format!("{no_label}.new"),
                format!("{no_label}.done"),
                no_label,
            ],
        ),
        // Of the flags and their directory (load/easyos.rs, `flags_cmd`).
        (
            "the times of EasyOS's running flags",
            super::easyos::flags_refs().into(),
        ),
        // What mkinitrd changes beside its image (commands.rs, `mkinitrd_wrap`);
        // under .new while it is removed, too.
        (
            "Slackware's library cache and initrd tree",
            in_run_dir(&["slackware-initrd.new", "slackware-initrd"]),
        ),
        // With --reformat, as it was before grub-install ran (commands.rs,
        // `boot_stage`).
        (
            "that the fallback loader was a copy of GRUB",
            vec![fallback_is_grub()],
        ),
        // While the boot stage sets the ID in it (transactional.rs, `hc_script`).
        (
            "health-checker's state file",
            vec![format!("{}.new", health_check()), health_check()],
        ),
        // Every path's (commands.rs, `atimes_script`).  They stay after a boot
        // stage that ended, too: for one run again they are the restore's, where
        // the tree may have those of what read it since.
        (
            ATIMES,
            in_run_dir(&[
                "atimes.before.gz",
                "atimes.before.gz.part",
                "atimes.before.dev.gz",
                "atimes.before.dev.gz.part",
                "atimes.before.run.gz",
                "atimes.before.run.gz.part",
            ]),
        ),
    ]
}

/// A file that is there where the fallback loader was a copy of GRUB before
/// grub-install ran, and isn't renewed yet.
pub(crate) fn fallback_is_grub() -> String {
    format!("{RUN_DIR}/fallback-is-grub")
}

/// health-checker's state file as restored, there while the boot stage changes
/// the one in the tree.
pub(crate) fn health_check() -> String {
    format!("{RUN_DIR}/health-check.state")
}

/// A boot stage with --removable has ended: it wrote the fallback loader,
/// so what the one before was is no matter now.
pub(crate) fn fallback_written(sys: &Sys) -> Result<(), String> {
    remove(sys, &[fallback_is_grub()])
}

/// Whether two disks, or two restores, are the same one, as far as can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Same {
    Yes,
    /// Under two names, and nothing else tells them apart.
    Maybe,
    No,
}

/// A source disk of a restore, and the target it went to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Disk {
    /// The source disk's name.
    src: String,
    /// The target's name.
    name: String,
    /// The target's `id` alone tells it from the other disks that are there.
    sure: bool,
    /// The target's size, serial number and WWID.
    id: String,
}

impl Disk {
    /// Whether O's target is this one's, whatever source disk went to it.
    fn same(&self, o: &Self) -> Same {
        if self.id != o.id {
            Same::No
        } else if self.name == o.name || (self.sure && o.sure) {
            Same::Yes
        } else {
            Same::Maybe
        }
    }
}

/// A restore, and where its tree is mounted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Restore {
    /// The layout's host and dump time.
    layout: String,
    /// Each source disk with its target.
    disks: Vec<Disk>,
    /// The tree's mount point.
    tree: String,
}

impl Restore {
    /// The restore of LAYOUT onto the disks of SYSTEM that MAPPING names, with
    /// its tree at TREE.  A target that isn't there has its name alone.
    pub(crate) fn of(
        layout: &Layout,
        mapping: &Mapping,
        system: &System,
        tree: &str,
        sys: &Sys,
    ) -> Self {
        // autorewritten
        let disk = |(src, name): &(String, String)| {
            let (id, sure) = match system.disk(name) {
                Some(target) => status::disk_identity(target, system, sys),
                None => (String::new(), false),
            };
            Disk {
                src: src.clone(),
                name: name.clone(),
                sure,
                // The mark has a line for each disk.
                id: id.replace('\n', " "),
            }
        };
        let dumped = layout.str_at(&["generated"]).unwrap_or("-");
        Self {
            layout: format!("{} {dumped}", layout.hostname()),
            disks: mapping.pairs.iter().map(disk).collect(),
            tree: tree.into(),
        }
    }

    /// Whether O is this restore, wherever its tree is mounted: the same layout,
    /// each source disk on the same target.
    fn same(&self, o: &Self) -> Same {
        // autorewritten
        if self.layout != o.layout || self.disks.len() != o.disks.len() {
            return Same::No;
        }
        let mut all = Same::Yes;
        for d in &self.disks {
            let theirs = o.disks.iter().find(|x| x.src == d.src);
            match theirs.map_or(Same::No, |x| d.same(x)) {
                Same::Yes => {}
                Same::Maybe => all = Same::Maybe,
                Same::No => return Same::No,
            }
        }
        all
    }

    /// Whether a target of O's is one of this restore's.
    fn shares(&self, o: &Self) -> Same {
        // autorewritten
        let mut any = Same::No;
        for d in &self.disks {
            for x in &o.disks {
                match d.same(x) {
                    Same::Yes => return Same::Yes,
                    Same::Maybe => any = Same::Maybe,
                    Same::No => {}
                }
            }
        }
        any
    }

    /// Whether a target of O's is one of this restore's, told by its serial
    /// number or WWID, not by its name.
    fn surely_shares(&self, o: &Self) -> bool {
        let surely_same = |d: &Disk, x: &Disk| d.sure && x.sure && d.id == x.id;
        self.disks
            .iter()
            .any(|d| o.disks.iter().any(|x| surely_same(d, x)))
    }

    /// The mark's lines of it: `layout`, a `target` for each disk, `tree`.
    /// `parse_restore` reads them.
    fn text(&self) -> String {
        let mut s = format!("layout {}\n", self.layout);
        for d in &self.disks {
            let how = if d.sure { "by-id" } else { "by-name" };
            let _ = writeln!(s, "target {} {} {how} {}", d.src, d.name, d.id);
        }
        let _ = writeln!(s, "tree {}", self.tree);
        s
    }
}

/// For a message.
impl fmt::Display for Restore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "layout {}", self.layout)?;
        for d in &self.disks {
            write!(f, ", target {} {}", d.src, d.name)?;
        }
        write!(f, ", tree {}", self.tree)
    }
}

/// What was discarded of a restore, for its own boot stage to say.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lost {
    /// The restore.
    of: Restore,
    /// The names of the groups, as a message lists them.
    what: String,
    /// The boot stage of a restore that may be this one has said so.
    said: bool,
}

/// What `kept.for` says.  Its lines, all but the last only where there is
/// something to say:
///
/// ```text
/// layout HOST TIME                       `of`: `Restore::text`
/// target SOURCE TARGET by-id|by-name ID
/// tree DIR
/// since STAGE
/// clearing
/// lost|lost-said WHAT                    each of `lost`, then its restore's
/// layout ...
/// end
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mark {
    /// Whose the files are; while `clearing`, whose the place is next.
    of: Option<Restore>,
    /// The partition or format stage that began on that one's disks since, and
    /// didn't end.
    since: Option<String>,
    /// The files are being removed: what is left of them is no one's.
    clearing: bool,
    /// What was discarded of restores whose trees may still be there.
    lost: Vec<Lost>,
}

impl Mark {
    /// The mark that is there.  One that isn't whole says nothing, as none does.
    fn read(sys: &Sys) -> Self {
        sys.read(&marker())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// `text` read back.  None where TEXT isn't whole: without its last line,
    /// `end`, or with a line that `text` doesn't write.
    fn parse(text: &str) -> Option<Self> {
        // autorewritten
        let mut lines = text.strip_suffix("end\n")?.lines();
        let mut mark = Self::default();
        while let Some(line) = lines.next() {
            if line == "clearing" {
                mark.clearing = true;
                continue;
            }
            match line.split_once(' ')? {
                ("layout", layout) => mark.of = Some(parse_restore(layout, &mut lines)?),
                ("since", stage) => mark.since = Some(stage.into()),
                (word @ ("lost" | "lost-said"), what) => {
                    let layout = lines.next()?.strip_prefix("layout ")?;
                    mark.lost.push(Lost {
                        of: parse_restore(layout, &mut lines)?,
                        what: what.into(),
                        said: word == "lost-said",
                    });
                }
                _ => return None,
            }
        }
        Some(mark)
    }

    /// The file's text.  `end` tells that it is whole.
    fn text(&self) -> String {
        // autorewritten
        let mut s = self.of.as_ref().map(Restore::text).unwrap_or_default();
        if let Some(stage) = &self.since {
            let _ = writeln!(s, "since {stage}");
        }
        if self.clearing {
            s.push_str("clearing\n");
        }
        for lost in &self.lost {
            let word = if lost.said { "lost-said" } else { "lost" };
            let _ = writeln!(s, "{word} {}", lost.what);
            s.push_str(&lost.of.text());
        }
        s.push_str("end\n");
        s
    }

    /// Puts this mark in the place of the one there; one that says nothing is no
    /// file.
    fn write(&self, sys: &Sys) -> Result<(), String> {
        let path = marker();
        if *self == Self::default() {
            return super::exec::forget_mark(sys, &path);
        }
        // Renamed once it is whole: with a torn mark the files would be no one's.
        let new = format!("{path}.new");
        super::exec::write_mark(sys, &new, &self.text())?;
        std::fs::rename(sys.p(&new), sys.p(&path)).map_err(|e| format!("{path}: {e}"))
    }

    /// Removes the files of every group, and leaves the mark THEN.  Until they
    /// are gone the mark says `clearing`: what a kill in between leaves of them
    /// is never taken for anybody's.
    ///
    /// Where nothing is there but .new names that `there` leaves out, they stay:
    /// the boot stage makes those anew.
    fn clear(sys: &Sys, then: &Self) -> Result<(), String> {
        // autoreviewed: original kept
        if !there(sys).is_empty() || no_label_unsaid(sys) {
            let clearing = Self {
                clearing: true,
                ..then.clone()
            };
            clearing.write(sys)?;
            for (_, paths) in groups() {
                remove(sys, &paths)?;
            }
        }
        then.write(sys)
    }
}

/// `Restore::text` read back: its first line said LAYOUT, and the others are
/// taken from LINES.
fn parse_restore(layout: &str, lines: &mut std::str::Lines<'_>) -> Option<Restore> {
    // autorewritten
    let mut disks = Vec::new();
    loop {
        match lines.next()?.split_once(' ')? {
            ("target", disk) => disks.push(disk_of(disk)?),
            ("tree", tree) => {
                return Some(Restore {
                    layout: layout.into(),
                    disks,
                    tree: tree.into(),
                });
            }
            _ => return None,
        }
    }
}

/// The disk of a `target` line, whose other words are TEXT.  The last, its ID,
/// may have spaces.
fn disk_of(text: &str) -> Option<Disk> {
    // autorewritten
    let mut words = text.splitn(4, ' ');
    Some(Disk {
        src: words.next()?.into(),
        name: words.next()?.into(),
        sure: match words.next()? {
            "by-id" => true,
            "by-name" => false,
            _ => return None,
        },
        id: words.next()?.into(),
    })
}

/// The groups that have a file there with something to put back.
fn there(sys: &Sys) -> Vec<&'static str> {
    let counts = |path: &String| is_there(path, sys) && is_a_loss(path, sys);
    groups()
        .into_iter()
        .filter(|(_, paths)| paths.iter().any(counts))
        .map(|(what, _)| what)
        .collect()
}

/// Whether there is anything at PATH, a dangling link too.
fn is_there(path: &str, sys: &Sys) -> bool {
    std::fs::symlink_metadata(sys.p(path)).is_ok()
}

/// Whether a boot stage may still have something to put back from PATH, which
/// is there.  It has nothing from
/// - slackware-initrd.new: mkinitrd hasn't run yet, or all of it is back;
/// - health-check.state.new: the state file isn't changed yet;
/// - no-label.new: no label is changed yet;
/// - no-label without a path in it;
/// - no-label.done: the labels are off again.
///
/// The loss of a .done list is never said, but has a price: after A's boot
/// stage, then B's (which discards the list), A's once more has none.  It takes
/// the files that its first one made again for made in the tree, and leaves
/// them the policy's label, though the source's had none.
fn is_a_loss(path: &str, sys: &Sys) -> bool {
    match path.rsplit('/').next() {
        Some(
            "slackware-initrd.new" | "health-check.state.new" | "no-label.new" | "no-label.done",
        ) => false,
        Some("no-label") => !lists_no_path(sys),
        _ => true,
    }
}

/// Whether no-label's list is there without a path in it.
fn lists_no_path(sys: &Sys) -> bool {
    std::fs::read(sys.p(&super::nolabel::list_path()))
        .is_ok_and(|list| super::nolabel::is_empty_list(&list))
}

/// Whether no-label's list is there though `there` leaves it out: it has to go
/// with the other files all the same, or another restore's boot stage goes by it.
fn no_label_unsaid(sys: &Sys) -> bool {
    let done = format!("{}.done", super::nolabel::list_path());
    lists_no_path(sys) || is_there(&done, sys)
}

/// Removes what is there of PATHS, in their order, a directory with all in it.
/// One without a .new name gets it first, so that a kill leaves no part of it
/// under its own.  The .new name is free by then (the order of `groups`).
fn remove(sys: &Sys, paths: &[String]) -> Result<(), String> {
    // autorewritten
    for path in paths {
        let at = sys.p(path);
        let Ok(meta) = std::fs::symlink_metadata(&at) else {
            continue;
        };
        let removed = if !meta.is_dir() {
            std::fs::remove_file(&at)
        } else if at.extension().is_some_and(|ext| ext == "new") {
            std::fs::remove_dir_all(&at)
        } else {
            let new = sys.p(&format!("{path}.new"));
            std::fs::rename(&at, &new).and_then(|()| std::fs::remove_dir_all(&new))
        };
        removed.map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

/// Whether losing the groups WHAT matters to the restore they are of: its
/// atimes alone are there after a boot stage that ended, too.
fn matters(what: &[&str]) -> bool {
    what.iter().any(|group| *group != ATIMES)
}

/// The partition or format stage STAGE begins on NEW's disks.  Where the files
/// may be of a tree on those, the mark says so from here (`Mark::since`).
/// Returned is whether it says that only now, not since an earlier stage.
pub(crate) fn begins(stage: &str, new: &Restore, sys: &Sys) -> Result<bool, String> {
    let mut mark = Mark::read(sys);
    let on_them = |of: &Restore| of.shares(new) != Same::No;
    if !mark.of.as_ref().is_some_and(on_them) || mark.since.is_some() || there(sys).is_empty() {
        return Ok(false);
    }
    mark.since = Some(stage.into());
    mark.write(sys)?;
    Ok(true)
}

/// That stage changed nothing after all, or a boot stage has ended since: the
/// files are of the tree that is there.
pub(crate) fn not_begun(sys: &Sys) -> Result<(), String> {
    let mut mark = Mark::read(sys);
    if mark.since.take().is_none() {
        return Ok(());
    }
    mark.write(sys)
}

/// A partition or format stage has made NEW's disks anew, with TREE the file
/// systems too: the files of a tree that was on them go.
///
/// - One of the disks is that tree's by its numbers: the tree is gone, and
///   nothing is owed to it.
/// - One is by its name alone: the files go too, but the mark keeps that they
///   did (`Mark::lost`), unless NEW may be that restore, with a new tree.
/// - One only may be, under another name: the files stay, and the mark has what
///   `begins` wrote.
///
/// Returned is what to say of the files that went, where they matter: they have
/// gone by then, while `take` says it first.
pub(crate) fn made_anew(new: &Restore, tree: bool, sys: &Sys) -> Result<Option<String>, String> {
    // autorewritten
    let mut mark = Mark::read(sys);
    // OF's tree is gone, or is or may be NEW's, in which nothing is changed yet.
    let no_matter = |of: &Restore| of.surely_shares(new) || (tree && of.same(new) != Same::No);
    mark.lost.retain(|lost| !no_matter(&lost.of));
    let Some(of) = mark.of.take_if(|of| of.shares(new) == Same::Yes) else {
        mark.write(sys)?;
        return Ok(None);
    };
    let had = there(sys);
    let what = had.join(", ");
    let why = if of.surely_shares(new) {
        "went with the tree it was of"
    } else {
        "is discarded: the disk made anew has that one's name, \
         and no serial number or WWID of its own to tell whether it is that one"
    };
    let note = format!("note: what {RUN_DIR} had for the boot stage of {of} {why}: {what}");
    let mut lost = mark.lost;
    if matters(&had) && !no_matter(&of) {
        lost.push(Lost {
            of,
            what,
            said: false,
        });
    }
    let then = Mark {
        lost,
        ..Mark::default()
    };
    Mark::clear(sys, &then)?;
    Ok(matters(&had).then_some(note))
}

/// The place is NEW's from here: as its boot stage begins, or, with a new tree
/// of its own (ANEW), once its restore stage's copy has ended.  What is there of
/// another restore goes.  What is NEW's own stays for the boot stage, but not
/// with ANEW, nor the atimes where the tree was mounted elsewhere.
///
/// SAY gets each thing there is to say, and whether it is a warning, before
/// anything of it is done.
pub(crate) fn take(
    new: &Restore,
    anew: bool,
    sys: &Sys,
    say: &mut dyn FnMut(String, bool),
) -> Result<(), String> {
    // autorewritten
    let mark = Mark::read(sys);
    let had = there(sys);
    let same = files_are_of(new, &mark);
    let mut then = Mark {
        of: Some(new.clone()),
        lost: say_lost(mark.lost, mark.clearing, new, anew, say),
        ..Mark::default()
    };
    match same {
        // What a kill left of them is no one's; what it cost another restore,
        // `say_lost` has said again.
        _ if mark.clearing => {}
        // They are of its old tree: the new one has no use for them.
        Same::Yes if anew => {}
        Same::Yes => {
            then.since = mark.since.filter(|_| !had.is_empty());
            if let Some(stage) = &then.since {
                say_unended(stage, &had, say);
            }
            let was = mark.of.map(|of| of.tree).unwrap_or_default();
            if was != new.tree && had.contains(&ATIMES) {
                drop_atimes(&was, &new.tree, sys, say)?;
            }
            return then.write(sys);
        }
        Same::Maybe | Same::No => then.lost.extend(say_discarded(mark.of, same, &had, say)),
    }
    Mark::clear(sys, &then)
}

/// Whether the files are NEW's by MARK: they may be, where it doesn't say whose
/// they are.
fn files_are_of(new: &Restore, mark: &Mark) -> Same {
    mark.of.as_ref().map_or(Same::Maybe, |of| of.same(new))
}

/// Says what of LOST, the mark's, was of NEW or may have been.  With CLEARING, a
/// run was killed as it discarded files: what was lost of others is said again.
///
/// Returned is what the mark still has to keep: all but NEW's own.  With ANEW
/// what may be NEW's is forgotten too, and neither is said: nothing in its new
/// tree is changed.
fn say_lost(
    lost: Vec<Lost>,
    clearing: bool,
    new: &Restore,
    anew: bool,
    say: &mut dyn FnMut(String, bool),
) -> Vec<Lost> {
    // autorewritten
    let mut left = Vec::new();
    for mut entry in lost {
        match entry.of.same(new) {
            Same::No => {
                if clearing {
                    let again = discarded(Some(&entry.of), Same::No, &entry.what, true);
                    say(again, true);
                }
                left.push(entry);
            }
            Same::Yes | Same::Maybe if anew => {}
            Same::Yes => say(own_lost(&entry, new), true),
            // It stays for the restore that it may be of instead; here, once is
            // enough.
            Same::Maybe => {
                if !entry.said {
                    say(own_lost(&entry, new), true);
                    entry.said = true;
                }
                left.push(entry);
            }
        }
    }
    left
}

/// What NEW's boot stage says of LOST, which was of NEW or of one that may be it.
fn own_lost(lost: &Lost, new: &Restore) -> String {
    // autorewritten
    let whose = if lost.of.surely_shares(new) {
        "this restore".to_string()
    } else {
        format!("what may be this restore ({})", lost.of)
    };
    format!(
        "warning: an earlier boot stage of {whose} stopped, and what it had kept is gone, \
         discarded for another restore or as the disk was made anew: {}; \
         what it changed of them stays changed in this tree, if it is that one's: {}",
        lost.what,
        puts_right(&lost.what)
    )
}

/// Says that HAD, this restore's own files, are used, though they may be of an
/// earlier tree: the partition or format stage STAGE began after they were kept,
/// and didn't end.
fn say_unended(stage: &str, had: &[&str], say: &mut dyn FnMut(String, bool)) {
    // autorewritten
    let warns = matters(had);
    let text = format!(
        "{}: a {stage} stage began on this restore's disks \
         after an earlier boot stage had kept {}, and didn't end: \
         whether the tree is still the one they are of can't be told, and they are used; \
         if the tree was made anew since by hand, they are the earlier one's",
        how_said(warns),
        had.join(", ")
    );
    say(text, warns);
}

/// Says and discards the atimes, which have full paths: they were listed with
/// the tree at WAS, and it is at NOW.  The boot stage lists them again.
fn drop_atimes(
    was: &str,
    now: &str,
    sys: &Sys,
    say: &mut dyn FnMut(String, bool),
) -> Result<(), String> {
    // autorewritten
    let text = format!(
        "note: {ATIMES} were listed with the tree at {was}: \
         discarded, and listed again as they are now at {now}"
    );
    say(text, false);
    for (what, paths) in groups() {
        if what == ATIMES {
            remove(sys, &paths)?;
        }
    }
    Ok(())
}

/// Says that HAD, if anything, is discarded.  It was kept for the restore OF,
/// which is not the one that begins, or may be (SAME).  Returned is what the mark
/// keeps of it, where it matters to OF.
fn say_discarded(
    of: Option<Restore>,
    same: Same,
    had: &[&str],
    say: &mut dyn FnMut(String, bool),
) -> Option<Lost> {
    // autorewritten
    if had.is_empty() {
        return None;
    }
    let (what, warns) = (had.join(", "), matters(had));
    say(discarded(of.as_ref(), same, &what, warns), warns);
    let of = of.filter(|_| warns)?;
    Some(Lost {
        of,
        what,
        said: same == Same::Maybe,
    })
}

/// How a message begins, by whether it WARNS.
fn how_said(warns: bool) -> &'static str {
    if warns { "warning" } else { "note" }
}

/// What puts right in the tree what a boot stage changed of WHAT, whose files
/// are gone.  Neither archiver takes a `SELinux` label off a file that is there.
fn puts_right(what: &str) -> String {
    let but = if what.contains(NO_LABEL) {
        " (but a SELinux label that it gave a file of /boot or /etc/kernel which had none stays, \
         unless the file systems are made anew first)"
    } else {
        ""
    };
    format!("--only restore, then --only boot, puts that right{but}")
}

/// What to say when WHAT is discarded, kept for the restore OF (None: nothing
/// tells whose), which is not the one that begins, or may be (SAME).  WARNS: it
/// matters to OF.
fn discarded(of: Option<&Restore>, same: Same, what: &str, warns: bool) -> String {
    // autorewritten
    let whose = match (of, same) {
        (None, _) => "a restore that can't be told, maybe this one".to_string(),
        (Some(of), Same::Maybe) => format!(
            "a restore that may be this very one, its disk under another name now, \
             with no serial number or WWID of its own to tell ({of})"
        ),
        (Some(of), _) => format!("another restore ({of})"),
    };
    let cost = match same {
        _ if !warns => String::new(),
        Same::Maybe => format!(
            "; if it was this one, what its earlier boot stage changed of them \
             stays changed in this tree: {}",
            puts_right(what)
        ),
        _ => "; if that one's boot stage is run again, \
              it can't put back what an earlier run of it changed of them"
            .to_string(),
    };
    format!(
        "{}: what {RUN_DIR} had for the boot stage of {whose} is discarded: {what}{cost}",
        how_said(warns)
    )
}

/// What to tell who runs NEW's printed boot stage by hand, whose commands don't
/// ask whose the files are.  Where they are another restore's: to remove them
/// first.  Where nothing tells whose: when to, for they may be NEW's own, and
/// the only good copy.
pub(crate) fn by_hand(new: &Restore, sys: &Sys) -> Option<String> {
    // autorewritten
    let mark = Mark::read(sys);
    let same = files_are_of(new, &mark);
    if same == Same::Yes && !mark.clearing {
        return None;
    }
    let paths: Vec<String> = groups()
        .into_iter()
        .flat_map(|(_, paths)| paths)
        .filter(|path| std::fs::symlink_metadata(sys.p(path)).is_ok())
        .collect();
    if paths.is_empty() {
        return None;
    }
    let paths = paths.join(" ");
    Some(match mark.of {
        // (The mark goes too: what is there later may be these commands' own.)
        Some(of) if same == Same::No && !mark.clearing => format!(
            "these commands run by hand would use what an earlier boot stage of another restore \
             ({of}) kept (load --commit removes it): \
             before their first run, not one after they stopped, run rm -rf {paths} {}",
            marker()
        ),
        _ => format!(
            "{RUN_DIR} has what an earlier boot stage kept, which these commands run by hand use, \
             and whose it is can't be told: it may be this restore's own, \
             and the only good copy, which must stay; \
             only if another system was restored in this session, first run rm -rf {paths}"
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blockdev::BlockDev;
    use crate::load::target::TargetDisk;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    // The groups' names, as they are said.
    const LVM: &str = "LVM's devices file";
    const GRUB: &str = "the metadata of GRUB's files";
    const LABELS: &str = "which files of /boot and /etc/kernel had no SELinux label";
    const EASYOS: &str = "the times of EasyOS's running flags";
    const SLACKWARE: &str = "Slackware's library cache and initrd tree";
    const FALLBACK: &str = "that the fallback loader was a copy of GRUB";
    const HEALTH: &str = "health-checker's state file";
    const TIMES: &str = "the files' atimes";

    /// What it costs another restore that its files are discarded.
    const COST: &str = "; if that one's boot stage is run again, \
         it can't put back what an earlier run of it changed of them";
    /// What puts it right.
    const PUTS_RIGHT: &str = "--only restore, then --only boot, puts that right";

    /// no-label's list, without a path and with one.
    const NO_PATH: &str = "bko-holt no-label 2 0\0";
    const ONE_PATH: &str = "bko-holt no-label 2 1\0/boot\0";

    // --- restores ------------------------------------------------------------

    /// A disk (source, target, whether its ID is sure, ID).
    type D<'a> = (&'a str, &'a str, bool, &'a str);

    /// HOST's restore onto DISKS, with its tree at TREE.
    fn restore(host: &str, disks: &[D<'_>], tree: &str) -> Restore {
        // autorewritten
        let disk = |&(src, name, sure, id): &D<'_>| Disk {
            src: src.into(),
            name: name.into(),
            sure,
            id: id.into(),
        };
        Restore {
            layout: format!("{host} 2026"),
            disks: disks.iter().map(disk).collect(),
            tree: tree.into(),
        }
    }

    /// HOST's restore onto vdb, whose serial number is S1.
    fn by_id(host: &str) -> Restore {
        restore(host, &[("vda", "vdb", true, "S1")], "/mnt")
    }

    /// HOST's restore onto the disk NAME, which has no number of its own.
    fn by_name(host: &str, name: &str) -> Restore {
        restore(host, &[("vda", name, false, "S0")], "/mnt")
    }

    /// R with its tree at TREE.
    fn at(tree: &str, r: Restore) -> Restore {
        Restore {
            tree: tree.into(),
            ..r
        }
    }

    // --- marks ---------------------------------------------------------------

    /// The files are OF's.
    fn mark_of(of: &Restore) -> Mark {
        Mark {
            of: Some(of.clone()),
            ..Mark::default()
        }
    }

    /// MARK, and STAGE has begun since.
    fn since(stage: &str, mark: Mark) -> Mark {
        Mark {
            since: Some(stage.into()),
            ..mark
        }
    }

    /// MARK, while the files are being removed.
    fn clearing(mark: Mark) -> Mark {
        Mark {
            clearing: true,
            ..mark
        }
    }

    /// MARK, and what was discarded.
    fn with_lost(lost: &[Lost], mark: Mark) -> Mark {
        Mark {
            lost: lost.to_vec(),
            ..mark
        }
    }

    /// WHAT was discarded of OF; SAID, by a boot stage that may have been its.
    fn lost(of: &Restore, what: &str, said: bool) -> Lost {
        Lost {
            of: of.clone(),
            what: what.into(),
            said,
        }
    }

    // --- RUN_DIR -------------------------------------------------------------

    /// A `RUN_DIR` of the test's own.
    struct Place {
        t: Tree,
        sys: Sys,
    }

    /// The path of NAME in `RUN_DIR`.
    fn path(name: &str) -> String {
        format!("{RUN_DIR}/{name}")
    }

    impl Place {
        /// With MARK, unless it says nothing, and the files NAMES.
        fn new(mark: &Mark, names: &[&str]) -> Self {
            // autorewritten
            let t = Tree::new("load-kept");
            t.dir(RUN_DIR);
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let place = Self { t, sys };
            if *mark != Mark::default() {
                place.put("kept.for", &mark.text());
            }
            for name in names {
                place.put(name, "x");
            }
            place
        }

        /// A file NAME with TEXT in it.
        fn put(&self, name: &str, text: &str) {
            self.t.file(&path(name), text);
        }

        /// The names in `RUN_DIR`, sorted, but the mark's.
        fn names(&self) -> Vec<String> {
            let entries = std::fs::read_dir(self.t.p(RUN_DIR)).unwrap();
            let mut names: Vec<String> = entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|name| name != "kept.for")
                .collect();
            names.sort();
            names
        }

        /// The mark's text as it is.
        fn mark_text(&self) -> Option<String> {
            std::fs::read_to_string(self.t.p(&path("kept.for"))).ok()
        }

        /// The mark is MARK, or no file where that says nothing; beside it are
        /// NAMES.
        fn assert_has(&self, mark: &Mark, names: &[&str], case: &str) {
            let text = (*mark != Mark::default()).then(|| mark.text());
            assert_eq!(self.mark_text(), text, "{case}: the mark");
            assert_eq!(self.names(), names, "{case}: the files");
        }

        /// Puts at NAME a directory that can't be removed, whoever runs this: the
        /// .new name that it has to get first is taken.  (So NAME is a path whose
        /// .new name isn't removed before it.)  What a removal says of it.
        ///
        /// What is there when it has failed is what a kill there leaves.  Of the
        /// groups' files, `lvm-devices.parent` is the first to go, and
        /// `atimes.before.gz` is in the last group.
        fn jam(&self, name: &str) -> String {
            self.put(&format!("{name}/of"), "x");
            self.put(&format!("{name}.new/taken"), "x");
            let (from, to) = (
                self.t.p(&path(name)),
                self.t.p(&path(&format!("{name}.new"))),
            );
            let why = std::fs::rename(from, to).unwrap_err();
            format!("{}: {why}", path(name))
        }

        /// Puts a directory where a new mark is made, so that none can be written.
        /// What `Mark::write` says then.
        fn no_mark(&self) -> String {
            self.t.dir(&path("kept.for.new"));
            let at = self.t.p(&path("kept.for.new"));
            format!("{}: not a regular file", at.display())
        }

        /// `take`, and all that it says.  Each thing is said before anything at
        /// all is changed.
        fn take(&self, new: &Restore, anew: bool) -> (Vec<(String, bool)>, Result<(), String>) {
            let before = (self.mark_text(), self.names());
            let mut said = Vec::new();
            let result = take(new, anew, &self.sys, &mut |text, warns| {
                assert_eq!((self.mark_text(), self.names()), before, "before: {text}");
                said.push((text, warns));
            });
            (said, result)
        }
    }

    // --- A: the files kept ---------------------------------------------------

    /// All paths, in the order in which they are removed: what tells that a copy
    /// is whole goes before the copy, and a directory's .new name before it.
    #[test]
    fn the_groups_and_their_order() {
        // autorewritten
        let want: [(&str, &[&str]); 8] = [
            (
                LVM,
                &[
                    "lvm-devices.parent",
                    "lvm-devices.parent.new",
                    "lvm-devices.new",
                    "lvm-devices",
                ],
            ),
            (GRUB, &["grub-meta.new", "grub-meta"]),
            (LABELS, &["no-label.new", "no-label.done", "no-label"]),
            (
                EASYOS,
                &[
                    "easyos-wkgdir-times",
                    "easyos-xloaded-times",
                    "easyos-xloaded-times.new",
                ],
            ),
            (SLACKWARE, &["slackware-initrd.new", "slackware-initrd"]),
            (FALLBACK, &["fallback-is-grub"]),
            (HEALTH, &["health-check.state.new", "health-check.state"]),
            (
                TIMES,
                &[
                    "atimes.before.gz",
                    "atimes.before.gz.part",
                    "atimes.before.dev.gz",
                    "atimes.before.dev.gz.part",
                    "atimes.before.run.gz",
                    "atimes.before.run.gz.part",
                ],
            ),
        ];
        let want = want.map(|(what, names)| (what, names.iter().map(|n| path(n)).collect()));
        assert_eq!(groups(), want);
        assert_eq!((NO_LABEL, ATIMES), (LABELS, TIMES));
        assert_eq!(marker(), path("kept.for"));
        assert_eq!(fallback_is_grub(), path("fallback-is-grub"));
        assert_eq!(health_check(), path("health-check.state"));
    }

    #[test]
    fn a_fallback_written_forgets_only_the_old_one() {
        let mark = mark_of(&by_id("a"));
        let place = Place::new(&mark, &["fallback-is-grub", "grub-meta"]);
        for _ in 0..2 {
            assert_eq!(fallback_written(&place.sys), Ok(()));
            place.assert_has(&mark, &["grub-meta"], "");
        }
        let why = place.jam("fallback-is-grub");
        assert_eq!(fallback_written(&place.sys), Err(why));
    }

    // --- B: whose they are ---------------------------------------------------

    /// A disk is told by its ID; by its name too where another has the same ID,
    /// or it has none.
    #[test]
    fn which_disk_is_the_same() {
        // autorewritten
        #[rustfmt::skip]
        let cases = [
            ("a number", ("vdb", true, "S1"), ("vdb", true, "S1"), Same::Yes, true),
            ("another name now", ("vdb", true, "S1"), ("vdc", true, "S1"), Same::Yes, true),
            ("another number", ("vdb", true, "S1"), ("vdb", true, "S2"), Same::No, false),
            ("a name alone", ("vdb", false, ""), ("vdb", false, ""), Same::Yes, false),
            ("two names", ("vdb", false, ""), ("vdc", false, ""), Same::Maybe, false),
            ("another size", ("vdb", false, "5"), ("vdb", false, "6"), Same::No, false),
            ("a twin since", ("vdb", true, "S1"), ("vdc", false, "S1"), Same::Maybe, false),
            ("a twin, one name", ("vdb", false, "S1"), ("vdb", true, "S1"), Same::Yes, false),
        ];
        for (case, a, b, same, surely) in cases {
            let one = |(name, sure, id)| restore("a", &[("vda", name, sure, id)], "/mnt");
            let (a, b) = (one(a), one(b));
            for (a, b) in [(&a, &b), (&b, &a)] {
                assert_eq!(a.disks[0].same(&b.disks[0]), same, "{case}");
                assert_eq!(a.same(b), same, "{case}: same");
                assert_eq!(a.shares(b), same, "{case}: shares");
                assert_eq!(a.surely_shares(b), surely, "{case}: surely_shares");
            }
        }
    }

    /// A restore is the same with all its disks; one shared disk is enough for
    /// its tree to be harmed.
    #[test]
    fn which_restore_is_the_same() {
        // autorewritten
        const X: D<'_> = ("vda", "x", true, "X");
        const Y: D<'_> = ("vdb", "y", true, "Y");
        // One known by its name alone, and under another.
        const Q: D<'_> = ("vdb", "q", false, "");
        const Q2: D<'_> = ("vdb", "q2", false, "");
        type Case<'a> = (&'a str, &'a [D<'a>], &'a [D<'a>], Same, Same, bool);
        let swapped: [D<'_>; 2] = [("vda", "y", true, "Y"), ("vdb", "x", true, "X")];
        let elsewhere: [D<'_>; 2] = [("vda", "v", true, "V"), ("vdb", "w", true, "W")];
        let other_src: [D<'_>; 2] = [("vda", "x", true, "X"), ("vdc", "y", true, "Y")];
        let (yes, maybe, no) = (Same::Yes, Same::Maybe, Same::No);
        #[rustfmt::skip]
        let cases: [Case<'_>; 11] = [
            ("both", &[X, Y], &[X, Y], yes, yes, true),
            ("in another order", &[X, Y], &[Y, X], yes, yes, true),
            ("the other way round", &[X, Y], &swapped, no, yes, true),
            ("the first of two", &[X, Y], &[X], no, yes, true),
            ("the second of two", &[X, Y], &[Y], no, yes, true),
            ("another source disk", &[X, Y], &other_src, no, yes, true),
            ("other disks", &[X, Y], &elsewhere, no, no, false),
            ("one sure, one maybe", &[X, Q], &[X, Q2], maybe, yes, true),
            ("one maybe, one not", &[Q, X], &[Q2, ("vda", "x", true, "V")], no, maybe, false),
            ("maybe before yes", &[Q, X], &[Q2, X], maybe, yes, true),
            ("no disk", &[], &[], yes, no, false),
        ];
        for (case, a, b, same, shares, surely) in cases {
            let (a, b) = (restore("a", a, "/mnt"), restore("a", b, "/elsewhere"));
            for (a, b) in [(&a, &b), (&b, &a)] {
                assert_eq!(a.same(b), same, "{case}: same");
                assert_eq!(a.shares(b), shares, "{case}: shares");
                assert_eq!(a.surely_shares(b), surely, "{case}: surely_shares");
            }
        }
        let (a, b) = (by_id("a"), by_id("b"));
        assert_eq!((a.same(&b), a.shares(&b)), (Same::No, Same::Yes));
        assert!(a.surely_shares(&b));
    }

    /// The host and dump time, and each target's size and numbers: sure where it
    /// has one that no other disk has.
    #[test]
    fn the_restore_of_a_plan() {
        // autorewritten
        let t = Tree::new("load-kept-of");
        let disk = |name: &str, size_bytes: u64, serial: &str, wwid: &str| {
            // Linux reads sysfs, the others go by the scan.
            for (file, text) in [("serial", serial), ("wwid", wwid)] {
                if !text.is_empty() {
                    t.file(&format!("/sys/block/{name}/{file}"), format!("{text}\n"));
                }
            }
            let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
            TargetDisk {
                b: BlockDev {
                    name: name.into(),
                    size_bytes,
                    serial: some(serial),
                    wwid: some(wwid),
                    ..BlockDev::default()
                },
                parts: vec![],
                table: None,
                signatures: vec![],
                uuids: vec![],
                in_use: vec![],
                hard_use: vec![],
                boot_medium: false,
                holds_root: false,
                use_unknown: None,
                unread: None,
                mounted: vec![],
            }
        };
        let system = System {
            disks: vec![
                disk("sda", 5, "S\n1", "W 1"),
                disk("sdb", 6, "", ""),
                disk("sdc", 7, "T", ""),
                disk("sdd", 7, "T", ""),
            ],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        let pairs = [
            ("vdb", "sda"),
            ("vda", "sdb"),
            ("vdc", "sdc"),
            ("vdd", "gone"),
        ];
        let mapping = Mapping {
            pairs: pairs.map(|(src, tgt)| (src.into(), tgt.into())).into(),
            ..Mapping::default()
        };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let of = |dump: &str| {
            let layout = Layout {
                v: crate::json::parse(dump).unwrap(),
                disks: vec![],
            };
            Restore::of(&layout, &mapping, &system, "/mnt/t", &sys)
        };
        let want = Restore {
            layout: "deb13 2026-01-01T00:00:00Z".into(),
            ..restore(
                "",
                &[
                    ("vdb", "sda", true, "size=5 serial=S 1 wwid=W 1"),
                    ("vda", "sdb", false, "size=6 serial= wwid="),
                    ("vdc", "sdc", false, "size=7 serial=T wwid="),
                    ("vdd", "gone", false, ""),
                ],
                "/mnt/t",
            )
        };
        let dump = r#"{"generated": "2026-01-01T00:00:00Z", "host": {"hostname": "deb13"}}"#;
        assert_eq!(of(dump), want);
        assert_eq!(of("{}").layout, "? -");
    }

    #[test]
    fn a_restore_in_the_mark_and_in_a_message() {
        // autorewritten
        let disks = [
            ("vda", "sdb", true, "size=5 serial=S  1"),
            ("vdb", "sdc", false, ""),
        ];
        let r = restore("a", &disks, "/mnt/a b");
        assert_eq!(
            r.text(),
            "layout a 2026\ntarget vda sdb by-id size=5 serial=S  1\n\
             target vdb sdc by-name \ntree /mnt/a b\n"
        );
        assert_eq!(
            r.to_string(),
            "layout a 2026, target vda sdb, target vdb sdc, tree /mnt/a b"
        );
    }

    // --- C: the mark ---------------------------------------------------------

    /// A mark that says everything, and its text.
    fn full_mark() -> (Mark, &'static str) {
        // autorewritten
        let (a, b) = (by_id("a"), by_name("b", "vdc"));
        let lost = [lost(&b, "x, y", false), lost(&a, "z", true)];
        (
            clearing(since("format", with_lost(&lost, mark_of(&a)))),
            "layout a 2026\ntarget vda vdb by-id S1\ntree /mnt\n\
             since format\n\
             clearing\n\
             lost x, y\nlayout b 2026\ntarget vda vdc by-name S0\ntree /mnt\n\
             lost-said z\nlayout a 2026\ntarget vda vdb by-id S1\ntree /mnt\n\
             end\n",
        )
    }

    /// It reads back as written; one cut short anywhere is none.
    #[test]
    fn the_mark_reads_back() {
        // autorewritten
        let (full, text) = full_mark();
        assert_eq!(full.text(), text);
        assert_eq!(Mark::default().text(), "end\n");
        let a = by_id("a");
        for mark in [
            full,
            Mark::default(),
            mark_of(&a),
            mark_of(&restore("a", &[("vda", "vdb", false, "")], "/mnt/a b")),
            mark_of(&restore("a", &[("vda", "vdb", true, "5  S 1")], "/mnt")),
            since("partition", Mark::default()),
            clearing(Mark::default()),
            with_lost(&[lost(&a, "x", true)], Mark::default()),
        ] {
            let text = mark.text();
            for n in 0..text.len() {
                assert_eq!(Mark::parse(&text[..n]), None, "{n} of {text}");
            }
            assert_eq!(Mark::parse(&text), Some(mark), "{text}");
        }
    }

    #[test]
    fn what_is_no_mark() {
        // autorewritten
        const TREE: &str = "tree /mnt\n";
        #[rustfmt::skip]
        let cases = [
            ("another word", "layout a\ntree /mnt\nowner b\n".into()),
            ("a word alone", "layout a\ntree /mnt\nsince\n".into()),
            ("an empty line", "\n".into()),
            ("more after clearing", "clearing now\n".into()),
            ("ended twice", "end\n".into()),
            ("no tree", "layout a\n".into()),
            ("another line in a restore", format!("layout a\nsince format\n{TREE}")),
            ("a target alone", format!("target vda vdb by-id S1\n{TREE}")),
            // An older bko-holt's.
            ("a target without an ID", format!("layout a\ntarget vda vdb\n{TREE}")),
            ("a target cut short", format!("layout a\ntarget vda vdb by-id\n{TREE}")),
            ("known another way", format!("layout a\ntarget vda vdb by-luck S1\n{TREE}")),
            ("lost, of nobody", "lost x\n".into()),
            ("lost, of no layout", format!("lost x\n{TREE}")),
        ];
        for (case, text) in cases {
            assert_eq!(Mark::parse(&format!("{text}end\n")), None, "{case}");
        }
    }

    #[test]
    fn the_marks_file() {
        // autorewritten
        let (full, text) = full_mark();
        let place = Place::new(&Mark::default(), &[]);
        assert_eq!(Mark::read(&place.sys), Mark::default());
        // Over what a kill left under the .new name, longer than the mark.
        place.put("kept.for.new", &"x".repeat(2 * text.len()));
        assert_eq!(full.write(&place.sys), Ok(()));
        assert_eq!(place.mark_text().as_deref(), Some(text));
        assert_eq!(place.names(), [""; 0]);
        assert_eq!(Mark::read(&place.sys), full);
        // One that says nothing is no file, and needs none to be there.
        for _ in 0..2 {
            assert_eq!(Mark::default().write(&place.sys), Ok(()));
            place.assert_has(&Mark::default(), &[], "nothing to say");
        }
        place.put("kept.for", text.strip_suffix("end\n").unwrap());
        assert_eq!(Mark::read(&place.sys), Mark::default(), "torn");
    }

    /// The mark is made under another name: where that can't be written, the old
    /// one is whole.
    #[test]
    fn a_mark_that_cant_be_written() {
        // autorewritten
        let (old, new) = (mark_of(&by_id("a")), mark_of(&by_id("b")));
        let place = Place::new(&old, &[]);
        let why = place.no_mark();
        assert_eq!(new.write(&place.sys), Err(why));
        place.assert_has(&old, &["kept.for.new"], "no .new");

        let place = Place::new(&Mark::default(), &["file"]);
        place.t.dir(&path("kept.for"));
        let (file, mark) = (place.t.p(&path("file")), place.t.p(&path("kept.for")));
        let why = std::fs::rename(file, mark).unwrap_err();
        assert_eq!(
            new.write(&place.sys),
            Err(format!("{}: {why}", path("kept.for")))
        );

        // One that says nothing, where the old one can't go.
        let t = Tree::new("load-kept-file");
        t.file(RUN_DIR, "x");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let why = std::fs::remove_file(t.p(&path("kept.for"))).unwrap_err();
        let gone = Mark::default().write(&sys);
        assert_eq!(gone, Err(format!("{}: {why}", path("kept.for"))));
    }

    /// Every file goes, if one of them is to be gone; what of a group isn't made
    /// yet, alone, stays.
    #[test]
    fn a_place_cleared() {
        // autorewritten
        let (before, then) = (mark_of(&by_id("a")), mark_of(&by_id("b")));
        let all: Vec<String> = groups().into_iter().flat_map(|g| g.1).collect();
        let all: Vec<&str> = all.iter().map(|p| &p[RUN_DIR.len() + 1..]).collect();
        let unmade = [
            "health-check.state.new",
            "no-label.new",
            "slackware-initrd.new",
        ];
        #[rustfmt::skip]
        let cases: [(&str, &[&str], &[&str]); 5] = [
            ("all", &all, &[]),
            ("one and unmade ones", &[&unmade[..], &["grub-meta"]].concat(), &[]),
            ("a list done and unmade ones", &[&unmade[..], &["no-label.done"]].concat(), &[]),
            ("unmade ones", &unmade, &unmade),
            ("none", &[], &[]),
        ];
        for (case, names, left) in cases {
            let place = Place::new(&before, &[names, &["another"]].concat());
            assert_eq!(Mark::clear(&place.sys, &then), Ok(()), "{case}");
            place.assert_has(&then, &[&["another"], left].concat(), case);
        }
        let place = Place::new(&before, &["no-label.new"]);
        place.put("no-label", NO_PATH);
        assert_eq!(Mark::clear(&place.sys, &Mark::default()), Ok(()));
        place.assert_has(&Mark::default(), &[], "a list without a path");
    }

    /// Killed while it removes them: the mark says so by then.
    #[test]
    fn a_place_half_cleared_is_no_ones() {
        // autorewritten
        let then = with_lost(&[lost(&by_id("a"), "x", false)], mark_of(&by_id("b")));
        let place = Place::new(
            &mark_of(&by_id("a")),
            &["lvm-devices", "health-check.state"],
        );
        let why = place.jam("atimes.before.gz");
        assert_eq!(Mark::clear(&place.sys, &then), Err(why));
        let left = ["atimes.before.gz", "atimes.before.gz.new"];
        place.assert_has(&clearing(then.clone()), &left, "at the last one");

        let place = Place::new(&mark_of(&by_id("a")), &["grub-meta"]);
        let why = place.jam("lvm-devices.parent");
        // (That .new name is a group's too, but goes only after it.)
        assert_eq!(Mark::clear(&place.sys, &then), Err(why));
        let left = ["grub-meta", "lvm-devices.parent", "lvm-devices.parent.new"];
        place.assert_has(&clearing(then.clone()), &left, "at the first one");

        // Nothing goes before the mark says so.
        let (before, files) = (mark_of(&by_id("a")), ["grub-meta", "kept.for.new"]);
        let place = Place::new(&before, &files[..1]);
        let why = place.no_mark();
        assert_eq!(Mark::clear(&place.sys, &then), Err(why));
        place.assert_has(&before, &files, "no mark");
    }

    // --- D: what is there, and the partition and format stages ---------------

    /// Each file alone.  What isn't made yet, or is all put back, is no loss.
    #[test]
    fn what_is_there() {
        // autorewritten
        for (what, paths) in groups() {
            for p in paths {
                let name = &p[RUN_DIR.len() + 1..];
                let no_loss = [
                    "slackware-initrd.new",
                    "health-check.state.new",
                    "no-label.new",
                    "no-label.done",
                ];
                let place = Place::new(&Mark::default(), &[name]);
                let want: &[&str] = if no_loss.contains(&name) {
                    &[]
                } else {
                    &[what]
                };
                assert_eq!(there(&place.sys), want, "{name}");
                assert_eq!(
                    no_label_unsaid(&place.sys),
                    name == "no-label.done",
                    "{name}"
                );
            }
        }
        let place = Place::new(&mark_of(&by_id("a")), &["atimes.before.gz", "another"]);
        place.t.dir(&path("lvm-devices"));
        place.t.symlink(&path("grub-meta"), "/nowhere");
        assert_eq!(there(&place.sys), [LVM, GRUB, TIMES]);
    }

    /// no-label's list counts, unless it is whole and has no path.
    #[test]
    fn what_no_label_has() {
        // autorewritten
        for (case, list, counts) in [
            ("a path", ONE_PATH, true),
            ("no path", NO_PATH, false),
            ("cut short", "bko-holt no-label 2 0", true),
            ("empty", "", true),
        ] {
            // The group beside it counts whatever the list has.
            let place = Place::new(&Mark::default(), &["grub-meta"]);
            assert!(!no_label_unsaid(&place.sys));
            place.put("no-label", list);
            let want: &[&str] = if counts { &[GRUB, LABELS] } else { &[GRUB] };
            assert_eq!(there(&place.sys), want, "{case}");
            assert_eq!(no_label_unsaid(&place.sys), !counts, "{case}");
        }
        let place = Place::new(&Mark::default(), &[]);
        place.t.symlink(&path("no-label.done"), "/nowhere");
        assert!(no_label_unsaid(&place.sys), "a dangling link");
        // A list with a path beside it counts all the same.
        place.put("no-label", ONE_PATH);
        assert_eq!(there(&place.sys), [LABELS]);
        assert!(no_label_unsaid(&place.sys), "both");
    }

    /// Files, links (not what they lead to) and directories with all in them.
    #[test]
    fn what_is_removed() {
        // autorewritten
        let place = Place::new(
            &Mark::default(),
            &["file", "stays", "dir/a/b", "made.new/a"],
        );
        place.t.symlink(&path("dangling"), "/nowhere");
        std::os::unix::fs::symlink("elsewhere", place.t.p(&path("link"))).unwrap();
        place.put("elsewhere/a", "x");
        let names = ["missing", "file", "dangling", "link", "dir", "made.new"];
        // One that has a .new name already goes under that: this isn't in its way.
        place.put("made.new.new/a", "x");
        assert_eq!(remove(&place.sys, &names.map(path)), Ok(()));
        assert_eq!(place.names(), ["elsewhere", "made.new.new", "stays"]);
        assert!(place.t.p(&path("elsewhere/a")).exists());
    }

    /// A directory gets its .new name before anything in it is removed, and the
    /// first one that can't go ends it.
    #[test]
    fn a_directory_goes_under_its_new_name() {
        // autorewritten
        let place = Place::new(&Mark::default(), &["before", "after"]);
        let why = place.jam("dir");
        assert_eq!(
            remove(&place.sys, &["before", "dir", "after"].map(path)),
            Err(why)
        );
        assert_eq!(place.names(), ["after", "dir", "dir.new"]);
        assert!(place.t.p(&path("dir/of")).exists());
        // In the order of `groups`.
        assert_eq!(remove(&place.sys, &["dir.new", "dir"].map(path)), Ok(()));
        assert_eq!(place.names(), ["after"]);
    }

    #[test]
    fn atimes_alone_dont_matter() {
        // autorewritten
        for (what, want) in [
            (&[][..], false),
            (&[ATIMES], false),
            (&[LVM], true),
            (&[LVM, ATIMES], true),
            (&[ATIMES, LVM], true),
        ] {
            assert_eq!(matters(what), want, "{what:?}");
        }
    }

    /// A stage that begins on the disks is in the mark, once, where there is
    /// something of a tree that may be on them.
    #[test]
    fn a_stage_that_begins() {
        // autorewritten
        let (id, name) = (by_id("a"), by_name("a", "vdb"));
        let gone = [lost(&by_id("c"), "x", false)];
        let file = &["grub-meta"][..];
        #[rustfmt::skip]
        let cases = [
            ("the same disk", mark_of(&id), file, by_id("b"), true),
            ("with something lost", with_lost(&gone, mark_of(&id)), file, by_id("a"), true),
            ("maybe the same", mark_of(&name), file, by_name("b", "vdc"), true),
            ("another disk", mark_of(&id), file, by_name("a", "vdb"), false),
            ("begun before", since("partition", mark_of(&id)), file, by_id("b"), false),
            ("nothing there", mark_of(&id), &["no-label.done"], by_id("b"), false),
            ("nobody's", with_lost(&gone, Mark::default()), file, by_id("b"), false),
            ("no mark", Mark::default(), file, by_id("b"), false),
        ];
        for (case, mark, files, new, only_now) in cases {
            let place = Place::new(&mark, files);
            assert_eq!(begins("format", &new, &place.sys), Ok(only_now), "{case}");
            let then = if only_now {
                since("format", mark)
            } else {
                mark
            };
            place.assert_has(&then, files, case);
        }
        let place = Place::new(&mark_of(&id), &["grub-meta"]);
        let why = place.no_mark();
        assert_eq!(begins("format", &id, &place.sys), Err(why));
    }

    #[test]
    fn a_stage_that_changed_nothing() {
        // autorewritten
        let (full, _) = full_mark();
        for (case, mark) in [
            ("all else stays", full),
            ("nothing else", since("format", Mark::default())),
        ] {
            let place = Place::new(&mark, &["grub-meta"]);
            assert_eq!(not_begun(&place.sys), Ok(()), "{case}");
            let then = Mark {
                since: None,
                ..mark
            };
            place.assert_has(&then, &["grub-meta"], case);
        }
        // Without one the file isn't touched, whatever is in it.
        for text in ["clearing\nlayout a\ntree /mnt\nend\n", "torn"] {
            let place = Place::new(&Mark::default(), &[]);
            place.put("kept.for", text);
            assert_eq!(not_begun(&place.sys), Ok(()));
            assert_eq!(place.mark_text().as_deref(), Some(text));
        }
        let mark = since("format", mark_of(&by_id("a")));
        let place = Place::new(&mark, &[]);
        let why = place.no_mark();
        assert_eq!(not_begun(&place.sys), Err(why));
        place.assert_has(&mark, &["kept.for.new"], "no mark");
    }

    /// A file of a group that matters, and one of the atimes.
    const GRUB_AND_TIMES: [&str; 2] = ["atimes.before.gz", "grub-meta"];

    /// What `made_anew` says of GRUB's metadata and the atimes, kept for OF.
    fn note_of(of: &Restore, why: &str) -> String {
        format!("note: what {RUN_DIR} had for the boot stage of {of} {why}: {GRUB}, {TIMES}")
    }

    /// Why they went: the disk is told by its numbers, or by its name alone.
    const WENT: &str = "went with the tree it was of";
    const DISCARDED: &str = "is discarded: the disk made anew has that one's name, \
         and no serial number or WWID of its own to tell whether it is that one";

    /// The disks made anew are the ones that the files' tree was on: they go.
    #[test]
    fn disks_made_anew_take_their_trees_files() {
        // autorewritten
        let (id, name) = (by_id("a"), by_name("a", "vdb"));
        let owed = |of| {
            with_lost(
                &[lost(of, &format!("{GRUB}, {TIMES}"), false)],
                Mark::default(),
            )
        };
        let nothing = Mark::default();
        #[rustfmt::skip]
        let cases = [
            ("its disk, partitions", &id, by_id("b"), false, WENT, nothing.clone()),
            ("its disk, file systems", &id, by_id("a"), true, WENT, nothing.clone()),
            ("its name", &name, by_name("b", "vdb"), true, DISCARDED, owed(&name)),
            ("its own name, partitions", &name, name.clone(), false, DISCARDED, owed(&name)),
            ("its own name, file systems", &name, name.clone(), true, DISCARDED, nothing),
        ];
        for (case, of, new, tree, why, then) in cases {
            let mark = since("format", mark_of(of));
            let place = Place::new(&mark, &GRUB_AND_TIMES);
            let said = made_anew(&new, tree, &place.sys);
            assert_eq!(said, Ok(Some(note_of(of, why))), "{case}");
            place.assert_has(&then, &[], case);
        }
    }

    /// Nothing is said where nothing that matters goes.
    #[test]
    fn disks_made_anew_and_nothing_to_say() {
        // autorewritten
        let name = by_name("a", "vdb");
        let begun = since("format", mark_of(&name));
        let nothing = Mark::default();
        let times = &["atimes.before.gz"][..];
        #[rustfmt::skip]
        let cases = [
            ("atimes alone", &begun, times, by_name("b", "vdb"), &nothing, &[][..]),
            ("no file", &begun, &[], by_name("b", "vdb"), &nothing, &[]),
            ("maybe another disk", &begun, times, by_name("b", "vdc"), &begun, times),
            ("another disk", &begun, times, by_id("a"), &begun, times),
            ("no mark", &nothing, times, by_id("a"), &nothing, times),
        ];
        for (case, mark, files, new, then, left) in cases {
            let place = Place::new(mark, files);
            assert_eq!(made_anew(&new, true, &place.sys), Ok(None), "{case}");
            place.assert_has(then, left, case);
        }
        let place = Place::new(&nothing, times);
        place.put("kept.for", "torn");
        assert_eq!(made_anew(&name, true, &place.sys), Ok(None));
        place.assert_has(&nothing, times, "a torn mark goes");
    }

    /// What was lost of a tree that is gone, or new, is no matter.
    #[test]
    fn disks_made_anew_settle_what_was_lost() {
        // autorewritten
        let new = restore(
            "a",
            &[("vda", "vdb", true, "S1"), ("vdb", "vdc", false, "S0")],
            "/mnt",
        );
        // The same but for the numbers, and with a disk under another name.
        let own = |name| {
            restore(
                "a",
                &[("vda", "vdb", false, "S1"), ("vdb", name, false, "S0")],
                "/mnt",
            )
        };
        let all = [
            lost(&by_id("b"), "surely on it", false),
            lost(&own("vdc"), "the same", false),
            lost(&own("vdd"), "maybe the same", true),
            lost(&by_name("b", "vdc"), "another's by name", false),
        ];
        // Whose the files are: another disk's.
        let of = mark_of(&restore("c", &[("vda", "vdz", true, "S9")], "/mnt"));
        for (tree, left) in [(false, &all[1..]), (true, &all[3..])] {
            let place = Place::new(&with_lost(&all, of.clone()), &["grub-meta"]);
            assert_eq!(made_anew(&new, tree, &place.sys), Ok(None));
            place.assert_has(
                &with_lost(left, of.clone()),
                &["grub-meta"],
                &format!("{tree}"),
            );
        }
        // Before what goes now.
        let name = by_name("b", "vdc");
        let place = Place::new(&with_lost(&all, mark_of(&name)), &["grub-meta"]);
        let said = made_anew(&by_name("a", "vdc"), true, &place.sys)
            .unwrap()
            .unwrap();
        assert!(said.contains(DISCARDED), "{said}");
        let then = [&all[..], &[lost(&name, GRUB, false)]].concat();
        place.assert_has(&with_lost(&then, Mark::default()), &[], "one more");
    }

    /// Killed as the files go, or stopped before: they aren't said to have gone.
    #[test]
    fn disks_made_anew_and_killed() {
        // autorewritten
        let name = by_name("a", "vdb");
        let place = Place::new(&since("format", mark_of(&name)), &["grub-meta"]);
        let why = place.jam("atimes.before.gz");
        assert_eq!(made_anew(&by_name("b", "vdb"), true, &place.sys), Err(why));
        let gone = [lost(&name, &format!("{GRUB}, {TIMES}"), false)];
        let left = ["atimes.before.gz", "atimes.before.gz.new"];
        place.assert_has(&clearing(with_lost(&gone, Mark::default())), &left, "");

        // No mark, no removal; also where only the mark was to change.
        for (case, of) in [("its disk", by_id("a")), ("another disk", name)] {
            let place = Place::new(&mark_of(&of), &["grub-meta"]);
            let why = place.no_mark();
            assert_eq!(made_anew(&by_id("a"), true, &place.sys), Err(why), "{case}");
            place.assert_has(&mark_of(&of), &["grub-meta", "kept.for.new"], case);
        }
    }

    // --- E: the boot stage and the commands run by hand ----------------------

    /// Whose the files are that are discarded, where no mark tells.
    const NOBODYS: &str = "a restore that can't be told, maybe this one";

    /// The same, where they are OF's.
    fn anothers(of: &Restore) -> String {
        format!("another restore ({of})")
    }

    /// The same, where OF may be the one that begins.
    fn maybe_own(of: &Restore) -> String {
        format!(
            "a restore that may be this very one, its disk under another name now, \
             with no serial number or WWID of its own to tell ({of})"
        )
    }

    /// What it costs the one that begins, if they were its own.
    fn maybe_cost() -> String {
        format!(
            "; if it was this one, what its earlier boot stage changed of them stays changed in \
             this tree: {PUTS_RIGHT}"
        )
    }

    /// What is said where WHAT, kept for WHOSE, is discarded: a warning, if that
    /// has a COST.
    fn discard(whose: &str, what: &str, cost: &str) -> (String, bool) {
        // autorewritten
        let warns = !cost.is_empty();
        let kind = if warns { "warning" } else { "note" };
        (
            format!(
                "{kind}: what {RUN_DIR} had for the boot stage of {whose} is discarded: \
                 {what}{cost}"
            ),
            warns,
        )
    }

    /// What `PUTS_RIGHT` doesn't put right, where labels were kept.
    const LABEL_STAYS: &str = " (but a SELinux label that it gave a file of /boot or /etc/kernel \
         which had none stays, unless the file systems are made anew first)";

    /// Neither archiver takes a label off.
    #[test]
    fn what_puts_it_right() {
        assert_eq!(puts_right(GRUB), PUTS_RIGHT);
        let both = format!("{GRUB}, {LABELS}, {TIMES}");
        assert_eq!(puts_right(&both), format!("{PUTS_RIGHT}{LABEL_STAYS}"));
    }

    #[test]
    fn what_is_said_of_a_discard() {
        // autorewritten
        let a = by_id("a");
        let labels_cost = format!("{}{LABEL_STAYS}", maybe_cost());
        for (of, same, whose, cost) in [
            (None, Same::Maybe, NOBODYS.to_string(), &*labels_cost),
            (Some(&a), Same::Maybe, maybe_own(&a), &labels_cost),
            (Some(&a), Same::No, anothers(&a), COST),
        ] {
            let warning = discard(&whose, LABELS, cost).0;
            assert_eq!(discarded(of, same, LABELS, true), warning);
            let note = discard(&whose, TIMES, "").0;
            assert_eq!(discarded(of, same, TIMES, false), note);
        }
    }

    /// Its own files stay for the boot stage, wherever the disk's name went; not
    /// after a restore stage, whose tree is new.
    #[test]
    fn its_own_files() {
        // autorewritten
        let new = by_id("a");
        let was = restore("a", &[("vda", "vdq", true, "S1")], "/mnt");
        let files = ["atimes.before.gz", "grub-meta", "health-check.state.new"];
        for (anew, left) in [(false, &files[..]), (true, &[])] {
            let place = Place::new(&mark_of(&was), &files);
            assert_eq!(place.take(&new, anew), (vec![], Ok(())), "{anew}");
            place.assert_has(&mark_of(&new), left, &format!("anew: {anew}"));
        }
        let place = Place::new(&Mark::default(), &["slackware-initrd.new"]);
        assert_eq!(place.take(&new, false), (vec![], Ok(())));
        place.assert_has(&mark_of(&new), &["slackware-initrd.new"], "nothing there");
    }

    /// A partition or format stage that didn't end: the files are used, and it is
    /// said, each time.
    #[test]
    fn its_own_files_after_a_stage_that_didnt_end() {
        // autorewritten
        let a = by_id("a");
        let mark = since("format", mark_of(&a));
        let said = |kind: &str, had: &str| {
            format!(
                "{kind}: a format stage began on this restore's disks after an earlier boot \
                 stage had kept {had}, and didn't end: whether the tree is still the one they \
                 are of can't be told, and they are used; if the tree was made anew since by \
                 hand, they are the earlier one's"
            )
        };
        let both = said("warning", &format!("{GRUB}, {TIMES}"));
        #[rustfmt::skip]
        let cases = [
            ("both", &GRUB_AND_TIMES[..], vec![(both, true)]),
            ("atimes", &["atimes.before.gz"], vec![(said("note", TIMES), false)]),
        ];
        for (case, files, text) in cases {
            let place = Place::new(&mark, files);
            for _ in 0..2 {
                assert_eq!(place.take(&a, false), (text.clone(), Ok(())), "{case}");
                place.assert_has(&mark, files, case);
            }
        }
        let place = Place::new(&mark, &[]);
        assert_eq!(place.take(&a, false), (vec![], Ok(())));
        place.assert_has(&mark_of(&a), &[], "nothing there");
        let place = Place::new(&mark, &GRUB_AND_TIMES);
        assert_eq!(place.take(&a, true), (vec![], Ok(())));
        place.assert_has(&mark_of(&a), &[], "a new tree");
    }

    /// The atimes' list has the tree's path in it.
    #[test]
    fn its_own_tree_mounted_elsewhere() {
        // autorewritten
        let (was, new) = (at("/mnt/a", by_id("a")), at("/mnt/b", by_id("a")));
        let note = format!(
            "note: {TIMES} were listed with the tree at /mnt/a: discarded, \
             and listed again as they are now at /mnt/b"
        );
        let times = ["atimes.before.dev.gz.part", "atimes.before.gz"];
        let others = ["grub-meta", "slackware-initrd.new"];
        let place = Place::new(&mark_of(&was), &[times, others].concat());
        assert_eq!(
            place.take(&new, false),
            (vec![(note.clone(), false)], Ok(()))
        );
        place.assert_has(&mark_of(&new), &others, "atimes");
        let place = Place::new(&mark_of(&was), &others);
        assert_eq!(place.take(&new, false), (vec![], Ok(())));
        place.assert_has(&mark_of(&new), &others, "none");

        // After what is said of the stage that didn't end; and killed there, the
        // mark is still the old one.
        let mark = since("partition", mark_of(&was));
        let place = Place::new(&mark, &["grub-meta"]);
        let why = place.jam("atimes.before.gz");
        let (said, result) = place.take(&new, false);
        assert_eq!(
            (said.len(), &said[1], result),
            (2, &(note, false), Err(why))
        );
        assert!(said[0].0.starts_with("warning: a partition stage began on"));
        let left = ["atimes.before.gz", "atimes.before.gz.new", "grub-meta"];
        place.assert_has(&mark, &left, "killed");
    }

    /// Another restore's files, or what may be another's, go, with a new tree or
    /// not.  The mark keeps what matters to the one they were of.
    #[test]
    fn another_restores_files() {
        // autorewritten
        let new = by_name("a", "vdb");
        let (other, maybe) = (by_id("b"), by_name("a", "vdc"));
        let both = format!("{GRUB}, {TIMES}");
        let (all, times) = (&GRUB_AND_TIMES[..], &["atimes.before.gz"][..]);
        let (others, own) = (anothers(&other), maybe_own(&maybe));
        let cost = maybe_cost();
        let begun = since("format", mark_of(&other));
        // What the mark has of them then.
        let (owed, own_owed) = (lost(&other, &both, false), lost(&maybe, &both, true));
        #[rustfmt::skip]
        let cases = [
            ("another", mark_of(&other), all, discard(&others, &both, COST), vec![owed]),
            ("maybe its own", mark_of(&maybe), all, discard(&own, &both, &cost), vec![own_owed]),
            ("nobody's", Mark::default(), all, discard(NOBODYS, &both, &cost), vec![]),
            ("another's atimes", mark_of(&other), times, discard(&others, TIMES, ""), vec![]),
            ("another's, begun", begun, times, discard(&others, TIMES, ""), vec![]),
        ];
        for (case, mark, files, said, left) in cases {
            for anew in [false, true] {
                let case = format!("{case}, anew: {anew}");
                let place = Place::new(&mark, files);
                let want = vec![said.clone()];
                assert_eq!(place.take(&new, anew), (want, Ok(())), "{case}");
                place.assert_has(&with_lost(&left, mark_of(&new)), &[], &case);
            }
        }
        // What is no loss goes unsaid.
        let place = Place::new(&mark_of(&other), &["no-label.done"]);
        assert_eq!(place.take(&new, false), (vec![], Ok(())));
        place.assert_has(&mark_of(&new), &[], "no-label's list, done");
    }

    /// What is said as a boot stage begins where WHAT, kept for WHOSE, was lost.
    fn own_lost(whose: &str, what: &str) -> (String, bool) {
        // autorewritten
        (
            format!(
                "warning: an earlier boot stage of {whose} stopped, \
                 and what it had kept is gone, discarded for another restore or as the disk was \
                 made anew: {what}; what it changed of them stays changed in this tree, \
                 if it is that one's: {PUTS_RIGHT}"
            ),
            true,
        )
    }

    /// What was lost of a restore is said by its own boot stage, once, and by one
    /// that may be its own, once; a new tree has lost nothing.
    #[test]
    fn what_was_lost_of_it() {
        // autorewritten
        let new = restore(
            "a",
            &[("vda", "vdb", true, "S1"), ("vdb", "vdc", false, "S0")],
            "/mnt",
        );
        let with = |sure, name| {
            restore(
                "a",
                &[("vda", "vdb", sure, "S1"), ("vdb", name, false, "S0")],
                "/mnt",
            )
        };
        let (own, by_name, maybe) = (with(true, "vdc"), with(false, "vdc"), with(true, "vdd"));
        let unsure = with(false, "vdd");
        let (other, third) = (by_id("b"), by_id("c"));
        let all = [
            lost(&other, "1", false),
            lost(&own, "2", false),
            lost(&by_name, "3", true),
            lost(&maybe, "4", false),
            lost(&maybe, "5", true),
            lost(&unsure, "6", false),
            lost(&third, "7", true),
        ];
        let mark = with_lost(&all, mark_of(&new));
        let place = Place::new(&mark, &[]);
        let said = vec![
            own_lost("this restore", "2"),
            own_lost(&format!("what may be this restore ({by_name})"), "3"),
            own_lost("this restore", "4"),
            own_lost(&format!("what may be this restore ({unsure})"), "6"),
        ];
        assert_eq!(place.take(&new, false), (said, Ok(())));
        let left = [
            all[0].clone(),
            lost(&maybe, "4", true),
            all[4].clone(),
            lost(&unsure, "6", true),
            all[6].clone(),
        ];
        let then = with_lost(&left, mark_of(&new));
        place.assert_has(&then, &[], "said");
        assert_eq!(place.take(&new, false), (vec![], Ok(())));
        place.assert_has(&then, &[], "again");

        let place = Place::new(&mark, &[]);
        assert_eq!(place.take(&new, true), (vec![], Ok(())));
        let others = [all[0].clone(), all[6].clone()];
        place.assert_has(&with_lost(&others, mark_of(&new)), &[], "a new tree");
    }

    /// Killed while another's files were removed: what is left is no one's, not
    /// even that boot stage's own, and the loss is said again, whoever comes.
    #[test]
    fn a_place_half_cleared_before() {
        // autorewritten
        let (a, b, c) = (by_id("a"), by_id("b"), by_id("c"));
        let gone = [lost(&a, GRUB, false)];
        let mark = clearing(since("format", with_lost(&gone, mark_of(&b))));
        let again = discard(&anothers(&a), GRUB, COST);
        #[rustfmt::skip]
        let cases = [
            ("the same", &b, false, vec![again.clone()], &gone[..]),
            ("the same, a new tree", &b, true, vec![again.clone()], &gone),
            ("a third", &c, false, vec![again], &gone),
            ("whose they were", &a, false, vec![own_lost("this restore", GRUB)], &[]),
            ("whose they were, a new tree", &a, true, vec![], &[]),
        ];
        for (case, new, anew, said, left) in cases {
            let place = Place::new(&mark, &GRUB_AND_TIMES);
            assert_eq!(place.take(new, anew), (said, Ok(())), "{case}");
            place.assert_has(&with_lost(left, mark_of(new)), &[], case);
        }
    }

    /// All is said, and the mark has it, before the first file goes.
    #[test]
    fn a_take_that_fails() {
        // autorewritten
        let (a, b) = (by_id("a"), by_id("b"));
        let said = vec![discard(&anothers(&a), &format!("{GRUB}, {TIMES}"), COST)];
        let place = Place::new(&mark_of(&a), &["grub-meta"]);
        let why = place.jam("atimes.before.gz");
        assert_eq!(place.take(&b, false), (said.clone(), Err(why)));
        let gone = [lost(&a, &format!("{GRUB}, {TIMES}"), false)];
        let left = ["atimes.before.gz", "atimes.before.gz.new"];
        place.assert_has(&clearing(with_lost(&gone, mark_of(&b))), &left, "killed");

        // No mark, no removal.
        let place = Place::new(&mark_of(&a), &GRUB_AND_TIMES);
        let why = place.no_mark();
        assert_eq!(place.take(&b, false), (said, Err(why)));
        let left = [&GRUB_AND_TIMES[..], &["kept.for.new"]].concat();
        place.assert_has(&mark_of(&a), &left, "no mark");

        // Its own files stay then too, but for the atimes, where the tree was
        // elsewhere: they go before the mark says where it is now.
        let elsewhere = at("/mnt/a", a.clone());
        for (mark, left) in [(mark_of(&a), &left[..]), (mark_of(&elsewhere), &left[1..])] {
            let place = Place::new(&mark, &GRUB_AND_TIMES);
            let why = place.no_mark();
            assert_eq!(place.take(&a, false).1, Err(why));
            place.assert_has(&mark, left, "its own");
        }
    }

    /// Who runs the boot stage's commands by hand is told what to remove first,
    /// in one command, the whole of it.
    #[test]
    fn what_to_remove_by_hand() {
        // autorewritten
        let new = by_name("a", "vdb");
        // (On the same disk.)
        let other = by_name("b", "vdb");
        let files = [
            "atimes.before.gz",
            "grub-meta",
            "no-label",
            "no-label.done",
            "slackware-initrd.new",
        ];
        let paths = [
            "grub-meta",
            "no-label.done",
            "no-label",
            "slackware-initrd.new",
            "atimes.before.gz",
        ];
        let rm = format!("rm -rf {}", paths.map(path).join(" "));
        let first = format!(
            "these commands run by hand would use what an earlier boot stage of another restore \
             (layout b 2026, target vda vdb, tree /mnt) kept (load --commit removes it): \
             before their first run, not one after they stopped, run {rm} {RUN_DIR}/kept.for"
        );
        let unsure = format!(
            "{RUN_DIR} has what an earlier boot stage kept, \
             which these commands run by hand use, and whose it is can't be told: \
             it may be this restore's own, and the only good copy, which must stay; \
             only if another system was restored in this session, first run {rm}"
        );
        #[rustfmt::skip]
        let cases = [
            ("its own", mark_of(&new), None),
            ("its own, begun", since("format", mark_of(&new)), None),
            ("another's", mark_of(&other), Some(&first)),
            ("maybe its own", mark_of(&by_name("a", "vdc")), Some(&unsure)),
            ("no mark", Mark::default(), Some(&unsure)),
            ("half cleared for it", clearing(mark_of(&new)), Some(&unsure)),
            ("half cleared for another", clearing(mark_of(&other)), Some(&unsure)),
        ];
        for (case, mark, text) in cases {
            let place = Place::new(&mark, &files);
            assert_eq!(by_hand(&new, &place.sys).as_ref(), text, "{case}");
            place.assert_has(&mark, &files, case);
            let empty = Place::new(&mark, &["another"]);
            assert_eq!(by_hand(&new, &empty.sys), None, "{case}, no file");
        }
        let place = Place::new(&mark_of(&other), &[]);
        place.t.symlink(&path("grub-meta"), "/nowhere");
        assert!(by_hand(&new, &place.sys).is_some(), "a dangling link");
    }

    /// A's boot stage stops, B's discards its files, and A's says so, once.
    #[test]
    fn two_restores_by_turns() {
        // autorewritten
        let (a, b) = (by_id("a"), by_id("b"));
        let place = Place::new(&Mark::default(), &[]);
        assert_eq!(place.take(&a, true), (vec![], Ok(())));
        assert_eq!(place.take(&a, false), (vec![], Ok(())));
        place.put("grub-meta", "A's");
        let said = format!(
            "warning: what {RUN_DIR} had for the boot stage of another restore (layout a 2026, \
             target vda vdb, tree /mnt) is discarded: the metadata of GRUB's files; \
             if that one's boot stage is run again, it can't put back what an earlier run of it \
             changed of them"
        );
        assert_eq!(place.take(&b, false), (vec![(said, true)], Ok(())));
        assert_eq!(place.take(&b, false), (vec![], Ok(())));
        let said = vec![own_lost("this restore", GRUB)];
        assert_eq!(place.take(&a, false), (said, Ok(())));
        place.assert_has(&mark_of(&a), &[], "");
    }
}
