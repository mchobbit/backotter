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
    use super::{Disk, Lost, Mark, NO_LABEL, Restore, Same, puts_right};

    fn restore(disks: &[(&str, &str, bool, &str)]) -> Restore {
        let disks = disks.iter().map(|&(src, name, sure, id)| Disk {
            src: src.into(),
            name: name.into(),
            sure,
            id: id.into(),
        });
        Restore {
            layout: "a 2026-01-01T00:00:00Z".into(),
            disks: disks.collect(),
            tree: "/mnt/a b".into(),
        }
    }

    /// A disk is told by its size, serial number and WWID; by its name too
    /// where another has the same, or it has none.
    #[test]
    fn which_restore_is_the_same() {
        let one = |name, sure, id| restore(&[("vda", name, sure, id)]);
        for (a, b, same) in [
            (("vdb", true, "S1"), ("vdc", true, "S1"), Same::Yes),
            (("vdb", true, "S1"), ("vdb", true, "S2"), Same::No),
            (("vdb", false, ""), ("vdb", false, ""), Same::Yes),
            (("vdb", false, ""), ("vdc", false, ""), Same::Maybe),
            // Another disk with its serial number has come, or gone.
            (("vdb", true, "S1"), ("vdc", false, "S1"), Same::Maybe),
            (("vdb", false, "S1"), ("vdb", true, "S1"), Same::Yes),
        ] {
            let (a, b) = (one(a.0, a.1, a.2), one(b.0, b.1, b.2));
            assert_eq!((a.same(&b), b.same(&a)), (same, same), "{a} / {b}");
        }
        let two = |x, y| restore(&[("vda", x, true, x), ("vdb", y, true, y)]);
        assert_eq!(two("x", "y").same(&two("x", "y")), Same::Yes);
        // The other way round, or one of two.
        assert_eq!(two("x", "y").same(&two("y", "x")), Same::No);
        assert_eq!(two("x", "y").shares(&two("y", "z")), Same::Yes);
        assert_eq!(two("x", "y").shares(&two("v", "z")), Same::No);
        assert_eq!(two("x", "y").same(&one("x", true, "x")), Same::No);
        let other = Restore {
            layout: "b 2026-01-01T00:00:00Z".into(),
            ..two("x", "y")
        };
        assert_eq!(two("x", "y").same(&other), Same::No);
        assert_eq!(two("x", "y").shares(&other), Same::Yes);
        // Told by its number, or by its name alone.
        assert!(two("x", "y").surely_shares(&other));
        assert!(!one("vdb", false, "").surely_shares(&one("vdb", false, "")));
    }

    /// The advice where the list of what had no label is gone: neither archiver
    /// takes a label off.
    #[test]
    fn a_restore_again_takes_no_label_off() {
        let base = "--only restore, then --only boot, puts that right";
        assert_eq!(puts_right("the metadata of GRUB's files"), base);
        let said = puts_right(&format!("the metadata of GRUB's files, {NO_LABEL}"));
        assert!(said.starts_with(base) && said.contains("SELinux label"), "{said}");
    }

    /// The mark reads back as written; one cut short, or an older bko-holt's,
    /// is none.
    #[test]
    fn the_mark_reads_back() {
        let id = "size=5 serial=S  1 wwid=t10.ATA     DISK";
        let r = restore(&[("vda", "sdb", true, id), ("vdb", "sdc", false, "")]);
        let mark = Mark {
            of: Some(r.clone()),
            since: Some("format".into()),
            clearing: true,
            lost: [("x, y", false), ("z", true)]
                .map(|(what, said)| Lost {
                    of: r.clone(),
                    what: what.into(),
                    said,
                })
                .into(),
        };
        let text = mark.text();
        assert_eq!(Mark::parse(&text), Some(mark));
        for n in 0..text.len() {
            assert_eq!(Mark::parse(&text[..n]), None, "{n}");
        }
        let old = "layout a 2026\ntarget vda vdb\ntree /mnt\n";
        assert_eq!(Mark::parse(old), None);
        assert_eq!(Mark::parse(&format!("{old}end\n")), None);
    }
}
