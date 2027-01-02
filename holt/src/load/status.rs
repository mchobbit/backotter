//! `bko-holt load --only status`: what's on the target disks now, read from
//! the disks themselves, and which stage is next.  The boot stage is the one
//! exception, since nothing on the disks can tell this restore's boot stage
//! from the one before the backup: it's a mark in `RUN_DIR`, so after the rescue
//! system reboots the stage runs again, which is harmless.

use super::anew;
use super::codes::{Note, NoteCode, Problem, ProblemCode, Problems};
use super::commands;
use super::found::{Facts, Found};
use super::late::Missing;
use super::layout::Layout;
use super::snapid;
use super::snapstage::Seen;
use super::target;
use super::{EXIT_OK, EXIT_PLAN_PROBLEMS, Options, RUN_DIR, Stage};
use crate::json::{Obj, Value};
use crate::other::Family;
use crate::sys::Sys;
use std::borrow::Cow;

/// Exists once the boot stage has run for the tree restored in this `RUN_DIR`.
pub fn boot_marker() -> String {
    format!("{RUN_DIR}/boot.done")
}

/// What that file says where the boot stage saw that no btrfs has the list of snapshots
/// still to be made (`Seen::has_none`), as after a loader repair of a finished restore.
/// Else it is empty.
pub(crate) const NO_LIST: &str = "no list of btrfs snapshots to be made\n";

/// Exists once the boot stage's key steps ran and `RUN_DIR/keys` was wiped
/// after them (holt-json.md's open question 25): the restored key files
/// have their keyslots and load's temporary keys are gone.  A boot stage
/// run again skips its key steps (exec.rs); a partition, assemble or
/// restore stage that runs removes it, as a new tree or new containers
/// need their own.
pub fn keys_done_marker() -> String {
    format!("{RUN_DIR}/keys.done")
}

/// Whether keys.done is this layout's on these targets: it holds
/// `restore_mark_text` as the copy marks do, so a marker an earlier
/// restore in this session left (another layout, other targets) is no
/// one's here.  An empty one (an older bko-holt's) is no one's either: the
/// key steps run again, which is safe (each adds a keyslot only when the
/// restored key file doesn't open the container, and removes the
/// temporary key only while it's there and opens it).
pub fn keys_done_here(layout: &Layout, mapping: &target::Mapping, sys: &Sys) -> bool {
    sys.read(&keys_done_marker())
        .is_some_and(|t| t == restore_mark_text(layout, mapping))
}

/// The copy marks (holt-json.md, J10), beside boot.done and never in the
/// restored tree: restore.started is written as the restore stage begins
/// and restore.done after its last command and its read-back, both with
/// `copy_mark_text`.  A partition stage that runs removes both (the disks
/// are new again).  Written in text mode too, so a --json run after a text
/// one sees the truth; under --json the restore row is done only with
/// restore.done, so a stopped or failed copy always runs again.  In text
/// mode it's not done while restore.started is this layout's on these
/// targets and restore.done isn't (audit meta-3); without restore.started
/// the tree decides, as before.
pub fn restore_started_marker() -> String {
    format!("{RUN_DIR}/restore.started")
}

/// Written by the open stage (J14) with `restore_mark_text`: this session
/// opened an earlier one's work, so close's row reads done (nothing open)
/// though the stages after open haven't run; until the boot stage's mark,
/// status's `next` is the first of mount, restore and boot not done, else
/// close.  A partition stage that runs removes it.
pub fn opened_marker() -> String {
    format!("{RUN_DIR}/opened")
}

/// Written as a committed boot stage begins, which removes boot.done (a
/// boot stage run again that fails leaves the earlier run's work half
/// redone: it isn't done, and `--through` runs it again; audit rewrite-6).
/// The boot stage unmounts the inactive boot environments and the tree
/// ESPs first, so the mount row counts them done while unmounted once it
/// began (`tree_unmounted`).  Removed where boot.done is.  It holds
/// `restore_mark_text`: while it's this layout's on these targets and
/// there's no boot.done, the boot stage began and didn't end, and status's
/// `next` isn't null once the tree is closed (audit list A, entry 1).
pub fn boot_started_marker() -> String {
    format!("{RUN_DIR}/boot.started")
}

/// Whether the session's last boot stage was this layout's on these targets,
/// which boot.started tells (boot.done alone, an older bko-holt's, doesn't).
fn boot_began_here(layout: &Layout, mapping: &target::Mapping, sys: &Sys) -> bool {
    match sys.read(&boot_started_marker()) {
        Some(t) => t == restore_mark_text(layout, mapping),
        None => sys.exists(&boot_marker()),
    }
}

/// `boot_began_here`, and it ended.
fn boot_done_here(layout: &Layout, mapping: &target::Mapping, sys: &Sys) -> bool {
    sys.exists(&boot_marker()) && boot_began_here(layout, mapping, sys)
}

/// Written with `restore_mark_text` as a committed partition, assemble or
/// format stage begins, and removed after its last command and its
/// settle (and the partition stage's records), before its read-back: while
/// it's there and this layout's on these targets, the stage stopped or
/// failed part way in this session, and its row isn't done whatever the
/// disks show.  What these stages do after the structure the rows read is
/// there (the protective MBR's bytes, `zpool reguid`, tune2fs, the
/// features' read-back, btrfs's subvolumes, default, properties and
/// quotas, keystores) is seen by nothing else, so `--through` and Try
/// again would skip it for good (audit exec-1, exec-3).  A partition stage
/// that runs removes the other two, and so does a stage from restore on that
/// ended well: what they make was there (mount is refused while one of them
/// is, `anew::unfinished_problem`).  A reboot clears them, as it does the
/// other marks.
pub fn unfinished_marker(s: Stage) -> String {
    format!("{RUN_DIR}/{}.unfinished", s.name())
}

/// Whether STAGE's unfinished mark is this layout's on these targets.
pub(crate) fn unfinished_here(
    s: Stage,
    layout: &Layout,
    mapping: &target::Mapping,
    sys: &Sys,
) -> bool {
    if s == Stage::Assemble {
        return assemble_began(layout, mapping, sys).is_some();
    }
    sys.read(&unfinished_marker(s))
        .is_some_and(|t| t == restore_mark_text(layout, mapping))
}

/// How things were as an assemble stage began that hasn't ended, in its
/// first attempt: what of all that it makes was open (`commands::Undo`'s
/// nodes), and the members of the arrays that hold what they held when they
/// are made again (`anew`'s `whole_arrays`).
#[derive(Default)]
pub(crate) struct AssembleBegan {
    pub open: Vec<String>,
    pub whole: Vec<String>,
}

/// What assemble.unfinished says: `restore_mark_text`, then BEGAN, a line
/// for each.
pub(crate) fn assemble_unfinished_text(
    layout: &Layout,
    mapping: &target::Mapping,
    began: &AssembleBegan,
) -> String {
    let open = began.open.iter().map(|x| format!("open {x}\n"));
    let whole = began.whole.iter().map(|x| format!("whole {x}\n"));
    restore_mark_text(layout, mapping) + &open.chain(whole).collect::<String>()
}

/// Its BEGAN, where one is there that is this layout's on these targets.
pub(crate) fn assemble_began(
    layout: &Layout,
    mapping: &target::Mapping,
    sys: &Sys,
) -> Option<AssembleBegan> {
    let text = sys.read(&unfinished_marker(Stage::Assemble))?;
    let lines = text.strip_prefix(&restore_mark_text(layout, mapping))?;
    let mut began = AssembleBegan::default();
    for line in lines.lines() {
        match line.split_once(' ')? {
            ("open", x) => began.open.push(x.into()),
            ("whole", x) => began.whole.push(x.into()),
            _ => return None,
        }
    }
    Some(began)
}

/// What partition.unfinished says: `restore_mark_text`, then a `disk`
/// line for each target in SYSTEM, with its size and kernel identity as
/// its partition record names them (`target::kernel_size`,
/// `target::kernel_identity`).  The
/// kernel name alone could be another disk's by the rerun (one unplugged
/// and another, used, come up under its name), which would be wiped
/// without --erase (audit exec-3, Batch 6 concern 2).
pub(crate) fn partition_unfinished_text(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    sys: &Sys,
) -> String {
    let mut s = restore_mark_text(layout, mapping);
    for (_, tgt) in &mapping.pairs {
        if let Some(t) = system.disk(tgt) {
            s += &format!("{}\n", unfinished_disk_line(t, sys));
        }
    }
    s
}

/// Target T's `disk` line in partition.unfinished.
fn unfinished_disk_line(t: &target::TargetDisk, sys: &Sys) -> String {
    let (serial, wwid) = target::kernel_identity(sys, t);
    format!(
        "disk {} size={} serial={serial} wwid={wwid}",
        t.b.name,
        target::kernel_size(sys, t)
    )
}

/// Whether partition.unfinished is LAYOUT's and names source disk SRC on
/// target T, with T's size and kernel identity as they are now: this
/// session's partition stage began on T for it (the erase gate let it
/// through then) and didn't end.
pub(crate) fn partition_unfinished_on(
    layout: &Layout,
    src: &str,
    t: &target::TargetDisk,
    sys: &Sys,
) -> bool {
    let head = format!(
        "layout {} {}",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-")
    );
    let pair = format!("target {src} {}", t.b.name);
    let disk = unfinished_disk_line(t, sys);
    sys.read(&unfinished_marker(Stage::Partition))
        .is_some_and(|text| {
            let mut l = text.lines();
            l.next() == Some(head.as_str()) && {
                let rest: Vec<&str> = l.collect();
                rest.contains(&pair.as_str()) && rest.contains(&disk.as_str())
            }
        })
}

/// `disk_marks` written as a copy begins, with the snapshot it is of
/// (`SNAPSHOT_LINE`), and again as it ends (`WHOLE`), and gone as
/// restore.started is, but only from the disks made anew: that one is the
/// session's last copy's alone, which may be onto other disks
/// (`copied_onto`).
pub(crate) const COPIED: &str = "copied";

/// A line of a disk's mark: another disk was there with its size, serial and
/// WWID as it was written.
const TWIN: &str = "twin";

/// Where a disk's marks are (layload.md, "The marks"): each a file in
/// `RUN_DIR/WHAT` named by a hash of the disk's size, serial and WWID, as a
/// disk that came loose may be back under another name, and by its name:
/// some USB bridges give every disk the same serial, and then, as with none,
/// the name is all that tells one from another.
struct DiskFiles {
    dir: String,
    hash: String,
    name: String,
    /// The disk has a serial or a WWID.
    known: bool,
    /// Another disk that is there has the same.
    twin: bool,
}

/// What tells target T from other disks, whatever its name, and whether that
/// does: not where it has no serial and no WWID, or another of SYSTEM's disks
/// has the same.
pub(crate) fn disk_identity(
    t: &target::TargetDisk,
    system: &target::System,
    sys: &Sys,
) -> (String, bool) {
    let files = DiskFiles::of("", t, system, sys);
    let (serial, wwid) = target::kernel_identity(sys, t);
    let size = target::kernel_size(sys, t);
    (
        format!("size={size} serial={serial} wwid={wwid}"),
        files.known && !files.twin,
    )
}

impl DiskFiles {
    /// Target T's marks WHAT, T one of SYSTEM's disks.
    fn of(what: &str, t: &target::TargetDisk, system: &target::System, sys: &Sys) -> Self {
        let id = |t| (target::kernel_size(sys, t), target::kernel_identity(sys, t));
        let (size, (serial, wwid)) = id(t);
        let known = !(serial.is_empty() && wwid.is_empty());
        let mut others = system.disks.iter().filter(|o| o.b.name != t.b.name);
        Self {
            dir: format!("{RUN_DIR}/{what}"),
            hash: crate::bytes::sha256_hex(format!("{size}\n{serial}\n{wwid}").as_bytes()),
            name: t.b.name.clone(),
            known,
            twin: known && others.any(|o| id(o) == id(t)),
        }
    }

    /// The one by the name the disk has now.
    fn own(&self) -> String {
        format!("{}/{}-{}", self.dir, self.hash, self.name)
    }

    /// The disk's under other names, with what they say: none where a twin
    /// is there, or was, whose they may be.
    fn elsewhere(&self, sys: &Sys) -> Vec<(String, String)> {
        if !self.known || self.twin {
            return Vec::new();
        }
        let files = sys.list(&self.dir).into_iter();
        files
            .filter(|f| f.starts_with(&self.hash))
            .map(|f| format!("{}/{f}", self.dir))
            .filter(|f| *f != self.own())
            .filter_map(|f| sys.read(&f).map(|says| (f, says)))
            .filter(|(_, says)| !says.lines().any(|l| l == TWIN))
            .collect()
    }
}

/// The mark WHAT to write for each of MAPPING's targets: its file, and what
/// it says, the disk's own line (`unfinished_disk_line`) and SAYS.
pub(crate) fn disk_marks(
    what: &str,
    says: &str,
    mapping: &target::Mapping,
    system: &target::System,
    sys: &Sys,
) -> Vec<(String, String)> {
    let targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    targets
        .map(|t| {
            let files = DiskFiles::of(what, t, system, sys);
            let mut text = unfinished_disk_line(t, sys) + "\n";
            if files.twin {
                text += &format!("{TWIN}\n");
            }
            (files.own(), text + says)
        })
        .collect()
}

/// The files of the marks WHAT that MAPPING's targets have, under other
/// names too: what goes as they get new ones.
pub(crate) fn disk_marked(
    what: &str,
    mapping: &target::Mapping,
    system: &target::System,
    sys: &Sys,
) -> Vec<String> {
    let targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    targets
        .flat_map(|t| {
            let files = DiskFiles::of(what, t, system, sys);
            let others = files.elsewhere(sys).into_iter().map(|(f, _)| f);
            others.chain([files.own()]).collect::<Vec<_>>()
        })
        .collect()
}

/// What target T's mark WHAT says, and whether that is surely about T: not
/// where two disks have its serial and WWID, or had as it was written.
pub(crate) fn disk_says(
    what: &str,
    t: &target::TargetDisk,
    system: &target::System,
    sys: &Sys,
) -> Option<(String, bool)> {
    let files = DiskFiles::of(what, t, system, sys);
    if let Some(says) = sys.read(&files.own()) {
        let sure = !files.twin && !says.lines().any(|l| l == TWIN);
        return Some((says, sure));
    }
    let mut others = files.elsewhere(sys).into_iter();
    let (_, says) = others.next()?;
    others.next().is_none().then_some((says, true))
}

/// Haiku's restart mark (RT14): Haiku publishes a new table's partitions
/// only at boot, so a stage after partition can't run in the boot the
/// table was written in.  A committed partition stage on such a system
/// writes it as it begins and again at its end: `restore_mark_text`, a
/// `boot_id ID` line (this boot's identity, `crate::sys::boot_id`: not the
/// clock's, which can be set), and at the end a `heads TGT SHA` line for
/// each target (`target::partition_heads`: what its partitions begin with,
/// which only format changes).  Any later stage of a committed run is
/// refused while it names this boot (`partitioned_this_boot`: exit 6,
/// `restart_needed`), whatever the run's shape (`--only`, `--through` with
/// partition skipped), and while it names no boot that can be told from
/// this one (an older bko-holt's `boot SECS`, by the clock: `ThisBoot::
/// CantTell`).  After the restart the heads tie the partition record to the
/// disk it was written on (`target::recorded_ours`).  Haiku's `RUN_DIR` is
/// on the boot volume, so the mark lasts across boots; a partition stage
/// that runs writes it anew, so only the latest partition stage's speaks.
pub fn restart_marker() -> String {
    format!("{RUN_DIR}/partitioned.boot")
}

/// Written as a committed format stage begins on a system that restarts
/// after partition (Haiku, `restart_marker`), as the restart mark is
/// (`restart_mark_text`): `restore_mark_text` and a `boot_id ID` line (the
/// boot format began in), and again at the stage's end with a `heads TGT
/// SHA` line for each target (`target::partition_heads`: what format
/// made).  From the stage's start the targets hold format's work, not what
/// the partition stage left, so their heads no longer match the restart
/// mark's; the boot (no restart since, so T's node is still the disk
/// format began on) or format's end heads tie them to the disk instead
/// (`target::recorded_ours`).  A partition stage that runs removes it.
pub fn format_began_marker() -> String {
    format!("{RUN_DIR}/format.began")
}

/// Whether a mark names this boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisBoot {
    /// Its `boot_id` is this boot's.
    Yes,
    /// No mark, or its `boot_id` is another boot's.
    No,
    /// A mark with no `boot_id`: an older bko-holt's, whose `boot SECS`
    /// came from the clock, so nothing tells whether a restart came since;
    /// or one whose `boot_id` is no identity (a torn or edited mark).
    CantTell,
}

/// The restart mark's text (`restart_marker`): `restore_mark_text`, the
/// boot BOOT, and HEADS, (target, `target::partition_heads`) each.  With
/// CLOCK_BOOT (`crate::sys::clock_boot_time`) also a `boot SECS` line, for
/// an older bko-holt that reads the mark (the stick re-flashed, or the
/// binary swapped, while `RUN_DIR` stays): it knows no `boot_id`, and with
/// no `boot` line it would take the mark for another boot's and format
/// before the restart.  This bko-holt never reads `boot SECS`
/// (`names_boot` goes by `boot_id` alone).
pub(crate) fn restart_mark_text(
    layout: &Layout,
    mapping: &target::Mapping,
    boot: &crate::sys::BootId,
    clock_boot: Option<std::time::SystemTime>,
    heads: &[(String, String)],
) -> String {
    let mut s = restore_mark_text(layout, mapping);
    s += &format!("boot_id {}\n", boot.as_str());
    if let Some(secs) = clock_boot.and_then(|b| b.duration_since(std::time::UNIX_EPOCH).ok()) {
        s += &format!("boot {}\n", secs.as_secs());
    }
    for (t, h) in heads {
        s += &format!("heads {t} {h}\n");
    }
    s
}

/// Whether the restart mark says a partition stage ran in the boot BOOT
/// (`ThisBoot`; no mark: `No`).  Any layout's: a table written in this boot
/// is unseen until a restart, whichever restore wrote it.
pub fn partitioned_this_boot(sys: &Sys, boot: &crate::sys::BootId) -> ThisBoot {
    sys.read(&restart_marker())
        .map_or(ThisBoot::No, |t| names_boot(&t, boot))
}

/// Whether a mark's TEXT names the boot BOOT: by its `boot_id` line, or
/// `CantTell` with none (an older mark's `boot SECS`, the clock's) or one
/// that is no identity (a torn or edited mark: nothing says which boot).
fn names_boot(text: &str, boot: &crate::sys::BootId) -> ThisBoot {
    let mut ids = text.lines().filter_map(|l| l.strip_prefix("boot_id "));
    match ids.next().and_then(|id| crate::sys::BootId::parse(id.trim())) {
        None => ThisBoot::CantTell,
        Some(id) if id == *boot => ThisBoot::Yes,
        Some(_) => ThisBoot::No,
    }
}

/// The `heads` the mark at MARKER gives target TGT, when it is LAYOUT's
/// and names source disk SRC on TGT.
fn mark_heads(marker: &str, layout: &Layout, src: &str, tgt: &str, sys: &Sys) -> Option<String> {
    let text = sys.read(marker)?;
    if !names_pair(&text, layout, src, tgt) {
        return None;
    }
    let want = format!("heads {tgt} ");
    text.lines()
        .find_map(|l| l.strip_prefix(want.as_str()).map(|h| h.trim().to_string()))
}

/// The `heads` the restart mark gives target TGT (what the partition stage
/// left), when the mark is LAYOUT's and names source disk SRC on TGT.
pub(crate) fn recorded_heads(layout: &Layout, src: &str, tgt: &str, sys: &Sys) -> Option<String> {
    mark_heads(&restart_marker(), layout, src, tgt, sys)
}

/// The `heads` format.began gives target TGT (what a format stage of
/// LAYOUT, SRC on TGT, made by its end).
pub(crate) fn format_made_heads(
    layout: &Layout,
    src: &str,
    tgt: &str,
    sys: &Sys,
) -> Option<String> {
    mark_heads(&format_began_marker(), layout, src, tgt, sys)
}

/// Whether format.began is LAYOUT's, names source disk SRC on TGT, and
/// names the boot BOOT by its identity: a format stage onto TGT began in
/// this boot, so with no restart since TGT's node is still that disk.  An
/// older format.began (`boot SECS`, the clock's: `ThisBoot::CantTell`), or
/// no BOOT, says nothing of the disk: false.
pub(crate) fn format_began_this_boot(
    layout: &Layout,
    src: &str,
    tgt: &str,
    sys: &Sys,
    boot: Option<&crate::sys::BootId>,
) -> bool {
    boot.is_some_and(|b| {
        sys.read(&format_began_marker()).is_some_and(|t| {
            names_pair(&t, layout, src, tgt) && names_boot(&t, b) == ThisBoot::Yes
        })
    })
}

/// Whether a mark's TEXT (`restore_mark_text` first) is LAYOUT's and has
/// SRC's target line naming TGT.
fn names_pair(text: &str, layout: &Layout, src: &str, tgt: &str) -> bool {
    let head = format!(
        "layout {} {}",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-")
    );
    let pair = format!("target {src} {tgt}");
    let mut l = text.lines();
    l.next() == Some(head.as_str()) && l.any(|x| x == pair)
}

/// The btrfs snapshots that the restore stage left out, as each failed, a line
/// for each (load/late.rs).
pub fn snapshots_failed_marker() -> String {
    format!("{RUN_DIR}/snapshots.failed")
}

/// Holds `restore_mark_text` once this session's snapshots stage has made all of that
/// plan's snapshots.
pub(crate) fn snapshots_done_marker() -> String {
    format!("{RUN_DIR}/{}", super::state::DONE)
}

/// The btrfs snapshots that this session's restore of LAYOUT onto MAPPING's
/// targets left out.
pub(crate) fn missing_snapshots(
    layout: &Layout,
    mapping: &target::Mapping,
    sys: &Sys,
) -> Option<Missing> {
    let text = sys.read(&snapshots_failed_marker())?;
    let mark = restore_mark_text(layout, mapping);
    text.strip_prefix(&mark).map(Missing::read)
}

/// The copy's complete mark: see `restore_started_marker`.
pub fn restore_done_marker() -> String {
    format!("{RUN_DIR}/restore.done")
}

/// What the copy marks say: the layout (its host and dump time) and each
/// source disk with the target it went to.
pub fn restore_mark_text(layout: &Layout, mapping: &target::Mapping) -> String {
    let mut s = format!(
        "layout {} {}\n",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-")
    );
    for (src, tgt) in &mapping.pairs {
        s += &format!("target {src} {tgt}\n");
    }
    s
}

/// The copy marks' last line: the snapshot copied (`copying`).  An older
/// bko-holt's marks have none.
const SNAPSHOT_LINE: &str = "snapshot ";

/// `COPIED`'s last line once the copy is whole.
const WHOLE: &str = "whole";

/// What restore.started and restore.done hold: `restore_mark_text`, and
/// SNAP, which snapshot the disks are filled from (`other_snapshot`).
pub fn copy_mark_text(layout: &Layout, mapping: &target::Mapping, snap: Option<&str>) -> String {
    let mark = restore_mark_text(layout, mapping);
    snap.map_or_else(|| mark.clone(), |s| format!("{mark}{SNAPSHOT_LINE}{s}\n"))
}

/// What a copy of SNAP writes as it begins, or ends (ENDED): restore.started
/// or restore.done, and each target's `COPIED`.
pub(crate) fn marks_of_copy(
    ended: bool,
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    snap: Option<&str>,
    sys: &Sys,
) -> Vec<(String, String)> {
    let mut of = snap.map_or_else(String::new, |s| format!("{SNAPSHOT_LINE}{s}\n"));
    let mut path = restore_started_marker();
    if ended {
        of += &format!("{WHOLE}\n");
        path = restore_done_marker();
    }
    let mut marks = disk_marks(COPIED, &of, mapping, system, sys);
    marks.insert(0, (path, copy_mark_text(layout, mapping, snap)));
    marks
}

/// Whether a copy onto one of these targets began in this session and didn't
/// end, whichever disk the session's last was onto.
fn copy_stopped(mapping: &target::Mapping, system: &target::System, sys: &Sys) -> bool {
    let mut targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    targets.any(|t| {
        disk_says(COPIED, t, system, sys).is_some_and(|(x, _)| !x.lines().any(|l| l == WHOLE))
    })
}

/// Whether the copy mark at PATH is this layout's on these targets,
/// whichever snapshot it names.
pub(crate) fn copy_marked(
    path: &str,
    layout: &Layout,
    mapping: &target::Mapping,
    sys: &Sys,
) -> bool {
    sys.read(path).is_some_and(|t| {
        t.strip_prefix(restore_mark_text(layout, mapping).as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(SNAPSHOT_LINE))
    })
}

/// --snapshot's SNAP for a message: its ID's first 8 characters.
pub(crate) fn short_snapshot(snap: &str) -> String {
    let id = snap.split(':').next().unwrap_or_default();
    if id.len() > 8 && snapid::is_id(id) {
        format!("{}{}", &id[..8], &snap[id.len()..])
    } else {
        snap.to_string()
    }
}

/// OPTS's snapshot for a message: a word with the ID it has now.
fn given_snapshot(opts: &Options, sys: &Sys) -> String {
    let given = short_snapshot(&opts.snapshot);
    match snapid::named(opts, sys) {
        Ok(s) if s != opts.snapshot => format!("{given} ({})", short_snapshot(&s)),
        _ => given,
    }
}

/// The snapshot this session's copy onto target TGT is of, whatever
/// layout's: each backup of a machine has a layout of its own.  From the
/// disk's own mark (`COPIED`), as restore.started is the session's last
/// copy's alone; and whether that is surely this disk's (`disk_says`).
/// None: no copy began on it, or its mark names none.
pub(crate) fn copied_onto(tgt: &str, system: &target::System, sys: &Sys) -> Option<(String, bool)> {
    let (text, sure) = disk_says(COPIED, system.disk(tgt)?, system, sys)?;
    let snap = text.lines().find_map(|l| l.strip_prefix(SNAPSHOT_LINE))?;
    Some((snap.to_string(), sure))
}

/// `copied_onto` of the first of these targets that has one.
pub(crate) fn copied_snapshot(
    mapping: &target::Mapping,
    system: &target::System,
    sys: &Sys,
) -> Option<(String, bool)> {
    let mut targets = mapping.pairs.iter().map(|(_, t)| t);
    targets.find_map(|t| copied_onto(t, system, sys))
}

/// `copied_onto` target TGT, when OPTS restore another: a copy deletes
/// nothing, so one over it would leave both backups' files there, and it
/// isn't this one's either.  Without --repo OPTS name none.
fn other_onto(
    tgt: &str,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> Option<(String, bool)> {
    opts.repo.as_ref()?;
    copied_onto(tgt, system, sys).filter(|(s, _)| snapid::same(s, opts, sys) == snapid::Same::No)
}

/// `other_onto` of the first of these targets that has one.
pub(crate) fn other_snapshot(
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> Option<(String, bool)> {
    let mut targets = mapping.pairs.iter().map(|(_, t)| t);
    targets.find_map(|t| other_onto(t, system, opts, sys))
}

/// `other_onto`'s snapshot SNAP for a message: which, where it is SURE.
fn of_other(snap: &str, sure: bool) -> String {
    if sure {
        format!("of snapshot {}", short_snapshot(snap))
    } else {
        "of another backup, going by its name (another disk has its serial number)".into()
    }
}

/// `copied_snapshot`, when nothing says whether it is the one OPTS restore,
/// for which it counts: what to say.
fn unsure_snapshot(
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> Option<String> {
    opts.repo.as_ref()?;
    let (there, _) = copied_snapshot(mapping, system, sys)?;
    let snapid::Same::Unknown(why) = snapid::same(&there, opts, sys) else {
        return None;
    };
    Some(format!(
        "this session's copy there is of snapshot {}, and whether {} is that one isn't known ({why})",
        short_snapshot(&there),
        short_snapshot(&opts.snapshot)
    ))
}

/// Whether OPTS's copy goes on with an earlier session's (`--only open` after
/// a restart), whose marks went with that session's memory: nothing says
/// which snapshot it was.
fn unrecorded_copy(
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> bool {
    opts.repo.is_some()
        && sys.exists(&opened_marker())
        && copied_snapshot(mapping, system, sys).is_none()
        && !anew::here(mapping, system, sys)
}

/// The snapshot a copy with OPTS that begins now is of, for the copy marks,
/// and what to say where a later run can't tell another from it.  Its ID;
/// where the archiver doesn't say, what the marks there name, as it counts
/// as that one (`snapshot_note` says so), else --snapshot's word.  None
/// without --repo: the copy is made by hand.
pub(crate) fn copying(
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> (Option<String>, Option<String>) {
    if opts.repo.is_none() {
        return (None, None);
    }
    let named = snapid::named(opts, sys);
    let there = || copied_snapshot(mapping, system, sys).map(|(snap, _)| snap);
    let why = match named.or_else(|why| there().ok_or(why)) {
        Ok(snap) => return (Some(snap), None),
        Err(why) => why,
    };
    let snap = opts.snapshot.clone();
    let said = format!(
        "WARNING: which snapshot {snap} is isn't known ({why}), so a later run can't tell another backup from it; {}",
        erase_first(mapping, system)
    );
    (Some(snap), Some(said))
}

/// How another backup goes onto MAPPING's targets after one.
fn erase_first(mapping: &target::Mapping, system: &target::System) -> String {
    let mut erase = String::new();
    for (_, t) in &mapping.pairs {
        let path = system.disk(t).map(target::TargetDisk::path);
        erase += &format!(" --erase {}", path.unwrap_or(format!("/dev/{t}")));
    }
    format!("to restore another one onto the disks, wipe them first (--only partition with{erase})")
}

/// The targets restore.started names: a restore began on each in this
/// session, whatever layout's.
pub fn restore_started_on(sys: &Sys) -> Vec<String> {
    let Some(text) = sys.read(&restore_started_marker()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.strip_prefix("target "))
        .filter_map(|r| r.split_whitespace().nth(1))
        .map(str::to_string)
        .collect()
}

/// Whether restore.started is this layout's.
fn restore_started_here(layout: &Layout, sys: &Sys) -> bool {
    let want = format!(
        "layout {} {}",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-")
    );
    sys.read(&restore_started_marker())
        .is_some_and(|t| t.lines().next() == Some(want.as_str()))
}

/// Whether restore.done says this layout's copy onto these targets, of the
/// snapshot OPTS name, ran to its end in this session.
pub(crate) fn restore_complete(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> bool {
    copy_marked(&restore_done_marker(), layout, mapping, sys)
        && other_snapshot(mapping, system, opts, sys).is_none()
}

/// The file a container's temporary key is in (`KeyAsk`'s `temporary`: the
/// source unlocked it with a key file the restore brings back), as the
/// builders name it.  A ZFS encryption root's is load's random key, named
/// as `Builder::new_key` and the keylocation name it.
fn temporary_key(k: &commands::KeyAsk) -> Option<String> {
    match k.kind {
        "luks" => commands::temp_key_name(k.names.first()?).map(|n| format!("{RUN_DIR}/keys/{n}")),
        "geli" => Some(crate::other::geli::tmp_key(k.devices.first()?)),
        "zfs" => Some(format!(
            "{RUN_DIR}/keys/{}",
            k.names.first()?.replace('/', "_")
        )),
        _ => None,
    }
}

/// The open stage's refusals for keys (J14, `key_lost`): a container
/// whose only key is load's temporary one (no --key-file for it) when that
/// key's file is gone (a reboot loses `RUN_DIR`), or, for LUKS and GELI,
/// once this session's boot stage replaced it with the restored key file,
/// which is inside the container.
pub(crate) fn lost_key_problems(
    layout: &Layout,
    opts: &Options,
    built: &commands::Built,
    sys: &Sys,
) -> Vec<Problem> {
    // The boot stage's key steps ran (keys.done) even when the stage
    // itself failed after them.
    let keys_done = sys.exists(&keys_done_marker());
    let booted = sys.exists(&boot_marker()) || keys_done;
    let zfs = super::jsonout::zfs_key_asks(layout, opts, built, &Problems::new());
    let mut out = Vec::new();
    for k in built
        .keys
        .iter()
        .chain(&zfs)
        .filter(|k| k.unlock == "temporary" && !k.given)
    {
        let Some(path) = temporary_key(k) else {
            continue;
        };
        let name = k.names.first().cloned().unwrap_or_default();
        let why = if booted && matches!(k.kind, "luks" | "geli") {
            format!("boot replaced its temporary key {path} with the restored key file, which is inside it")
        } else if !sys.exists(&path) && keys_done {
            format!("its temporary key {path} was wiped after the boot stage's key steps")
        } else if !sys.exists(&path) {
            format!("its temporary key {path} is gone (a reboot loses it)")
        } else {
            continue;
        };
        out.push(
            Problem::new(
                ProblemCode::KeyLost,
                format!("{name}: {why}, so it can't be opened; start again, or give --key-file {name}=FILE with a key it opens with"),
            )
            .with("name", name.as_str())
            .with("kind", k.kind)
            .with("path", path.as_str()),
        );
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Done,
    Partly,
    NotDone,
    /// The layout needs nothing from this stage.
    Nothing,
    /// Can't tell (not root, or a tool isn't there).
    Unknown,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partly => "partly",
            Self::NotDone => "not done",
            Self::Nothing => "nothing to do",
            Self::Unknown => "unknown",
        }
    }

    /// The word the status document gives it: `State::word` in snake case.
    pub fn json_word(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partly => "partly",
            Self::NotDone => "not_done",
            Self::Nothing => "nothing",
            Self::Unknown => "unknown",
        }
    }
}

/// done/partly/not done from how many of `total` checks held.
fn tally(ok: usize, total: usize) -> State {
    match (ok, total) {
        (_, 0) => State::Nothing,
        (o, t) if o == t => State::Done,
        (0, _) => State::NotDone,
        _ => State::Partly,
    }
}

/// The device to read what's on a node from, for a layout of family FAM.
/// OpenBSD won't open the block device of a mounted filesystem (EBUSY):
/// once mount had run, format read as not done, /dev/sd1a or a softraid
/// volume's 739d98841b65e745.a (/dev/sd3a) unreadable.  There it's the raw
/// device (/dev/rsd3a), which reads the same; `open_dev` sizes it.
pub(crate) fn read_path(sys: &Sys, fam: Option<Family>, node: &str) -> String {
    let p = crate::other::node_path(sys, node);
    match fam {
        Some(Family::OpenBsd) if p.starts_with("/dev/") => p.replacen("/dev/", "/dev/r", 1),
        _ => p,
    }
}

/// What's on a device node (its blkid TYPE), read from the device.
pub(crate) fn kind_at(sys: &Sys, fam: Option<Family>, node: &str) -> Option<String> {
    let src = sys.open_dev(&read_path(sys, fam, node))?;
    crate::probe::probe_all(&src)
        .into_iter()
        .next()
        .map(|c| c.kind)
}

/// Why NODE has nothing of the source's NAME, a container of type TY that
/// load makes nothing on (`Built::left_blank`).
fn left_blank_text(layout: &Layout, node: &str, name: &str, ty: &str) -> String {
    let array = super::unbacked::array_of(layout, name);
    match ty {
        "crypto_LUKS" => format!(
            "{node} has no LUKS container: {name}'s was closed when the dump was made, so its content isn't in the backup and load didn't make it"
        ),
        "linux_raid_member" if let Some(array) = array => format!(
            "{node} is a member of no md array: {name} held an old member of {}, which ran without it when the dump was made, so load didn't make it; nothing of the array is missing by that",
            array.get_str("name").unwrap_or_default()
        ),
        "linux_raid_member" => format!(
            "{node} is a member of no md array: the array of {name} wasn't running when the dump was made, so its content isn't in the backup and load didn't make it"
        ),
        _ => format!(
            "{node} is no LVM physical volume: {name} was one of no volume group in the dump, so nothing of it is in the backup and load didn't make it"
        ),
    }
}

/// The UUID of what's on a device node, read from the device.
fn uuid_at(sys: &Sys, fam: Option<Family>, node: &str) -> Option<String> {
    let src = sys.open_dev(&read_path(sys, fam, node))?;
    crate::probe::probe_all(&src)
        .into_iter()
        .find_map(|c| c.uuid)
        .map(|u| u.to_ascii_lowercase())
}

/// The mount points of the tree still to mount, of UNMOUNTED (those not
/// mounted now): the inactive boot environments' under T's `BE_DIR`
/// (`zfs_be::be_dir`, the family's; `load/zfs_be.rs`) and the tree ESPs
/// under `boot::TREE_ESP_DIR` (`load/espdir.rs`) are the restore's only,
/// and the boot stage unmounts them first, so once it has run (`BOOT_RAN`)
/// they count as done.
fn tree_unmounted(
    unmounted: &[String],
    target: &str,
    be_dir: Option<&str>,
    boot_ran: bool,
) -> Vec<String> {
    unmounted
        .iter()
        .filter(|p| !(boot_ran && (in_be_dir(p, target, be_dir) || in_tree_esp_dir(p, target))))
        .cloned()
        .collect()
}

/// Whether the mount point P is a tree ESP's, right under T's
/// `boot::TREE_ESP_DIR`.
fn in_tree_esp_dir(p: &str, target: &str) -> bool {
    p.strip_prefix(target)
        .is_some_and(super::espdir::is_tree_esp_path)
}

/// Whether the mount point P is under T's `BE_DIR`.
fn in_be_dir(p: &str, target: &str, be_dir: Option<&str>) -> bool {
    be_dir
        .and_then(|d| p.strip_prefix(target)?.strip_prefix(d))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn rows(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
) -> (Vec<(Stage, State, String)>, Vec<String>) {
    let r = read(layout, opts, sys);
    (r.rows, r.problems.texts())
}

/// What status reads, and what it read it against: the rows, the mapping's
/// problems (not-blank left out), and the disks, mapping, layout and
/// commands they come from, for the status document.
pub(crate) struct Reading<'a> {
    pub rows: Vec<(Stage, State, String)>,
    pub problems: Problems,
    /// Those left out of them because this session's load made what is on the
    /// target (`known_as_made`).  Any other run is still refused for them.
    pub untold: Problems,
    pub system: target::System,
    pub mapping: target::Mapping,
    /// The layout as the stages build from it (--fit-largest's, --pools').
    pub layout: Cow<'a, Layout>,
    pub built: commands::Built,
    /// The layout's pools imported from the target disks.
    pub imported: Vec<String>,
    /// What else of the layout is open there now: its name on the source
    /// and its node.
    pub containers: Vec<(String, String)>,
    /// What assemble makes is there on the targets but not all open
    /// (assemble's row not done), and the open stage can open it: every
    /// target's table is the layout's and every partition the layout gives
    /// an identifier carries it (J14).
    pub openable: bool,
    /// The stages before close whose unfinished mark is this layout's on
    /// these targets (`unfinished_here`): this session's assemble or
    /// format stage began and didn't end.  `next_stage` names the first
    /// even once close's row reads done.
    pub unfinished: Vec<Stage>,
    /// This session's restore of the layout onto these targets didn't
    /// reach the end of its boot stage, by its marks
    /// (`restore_left_unfinished`), or snapshots are still to be made after
    /// it: `next_stage` names the first of mount, restore, boot and snapshots
    /// not done even once close's row reads done.
    pub left_unfinished: bool,
    /// Whether the system there is complete while snapshots are still to come, or may be.
    pub found: Found,
    /// --erase is given for a target.
    pub erases: bool,
    /// The restored system's files are in the tree, and no mark says that a
    /// load of this session copied them, or began to: an earlier session's
    /// copy, whole or not, one made by hand, or the old system's own disk.
    /// Text mode's row reads the tree, and the document's wants the mark
    /// (J10), so `next_of` decides what comes next, not the row.
    pub unrecorded: bool,
    /// The btrfs snapshots that this session's restore left out, and those that the
    /// snapshots stage is still to make.
    pub missing: Option<Missing>,
    /// What is known of the snapshots stage; None: the plan has none.
    pub snapshots: Option<Seen>,
    /// A target's raw device (a partition, or a disk with no table)
    /// carries its md, LUKS, LVM or ZFS label with the layout's
    /// identifier, as close's row reads them: an assemble stage made it
    /// (the partition stage zeroes what was there), in this session or an
    /// earlier one, ended or not.  Assemble can't make it again over that
    /// (`next_stage`, audit review P-3's residual).  Not once a copy began
    /// in this session (restore.started, any), as close's note needs too
    /// (exec.rs `closed_before_made`, P-4).
    pub assembled_seen: bool,
    /// The raw devices without what load makes on them, as close's row names them.
    pub unsigned: Vec<String>,
    /// Each target has the layout's partition table, on record or not.
    pub tables: bool,
    /// So it has, and no partition stage of this session stopped or failed there.
    pub stands: bool,
    /// What close's row says of each member that an md array lacks but can
    /// run without (`mdlacks`).
    pub lacking: Vec<String>,
}

pub(crate) fn read<'a>(given: &'a Layout, opts: &Options, sys: &Sys) -> Reading<'a> {
    read_as(given, opts, sys, true)
}

/// As `read`; with COPY_MARKS false, the restore row is the tree's alone
/// in text mode (the restore stage's own read-back, which comes before
/// its restore.done: exec.rs).
pub(crate) fn read_as<'a>(
    given: &'a Layout,
    opts: &Options,
    sys: &Sys,
    copy_marks: bool,
) -> Reading<'a> {
    // The disks hold what --fit-largest made of the layout, so that's the
    // one every row is read against (target::prepare, fit.rs).
    let target::Prepared {
        system,
        mapping,
        layout: prepared,
        ..
    } = target::prepare(given, opts, sys);
    let layout = &*prepared;
    let built = commands::build(layout, opts, &mapping);
    let mut out = Vec::new();

    // partition: each table and partition as the source had them.
    let (mut ok, mut total, mut why) = (0, 0, vec![]);
    for (src, tgt) in &mapping.pairs {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
            continue;
        };
        // A disk with no table has nothing to check, unless it's named with
        // --erase: then the stage that wipes it is done only by its record.
        if d.table.is_none() && !target::is_erased(opts, t, sys) {
            continue;
        }
        total += 1;
        // The same check decides whether --erase lets go of what holds a
        // target (target::release_holders).  With --erase, the source's
        // table counts only when this session's partition stage wrote it:
        // otherwise it's the source's own disk as found.
        if target::partition_counts_done(layout, d, t, opts, sys) {
            ok += 1;
        } else if target::partition_done(d, t)
            && partition_unfinished_on(layout, src, t, sys)
        {
            why.push(format!(
                "/dev/{tgt}: this session's partition stage on it stopped or failed before its end"
            ));
        } else if target::unrecorded(layout, d, t, opts, sys) {
            why.push(if d.table.is_some() {
                format!("/dev/{tgt}: the source's table, but no record that load wrote it, and --erase wipes it")
            } else {
                format!("/dev/{tgt}: no record that load wiped it, and --erase wipes it")
            });
        } else if t.table.is_none() {
            why.push(format!("/dev/{tgt}: no partition table"));
        } else {
            why.push(format!("/dev/{tgt}: its table isn't the source's"));
        }
    }
    let st = if !sys.privileged && total > 0 {
        State::Unknown
    } else {
        tally(ok, total)
    };
    out.push((Stage::Partition, st, why.join("; ")));

    // assemble: the device nodes and pools.
    // A pool counts when it's imported from the target disks; the system
    // load runs on may have one of the same name of its own.
    let targets: Vec<&str> = mapping.pairs.iter().map(|(_, t)| t.as_str()).collect();
    let on_targets = |dev: &str| target::vdev_on_targets(&system, &targets, dev);
    let imported: Vec<String> = system
        .pools
        .iter()
        .filter(|p| !p.devices.is_empty() && p.devices.iter().all(|d| on_targets(d)))
        .map(|p| p.name.clone())
        .collect();
    // Thin snapshots aren't assemble's: the restore stage makes them.
    let assembled: Vec<&(String, String)> = built
        .made
        .iter()
        .filter(|(src, _)| !built.thin_snapshots.iter().any(|l| l.src == *src))
        .collect();
    // A node on a disk that is no target is another's, which the plan
    // refuses (target::bystander_problems).
    let others = target::elsewhere(opts, &system, sys, &targets, &built.made);
    let is_others = |node: &str| others.iter().any(|e| e.node == node);
    let is_here = |node: &str| sys.exists(&crate::other::node_path(sys, node)) && !is_others(node);
    let mut missing: Vec<String> = assembled
        .iter()
        .filter(|(_, node)| !is_here(node))
        .map(|(_, n)| n.clone())
        .collect();
    missing.extend(
        built
            .pools
            .iter()
            .filter(|p| !imported.contains(p))
            .map(|p| format!("pool {p}")),
    );
    let bare = built.bare_groups_alone();
    let not_there = bare.iter().filter(|g| !g.is_made(sys));
    missing.extend(not_there.map(|g| format!("volume group {}", g.name)));
    let total = assembled.len() + built.pools.len() + bare.len();
    let mut st = tally(total - missing.len(), total);
    let mut why = if missing.is_empty() {
        String::new()
    } else {
        format!("missing: {}", missing.join(", "))
    };
    // fill and fill-lv write the same table: after a reboot lost this
    // session's record, the one LV fill-lv grows tells them apart by its
    // size there (holt-json.md, "Fill that grows one LV too").  Unknown is
    // never a match: assemble isn't done then either.
    let made = |src: &str| {
        built
            .made
            .iter()
            .find(|(s, _)| s == src)
            .map(|(_, n)| crate::other::node_path(sys, n))
    };
    for c in target::lv_sizes(layout, &system, opts, &mapping, sys, &made) {
        if c.matches() {
            continue;
        }
        let said = match c.there {
            Some(_) => format!("differs: {}", c.differs()),
            None => c.unknown(),
        };
        why = if why.is_empty() { said } else { format!("{why}; {said}") };
        if st == State::Done {
            st = State::Partly;
        }
    }
    if st == State::Done && unfinished_here(Stage::Assemble, layout, &mapping, sys) {
        st = State::Partly;
        why = "this session's assemble stage stopped or failed before its end".into();
    }
    out.push((Stage::Assemble, st, why));

    // format: each filesystem's UUID on its device, and the ZFS datasets.
    let datasets: Vec<String> = sys
        .run("zfs", &["list", "-H", "-o", "name"])
        .map(|o| {
            o.lines()
                .map(str::to_string)
                .filter(|d| {
                    imported
                        .iter()
                        .any(|p| d == p || d.starts_with(&format!("{p}/")))
                })
                .collect()
        })
        .unwrap_or_default();
    let fam = Family::of_layout(&layout.v);
    let mut bad = vec![];
    for (node, ty, uuid) in &built.filesystems {
        if is_others(node) {
            bad.push(format!("{node} ({ty})"));
            continue;
        }
        // UFS and HAMMER2 can't be given the source's UUID: the type shows it.
        if matches!(ty.as_str(), "ufs" | "hammer2" | "befs" | "redoxfs") {
            if kind_at(sys, fam, node).as_deref() != Some(ty.as_str()) {
                bad.push(format!("{node} ({ty})"));
            }
            continue;
        }
        let want = uuid.as_ref().map(|u| u.to_ascii_lowercase());
        if uuid_at(sys, fam, node) != want || want.is_none() {
            bad.push(format!("{node} ({ty})"));
        }
    }
    bad.extend(
        built
            .datasets
            .iter()
            .filter(|d| !datasets.contains(d))
            .cloned(),
    );
    let total = built.filesystems.len() + built.datasets.len();
    let st = if !sys.privileged && !built.filesystems.is_empty() {
        State::Unknown
    } else {
        tally(total - bad.len(), total)
    };
    let unfinished = st == State::Done && unfinished_here(Stage::Format, layout, &mapping, sys);
    let older = st == State::Done && anew::older(layout, &mapping, &system, &built, sys).is_some();
    out.push((
        Stage::Format,
        if unfinished {
            State::Partly
        } else if older {
            State::NotDone
        } else {
            st
        },
        if unfinished {
            "this session's format stage stopped or failed before its end".into()
        } else if older {
            "the file systems there are from before this session's partition stage".into()
        } else if bad.is_empty() {
            String::new()
        } else {
            format!("not made yet: {}", bad.join(", "))
        },
    ));

    // mount: the tree under --target.  A mount at one of its mount points
    // that is on a disk here but on none of the targets (another restore's
    // tree left mounted, a disk mounted there by hand) isn't the stage
    // done for them: the stage mounts theirs over it (audit exec-2).  Nor
    // is one that another mount hides: theirs with another restore's tree
    // mounted over it since (audit exec-2-only).
    let targets: Vec<String> = mapping.pairs.iter().map(|(_, t)| t.clone()).collect();
    let mut mounted: Vec<&str> = Vec::new();
    let mut foreign: Vec<String> = Vec::new();
    for m in &system.mounts {
        if built.mount_points.contains(&m.target) {
            if crate::mounts::hidden(&system.mounts, m) {
                continue;
            }
            if let Some(d) = target::foreign_disk(sys, &system, &targets, m) {
                foreign.push(format!("{} is {d}'s", m.target));
                continue;
            }
        }
        mounted.push(m.target.as_str());
    }
    let unmounted_all: Vec<String> = built
        .mount_points
        .iter()
        .filter(|p| !mounted.contains(&p.as_str()))
        .cloned()
        .collect();
    let be_dir = crate::zfs_be::be_dir(fam);
    // illumos' restore stage mounts them itself where they aren't, and its
    // boot stage unmounts them before commands that can fail: they're no
    // part of the mount stage's row, which would want it run again, and
    // `zfs mount` refuses what's mounted.
    let bes_apart = fam == Some(Family::Illumos);
    // The boot stage ran here, or began (boot.started: it unmounts the inactive
    // boot environments and the tree ESPs first).
    let boot_ran = boot_began_here(layout, &mapping, sys);
    let mut unmounted = tree_unmounted(&unmounted_all, &opts.target, be_dir, bes_apart || boot_ran);
    // Mounted snapshots that weren't there yet as the mount stage ran.
    let later = |p: &String| built.mounted_later.contains(p) && unmounted_all.contains(p);
    unmounted.retain(|p| !later(p));
    // openKylin's mount points its physical root lacks (load/ostree.rs
    // `absent_mount_points`): the boot stage unmounts them too.  As the
    // mount stage's guard: only once a restored tree is there (ostree's
    // MARKER), so a boot.done left from an earlier load on a new target
    // doesn't call the mount stage done.
    if boot_ran
        && sys.exists(&format!(
            "{}/{}",
            opts.target.trim_end_matches('/'),
            super::ostree::MARKER
        ))
    {
        let absent = super::ostree::absent_mount_points(layout);
        let t = opts.target.trim_end_matches('/');
        unmounted.retain(|p| {
            !p.strip_prefix(t)
                .is_some_and(|rel| absent.iter().any(|a| a == rel))
        });
    }
    let total = built
        .mount_points
        .iter()
        .filter(|p| !(bes_apart && in_be_dir(p, &opts.target, be_dir)) && !later(p))
        .count();
    out.push((
        Stage::Mount,
        tally(total - unmounted.len(), total),
        if unmounted.is_empty() {
            String::new()
        } else if foreign.is_empty() {
            format!("not mounted: {}", unmounted.join(", "))
        } else {
            format!(
                "not mounted: {}; {}, which is no target",
                unmounted.join(", "),
                foreign.join(", ")
            )
        },
    ));
    let tree_up = total > 0 && unmounted.is_empty();

    // restore and boot: what's in the mounted tree.
    let t = &opts.target;
    // (lstat only: following /etc/os-release, a symlink, would bump its atime.)
    // On ostree, the physical root has no etc: the repository's config.  On
    // ABRoot, the present root's abimage.abr (its raw etc is the image's).
    // On Ubuntu Core, ubuntu-data's modeenv (it has no `/` of its own).
    // On deepin, status.list on /persistent (the raw / has an etc/fstab but
    // no os-release; load/deepin.rs).
    // On KDE Linux, @system/etc/machine-id (/ is the btrfs top level;
    // load/kdelinux.rs's MARKER, a file format doesn't make).
    // On GNOME OS, the root's etc/machine-id (no fstab; load/gnomeos.rs).
    // On SteamOS, the image's manifest.json on the rootfs at /.
    // On Tiny Hat, TINYHAT's squashfs (it has no `/` of its own).
    // On Puppy, the frugal install's initrd.gz (load/puppy.rs).
    // On ZimaOS, p7's upper_etc (live) or p8's .log (load/zimaos.rs).
    let restored = tree_up
        && match Family::of_layout(&layout.v) {
            None if crate::load::deepin::of(&layout.v).is_none()
                && crate::load::ostree::of(&layout.v).is_none()
                && crate::load::abroot::of(&layout.v).is_none()
                && crate::load::snapcore::of(&layout.v).is_none()
                && crate::load::kdelinux::of(&layout.v).is_none()
                && crate::load::gnomeos::of(&layout.v).is_none()
                && crate::load::steamos::of(&layout.v).is_none()
                && crate::load::tinyhat::of(&layout.v).is_none()
                && crate::load::puppy::of(&layout.v).is_none()
                && crate::load::zimaos::of(&layout.v).is_none()
                && crate::load::easyos::of(&layout.v).is_none() =>
            {
                sys.exists(&format!("{t}/etc/fstab")) && sys.exists(&format!("{t}/etc/os-release"))
            }
            _ => sys.exists(&format!("{t}/{}", crate::other::restored_marker(&layout.v))),
        };
    // Not from the tree: a backup of a machine restored before holds that
    // restore's /var/log/bko-holt, so the log there says nothing about this one.
    let booted = tree_up && boot_done_here(layout, &mapping, sys);
    let unseen = if tree_up {
        ""
    } else {
        "the tree isn't mounted, so this can't be seen"
    };
    // With --repo, the thin snapshots the stage makes after the archiver
    // (without it, nothing makes them).
    let unmade = if restored && opts.repo.is_some() {
        super::rawvol::unmade(&built.thin_snapshots, sys)
    } else {
        Vec::new()
    };
    // Under --json the tree's files aren't enough (a stopped copy has them,
    // and so has the old system on its own disk): this session's complete
    // mark is needed too (J10).  Text mode reads the tree, unless this
    // session's restore stage began on these targets (restore.started,
    // this layout's) and didn't end (no restore.done): a stage that failed
    // after the main copy (shared snapshots, root-meta, the atimes, the
    // thin snapshots) leaves the tree's files, and `--through` would skip
    // it as done (audit meta-3, VM M2-T2).  Another snapshot's copy is
    // neither mode's.
    let marked = restored && (opts.json || copy_marks);
    // The btrfs snapshots that this session's stages left out.  The restore stage reads
    // as done all the same: to run it again would undo what was changed since.  The
    // snapshots stage has those that aren't live, and the lists on the disks say more.
    let mut missing = missing_snapshots(layout, &mapping, sys);
    let made = |node: &str| !bad.contains(&format!("{node} (btrfs)"));
    let has_booted = boot_done_here(layout, &mapping, sys);
    let is_live = has_booted && restore_complete(layout, &mapping, &system, opts, sys);
    let had_none = has_booted && sys.read(&boot_marker()).as_deref() == Some(NO_LIST);
    let is_done = snapshots_done(layout, &mapping, &system, opts, sys);
    let mut snapshots = Seen::of(&built, &made, (is_done, is_live, had_none), opts, sys);
    let wrote = |(src, tgt): &(String, String)| {
        let disks = layout.disk(src).zip(system.disk(tgt));
        // (The open stage writes a record too, also after a partition stage that failed.)
        disks.is_some_and(|(d, t)| {
            target::load_wrote(layout, d, t, sys) && !partition_unfinished_on(layout, src, t, sys)
        })
    };
    let is_partitioned = mapping.pairs.iter().all(wrote);
    let is_remade = { snapshots.as_ref() }.is_some_and(|seen| {
        anew::is_remade(seen, is_partitioned, layout, &mapping, &system, &built, sys)
    });
    if let Some(seen) = snapshots.as_mut().filter(|_| is_remade) {
        seen.forget();
    }
    if let Some(seen) = &snapshots {
        missing = seen.missing(missing);
    }
    // The live system is complete: neither its restore nor its boot stage is run again,
    // which would undo what was changed there since.
    let is_complete = { snapshots.as_ref() }
        .is_some_and(|s| s.is_booted || !tree_up && (s.is_due || s.is_done));
    let other = marked.then(|| other_snapshot(&mapping, &system, opts, sys));
    // Text mode's `--only open` of an earlier session's restore (a power cut
    // in the copy, then a restart): its files are there, how many can't be
    // seen, and `--through` went on to the boot stage with some missing.  The
    // archiver copies only what isn't there; without --repo it was the user
    // who restored, by hand, and the row stays done.
    let opened_row = (!opts.json
        && copy_marks
        && !booted
        && sys.read(&opened_marker()).is_some_and(|m| m == restore_mark_text(layout, &mapping))
        && !copy_marked(&restore_done_marker(), layout, &mapping, sys)
        // (Not over what this session made after it opened that.)
        && !anew::here(&mapping, &system, sys))
    .then(|| {
        let why = "opened here, with no record that its copy ended";
        // (A copy over a system in use isn't advised.)
        let of = |s: &Seen| {
            let none = || s.has_none().then(|| s.no_list());
            let unsaid = || s.is_unsaid().then(|| Seen::unsaid(false));
            s.doubt().or_else(none).or_else(unsaid)
        };
        if let Some(doubt) = snapshots.as_ref().and_then(of) {
            let st = if opts.repo.is_some() {
                State::Partly
            } else {
                State::Done
            };
            (Stage::Restore, st, format!("{why}; {doubt}"))
        } else if opts.repo.is_some() {
            (Stage::Restore, State::Partly, format!("{why}: the stage copies what is missing"))
        } else {
            (Stage::Restore, State::Done, format!("{why}: with --repo, --only restore copies what is missing"))
        }
    });
    let other = other.flatten();
    let complete = restore_complete(layout, &mapping, &system, opts, sys);
    // (Where the lists say that the live system is complete, nothing is unrecorded.)
    let unrecorded = restored
        && !is_complete
        && !complete
        && other_snapshot(&mapping, &system, opts, sys).is_none()
        && !copy_stopped(&mapping, &system, sys)
        && !copy_marked(&restore_started_marker(), layout, &mapping, sys);
    if is_complete {
        out.push((Stage::Restore, State::Done, String::new()));
    } else if let Some((snap, sure)) = other {
        out.push((
            Stage::Restore,
            State::Partly,
            format!("this session's copy there is {}", of_other(&snap, sure)),
        ));
    } else if opts.json && restored && !restore_complete(layout, &mapping, &system, opts, sys) {
        out.push((
            Stage::Restore,
            State::Partly,
            "the copy didn't finish in this session".into(),
        ));
    } else if copy_marks
        && restored
        && (copy_stopped(&mapping, &system, sys)
            || copy_marked(&restore_started_marker(), layout, &mapping, sys)
                && !restore_complete(layout, &mapping, &system, opts, sys))
    {
        out.push((
            Stage::Restore,
            State::Partly,
            "this session's restore stage began and didn't end".into(),
        ));
    } else if let Some(row) = opened_row.filter(|_| restored) {
        out.push(row);
    } else if !unmade.is_empty() {
        let list = unmade.join(", ");
        // Not root, LVM can't be asked about one that isn't active.
        out.push(if sys.privileged {
            (
                Stage::Restore,
                State::Partly,
                format!("missing: thin snapshot {list}"),
            )
        } else {
            (
                Stage::Restore,
                State::Unknown,
                format!("not root, so whether thin snapshot {list} is there can't be seen"),
            )
        });
    } else {
        out.push((
            Stage::Restore,
            if restored {
                State::Done
            } else if tree_up {
                State::NotDone
            } else {
                State::Unknown
            },
            if let Some(m) = missing.as_ref().filter(|_| restored && snapshots.is_none()) {
                m.text()
            } else if marked {
                unsure_snapshot(&mapping, &system, opts, sys).unwrap_or_default()
            } else if restored {
                String::new()
            } else {
                unseen.into()
            },
        ));
    }
    // Sculpt's boot stage has nothing to do: its boot areas came back with
    // the partition table.
    if Family::of_layout(&layout.v) == Some(Family::Genode) {
        out.push((Stage::Boot, State::Nothing, String::new()));
    } else {
        out.push((
            Stage::Boot,
            if booted || is_complete {
                State::Done
            } else if tree_up {
                State::NotDone
            } else {
                State::Unknown
            },
            if booted || is_complete { String::new() } else { unseen.into() },
        ));
    }
    if let Some(seen) = &snapshots {
        let (state, why) = seen.row(missing.as_ref(), restored);
        out.push((Stage::Snapshots, state, why));
    }

    // close: nothing of ours left open, after everything was made.
    // Closed, pools and volumes can't be looked into: what was made shows as
    // each partition's signature (filesystem, md, LUKS, LVM or ZFS label)
    // carrying the source's UUID.
    // (An OpenBSD softraid volume stays attached after close, as
    // other/softraid.rs says: its partitions don't count as open.)
    // (Nor does a FreeBSD glabel's /dev/label/NAME, which is there as long as
    // its disk is.)
    let containers: Vec<(String, String)> = built
        .made
        .iter()
        .filter(|(_, n)| closes(n) && is_here(n))
        .cloned()
        .collect();
    // (What a killed run left mounted in RUN_DIR too, which close takes off.)
    let open = unmounted_all.len() < built.mount_points.len()
        || !left_in_run(layout, &system).is_empty()
        || !containers.is_empty()
        || built.pools.iter().any(|p| imported.contains(p));
    // Probe whole-disk (`table: null`) and non-UUID leaves alongside
    // partitioned disks, and treat `Partition == Nothing` as satisfied for
    // `Close` once on-disk signatures match.
    let mut unsigned = vec![];
    let mut checked = 0usize;
    // A raw device carries what assemble makes on it, with the layout's
    // identifier: an md member's, a LUKS header's, a PV's or a pool's
    // label.  The partition stage zeroes each partition's head and tail,
    // so after it alone none does (`Reading::assembled_seen`).
    let mut assembled_seen = false;
    let mut blank = vec![];
    let mut left_blank = vec![];
    // The md members that are there, and their places in their arrays.
    let mut in_place = vec![];
    let illumos = fam == Some(Family::Illumos);
    // (Whether what a restore makes on NAME is there on NODE.)
    let mut check_raw = |name: &str, node: String| -> bool {
        // A replace's old device, or a spare that was in use: made as
        // nothing, or as a spare (`Built::zfs_set_aside`).
        if built.zfs_set_aside.iter().any(|d| d == name) {
            return false;
        }
        // An md member the kernel had marked faulty, left out of the
        // create: nothing is made on it (audit cmds-1).
        if built.md_left_out.iter().any(|d| d == name) {
            return false;
        }
        let ty = layout
            .content(name)
            .and_then(|c| c.get("type"))
            .and_then(|t| t.as_str());
        if matches!(ty, Some("ufs" | "hammer2" | "befs" | "redoxfs")) {
            checked += 1;
            let is_made = kind_at(sys, fam, &node).as_deref() == ty;
            if !is_made {
                unsigned.push(node);
            }
            return is_made;
        }
        // NTFS and exFAT: the format stage leaves them empty (BackOtter
        // makes neither), so they carry no UUID after it (audit r2stacks-2).
        // So are what another system has beside FreeBSD, its Linux swap too
        // (bsd-night U u02).
        let from = Family::of_layout(&layout.v);
        let content = layout.content(name);
        if content.is_some_and(|c| commands::passed_over(c, from, false)) {
            return false;
        }
        if illumos && ty == Some("zfs_member") {
            checked += 1;
            let is_made = kind_at(sys, fam, &node).as_deref() == Some("zfs_member");
            if is_made {
                assembled_seen = true;
            } else {
                unsigned.push(node);
            }
            return is_made;
        }
        let Some(want) = layout
            .content(name)
            .and_then(|c| c.get("uuid"))
            .and_then(|u| {
                u.as_str()
                    .map(str::to_string)
                    .or_else(|| u.as_u64().map(|n| n.to_string()))
            })
        else {
            return false;
        };
        checked += 1;
        let is_made = uuid_at(sys, fam, &node) == Some(want.to_ascii_lowercase());
        if !is_made {
            // A container load makes nothing on, as the plan's note says
            // (`Built::left_blank`): not missing, but said.
            if super::leftvg::on_device(layout, name).is_some() {
                // (Said of its group, below.)
            } else if let Some((_, ty)) = built.left_blank.iter().find(|(d, _)| d == name) {
                left_blank.push(left_blank_text(layout, &node, name, ty));
            } else {
                blank.push((name.to_string(), node.clone()));
                unsigned.push(node);
            }
        } else if matches!(
            ty,
            Some("linux_raid_member" | "crypto_LUKS" | "LVM2_member" | "zfs_member")
        ) {
            assembled_seen = true;
            let place = || {
                let src = sys.open_dev(&read_path(sys, fam, &node))?;
                crate::probe::md::state(&src)?.full_place()
            };
            if ty == Some("linux_raid_member") {
                in_place.extend(place().map(|n| (name.to_string(), n)));
            }
        }
        is_made
    };
    // The targets that have something of what a restore makes.
    let mut made_on = vec![];
    for (src, tgt) in &mapping.pairs {
        let Some(d) = layout.disk(src) else { continue };
        let mut is_any = false;
        if d.table.is_none() && !d.content.is_null() {
            let node = if illumos {
                format!("/dev/dsk/{tgt}")
            } else {
                format!("/dev/{tgt}")
            };
            is_any |= check_raw(&d.name, node);
        }
        for p in &d.parts {
            is_any |= check_raw(&p.name, commands::part_node(layout, d, tgt, p.number));
        }
        made_on.extend(is_any.then_some(src));
    }
    // An array that can do without a member: so does the open stage.  Said all
    // the same, as nothing else tells that the array lacks it.
    let mut lacking = vec![];
    for a in layout.arr(&["storage", "md_arrays"]) {
        let without = super::mdlacks::runs_without(a, &built.md_left_out, &blank, &in_place);
        for (node, said) in without.unwrap_or_default() {
            unsigned.retain(|n| *n != node);
            lacking.extend(said);
        }
    }
    // The open stage's way on (J14): assemble isn't done, and what it made
    // is there, closed, on tables that are the layout's.
    let tables = mapping.pairs.iter().all(|(src, tgt)| {
        matches!((layout.disk(src), system.disk(tgt)), (Some(d), Some(t)) if target::partition_done(d, t))
    });
    // (With --erase, the table of a restore that is known to be there may have no record
    // any more, as after a restart.)
    let cut_off = |(src, tgt): &(String, String)| {
        let t = system.disk(tgt);
        t.is_some_and(|t| partition_unfinished_on(layout, src, t, sys))
    };
    let stands = tables && !mapping.pairs.iter().any(cut_off);
    let is_known = has_booted || { snapshots.as_ref() }.is_some_and(|s| s.is_booted || s.is_done);
    let partitioned = out
        .iter()
        .find(|r| r.0 == Stage::Partition)
        .is_some_and(|r| match r.1 {
            State::Done => true,
            State::Nothing => sys.privileged && checked > 0,
            _ => sys.privileged && stands && is_known,
        });
    let closed = partitioned && unsigned.is_empty() && !open;
    // (Not this session's own assemble stage, stopped or failed: what it
    // made is open, not an earlier session's to open.)
    let openable = sys.privileged
        && tables
        && checked > 0
        && !unfinished_here(Stage::Assemble, layout, &mapping, sys)
        && unsigned.is_empty()
        && out
            .iter()
            .find(|r| r.0 == Stage::Assemble)
            .is_some_and(|r| matches!(r.1, State::NotDone | State::Partly));
    let why = if open {
        "still open".into()
    } else if closed {
        let mut said = lacking.clone();
        said.extend(left_blank);
        said.extend(super::leftvg::gone(layout));
        said.join("; ")
    } else if !partitioned {
        String::new()
    } else {
        let mut said = vec![format!("not made: {}", unsigned.join(", "))];
        said.extend(lacking.iter().cloned());
        said.join("; ")
    };
    out.push((
        Stage::Close,
        if closed { State::Done } else { State::NotDone },
        why,
    ));

    let mut problems = mapping.problems.clone();
    problems.extend(target::bystander_problems(
        layout,
        opts,
        &system,
        sys,
        &mapping,
        &built.made,
        &built.pools,
    ));
    problems.retain(|p| !p.contains("isn't blank"));
    let untold = known_as_made(&mut problems, layout, &mapping, &system, &built, sys);
    let unfinished = [Stage::Assemble, Stage::Format]
        .into_iter()
        .filter(|s| unfinished_here(*s, layout, &mapping, sys))
        .collect();
    let is_earlier = is_earlier(layout, &mapping, &system, sys) && !is_remade;
    let by_hand = anew::left(&mapping, &system, sys).booted;
    let mark = restore_mark_text(layout, &mapping);
    let is_marked = |path: String| sys.read(&path).is_some_and(|t| t == mark);
    let is_boot_cut = !has_booted && is_earlier && is_marked(boot_started_marker());
    // This session's restore of another backup, and its boot stage, ended.
    let other = other_snapshot(&mapping, &system, opts, sys).filter(|_| {
        has_booted
            && copy_marked(&restore_done_marker(), layout, &mapping, sys)
            && !is_marked(snapshots_done_marker())
    });
    let target = |tgt: &str| system.disk(tgt).filter(|t| target::is_erased(opts, t, sys));
    // (Where a btrfs of the snapshots belongs, its disk may have lost all of it.)
    let late = { built.filesystems.iter() }.filter(|(_, _, uuid)| {
        let uuid = uuid.as_deref().unwrap_or_default();
        { built.late.iter() }.any(|l| l.fs.eq_ignore_ascii_case(uuid))
    });
    let late_on: Vec<_> = late
        .map(|(node, ..)| anew::disks_of(&built, node))
        .collect();
    let is_late_on = |src: &String| late_on.iter().any(|on| on.is_empty() || on.contains(src));
    let may_be_source = mapping.pairs.iter().all(|(src, tgt)| {
        let is_any = made_on.contains(&src) || is_late_on(src);
        let disks = layout.disk(src).zip(target(tgt));
        let is_it = disks.is_some_and(|(d, t)| {
            !target::other_disk(d, &t.b) && !target::load_wrote(layout, d, t, sys)
        });
        !is_any || is_it
    });
    let found = Found::of(&Facts {
        seen: snapshots.as_ref(),
        is_root: sys.privileged,
        is_any_made: !made_on.is_empty(),
        is_earlier,
        other: other.map(|(snap, _)| snap),
        has_booted,
        has_booted_alone: has_booted && !by_hand && is_earlier,
        is_boot_cut,
        has_files: tree_up.then_some(restored),
        may_be_source,
    });
    let left_unfinished =
        found.is_complete() || restore_left_unfinished(layout, &mapping, &system, &out, opts, sys);
    let erases = mapping.pairs.iter().any(|(_, tgt)| target(tgt).is_some());
    Reading {
        rows: out,
        problems,
        untold,
        system,
        mapping,
        layout: prepared,
        built,
        imported,
        containers,
        openable,
        unfinished,
        left_unfinished,
        found,
        erases,
        unrecorded,
        missing,
        snapshots,
        assembled_seen: assembled_seen && !sys.exists(&restore_started_marker()),
        unsigned,
        tables,
        stands,
        lacking,
    }
}

impl Reading<'_> {
    /// The paths of the targets that `untold` is about.
    fn untold_paths(&self) -> Vec<String> {
        let tgts = self.untold.iter().filter_map(|p| p.str_field("target"));
        tgts.filter_map(|t| Some(self.system.disk(t)?.path()))
            .collect()
    }
}

/// Takes out of PROBLEMS what says of a target that what is on it isn't told
/// for this session's restore (`target::UNTOLD`), where it has the layout's
/// table and holds the very file systems that load made there (`asmade`): the
/// rows then say how far the restore is.  All of them or none.
fn known_as_made(
    problems: &mut Problems,
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    built: &commands::Built,
    sys: &Sys,
) -> Problems {
    let mut untold = problems.clone();
    untold.retain(|p| p.contains(target::UNTOLD));
    let tgts: Vec<&str> = untold.iter().filter_map(|p| p.str_field("target")).collect();
    let table = |tgt: &&str| {
        let mut pairs = mapping.pairs.iter().filter(|(_, t)| t == tgt);
        pairs.all(|(src, _)| {
            matches!((layout.disk(src), system.disk(tgt)), (Some(d), Some(t)) if target::partition_done(d, t))
        })
    };
    if tgts.is_empty()
        || !tgts.iter().all(table)
        || !super::asmade::as_made(&tgts, layout, mapping, system, built, sys)
    {
        return Problems::default();
    }
    problems.retain(|p| !p.contains(target::UNTOLD));
    untold
}

/// Load's own mount points for LAYOUT outside --target
/// (`commands::run_mounts`) with something mounted: a run that was killed
/// left it there.
fn left_in_run(layout: &Layout, system: &target::System) -> Vec<String> {
    let mut all = commands::run_mounts(layout);
    all.retain(|at| system.mounts.iter().any(|m| m.target == *at));
    all
}

/// Whether the snapshots stage made all in this session, for LAYOUT on MAPPING's
/// targets, of the snapshot OPTS name: the live system is complete then too.
fn snapshots_done(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> bool {
    sys.read(&snapshots_done_marker())
        .is_some_and(|t| t == restore_mark_text(layout, mapping))
        && other_snapshot(mapping, system, opts, sys).is_none()
}

/// Whether what is on MAPPING's targets may be an earlier session's restore: this one's
/// hasn't begun on them, nor made them all.
fn is_earlier(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    sys: &Sys,
) -> bool {
    let is_made = |(src, tgt): &(String, String)| {
        let disks = layout.disk(src).zip(system.disk(tgt));
        disks.is_none_or(|(d, t)| target::load_wrote(layout, d, t, sys))
    };
    !copy_marked(&restore_started_marker(), layout, mapping, sys)
        && (!mapping.pairs.iter().all(is_made) || sys.exists(&opened_marker()))
}

/// Why `--through` may not go on over what is on R's targets: that system may be
/// complete, and in use since (`Seen::doubt`).
pub(crate) fn in_doubt(r: &Reading<'_>, sys: &Sys) -> Option<String> {
    let seen =
        { r.snapshots.as_ref() }.filter(|_| is_earlier(&r.layout, &r.mapping, &r.system, sys))?;
    seen.doubt()
}

/// Whether this session's marks say its restore of LAYOUT onto these
/// targets began and didn't reach the end of its boot stage (audit list A,
/// entry 1).  Once the tree is closed, close's row reads done and the
/// rows of mount, restore and boot say nothing (they read not done or
/// unknown with nothing mounted), so only the marks can tell:
/// - restore.started is this layout's on these targets and restore.done
///   isn't (a restore stage that failed or stopped, then close);
/// - boot.started is, and there's no boot.done (a boot stage that failed);
/// - the open stage took the disks (opened, this layout's) and no boot
///   stage ran since (a resume after a reboot that stopped before boot);
/// - this session's load made something on a target (its record, or
///   `anew::Left`) and the copy (restore.done) or the boot stage (boot.done)
///   hasn't ended since: a lone `--through format`, or format alone over a
///   restore that had finished, or a failure whose marks are gone.  But not
///   where the boot stage ended on a copy made by hand (`anew::Left`).
///
/// With none of these (a reboot cleared them, or nothing of this
/// session's is on these targets) the tree decides, as before: a
/// `--only close` repair after a reboot, a run that ended, a loader repair
/// that booted.  ROWS are status's so far (boot's reads nothing on a
/// family whose boot stage has nothing to do).
fn restore_left_unfinished(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    rows: &[(Stage, State, String)],
    opts: &Options,
    sys: &Sys,
) -> bool {
    let mark = restore_mark_text(layout, mapping);
    let here = |path: String| sys.read(&path).is_some_and(|t| t == mark);
    let complete = restore_complete(layout, mapping, system, opts, sys);
    // (All snapshots made: boot had ended before that, perhaps in an earlier session.)
    let boot_marked =
        boot_done_here(layout, mapping, sys) || snapshots_done(layout, mapping, system, opts, sys);
    let booted = boot_marked
        || rows
            .iter()
            .any(|r| r.0 == Stage::Boot && r.1 == State::Nothing);
    let opened = here(opened_marker());
    let recorded = mapping.pairs.iter().any(|(src, tgt)| {
        matches!(
            (layout.disk(src), system.disk(tgt)),
            (Some(d), Some(t)) if target::load_wrote(layout, d, t, sys)
        )
    });
    let left = anew::left(mapping, system, sys);
    (copy_marked(&restore_started_marker(), layout, mapping, sys) && !complete)
        || (here(boot_started_marker()) && !booted)
        || (opened && !boot_marked && !(booted && complete))
        || ((recorded && !opened || left.here) && !(complete && booted) && !left.booted)
}

/// What this session's marks say of its restore onto these targets, and the lists on
/// its btrfs's.
struct Marks {
    /// Its boot stage ran to the end (boot.done): the document's `marks.boot`.
    boot_mark: bool,
    /// So it did, or the snapshots stage, which comes after it, made them all.
    booted: bool,
    /// Its copy of the snapshot asked for is complete.
    complete: bool,
    /// Its boot stage ran to the end on a copy made by hand.
    by_hand: bool,
    /// Nothing but close is left to run.
    finished: bool,
}

fn marks_of(r: &Reading<'_>, opts: &Options, sys: &Sys) -> Marks {
    let is_done = r.snapshots.as_ref().is_some_and(|s| s.is_done);
    let boot_mark = boot_done_here(&r.layout, &r.mapping, sys);
    let booted = boot_mark || is_done;
    let complete = restore_complete(&r.layout, &r.mapping, &r.system, opts, sys);
    let by_hand = anew::left(&r.mapping, &r.system, sys).booted;
    // (The marks outlive a table wiped by hand since: then all is to be done.  Not where
    // only the record of it isn't there, which the row reads as not done with --erase.)
    let wiped = !r.stands;
    Marks {
        boot_mark,
        booted,
        complete,
        by_hand,
        finished: ((complete && booted || by_hand) && r.found != Found::Complete || is_done)
            && !wiped,
    }
}

/// The stage to run next, as text mode names it after `next:` and the status
/// document in `next`: the one place that decides it (None: every stage is
/// done).  `next_stage` goes by the rows, and these go before them:
///
/// - Once the copy and the boot stage ran, and no snapshot is still to be made,
///   only close is left, whatever it left open or couldn't find as it failed.
///   So it is once the snapshots stage, which comes after boot, made them all.
///   The rows then read mount, or assemble where that opened something, as not
///   done; but to mount or to make that again leads nowhere.  Text mode said so
///   until 2027-01-01.
/// - A system that is complete, or may be, while its snapshots are still to
///   come (`Found::is_kept`): never partition, assemble or format, which would erase
///   it.  What is there is opened, or mounted; where something isn't there,
///   close is named, and `kept_text` says how to go on (user, 2027-01-02).
/// - What assemble made is there, closed: open comes before mount, which
///   would fail on a closed container (audit review P-2).  The document said
///   mount until 2027-01-01, and open only in `resume.stages`.
/// - The system's files are in the tree, and nothing says who copied them
///   (`Reading::unrecorded`), which the two modes' rows read differently.  If
///   the boot stage ran on them, the snapshots stage is next if the plan has
///   one, then close.  If they were copied by hand after this session's load
///   made the file systems, or --repo names no backup to copy from, boot is.
///   Else the copy may have been cut short: restore is, as it copies only
///   what is missing.  (`doubt_shown` comes with both.)
fn next_of(r: &Reading<'_>, marks: &Marks, opts: &Options, sys: &Sys) -> Option<Stage> {
    let mut stage = next_stage(&r.rows, &r.unfinished, r.left_unfinished, r.assembled_seen)?;
    if marks.finished {
        return Some(Stage::Close);
    }
    let left = |s: Stage| {
        let is_left = |x: &(Stage, State, String)| !matches!(x.1, State::Done | State::Nothing);
        r.rows.iter().any(|x| x.0 == s && is_left(x))
    };
    if erases(stage) && r.found.is_kept() {
        // (Not root, nothing of it can be seen.)
        if !sys.privileged {
            return None;
        }
        if r.openable {
            return Some(Stage::Open);
        }
        if lacks(r).is_some() {
            return Some(Stage::Close);
        }
        // Only the record of its table isn't there, as --erase is given.
        let on = [Stage::Mount, Stage::Restore, Stage::Boot, Stage::Snapshots];
        stage = on.into_iter().find(|s| left(*s)).unwrap_or(Stage::Close);
    }
    let by_hand = || anew::by_hand(&r.layout, opts, &r.system, sys, &r.mapping, &r.built);
    let no_boot = |x: &(Stage, State, String)| x.0 == Stage::Boot && x.1 == State::Nothing;
    // The boot stage ran: the other snapshots, if the plan has them, then close.
    let after_boot = if left(Stage::Snapshots) {
        Stage::Snapshots
    } else {
        Stage::Close
    };
    Some(match stage {
        Stage::Mount if r.openable => Stage::Open,
        Stage::Restore | Stage::Boot | Stage::Snapshots | Stage::Close if r.unrecorded => {
            if !marks.booted && opts.repo.is_some() && !by_hand() {
                Stage::Restore
            } else if marks.booted || r.rows.iter().any(no_boot) {
                after_boot
            } else {
                Stage::Boot
            }
        }
        stage => stage,
    })
}

/// Whether S makes anew what is on the disks.
fn erases(s: Stage) -> bool {
    matches!(s, Stage::Partition | Stage::Assemble | Stage::Format)
}

/// What a restore makes that isn't on R's targets, by the rows; None: it is all there,
/// though it may be closed.
fn lacks(r: &Reading<'_>) -> Option<String> {
    if r.openable {
        return None;
    }
    let row = |s: Stage| r.rows.iter().find(|x| x.0 == s);
    let why = |s: Stage| row(s).map(|x| x.2.as_str()).unwrap_or_default();
    // (Closed, the other rows can't see what is behind it.)
    if !r.unsigned.is_empty() {
        return Some(format!("not made: {}", r.unsigned.join(", ")));
    }
    if !r.tables {
        return Some(why(Stage::Partition).to_string());
    }
    let is_left = |s: &Stage| row(*s).is_some_and(|x| !matches!(x.1, State::Done | State::Nothing));
    let of = [Stage::Assemble, Stage::Format].into_iter().find(is_left)?;
    Some(format!("{}: {}", of.name(), why(of)))
}

/// What to do about a system that is complete, or may be (`Found::is_kept`), where something
/// that a restore makes isn't there: no stage that erases it, and why.
pub(crate) fn kept_text(r: &Reading<'_>, sys: &Sys) -> Option<String> {
    if !sys.privileged || !r.found.is_kept() {
        return None;
    }
    let lacks = lacks(r)?;
    let what = match r.found {
        Found::Complete => {
            "The system was complete, and not all its btrfs snapshots are made yet, but"
        }
        Found::Booted => {
            "The boot stage ran on the system there, and not all its btrfs snapshots are made yet, but"
        }
        _ => "A system that may be complete is there, but",
    };
    let then = if r.found.is_complete() {
        "--only snapshots with --repo, then --only close"
    } else {
        "then ask status again"
    };
    Some(format!(
        "{what} not all that a restore makes is there now ({lacks}).  Don't run partition, assemble or format, nor --through, which may run them: they would erase that system.  Make or repair what is missing by hand.  Then: --only open (where the disks are encrypted, or hold LVM, RAID or a pool), --only mount, {then}.  Only if nothing there is needed, start again: --only partition with --erase, then --through close"
    ))
}

/// What is still to come of R's system: `kept_text`, where something it needs is missing
/// (--through would make that anew), else `Seen::to_come`.
pub(crate) fn to_come(r: &Reading<'_>, is_told: bool, sys: &Sys) -> Option<String> {
    kept_text(r, sys).or_else(|| {
        let seen = r.snapshots.as_ref()?;
        let open = if r.openable { "--only open, then " } else { "" };
        let how = if r.erases {
            // (After a restart no record says that load wrote the table, so the partition
            // stage would run first.)
            format!("{open}--only mount (unless the tree is mounted), --only snapshots with --repo, then --only close.  Don't run this load with --erase and --through: after a restart that erases this system")
        } else {
            format!("{open}this load with --repo and --through close")
        };
        seen.to_come(&how, is_told || seen.is_booted)
    })
}

/// What status says, in both modes, before it names NEXT: that the system there may be
/// complete, and in use since (user, 2027-01-02).
fn doubt_shown(r: &Reading<'_>, marks: &Marks, next: Option<Stage>) -> Option<String> {
    const GOES_OVER: &str = "a restore or a boot stage over it undoes what was changed there since";
    let (why, does) = match &r.found {
        _ if marks.finished => return None,
        Found::Other(why) | Found::MayBe(why) | Found::Unsaid(why) | Found::BootCut(why) => {
            (why, GOES_OVER)
        }
        Found::MayBeSource(why) if next == Some(Stage::Partition) => {
            (why, "the partition stage erases it")
        }
        Found::MayBeSource(why) => (why, GOES_OVER),
        // (No snapshot is to come: the other stages are named as ever.)
        Found::MayBeEnded(why) if matches!(next, None | Some(Stage::Restore | Stage::Boot)) => {
            (why, GOES_OVER)
        }
        _ => return None,
    };
    Some(format!("{why}.  If it is complete, {does}"))
}

/// Whether no NEXT is named as status, not run as root, can't see the system that R's
/// targets may hold.
fn is_blind(r: &Reading<'_>, next: Option<Stage>, sys: &Sys) -> bool {
    next.is_none() && !sys.privileged && r.found.is_kept()
}

/// DOUBT (`doubt_shown`), and what to do about it, for text mode.
fn doubt_text(r: &Reading<'_>, doubt: &str, next: Option<Stage>, sys: &Sys) -> String {
    let is_closed = |x: &(Stage, State, String)| {
        x.0 == Stage::Assemble && matches!(x.1, State::NotDone | State::Partly)
    };
    let then = if r.erases {
        // (--through may begin with the partition stage then.)
        "--only boot, --only snapshots with --repo, then --only close"
    } else {
        "then --through close"
    };
    if matches!(r.found, Found::Other(_)) && next != Some(Stage::Close) {
        return format!(
            "Careful: {doubt}.  To go on with that one, name it with --snapshot.  Only if nothing there is needed, restore the one you asked for: --only partition with --erase, then --through close"
        );
    }
    let (ended, over) = match (&r.found, next) {
        (Found::Unsaid(_) | Found::BootCut(_), _) => (
            "  If all files are there, leave the restore out: --only boot, --only snapshots with --repo, then --only close.",
            "go on with a copy that was cut short, or to restore over it all the same",
        ),
        (Found::MayBeEnded(_), None) => (
            "  If the restore had ended, nothing is left to do.",
            "go on with a copy that was cut short, or to restore over it all the same",
        ),
        (Found::MayBeEnded(_), _) => (
            "  If the restore had ended, only --only close is left; if all files are back and only the boot stage is missing, run --only boot before it.",
            "go on with a copy that was cut short, or to restore over it all the same",
        ),
        _ => ("", "restore over it all the same"),
    };
    let again = if matches!(r.found, Found::Unsaid(_) | Found::BootCut(_)) {
        ".  Only if nothing there is needed, start again: --only partition with --erase, then --through close"
    } else {
        ""
    };
    let to_do = match next {
        _ if !sys.privileged => ".  Run status as root".to_string(),
        // (`kept_text` comes next.)
        Some(Stage::Close) => ".".to_string(),
        Some(Stage::Partition) => {
            ".  If you restored it before, don't run that: leave --erase out, run --only open, then ask status again".to_string()
        }
        Some(Stage::Open) => ".  Run --only open first, then ask status again".to_string(),
        None if r.rows.iter().any(is_closed) => {
            ".  Run --only open first, then ask status again".to_string()
        }
        Some(Stage::Restore | Stage::Boot) => {
            format!(".  Look at it in the tree first.{ended}  To {over}: --only restore with --repo, {then}{again}")
        }
        _ => {
            format!(".{ended}  To look at it: --only mount.  To {over}: --only mount, --only restore with --repo, {then}{again}")
        }
    };
    format!("Careful: {doubt}{to_do}")
}

/// The stage the rows give: before close, the first one
/// not done; once the tree's closed, close counts as the last one done,
/// and there's none (None: "nothing; every stage is done"), unless a
/// stage of UNFINISHED (`Reading::unfinished`) began in this session and
/// didn't end: then the first of them.  Close reads done once nothing is
/// open and every filesystem's UUID is on its device, which a format
/// stage stopped after its last mkfs leaves too (before its subvolumes,
/// default and quotas): `next` was null and `all_done` true under a
/// `format partly` row, and bko-rescue's Try again ended Done with
/// nothing restored (audit Batch 6 re-check, exec-1 J1).  Else, while
/// `left_unfinished` (`Reading::left_unfinished`: this session's restore
/// didn't reach the end of its boot stage, by its marks, or snapshots are
/// still to be made), the first of mount, restore, boot and snapshots not
/// done: mount, as the tree is closed, so
/// the copy or the boot stage runs again only once it's mounted again
/// (audit list A, entry 1: `--only close` after a failed restore or boot
/// stage, or a lone `--through format`, read "every stage is done").
/// Other rows under a closed tree say nothing (mount, restore and boot
/// read not done or unknown with nothing mounted, format and assemble
/// partly or not done with containers closed), so they don't count.
fn next_stage(
    rows: &[(Stage, State, String)],
    unfinished: &[Stage],
    left_unfinished: bool,
    assembled_seen: bool,
) -> Option<Stage> {
    if rows.last().is_some_and(|r| r.1 == State::Done) {
        let before_close = || rows.iter().take_while(|r| r.0 != Stage::Close);
        let stopped = before_close()
            .find(|r| unfinished.contains(&r.0) && !matches!(r.1, State::Done | State::Nothing))
            .map(|r| r.0);
        if stopped.is_some() || !left_unfinished {
            return stopped;
        }
        return Some(
            before_close()
                .find(|r| {
                    matches!(r.0, Stage::Mount | Stage::Restore | Stage::Boot | Stage::Snapshots)
                        && !matches!(r.1, State::Done | State::Nothing)
                })
                .map_or(Stage::Mount, |r| r.0),
        );
    }
    let first = rows
        .iter()
        .take_while(|r| r.0 != Stage::Close)
        .find(|r| !matches!(r.1, State::Done | State::Nothing))
        .map_or(Stage::Close, |r| r.0);
    if first == Stage::Assemble && closed_after_a_stop_in_making(rows, unfinished, assembled_seen) {
        return Some(Stage::Partition);
    }
    Some(first)
}

/// After a stop or failure in assemble or format (UNFINISHED holds it), or
/// an assemble that ran on these disks and no copy began since
/// (ASSEMBLED_SEEN, `Reading::assembled_seen`: a `--through assemble` that
/// ended leaves no mark), and a close that let go of everything (close's row says only
/// "not made: ...", its word when nothing of load's is open): assemble
/// can't make again over what it made, and close's own note (exec.rs,
/// `closed_before_made`) says to start again with `--only partition
/// --erase`, so `next` is partition, not assemble (audit review P-3, and
/// its residual).  After the partition stage alone (then close) no raw
/// device carries assemble's labels, and assemble stays next.
fn closed_after_a_stop_in_making(
    rows: &[(Stage, State, String)],
    unfinished: &[Stage],
    assembled_seen: bool,
) -> bool {
    (assembled_seen
        || unfinished
            .iter()
            .any(|s| matches!(s, Stage::Assemble | Stage::Format)))
        && rows.last().is_some_and(|r| {
            r.0 == Stage::Close && r.1 == State::NotDone && r.2.starts_with("not made: ")
        })
}

pub fn run(layout: &Layout, opts: &Options, sys: &Sys) -> (u8, String, String) {
    let r = read(layout, opts, sys);
    let (rows, problems) = (&r.rows, r.problems.texts());
    let mut out = format!(
        "# bko-holt load status for {} (target tree {})\n",
        opts.layout, opts.target
    );
    // The disks --only-disk and --exclude-disk leave alone, as plan lists them.
    for n in r
        .mapping
        .notes
        .0
        .iter()
        .filter(|n| n.code == super::codes::NoteCode::Bystanders)
    {
        out.push_str("# ");
        out.push_str(&n.to_string());
        out.push('\n');
    }
    if !problems.is_empty() {
        out += "# The disks can't all be matched to the layout:\n";
        for p in &problems {
            out += &format!("#   - {p}\n");
        }
        return (EXIT_PLAN_PROBLEMS, out, STATUS_PROBLEMS.into());
    }
    for (stage, state, why) in rows {
        out += &format!(
            "{:<10} {:<14}{}\n",
            stage.name(),
            state.word(),
            if why.is_empty() {
                String::new()
            } else {
                format!(" ({why})")
            }
        );
    }
    let marks = marks_of(&r, opts, sys);
    let next = next_of(&r, &marks, opts, sys);
    // Status alone knows the restore there (`known_as_made`): a run is refused
    // without --erase.  With it, a stage that makes something does so over the
    // restore, as `--only format` once the copy began, or `--through` while
    // what assemble made is closed.
    let untold = r.untold_paths();
    if next.is_some() && !untold.is_empty() {
        let erase: Vec<String> = untold.iter().map(|p| format!("--erase {p}")).collect();
        out += &format!(
            "# Give {} with the next stage, or it is refused: nothing on the disk shows that it is this session's restore.  With it, partition, assemble and format make their part anew over what is there (--only always does, --through where the stage isn't done above); open, mount, restore, boot and close wipe nothing\n",
            erase.join(" ")
        );
    }
    // The rows read the disks: a copy cut short looks the same there, closed.
    // (After a boot stage here, a repair without a copy: nothing to say.)
    let unsure = next.is_none()
        && !copy_marked(&restore_done_marker(), layout, &r.mapping, sys)
        && !boot_done_here(layout, &r.mapping, sys)
        && !snapshots_done(layout, &r.mapping, &r.system, opts, sys);
    let doubt = doubt_shown(&r, &marks, next);
    // (With DOUBT, no line sends anyone to a copy but its own.)
    if unsure && doubt.is_none() {
        out += "# This system has no record of the copy: it restarted since, or the files were restored by hand.  Whether they all came back can't be seen from here.  If a power cut or a crash stopped the restore, go on with --only open, --only mount, then --through close with --repo, which copies what is missing; or start again: --only partition with --erase, then --through close\n";
    }
    // Its row reads done, as the files are there, so --through skips it.
    let reads_done = |x: &(Stage, State, String)| x.0 == Stage::Restore && x.1 == State::Done;
    if next == Some(Stage::Restore) && doubt.is_none() && rows.iter().any(reads_done) {
        out += "# The system's files are there, but this session has no record that their copy ended.  --only restore copies what is missing, and deletes nothing; if you know that they are all back, go on with --only boot\n";
    }
    // Close alone is left, and it will fail again for the same reason.
    let close_lacks = |x: &(Stage, State, String)| {
        x.0 == Stage::Close && x.1 == State::NotDone && x.2.starts_with("not made: ")
    };
    if marks.finished && next.is_some() && rows.iter().any(close_lacks) {
        out += "# The files are back and the boot stage ran, but close doesn't find all that the restore made (its line above), and fails until it is there.  Make what is missing by hand, then run --only close; or start again: --only partition with --erase, then --through close\n";
    }
    // (The system is complete, or may be: nothing here sends it to a stage that erases.)
    let is_unsure = unsure || doubt.is_some() || is_blind(&r, next, sys);
    out.extend(doubt.map(|d| format!("# {}\n", doubt_text(&r, &d, next, sys))));
    out.extend(to_come(&r, false, sys).map(|text| format!("# {text}\n")));
    match next {
        None if is_unsure => out += "next: nothing that can be seen from here\n",
        None => out += "next: nothing; every stage is done\n",
        Some(s) => out += &format!("next: {}\n", s.name()),
    }
    (EXIT_OK, out, String::new())
}

/// What status prints on standard error when the disks can't be matched.
const STATUS_PROBLEMS: &str = "bko-holt load: status: see the problems above\n";

/// Under --json, the restore that began on a target in this session
/// (restore.started) is never made anew under (J19): a run in which
/// assemble or format would run, with no partition stage of its own wiping
/// the targets first, is refused on each target the restore began on, a
/// `remake_after_restore` per stage.  WOULD is what the run would run
/// (`plan::would_run`).
pub(crate) fn remake_problems(
    mapping: &target::Mapping,
    system: &target::System,
    would: &super::plan::WouldRun,
    sys: &Sys,
) -> Vec<Problem> {
    if would.partition || would.remaking.is_empty() {
        return Vec::new();
    }
    let begun = restore_started_on(sys);
    let mut out = Vec::new();
    for (src, tgt) in mapping.pairs.iter().filter(|(_, t)| begun.contains(t)) {
        let path = system
            .disk(tgt)
            .map_or_else(|| format!("/dev/{tgt}"), target::TargetDisk::path);
        for st in &would.remaking {
            let text = format!(
                "{src} -> {path}: {} would make what it makes anew there, over the copy this session's restore began on it; to start again, run --only partition with --erase {path}, which wipes it first",
                st.name()
            );
            out.push(
                Problem::new(ProblemCode::RemakeAfterRestore, text)
                    .with("disk", src)
                    .with("target", tgt)
                    .with("stage", st.name()),
            );
        }
    }
    out
}

/// Whether a run that does WOULD copies over what the disks hold: it has no
/// partition or format stage of its own making them anew first.
fn copies_over(would: &super::plan::WouldRun) -> bool {
    would.restore && !would.partition && !would.remaking.contains(&Stage::Format)
}

/// Another snapshot's copy is never gone on with (`other_snapshot`), in
/// text mode too: a run that would copy over it (`copies_over`) is refused
/// on each target, an `other_snapshot`.  WOULD is what the run would run.
pub(crate) fn snapshot_problems(
    mapping: &target::Mapping,
    system: &target::System,
    would: &super::plan::WouldRun,
    opts: &Options,
    sys: &Sys,
) -> Vec<Problem> {
    if !copies_over(would) {
        return Vec::new();
    }
    mapping
        .pairs
        .iter()
        .filter_map(|(src, tgt)| Some((src, tgt, other_onto(tgt, system, opts, sys)?)))
        .map(|(src, tgt, (snap, sure))| {
            let (of, given) = (of_other(&snap, sure), given_snapshot(opts, sys));
            let path = system
                .disk(tgt)
                .map_or_else(|| format!("/dev/{tgt}"), target::TargetDisk::path);
            // Never named where it may be the other disk's.
            let snap = sure.then_some(snap);
            let that = snap.as_deref().map_or_else(String::new, |snap| {
                let of = short_snapshot(snap);
                format!("give --snapshot {of} to go on with that one; ")
            });
            let text = format!(
                "{src} -> {path}: the copy this session's restore began on it is {of}, not {given}, and a copy deletes nothing, so files of both would be there; {that}to start again, run --only partition with --erase {path}, which wipes it first"
            );
            Problem::new(ProblemCode::OtherSnapshot, text)
                .with("disk", src)
                .with("target", tgt)
                .with("snapshot", snap)
                .with("given", opts.snapshot.as_str())
        })
        .collect()
}

/// Such a run's note where nothing says whether the copy it goes on with is
/// of its own snapshot (`unsure_snapshot`).
pub(crate) fn snapshot_note(
    mapping: &target::Mapping,
    system: &target::System,
    would: &super::plan::WouldRun,
    opts: &Options,
    sys: &Sys,
) -> Option<Note> {
    if !copies_over(would) {
        return None;
    }
    let erase = erase_first(mapping, system);
    let text = if let Some(said) = unsure_snapshot(mapping, system, opts, sys) {
        format!("WARNING: {said}, so this run takes it for that one; {erase}")
    } else if unrecorded_copy(mapping, system, opts, sys) {
        format!(
            "WARNING: this system has no record of which backup was being copied onto the disks before (it restarted since). If that wasn't {}, a newer one made meanwhile say, files of both will be there, as a copy deletes nothing; {erase}",
            short_snapshot(&opts.snapshot)
        )
    } else {
        return None;
    };
    Some(Note::new(NoteCode::SnapshotUnchecked, text))
}

/// `load LAYOUT --only status --json` (holt-json.md, "bko-holt-status"):
/// status's rows as a document, with the session's marks, each target's
/// identity, the temporary keys, whether "Go on" can be offered, and
/// what's open.  Standard error is text mode's for the same arguments.
pub fn json_run(layout: &Layout, opts: &Options, sys: &Sys) -> (u8, String, String) {
    let doc = status_doc(layout, opts, sys);
    let code = doc.get_u64("exit").map_or(EXIT_PLAN_PROBLEMS, |c| c as u8);
    let err = if code == EXIT_OK {
        String::new()
    } else {
        STATUS_PROBLEMS.to_string()
    };
    (code, super::jsonout::line(&doc), err)
}

/// The stages Go on runs, each `--only STAGE --commit`, when it opens
/// (J14): open, then mount unless the tree is up, restore unless this
/// session's copy is complete (its mark, COMPLETE: the row can't see a
/// closed tree) or seen, boot unless it has nothing to do, or this session's
/// boot ran (BOOTED) or its row is done and restore doesn't run, which takes
/// boot.done away, the snapshots stage where the plan has it and it isn't
/// done, or restore runs, and close.  Never assemble or format: what they
/// made is opened.  COMPLETE too where the boot stage ran on files with no
/// record: `next_of` doesn't go back to restore either.
fn resume_stages_opening(
    rows: &[(Stage, State, String)],
    complete: bool,
    booted: bool,
) -> Vec<&'static str> {
    let st = |s: Stage| rows.iter().find(|r| r.0 == s).map(|r| r.1);
    let mut out = vec![Stage::Open.name()];
    for s in [Stage::Mount, Stage::Restore, Stage::Boot] {
        let copies = out.contains(&Stage::Restore.name());
        let is_done = match s {
            Stage::Restore => complete || st(s) == Some(State::Done),
            Stage::Boot => !copies && (booted || st(s) == Some(State::Done)),
            _ => st(s) == Some(State::Done),
        };
        if !is_done && st(s) != Some(State::Nothing) {
            out.push(s.name());
        }
    }
    let snapshots = st(Stage::Snapshots);
    if snapshots.is_some_and(|x| x != State::Done || out.contains(&Stage::Restore.name())) {
        out.push(Stage::Snapshots.name());
    }
    out.push(Stage::Close.name());
    out
}

/// The status document's `temporary_keys`: the builders' asks and each
/// ZFS encryption root's (as the plan's `keys` gives them) whose only key
/// is load's, with whether its file is still there; and, when `LOST_MATTERS`
/// (the copy began or they're open, and boot hasn't run), why each gone
/// one is no Go on.
fn temporary_keys(
    opts: &Options,
    r: &Reading<'_>,
    sys: &Sys,
    lost_matters: bool,
) -> (Vec<Value>, Vec<String>) {
    let zfs = super::jsonout::zfs_key_asks(&r.layout, opts, &r.built, &r.problems);
    let mut why = Vec::new();
    let keys = r
        .built
        .keys
        .iter()
        .chain(&zfs)
        .filter(|k| k.unlock == "temporary" && !k.given)
        .filter_map(|k| {
            let path = temporary_key(k)?;
            let name = k.names.first().cloned().unwrap_or_default();
            let kept = sys.exists(&path);
            if !kept && lost_matters {
                why.push(format!("{name}: its temporary key {path} is gone, and boot hasn't added the restored key file, so it can't be opened again"));
            }
            Some(Obj::new().set("name", name).set("kept", kept).build())
        })
        .collect();
    (keys, why)
}

fn status_doc(given: &Layout, opts: &Options, sys: &Sys) -> Value {
    let mut r = read(given, opts, sys);
    // bko-rescue acts on the document, and its Go on gives no --erase, so it
    // would be refused on a target that only status can tell
    // (`Reading::untold`): that stays a problem while a stage is left to run.
    let marks_now = marks_of(&r, opts, sys);
    let next = next_of(&r, &marks_now, opts, sys);
    if next.is_some() {
        r.problems.extend(std::mem::take(&mut r.untold));
    }
    let layout = &*r.layout;
    let ok = r.problems.is_empty();
    let row = |s: Stage| r.rows.iter().find(|x| x.0 == s).map(|x| x.1);
    let uuids = target::layout_uuids(layout);
    let pairs: Vec<(&super::layout::Disk, &target::TargetDisk)> = r
        .mapping
        .pairs
        .iter()
        .filter_map(|(s, t)| Some((layout.disk(s)?, r.system.disk(t)?)))
        .collect();
    let recorded: Vec<&str> = pairs
        .iter()
        .filter(|(d, t)| target::load_wrote(layout, d, t, sys))
        .map(|(_, t)| t.b.name.as_str())
        .collect();
    let seen = r.snapshots.as_ref();
    let started = restore_started_here(layout, sys);
    // FINISHED: nothing is left but close, which needs nothing opened, so Go
    // on never opens (nor needs a key).
    let Marks {
        boot_mark,
        booted,
        complete,
        by_hand,
        finished,
    } = marks_now;

    let stages: Vec<Value> = if ok {
        r.rows
            .iter()
            .map(|(s, st, why)| {
                Obj::new()
                    .set("name", s.name())
                    .set("state", st.json_word())
                    .set("why", why.as_str())
                    .build()
            })
            .collect()
    } else {
        Vec::new()
    };
    let next = next.filter(|_| ok);
    // After a reboot the marks are gone and close's row reads done
    // (nothing is open), so `next` is null though the copy may not have
    // finished: while a target this session has no record of holds an
    // earlier restore open could take (`target::resumable`, as Go on's
    // opening reads it) and no boot mark says this session's boot ran,
    // it isn't all done (holt-json.md open question 41).  `next` stays as
    // the rows give it; text mode has no `all_done`.
    let earlier_restore = pairs.iter().any(|(d, t)| {
        !recorded.contains(&t.b.name.as_str()) && target::resumable(layout, d, t).is_ok()
    });
    let doubt = doubt_shown(&r, &marks_now, next).filter(|_| ok);
    let all_done = ok
        && next.is_none()
        && !(earlier_restore && !booted)
        // (A list there says that snapshots are to come, whoever's disk it is on.)
        && !seen.is_some_and(Seen::may_be_to_come)
        && doubt.is_none()
        && !is_blind(&r, next, sys);
    let there = copied_snapshot(&r.mapping, &r.system, sys);
    let marks = Obj::new()
        .set("partitioned", recorded.clone())
        .set("restore_started", started)
        .set("restore_complete", complete)
        .set("boot", boot_mark)
        .set(
            "snapshot",
            there.as_ref().filter(|x| x.1).map(|x| x.0.as_str()),
        );
    let targets: Vec<Value> = pairs
        .iter()
        .map(|(d, t)| {
            Obj::new()
                .set("source", d.name.as_str())
                .set("node", t.b.name.as_str())
                .set("ours", t.is_ours(d, &uuids))
                .set("same_identity", target::same_identity(d, &t.b))
                .set("recorded", recorded.contains(&t.b.name.as_str()))
                // Whether open may take it with no record (J14).
                .set("resumable", target::resumable(layout, d, t).is_ok())
                .build()
        })
        .collect();

    // Go on opens first (J14, the open stage): the targets this session
    // has no record of hold an earlier restore (`target::resumable`), or
    // what assemble made is there, closed (`openable`).
    let unrecorded: Vec<&target::TargetDisk> = pairs
        .iter()
        .filter(|(_, t)| !recorded.contains(&t.b.name.as_str()))
        .map(|(_, t)| *t)
        .collect();
    let refused: Vec<(&target::TargetDisk, target::NotResumable)> = pairs
        .iter()
        .filter(|(_, t)| !recorded.contains(&t.b.name.as_str()))
        .filter_map(|(d, t)| target::resumable(layout, d, t).err().map(|w| (*t, w)))
        .collect();
    let assembled_row = row(Stage::Assemble);
    let opening = ok
        && refused.is_empty()
        && !finished
        && (r.openable
            || (!unrecorded.is_empty() && matches!(assembled_row, Some(State::Done | State::Nothing))));

    // The containers whose only key is one load made: lost (gone before
    // boot added the restored key file) once the copy began on them or
    // they're open, since then a rerun can't make them anew; and when Go
    // on opens, every one the open stage couldn't open (`key_lost`).
    let assembled = matches!(assembled_row, Some(State::Done | State::Partly));
    // Once boot's key steps ran (keys.done), the restored key files open
    // them and the temporary keys are wiped on purpose.
    let keys_done = sys.exists(&keys_done_marker());
    let (temporary, mut why) = temporary_keys(
        opts,
        &r,
        sys,
        !opening && !booted && !r.found.is_complete() && !keys_done && (started || assembled),
    );
    if opening {
        why.extend(lost_key_problems(layout, opts, &r.built, sys).into_iter().map(|p| p.text));
    }

    // A system that is complete, or may be, where something isn't there (`next` is close).
    let kept = kept_text(&r, sys).filter(|_| ok);
    let is_kept = kept.is_some();
    why.extend(kept);

    // Whether "Go on" is safe: only on disks this session's partition
    // stage wrote, or an earlier restore's that open takes (never the old
    // system's own disk, J19), no temporary key lost, and nothing made anew
    // over this session's restore (J14), nor another snapshot copied over it.
    if let Some((snap, sure)) = other_snapshot(&r.mapping, &r.system, opts, sys) {
        let of = if sure {
            let (of, given) = (short_snapshot(&snap), given_snapshot(opts, sys));
            format!("snapshot {of}, not {given}")
        } else {
            "going by its name: another disk has its serial number".into()
        };
        why.insert(
            0,
            format!("the copy on these disks is of another backup ({of})"),
        );
    }
    if !ok {
        why.insert(0, "the disks can't all be matched to the layout".into());
    } else if is_blind(&r, next, sys) {
        why.insert(
            0,
            "status isn't run as root, so what the disks hold can't be seen".into(),
        );
    }
    // Whether the system is complete, and maybe in use since, only the lists on the
    // disks tell after a restart: Go on opens those first, and is asked for again.
    let is_unseen = matches!(r.found, Found::MayBe(_) | Found::MayBeSource(_))
        && seen.is_some_and(|s| s.unseen.is_some())
        && ok
        && refused.is_empty()
        && !finished;
    if let Found::BootCut(doubt) = &r.found {
        why.extend(ok.then(|| doubt.clone()));
    }
    let is_other = seen.is_some_and(|s| s.other.is_some());
    why.extend(seen.filter(|_| is_other || is_unseen && !opening).and_then(Seen::doubt));
    why.extend(r.untold_paths().iter().map(|path| {
        format!("{path}: every stage is done, but only status can tell that what is on it is this session's restore, and any other run is refused; to start again, run --only partition with --erase {path}, which wipes it first")
    }));
    for (t, w) in &refused {
        why.push(format!(
            "{}: {}, and this session has no record that load's partition stage wrote it (a reboot forgets them)",
            t.path(),
            w.text()
        ));
    }
    if ok && refused.is_empty() && !unrecorded.is_empty() && !opening {
        let missing = r
            .rows
            .iter()
            .find(|x| x.0 == Stage::Assemble)
            .map(|x| x.2.clone())
            .unwrap_or_default();
        why.push(format!("what assemble made isn't all there to open, and this session has no record that load's partition stage wrote the disks, so it can't be made again over them ({missing})"));
    }
    // Go on never runs assemble or format when it opens.  With nothing to
    // open, format's row reads the file systems as they are: not all
    // there means the first run stopped before format ended, and only
    // Start again makes them (behind containers the row can't tell until
    // they're open; mount then fails on what's missing).  In the session
    // its partition stage ran in, the mark tells, whatever is there.
    if opening && anew::left(&r.mapping, &r.system, sys).due {
        why.push("no format stage has ended since this session's partition stage, and Go on opens what's there without making anything; start again".into());
    } else if opening
        && !is_kept
        && (matches!(assembled_row, Some(State::Nothing))
            || !r.built.bare_groups_alone().is_empty())
        && !matches!(row(Stage::Format), Some(State::Done | State::Nothing))
    {
        let missing = r
            .rows
            .iter()
            .find(|x| x.0 == Stage::Format)
            .map(|x| x.2.clone())
            .unwrap_or_default();
        why.push(format!("the file systems format makes aren't all there ({missing}), and Go on after a reboot opens what's there without making anything; start again"));
    }
    // (The boot stage ran on files with no record: `next_of` has restore behind it, also
    // where they can't be seen, as the tree is closed.)
    let is_live = r.found.is_complete();
    let copied = complete || r.unrecorded && booted || r.found == Found::Booted;
    // (As `resume_stages_opening` has it.)
    let mut copies =
        opening && !copied && !matches!(row(Stage::Restore), Some(State::Done | State::Nothing));
    // Nobody knows whether a copy made by hand is of the backup asked for.
    copies |= by_hand;
    if !opening {
        let mut through = opts.clone();
        through.only = None;
        through.through = Some(Stage::Close);
        if finished {
            through.only = Some(Stage::Close);
            through.through = None;
        }
        let would = super::plan::would_run(
            layout,
            &through,
            sys,
            &r.system,
            &r.mapping,
            &r.built,
            || r.rows.clone(),
        );
        let remake = remake_problems(&r.mapping, &r.system, &would, sys);
        let mut kept = if remake.is_empty() {
            super::keptwipe::problems(layout, &through, &r.system, sys, &r.mapping, &r.built, &would)
        } else {
            Vec::new()
        };
        if remake.is_empty() && kept.is_empty() {
            kept = anew::problems(
                layout, &through, &r.system, sys, &r.mapping, &r.built, &would,
            );
        }
        why.extend(remake.into_iter().chain(kept).map(|p| p.text));
        copies |= would.copies && r.found != Found::Booted;
    }
    if copies {
        let not = anew::copy_problems(opts, &r.system, sys, &r.mapping, &r.built);
        why.extend(not.into_iter().map(|p| p.text));
    }
    let go_on = why.is_empty();
    let runs: Vec<&str> = if !go_on {
        Vec::new()
    } else if opening && is_unseen {
        vec![Stage::Open.name()]
    } else if opening {
        resume_stages_opening(&r.rows, copied, booted)
    } else {
        // From mount with this session's copy complete (restore.done,
        // this layout's on these targets): a boot stage that failed, then
        // close.  The copy isn't made again; mount, boot, close, as
        // `resume_stages_opening` skips it (audit review P-1).  Boot's own
        // check (the restored tree's marker file) still stands, and a
        // later assemble or format stage takes restore.done away.
        // Nor is boot run again where only the snapshots are to be made.
        let copied = next == Some(Stage::Mount) && complete;
        next.map_or_else(Vec::new, |n| {
            let copies = n <= Stage::Restore && !copied && !is_live;
            Stage::WRITING
                .iter()
                .filter(|s| **s >= n)
                .filter(|s| match **s {
                    Stage::Restore => !copied && !is_live,
                    Stage::Boot => !is_live,
                    Stage::Snapshots => row(**s).is_some_and(|st| copies || st != State::Done),
                    _ => true,
                })
                .map(|s| s.name())
                .collect()
        })
    };
    let resume = Obj::new()
        .set("go_on", go_on)
        .set("why", why)
        .set("stages", runs)
        .set_some("ask_again", (go_on && opening && is_unseen).then_some(true));

    // What of the layout is open now (as close reads it).
    let containers: Vec<Value> = r
        .containers
        .iter()
        .map(|(src, node)| {
            Obj::new()
                .set("source", src.as_str())
                .set("node", node.as_str())
                .build()
        })
        .collect();
    let pools: Vec<&str> = r
        .built
        .pools
        .iter()
        .filter(|p| r.imported.contains(p))
        .map(String::as_str)
        .collect();
    let mounted_now: Vec<&str> = r.system.mounts.iter().map(|m| m.target.as_str()).collect();
    // (What a killed run left mounted in RUN_DIR too: it may be all that is
    // open, and bko-rescue's Start again runs close only where something is.)
    let left = left_in_run(layout, &r.system);
    let mounted: Vec<&str> = r
        .built
        .mount_points
        .iter()
        .map(String::as_str)
        .filter(|p| mounted_now.contains(p))
        .chain(left.iter().map(String::as_str))
        .collect();
    let open = Obj::new()
        .set("containers", containers)
        .set("pools", pools)
        .set("mounted", mounted);

    // Load's own in the restored tree, which close deletes.
    let own_files = r.built.own_files.iter();
    let is_there = |p: &&String| sys.exists(&format!("{}{p}", opts.target));
    let own_files: Vec<String> = own_files.filter(is_there).cloned().collect();

    let doc = super::jsonout::header("bko-holt-status")
        .set("exit", if ok { EXIT_OK } else { EXIT_PLAN_PROBLEMS })
        .set("target", opts.target.as_str())
        .set("stages", stages)
        .set("next", next.map(Stage::name))
        .set("all_done", all_done)
        .set_some("doubt", doubt)
        .set("marks", marks)
        .set("targets", targets)
        .set("temporary_keys", temporary)
        .set("resume", resume)
        .set_some("snapshots_missing", r.missing.as_ref().map(Missing::json))
        .set_some("own_files", (!own_files.is_empty()).then_some(own_files))
        .set("open", open)
        .set("problems", r.problems.to_json());
    // With --only-disk or --exclude-disk, the disks here they leave alone,
    // as the text's "left alone" line lists them.
    if opts.only_disks.is_empty() && opts.exclude_disks.is_empty() {
        return doc.build();
    }
    let bystanders: Vec<Value> = r
        .system
        .disks
        .iter()
        .filter_map(|t| {
            let flag = opts.bystander(&t.b.name)?;
            Some(
                Obj::new()
                    .set("disk", t.b.name.as_str())
                    .set("flag", flag)
                    .set("about", t.describe())
                    .build(),
            )
        })
        .collect();
    doc.set("bystanders", bystanders).build()
}

/// Whether the close stage takes NODE, which the assemble stage made, away.
fn closes(node: &str) -> bool {
    let label = node.starts_with("/dev/label/") && !node.ends_with(".eli");
    !label && !crate::other::softraid::is_volume_node(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::layout::sample;
    use crate::load::{Parsed, parse_args};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// Which boot a mark names (RT14): by its `boot_id` alone; an older
    /// mark (`boot SECS` only) or a `boot_id` that is no identity can't
    /// tell (fail safe), and the `boot SECS` written beside `boot_id` for
    /// an older reader changes nothing.
    #[test]
    fn a_mark_names_its_boot_by_its_identity() {
        let id = |c: &str| crate::sys::BootId::parse(&c.repeat(32)).unwrap();
        let (this, other) = (id("a"), id("b"));
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let m = target::Mapping {
            pairs: vec![("vda".to_string(), "vdb".to_string())],
            ..Default::default()
        };
        let clock = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        let mark = restart_mark_text(&l, &m, &this, Some(clock), &[("vdb".into(), "h".into())]);
        assert!(mark.contains(&format!("\nboot_id {}\nboot 1800000000\nheads vdb h\n", this.as_str())), "{mark}");
        assert_eq!(names_boot(&mark, &this), ThisBoot::Yes);
        assert_eq!(names_boot(&mark, &other), ThisBoot::No);
        let plain = restart_mark_text(&l, &m, &this, None, &[]);
        assert!(!plain.contains("\nboot "), "{plain}");
        assert_eq!(names_boot(&plain, &this), ThisBoot::Yes);
        let old = plain.replace(&format!("boot_id {}", this.as_str()), "boot 1800000000");
        assert_eq!(names_boot(&old, &this), ThisBoot::CantTell);
        for torn in ["boot_id ", "boot_id aaaa", "boot_id AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "boot_idx"] {
            let t = plain.replace(&format!("boot_id {}", this.as_str()), torn);
            assert_eq!(names_boot(&t, &this), ThisBoot::CantTell, "{torn}");
            assert_eq!(names_boot(&t, &other), ThisBoot::CantTell, "{torn}");
        }
    }

    #[test]
    fn blank_disk_means_partition_next() {
        let t = Tree::new("load-status");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let o = match parse_args(&["l.json".into(), "--map".into(), "vda=vdb".into()]).unwrap() {
            Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let (code, out, _) = run(&l, &o, &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  not done"), "{out}");
        assert!(out.contains("assemble   nothing to do"), "{out}");
        assert!(out.contains("next: partition\n"), "{out}");
    }

    /// Audit review P-3: after a stop in assemble (or format) and a close
    /// that let go of everything, close's note says `--only partition
    /// --erase`, and `next` says partition too, not assemble (which can't
    /// make again over what it made).  While something is still open (no
    /// "not made" from close), or with no stop marked, `next` is as before.
    #[test]
    fn next_after_a_stop_in_assemble_and_close_is_partition() {
        let row = |s: Stage, st: State, why: &str| (s, st, why.to_string());
        let rows = |close: (State, &str)| {
            vec![
                row(Stage::Partition, State::Done, ""),
                row(Stage::Assemble, State::Partly, "not there: /dev/md/1"),
                row(Stage::Format, State::NotDone, ""),
                row(Stage::Mount, State::NotDone, ""),
                row(Stage::Restore, State::NotDone, ""),
                row(Stage::Boot, State::Unknown, ""),
                row(Stage::Close, close.0, close.1),
            ]
        };
        let closed = rows((State::NotDone, "not made: /dev/vdb1, /dev/vdb2"));
        let open = rows((State::NotDone, "still open: /dev/md/0"));
        for u in [&[Stage::Assemble][..], &[Stage::Format][..]] {
            assert_eq!(
                next_stage(&closed, u, false, false),
                Some(Stage::Partition),
                "{u:?}"
            );
            assert_eq!(
                next_stage(&open, u, false, false),
                Some(Stage::Assemble),
                "{u:?}"
            );
        }
        assert_eq!(
            next_stage(&closed, &[], false, false),
            Some(Stage::Assemble)
        );
        // P-3's residual: an assemble that ended (no mark), then close.
        // What it made is on the raw devices: partition, as close's note.
        assert_eq!(
            next_stage(&closed, &[], false, true),
            Some(Stage::Partition)
        );
        assert_eq!(next_stage(&open, &[], false, true), Some(Stage::Assemble));
        // Assemble done, format the first not done: as before.
        let mut f = closed.clone();
        f[1].1 = State::Done;
        assert_eq!(
            next_stage(&f, &[Stage::Format], false, false),
            Some(Stage::Format)
        );
        assert_eq!(next_stage(&f, &[], false, true), Some(Stage::Format));
    }

    /// The sample layout's MBR with its root partition `root` sectors long:
    /// as a fit of it wrote the table, or (any other number) as nothing did.
    fn mbr_with(root: u64) -> Vec<u8> {
        use crate::parttable::build::mbr_entry;
        let mut s = vec![0u8; 512];
        s[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        mbr_entry(&mut s, 0, 0x80, 0x83, 2048, 1_953_792);
        mbr_entry(&mut s, 1, 0, 0x82, 1_955_840, 3_905_536);
        mbr_entry(&mut s, 2, 0, 0x83, 5_861_376, root as u32);
        s
    }

    /// An MBR as a fit of the sample layout wrote it: the root partition a
    /// GiB smaller, everything else where the source had it.
    fn fitted_mbr() -> Vec<u8> {
        mbr_with(27_693_056 - 2_097_152)
    }

    #[test]
    fn a_fitted_table_needs_the_same_flag_again() {
        let t = Tree::new("load-status-fit");
        t.disk("vdb", "253:16", &fitted_mbr(), 512).file(
            "/sys/block/vdb/size",
            format!("{}\n", 33_554_432 - 2_097_152),
        );
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::fittable()).unwrap()).unwrap();
        let o = |a: &[&str]| {
            let mut v: Vec<String> = vec!["l.json".into(), "--map".into(), "vda=vdb".into()];
            v.extend(a.iter().map(ToString::to_string));
            match parse_args(&v).unwrap() {
                Parsed::Run(o) => o,
                _ => unreachable!(),
            }
        };
        // With the same --fit-largest, the table there is the planned one.
        let (code, out, _) = run(&l, &o(&["--fit-largest", "10"]), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  done"), "{out}");
        // Without it, every stage would read the disk as the source's.
        let (code, out, err) = run(&l, &o(&[]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert!(
            out.contains(
                "the table there is this layout's, fitted to the disk (vda3 is 1 GiB smaller there)"
            ),
            "{out}"
        );
        // The least percentage that writes it (8 % of vda3's 13.2 GiB is
        // the first to cover the GiB): one flag, --fit's, so a client can
        // pass it back; the text says --fit-largest's does the same here.
        assert!(
            out.contains(
                "run the stages with the fit that wrote it (--fit vda=8, or --fit-largest 8 on this disk), or --erase /dev/vdb"
            ),
            "{out}"
        );
        let pr = target::prepare(&l, &o(&[]), &s);
        let p = pr
            .mapping
            .problems
            .iter()
            .find(|p| p.code == ProblemCode::FittedOtherPct)
            .expect("fitted_other_pct");
        assert_eq!(p.str_field("flag"), Some("--fit vda=8"));
        assert!(err.contains("see the problems above"));
        // Nor is another percentage the one that wrote it: 20% would take
        // the same GiB, so that one is the planned table too.
        let (code, out, _) = run(&l, &o(&["--fit-largest", "20"]), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  done"), "{out}");
        // And so is the disk's own --fit, at 51 to 99 % and with fill
        // (RT10n): a shrink takes what it must, whatever the percentage.
        for f in ["vda=8", "vda=51", "vda=99", "vda=fill"] {
            let (code, out, _) = run(&l, &o(&["--fit", f]), &s);
            assert_eq!(code, EXIT_OK, "--fit {f}: {out}");
            assert!(out.contains("partition  done"), "--fit {f}: {out}");
        }
        // A record of this session naming the fit (target::records): the
        // problem names that one.
        t.file(
            &target::table_record("vdb"),
            format!(
                "layout {} {}\nsource vda\ntarget vdb size=1 serial= wwid=\nfit --fit vda=fill\n",
                l.hostname(),
                l.str_at(&["generated"]).unwrap_or("-")
            ),
        );
        let (code, out, _) = run(&l, &o(&[]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert!(
            out.contains("run the stages with the fit that wrote it (--fit vda=fill), or --erase /dev/vdb"),
            "{out}"
        );
    }

    /// A rescue system whose vdb is a GiB bigger than the sample layout's
    /// source disk and holds `table`.
    fn bigger_target(table: Vec<u8>) -> Tree {
        let t = Tree::new("load-status-fit-bigger");
        t.disk("vdb", "253:16", &table, 512).file(
            "/sys/block/vdb/size",
            format!("{}\n", 33_554_432 + 2_097_152),
        );
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t
    }

    fn fit_opts(a: &[&str]) -> Options {
        let mut v: Vec<String> = vec!["l.json".into(), "--map".into(), "vda=vdb".into()];
        v.extend(a.iter().map(ToString::to_string));
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_grown_table_is_cleared_by_erase() {
        // A target a GiB bigger holding this layout's table with the root
        // grown into it: --fit-largest 10% writes exactly that table, so
        // without the flag every later stage would misread the disk.
        let l = Layout::from_json(crate::json::parse(&sample::fittable()).unwrap()).unwrap();
        let t = bigger_target(mbr_with(27_693_056 + 2_097_152));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (code, out, _) = run(&l, &fit_opts(&["--fit-largest", "10"]), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  done"), "{out}");
        let (code, out, _) = run(&l, &fit_opts(&[]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert!(out.contains("vda3 is 1 GiB bigger there"), "{out}");
        // --erase wipes that table, which is what the refusal asks for.
        let (code, out, _) = run(&l, &fit_opts(&["--erase", "/dev/vdb"]), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  not done"), "{out}");
        assert!(!out.contains("fitted to the disk"), "{out}");
    }

    /// fill and fill-lv write the same table (holt-json.md, "Fill that
    /// grows one LV too"): this session's record tells them apart, and
    /// after a reboot lost it, the one LV's size there by LVM's metadata on
    /// the inactive PV.  A size that can't be read is neither a match nor
    /// a mismatch; a PV inside LUKS waits for open's gate.
    #[test]
    fn fill_and_fill_lv_are_told_apart() {
        let l = Layout::from_json(crate::json::parse(&sample::fittable_lvm(false)).unwrap()).unwrap();
        let grown = mbr_with(27_693_056 + 2_097_152);
        let lvs = "lvs --devicesfile  --devices /dev/vdb3 --noheadings --nosuffix --units b -o lv_size vg0/root";
        let (old, new) = (3252 * 4_194_304u64, 3508 * 4_194_304u64);
        let at = |there: Option<u64>| {
            let t = bigger_target(grown.clone());
            let r = match there {
                Some(b) => FakeRunner::default().with(lvs, &format!("  {b}\n")),
                None => FakeRunner::default(),
            };
            let s = Sys::new(t.root(), Box::new(r), true);
            (t, s)
        };
        let assemble = |out: &str| out.lines().find(|x| x.starts_with("assemble ")).unwrap_or("").to_string();
        // The LV as fill left it: fill goes on, fill-lv is told fill made it.
        let (_t, s) = at(Some(old));
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill"]), &s);
        assert!(out.contains("partition  done"), "{out}");
        assert!(!out.contains("differs") && !out.contains("fitted to the disk"), "{out}");
        let (code, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        // (Text mode stops at the problem; the row is there for --json.)
        let row = |a: &[&str], s: &Sys| {
            rows(&l, &fit_opts(a), s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Assemble)
                .unwrap()
        };
        let r = row(&["--fit", "vda=fill-lv"], &s);
        assert_ne!(r.1, State::Done);
        assert!(
            r.2.contains("differs: vg0/root is 12.7 GiB there, this plan makes it 13.7 GiB (--fit vda=fill made it)"),
            "{r:?}"
        );
        assert!(
            out.contains("the table there is this layout's, and vg0/root is 12.7 GiB there, this plan makes it 13.7 GiB (--fit vda=fill made it); run the stages with the fit that wrote it (--fit vda=fill), or --erase /dev/vdb"),
            "{out}"
        );
        let pr = target::prepare(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        let p = pr.mapping.problems.iter().find(|p| p.code == ProblemCode::FittedOtherPct).expect("fitted_other_pct");
        assert_eq!((p.str_field("flag"), p.str_field("partition")), (Some("--fit vda=fill"), Some("vda3")));
        // Either fit changes vg0 (its PV's size; fill-lv its root LV too):
        // load writes it at the dump's seqno (commands.rs, `restore_seqno`).
        assert_eq!(pr.mapping.fitted_vgs, vec!["vg0".to_string()]);
        let pr = target::prepare(&l, &fit_opts(&["--fit", "vda=fill"]), &s);
        assert_eq!(pr.mapping.fitted_vgs, vec!["vg0".to_string()]);
        assert!(target::prepare(&l, &fit_opts(&[]), &s).mapping.fitted_vgs.is_empty());
        // fill-lv made it: fill is told.
        let (_t, s) = at(Some(new));
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert!(!out.contains("differs") && !out.contains("fitted to the disk"), "{out}");
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill"]), &s);
        assert!(out.contains("(--fit vda=fill-lv made it)"), "{out}");
        assert!(row(&["--fit", "vda=fill"], &s).2.contains("(--fit vda=fill-lv made it)"));
        // Unknown: the row says so, assemble isn't done, and nothing is
        // refused for it.
        let (_t, s) = at(None);
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert!(assemble(&out).contains("vg0/root's size there can't be read"), "{out}");
        assert!(!assemble(&out).contains("assemble   done"), "{out}");
        assert!(!out.contains("fitted to the disk"), "{out}");
        // Another flag: nothing read.
        let (_t, s) = at(None);
        let (_, out, _) = run(&l, &fit_opts(&["--fit-largest", "10"]), &s);
        assert!(!out.contains("can't be read") && !out.contains("differs"), "{out}");
        // This session's record names the flag: no LV read, the record
        // guard decides.
        let record = |t: &Tree, flag: &str| {
            t.file(
                &target::table_record("vdb"),
                format!(
                    "layout {} {}\nsource vda\ntarget vdb size=1 serial= wwid=\nfit {flag}\n",
                    l.hostname(),
                    l.str_at(&["generated"]).unwrap_or("-")
                ),
            );
        };
        let (t, s) = at(None);
        record(&t, "--fit vda=fill-lv");
        let (code, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill"]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert!(
            out.contains("fitted to the disk by --fit vda=fill-lv, which also grew vg0/root; run the stages with the fit that wrote it (--fit vda=fill-lv), or --erase /dev/vdb"),
            "{out}"
        );
        assert!(!out.contains("can't be read"), "{out}");
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert!(!out.contains("fitted to the disk"), "{out}");
        record(&t, "--fit vda=fill");
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert!(
            out.contains("fitted to the disk by --fit vda=fill, which left vg0/root its size; run the stages with the fit that wrote it (--fit vda=fill)"),
            "{out}"
        );
        // A run with no flag names the recorded one, and what it grew.
        record(&t, "--fit vda=fill-lv");
        let (_, out, _) = run(&l, &fit_opts(&[]), &s);
        assert!(out.contains("(--fit vda=fill-lv, which also grew vg0/root)"), "{out}");
    }

    /// The PV inside LUKS on the partition: closed after a reboot, its LV
    /// can't be read before open unlocks it, so status says so and leaves
    /// the check to open's gate.
    #[test]
    fn fill_lv_inside_closed_luks_waits_for_open() {
        let l = Layout::from_json(crate::json::parse(&sample::fittable_lvm(true)).unwrap()).unwrap();
        let t = bigger_target(mbr_with(27_693_056 + 2_097_152));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (_, out, _) = run(&l, &fit_opts(&["--fit", "vda=fill-lv"]), &s);
        assert!(out.contains("vg0/root's size there can't be read until open unlocks its LUKS (open checks it then)"), "{out}");
        assert!(!out.contains("fitted to the disk"), "{out}");
    }

    #[test]
    fn a_table_no_fit_wrote_keeps_its_row() {
        // The same layout's table with its root grown by a megabyte: no
        // --fit-largest percentage writes that, so it isn't one of ours and
        // the rows are the ones a table that isn't the source's always got.
        let l = Layout::from_json(crate::json::parse(&sample::fittable()).unwrap()).unwrap();
        let t = bigger_target(mbr_with(27_693_056 + 2048));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (code, out, _) = run(&l, &fit_opts(&[]), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(out.contains("partition  not done"), "{out}");
        assert!(!out.contains("fitted to the disk"), "{out}");
    }

    #[test]
    fn a_restored_log_does_not_mean_the_boot_stage_ran() {
        let t = Tree::new("load-status-boot");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "36 35 253:17 / /mnt/bko-target rw,relatime - btrfs /dev/vdb2 rw\n37 36 253:18 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n").file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        // What a backup of a machine that was itself restored brings with it.
        t.file(
            "/mnt/bko-target/var/log/bko-holt/load.log",
            "==== stage boot done\n",
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let o = match parse_args(&["l.json".into(), "--map".into(), "vda=vdb".into()]).unwrap() {
            Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let boot = || {
            rows(&l, &o, &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Boot)
                .unwrap()
                .1
        };
        assert_eq!(boot(), State::NotDone);
        t.file(&boot_marker(), "");
        assert_eq!(boot(), State::Done);
    }

    #[test]
    fn a_pool_on_a_geli_provider_is_on_its_target() {
        // freebsd15-geli's restore: zroot's vdev is vtbd1p3.eli, the GELI
        // provider assemble attached on the target's vtbd1p3.
        use crate::blockdev::{BlockDev, Kind};
        let part = |n: &str| BlockDev {
            name: n.into(),
            kind: Kind::Partition,
            parent: Some("vtbd1".into()),
            ..BlockDev::default()
        };
        let disk = |n: &str, parts| target::TargetDisk {
            b: BlockDev {
                name: n.into(),
                kind: Kind::Disk,
                ..BlockDev::default()
            },
            parts,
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
        };
        let disks = vec![
            disk("vtbd0", vec![]),
            disk("vtbd1", vec![part("vtbd1p1"), part("vtbd1p3")]),
        ];
        let sys_bsd = target::System {
            disks,
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        for (dev, want) in [
            ("vtbd1p3.eli", true),
            ("vtbd1p3", true),
            ("vtbd1", true),
            ("vtbd1p2.eli", false),
            ("vtbd0p3.eli", false),
            ("vtbd0", false),
        ] {
            assert_eq!(
                target::vdev_on_targets(&sys_bsd, &["vtbd1"], dev),
                want,
                "{dev}"
            );
        }
        // Linux ZFS on LUKS/MD and sda vs sdaa1 prefix collision.
        let sda = disk(
            "sda",
            vec![BlockDev {
                name: "sda2".into(),
                kind: Kind::Partition,
                parent: Some("sda".into()),
                ..BlockDev::default()
            }],
        );
        let sdaa = disk(
            "sdaa",
            vec![BlockDev {
                name: "sdaa1".into(),
                kind: Kind::Partition,
                parent: Some("sdaa".into()),
                ..BlockDev::default()
            }],
        );
        let devs = vec![
            sda.b.clone(),
            sda.parts[0].clone(),
            sdaa.b.clone(),
            sdaa.parts[0].clone(),
            BlockDev {
                name: "dm-0".into(),
                kind: Kind::Dm,
                slaves: vec!["sda2".into()],
                ..BlockDev::default()
            },
            BlockDev {
                name: "dm-1".into(),
                kind: Kind::Dm,
                slaves: vec!["sda2".into(), "sdaa1".into()],
                ..BlockDev::default()
            },
        ];
        let sys_linux = target::System {
            disks: vec![sda, sdaa],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs,
            swaps: vec![],
        };
        assert!(target::vdev_on_targets(&sys_linux, &["sda"], "dm-0"));
        assert!(!target::vdev_on_targets(&sys_linux, &["sda"], "dm-1"));
        assert!(!target::vdev_on_targets(&sys_linux, &["sda"], "sdaa1"));
    }

    /// ZFS allows a space at a name's end: such a dataset, there, isn't
    /// one of those format has still to make.
    #[test]
    fn a_dataset_whose_name_ends_in_a_space_is_there() {
        let t = Tree::new("load-status-zfs-space");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n")
            .partition("vdb", "vdb3", "253:19", 3, 2048, 65536, &[])
            .file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let corpus = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/corpus/debian13-zfs/src.json"
        );
        let json = std::fs::read_to_string(corpus)
            .unwrap()
            .replace("\"rpool/srv\"", "\"rpool/my srv \"");
        let l = Layout::from_json(crate::json::parse(&json).unwrap()).unwrap();
        let there: Vec<&str> = l
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|d| d.get_str("name"))
            .collect();
        assert!(there.contains(&"rpool/my srv "), "{there:?}");
        let zfs = FakeRunner::default()
            .with("zpool list -H -o name,altroot", "rpool\t/mnt/bko-target\n")
            .with(
                "zpool status -P",
                "  pool: rpool\nconfig:\n\trpool  ONLINE\n\t  /dev/vdb3  ONLINE\n",
            )
            .with("zfs list -H -o name", &(there.join("\n") + "\n"));
        let s = Sys::new(t.root(), Box::new(zfs), true);
        let args = ["l.json".into(), "--map".into(), "vda=vdb".into()];
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            unreachable!()
        };
        let (rows, _) = rows(&l, &o, &s);
        let format = rows.iter().find(|r| r.0 == Stage::Format).unwrap();
        assert_eq!(format.2, "not made yet: /dev/vdb1 (ext4), /dev/vdb2 (swap)");
    }

    /// tn6-3: the boot stage unmounts the inactive BEs it restored; after
    /// it they don't make the tree look unmounted (before, they do).  Each
    /// family's own directory only: none where there are no BE sources.
    #[test]
    fn restored_bes_unmounted_by_the_boot_stage() {
        let t = "/mnt/bko-target";
        let gone = vec![
            format!("{t}/run/bko-be/25.10.6"),
            format!("{t}/run/bko-be/25.10.6/usr"),
            format!("{t}/run/bko-bed"),
        ];
        let linux = crate::zfs_be::be_dir(None);
        assert_eq!(tree_unmounted(&gone, t, linux, false), gone);
        assert_eq!(
            tree_unmounted(&gone, t, linux, true),
            vec![format!("{t}/run/bko-bed")]
        );
        assert_eq!(
            tree_unmounted(&[format!("{t}/usr")], t, linux, true),
            vec![format!("{t}/usr")]
        );
        let illumos = crate::zfs_be::be_dir(Some(Family::Illumos));
        let oi = vec![
            format!("{t}/var/run/bko-be/openindiana"),
            format!("{t}/var/run/bko-be/openindiana/var"),
            format!("{t}/var/run/bko-bed"),
        ];
        assert_eq!(tree_unmounted(&oi, t, illumos, false), oi);
        assert_eq!(tree_unmounted(&oi, t, illumos, true), oi[2..].to_vec());
        assert_eq!(tree_unmounted(&gone, t, illumos, true), gone);
        assert_eq!(tree_unmounted(&gone, t, None, true), gone);
    }

    /// The boot stage unmounts the tree ESPs under /run/bko-esp and removes
    /// their directories (load/espdir.rs, stick-stacks E2): after it they
    /// don't make the tree look unmounted, so the boot row can be Done
    /// (Q40 ubuntu26-raid's "can't tell"); before it they do.  Only one
    /// directory right under it, in the target.
    #[test]
    fn tree_esps_unmounted_by_the_boot_stage() {
        let t = "/mnt/bko-target";
        let esps = vec![
            format!("{t}/run/bko-esp/0b0b0b0b-0000-4000-8000-000000000001"),
            format!("{t}/run/bko-esp/0b0b0b0b-0000-4000-8000-000000000002"),
        ];
        let linux = crate::zfs_be::be_dir(None);
        assert_eq!(tree_unmounted(&esps, t, linux, false), esps);
        assert!(tree_unmounted(&esps, t, linux, true).is_empty());
        assert!(tree_unmounted(&esps, t, None, true).is_empty());
        let not = vec![
            format!("{t}/boot/efi"),
            format!("{t}/run/bko-esp"),
            format!("{t}/run/bko-esp/a/b"),
            format!("{t}/run/bko-espx/a"),
            "/elsewhere/run/bko-esp/a".to_string(),
        ];
        assert_eq!(tree_unmounted(&not, t, linux, true), not);
    }

    #[test]
    fn tallies() {
        assert_eq!(tally(0, 0), State::Nothing);
        assert_eq!(tally(2, 2), State::Done);
        assert_eq!(tally(0, 2), State::NotDone);
        assert_eq!(tally(1, 2), State::Partly);
    }

    // ---- the status document and the copy marks (RT10e) -----------------

    use crate::json::Value;

    const TOOLS: [&str; 20] = [
        "wipefs",
        "dd",
        "sfdisk",
        "udevadm",
        "mke2fs",
        "tune2fs",
        "mkswap",
        "mkfs.btrfs",
        "btrfs",
        "mkdir",
        "mount",
        "umount",
        "chroot",
        "cp",
        "sh",
        "bash",
        "cryptsetup",
        "grub-install",
        "update-grub",
        "rustic-bko",
    ];

    /// A rescue system: vdb 16 GiB (the sample's size) holding TABLE, every
    /// tool, `BackOtter`'s rustic-bko, and a private password file /k/pw.
    /// The sample layout with the source disk's serial, and the target
    /// vdb with another: known to be two disks (`target::other_disk`).
    fn known_disks(t: &Tree) -> String {
        t.file("/sys/block/vdb/device/serial", "BKOTGT-1\n");
        sample::bios_mbr().replacen(r#""serial": null"#, r#""serial": "BKOSRC-1""#, 1)
    }

    fn rescue_j(name: &str, table: &[u8]) -> Tree {
        let t = Tree::new(name);
        t.disk("vdb", "253:16", table, 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in TOOLS {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        use std::os::unix::fs::PermissionsExt;
        t.file("/k/pw", "pw");
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
        t
    }

    fn sys_j(t: &Tree, runner: FakeRunner) -> Sys {
        Sys::new(
            t.root(),
            Box::new(runner.with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            )),
            true,
        )
    }

    /// The sample layout's own MBR (its signature, its three partitions):
    /// what the source's disk as found, or one load partitioned, holds.
    fn source_mbr() -> Vec<u8> {
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for (slot, start, n) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        table
    }

    fn opts_j(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// `load::run` with A: its exit, its standard output as one document,
    /// its standard error.
    fn doc_of(layout: &str, a: &[&str], s: &Sys) -> (u8, Value, String) {
        let (code, out, err) = crate::load::run(&opts_j(a), layout, s);
        assert!(
            out.ends_with('\n') && out.matches('\n').count() == 1,
            "not one line: {out}"
        );
        (
            code,
            crate::json::parse(&out).unwrap_or_else(|e| panic!("{}: {out}", e.message)),
            err,
        )
    }

    fn strs(v: &Value, path: &[&str]) -> Vec<String> {
        v.arr_at(path)
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    /// This session's partition record of vdb, as the partition stage
    /// writes it.
    fn record(t: &Tree, l: &str, s: &Sys) {
        let lay = Layout::from_json(crate::json::parse(l).unwrap()).unwrap();
        let m = target::prepare(&lay, &opts_j(&["--map", "vda=vdb"]), s).mapping;
        assert_eq!(m.records.len(), 1);
        let (path, text) = &m.records[0];
        t.file(path, text.as_str());
    }

    /// The copy marks' text for the sample layout onto vdb.
    fn mark(l: &str, s: &Sys) -> String {
        let lay = Layout::from_json(crate::json::parse(l).unwrap()).unwrap();
        restore_mark_text(
            &lay,
            &target::prepare(&lay, &opts_j(&["--map", "vda=vdb"]), s).mapping,
        )
    }

    /// The restored tree mounted: / and /boot under /mnt/bko-target, with
    /// the files status takes for a restored Debian.
    fn mounted(t: &Tree) {
        t.file("/proc/self/mountinfo", "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
    }

    /// The document as tests/fixtures/status-json/NAME.json keeps it: pretty,
    /// its `generated` and `version` replaced.  `BKO_HOLT_JSON_GOLDEN=bless`
    /// writes it again.
    fn golden(name: &str, v: &Value) {
        let mut v = v.clone();
        if let Value::Obj(kv) = &mut v {
            for (k, x) in kv.iter_mut() {
                match k.as_str() {
                    "generated" => *x = Value::from("GENERATED"),
                    "version" => *x = Value::from("VERSION"),
                    _ => {}
                }
            }
        }
        let text = v.pretty() + "\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/status-json")
            .join(format!("{name}.json"));
        if std::env::var("BKO_HOLT_JSON_GOLDEN").as_deref() == Ok("bless") {
            assert_eq!(RUN_DIR, "/run/bko-holt", "the goldens are Linux's");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
            return;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} (BKO_HOLT_JSON_GOLDEN=bless writes it)",
                path.display()
            )
        });
        assert_eq!(
            text,
            want,
            "{}: the status document changed (BKO_HOLT_JSON_GOLDEN=bless writes it again)",
            path.display()
        );
    }

    /// What each field of the status document is: the fields in the spec's
    /// order, each of its type, and each stage's.
    fn schema(v: &Value) {
        let keys: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "format",
                "schema",
                "version",
                "generated",
                "dry_run",
                "exit",
                "target",
                "stages",
                "next",
                "all_done",
                "marks",
                "targets",
                "temporary_keys",
                "resume",
                "open",
                "problems",
                "bystanders"
            ][..keys.len().clamp(16, 17)]
        );
        assert_eq!(
            (v.get_str("format"), v.get_u64("schema")),
            (Some("bko-holt-status"), Some(1))
        );
        assert!(
            v.get_str("generated").is_some_and(|g| g.ends_with('Z'))
                && v.get_bool("dry_run").is_some()
                && v.get_u64("exit").is_some()
        );
        assert!(
            v.get_str("target").is_some()
                && v.get("next")
                    .is_some_and(|n| n.is_null() || n.as_str().is_some())
                && v.get_bool("all_done").is_some()
        );
        for s in v.arr_at(&["stages"]) {
            assert!(
                s.get_str("name").is_some() && s.get_str("why").is_some(),
                "{s:?}"
            );
            assert!(
                ["done", "partly", "not_done", "nothing", "unknown"]
                    .contains(&s.get_str("state").unwrap()),
                "{s:?}"
            );
        }
        let m = v.get("marks").unwrap();
        assert!(
            m.get_arr("partitioned").is_some()
                && m.get_bool("restore_started").is_some()
                && m.get_bool("restore_complete").is_some()
                && m.get_bool("boot").is_some()
                && m.get("snapshot")
                    .is_some_and(|x| x.is_null() || x.as_str().is_some()),
            "{m:?}"
        );
        for t in v.arr_at(&["targets"]) {
            assert!(
                t.get_str("source").is_some()
                    && t.get_str("node").is_some()
                    && t.get_bool("ours").is_some()
                    && t.get_bool("same_identity").is_some()
                    && t.get_bool("recorded").is_some()
                    && t.get_bool("resumable").is_some(),
                "{t:?}"
            );
        }
        for k in v.arr_at(&["temporary_keys"]) {
            assert!(
                k.get_str("name").is_some() && k.get_bool("kept").is_some(),
                "{k:?}"
            );
        }
        assert!(
            v.bool_at(&["resume", "go_on"]).is_some()
                && v.at(&["resume", "why"]).and_then(Value::as_array).is_some()
        );
        assert_eq!(
            v.bool_at(&["resume", "go_on"]),
            Some(v.arr_at(&["resume", "why"]).is_empty())
        );
        // What Go on runs (J14): stage names, none without Go on.
        let runs = v.arr_at(&["resume", "stages"]);
        assert!(runs.iter().all(|x| x
            .as_str()
            .and_then(Stage::parse)
            .is_some_and(Stage::runs)));
        assert!(v.bool_at(&["resume", "go_on"]) == Some(true) || runs.is_empty());
        for k in ["containers", "pools", "mounted"] {
            assert!(
                v.at(&["open", k]).and_then(Value::as_array).is_some(),
                "{k}"
            );
        }
        assert!(
            v.arr_at(&["problems"])
                .iter()
                .all(|p| p.get_str("code").is_some() && p.get_str("text").is_some())
        );
    }

    /// The rows of the document are text mode's: each stage's name, its
    /// state's word in snake case, its why; next as text mode's.
    fn as_text(v: &Value, text: &str) {
        let rows: Vec<String> = v
            .arr_at(&["stages"])
            .iter()
            .map(|s| {
                let word = match s.get_str("state").unwrap() {
                    "not_done" => "not done",
                    "nothing" => "nothing to do",
                    w => w,
                };
                let why = s.get_str("why").unwrap();
                format!(
                    "{:<10} {:<14}{}\n",
                    s.get_str("name").unwrap(),
                    word,
                    if why.is_empty() {
                        String::new()
                    } else {
                        format!(" ({why})")
                    }
                )
            })
            .collect();
        let want: Vec<String> = text
            .split_inclusive('\n')
            .filter(|l| !l.starts_with('#') && !l.starts_with("next: "))
            .map(str::to_string)
            .collect();
        assert_eq!(rows, want, "{text}");
        let next = text.lines().find_map(|l| l.strip_prefix("next: ")).unwrap();
        match v.get_str("next") {
            Some(n) => assert_eq!(n, next),
            None => assert!(
                next.starts_with("nothing;") && v.get_bool("all_done") == Some(true),
                "{next}"
            ),
        }
    }

    /// The status document of a blank target: text mode's rows, nothing
    /// recorded, nothing open, and no "Go on" (nothing load did is there).
    #[test]
    fn status_document() {
        let t = rescue_j("status-json-blank", &[]);
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        let a = ["--map", "vda=vdb", "--only", "status"];
        let (code, v, err) = doc_of(&l, &[&a[..], &["--json"]].concat(), &s);
        let (tcode, text, terr) = crate::load::run(&opts_j(&a), &l, &s);
        assert_eq!((code, err.as_str()), (tcode, terr.as_str()));
        assert_eq!(code, EXIT_OK);
        schema(&v);
        as_text(&v, &text);
        assert_eq!(v.get_str("target"), Some("/mnt/bko-target"));
        assert_eq!(v.get_str("next"), Some("partition"));
        assert_eq!(
            v.at(&["marks"]).unwrap().compact(),
            r#"{"partitioned":[],"restore_started":false,"restore_complete":false,"boot":false,"snapshot":null}"#
        );
        assert_eq!(
            v.at(&["targets"]).unwrap().compact(),
            r#"[{"source":"vda","node":"vdb","ours":false,"same_identity":false,"recorded":false,"resumable":false}]"#
        );
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
        assert_eq!(
            strs(&v, &["resume", "why"]),
            [
                "/dev/vdb: its partition table isn't this layout's, so it holds no earlier restore to open, and this session has no record that load's partition stage wrote it (a reboot forgets them)"
            ]
        );
        assert_eq!(
            v.at(&["open"]).unwrap().compact(),
            r#"{"containers":[],"pools":[],"mounted":[]}"#
        );
        golden("blank", &v);
        // A disk that went away: the mapping's problem, exit 4, no rows,
        // as text mode prints none.
        let (code, v, err) = doc_of(&l, &["--map", "vda=vdz", "--only", "status", "--json"], &s);
        assert_eq!((code, err.as_str()), (EXIT_PLAN_PROBLEMS, STATUS_PROBLEMS));
        schema(&v);
        assert!(
            v.arr_at(&["stages"]).is_empty()
                && v.get("next").is_some_and(Value::is_null)
                && v.get_bool("all_done") == Some(false)
        );
        assert_eq!(
            v.str_at(&["problems", "0", "code"]),
            Some("no_such_disk"),
            "{:?}",
            v.get("problems")
        );
        assert_eq!(
            strs(&v, &["resume", "why"])[0],
            "the disks can't all be matched to the layout"
        );
    }

    /// Text mode after a power cut in the copy and a restart: `--only open`
    /// and `mount`, then `--through close` took the files there for the whole
    /// copy, ran the boot stage and ended well, with files missing.
    #[test]
    fn an_opened_restore_without_a_record_of_its_copy_is_copied_again() {
        let t = rescue_j("status-opened-cut", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        formatted(&t);
        mounted(&t);
        let m = mark(&sample::bios_mbr(), &s);
        let row = |a: &[&str]| {
            let o = opts_j(&[&["--map", "vda=vdb"], a].concat());
            let (rows, _) = rows(&l, &o, &s);
            rows.into_iter().find(|r| r.0 == Stage::Restore).map(|r| (r.1, r.2)).unwrap()
        };
        let repo = ["--repo", "/srv/r", "--password-file", "/k/pw"];
        assert_eq!(row(&repo).0, State::Done);
        t.file(&opened_marker(), m.as_str());
        let (st, why) = row(&repo);
        assert!(st == State::Partly && why.contains("no record that its copy ended"), "{st:?} {why}");
        // Without --repo it was restored by hand: said, and done.
        let (st, why) = row(&[]);
        assert!(st == State::Done && why.contains("no record that its copy ended"), "{st:?} {why}");
        // Which backup it was isn't known either: a newer one's files would
        // come beside those only the older one has.
        let said = |a: &[&str]| {
            let o = opts_j(&[&["--map", "vda=vdb"], a].concat());
            let p = target::prepare(&l, &o, &s);
            let would = crate::load::plan::WouldRun { restore: true, ..Default::default() };
            snapshot_note(&p.mapping, &p.system, &would, &o, &s).map(|n| n.text)
        };
        let n = said(&repo).unwrap();
        assert!(n.contains("no record of which backup was being copied") && n.contains("--only partition with --erase /dev/vdb"), "{n}");
        assert_eq!(said(&[]), None);
        std::fs::remove_file(t.p(&opened_marker())).unwrap();
        assert_eq!(said(&repo), None);
        t.file(&opened_marker(), m.as_str());
        // The copy ended here: done.
        t.file(&restore_done_marker(), m.as_str());
        assert_eq!(row(&repo).0, State::Done);
    }

    /// Under --json the restore row needs this session's complete mark
    /// (J10): the tree's files alone are "partly" (a stopped copy has them,
    /// and so has the old system), a mark of another mapping too; text
    /// mode's row is as it was.  "Go on" only on recorded disks, and not
    /// when it would make something anew over the copy (J14, J19).
    #[test]
    fn the_copy_marks() {
        let t = rescue_j("status-json-marks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        let a = ["--map", "vda=vdb", "--only", "status"];
        let restore = |v: &Value| {
            v.arr_at(&["stages"])
                .iter()
                .find(|r| r.get_str("name") == Some("restore"))
                .map(|r| {
                    (
                        r.get_str("state").unwrap().to_string(),
                        r.get_str("why").unwrap().to_string(),
                    )
                })
                .unwrap()
        };
        let json = || doc_of(&l, &[&a[..], &["--json"]].concat(), &s).1;
        // Recorded, nothing begun: Go on (partition is done, format next).
        record(&t, &l, &s);
        let v = json();
        assert_eq!(strs(&v, &["marks", "partitioned"]), ["vdb"]);
        assert_eq!(
            v.at(&["targets", "0"]).unwrap().compact(),
            r#"{"source":"vda","node":"vdb","ours":true,"same_identity":false,"recorded":true,"resumable":false}"#
        );
        assert_eq!(
            (v.bool_at(&["resume", "go_on"]), v.get_str("next")),
            (Some(true), Some("format")),
            "{:?}",
            v.get("resume")
        );
        golden("recorded", &v);
        // The tree mounted with a system in it, no mark: partly under
        // --json, done in text mode.
        mounted(&t);
        let (_, text, _) = crate::load::run(&opts_j(&a), &l, &s);
        assert!(text.contains("restore    done"), "{text}");
        let v = json();
        assert_eq!(
            restore(&v),
            (
                "partly".to_string(),
                "the copy didn't finish in this session".to_string()
            )
        );
        assert_eq!(
            strs(&v, &["open", "mounted"]),
            ["/mnt/bko-target", "/mnt/bko-target/boot"]
        );
        // The copy began here: its start mark.  --through close would make
        // format's filesystems anew over it: no Go on.
        t.file(&restore_started_marker(), mark(&l, &s));
        let v = json();
        assert_eq!(
            (
                v.bool_at(&["marks", "restore_started"]),
                v.bool_at(&["marks", "restore_complete"])
            ),
            (Some(true), Some(false))
        );
        assert_eq!(restore(&v).0, "partly");
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
        assert_eq!(
            strs(&v, &["resume", "why"]),
            [
                "vda -> /dev/vdb: format would make what it makes anew there, over the copy this session's restore began on it; to start again, run --only partition with --erase /dev/vdb, which wipes it first"
            ]
        );
        golden("copy-begun", &v);
        // A complete mark of another copy (another target) isn't this one's.
        t.file(
            &restore_done_marker(),
            mark(&l, &s).replace("target vda vdb", "target vda vdc"),
        );
        assert_eq!(restore(&json()).0, "partly");
        // This one's: done.
        t.file(&restore_done_marker(), mark(&l, &s));
        let v = json();
        assert_eq!(restore(&v), ("done".to_string(), String::new()));
        assert_eq!(v.bool_at(&["marks", "restore_complete"]), Some(true));
        golden("copy-done", &v);
        // Text mode, this layout's start mark and no complete one (a restore
        // that exited 1 with files lost, B1): partly, not "done, next:
        // boot".
        let done_mark = mark(&l, &s);
        let _ = std::fs::remove_file(t.p(&restore_done_marker()));
        let (_, ptext, _) = crate::load::run(&opts_j(&a), &l, &s);
        assert!(ptext.contains("restore    partly"), "{ptext}");
        assert!(ptext.contains("began and didn't end"), "{ptext}");
        assert!(!ptext.contains("next: boot"), "{ptext}");
        t.file(&restore_done_marker(), done_mark);
        // Text mode's rows: done with both marks, as with none.
        let (_, text2, _) = crate::load::run(&opts_j(&a), &l, &s);
        assert_eq!(text, text2);
        // Another layout's start mark: not this layout's copy, though it
        // names vdb, so nothing is made anew over it either.
        t.file(
            &restore_started_marker(),
            mark(&l, &s).replace("layout deb13", "layout other"),
        );
        let v = json();
        assert_eq!(v.bool_at(&["marks", "restore_started"]), Some(false));
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
    }

    /// One LUKS container, cryptroot (vda3, holding /), that the source
    /// unlocked with a key file the restore brings back: load makes it a
    /// temporary key.
    fn luks_keyfile() -> String {
        sample::luks_keyfile()
    }

    /// The containers whose only key is load's temporary one, and whether
    /// it's still there; once the copy began, a lost one is no Go on.
    #[test]
    fn temporary_keys() {
        let t = rescue_j("status-json-keys", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = luks_keyfile();
        let a = ["--map", "vda=vdb", "--only", "status", "--json"];
        record(&t, &l, &s);
        let v = doc_of(&l, &a, &s).1;
        assert_eq!(
            v.at(&["temporary_keys"]).unwrap().compact(),
            r#"[{"name":"cryptroot","kept":false}]"#
        );
        // Not begun, not open: a rerun makes it anew with a new key.
        assert!(
            !strs(&v, &["resume", "why"])
                .iter()
                .any(|w| w.contains("temporary key")),
            "{:?}",
            v.get("resume")
        );
        // Begun: it can't be opened again.
        t.file(&restore_started_marker(), mark(&l, &s));
        let v = doc_of(&l, &a, &s).1;
        let key = format!("{RUN_DIR}/keys/cryptroot");
        assert!(strs(&v, &["resume", "why"]).contains(&format!("cryptroot: its temporary key {key} is gone, and boot hasn't added the restored key file, so it can't be opened again")), "{:?}", v.get("resume"));
        // Kept, or boot ran: no matter.
        t.file(&key, "k");
        let v = doc_of(&l, &a, &s).1;
        assert_eq!(
            v.at(&["temporary_keys"]).unwrap().compact(),
            r#"[{"name":"cryptroot","kept":true}]"#
        );
        assert!(
            !strs(&v, &["resume", "why"])
                .iter()
                .any(|w| w.contains("temporary key"))
        );
        std::fs::remove_file(t.p(&key)).unwrap();
        t.file(&boot_marker(), "");
        assert!(
            !strs(&doc_of(&l, &a, &s).1, &["resume", "why"])
                .iter()
                .any(|w| w.contains("temporary key"))
        );
        // A --key-file given for it: no temporary key at all.
        let mut k = a.to_vec();
        k.extend(["--key-file", "cryptroot=/k/pw"]);
        assert!(doc_of(&l, &k, &s).1.arr_at(&["temporary_keys"]).is_empty());
    }

    /// A ZFS encryption root keyed by a raw file (Ubuntu's rpool, its key
    /// in the keystore) and no --key-file: load's random key at
    /// `RUN_DIR/keys/rpool` is its only one, so it's listed, and a lost one
    /// is no Go on; with --key-file rpool=FILE there's none.
    #[test]
    fn a_zfs_encryption_roots_temporary_key() {
        let t = Tree::new("status-json-zfskey");
        for (d, n) in [("sdq", "65:0"), ("sdr", "65:16")] {
            t.disk(d, n, &[], 512)
                .file(&format!("/sys/block/{d}/size"), "33554432\n");
        }
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/ubuntu26-zfsmirror/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        let a = [
            "--map", "vda=sdq", "--map", "vdb=sdr", "--only", "status", "--json",
        ];
        let keys = |extra: &[&str], lost_matters: bool| {
            let o = opts_j(&[&a[..], extra].concat());
            let (k, why) = super::temporary_keys(&o, &read(&l, &o, &s), &s, lost_matters);
            (Value::Arr(k).compact(), why)
        };
        let key = format!("{RUN_DIR}/keys/rpool");
        assert_eq!(
            keys(&[], false),
            (r#"[{"name":"rpool","kept":false}]"#.to_string(), vec![])
        );
        assert_eq!(
            keys(&[], true).1,
            [format!(
                "rpool: its temporary key {key} is gone, and boot hasn't added the restored key file, so it can't be opened again"
            )]
        );
        t.file(&key, "k");
        assert_eq!(
            keys(&[], true),
            (r#"[{"name":"rpool","kept":true}]"#.to_string(), vec![])
        );
        assert_eq!(
            keys(&["--key-file", "rpool=/k/rpool.key"], true),
            ("[]".to_string(), vec![])
        );
    }

    /// format's file systems on vdb, each with the source's UUID.
    fn formatted(t: &Tree) {
        let with_uuid = |mut img: Vec<u8>, at: usize, uuid: &str| {
            let hex: String = uuid.chars().filter(|c| *c != '-').collect();
            for i in 0..16 {
                img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
            }
            img
        };
        t.file(
            "/dev/vdb1",
            with_uuid(
                crate::probe::ext::sample::image(0, 0, 0, ""),
                1024 + 104,
                "0b0e2c6e-1111-4222-8333-444455556666",
            ),
        );
        t.file(
            "/dev/vdb2",
            with_uuid(
                crate::probe::misc::sample::swap(16, ""),
                1036,
                "5e5e5e5e-0000-4000-8000-000000000002",
            ),
        );
        t.file(
            "/dev/vdb3",
            with_uuid(
                crate::probe::btrfs::sample::image("", 0),
                0x10020,
                "b7b7b7b7-0000-4000-8000-000000000003",
            ),
        );
    }

    /// A copy that stopped (the archiver killed, the rescue system still
    /// up): every stage before restore done, the start mark and no
    /// complete one.  Restore is next and partly, and Go on is offered:
    /// --through close skips what's done, so nothing is made anew over it.
    #[test]
    fn a_stopped_copy_goes_on() {
        let t = rescue_j("status-json-stopped", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        record(&t, &l, &s);
        mounted(&t);
        formatted(&t);
        t.file(&restore_started_marker(), mark(&l, &s));
        let (code, v, _) = doc_of(
            &l,
            &[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--only",
                "status",
                "--json",
            ],
            &s,
        );
        assert_eq!(code, EXIT_OK);
        let states: Vec<String> = v
            .arr_at(&["stages"])
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r.get_str("name").unwrap(),
                    r.get_str("state").unwrap()
                )
            })
            .collect();
        assert_eq!(
            states,
            [
                "partition done",
                "assemble nothing",
                "format done",
                "mount done",
                "restore partly",
                "boot not_done",
                "close not_done"
            ],
            "{:?}",
            v.get("stages")
        );
        assert_eq!(v.get_str("next"), Some("restore"));
        assert_eq!(
            v.at(&["marks"]).unwrap().compact(),
            r#"{"partitioned":["vdb"],"restore_started":true,"restore_complete":false,"boot":false,"snapshot":null}"#
        );
        assert_eq!(
            v.at(&["resume"]).unwrap().compact(),
            r#"{"go_on":true,"why":[],"stages":["restore","boot","close"]}"#
        );
    }

    /// An ID by its first 8 characters, and a path after it.
    #[test]
    fn a_snapshot_in_a_message() {
        let id = "3a91f0c27be845d1a6c2f9e07d4b8153c6e2a07f9d1b4c8e5f30a7b2d9c4e611";
        let path = format!("{id}:/mnt/bko-src");
        assert_eq!(short_snapshot(id), "3a91f0c2");
        assert_eq!(short_snapshot(&path), "3a91f0c2:/mnt/bko-src");
        assert_eq!(short_snapshot("latest"), "latest");
    }

    /// A copy is gone on with, and taken as done, only for the snapshot it
    /// is of: another's can have the same layout, and the archiver deletes
    /// nothing, so both backups' files would be left there, or this one's
    /// never copied (the marks named the layout and the disks alone).  Its
    /// own snapshot goes on as before, by its short ID too, and so do a run
    /// that doesn't say which, and a mark that names none (an older
    /// bko-holt's).
    #[test]
    fn a_copy_of_another_snapshot_does_not_go_on() {
        const A: &str = "3a91f0c27be845d1a6c2f9e07d4b8153c6e2a07f9d1b4c8e5f30a7b2d9c4e611";
        const B: &str = "b70d52e49f1c38a6e5d2c4b7a90f6e1328d5c7a4f3b19e60d8c2a5f7e1b4963d";
        let t = rescue_j("status-json-snapshot", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = known_disks(&t);
        // The next backup's: the same disks, dumped a day later.
        let later = l.replacen(
            r#""schema": 1,"#,
            r#""schema": 1, "generated": "2026-12-02T02:00:00Z","#,
            1,
        );
        record(&t, &l, &s);
        mounted(&t);
        formatted(&t);
        let base = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--snapshot",
        ];
        // The restore stage run for snapshot A, so the marks are its own.
        let copy = |stops: bool| {
            let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
            let o = opts_j(&[&base[..], &[A, "--only", "restore", "--commit"]].concat());
            let step = |c: &commands::Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
                if stops && c.shell().contains(" --repository /srv/r") {
                    t.file("/mnt/bko-target/home/me/x", "part of it");
                    Err("stopped".to_string())
                } else {
                    Ok(Vec::new())
                }
            };
            let (code, out, err) = crate::load::exec::run_with(&lay, &o, &s, &o.stages(), &step);
            assert_eq!(code != EXIT_OK, stops, "{out}{err}");
        };
        let status = |l: &str, a: &[&str]| {
            let v = doc_of(l, &[a, &["--only", "status", "--json"]].concat(), &s).1;
            schema(&v);
            let row = v.arr_at(&["stages"])[4].clone();
            assert_eq!(row.get_str("name"), Some("restore"));
            let said = |k: &str| row.get_str(k).unwrap().to_string();
            (
                (said("state"), said("why")),
                v.at(&["resume"]).unwrap().compact(),
                v.at(&["marks", "snapshot"]).cloned(),
            )
        };
        let refused = r#"{"go_on":false,"why":["the copy on these disks is of another backup (snapshot 3a91f0c2, not b70d52e4)"],"stages":[]}"#;
        let text = "vda -> /dev/vdb: the copy this session's restore began on it is of snapshot 3a91f0c2, not b70d52e4, and a copy deletes nothing, so files of both would be there; give --snapshot 3a91f0c2 to go on with that one; to start again, run --only partition with --erase /dev/vdb, which wipes it first";
        for stops in [false, true] {
            copy(stops);
            for l in [&l, &later] {
                // Status: not this one's copy, and no Go on.
                let (row, resume, mark) = status(l, &[&base[..], &[B]].concat());
                assert_eq!(
                    (row.0.as_str(), row.1.as_str(), resume.as_str()),
                    (
                        "partly",
                        "this session's copy there is of snapshot 3a91f0c2",
                        refused
                    ),
                    "{stops}"
                );
                assert_eq!(mark, Some(Value::from(A)), "{stops}");
                let a = [&base[..], &[B, "--only", "status"]].concat();
                let (_, out, _) = crate::load::run(&opts_j(&a), l, &s);
                assert!(
                    out.contains("restore    partly") && out.contains("snapshot 3a91f0c2"),
                    "{stops}: {out}"
                );
                // The plan and every run that would copy: refused, in text
                // mode too, before any stage.
                let (code, v, _) = doc_of(l, &[&base[..], &[B, "--json"]].concat(), &s);
                let p: Vec<&Value> = v
                    .arr_at(&["problems"])
                    .iter()
                    .filter(|p| p.get_str("code") == Some("other_snapshot"))
                    .collect();
                assert_eq!((code, p.len()), (EXIT_PLAN_PROBLEMS, 1), "{stops}: {v:?}");
                assert_eq!(
                    ["disk", "target", "snapshot", "given", "text"].map(|k| p[0].get_str(k)),
                    [Some("vda"), Some("vdb"), Some(A), Some(B), Some(text)]
                );
                for run in [["--through", "close"], ["--only", "restore"]] {
                    for json in [&[][..], &["--json"]] {
                        let a = [&base[..], &[B], &run[..], json].concat();
                        let (code, _, out) = run_problems(l, &a, &s);
                        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{stops} {run:?}: {out}");
                        assert!(out.contains(text), "{stops} {run:?} {json:?}: {out}");
                    }
                }
            }
            // Its own, by its full ID or its short one: as before.
            let runs = if stops {
                r#"["restore","boot","close"]"#
            } else {
                r#"["boot","close"]"#
            };
            let goes_on = format!(r#"{{"go_on":true,"why":[],"stages":{runs}}}"#);
            for snap in [A, &A[..8]] {
                let (row, resume, _) = status(&l, &[&base[..], &[snap]].concat());
                assert_eq!(row.0 == "done", !stops, "{row:?}");
                assert_eq!(resume, goes_on, "{snap}");
                let a = [&base[..], &[snap, "--through", "close"]].concat();
                let (code, _, out) = run_problems(&l, &a, &s);
                assert_eq!(code, EXIT_OK, "{stops} {snap}: {out}");
            }
            // Not said which: the layout and the disks decide.
            assert_eq!(status(&l, &base[..2]).1, goes_on);
            // An older bko-holt's marks: as before, and nothing named.
            let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
            let p = target::prepare(&lay, &opts_j(&base[..2]), &s);
            let on_disk = disk_marked(COPIED, &p.mapping, &p.system, &s);
            for m in on_disk
                .into_iter()
                .chain([restore_started_marker(), restore_done_marker()])
            {
                if let Some(x) = s.read(&m) {
                    t.file(&m, x.replace(&format!("snapshot {A}\n"), ""));
                }
            }
            let (_, resume, named) = status(&l, &[&base[..], &[B]].concat());
            assert_eq!((resume, named), (goes_on, Some(Value::Null)));
        }
        // The ways on: a run that wipes first, or one that copies nothing.
        copy(true);
        for extra in [
            &["--only", "partition", "--erase", "/dev/vdb"][..],
            &["--only", "close"],
            &["--through", "mount"],
        ] {
            let (_, _, out) = run_problems(&l, &[&base[..], &[B], extra].concat(), &s);
            assert!(!out.contains("snapshot 3a91f0c2"), "{extra:?}: {out}");
        }
    }

    /// `remake_after_restore` (J19): once a restore began on a target, a run
    /// that would make assemble's or format's anew there without its own
    /// partition stage wiping it first is refused, in the plan and the
    /// writing runs alike (a dry run's too); text mode doesn't refuse it.
    #[test]
    fn remake_after_restore() {
        let t = rescue_j("status-json-remake", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        record(&t, &l, &s);
        let base = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--json",
        ];
        let remakes = |v: &Value| {
            v.arr_at(&["problems"])
                .iter()
                .filter(|p| p.get_str("code") == Some("remake_after_restore"))
                .cloned()
                .collect::<Vec<_>>()
        };
        // A writing run without --commit, as exec runs it.
        let writing = |extra: &[&str]| {
            let o = opts_j(&[&base[..], extra].concat());
            crate::load::exec::run(&lay, &o, &s, &o.stages())
        };
        let text = "vda -> /dev/vdb: format would make what it makes anew there, over the copy this session's restore began on it; to start again, run --only partition with --erase /dev/vdb, which wipes it first";
        // Nothing begun: none.
        let (code, v, _) = doc_of(&l, &base, &s);
        assert!(
            remakes(&v).is_empty() && code == EXIT_OK,
            "{code} {:?}",
            v.get("problems")
        );
        let (code, out, err) = writing(&["--only", "format"]);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        t.file(&restore_started_marker(), mark(&l, &s));
        // The plan (its run is --through close).
        let (code, v, _) = doc_of(&l, &base, &s);
        let r = remakes(&v);
        assert_eq!(
            (code, r.len()),
            (EXIT_PLAN_PROBLEMS, 1),
            "{:?}",
            v.get("problems")
        );
        assert_eq!(
            (
                r[0].get_str("disk"),
                r[0].get_str("target"),
                r[0].get_str("stage"),
                r[0].get_str("text")
            ),
            (Some("vda"), Some("vdb"), Some("format"), Some(text))
        );
        // The writing runs: nothing run.
        for extra in [&["--only", "format"][..], &["--through", "close"]] {
            let (code, out, err) = writing(extra);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{extra:?}: {out}{err}");
            assert!(out.is_empty() && err.contains(text), "{extra:?}: {err}");
        }
        // The ways on: a run that wipes first, or one that makes nothing.
        for extra in [
            &["--only", "partition", "--erase", "/dev/vdb"][..],
            &["--only", "mount"],
            &["--only", "restore"],
            &["--through", "partition"],
        ] {
            let (code, out, err) = writing(extra);
            assert!(
                code == EXIT_OK && !err.contains("anew there"),
                "{extra:?}: {code} {out}{err}"
            );
        }
        // Text mode: no such refusal.
        let o = opts_j(&[&base[..6], &["--only", "format"]].concat());
        let (code, out, err) = crate::load::exec::run(&lay, &o, &s, &o.stages());
        assert!(
            code == EXIT_OK && !err.contains("anew there"),
            "{code}: {out}{err}"
        );
    }

    /// A writing run with A (under --json, its event stream as `load`
    /// writes it): its exit, its `problems` event's problems (none when it
    /// has none), and its output and standard error.
    fn run_problems(layout: &str, a: &[&str], s: &Sys) -> (u8, Vec<Value>, String) {
        let o = opts_j(a);
        if !o.json {
            let (code, out, err) = crate::load::run(&o, layout, s);
            return (code, Vec::new(), format!("{out}{err}"));
        }
        let lay = Layout::from_json(crate::json::parse(layout).unwrap()).unwrap();
        let mut lines = Vec::new();
        let (code, _, err) =
            crate::load::exec::json_run(&lay, &o, s, &o.stages(), &mut |l: &str| lines.push(l.to_string()));
        let probs = lines
            .iter()
            .filter_map(|x| crate::json::parse(x).ok())
            .find(|e| e.get_str("event") == Some("problems"))
            .map(|e| e.arr_at(&["problems"]).to_vec())
            .unwrap_or_default();
        (code, probs, format!("{}{err}", lines.join("\n")))
    }

    /// After a reboot (no record, no marks; J14): a target with the
    /// layout's table and identifiers that isn't the source's own disk
    /// goes on by opening: Go on runs open first, never assemble or
    /// format, and open takes the disk as this session's (its record).
    /// With nothing to open, file systems not all there are no Go on.
    #[test]
    fn a_reboot_goes_on_by_opening() {
        let t = rescue_j("status-json-reboot", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = known_disks(&t);
        let base = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw"];
        let a = [&base[..], &["--only", "status", "--json"]].concat();
        let v = doc_of(&l, &a, &s).1;
        schema(&v);
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
        assert!(
            strs(&v, &["resume", "why"])[0].starts_with("the file systems format makes aren't all there"),
            "{:?}",
            v.get("resume")
        );
        formatted(&t);
        let v = doc_of(&l, &a, &s).1;
        schema(&v);
        assert_eq!(
            v.at(&["targets"]).unwrap().compact(),
            r#"[{"source":"vda","node":"vdb","ours":true,"same_identity":false,"recorded":false,"resumable":true}]"#
        );
        assert_eq!(
            v.at(&["resume"]).unwrap().compact(),
            r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#
        );
        // Close's row reads done (nothing is open), so `next` is null as
        // before; but the marks are gone and the disk holds an earlier
        // restore open could take: not all done (open question 41).
        assert_eq!(v.get("next"), Some(&Value::Null));
        assert_eq!(v.get_bool("all_done"), Some(false));
        // A boot mark (this session's boot ran) ends it.
        t.file(&boot_marker(), "");
        assert_eq!(doc_of(&l, &a, &s).1.get_bool("all_done"), Some(true));
        std::fs::remove_file(t.p(&boot_marker())).unwrap();
        // Text mode has no `all_done`; its rows and next are as they were.
        let (_, text, _) = crate::load::run(&opts_j(&[&base[..], &["--only", "status"]].concat()), &l, &s);
        assert!(text.starts_with("# bko-holt load status") && !text.contains("all_done"), "{text}");
        // Without the dump's serial, or the target's, the disk can't be
        // told from the source's own (a VM's virtio disk, a bridge that
        // hides it): no Go on, and open refuses it.
        for (lay, gone) in [(sample::bios_mbr(), false), (l.clone(), true)] {
            if gone {
                std::fs::remove_file(t.p("/sys/block/vdb/device/serial")).unwrap();
            }
            let v = doc_of(&lay, &a, &s).1;
            assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
            assert_eq!(v.bool_at(&["targets", "0", "resumable"]), Some(false));
            // Nothing open could take: all done as status sees it.
            assert_eq!(v.get_bool("all_done"), Some(true));
            assert!(
                strs(&v, &["resume", "why"])[0].contains("can't be told from the source machine's own disk"),
                "{:?}",
                v.get("resume")
            );
            let (code, p, out) = run_problems(&lay, &[&base[..], &["--only", "open", "--json", "--commit"]].concat(), &s);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
            assert_eq!(p[0].get_str("why"), Some("unknown_identity"), "{out}");
            assert!(!s.exists(&target::table_record("vdb")), "{out}");
        }
        t.file("/sys/block/vdb/device/serial", "BKOTGT-1\n");
        // The plan of `--only open` has no problems: its gate takes the
        // disk, no --erase.
        let (code, p, out) = run_problems(&l, &[&base[..], &["--only", "open", "--json"]].concat(), &s);
        assert!(code == EXIT_OK && p.is_empty(), "{out}");
        // open runs (nothing to open here) and writes the record.
        let (code, _, out) = run_problems(&l, &[&base[..], &["--only", "open", "--commit", "--json"]].concat(), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(s.exists(&target::table_record("vdb")) && s.exists(&opened_marker()), "{out}");
        let v = doc_of(&l, &a, &s).1;
        assert_eq!(v.str_at(&["targets", "0", "recorded"]), None);
        assert_eq!(v.bool_at(&["targets", "0", "recorded"]), Some(true));
        assert_eq!(
            v.at(&["resume"]).unwrap().compact(),
            r#"{"go_on":true,"why":[],"stages":["mount","restore","boot","close"]}"#,
            "{}",
            v.compact()
        );
    }

    /// The disks open refuses, under --json (`open_refused`, J14): one
    /// without the layout's table, and the source machine's own disk (its
    /// WWID the dump's), whose old system can't be told from load's work.
    #[test]
    fn the_open_gate() {
        let l = sample::bios_mbr();
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "open", "--json"];
        let refused = |v: &[Value]| {
            v.iter()
                .filter(|p| p.get_str("code") == Some("open_refused"))
                .map(|p| format!("{} {} {}", p.get_str("disk").unwrap(), p.get_str("target").unwrap(), p.get_str("why").unwrap()))
                .collect::<Vec<_>>()
        };
        let t = rescue_j("status-json-open-blank", &[]);
        let s = sys_j(&t, FakeRunner::default());
        let c = [&a[..], &["--commit"]].concat();
        let (code, v, out) = run_problems(&l, &c, &s);
        assert_eq!((code, refused(&v)), (EXIT_PLAN_PROBLEMS, vec!["vda vdb table".to_string()]), "{out}");
        // A dry run's the same.
        let (code, v, out) = run_problems(&l, &a, &s);
        assert!(code == EXIT_PLAN_PROBLEMS && refused(&v).len() == 1, "{code} {out}");
        // Text mode has no such gate (it has no --erase one either).
        let (_, _, out) = run_problems(&l, &a[..a.len() - 1], &s);
        assert!(!out.contains("open opens only"), "{out}");

        let t = rescue_j("status-json-open-same", &source_mbr());
        t.file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
        formatted(&t);
        let s = sys_j(&t, FakeRunner::default());
        let same = l.replacen(r#""wwid": null"#, r#""wwid": "naa.5000c500a1b2c3d4""#, 1);
        let (code, v, out) = run_problems(&same, &c, &s);
        assert_eq!((code, refused(&v)), (EXIT_PLAN_PROBLEMS, vec!["vda vdb same_identity".to_string()]), "{out}");
        let st = [&a[..6], &["--only", "status", "--json"]].concat();
        let v = doc_of(&same, &st, &s).1;
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
        assert!(
            strs(&v, &["resume", "why"])[0].contains("the source machine's own disk"),
            "{:?}",
            v.get("resume")
        );
        // Its record (this session partitioned it): open runs.
        record(&t, &same, &s);
        let (code, v, out) = run_problems(&same, &c, &s);
        assert!(code == EXIT_OK && v.is_empty(), "{out}");
    }

    /// A LUKS container after a reboot (J14): closed, the layout's UUID on
    /// its partition.  With its only key load's temporary one, which the
    /// reboot lost, it can't be opened (`key_lost`, no Go on); with
    /// --key-file for it, Go on opens it, and `--only open` plans
    /// cryptsetup open after the read-back.
    #[test]
    fn a_reboot_with_a_luks_container() {
        let t = rescue_j("status-json-reboot-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        t.file("/sys/block/vdb/device/serial", "BKOTGT-1\n");
        let l = luks_keyfile().replacen(r#""serial": null"#, r#""serial": "BKOSRC-1""#, 1);
        formatted(&t);
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        let base = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw"];
        let st = [&base[..], &["--only", "status", "--json"]].concat();
        let v = doc_of(&l, &st, &s).1;
        schema(&v);
        assert_eq!(v.bool_at(&["resume", "go_on"]), Some(false));
        let key = format!("{RUN_DIR}/keys/cryptroot");
        assert_eq!(
            strs(&v, &["resume", "why"]),
            [format!("cryptroot: its temporary key {key} is gone (a reboot loses it), so it can't be opened; start again, or give --key-file cryptroot=FILE with a key it opens with")]
        );
        let (code, p, out) = run_problems(&l, &[&base[..], &["--only", "open", "--json", "--commit"]].concat(), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert_eq!(
            p.iter().map(|x| x.get_str("code").unwrap().to_string()).collect::<Vec<_>>(),
            ["key_lost"],
            "{out}"
        );
        assert_eq!(p[0].get_str("path"), Some(key.as_str()));
        // Given a key: Go on opens.
        let k = ["--key-file", "cryptroot=/k/pw"];
        let v = doc_of(&l, &[&st[..], &k[..]].concat(), &s).1;
        schema(&v);
        assert_eq!(
            v.at(&["resume"]).unwrap().compact(),
            r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#
        );
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let o = opts_j(&[&base[..], &["--only", "open"], &k[..]].concat());
        let m = target::prepare(&lay, &o, &s).mapping;
        let built = commands::build(&lay, &o, &m);
        let open = built.stage(Stage::Open);
        assert!(open[0].check.is_some(), "{open:?}");
        assert_eq!(open[0].check.as_ref().unwrap().0, "/dev/vdb3");
        assert!(
            open[1].argv.join(" ").contains("|| cryptsetup open --key-file=/k/pw /dev/vdb3 cryptroot"),
            "{open:?}"
        );
        assert_eq!(open.len(), 2, "{open:?}");
    }

    /// In the same session, after close (or a close that stopped part
    /// way): the containers closed, the records and marks still here.  Go
    /// on opens, but a copy this session completed isn't made again (the
    /// rows can't see a closed tree; its mark can), and once boot ran too
    /// only close is left: no opening, so no key is needed.
    #[test]
    fn go_on_in_the_same_session_reads_the_marks() {
        let t = rescue_j("status-json-closed-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = luks_keyfile();
        formatted(&t);
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        record(&t, &l, &s);
        let key = format!("{RUN_DIR}/keys/cryptroot");
        t.file(&key, "k");
        t.file(&restore_started_marker(), mark(&l, &s));
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "status", "--json"];
        let resume = |s: &Sys| doc_of(&l, &a, s).1.at(&["resume"]).unwrap().compact();
        // The copy begun, not complete: open, mount, restore, boot, close.
        assert_eq!(
            resume(&s),
            r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#
        );
        // Complete: no restore.
        t.file(&restore_done_marker(), mark(&l, &s));
        assert_eq!(
            resume(&s),
            r#"{"go_on":true,"why":[],"stages":["open","mount","boot","close"]}"#
        );
        // Boot ran (and replaced the temporary key), all closed: done.
        t.file(&boot_marker(), "");
        std::fs::remove_file(t.p(&key)).unwrap();
        assert_eq!(resume(&s), r#"{"go_on":true,"why":[],"stages":[]}"#);
        assert_eq!(doc_of(&l, &a, &s).1.get_bool("all_done"), Some(true));
        // A close that stopped part way (/boot still mounted): close alone,
        // nothing opened.
        t.file("/proc/self/mountinfo", "37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
        assert_eq!(resume(&s), r#"{"go_on":true,"why":[],"stages":["close"]}"#);
        assert_eq!(doc_of(&l, &a, &s).1.get_str("next"), Some("close"));
    }

    /// Audit review P-2: a LUKS tree closed after this session's restore
    /// didn't end (here: the copy began, then close).  Text mode said
    /// `next: mount`, which fails on a closed container; it says `open`,
    /// as Go on's stages begin, and so does the document.  With the container open again, or
    /// on a layout with nothing to open, it's mount as before.
    #[test]
    fn audit_p2_text_next_opens_a_closed_tree_first() {
        let t = rescue_j("status-p2-closed-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = luks_keyfile();
        formatted(&t);
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        record(&t, &l, &s);
        t.file(&format!("{RUN_DIR}/keys/cryptroot"), "k");
        t.file(&restore_started_marker(), mark(&l, &s));
        let base = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "status",
        ];
        let text = |s: &Sys| crate::load::run(&opts_j(&base), &l, s).1;
        let out = text(&s);
        assert!(
            out.contains("\nclose      done") && out.ends_with("\nnext: open\n"),
            "{out}"
        );
        let v = doc_of(&l, &[&base[..], &["--json"]].concat(), &s).1;
        assert_eq!(v.get_str("next"), Some("open"));
        assert_eq!(
            v.at(&["resume", "stages"]).unwrap().compact(),
            r#"["open","mount","restore","boot","close"]"#
        );
        // The copy complete, boot not run (a boot stage that failed, then
        // close): open still comes first.
        t.file(&restore_done_marker(), mark(&l, &s))
            .file(&boot_started_marker(), mark(&l, &s));
        assert!(text(&s).ends_with("\nnext: open\n"), "{}", text(&s));
        // Opened again (its node there): assemble's row done, nothing to
        // open, so not open (the fake node holds no filesystem: format).
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let r = read(&lay, &opts_j(&base), &s);
        for (_, node) in &r.built.made {
            t.file(&crate::other::node_path(&s, node), "");
        }
        let out = text(&s);
        assert!(
            out.contains("\nassemble   done") && !out.contains("next: open"),
            "{out}"
        );
    }

    /// The next step is one for both modes, and is the one that leads on, also
    /// with the tree still mounted, as a close that failed on a busy file
    /// system leaves it.  Until 2027-01-01 text mode said mount, or assemble,
    /// after the boot stage had run, and the document close.
    #[test]
    fn the_next_step_is_the_same_in_both_modes() {
        let base = ["--map", "vda=vdb", "--only", "status"];
        let repo = ["--repo", "/srv/r", "--password-file", "/k/pw"];
        // What text mode says of LAYOUT: its next, which is the document's
        // too, and the whole.
        let next = |l: &str, s: &Sys, more: &[&str]| {
            let a = [&base[..], more].concat();
            let (code, text, err) = crate::load::run(&opts_j(&a), l, s);
            assert_eq!(code, EXIT_OK, "{text}{err}");
            let said = text
                .lines()
                .last()
                .unwrap()
                .strip_prefix("next: ")
                .unwrap()
                .to_string();
            let v = doc_of(l, &[&a[..], &["--json"]].concat(), s).1;
            assert_eq!(v.get_str("next"), Some(said.as_str()), "{text}");
            assert_eq!(v.get_bool("all_done"), Some(false), "{text}");
            (said, text, v.at(&["resume", "stages"]).unwrap().compact())
        };
        let ran = |t: &Tree, l: &str, s: &Sys| {
            record(t, l, s);
            for path in [
                restore_started_marker(),
                restore_done_marker(),
                boot_started_marker(),
            ] {
                t.file(&path, mark(l, s));
            }
            t.file(&boot_marker(), "");
        };
        let lacks = "# The files are back and the boot stage ran, but close doesn't find all that the restore made";
        let close = r#"["close"]"#;

        // The copy and the boot stage ran, then a close that couldn't unmount
        // /boot, or any of it.
        let l = sample::bios_mbr();
        let t = rescue_j("status-next-busy", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        formatted(&t);
        ran(&t, &l, &s);
        t.file(
            "/proc/self/mountinfo",
            "37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n",
        );
        let (said, text, stages) = next(&l, &s, &repo);
        assert_eq!((said.as_str(), stages.as_str()), ("close", close), "{text}");
        assert!(
            text.contains("\nmount      partly") && !text.contains(lacks),
            "{text}"
        );
        mounted(&t);
        assert_eq!(next(&l, &s, &repo).0, "close");
        // All is let go, and something the restore made is gone: close, which
        // fails again, and what to do about that.
        t.file("/proc/self/mountinfo", "");
        t.file("/dev/vdb2", vec![0u8; 8192]);
        let (said, text, stages) = next(&l, &s, &repo);
        assert_eq!((said.as_str(), stages.as_str()), ("close", close), "{text}");
        assert!(
            text.contains("(not made: /dev/vdb2)") && text.contains(lacks),
            "{text}"
        );
        // A table wiped by hand since: all is to be made.
        t.file("/dev/vdb", vec![0u8; 512]);
        let (said, text, _) = next(&l, &s, &repo);
        assert_eq!(said, "partition", "{text}");

        // The same with a container: closed, its rows read assemble not done.
        let l = luks_keyfile();
        let t = rescue_j("status-next-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        formatted(&t);
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        t.file("/dev/vdb2", vec![0u8; 8192]);
        ran(&t, &l, &s);
        let (said, text, stages) = next(&l, &s, &repo);
        assert_eq!((said.as_str(), stages.as_str()), ("close", close), "{text}");
        assert!(
            text.contains("\nassemble   not done") && text.contains(lacks),
            "{text}"
        );

        // After a restart no mark says whose files are in the tree.
        let l = sample::bios_mbr();
        let t = rescue_j("status-next-restarted", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        formatted(&t);
        mounted(&t);
        let unsure =
            "# The system's files are there, but this session has no record that their copy ended.";
        let (said, text, _) = next(&l, &s, &repo);
        assert!(
            said == "restore" && text.contains("\nrestore    done") && text.contains(unsure),
            "{text}"
        );
        // With no backup to copy from, they are there as far as load can tell.
        let (said, text, _) = next(&l, &s, &[]);
        assert!(said == "boot" && !text.contains(unsure), "{text}");
        // The boot stage ran on them (a repair of the loader), and close failed.
        t.file(&boot_started_marker(), mark(&l, &s))
            .file(&boot_marker(), "");
        for more in [&repo[..], &[]] {
            let (said, text, _) = next(&l, &s, more);
            assert!(said == "close" && !text.contains(unsure), "{text}");
        }
        // A copy of this session that stopped: the restore stage again.
        let _ = std::fs::remove_file(t.p(&boot_marker()));
        t.file(&restore_started_marker(), mark(&l, &s));
        for more in [&repo[..], &[]] {
            assert_eq!(next(&l, &s, more).0, "restore");
        }
    }

    /// An earlier session's restore that was opened here, on a system whose
    /// boot stage has nothing to do (Sculpt), so that no mark of it comes: it
    /// is finished once the copy is complete, and not before.  Until
    /// 2027-01-01 the document said mount for ever, and text mode never.
    #[test]
    fn opened_with_nothing_to_boot_ends_with_the_copy() {
        let t = rescue_j("status-next-no-boot", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let given = opts_j(&["--map", "vda=vdb"]);
        let p = target::prepare(&lay, &given, &s);
        t.file(&opened_marker(), mark(&l, &s));
        let left = |boot: State| {
            let rows = [(Stage::Boot, boot, String::new())];
            restore_left_unfinished(&lay, &p.mapping, &p.system, &rows, &given, &s)
        };
        assert!(left(State::Nothing) && left(State::Unknown));
        t.file(&restore_started_marker(), mark(&l, &s));
        t.file(&restore_done_marker(), mark(&l, &s));
        assert!(!left(State::Nothing) && left(State::Unknown));
    }

    /// Audit review P-3's residual: a `--through assemble` that ended (no
    /// unfinished mark), then `--only close`.  Close's row says only "not
    /// made" (format never ran) and its note says to start again with
    /// `--only partition --erase`; status said `next: assemble`, which
    /// can't make again over what it made.  The LUKS header assemble made
    /// is on its partition: next is partition, as the note.  After the
    /// partition stage alone (no header: it zeroes the partitions), then
    /// close, assemble is next, as before.
    #[test]
    fn audit_p3_next_after_an_ended_assemble_and_close_is_partition() {
        let t = rescue_j("status-p3-assembled-closed", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = luks_keyfile();
        record(&t, &l, &s);
        let base = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "status",
        ];
        let next = |s: &Sys| {
            let out = crate::load::run(&opts_j(&base), &l, s).1;
            let v = doc_of(&l, &[&base[..], &["--json"]].concat(), s).1;
            (
                out.lines().last().unwrap_or("").to_string(),
                v.get_str("next").map(str::to_string),
                out,
            )
        };
        // Partition, then close: nothing of assemble's on the disk.
        let (text, json, out) = next(&s);
        assert!(
            out.contains("\nclose      not done       (not made: "),
            "{out}"
        );
        assert_eq!(
            (text.as_str(), json.as_deref()),
            ("next: assemble", Some("assemble")),
            "{out}"
        );
        // Assemble ended (its LUKS header there), then close.
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        let (text, json, out) = next(&s);
        assert!(
            out.contains("\nassemble   not done")
                && out.contains("(not made: /dev/vdb1, /dev/vdb2)"),
            "{out}"
        );
        assert_eq!(
            (text.as_str(), json.as_deref()),
            ("next: partition", Some("partition")),
            "{out}"
        );
        // A copy began in this session (restore.started, any): close's
        // note isn't given then (P-4), and `next` is as before.
        t.file(&restore_started_marker(), "x\n");
        let (text, json, out) = next(&s);
        assert_eq!(
            (text.as_str(), json.as_deref()),
            ("next: assemble", Some("assemble")),
            "{out}"
        );
        std::fs::remove_file(t.p(&restore_started_marker())).unwrap();
        // Still open (its node there): close comes first, not partition.
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let r = read(&lay, &opts_j(&base), &s);
        for (_, node) in &r.built.made {
            t.file(&crate::other::node_path(&s, node), "");
        }
        let (text, _, out) = next(&s);
        assert_ne!(text, "next: partition", "{out}");
    }

    /// A partition past the disk's end in the dump, its table on the target
    /// as found (an MBR disk cloned onto one a little smaller: Linux keeps
    /// it, cut short).  A run that writes no table there (--only mount,
    /// --only restore, a resume) is not refused for it; one that writes the
    /// table (--only partition, sfdisk would refuse it) is.
    #[test]
    fn a_partition_past_the_disk_refused_only_where_the_table_is_written() {
        let mut table = source_mbr();
        crate::parttable::build::mbr_entry(&mut table, 2, 0, 0x83, 5_861_376, 27_693_064);
        let t = rescue_j("status-past-in-place", &table);
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr().replacen(
            r#""start_lba": 5861376, "sectors": 27693056"#,
            r#""start_lba": 5861376, "sectors": 27693064"#,
            1,
        );
        assert!(l.contains("27693064"));
        formatted(&t);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let past = |a: &[&str]| {
            let mut v = vec!["--map", "vda=vdb", "--repo", "/r"];
            v.extend(a);
            target::prepare(&lay, &opts_j(&v), &s)
                .mapping
                .problems
                .iter()
                .filter(|p| p.to_string().contains("end past the end of the disk"))
                .map(|p| (p.str_field("dev").map(str::to_string), p.to_string()))
                .collect::<Vec<_>>()
        };
        for a in [&["--only", "mount"][..], &["--only", "restore"], &["--only", "boot"], &["--through", "close"], &[]] {
            assert!(past(a).is_empty(), "{a:?}: {:?}", past(a));
        }
        for a in [&["--only", "partition"][..], &["--erase", "vdb"]] {
            let p = past(a);
            assert_eq!(p.len(), 1, "{a:?}: {p:?}");
            assert_eq!(p[0].0.as_deref(), Some("vda3"), "{a:?}");
        }
    }

    /// An NTFS the source's fstab mounts, on the target as found (the
    /// source's own disk in place, a resume, `--only mount`): mounted as
    /// main mounted it, so the backup's files under it go into it, not onto
    /// the root beneath it (the VM's in-place round).  Blank there, or on a
    /// disk this run partitions (which zeroes it, --erase with no record):
    /// not mounted, and the backup's files under it left out (audit
    /// r2stacks-2).
    #[test]
    fn ntfs_found_on_a_target_not_partitioned_is_mounted() {
        let t = rescue_j("status-ntfs-found", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr()
            .replacen(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": {"type": "ntfs", "usage": "filesystem", "uuid": "0123456789ABCDEF", "label": "winc"}"#,
                1,
            )
            .replacen(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "UUID=0123456789ABCDEF", "file": "/mnt/windows", "type": "ntfs3", "options": "defaults,nofail", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                1,
            );
        assert!(l.contains(r#""type": "ntfs""#) && l.contains(r#""file": "/mnt/windows""#));
        formatted(&t);
        let mut ntfs = vec![0u8; 65536];
        ntfs[3..11].copy_from_slice(b"NTFS    ");
        ntfs[11..13].copy_from_slice(&512u16.to_le_bytes());
        ntfs[13] = 8;
        ntfs[0x28..0x30].copy_from_slice(&3_905_535u64.to_le_bytes());
        ntfs[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
        ntfs[510..512].copy_from_slice(&[0x55, 0xaa]);
        t.file("/dev/vdb2", ntfs.clone());
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let plan = |a: &[&str]| {
            let mut v = vec!["--map", "vda=vdb", "--repo", "/r"];
            v.extend(a);
            let o = opts_j(&v);
            let m = target::prepare(&lay, &o, &s).mapping;
            let found = m.windows_found.clone();
            (found, commands::build(&lay, &o, &m))
        };
        let mounted = |b: &commands::Built| {
            b.stage(Stage::Mount)
                .iter()
                .any(|c| c.argv.first().is_some_and(|p| p == "mount") && c.argv.iter().any(|a| a == "/dev/vdb2"))
        };
        let left_out = |b: &commands::Built| {
            b.stage(Stage::Restore).iter().any(|c| {
                c.stdin.as_deref().is_some_and(|g| g.lines().any(|x| x == "!/mnt/windows/**"))
                    || c.argv.iter().any(|a| a == "!/mnt/windows/**")
            })
        };
        // In place: --only mount, --only restore, --through (the table is
        // the layout's, so the partition stage doesn't run).
        for a in [&["--only", "mount"][..], &["--only", "restore"], &["--through", "close"], &[]] {
            let (found, b) = plan(a);
            assert_eq!(found, vec!["vda2".to_string()], "{a:?}");
            assert!(mounted(&b), "{a:?}: {:#?}", b.stage(Stage::Mount));
            assert!(!left_out(&b), "{a:?}");
            assert!(b.notes.iter().any(|n| n.contains("mounted for the restore as found")), "{a:?}: {:#?}", b.notes);
            assert!(b.problems.is_empty(), "{a:?}: {:?}", b.problems);
        }
        // --erase, no record that load wrote the table: the partition stage
        // runs and zeroes it, so it is as on a blank target.
        let (found, b) = plan(&["--erase", "vdb"]);
        assert!(found.is_empty(), "{found:?}");
        assert!(!mounted(&b) && left_out(&b));
        // --only partition: nothing found (it zeroes it).
        assert!(plan(&["--only", "partition"]).0.is_empty());
        // Blank there (the format stage's empty partition, a resume after a
        // restore onto blank disks): not mounted, left out.
        t.file("/dev/vdb2", vec![0u8; 65536]);
        for a in [&["--only", "mount"][..], &["--only", "restore"], &[]] {
            let (found, b) = plan(a);
            assert!(found.is_empty(), "{a:?}: {found:?}");
            assert!(!mounted(&b) && left_out(&b), "{a:?}");
        }
        // An exFAT there for an NTFS of the layout: not the same filesystem.
        let mut exfat = vec![0u8; 65536];
        exfat[3..11].copy_from_slice(b"EXFAT   ");
        exfat[72..80].copy_from_slice(&3_905_536u64.to_le_bytes());
        exfat[100..104].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        exfat[105] = 1;
        exfat[108] = 9;
        exfat[109] = 3;
        exfat[510..512].copy_from_slice(&[0x55, 0xaa]);
        t.file("/dev/vdb2", exfat);
        assert!(plan(&["--only", "mount"]).0.is_empty());
        // And status's rows read the same tree: with the NTFS there, its
        // mount point is the tree's.
        t.file("/dev/vdb2", ntfs);
        let r = read(&lay, &opts_j(&["--map", "vda=vdb"]), &s);
        assert!(
            r.built.mount_points.iter().any(|p| p == "/mnt/bko-target/mnt/windows"),
            "{:?}",
            r.built.mount_points
        );
    }

    /// NTFS and exFAT: the format stage leaves them empty (BackOtter makes
    /// neither), so close's row doesn't want their UUID there: a dual-boot
    /// restore that went through every stage reads closed, not "not made"
    /// (audit r2stacks-2; the VM's restore booted and still ended exit 1).
    #[test]
    fn close_wants_no_uuid_on_a_partition_format_leaves_empty() {
        let t = rescue_j("status-close-ntfs", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr()
            .replacen(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": {"type": "ntfs", "usage": "filesystem", "uuid": "0123456789ABCDEF", "label": "winc"}"#,
                1,
            )
            .replacen(
                r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                "",
                1,
            );
        assert!(l.contains(r#""type": "ntfs""#) && !l.contains(r#""type": "swap""#));
        record(&t, &l, &s);
        formatted(&t);
        // Left empty: the partition stage zeroed its ends.
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let close = || {
            rows(&lay, &opts_j(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Close)
                .unwrap()
        };
        let r = close();
        assert_eq!((r.1, r.2.as_str()), (State::Done, ""), "{r:?}");
        // The ext4 not made is still seen.
        t.file("/dev/vdb1", vec![0u8; 65536]);
        let r = close();
        assert_eq!((r.1, r.2.as_str()), (State::NotDone, "not made: /dev/vdb1"), "{r:?}");
    }

    /// A LUKS container on a partition that was closed when the dump was made:
    /// load makes nothing on it, as the plan says, so close's row doesn't want
    /// it there, and says what isn't (a restore with all it promised ended
    /// with exit 1, docs/design/mx.md, 2026-12-29).  A file system that load
    /// makes is still wanted beside it.
    #[test]
    fn close_wants_no_container_that_was_closed_at_the_dump() {
        let t = rescue_j("status-close-closed-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::closed_luks();
        record(&t, &l, &s);
        formatted(&t);
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let a = ["--map", "vda=vdb", "--only", "status"];
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let close = || {
            let rows = rows(&lay, &opts_j(&a), &s).0;
            rows.into_iter().find(|r| r.0 == Stage::Close).unwrap()
        };
        let said = "/dev/vdb2 has no LUKS container: vda2's was closed when the dump was made, so its content isn't in the backup and load didn't make it";
        let r = close();
        assert_eq!((r.1, r.2.as_str()), (State::Done, said), "{r:?}");
        let (code, out, _) = run(&lay, &opts_j(&a), &s);
        assert_eq!(code, EXIT_OK, "{out}");
        assert!(
            out.contains(&format!("\nclose      done           ({said})\n")),
            "{out}"
        );
        let v = doc_of(&l, &[&a[..], &["--json"]].concat(), &s).1;
        let row = v.arr_at(&["stages"]).last().unwrap();
        assert_eq!(
            (row.get_str("state"), row.get_str("why")),
            (Some("done"), Some(said))
        );

        // The container is there after all (nothing wiped it): nothing to say.
        t.file(
            "/dev/vdb2",
            crate::probe::luks::sample::luks2("c105ed00-0000-4000-8000-000000000002", ""),
        );
        let r = close();
        assert_eq!((r.1, r.2.as_str()), (State::Done, ""), "{r:?}");

        // The ext4 not made is still seen, alone.
        t.file("/dev/vdb2", vec![0u8; 65536]);
        t.file("/dev/vdb1", vec![0u8; 65536]);
        let r = close();
        assert_eq!(
            (r.1, r.2.as_str()),
            (State::NotDone, "not made: /dev/vdb1"),
            "{r:?}"
        );
    }

    /// A volume group that --leave-out-vg left out: each stage's row is as of
    /// a layout without it, close is done, and says what is missing, in
    /// --json's document too.
    #[test]
    fn close_wants_no_group_that_was_left_out() {
        let t = rescue_j("status-close-left-out-vg", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::exported_group();
        record(&t, &l, &s);
        formatted(&t);
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let a = ["--map", "vda=vdb", "--only", "status"];
        let with = [&a[..], &["--leave-out-vg", "debvg"]].concat();
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let all = |a: &[&str]| rows(&lay, &opts_j(a), &s).0;
        let said = "volume group debvg (UUID bkoLVM-0000-0000-0000-0000-0000-000012, on vda2) was left out, as --leave-out-vg asked, so these are missing: its volumes debvg/swap and debvg/boot; the backup has nothing of debvg/swap and debvg/boot";
        let left = all(&with);
        let row = |stage: Stage| left.iter().find(|r| r.0 == stage).unwrap();
        assert_eq!(row(Stage::Assemble).1, State::Nothing, "{left:?}");
        let close = row(Stage::Close);
        assert_eq!((close.1, close.2.as_str()), (State::Done, said), "{left:?}");
        let v = doc_of(&l, &[&with[..], &["--json"]].concat(), &s).1;
        let stages = v.arr_at(&["stages"]);
        assert_eq!(stages.last().unwrap().get_str("why"), Some(said));
        // Without the option the group is still wanted.
        let close = all(&a).pop().unwrap();
        assert_eq!(close.1, State::NotDone, "{close:?}");
    }

    /// The source's own disk as the target, with the group on it still: what
    /// the backup has nothing of is asked about once, by its physical volume.
    #[test]
    fn the_only_copy_of_a_group_left_out_is_asked_about() {
        let t = rescue_j("status-only-copy-left-out-vg", &source_mbr());
        for (n, start, sectors) in [
            (1, 2048, 1_953_792),
            (2, 1_955_840, 3_905_536),
            (3, 5_861_376, 27_693_056),
        ] {
            let (name, devno) = (format!("vdb{n}"), format!("253:{}", 16 + n));
            t.partition("vdb", &name, &devno, n, start, sectors, &[]);
        }
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::exported_group().replace(
            "bkoLVM-0000-0000-0000-0000-0000-000011",
            "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
        );
        let a = [
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--only",
            "plan",
            "--json",
            "--leave-out-vg",
            "debvg",
        ];
        let problems = |more: &[&str]| -> Vec<Value> {
            let v = doc_of(&l, &[&a[..], more].concat(), &s).1;
            v.arr_at(&["problems"]).to_vec()
        };
        let asks = |p: &Value| p.get_str("code") == Some("only_copy");
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let blank = problems(&[]);
        assert!(!blank.iter().any(asks), "{blank:#?}");

        t.file("/dev/vdb2", crate::probe::lvm::sample::pv(512, 1 << 20));
        let here = problems(&[]);
        let here: Vec<&Value> = here.iter().filter(|p| asks(p)).collect();
        assert_eq!(here.len(), 1, "{here:#?}");
        assert_eq!(here[0].get_str("dev"), Some("vda2"));
        assert_eq!(here[0].get_str("container_at"), Some("vdb2"));
        assert_eq!(here[0].get_str("vg"), Some("debvg"));
        let volumes: Vec<Value> = ["debvg/swap", "debvg/boot"].map(Value::from).into();
        assert_eq!(here[0].arr_at(&["volumes"]), volumes);
        assert_eq!(
            here[0].get_str("text"),
            Some(
                "vda2: --leave-out-vg leaves out volume group debvg, and its physical volume is on /dev/vdb2 right now; the backup has nothing of debvg/swap and debvg/boot: this may be the only copy, and the restore would erase it; copy off what you still need of it, or restore onto another disk, or give --accept-empty vda2 to restore with it erased"
            )
        );
        let yes = problems(&["--accept-empty", "vda2"]);
        assert!(!yes.iter().any(asks), "{yes:#?}");
        let about = |p: &Value| {
            p.get_str("text")
                .is_some_and(|t| t.contains("--accept-empty"))
        };
        assert!(!yes.iter().any(about), "{yes:#?}");
    }

    /// --reformat of what the group left out held.
    #[test]
    fn nothing_of_a_group_left_out_is_reformatted() {
        let t = rescue_j("status-reformat-left-out-vg", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::exported_group().replacen(
            r#""fstab": ["#,
            r#""fstab": [{"spec": "/dev/mapper/debvg-boot", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": null},"#,
            1,
        );
        let a = [
            "--map",
            "vda=vdb",
            "--leave-out-vg",
            "debvg",
            "--reformat",
            "/srv=xfs",
        ];
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let p = target::prepare(&lay, &opts_j(&a), &s).mapping.problems;
        let said =
            "--reformat /srv=xfs: --leave-out-vg leaves out the volume group that /srv is on";
        assert!(p.iter().any(|p| p.text.starts_with(said)), "{p:?}");
    }

    /// A container that was open is load's to make: one that isn't there is
    /// still "not made".  Beside it, the closed one doesn't keep what assemble
    /// made from being opened again (`Reading::openable`).
    #[test]
    fn close_wants_the_container_that_was_open_beside_a_closed_one() {
        let t = rescue_j("status-close-open-and-closed-luks", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let at = |j: &str| {
            let j = crate::json::parse(j).unwrap();
            j.at(&["storage", "disks", "0", "partitions", "1", "content"])
                .unwrap()
                .clone()
        };
        let mut v = crate::json::parse(&luks_keyfile()).unwrap();
        *v.at_mut(&["storage", "disks", "0", "partitions", "1", "content"])
            .unwrap() = at(&sample::closed_luks());
        v.at_mut(&["storage", "fstab"])
            .unwrap()
            .as_array_mut()
            .unwrap()
            .retain(|e| e.get_str("type") != Some("swap"));
        let l = v.compact();
        record(&t, &l, &s);
        formatted(&t);
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let a = ["--map", "vda=vdb", "--only", "status"];
        let lay = Layout::from_json(v).unwrap();
        let look = || {
            let r = read(&lay, &opts_j(&a), &s);
            let close = r.rows.iter().find(|r| r.0 == Stage::Close).unwrap();
            (close.1, close.2.clone(), r.openable)
        };
        t.file("/dev/vdb3", vec![0u8; 65536]);
        assert_eq!(
            look(),
            (State::NotDone, "not made: /dev/vdb3".to_string(), false)
        );
        t.file(
            "/dev/vdb3",
            crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        let (st, why, openable) = look();
        assert!(
            st == State::Done && why.starts_with("/dev/vdb2 has no LUKS container: ") && openable,
            "{st:?} {why} {openable}"
        );
    }

    /// A group none of whose volumes was active when the dump was made: status
    /// has its volumes as assemble's (it said "nothing" of that stage), open as
    /// long as they are there, and to be opened again once closed.
    #[test]
    fn a_group_with_no_volume_active_at_the_dump_is_assembles() {
        let t = rescue_j("status-unseen-group", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        // (The PV sample's own UUID.)
        let l = sample::second_group(false).replace(
            "bkoLVM-0000-0000-0000-0000-0000-000011",
            "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
        );
        record(&t, &l, &s);
        formatted(&t);
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let a = [
            "--map",
            "vda=vdb",
            "--accept-empty",
            "debvg/swap",
            "--accept-empty",
            "debvg/boot",
            "--only",
            "status",
        ];
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let look = || {
            let r = read(&lay, &opts_j(&a), &s);
            let row = |st: Stage| {
                let r = r.rows.iter().find(|r| r.0 == st).unwrap();
                (r.1, r.2.clone())
            };
            (row(Stage::Assemble), row(Stage::Close), r.openable)
        };
        let nodes = ["/dev/mapper/debvg-swap", "/dev/mapper/debvg-boot"];
        let missing = format!("missing: {}, {}", nodes[0], nodes[1]);
        assert_eq!(
            look(),
            (
                (State::NotDone, missing.clone()),
                (State::NotDone, "not made: /dev/vdb2".into()),
                false
            )
        );
        // Made, and open.
        t.file("/dev/vdb2", crate::probe::lvm::sample::pv(512, 1 << 20));
        for n in nodes {
            t.file(n, "");
        }
        assert_eq!(
            look(),
            (
                (State::Done, String::new()),
                (State::NotDone, "still open".into()),
                false
            )
        );
        let v = doc_of(&l, &[&a[..], &["--json"]].concat(), &s).1;
        let open = v.arr_at(&["open", "containers"]);
        let open: Vec<_> = open
            .iter()
            .map(|c| (c.get_str("source"), c.get_str("node")))
            .collect();
        assert_eq!(
            open,
            [
                (Some("debvg/swap"), Some(nodes[0])),
                (Some("debvg/boot"), Some(nodes[1]))
            ]
        );
        // Closed again.
        for n in nodes {
            std::fs::remove_file(s.p(n)).unwrap();
        }
        assert_eq!(
            look(),
            (
                (State::NotDone, missing),
                (State::Done, String::new()),
                true
            )
        );
    }

    /// The other containers that load makes nothing on, beside what it makes:
    /// a member of an array that wasn't running when the dump was made, and a
    /// physical volume of no volume group.
    #[test]
    fn close_wants_no_stopped_arrays_member_nor_lone_physical_volume() {
        for (content, said) in [
            (
                r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "3aaa0122:29827cfa:5331ad66:ca767371", "label": "deb13:0", "version": "1.2"}"#,
                "/dev/vdb2 is a member of no md array: the array of vda2 wasn't running when the dump was made, so its content isn't in the backup and load didn't make it",
            ),
            (
                r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"}"#,
                "/dev/vdb2 is no LVM physical volume: vda2 was one of no volume group in the dump, so nothing of it is in the backup and load didn't make it",
            ),
        ] {
            let t = rescue_j("status-close-left-blank", &source_mbr());
            let s = sys_j(&t, FakeRunner::default());
            let l = sample::with_vda2(content);
            record(&t, &l, &s);
            formatted(&t);
            t.file("/dev/vdb2", vec![0u8; 65536]);
            let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
            let close = || {
                let rows = rows(&lay, &opts_j(&["--map", "vda=vdb", "--only", "status"]), &s).0;
                let r = rows.into_iter().find(|r| r.0 == Stage::Close).unwrap();
                (r.1, r.2)
            };
            assert_eq!(close(), (State::Done, said.to_string()));
            t.file("/dev/vdb1", vec![0u8; 65536]);
            assert_eq!(close(), (State::NotDone, "not made: /dev/vdb1".to_string()));
        }
    }

    /// A group with no volume has no node: its physical volume shows it.  One
    /// of that UUID with no group on it (a stop after pvcreate), or with
    /// another's, isn't it.
    #[test]
    fn a_group_with_no_volume_shows_by_its_physical_volume() {
        let t = rescue_j("status-bare-group", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = bare_group(&known_disks(&t));
        formatted(&t);
        t.file("/dev/vdb2", vec![0u8; 65536]);
        record(&t, &l, &s);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let look = || {
            let r = read(&lay, &opts_j(&["--map", "vda=vdb", "--only", "status"]), &s);
            let of = |st: Stage| {
                r.rows
                    .iter()
                    .find(|r| r.0 == st)
                    .map(|r| (r.1, r.2.clone()))
            };
            (of(Stage::Assemble).unwrap(), of(Stage::Close).unwrap())
        };
        let missing = (State::NotDone, "missing: volume group vg0".to_string());
        assert_eq!(
            look(),
            (
                missing.clone(),
                (State::NotDone, "not made: /dev/vdb2".into())
            )
        );
        let pv = |metadata: &str| crate::probe::lvm::sample::pv_with(512, 1 << 20, metadata);
        t.file("/dev/vdb2", pv(""));
        assert_eq!(look().0, missing);
        let metadata = crate::probe::lvm::sample::METADATA;
        t.file("/dev/vdb2", pv(&metadata.replacen("vg0", "vg9", 1)));
        assert_eq!(look().0, missing);
        t.file("/dev/vdb2", pv(metadata));
        assert_eq!(
            look(),
            ((State::Done, String::new()), (State::Done, String::new()))
        );
    }

    /// Going on after a reboot, which took this session's record: with the
    /// group's volumes closed, open brings them back; with a group that has
    /// none, there is nothing to open, and a format that didn't end is no Go
    /// on, as where assemble makes nothing.
    #[test]
    fn a_reboot_goes_on_with_an_unseen_group() {
        let t = rescue_j("status-reboot-unseen-group", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let known = known_disks(&t);
        let base = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "status",
            "--json",
        ];
        let empty = [
            "--accept-empty",
            "debvg/swap",
            "--accept-empty",
            "debvg/boot",
        ];
        let inactive = sample::second_group(false)
            .replace(
                "bkoLVM-0000-0000-0000-0000-0000-000011",
                "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
            )
            .replacen(r#""serial": null"#, r#""serial": "BKOSRC-1""#, 1);
        for (l, args) in [(inactive, &empty[..]), (bare_group(&known), &[])] {
            let a = [&base[..], args].concat();
            formatted(&t);
            t.file("/dev/vdb2", crate::probe::lvm::sample::pv(512, 1 << 20));
            let v = doc_of(&l, &a, &s).1;
            schema(&v);
            assert_eq!(
                v.at(&["resume"]).unwrap().compact(),
                r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#
            );
            t.file("/dev/vdb1", vec![0u8; 65536]);
            let v = doc_of(&l, &a, &s).1;
            assert_eq!(
                v.bool_at(&["resume", "go_on"]),
                Some(false),
                "{}",
                v.compact()
            );
        }
    }

    /// The dump L with vda2 the physical volume of the probe sample's group
    /// vg0, which has no volume here.
    fn bare_group(l: &str) -> String {
        let id = "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff";
        let of = crate::json::parse(&sample::second_group(false)).unwrap();
        let mut v = crate::json::parse(l).unwrap();
        for path in [
            &["storage", "disks", "0", "partitions", "1", "content"][..],
            &["storage", "lvm"],
            &["storage", "fstab"],
        ] {
            *v.at_mut(path).unwrap() = of.at(path).unwrap().clone();
        }
        let vg = v.at_mut(&["storage", "lvm", "volume_groups", "0"]).unwrap();
        vg.put("name", "vg0");
        vg.put("logical_volumes", Value::Arr(vec![]));
        v.compact()
            .replace("bkoLVM-0000-0000-0000-0000-0000-000011", id)
    }

    /// Bsd-night U, u02: a restore of a FreeBSD beside a Linux went through
    /// every stage and then said "close ran, but the disks don't show it done":
    /// it wanted the ext4, the btrfs and the Linux swap that load had left out.
    #[test]
    fn close_wants_nothing_of_another_systems_beside_freebsd() {
        let t = rescue_j("status-close-beside-freebsd", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let part = |i: &'static str| ["storage", "disks", "0", "partitions", i, "content"];
        for ty in ["ext4", "btrfs", "swap", "crypto_LUKS"] {
            let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
            v.at_mut(&["os"]).unwrap().put("family", "freebsd");
            v.at_mut(&part("0")).unwrap().put("type", "ufs");
            v.at_mut(&part("1")).unwrap().put("type", ty);
            record(&t, &v.compact(), &s);
            t.file("/dev/vdbs1", vec![0u8; 65536]);
            t.file("/dev/vdbs2", vec![0u8; 65536]);
            let lay = Layout::from_json(v).unwrap();
            let r = rows(&lay, &opts_j(&["--map", "vda=vdb"]), &s).0;
            let r = r.into_iter().find(|r| r.0 == Stage::Close).unwrap();
            // (The UFS is wanted: this test doesn't make it.)
            let want = (State::NotDone, "not made: /dev/vdbs1");
            assert_eq!((r.1, r.2.as_str()), want, "{ty}: {r:?}");
        }
    }

    /// An md member the kernel had marked faulty and out of the array is
    /// left out of the create (commands.rs `md`), so its partition carries
    /// no md superblock after a restore that went through every stage:
    /// close's row doesn't want one there (audit cmds-1, whose VM restore
    /// booted and still read "next: assemble").  The same member in a slot
    /// is still wanted.
    #[test]
    fn close_wants_no_superblock_on_a_faulty_md_member() {
        let t = rescue_j("status-close-md-faulty", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let with = |member: &str| {
            sample::bios_mbr()
                .replacen(
                    r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                    r#""content": {"type": "linux_raid_member", "usage": "raid", "uuid": "a1a1a1a1-0000-4000-8000-000000000001", "label": "deb13:0", "metadata": "1.2", "super_offset_bytes": 4096}"#,
                    1,
                )
                .replacen(
                    r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                    "",
                    1,
                )
                .replacen(
                    r#""md_arrays": [],"#,
                    &format!(
                        r#""md_arrays": [{{"name": "md0", "kind": "md", "size_bytes": 1999634432, "slaves": ["vda2"], "partitions": [], "content": null, "mounted_at": [],
                          "md": {{"level": "raid1", "raid_disks": 2, "metadata_version": "1.2", "uuid": "a1a1a1a1:00004000:80000000:00000001", "name": "deb13:0",
                                  "members": [{member}]}}}}],"#
                    ),
                    1,
                )
        };
        let faulty = with(r#"{"device": "vda2", "slot": "none", "state": "faulty"}"#);
        assert!(faulty.contains(r#""state": "faulty""#) && !faulty.contains(r#""type": "swap""#));
        record(&t, &faulty, &s);
        formatted(&t);
        // Left out: the partition stage zeroed its ends, nothing made on it.
        t.file("/dev/vdb2", vec![0u8; 65536]);
        let close = |l: &str| {
            let lay = Layout::from_json(crate::json::parse(l).unwrap()).unwrap();
            rows(&lay, &opts_j(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Close)
                .unwrap()
        };
        let r = close(&faulty);
        assert_eq!((r.1, r.2.as_str()), (State::Done, ""), "{r:?}");
        // In a slot, it is made, and its superblock is wanted.
        let active = with(r#"{"device": "vda2", "slot": "0", "state": "in_sync"}"#);
        record(&t, &active, &s);
        let r = close(&active);
        assert_eq!((r.1, r.2.as_str()), (State::NotDone, "not made: /dev/vdb2"), "{r:?}");
    }

    /// An old member of an array that ran without it isn't load's to make:
    /// close's row is done and says so.  The array's own member, the one it had
    /// left, is still wanted, and named alone.
    #[test]
    fn close_wants_no_old_member_of_a_running_array() {
        let t = rescue_j("status-close-md-old-member", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::old_member();
        record(&t, &l, &s);
        formatted(&t);
        let a = ["--map", "vda=vdb", "--only", "status"];
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let close = || {
            let rows = rows(&lay, &opts_j(&a), &s).0;
            let r = rows.into_iter().find(|r| r.0 == Stage::Close).unwrap();
            (r.1, r.2)
        };
        let member = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 0, 0);
        let blank = vec![0u8; 65536];
        t.file("/dev/vdb1", &member).file("/dev/vdb2", &blank);
        let said = "/dev/vdb2 is a member of no md array: vda2 held an old member of md0, which ran without it when the dump was made, so load didn't make it; nothing of the array is missing by that";
        assert_eq!(close(), (State::Done, said.to_string()));
        t.file("/dev/vdb1", &blank);
        let missing = "not made: /dev/vdb1".to_string();
        assert_eq!(close(), (State::NotDone, missing));
    }

    mod md_members;

    /// The mount row reads the tree's mount points as mounted only from
    /// the targets: another disk's tree there (an earlier restore's, left
    /// mounted by --through restore) isn't the stage done for them, or
    /// --through would skip it and restore and boot into that disk's (audit
    /// exec-2).  What nothing here can name is taken as before.
    #[test]
    fn another_disks_tree_is_not_the_targets_mounted() {
        let t = rescue_j("status-other-disks-tree", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        record(&t, &l, &s);
        formatted(&t);
        mounted(&t);
        // The partitions in sysfs, as the kernel lists them; vdc another
        // disk with the same layout's table.
        let part = |disk: &str, n: u32, devno: &str| {
            let b = format!("/sys/block/{disk}/{disk}{n}");
            t.file(&format!("{b}/dev"), format!("{devno}\n"))
                .file(&format!("{b}/partition"), format!("{n}\n"))
                .file(&format!("{b}/start"), "2048\n")
                .file(&format!("{b}/size"), "2048\n")
                .dir(&format!("{b}/holders"));
        };
        part("vdb", 1, "253:17");
        part("vdb", 3, "253:19");
        t.disk("vdc", "253:32", &source_mbr(), 512)
            .file("/sys/block/vdc/size", "33554432\n");
        part("vdc", 1, "253:33");
        part("vdc", 3, "253:35");
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let mount = || {
            rows(&lay, &opts_j(&["--map", "vda=vdb"]), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Mount)
                .unwrap()
        };
        let vdb = "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n";
        let vdc = "40 35 253:35 / /mnt/bko-target rw,relatime - btrfs /dev/vdc3 rw\n41 40 253:33 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdc1 rw\n";
        // The target's own tree: done, as before.
        assert_eq!(mount().1, State::Done, "{:?}", mount());
        // vdc's: not done, and said whose it is.
        t.file("/proc/self/mountinfo", vdc);
        let r = mount();
        assert_eq!(r.1, State::NotDone, "{r:?}");
        assert!(
            r.2.contains("/mnt/bko-target is vdc's, /mnt/bko-target/boot is vdc's, which is no target"),
            "{r:?}"
        );
        // The target's mounted over vdc's (the mount stage's): done.
        t.file("/proc/self/mountinfo", format!("{vdc}{}", vdb.replace("36 35", "42 40").replace("37 36", "43 42")));
        assert_eq!(mount().1, State::Done, "{:?}", mount());
        // Nothing here names it (a device that is gone, an anonymous one):
        // taken as the run's own, as before.
        t.file(
            "/proc/self/mountinfo",
            "36 35 0:45 / /mnt/bko-target rw,relatime - btrfs /dev/vdx3 rw\n37 36 0:46 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdx1 rw\n",
        );
        assert_eq!(mount().1, State::Done, "{:?}", mount());
        // Close reads the same: vdc's tree left there isn't the run's open.
        t.file("/proc/self/mountinfo", vdc);
        let close = rows(&lay, &opts_j(&["--map", "vda=vdb"]), &s)
            .0
            .into_iter()
            .find(|r| r.0 == Stage::Close)
            .unwrap();
        assert_ne!(close.2, "still open", "{close:?}");
    }

    /// BSD night Z: a pool on a glabel was restored, and load ended with
    /// "close ran, but the disks don't show it done: not done (still open)".
    #[test]
    fn a_freebsd_glabel_is_nothing_that_close_takes_away() {
        assert!(!closes("/dev/label/tank%200"));
        assert!(!closes("/dev/label/swap"));
        for n in ["/dev/label/tank.eli", "/dev/vtbd4p2.eli", "/dev/mapper/label", "/dev/md/0", "/dev/gpt/label"] {
            assert!(closes(n), "{n}");
        }
    }

    /// The mounted snapshots that the restore stage makes don't keep the mount
    /// stage from being done; the system's own do, and with `--btrfs-snapshots
    /// copy`, where the mount stage mounts them, they do too.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_snapshot_not_made_yet_is_not_missing() {
        let t = rescue_j("status-mounted-later", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let v = crate::load::shared::mounted_tests::two_snapshots();
        record(&t, &v.compact(), &s);
        formatted(&t);
        mounted(&t);
        let lay = Layout::from_json(v).unwrap();
        let mount = |a: &[&str]| {
            let all = rows(&lay, &opts_j(&[&["--map", "vda=vdb"], a].concat()), &s).0;
            all.into_iter().find(|r| r.0 == Stage::Mount).unwrap()
        };
        let live = "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n";
        let home = "38 36 253:19 / /mnt/bko-target/home rw,relatime - btrfs /dev/vdb3 rw\n";
        t.file("/proc/self/mountinfo", live);
        let r = mount(&[]);
        assert!(
            r.1 != State::Done && r.2 == "not mounted: /mnt/bko-target/home",
            "{r:?}"
        );
        t.file("/proc/self/mountinfo", format!("{live}{home}"));
        assert_eq!(mount(&[]).1, State::Done, "{:?}", mount(&[]));
        let r = mount(&["--btrfs-snapshots", "copy"]);
        assert!(
            r.1 != State::Done && r.2.contains("/mnt/bko-target/mnt/a"),
            "{r:?}"
        );
    }

    // ---- restore fidelity: what a mutation run found no test held ----------

    /// A complete mark left by the restore of another backup of the same
    /// machine (same host, same disks, another dump time) isn't this one's:
    /// taken for it, --through would skip the restore and keep the older
    /// backup's files.
    #[test]
    fn another_backups_complete_mark_is_not_this_ones() {
        let t = rescue_j("status-json-other-backup", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let at = "2026-12-01T00:00:00Z";
        let l = sample::bios_mbr().replacen('{', &format!(r#"{{"generated": "{at}","#), 1);
        record(&t, &l, &s);
        mounted(&t);
        let restore = || {
            doc_of(&l, &["--map", "vda=vdb", "--only", "status", "--json"], &s)
                .1
                .arr_at(&["stages"])
                .iter()
                .find(|r| r.get_str("name") == Some("restore"))
                .and_then(|r| r.get_str("state").map(str::to_string))
                .unwrap()
        };
        assert!(mark(&l, &s).contains(at));
        t.file(
            &restore_done_marker(),
            mark(&l, &s).replace(at, "2001-02-03T04:05:06Z"),
        );
        assert_eq!(restore(), "partly");
        t.file(&restore_done_marker(), mark(&l, &s));
        assert_eq!(restore(), "done");
    }

    /// Open records the disks it takes only where the open gate would take
    /// them (`target::resumable`): in text mode, which has no gate, never the
    /// source machine's own disk, which the record would later let load skip
    /// partitioning or treat as its own work.
    #[test]
    fn open_adopts_no_record_for_the_sources_own_disk() {
        let t = rescue_j("status-open-adopt-same", &source_mbr());
        t.file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
        formatted(&t);
        let s = sys_j(&t, FakeRunner::default());
        let same = sample::bios_mbr().replacen(
            r#""wwid": null"#,
            r#""wwid": "naa.5000c500a1b2c3d4""#,
            1,
        );
        let a = opts_j(&[
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--only",
            "open",
            "--commit",
        ]);
        let (code, out, err) = crate::load::run(&a, &same, &s);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(s.exists(&opened_marker()), "{out}{err}");
        assert!(!s.exists(&target::table_record("vdb")), "{out}{err}");
    }

    /// An LV grown to another size than this plan's (another fit made it)
    /// leaves assemble not done even with every node there: the restore
    /// would copy into a volume that isn't the source's.
    #[test]
    fn an_lv_of_another_size_is_not_assembled() {
        let l = Layout::from_json(crate::json::parse(&sample::fittable_lvm(false)).unwrap()).unwrap();
        let grown = mbr_with(27_693_056 + 2_097_152);
        let lvs = "lvs --devicesfile  --devices /dev/vdb3 --noheadings --nosuffix --units b -o lv_size vg0/root";
        let o = fit_opts(&["--fit", "vda=fill-lv"]);
        for (extents, done) in [(3508u64, true), (3252, false)] {
            let t = bigger_target(grown.clone());
            let s = Sys::new(
                t.root(),
                Box::new(FakeRunner::default().with(lvs, &format!("  {}\n", extents * 4_194_304))),
                true,
            );
            let r = read(&l, &o, &s);
            assert!(!r.built.made.is_empty());
            for (_, node) in &r.built.made {
                t.file(&crate::other::node_path(&s, node), "");
            }
            let (rows, _) = rows(&l, &o, &s);
            let row = rows.iter().find(|r| r.0 == Stage::Assemble).unwrap();
            assert_eq!(row.1 == State::Done, done, "{row:?}");
        }
    }

    /// The refusal of a physical volume bigger than its partition names the way on that
    /// needs no source, a bigger disk, and load takes that; also inside LUKS.
    #[test]
    fn a_physical_volume_too_big_gets_its_room_on_a_bigger_disk() {
        for luks in [false, true] {
            let mut v = crate::json::parse(&sample::fittable_lvm(luks)).unwrap();
            let part = ["storage", "disks", "0", "partitions", "2"];
            v.at_mut(&part)
                .unwrap()
                .put("size_bytes", 14_178_844_672u64);
            let pv = [
                "storage",
                "lvm",
                "volume_groups",
                "0",
                "physical_volumes",
                "0",
            ];
            let pv = v.at_mut(&pv).unwrap();
            let extents = pv.get_u64("pe_count").unwrap() + 5;
            pv.put("pe_count", extents);
            let l = Layout::from_json(v).unwrap();
            let t = bigger_target(mbr_with(27_693_056));
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let refused = |more: &[&str]| {
                let a = [more, &["--erase", "/dev/vdb"]].concat();
                let o = fit_opts(&a);
                let p = target::prepare(&l, &o, &s);
                let all = commands::build(&p.layout, &o, &p.mapping).problems;
                all.into_iter().find(|p| p.contains("won't make it again"))
            };
            let text = refused(&[]).unwrap();
            let on = if luks { "dm-2" } else { "vda3" };
            let way = format!(
                "; or restore to a bigger disk, and give load --fit vda=fill, so that {on} gets at least "
            );
            assert!(text.contains(&way), "{text}");
            assert_eq!(refused(&["--fit", "vda=fill"]), None, "{luks}");
        }
        // A partition that isn't the largest doesn't grow: nothing is said of it.
        let mut v = crate::json::parse(&sample::second_group(true)).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions", "1"])
            .unwrap()
            .put("size_bytes", 1_999_634_432u64);
        let pv = [
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "physical_volumes",
            "0",
        ];
        v.at_mut(&pv).unwrap().put("pe_count", 477u64);
        let l = Layout::from_json(v).unwrap();
        let t = bigger_target(mbr_with(27_693_056));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = fit_opts(&["--erase", "/dev/vdb"]);
        let p = target::prepare(&l, &o, &s);
        let all = commands::build(&p.layout, &o, &p.mapping).problems;
        let text = all
            .iter()
            .find(|p| p.contains("won't make it again"))
            .unwrap();
        assert!(!text.contains("a bigger disk"), "{text}");
    }

    /// The same of a physical volume on a whole disk: any disk that is big enough.
    #[test]
    fn a_physical_volume_too_big_for_its_disk_gets_a_bigger_one() {
        let mut v = crate::json::parse(&sample::second_group(true)).unwrap();
        let disk = r#"{"name": "vdz", "kind": "disk", "size_bytes": 1999634432, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": null, "partitions": [], "content": {"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"}}"#;
        let disks = v.at_mut(&["storage", "disks"]).unwrap();
        disks
            .as_array_mut()
            .unwrap()
            .push(crate::json::parse(disk).unwrap());
        let pv = [
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "physical_volumes",
            "0",
        ];
        let pv = v.at_mut(&pv).unwrap();
        pv.put("device", "vdz");
        pv.put("pe_count", 477u64);
        let l = Layout::from_json(v).unwrap();
        for (sectors, fits) in [(1_999_634_432u64 / 512, false), (4_194_304, true)] {
            let t = bigger_target(mbr_with(27_693_056));
            t.disk("vdc", "253:32", &[0u8; 512], 512)
                .file("/sys/block/vdc/size", format!("{sectors}\n"));
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let o = fit_opts(&["--map", "vdz=vdc"]);
            let p = target::prepare(&l, &o, &s);
            let all = commands::build(&p.layout, &o, &p.mapping).problems;
            let text = all.into_iter().find(|p| p.contains("won't make it again"));
            let way =
                "; or restore to a disk of at least 1.9 GiB (2001731584 bytes) in place of vdz";
            assert_eq!(
                text.as_ref().map(|t| t.contains(way)),
                (!fits).then_some(true),
                "{text:?}"
            );
        }
    }

    // ---- audit list A, entry 1: a failed or unfinished restore read as done

    /// Open findings list A, entry 1 (Batch 6 re-check concern 1, Batch 4
    /// concern 2, b5-resume and b6-reformat side observations): with the
    /// tree closed (nothing open, every UUID on its device) close's row
    /// reads done, and `next` looked only at assemble's and format's
    /// unfinished marks.  So `--only close` after a restore or boot stage
    /// that failed, or a lone `--through format`, read "next: nothing;
    /// every stage is done" and `all_done: true`, and bko-rescue's Try
    /// again ended Done on a half-restored disk.  Now, while this
    /// session's marks say its restore of this layout onto these targets
    /// didn't reach the end of boot, `next` is mount (the tree has to be
    /// mounted again first), in text mode and under --json.  With no
    /// marks (a reboot, or a `--only close` repair after one) the tree
    /// decides, as before; a run that ended, a loader repair and a resume
    /// that booted read done.
    #[test]
    fn audit_la1_a_closed_tree_after_an_unfinished_restore_is_not_all_done() {
        // What this session left in RUN_DIR before its close: the
        // partition record, restore.started, restore.done, boot.started,
        // boot.done, opened; and the `next` status must give.
        struct Case {
            name: &'static str,
            record: bool,
            started: bool,
            complete: bool,
            boot_started: bool,
            booted: bool,
            opened: bool,
            next: Option<&'static str>,
        }
        let case = |name, record, started, complete, boot_started, booted, opened, next| Case {
            name,
            record,
            started,
            complete,
            boot_started,
            booted,
            opened,
            next,
        };
        let cases = [
            // A restore stage that failed (after the archiver, or the
            // archiver itself), then `--only close` (bko-rescue's Start
            // again begins so, and a text user may run it).
            case("restore-failed", true, true, false, false, false, false, Some("mount")),
            // The same on the source's own disk as found, in text mode
            // (partition skipped as done: no record).
            case("restore-failed-own-disk", false, true, false, false, false, false, Some("mount")),
            // A boot stage that failed, then close.
            case("boot-failed", true, true, true, true, false, false, Some("mount")),
            case("boot-failed-own-disk", false, true, true, true, false, false, Some("mount")),
            // A lone `--through format` (or partition and format alone):
            // nothing mounted, nothing restored.
            case("through-format", true, false, false, false, false, false, Some("mount")),
            // A resume that opened (after a reboot) and stopped before boot.
            case("opened-not-booted", true, false, false, false, false, true, Some("mount")),
            // Legitimate ends: a run to close, a loader repair (open, mount,
            // boot, close) or a resume that booted, and a reboot (no marks:
            // the tree decides, as for a `--only close` repair after one).
            case("clean", true, true, true, true, true, false, None),
            case("own-disk-clean", false, true, true, true, true, false, None),
            case("loader-repair", true, false, false, true, true, true, None),
            case("reboot", false, false, false, false, false, false, None),
        ];
        let l = sample::bios_mbr();
        let base = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--only", "status"];
        let mut wrong = Vec::new();
        for c in &cases {
            let t = rescue_j(&format!("status-la1-{}", c.name), &source_mbr());
            let s = sys_j(&t, FakeRunner::default());
            formatted(&t);
            let m = mark(&l, &s);
            if c.record {
                record(&t, &l, &s);
            }
            for (on, path) in [
                (c.started, restore_started_marker()),
                (c.complete, restore_done_marker()),
                (c.boot_started, boot_started_marker()),
                (c.opened, opened_marker()),
            ] {
                if on {
                    t.file(&path, m.as_str());
                }
            }
            if c.booted {
                t.file(&boot_marker(), "");
            }
            let (code, text, err) = crate::load::run(&opts_j(&base), &l, &s);
            assert_eq!(code, EXIT_OK, "{}: {text}{err}", c.name);
            let (code, v, err) = doc_of(&l, &[&base[..], &["--json"]].concat(), &s);
            assert_eq!(code, EXIT_OK, "{}: {err}", c.name);
            // The shape: the tree closed, close's row done.
            let close = v
                .arr_at(&["stages"])
                .iter()
                .find(|r| r.get_str("name") == Some("close"))
                .and_then(|r| r.get_str("state").map(str::to_string));
            assert_eq!(close.as_deref(), Some("done"), "{}: {text}", c.name);
            let nothing = if c.complete || c.booted {
                "\nnext: nothing; every stage is done\n"
            } else {
                "\nnext: nothing that can be seen from here\n"
            };
            let want_text = c.next.map_or_else(
                || nothing.to_string(),
                |n| format!("\nnext: {n}\n"),
            );
            let got = (
                text.contains(&want_text),
                v.get_str("next").map(str::to_string),
                v.get_bool("all_done"),
            );
            // Done as far as the disks show, with no record of the copy: said
            // so (a power cut in the middle of one, then a restart).
            let unsure = c.next.is_none() && !c.complete && !c.booted;
            assert_eq!(
                text.contains("# This system has no record of the copy: it restarted since"),
                unsure,
                "{}: {text}",
                c.name
            );
            let want = (true, c.next.map(str::to_string), Some(c.next.is_none()));
            if got != want {
                wrong.push(format!(
                    "{}: want next {:?} (all_done {}), got text {:?}, json next {:?}, all_done {:?}",
                    c.name,
                    c.next,
                    c.next.is_none(),
                    text.lines().last(),
                    got.1,
                    got.2
                ));
                continue;
            }
            // Where it isn't done and the session's partition stage wrote
            // the disk, Go on (Try again) runs from mount to close: the
            // tree is mounted again before the copy or boot runs.  With
            // the copy complete (restore.done), not the copy again: mount,
            // boot, close (audit review P-1).
            if c.next.is_some() && c.record && !c.opened {
                let stages = if c.complete {
                    r#"["mount","boot","close"]"#
                } else {
                    r#"["mount","restore","boot","close"]"#
                };
                assert_eq!(
                    v.at(&["resume"]).unwrap().compact(),
                    format!(r#"{{"go_on":true,"why":[],"stages":{stages}}}"#),
                    "{}",
                    c.name
                );
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The boot stage's start mark names the layout and targets, as the
    /// copy marks do (audit list A, entry 1): a boot stage that began and
    /// didn't end is this restore's, not another layout's in the session.
    #[test]
    fn audit_la1_a_failed_boot_stage_leaves_its_start_mark_for_this_layout() {
        let t = rescue_j("status-la1-boot-mark", &source_mbr());
        let s = sys_j(&t, FakeRunner::default());
        let l = sample::bios_mbr();
        record(&t, &l, &s);
        mounted(&t);
        formatted(&t);
        t.file(&restore_started_marker(), mark(&l, &s))
            .file(&restore_done_marker(), mark(&l, &s));
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let o = opts_j(&["--map", "vda=vdb", "--only", "boot", "--commit"]);
        let fail = |c: &commands::Cmd, _: &mut Option<std::fs::File>, _: &Sys| {
            if c.shell().contains("grub-install") {
                Err("grub-install: it failed".to_string())
            } else {
                Ok(Vec::new())
            }
        };
        let (code, out, err) = crate::load::exec::run_with(&lay, &o, &s, &[Stage::Boot], &fail);
        assert_eq!(code, super::super::EXIT_FAILED, "{out}{err}");
        assert!(!s.exists(&boot_marker()), "{out}{err}");
        assert_eq!(s.read(&boot_started_marker()), Some(mark(&l, &s)), "{out}{err}");
    }
}
