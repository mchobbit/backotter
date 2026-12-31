//! `bko-backup check [--full] [--repair]` (docs/design/bko-backup.md, "CLI",
//! Run steps 13 and 14, open question 19): the backups read back, and the
//! way out of a damaged pack.
//!
//! `check` reads all the data of the newest snapshot; `--full`, that of
//! every snapshot not tagged `bko-damaged`.  It never untags anything.  A
//! pack that fails its read marks the repository damaged (exit 6), and no
//! backup runs until a repair has finished.
//!
//! `check --repair` takes the damaged packs out, in this order: the mark is
//! written before anything is moved, and is the last thing to go.
//!
//! 1. The whole repository is read, and the damage found marked at once.
//!    When every backup is tagged `bko-damaged` and the index lacks a tree
//!    of one, each pack the index names is read by its name, or a repair
//!    stopped after step 4 could never be finished.  When no pack is damaged,
//!    the index lacks a blob or a tree (or a snapshot is tagged
//!    `bko-damaged`) and the repository has a pack that the index doesn't
//!    name (index files lost), `repair index` comes before all else, as what
//!    is missing may be in it.  A pack it can't take in stops the repair
//!    before a snapshot is tagged, the mark as it is; but not when the mark
//!    names a pack that is gone from the repository, as a repair that was
//!    stopped leaves it: what is missing went with that one.
//! 2. That read stands for any read owed: `bko-read-owed` is removed, then
//!    `read-all` and `read-packs`.
//! 3. The packs that failed it are taken out of the index, inside Run step
//!    14's items 1-6 (`list packs` before and after; `read-all`, and the tag
//!    on the group's newest checked snapshot, meanwhile).
//! 4. Each snapshot not tagged `bko-damaged` is checked without
//!    `--read-data`; one whose blobs or trees are now missing is tagged
//!    `bko-unchecked` and `bko-damaged`.
//! 5. The mark is removed, only when no check of step 4 failed for another
//!    reason and the drive was synced.
//!
//! The next backup uploads again the missing blobs of files still on the
//! machine.  The first due prune after a checked backup forgets this tool's
//! damaged snapshots of its group that still miss blobs or trees (open
//! question 19, changed 2026-12-22), and keeps those whole again, and all of
//! them while the repository has a pack the index doesn't name.  Never
//! `repair snapshots`.
//!
//! Taking a pack out: on a local repository its file is moved out of `repo/`
//! into the machine's folder (`damaged-packs/ID`, kept, never deleted;
//! `Machine::take_out_pack`), and `rustic-bko repair index` then drops it
//! from the index.  The pack a check names is looked up by its whole ID in the
//! backend's list and the index's, so one that is gone already (lost from the
//! drive, or moved by a repair that was stopped before its `repair index`)
//! only leaves the index.  A REST server's files can't be moved by this tool,
//! and no rustic-bko command drops a named pack from a repository: refused,
//! saying the fork change it needs.

use super::decide::{self, DAMAGED_TAG, READ_OWED, Verdict};
use super::owed;
use super::report::Report;
use super::{Host, Opened, Opening, Start, open_repository};
use crate::exit::{Exit, Stop};
use crate::rustic::parse::is_id;
use crate::rustic::{Checked, ReadData, Rustic, Snapshot, TagChange, UNCHECKED};
use crate::state;
use crate::store::{self, Machine, TakenOut};
use std::collections::BTreeSet;
use std::path::Path;

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// The folder in the machine's folder that takes the packs `--repair`
/// moves out of `repo/`.
pub const DAMAGED_PACKS: &str = store::DAMAGED_PACKS;

/// `bko-backup check`: Ok when the read passed (or `--repair` repaired).
/// REPAIR reads the whole repository, FULL or not.
///
/// # Errors
///
/// Why not: damage found (6, even when the mark couldn't be written); a read
/// or a repair that failed (1); not set up (2); refused (3); another run at
/// work, or the target absent (4).
pub fn check(h: &mut dyn Host, full: bool, repair: bool, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let st = state::load(&h.paths().state)?;
    let programs = h.open_bundle(&mut |l| rep.say(l))?;
    let mut machine = None;
    let say = &mut |l: &str| rep.say(l);
    let o = open_repository(h, &st, &programs, Opening::Check, &mut machine, None, say)?;
    if repair {
        return self::repair(h, &o, machine.as_ref(), &st.dir, rep);
    }

    let ids = if full {
        owed::whole_read_ids(&o.snaps)
    } else {
        o.snaps.last().map(|s| s.id.clone()).into_iter().collect()
    };
    // A check given no ID would take every snapshot.
    if ids.is_empty() {
        if !o.snaps.is_empty() {
            return Err(failed(
                "nothing_to_read",
                "every snapshot is tagged bko-damaged: run a backup (it uploads the missing blobs again)",
            ));
        }
        rep.say("the repository has no snapshot: nothing to read");
        return Ok(());
    }
    rep.say(&format!(
        "reading all the data of {} snapshot(s)",
        ids.len()
    ));
    let c =
        o.r.check(&ids, ReadData::All)
            .map_err(|e| failed("check_failed", e))?;
    match decide::verdict(&c) {
        Verdict::Passed => {
            rep.say("every pack read back");
            Ok(())
        }
        Verdict::Damaged(packs) => Err(owed::mark_damaged(
            &o.r,
            &st.dir,
            &o.repository_id,
            &packs,
            "bko-backup check",
            &mut |l| rep.say(l),
        )),
        Verdict::NotIndexed(found) | Verdict::Failed(found) => Err(failed(
            "check_failed",
            format!("the check failed: {}", found.join("; ")),
        )),
    }
}

/// Whether all that check C found is blobs the index lacks, as after a
/// repair that was stopped once its packs were out of the index.  Step 4 tags
/// the snapshots that need them; they are no reason to stop.
///
/// Nor are trees it lacks, when C read the packs `BY_NAME`: every backup is
/// tagged then, and the packs were read all the same.  Any other check stopped
/// at such a tree, and read no pack.
fn only_missing(c: &Checked, by_name: bool) -> bool {
    let found = &c.findings;
    let damage = found.packs.iter().any(|p| p.kind.is_damage());
    // Trees that couldn't be walked for another reason are counted, however
    // many errors there are: the first line of such an error doesn't say why.
    let unread = by_name && found.unread_trees > 0;
    let expected = |e: &String| {
        e.contains("is missing in index")
            || (by_name && e.starts_with("error checking trees"))
            // rustic-bko's last word after any error.
            || e.contains("check found errors")
    };
    !damage && !unread && found.errors.iter().all(expected)
}

/// `check --repair` of the repository O, its state in DIR, MACHINE its
/// folder on a local store.  The order of the steps is what makes a stop
/// half way safe: nothing is moved before the damage is marked, and the mark
/// goes last.
///
/// # Errors
///
/// A step failed, or can't be done on a REST server.  Only the last step
/// removes the mark.
fn repair(
    sys: &dyn Host,
    o: &Opened,
    machine: Option<&Machine>,
    dir: &Path,
    rep: &mut Report,
) -> Result<(), Stop> {
    // autorewritten
    let r = &o.r;
    // 1. The whole read, and its damage marked.
    let WholeRead {
        snaps,
        c,
        by_name,
        mut tagged,
    } = read_whole(o, dir, rep)?;
    let damaged = mark_found(o, dir, &c, by_name, rep)?;
    all_were_read(&c)?;

    // 2. It stands for any read owed.
    let owing: Vec<String> = snaps
        .iter()
        .filter(|s| s.has_tag(READ_OWED))
        .map(|s| s.id.clone())
        .collect();
    owed::settled(r, dir, &owing)?;

    // 3. The damaged packs out of the index.
    if damaged.is_empty() {
        rep.say("no pack failed its read");
    } else {
        let host = snaps.last().map_or("", |s| &s.hostname);
        drop_packs(o, machine, dir, host, &damaged, rep)?;
    }

    // 4. The snapshots that lost blobs or trees tagged.
    tagged.extend(tag_lost(r, rep)?);

    // 5. The mark goes, once all this is on the drive: if a bad pack were
    // still there after a power cut, later backups would reuse it.
    if let Some(why) = sys.sync_target() {
        return Err(failed(
            "sync_failed",
            format!(
                "{why}; what the repair changed may not be on it: run `bko-backup check --repair` again"
            ),
        ));
    }
    owed::clear_damage(dir).map_err(|e| failed("state", e))?;
    rep.say(&format!(
        "repaired: {} pack(s) taken out of the index, {} snapshot(s) tagged bko-damaged (each can't be restored whole while its blobs are missing; its other files can); the next backup uploads again the blobs of files still on the machine, and the first due prune after a checked backup forgets this machine's damaged snapshots still missing blobs (their other files go with them), keeping those whole again, and all of them while the repository has a pack that the index doesn't name",
        damaged.len(),
        tagged.len()
    ));
    Ok(())
}

/// Step 1's read.
struct WholeRead {
    /// The snapshots as they were when it began.
    snaps: Vec<Snapshot>,
    /// What it found.
    c: Checked,
    /// Every backup is tagged `bko-damaged`, and the packs were read by
    /// name (`Rustic::check_by_name`).
    by_name: bool,
    /// The backups that `tag_lost` tagged before it.
    tagged: BTreeSet<Backup>,
}

/// Step 1's read made.
///
/// A blob or a tree the index lacks may be in a pack that the index doesn't
/// name (index files lost): `repair index` takes those in, and all is read
/// again, before any snapshot is tagged for what only the index had lost.  It
/// takes them in for a snapshot tagged before too (this read names none of
/// those): step 14 keeps them all while there is such a pack.  All is read
/// again then as well, once it took one in: the read before it didn't cover
/// that pack, and the index may now name it for a good backup's blobs.
///
/// A snapshot whose tree is gone from the index (a repair was stopped after
/// its `repair index`) ends rustic-bko's check before it reads any data.
/// Such a check stands for nothing: step 4 comes first then, and the read
/// is made again without that snapshot.  When every backup is tagged by
/// then no snapshot is left to name, and a check of them all would stop at
/// that tree again: the packs are read by name.  Not when
/// the first check names damaged packs all the same (`Rustic::check` then
/// read the packs by name): those go first.
///
/// # Errors
///
/// A check, `repair index` or a tag change failed; or `none_left_out`'s.
fn read_whole(o: &Opened, dir: &Path, rep: &mut Report) -> Result<WholeRead, Stop> {
    // autorewritten
    let read =
        |snaps: &[Snapshot]| owed::whole_read(&o.r, snaps).map_err(|e| failed("check_failed", e));
    rep.say("reading the whole repository");
    let mut c = read(&o.snaps)?;
    let mut index_repaired = false;
    let tagged_before = o.snaps.iter().any(|s| s.has_tag(DAMAGED_TAG));
    if index_lacks(&c) || (tagged_before && c.findings.damaged().is_empty()) {
        let mut left = unindexed(&o.r)?;
        if !left.is_empty() {
            let lacking = index_lacks(&c);
            rep.say(&if lacking {
                format!(
                    "a snapshot's blobs or trees aren't in the index, and nor are {} pack(s) in the repository: `repair index` first, then the whole repository read again",
                    left.len()
                )
            } else {
                format!(
                    "{} pack(s) in the repository aren't in the index, and may have what a snapshot tagged bko-damaged is missing: `repair index` takes in those it can read, and if there are any the whole repository is read again",
                    left.len()
                )
            });
            o.r.repair_index().map_err(|e| failed("repair_index", e))?;
            index_repaired = true;
            let before = left.len();
            left = unindexed(&o.r)?;
            if lacking || left.len() < before {
                c = read(&o.snaps)?;
            }
        }
        // Blobs that only tagged snapshots miss are no bar: none is left to tag.
        let to_tag = !owed::whole_read_ids(&o.snaps).is_empty();
        if index_lacks(&c) && (to_tag || c.findings.missing_trees > 0) {
            none_left_out(o, dir, &left, rep)?;
        }
    }
    if c.findings.missing_trees == 0 || !c.findings.damaged().is_empty() {
        return Ok(WholeRead {
            snaps: o.snaps.clone(),
            c,
            by_name: false,
            tagged: BTreeSet::new(),
        });
    }
    if !o.snaps.iter().all(|s| s.has_tag(DAMAGED_TAG)) {
        rep.say(if index_repaired {
            "a snapshot's trees still aren't in the index: it is tagged first, then the whole repository read"
        } else {
            "a snapshot's trees are no longer in the index (a repair stopped after `repair index`): it is tagged first, then the whole repository read"
        });
    }
    let tagged = tag_lost(&o.r, rep)?;
    let snaps = o.r.snapshots().map_err(|e| failed("snapshots", e))?;
    let (c, by_name) = match snaps.last() {
        Some(newest) if owed::whole_read_ids(&snaps).is_empty() => {
            rep.say(
                "every backup is tagged bko-damaged, and trees of one are no longer in the index: every pack in the index is read by its name",
            );
            let c = o.r.check_by_name(&newest.id);
            (c.map_err(|e| failed("check_failed", e))?, true)
        }
        _ => (read(&snaps)?, false),
    };
    Ok(WholeRead {
        snaps,
        c,
        by_name,
        tagged,
    })
}

/// The first three of PACKS by their whole IDs, and how many more there are.
fn some_of(packs: &[String]) -> String {
    let first = packs.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    match packs.len().saturating_sub(3) {
        0 => first,
        more => format!("{first} and {more} more"),
    }
}

/// The packs the repository has that the index doesn't name.
fn unindexed(r: &Rustic) -> Result<Vec<String>, Stop> {
    r.unindexed_packs().map_err(|e| failed("list_packs", e))
}

/// Whether the check C found blobs or trees that the index lacks, and no
/// damaged pack: the index may be all that lost them.
fn index_lacks(c: &Checked) -> bool {
    let found = &c.findings;
    (found.missing_blobs > 0 || found.missing_trees > 0) && found.damaged().is_empty()
}

/// Ok when LEFT, the packs the repository has that the index doesn't name once
/// `repair index` has run, is empty; or when the mark in DIR says where the
/// missing blobs or trees went (`taken_out_before`), or a leftover of a backup
/// cut short would stop such a repair for good.
///
/// # Errors
///
/// Neither: what is missing may be in LEFT.  Were the snapshots tagged and the
/// mark to go now, backups that those packs, mended, could make whole would
/// count as damaged.
fn none_left_out(o: &Opened, dir: &Path, left: &[String], rep: &mut Report) -> Result<(), Stop> {
    if left.is_empty() {
        return Ok(());
    }
    let what = format!(
        "{} pack(s) in the repository aren't in the index even after `repair index` ({})",
        left.len(),
        some_of(left)
    );
    if taken_out_before(o, dir)? {
        rep.say(&format!(
            "{what}; the repair goes on, as a damaged pack is gone from the repository already"
        ));
        return Ok(());
    }
    Err(failed(
        "packs_not_indexed",
        format!(
            "{what}, so the missing blobs or trees may be in them: the repair stops here, no snapshot was tagged and no pack was taken out; `repair index` says why it can't read them: run it with the rustic-bko that bko-backup uses ({}), this repository and its password; if they can't be mended, move these pack files out of the repository's data folder (keep them) and run `bko-backup check --repair` again",
            o.programs.rustic.name().display()
        ),
    ))
}

/// Whether the damage mark in DIR names a pack that the repository no longer
/// has: a repair that was stopped took it out, or the drive lost it.  A mark
/// that can't be read names none.
///
/// # Errors
///
/// The packs couldn't be listed.
fn taken_out_before(o: &Opened, dir: &Path) -> Result<bool, Stop> {
    let Ok(Some(mark)) = owed::damage(dir, &o.repository_id) else {
        return Ok(false);
    };
    let there = o.r.list_packs().map_err(|e| failed("list_packs", e))?;
    // A pack may be marked by its first digits alone.
    let gone = |named: &String| !there.iter().any(|p| p.starts_with(named.as_str()));
    Ok(mark.packs.iter().any(gone))
}

/// The packs that failed the whole read C (`BY_NAME`: as `WholeRead` has
/// it), by their whole IDs, once the repository is marked damaged with them;
/// none when no pack did.
///
/// # Errors
///
/// The read failed for another reason than damage or `only_missing`;
/// the mark couldn't be written; or a pack's whole ID can't be told (the
/// mark then names the packs as the check did).
fn mark_found(
    o: &Opened,
    dir: &Path,
    c: &Checked,
    by_name: bool,
    rep: &mut Report,
) -> Result<Vec<String>, Stop> {
    // autorewritten
    let named = match decide::verdict(c) {
        Verdict::Damaged(packs) => packs,
        Verdict::Passed => return Ok(Vec::new()),
        Verdict::NotIndexed(_) | Verdict::Failed(_) if only_missing(c, by_name) => {
            return Ok(Vec::new());
        }
        Verdict::NotIndexed(found) | Verdict::Failed(found) => {
            return Err(failed(
                "check_failed",
                format!(
                    "the whole read failed otherwise, so nothing is repaired: {}",
                    found.join("; ")
                ),
            ));
        }
    };
    let (packs, written) = owed::record_damage(
        &o.r,
        dir,
        &o.repository_id,
        &named,
        "bko-backup check --repair",
        &mut |l| rep.say(l),
    );
    written.map_err(|e| failed("state", format!("the damage mark couldn't be written: {e}")))?;
    if packs.iter().all(|p| is_id(p)) {
        return Ok(packs);
    }
    // Marked as the check named them: the packs couldn't be listed, or a
    // name fits none or several.  Tried once more, now to stop with why.
    let known = o.r.known_packs().map_err(|e| failed("list_packs", e))?;
    decide::whole_packs(&packs, &known).map_err(|e| failed("repair", e))
}

/// Ok when the whole read C left no pack unread.
///
/// # Errors
///
/// A pack couldn't be read, and isn't known to be damaged: the repair would
/// leave it in and still take the mark away.
fn all_were_read(c: &Checked) -> Result<(), Stop> {
    // autorewritten
    let unread: Vec<&str> = c.findings.unreadable().map(|p| p.line.as_str()).collect();
    if unread.is_empty() {
        return Ok(());
    }
    Err(failed(
        "check_failed",
        format!(
            "nothing is repaired and the repository stays marked damaged, since not every pack could be read: {}",
            unread.join("; ")
        ),
    ))
}

/// Step 3: the packs DAMAGED moved out of MACHINE's repository, then `repair
/// index`, both as the action of Run step 14's items 1-6 for the group of
/// HOST.
///
/// # Errors
///
/// A REST repository (no MACHINE), or a step that failed.
fn drop_packs(
    o: &Opened,
    machine: Option<&Machine>,
    dir: &Path,
    host: &str,
    damaged: &[String],
    rep: &mut Report,
) -> Result<(), Stop> {
    // autorewritten
    let Some(machine) = machine else {
        return Err(failed(
            "repair_not_built",
            format!(
                "pack(s) {} failed their read, and a pack can't be taken out of a REST repository by this tool: that needs a rustic-bko change (a command that drops named packs from the index and the server); until then copy the repository to a local drive and repair it there",
                damaged.join(", ")
            ),
        ));
    };
    let mut action = || {
        take_out(machine, damaged, &mut |l| rep.say(l))?;
        o.r.repair_index().map_err(|e| failed("repair_index", e))
    };
    // REP is the action's meanwhile: what the items themselves say waits,
    // and goes unsaid when one fails.
    let mut lines = Vec::new();
    owed::around_pack_writes(
        &o.r,
        dir,
        &o.repository_id,
        host,
        &mut owed::Tracked::default(),
        &mut action,
        &mut |_| Ok(()),
        &mut |l| lines.push(l.to_string()),
    )?;
    for l in &lines {
        rep.say(l);
    }
    Ok(())
}

/// A backup, whichever copy of its snapshot (a tag change that was cut short
/// can leave two): the ID it was first saved with, and its tree.
type Backup = (String, String);

/// Step 4 of the repair: each snapshot not tagged `bko-damaged` checked
/// without `--read-data`, and tagged `bko-unchecked` and `bko-damaged` when
/// its blobs or trees are missing.  The backups that were tagged.
///
/// # Errors
///
/// A check or a tag change that failed, at once; a snapshot whose check
/// failed otherwise, once every snapshot was checked.  The repair ends there,
/// so a damage mark stays.
fn tag_lost(r: &Rustic, rep: &mut Report) -> Result<BTreeSet<Backup>, Stop> {
    // autorewritten
    // The index as the drive has it: `repair index` may just have written it.
    r.fresh().map_err(|e| failed("check_failed", e))?;
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    let as_damaged = TagChange::Add(vec![UNCHECKED.into(), DAMAGED_TAG.into()]);
    let mut tagged = BTreeSet::new();
    let mut other = Vec::new();
    for s in snaps.iter().filter(|s| !s.has_tag(DAMAGED_TAG)) {
        let c = r
            .check(std::slice::from_ref(&s.id), ReadData::None)
            .map_err(|e| failed("check_failed", e))?;
        match lost(&c) {
            Lost::Nothing => {}
            Lost::Data => {
                let now = r
                    .tag(&s.id, &as_damaged)
                    .map_err(|e| failed("tag_failed", e))?;
                rep.say(&format!(
                    "snapshot {} lost blobs or trees (no pack in the index has them): tagged bko-unchecked and bko-damaged (now {})",
                    s.id, now.id
                ));
                tagged.insert((s.first_id().to_string(), s.tree.clone()));
            }
            Lost::Other(lines) => other.push(format!("snapshot {}: {}", s.id, lines.join("; "))),
        }
    }
    if !other.is_empty() {
        return Err(failed(
            "check_failed",
            format!(
                "a snapshot's check failed otherwise, so the repository stays marked damaged: {}",
                other.join(" / ")
            ),
        ));
    }
    Ok(tagged)
}

/// What a check without `--read-data` of one snapshot says it lost.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    Nothing,
    /// Blobs or trees the index no longer has.
    Data,
    /// The check failed otherwise (its first errors): nothing says that the
    /// snapshot is damaged, nor that it is whole.
    Other(Vec<String>),
}

/// What the check C says: anything missing decides, whatever else it found.
pub(crate) fn lost(c: &Checked) -> Lost {
    // autorewritten
    let found = &c.findings;
    if found.missing_blobs > 0 || found.missing_trees > 0 {
        return Lost::Data;
    }
    if c.passed {
        return Lost::Nothing;
    }
    // Without rustic-bko's last line, which only says that there were some.
    let errors = found
        .errors
        .iter()
        .filter(|e| !e.contains("check found errors"));
    Lost::Other(errors.take(5).cloned().collect())
}

/// The packs IDS (whole IDs) moved out of the repository of the machine M
/// (`Machine::take_out_pack`: into `damaged-packs/`, kept), each said.  One
/// that is gone already (lost, or moved by a repair that was stopped) is
/// said too, and left to `repair index`.
///
/// # Errors
///
/// A pack's file couldn't be moved; those before it are out by then, and
/// those after it aren't tried.
pub fn take_out(m: &Machine, ids: &[String], say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
    // autorewritten
    for id in ids {
        match m.take_out_pack(id).map_err(|e| failed("repair", e))? {
            TakenOut::Moved(to) => say(&format!(
                "pack {id} moved out of the repository to {}",
                to.display()
            )),
            TakenOut::Absent => say(&format!(
                "pack {id} isn't in the repository any more: the index only drops it"
            )),
        }
    }
    Ok(())
}

/// A test runs `check` on a machine of its own (`Bench`) and reads two texts:
/// `said`, what the command says, its last line how it ended; and `calls`,
/// what it called, each line begun with the packs and marks there were then:
/// `[dddd eeee damaged]` is the packs d and e in the repository, and the file
/// `state/damaged`.
#[cfg(test)]
mod tests {
    use super::{Lost, check, lost, only_missing, some_of};
    use crate::exit::{Exit, Stop};
    use crate::installid::InstallId;
    use crate::run::{Host, Paths, Start, bundle::Programs, report::Report};
    use crate::rustic::local::{Drive, PackRead};
    use crate::rustic::{Checked, parse::findings};
    use crate::store::{Machine, Store};
    use crate::tree::{Plan, Setup};
    use bko_holt::testutil::{TempDir, executable};
    use bko_holt::{DumpError, DumpRequest, json::Value};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::{fs, fs::Permissions, process::Command, sync::atomic::AtomicBool};

    /// The stand-in for rustic-bko.  Its folder has `snaps`, a snapshot a
    /// line; `index`, a pack ID a line; and the packs in `repo/data`.
    const SCRIPT: &str = r#"#!/bin/sh
cd "${0%/*}"
[ "$1" != -P ] || shift 6 # the options that name the repository

# What is asked while the repository is opened.
case "$*" in
--version | *--help) echo "rustic-bko --add-file"; exit ;;
cat* | dump*) cat "$1"; exit ;;
esac

# The call noted, on a new line when the packs or the marks have changed.
packs() { for p in repo/data/*/????*; do [ ! -f "$p" ] || echo "${p##*/}"; done; }
marks=$(cd state; ls -d damaged read-all read-packs 2>/dev/null)
there="[$(echo $(packs) $marks)]"
case "$(tail -n 1 calls)" in "$there"*) ;; *) printf '\n%s' "$there" >> calls ;; esac
printf ' %s;' "$*" >> calls

# `fails` has "every" or "first", then how the calls that fail begin.
read -r which begin < fails
case "$*" in "$begin"*)
    [ "$which" = every ] || echo "no call" > fails
    echo "[ERROR] no" >&2
    exit 9 ;;
esac

case "$*" in
snapshots*) echo "[$(paste -s -d , snaps)]" ;;
"list packs") packs ;;
"list indexpacks") sed 's/.*/Data & 9 x/' index ;;
"repair index") packs | grep -v bbbb > index ;; # it can't read the pack b
tag*)
    # The new ID is the old one without its first digit, and an `a`.
    for id; do case $id in
    --add=*) edit="$edit;s/\[/&\"${id#*=}\",/" ;;
    --remove=*) edit="$edit;s/\"${id#*=}\",//" ;;
    esac; done
    sed "/\"id\":\"$id/{s/\"id\":\"$id/\"id\":\"${id#?}a/$edit;}" snaps > new && mv new snaps ;;
check*)
    # The Nth check finds what is in `checkN`.
    found=check$(tr ';' '\n' < calls | grep -c ' check ')
    [ ! -s "$found" ] || { cat "$found"; echo "[ERROR] check found errors!"; exit 1; } >&2 ;;
esac
"#;

    /// The machine's install ID, and its drive's file system.
    const ID: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
    const LOCAL: &str = r#""kind":"local","uuid":"0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b""#;
    const REST: &str = r#""kind":"rest","url":"rest:http://nas/r""#;

    /// Snapshots: each its ID, the ID it was first saved with, and a tag.
    const TWO: &str = "1 1 bko-read-owed, 2 2 x";

    /// A machine set up, its folder on the drive AT: `SCRIPT` and its files,
    /// and the state.
    struct Bench {
        drive: TempDir,
        at: PathBuf,
        paths: Paths,
    }

    /// WHAT noted among the calls of the script in AT; it can fail as they do.
    fn note(at: &Path, what: &str) -> Result<(), String> {
        let mut call = Command::new(at.join("rustic-bko"));
        let passed = call.arg(what).output().unwrap().status.success();
        passed.then_some(()).ok_or(format!("no {what}"))
    }

    type Say<'a> = &'a mut dyn FnMut(&str);

    /// A function that a check has no use for.
    macro_rules! not_asked {
        ($($function:tt)*) => { $($function)* { unreachable!() } };
    }

    impl Host for Bench {
        fn paths(&self) -> &Paths {
            &self.paths
        }
        fn start(&mut self, how: Start, _: Say<'_>) -> Result<(), Stop> {
            note(&self.at, &format!("{how:?}")).map_err(|e| Stop::new(Exit::Failed, "start", e))
        }
        fn open_bundle(&mut self, _: Say<'_>) -> Result<Programs, Stop> {
            let program = self.at.join("rustic-bko");
            Ok(Programs {
                holt: (&program).into(),
                rustic: program.into(),
                backup: None,
                dir: PathBuf::new(),
            })
        }
        fn mount_target(&mut self, _: &str, _: bool, _: Say<'_>) -> Result<Option<PathBuf>, Stop> {
            Ok(Some(self.drive.path().into()))
        }
        fn pin(&mut self, _: &Machine) -> Result<PathBuf, String> {
            Ok(self.at.join("repo"))
        }
        fn drive(&self, _: &Path) -> Box<dyn Drive> {
            Box::new(Disk(self.at.clone()))
        }
        fn sync_target(&self) -> Option<String> {
            note(&self.at, "sync").err()
        }
        fn stop_flag(&self) -> Option<&'static AtomicBool> {
            None
        }
        fn now(&self) -> i64 {
            0
        }

        not_asked!(fn busy(&mut self) -> Vec<String>);
        not_asked!(fn hold_awake(&mut self, _: Say<'_>));
        not_asked!(fn dump(&mut self, _: &DumpRequest) -> Result<String, DumpError>);
        not_asked!(fn special(&self) -> crate::special::Live);
        not_asked!(fn others(&mut self, _: &Value, _: &Setup<'_>) -> Result<Vec<String>, Stop>);
        not_asked!(fn root_meta(&self) -> Result<Value, String>);
        not_asked!(fn build_tree(&mut self, _: &Plan, _: Say<'_>) -> Result<PathBuf, Stop>);
        not_asked!(fn release_tree(&mut self) -> Vec<String>);
    }

    /// The drive of the `Bench` at this folder.
    struct Disk(PathBuf);

    impl Drive for Disk {
        fn fresh(&self) -> Result<(), String> {
            note(&self.0, "fresh")
        }
        fn read_pack(&self, _: &str) -> PackRead {
            PackRead::Unsure("no right to it".into())
        }
        fn answers(&self) -> Result<(), String> {
            Ok(())
        }
    }

    /// The file NAME in AT with TEXT.
    fn put(at: &Path, name: &str, text: &str) {
        let file = at.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    impl Bench {
        /// The repository, on TARGET, has the packs d and e, f in the index
        /// alone, and a folder where the pack a should be.  It has SNAPS, all of
        /// one tree, 1 of another host.  A read is owed.  An ID is its digit
        /// 64 times.
        fn new(target: &str, snaps: &str) -> Self {
            // autorewritten
            let drive = TempDir::new("bkob-check");
            let store = Store::open(drive.path(), "2026-12-16T00:00:00Z").unwrap();
            let machine = store.machine(&InstallId::parse(ID).unwrap()).unwrap();
            let at = machine.path().to_path_buf();
            let whole = |digit: &str| digit.repeat(64);
            put(&at, &format!("repo/data/aa/{}/x", whole("a")), "");
            put(&at, &format!("repo/data/dd/{}", whole("d")), "");
            put(&at, &format!("repo/data/ee/{}", whole("e")), "");
            let index = ["a", "d", "e", "f"].map(whole).join("\n");
            put(&at, "index", &(index + "\n"));
            let line = |snap: &str| {
                let [id, first, tag] = [0, 1, 2].map(|n| snap.split(' ').nth(n).unwrap());
                let host = if first == "1" { "old" } else { "h" };
                let (id, original) = (whole(id), whole(first));
                [
                    format!(r#"{{"id":"{id}","original":"{original}","hostname":"{host}","#),
                    format!(r#""time":"2026-12-16T03:01:0{first}Z","tree":"t","#),
                    format!(r#""tags":["{tag}","bko-backup"]}}"#),
                ]
                .concat()
            };
            let lines: Vec<String> = snaps.split_terminator(", ").map(line).collect();
            put(&at, "snaps", &lines.join("\n"));
            let repo = whole("c");
            put(&at, "cat", &format!(r#"{{"id":"{repo}","version":2}}"#));
            let system = r#"{"format":"backotter-system","machine":{"install_id":"ID"}}"#;
            put(&at, "dump", &system.replace("ID", ID));
            let head = r#""format":"bko-backup-config","schema":1,"asked_all":true"#;
            let config = format!(
                r#"{{{head},"disks":["D"],"repository_id":"{repo}","target":{{{target}}}}}"#
            );
            put(&at, "state/config.json", &config);
            put(&at, "state/install-id", ID);
            put(&at, "state/password", "pw");
            put(&at, "state/read-all", "");
            put(&at, "state/read-packs", &(whole("e") + "\n"));
            let mut private = Command::new("chmod");
            private.args(["-R", "go="]).arg(&at).status().unwrap();
            put(&at, "rustic-bko", SCRIPT);
            executable(at.join("rustic-bko"));
            let mut paths = Paths::system();
            (paths.state, paths.work) = (at.join("state"), at.join("work"));
            Bench { drive, at, paths }
        }

        /// `said` and `calls` of `check` with OPTION, when its checks find
        /// FOUND and the calls FAILS fail.  IDs are cut to their last 4 digits.
        fn run(&mut self, option: &str, found: &[&str], fails: &str) -> [String; 2] {
            // autorewritten
            let at = self.at.clone();
            for n in 1..9 {
                put(&at, &format!("check{n}"), found.get(n - 1).unwrap_or(&""));
            }
            put(&at, "fails", fails);
            put(&at, "calls", "");
            let mut rep = Report::default();
            rep.log_to(fs::File::create(at.join("log")).unwrap(), at.clone());
            let ended = check(self, option == "--full", option == "--repair", &mut rep);
            let end = match ended {
                Ok(()) => "Ok".to_string(),
                Err(e) => format!("{:?} {}: {}", e.exit, e.code, e.text),
            };
            let log = fs::read_to_string(at.join("log")).unwrap();
            // Without the times, and what is said of every repository opened.
            let lines = log.lines().skip(2).map(|l| l.split_once(' ').unwrap().1);
            let said: Vec<&str> = lines.chain([end.as_str()]).collect();
            note(&at, "end").unwrap();
            let calls = fs::read_to_string(at.join("calls")).unwrap();
            [said.join("\n"), calls].map(|mut text| {
                for n in ["1", "2", "3", "4", "5", "a", "b", "d", "e", "f"] {
                    text = text.replace(&n.repeat(60), "");
                }
                text.replace(at.to_str().unwrap(), "AT")
            })
        }
    }

    // What a check finds.  DAMAGED: f, which is gone from the drive already,
    // and d, by its whole ID.  FOLDER: a, which can't be moved.  UNKNOWN: a
    // name no pack has, in a warning, which counts as much.
    const DAMAGED: &str = "[ERROR] error checking pack ffffffff : Hash mismatch
[ERROR] error checking pack dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd : Hash mismatch\n";
    const UNKNOWN: &str = "[WARN] error checking pack abababab : Hash mismatch\n";
    const FOLDER: &str = "[ERROR] error checking pack aaaaaaaa : Hash mismatch\n";
    const UNREAD: &str = "[ERROR] error reading pack eeeeeeee : x\n";
    const BLOB: &str = "[ERROR] file \"big\" blob a189d4ee is missing in index\n";
    const TREE: &str = "[ERROR] error checking trees : x\nTree ID `0a5a` not found in index\n";
    const OTHER: &str = "[ERROR] error checking trees : backend\nreading failed\n";

    /// The damage marked before anything else changes, the owed read settled
    /// before a pack goes, the mark still there when the drive is synced.
    #[test]
    fn a_repair_step_by_step() {
        // autorewritten
        // 4 is 2 again, as a tag change that was cut short leaves it.
        let snaps = "1 1 bko-read-owed, 2 2 partial:1, 4 2 bko-unchecked, 3 3 x, 5 5 bko-damaged";
        // The pack d named twice.
        let twice = format!("{DAMAGED}[ERROR] error checking pack dddddddd : x\n");
        let found = [&twice, "", BLOB, BLOB, TREE];
        let [said, calls] = Bench::new(LOCAL, snaps).run("--repair", &found, "no call");
        assert_eq!(
            said,
            "reading the whole repository
pack ffff isn't in the repository any more: the index only drops it
pack dddd moved out of the repository to AT/damaged-packs/dddd
no pack was written: nothing more to read
snapshot 2222 lost blobs or trees (no pack in the index has them): tagged bko-unchecked and bko-damaged (now 222a)
snapshot 4444 lost blobs or trees (no pack in the index has them): tagged bko-unchecked and bko-damaged (now 444a)
snapshot 33aa lost blobs or trees (no pack in the index has them): tagged bko-unchecked and bko-damaged (now 3aaa)
repaired: 2 pack(s) taken out of the index, 2 snapshot(s) tagged bko-damaged (each can't be restored \
whole while its blobs are missing; its other files can); the next backup uploads again the blobs of files \
still on the machine, and the first due prune after a checked backup forgets this machine's damaged \
snapshots still missing blobs (their other files go with them), keeping those whole again, and all of them while \
the repository has a pack that the index doesn't name
Ok"
        );
        assert_eq!(
            calls,
            "
[dddd eeee read-all read-packs] Check; fresh; snapshots --json; fresh; check --read-data 1111 2222 3333; \
list packs; list indexpacks;
[dddd eeee damaged read-all read-packs] snapshots --json; tag --remove=bko-read-owed 1111; snapshots --json;
[dddd eeee damaged] list packs;
[dddd eeee damaged read-all] snapshots --json; snapshots --json; tag --add=bko-read-owed 3333; snapshots --json;
[eeee damaged read-all] repair index; list packs; snapshots --json; tag --remove=bko-read-owed 333a; \
snapshots --json;
[eeee damaged] fresh; snapshots --json; check 111a; check 2222; \
snapshots --json; tag --add=bko-unchecked --add=bko-damaged 2222; snapshots --json; \
check 4444; snapshots --json; tag --add=bko-unchecked --add=bko-damaged 4444; snapshots --json; \
check 33aa; snapshots --json; tag --add=bko-unchecked --add=bko-damaged 33aa; snapshots --json; sync;
[eeee] end;"
        );
    }

    /// The packs and marks that each stop leaves, and how it ended.
    #[test]
    fn repairs_that_stop() {
        // autorewritten
        let stop = |target, found: &[&str], fails| {
            let [said, calls] = Bench::new(target, TWO).run("--repair", found, fails);
            let (left, _) = calls.lines().last().unwrap().split_once(']').unwrap();
            let (_, end) = said.rsplit_once("Failed ").unwrap();
            format!("{left}] {end}")
        };
        let more = |found| [DAMAGED, found].concat();
        let stops = [
            stop(LOCAL, &[], "every Check"),
            stop(LOCAL, &[OTHER], "no call"),
            stop(LOCAL, &[TREE, TREE], "every tag --add"),
            stop(LOCAL, &[&more(UNKNOWN)], "no call"),
            stop(LOCAL, &[&more(UNREAD)], "no call"),
            stop(LOCAL, &[&more(TREE)], "every tag --remove"),
            stop(REST, &[DAMAGED], "no call"),
            stop(LOCAL, &[&more(FOLDER)], "no call"),
            stop(LOCAL, &[DAMAGED, OTHER, OTHER], "no call"),
            stop(LOCAL, &[DAMAGED], "every sync"),
        ];
        assert_eq!(
            stops.join("\n"),
            "[dddd eeee read-all read-packs] start: no Check
[dddd eeee read-all read-packs] check_failed: the whole read failed otherwise, so nothing is repaired: \
error checking trees : backend; check found errors!
[dddd eeee read-all read-packs] tag_failed: rustic-bko tag exited 9: [ERROR] no
[dddd eeee damaged read-all read-packs] repair: pack abababab: no pack in the repository's list has that ID
[dddd eeee damaged read-all read-packs] check_failed: nothing is repaired and the repository stays marked \
damaged, since not every pack could be read: pack eeee, read once more: no right to it
[dddd eeee damaged read-all read-packs] read_failed: removing bko-read-owed: rustic-bko tag exited 9: [ERROR] no
[dddd eeee damaged] repair_not_built: pack(s) ffff, dddd failed their read, and a pack can't be taken out of a \
REST repository by this tool: that needs a rustic-bko change (a command that drops named packs from the index and \
the server); until then copy the repository to a local drive and repair it there
[eeee damaged] repair: AT/repo/data/aa/aaaa isn't a plain file
[eeee damaged] check_failed: a snapshot's check failed otherwise, so the repository stays marked damaged: \
snapshot 111a: error checking trees : backend / snapshot 22aa: error checking trees : backend
[eeee damaged] sync_failed: no sync; what the repair changed may not be on it: run `bko-backup check --repair` again"
        );
    }

    #[test]
    fn a_mark_that_cant_be_written_or_removed() {
        let mut b = Bench::new(LOCAL, TWO);
        fs::create_dir(b.at.join("state/damaged")).unwrap();
        let [said, _] = b.run("--repair", &[DAMAGED], "no call");
        assert!(said.contains("\nFailed state: the damage mark couldn't be written: "));
        let [said, _] = b.run("--repair", &[], "no call");
        assert!(said.contains("\nno pack failed its read\nFailed state: can't remove "));
    }

    #[test]
    fn a_repair_after_one_that_stopped() {
        // autorewritten
        // Before its `repair index`: the packs moved, and still in the index.
        let mut b = Bench::new(LOCAL, TWO);
        b.run("--repair", &[DAMAGED], "every repair index");
        let mark = fs::read_to_string(b.at.join("state/damaged")).unwrap();
        assert!(mark.contains("\"bko-backup check --repair\""), "{mark}");
        // The packs can't be listed for the mark, then they can.
        let [said, calls] = b.run("--repair", &[DAMAGED], "first list packs");
        assert!(said.contains("recorded as the check named them\npack ffff isn't in"));
        assert!(said.contains("\npack dddd isn't in the repository any more: "));
        assert!(calls.ends_with(" sync;\n[eeee] end;"), "{calls}");

        // After it: the snapshot without its tree is tagged, then left out of the
        // read that counts; its owed read is settled all the same.
        let mut b = Bench::new(LOCAL, TWO);
        put(&b.at, "state/damaged", "");
        let [said, calls] = b.run("--repair", &[TREE, TREE, "", BLOB, BLOB], "no call");
        let first = " it is tagged first, then the whole repository read\nsnapshot 1111 lost";
        assert!(said.contains(first), "{said}");
        assert!(said.contains("\nno pack failed its read\nsnapshot 2222 lost"));
        // Both count, tagged before that read and after it.
        assert!(said.contains(" the index, 2 snapshot(s) tagged"), "{said}");
        let read = " check --read-data 2222; snapshots --json; tag --remove=bko-read-owed 111a;";
        assert!(calls.contains(read), "{calls}");
        assert!(calls.ends_with(" sync;\n[dddd eeee] end;"), "{calls}");
    }

    /// A mark left by a repair that was stopped after its tags: no snapshot
    /// is left to tag, and each check of them all stops at the same tree.
    #[test]
    fn a_repair_with_every_snapshot_tagged() {
        let all = "1 1 bko-damaged, 2 2 bko-damaged";
        for target in [LOCAL, REST] {
            let mut b = Bench::new(target, all);
            put(&b.at, "state/damaged", "");
            let before = fs::read_to_string(b.at.join("snaps")).unwrap();
            let [said, calls] = b.run("--repair", &[TREE, TREE], "no call");
            let (steps, last) = said.split_once("\nrepaired: ").unwrap();
            assert_eq!(
                steps,
                "reading the whole repository
every backup is tagged bko-damaged, and trees of one are no longer in the index: every pack in the index is \
read by its name
no pack failed its read"
            );
            assert!(last.starts_with("0 pack(s) taken out of the index, 0 snapshot(s) tagged"));
            assert!(last.ends_with("\nOk"), "{last}");
            // (A server's drive is nobody's to sync before a read.)
            let calls = calls.replace(" fresh;", "");
            assert_eq!(
                calls,
                "
[dddd eeee damaged read-all read-packs] Check; snapshots --json; check --read-data; list packs; \
list indexpacks; snapshots --json; snapshots --json; \
list indexpacks; check --read-data --read-data-packs-from=AT/work/packs-by-name 2222;
[dddd eeee damaged] snapshots --json; sync;
[dddd eeee] end;"
            );
            assert_eq!(fs::read_to_string(b.at.join("snaps")).unwrap(), before);
        }
    }

    /// Index files lost: made anew before a snapshot is tagged for them.
    #[test]
    fn a_repair_that_mends_the_index_first() {
        let mut b = Bench::new(LOCAL, "1 1 x, 2 2 x");
        put(&b.at, "state/damaged", "");
        put(&b.at, "index", &("d".repeat(64) + "\n"));
        let before = fs::read_to_string(b.at.join("snaps")).unwrap();
        let [said, calls] = b.run("--repair", &[TREE], "no call");
        let (steps, last) = said.split_once("\nrepaired: ").unwrap();
        assert_eq!(
            steps,
            "reading the whole repository
a snapshot's blobs or trees aren't in the index, and nor are 1 pack(s) in the repository: `repair index` first, \
then the whole repository read again
no pack failed its read"
        );
        assert!(last.starts_with("0 pack(s) taken out of the index, 0 snapshot(s) tagged"));
        assert_eq!(
            calls,
            "
[dddd eeee damaged read-all read-packs] Check; fresh; snapshots --json; fresh; check --read-data 1111 2222; \
list packs; list indexpacks; list index; repair index; list packs; list indexpacks; fresh; \
check --read-data 1111 2222;
[dddd eeee damaged] fresh; snapshots --json; check 1111; check 2222; sync;
[dddd eeee] end;"
        );
        assert_eq!(fs::read_to_string(b.at.join("snaps")).unwrap(), before);
    }

    /// Index files lost that named data packs alone (d): made anew as well.
    #[test]
    fn a_repair_that_mends_the_index_of_data_packs() {
        let mut b = Bench::new(LOCAL, "1 1 x, 2 2 x");
        // A check finds a blob missing for as long as the index lacks the pack d.
        let lacking = format!(
            "check*)\n    grep -q dddd index || {{ echo '{}'; echo '[ERROR] check found errors!'; exit 1; }} >&2\n",
            BLOB.trim_end()
        );
        let script = SCRIPT.replacen("check*)\n", &lacking, 1);
        assert_ne!(script, SCRIPT);
        put(&b.at, "rustic-bko", &script);
        executable(b.at.join("rustic-bko"));
        let index = ["a", "e", "f"].map(|d| d.repeat(64)).join("\n");
        put(&b.at, "index", &(index + "\n"));
        let before = fs::read_to_string(b.at.join("snaps")).unwrap();
        let [said, calls] = b.run("--repair", &[], "no call");
        assert!(said.contains("\nrepaired: 0 pack(s) taken out"), "{said}");
        assert!(said.contains(" index, 0 snapshot(s) tagged"), "{said}");
        assert!(said.ends_with("\nOk"), "{said}");
        let steps =
            " repair index; list packs; list indexpacks; fresh; check --read-data 1111 2222;";
        assert!(calls.contains(steps), "{calls}");
        assert_eq!(fs::read_to_string(b.at.join("snaps")).unwrap(), before);
    }

    /// The pack b, which `repair index` can't take in, put in the repository.
    fn put_unreadable(b: &Bench) {
        put(&b.at, &format!("repo/data/bb/{}", "b".repeat(64)), "");
    }

    /// A pack that `repair index` can't take in, b: what is missing may be in
    /// it, so all stays as it is, but for the index.
    #[test]
    fn a_repair_with_a_pack_in_no_index() {
        let all_tagged = "1 1 bko-damaged, 2 2 bko-damaged";
        for (snaps, found) in [(all_tagged, TREE), ("1 1 x", TREE), ("1 1 x", BLOB)] {
            let mut b = Bench::new(LOCAL, snaps);
            put(&b.at, "state/damaged", "as it was");
            put_unreadable(&b);
            let before = fs::read_to_string(b.at.join("snaps")).unwrap();
            let [said, calls] = b.run("--repair", &[found; 3], "no call");
            assert_eq!(
                said,
                "reading the whole repository
a snapshot's blobs or trees aren't in the index, and nor are 1 pack(s) in the repository: `repair index` first, \
then the whole repository read again
Failed packs_not_indexed: 1 pack(s) in the repository aren't in the index even after `repair index` \
(bbbb), so the missing blobs or trees may be in them: the repair stops here, no snapshot was tagged and no pack was \
taken out; `repair index` says why it can't read them: run it with the rustic-bko that bko-backup uses \
(AT/rustic-bko), this repository and its password; if they can't be mended, move these pack files out of the \
repository's data folder (keep them) and run `bko-backup check --repair` again"
            );
            assert!(!calls.contains(" tag "), "{calls}");
            assert!(calls.contains("\n[bbbb dddd eeee damaged read-all read-packs] Check;"));
            assert_eq!(calls.lines().count(), 2, "{calls}");
            let mark = fs::read_to_string(b.at.join("state/damaged")).unwrap();
            assert_eq!(mark, "as it was");
            assert_eq!(fs::read_to_string(b.at.join("snaps")).unwrap(), before);

            // Its file moved out, as that says: the repair ends.
            fs::remove_dir_all(b.at.join("repo/data/bb")).unwrap();
            let [said, _] = b.run("--repair", &[found; 4], "no call");
            assert!(said.ends_with("\nOk"), "{said}");
        }
    }

    /// The same pack b beside a pack that is damaged (d): the repair ends, also
    /// when one was stopped once d was out of the index.
    #[test]
    fn a_damaged_pack_beside_one_in_no_index() {
        // Stopped at its first check without `--read-data`, or not.
        for stopped in [false, true] {
            let mut b = Bench::new(LOCAL, "1 1 x, 2 2 x");
            put_unreadable(&b);
            if stopped {
                let [said, _] = b.run("--repair", &[DAMAGED], "every check 1");
                assert!(said.contains("\nFailed check_failed: "), "{said}");
                assert!(b.at.join("state/damaged").exists());
            }
            // The check that read the packs, again after `repair index` when
            // the first repair was stopped; then each snapshot's.
            let found = [if stopped { BLOB } else { DAMAGED }, BLOB, BLOB, BLOB];
            let [said, calls] = b.run("--repair", &found, "no call");
            let on = "(bbbb); the repair goes on, as a damaged pack is gone";
            assert_eq!(said.contains(on), stopped, "{said}");
            assert!(said.contains(" 2 snapshot(s) tagged bko-damaged"), "{said}");
            assert!(said.ends_with("\nOk"), "{said}");
            assert!(calls.ends_with(" sync;\n[bbbb eeee] end;"), "{calls}");
        }
        // Stopped after its tags: only the read by name is left.
        let mut b = Bench::new(LOCAL, "1 1 bko-damaged, 2 2 bko-damaged");
        put_unreadable(&b);
        let (repo, gone) = ("c".repeat(64), "0123abcd");
        let mark = format!(r#"{{"repository_id":"{repo}","packs":["{gone}"],"found":"x"}}"#);
        put(&b.at, "state/damaged", &mark);
        fs::set_permissions(b.at.join("state/damaged"), Permissions::from_mode(0o600)).unwrap();
        let [said, calls] = b.run("--repair", &[TREE; 3], "no call");
        assert!(said.contains(" read by its name\n"), "{said}");
        assert!(calls.ends_with(" sync;\n[bbbb dddd eeee] end;"), "{calls}");
        // A mark that names only packs still there says nothing of the kind.
        let there = mark.replace(gone, "dddddddd");
        put(&b.at, "state/damaged", &there);
        fs::set_permissions(b.at.join("state/damaged"), Permissions::from_mode(0o600)).unwrap();
        let [said, _] = b.run("--repair", &[TREE; 3], "no call");
        assert!(said.contains("\nFailed packs_not_indexed: "), "{said}");
    }

    /// Every backup tagged, and packs the index doesn't name: taken in, and
    /// one that can't be is no bar, as no snapshot is left to tag.
    #[test]
    fn a_repair_for_the_snapshots_tagged_before() {
        let all = "1 1 bko-damaged, 2 2 bko-damaged";
        for (snaps, found) in [
            (all, &[BLOB, BLOB][..]),
            (all, &[]),
            ("1 1 bko-damaged, 2 2 x", &[]),
        ] {
            let mut b = Bench::new(LOCAL, snaps);
            put_unreadable(&b);
            put(&b.at, "index", &("e".repeat(64) + "\n"));
            let [said, calls] = b.run("--repair", found, "no call");
            assert!(said.ends_with("\nOk"), "{said}");
            assert!(said.contains(" index, 0 snapshot(s) tagged"), "{said}");
            // Read again, as the pack d was in no index at the first read.
            assert_eq!(calls.matches(" check --read-data").count(), 2);
            assert_eq!(calls.matches(" repair index;").count(), 1, "{calls}");
            let index = fs::read_to_string(b.at.join("index")).unwrap();
            assert!(index.contains("dddd"), "{index}");
        }

        // None taken in: one read is enough.
        let mut b = Bench::new(LOCAL, "1 1 bko-damaged, 2 2 x");
        put_unreadable(&b);
        let [said, calls] = b.run("--repair", &[], "no call");
        assert!(said.ends_with("\nOk"), "{said}");
        assert_eq!(calls.matches(" check --read-data").count(), 1, "{calls}");

        // The one taken in is damaged: the second read finds it, and it goes.
        let mut b = Bench::new(LOCAL, "1 1 bko-damaged, 2 2 x");
        put(&b.at, "index", &("e".repeat(64) + "\n"));
        let bad = "[ERROR] error checking pack dddddddd : Hash mismatch\n";
        let [said, calls] = b.run("--repair", &["", bad], "no call");
        assert!(said.contains("\npack dddd moved out of"), "{said}");
        assert!(said.contains("\nrepaired: 1 pack(s) taken out"), "{said}");
        assert!(calls.ends_with(" sync;\n[eeee] end;"), "{calls}");
    }

    /// A copy of a tagged backup without its tag, as a tag change that was cut
    /// short leaves one: its check passes, and no backup is left to name.
    #[test]
    fn a_repair_with_an_untagged_copy() {
        let mut b = Bench::new(LOCAL, "1 1 bko-unchecked, 2 1 bko-damaged, 3 3 bko-damaged");
        put(&b.at, "state/damaged", "");
        let [said, calls] = b.run("--repair", &[TREE, "", TREE], "no call");
        let steps = " it is tagged first, then the whole repository read\nevery backup is tagged";
        assert!(said.contains(steps), "{said}");
        assert!(calls.contains("/packs-by-name 3333;"), "{calls}");
        assert!(calls.ends_with(" sync;\n[dddd eeee] end;"), "{calls}");
    }

    /// The only snapshot's tree gone, by a repair stopped before its tags: it
    /// is tagged, and the same repair finishes.
    #[test]
    fn a_repair_of_the_only_snapshot() {
        let mut b = Bench::new(LOCAL, "1 1 x");
        put(&b.at, "state/damaged", "");
        let [said, calls] = b.run("--repair", &[TREE, TREE, TREE], "no call");
        let (steps, last) = said.split_once("\nrepaired: ").unwrap();
        assert_eq!(
            steps,
            "reading the whole repository
a snapshot's trees are no longer in the index (a repair stopped after `repair index`): it is tagged first, then \
the whole repository read
snapshot 1111 lost blobs or trees (no pack in the index has them): tagged bko-unchecked and bko-damaged (now 111a)
every backup is tagged bko-damaged, and trees of one are no longer in the index: every pack in the index is \
read by its name
no pack failed its read"
        );
        assert!(last.starts_with("0 pack(s) taken out of the index, 1 snapshot(s) tagged"));
        assert!(calls.contains("/packs-by-name 111a;"), "{calls}");
        assert!(calls.ends_with(" sync;\n[dddd eeee] end;"), "{calls}");

        // Two copies of it, as a tag change that was cut short leaves them, are
        // one backup.
        let mut b = Bench::new(LOCAL, "1 1 x, 2 1 x");
        let [said, _] = b.run("--repair", &[TREE; 4], "no call");
        assert!(said.contains("(now 111a)\n") && said.contains("(now 222a)\n"));
        assert!(said.contains(" the index, 1 snapshot(s) tagged"), "{said}");
    }

    /// What the read by name finds, and the packs and marks it leaves.
    #[test]
    fn a_read_by_name_that_finds_more() {
        let ends = |target, found: &str| {
            let mut b = Bench::new(target, "1 1 bko-damaged, 2 2 bko-damaged");
            put(&b.at, "state/damaged", "");
            let found = [TREE, &[TREE, found].concat()];
            let [said, calls] = b.run("--repair", &found, "no call");
            let (left, _) = calls.lines().last().unwrap().split_once(']').unwrap();
            let (_, said) = said.split_once(" read by its name\n").unwrap();
            let end = said.split(" snapshot(s) tagged").next().unwrap();
            format!("{left}] {end}")
        };
        let more = [DAMAGED, UNREAD].concat();
        let ends = [
            ends(LOCAL, BLOB),
            ends(LOCAL, DAMAGED),
            ends(REST, DAMAGED),
            ends(LOCAL, UNREAD),
            ends(REST, UNREAD),
            ends(LOCAL, &more),
            ends(LOCAL, OTHER),
            ends(LOCAL, "[ERROR] other\n"),
        ];
        assert_eq!(
            ends.join("\n"),
            "[dddd eeee] no pack failed its read
repaired: 0 pack(s) taken out of the index, 0
[eeee] pack ffff isn't in the repository any more: the index only drops it
pack dddd moved out of the repository to AT/damaged-packs/dddd
no pack was written: nothing more to read
repaired: 2 pack(s) taken out of the index, 0
[dddd eeee damaged] Failed repair_not_built: pack(s) ffff, dddd failed their read, and a pack can't be taken out of a \
REST repository by this tool: that needs a rustic-bko change (a command that drops named packs from the index and \
the server); until then copy the repository to a local drive and repair it there
[dddd eeee damaged read-all read-packs] Failed check_failed: the whole read failed otherwise, so nothing is repaired: \
error checking trees : x; check found errors!; pack eeee, read once more: no right to it
[dddd eeee damaged read-all read-packs] Failed check_failed: the whole read failed otherwise, so nothing is repaired: \
error checking trees : x; error reading pack eeeeeeee : x; check found errors!
[dddd eeee damaged read-all read-packs] Failed check_failed: nothing is repaired and the repository stays marked \
damaged, since not every pack could be read: pack eeee, read once more: no right to it
[dddd eeee damaged read-all read-packs] Failed check_failed: the whole read failed otherwise, so nothing is repaired: \
error checking trees : x; error checking trees : backend; check found errors!
[dddd eeee damaged read-all read-packs] Failed check_failed: the whole read failed otherwise, so nothing is repaired: \
error checking trees : x; other; check found errors!"
        );
    }

    #[test]
    fn checks_without_repair() {
        // autorewritten
        // Its calls once the repository is open, and all that it says.
        let check = |option, snaps, found: &[&str], fails| {
            let [said, calls] = Bench::new(LOCAL, snaps).run(option, found, fails);
            let (_, calls) = calls.split_once(" snapshots --json; ").unwrap();
            format!("{calls} {}\n", said.replace('\n', " / "))
        };
        // 2 is 1 again, and 4 is 3, as tag changes that were cut short leave them.
        let four = "1 1 partial:1, 2 1 bko-unchecked, 3 3 x, 4 3 bko-damaged";
        let checks = [
            check("", four, &[], "no call"),
            check("--full", four, &[], "no call"),
            check("--full", "2 2 bko-damaged", &[], "no call"),
            check("--full", "", &[], "no call"),
            check("", TWO, &[], "every check"),
            check("", TWO, &[BLOB], "no call"),
            check("", TWO, &[&[DAMAGED, UNKNOWN].concat()], "no call"),
        ];
        assert_eq!(
            checks.concat(),
            "fresh; check --read-data 4444; end; reading all the data of 1 snapshot(s) / every pack read back / Ok
fresh; check --read-data 1111 3333; end; reading all the data of 2 snapshot(s) / every pack read back / Ok
end; Failed nothing_to_read: every snapshot is tagged bko-damaged: run a backup (it uploads the missing blobs again)
end; the repository has no snapshot: nothing to read / Ok
fresh; check --read-data 2222; end; reading all the data of 1 snapshot(s) / Failed check_failed: \
rustic-bko check exited 9: [ERROR] no
fresh; check --read-data 2222; end; reading all the data of 1 snapshot(s) / Failed check_failed: the check failed: \
file \"big\" blob a189d4ee is missing in index; check found errors!
fresh; check --read-data 2222; list packs; list indexpacks;
[dddd eeee damaged read-all read-packs] end; reading all the data of 1 snapshot(s) / \
the damaged packs can't all be found by their whole IDs (pack abababab: no pack in the repository's list has \
that ID): recorded as named / Damaged damaged: repository damaged: bko-backup check found pack(s) ffffffff, \
dddd, abababab failing their read; later runs refuse until `bko-backup check --repair`
"
        );
    }

    #[test]
    fn packs_named_in_a_text() {
        let packs = ["a", "b", "c", "d", "e"].map(String::from);
        assert_eq!(some_of(&packs[..1]), "a");
        assert_eq!(some_of(&packs[..3]), "a, b, c");
        assert_eq!(some_of(&packs), "a, b, c and 2 more");
    }

    #[test]
    fn what_one_check_says() {
        // autorewritten
        let checked = |passed, found: &str| {
            let lines: Vec<String> = found.lines().map(String::from).collect();
            let findings = findings(&lines);
            Checked { passed, findings }
        };
        assert_eq!(lost(&checked(true, "")), Lost::Nothing);
        assert_eq!(lost(&checked(true, BLOB)), Lost::Data);
        assert_eq!(lost(&checked(false, TREE)), Lost::Data);
        assert_eq!(lost(&checked(false, "")), Lost::Other(vec![]));
        // The first five errors, without rustic-bko's last word.
        let found = "\ncheck found errors!\n1\n2\n3\n4\n5\n6".replace('\n', "\n[ERROR] ");
        let first = ["1", "2", "3", "4", "5"].map(String::from);
        assert_eq!(lost(&checked(false, &found)), Lost::Other(first.into()));

        for by_name in [false, true] {
            let only = |found: &str| only_missing(&checked(false, found), by_name);
            assert!(only("") && only(BLOB) && only("[ERROR] check found errors!"));
            // A missing tree, only when the packs were read all the same.
            assert_eq!(only(TREE), by_name);
            assert_eq!(only(&[BLOB, TREE].concat()), by_name);
            for other in [
                "[ERROR] other errors",
                "[ERROR] a tree in index",
                UNKNOWN,
                UNREAD,
                OTHER,
            ] {
                assert!(!only(&[BLOB, TREE, other].concat()), "{other}");
                assert!(!only(&[BLOB, other].concat()), "{other}");
            }
        }
        // Too many missing blobs to list them all are no bar, and trees that
        // couldn't be walked are one, listed or not.
        let mut many = checked(false, &[BLOB, TREE].concat());
        many.findings.left_out = 1;
        assert!(only_missing(&many, true));
        let mut unlisted = checked(false, BLOB);
        unlisted.findings.unread_trees = 1;
        assert!(!only_missing(&unlisted, true));
    }
}
