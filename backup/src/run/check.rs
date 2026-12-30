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
//! question 19, changed 2026-12-22), and keeps those whole again.  Never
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
fn only_missing_blobs(c: &Checked) -> bool {
    let damage = c.findings.packs.iter().any(|p| p.kind.is_damage());
    // The second is rustic-bko's last word after any error.
    let expected =
        |e: &String| e.contains("is missing in index") || e.contains("check found errors");
    !damage && c.findings.errors.iter().all(expected)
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
    let (snaps, c) = read_whole(o, rep)?;
    let damaged = mark_found(o, dir, &c, rep)?;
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
    let tagged = tag_lost(r, rep)?;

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
        "repaired: {} pack(s) taken out of the index, {tagged} snapshot(s) tagged bko-damaged (each can't be restored whole while its blobs are missing; its other files can); the next backup uploads again the blobs of files still on the machine, and the first due prune after a checked backup forgets this machine's damaged snapshots still missing blobs (their other files go with them), keeping those whole again",
        damaged.len()
    ));
    Ok(())
}

/// Step 1's read: what it found, and the snapshots as they were when it
/// began.
///
/// A snapshot whose tree is gone from the index (a repair was stopped after
/// its `repair index`) ends rustic-bko's check before it reads any data.
/// Such a check stands for nothing: step 4 comes first then, and the read
/// is made again without that snapshot (unless every snapshot is tagged now:
/// then all are read).  Not when it names damaged packs all the same
/// (`Rustic::check` then read the packs by name): those go first.
fn read_whole(o: &Opened, rep: &mut Report) -> Result<(Vec<Snapshot>, Checked), Stop> {
    // autorewritten
    let read =
        |snaps: &[Snapshot]| owed::whole_read(&o.r, snaps).map_err(|e| failed("check_failed", e));
    rep.say("reading the whole repository");
    let c = read(&o.snaps)?;
    if c.findings.missing_trees == 0 || !c.findings.damaged().is_empty() {
        return Ok((o.snaps.clone(), c));
    }
    rep.say(
        "a snapshot's trees are no longer in the index (a repair stopped after `repair index`): it is tagged first, then the whole repository read",
    );
    tag_lost(&o.r, rep)?;
    let snaps = o.r.snapshots().map_err(|e| failed("snapshots", e))?;
    let c = read(&snaps)?;
    Ok((snaps, c))
}

/// The packs that failed the whole read C, by their whole IDs, once the
/// repository is marked damaged with them; none when no pack did.
///
/// # Errors
///
/// The read failed for another reason than damage or `only_missing_blobs`;
/// the mark couldn't be written; or a pack's whole ID can't be told (the
/// mark then names the packs as the check did).
fn mark_found(o: &Opened, dir: &Path, c: &Checked, rep: &mut Report) -> Result<Vec<String>, Stop> {
    // autorewritten
    let named = match decide::verdict(c) {
        Verdict::Damaged(packs) => packs,
        Verdict::Passed => return Ok(Vec::new()),
        Verdict::NotIndexed(_) | Verdict::Failed(_) if only_missing_blobs(c) => {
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

/// Step 4 of the repair: each snapshot not tagged `bko-damaged` checked
/// without `--read-data`, and tagged `bko-unchecked` and `bko-damaged` when
/// its blobs or trees are missing.  How many were tagged, a backup counted
/// once (a tag change that was cut short can leave two copies of it).
///
/// # Errors
///
/// A check or a tag change that failed, at once; a snapshot whose check
/// failed otherwise, once every snapshot was checked.  The repair ends there,
/// so a damage mark stays.
fn tag_lost(r: &Rustic, rep: &mut Report) -> Result<usize, Stop> {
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
                    "snapshot {} lost blobs or trees with the damaged pack(s): tagged bko-unchecked and bko-damaged (now {})",
                    s.id, now.id
                ));
                tagged.insert((s.first_id(), &s.tree));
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
    Ok(tagged.len())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::Checked;
    use crate::rustic::parse::findings;

    fn checked(passed: bool, text: &str) -> Checked {
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        Checked {
            passed,
            findings: findings(&lines),
        }
    }

    /// Step 4: a snapshot that lost blobs, or its root tree, is damaged;
    /// any other failure keeps the mark.
    #[test]
    fn what_a_snapshot_lost() {
        assert_eq!(lost(&checked(true, "")), Lost::Nothing);
        assert_eq!(
            lost(&checked(
                false,
                "[ERROR] file \"big\" blob a189d4ee is missing in index\n[ERROR] check found errors!"
            )),
            Lost::Data
        );
        assert_eq!(
            lost(&checked(
                false,
                "[ERROR] error checking trees : `rustic_core` experienced an error related to `internal operations`.\n\nMessage:\nTree ID `0a5a616e` not found in index\n"
            )),
            Lost::Data
        );
        assert_eq!(
            lost(&checked(
                false,
                "[ERROR] error checking trees : `rustic_core` experienced an error related to `backend`.\nMessage:\nreading failed\n[ERROR] check found errors!"
            )),
            Lost::Other(vec![
                "error checking trees : `rustic_core` experienced an error related to `backend`."
                    .into()
            ])
        );
    }
}
