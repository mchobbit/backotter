//! `bko-backup check [--full] [--repair]` (docs/design/bko-backup.md,
//! "CLI", Run step 13, open question 19).
//!
//! - `check`: `check --read-data` of the newest snapshot; `--full`: of every
//!   snapshot not tagged `bko-damaged`.  Never untags anything.  A pack
//!   that fails its read marks the repository damaged (exit 6).
//! - `check --repair`: the way out of a damaged pack.  The whole repository
//!   read; damage it finds marked at once (so a repair that fails or is
//!   stopped after this leaves the mark); that read stands for any read
//!   owed (`bko-read-owed` removed, then `read-all` and `read-packs`); the
//!   packs that failed it taken out of the index, inside Run step 14's
//!   items 1-6 (`list packs` before and after, `read-all` and the tag on C
//!   meanwhile); then a check without `--read-data` of each snapshot, and
//!   those whose blobs or trees are now missing tagged `bko-unchecked` and
//!   `bko-damaged`; the damage mark removed only when every other check
//!   passed and the drive was synced.  The next backup uploads again the
//!   missing blobs of files
//!   still on the machine; the first due prune after a checked backup
//!   forgets this tool's damaged snapshots of its group still missing
//!   blobs or trees (open question 19, changed 2026-12-22), and keeps
//!   those whole again.  Never `repair snapshots`.
//!
//! Taking a pack out: on a local repository the pack's file is moved out
//! of `repo/` into the machine's folder (`damaged-packs/ID`, kept, never
//! deleted; `Machine::take_out_pack`), then `rustic-bko repair index`
//! (BB2's round trip: the index then drops it).  A pack the check names
//! is found by its whole ID in the backend's list or the index's, so one
//! already gone (lost from the drive, or moved by a repair that was
//! stopped before `repair index`) only leaves the index.  A REST server's files can't be moved by this tool, and
//! no rustic-bko command drops a named pack from a repository: refused,
//! saying the fork change it needs.

use super::decide::{self, DAMAGED_TAG, READ_OWED, Verdict};
use super::owed;
use super::report::Report;
use super::{Host, Opening, Start, open_repository};
use crate::exit::{Exit, Stop};
use crate::rustic::{ReadData, TagChange, UNCHECKED};
use crate::state;
use crate::store::{Machine, TakenOut};
use std::path::Path;

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// The folder in the machine's folder that takes the packs `--repair`
/// moves out of `repo/`.
pub const DAMAGED_PACKS: &str = crate::store::DAMAGED_PACKS;

/// `bko-backup check`: Ok when the read passed (or `--repair` repaired).
///
/// # Errors
///
/// Why not: damage found (6), a read that failed (1), refused (3), the
/// target absent (4).
pub fn check(h: &mut dyn Host, full: bool, repair: bool, rep: &mut Report) -> Result<(), Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let paths = h.paths().clone();
    let st = state::load(&paths.state)?;
    let programs = h.open_bundle(&mut |l| rep.say(l))?;
    let mut machine = None;
    let opening = Opening::Check;
    let o = open_repository(h, &st, &programs, opening, &mut machine, None, &mut |l| {
        rep.say(l);
    })?;
    if repair {
        return self::repair(h, &o, machine.as_ref(), &st.dir, rep);
    }
    let ids = if full {
        let ids = owed::whole_read_ids(&o.snaps);
        if ids.is_empty() && !o.snaps.is_empty() {
            return Err(failed(
                "nothing_to_read",
                "every snapshot is tagged bko-damaged: run a backup (it uploads the missing blobs again)",
            ));
        }
        ids
    } else {
        o.snaps
            .last()
            .map(|s| vec![s.id.clone()])
            .unwrap_or_default()
    };
    if ids.is_empty() {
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
        Verdict::Damaged(p) => Err(owed::mark_damaged(
            &o.r,
            &st.dir,
            &o.repository_id,
            &p,
            "bko-backup check",
            &mut |l| rep.say(l),
        )),
        Verdict::NotIndexed(p) | Verdict::Failed(p) => Err(failed(
            "check_failed",
            format!("the check failed: {}", p.join("; ")),
        )),
    }
}

/// Whether every error of a check is a blob the index lacks (a snapshot
/// whose pack an earlier, stopped repair already took out): those are
/// step 5's to tag, not a reason to stop.
fn only_missing_blobs(c: &crate::rustic::Checked) -> bool {
    c.findings.packs.iter().all(|p| !p.kind.is_damage())
        && c.findings
            .errors
            .iter()
            .all(|e| e.contains("is missing in index") || e.contains("check found errors"))
}

#[allow(clippy::too_many_lines, reason = "the repair, step by step")]
fn repair(
    sys: &dyn Host,
    o: &super::Opened,
    machine: Option<&Machine>,
    dir: &Path,
    rep: &mut Report,
) -> Result<(), Stop> {
    let r = &o.r;
    // 1. The whole read.
    rep.say("reading the whole repository");
    let mut snaps = o.snaps.clone();
    let mut c = owed::whole_read(r, &snaps).map_err(|e| failed("check_failed", e))?;
    if c.findings.missing_trees > 0 && c.findings.damaged().is_empty() {
        // A snapshot's tree is gone from the index (a repair stopped after
        // its `repair index`): rustic-bko's check stops at it and reads no
        // data, so that read stands for nothing.  Step 4 first, then the
        // read again without it.
        rep.say(
            "a snapshot's trees are no longer in the index (a repair stopped after `repair index`): it is tagged first, then the whole repository read",
        );
        tag_lost(r, rep)?;
        snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
        c = owed::whole_read(r, &snaps).map_err(|e| failed("check_failed", e))?;
    }
    let short = match decide::verdict(&c) {
        Verdict::Passed => Vec::new(),
        Verdict::Damaged(p) => p,
        Verdict::Failed(_) | Verdict::NotIndexed(_) if only_missing_blobs(&c) => Vec::new(),
        Verdict::NotIndexed(p) | Verdict::Failed(p) => {
            return Err(failed(
                "check_failed",
                format!(
                    "the whole read failed otherwise, so nothing is repaired: {}",
                    p.join("; ")
                ),
            ));
        }
    };
    // The damage it found recorded first: whatever fails after this, the
    // mark stays and later runs refuse until a repair finishes.  The
    // packs' whole IDs from the backend's list and the index's (a pack
    // lost from the backend, or moved out by a repair that was stopped,
    // is only in the index).
    let damaged = if short.is_empty() {
        Vec::new()
    } else {
        let (packs, written) = owed::record_damage(
            r,
            dir,
            &o.repository_id,
            &short,
            "bko-backup check --repair",
            &mut |l| rep.say(l),
        );
        written
            .map_err(|e| failed("state", format!("the damage mark couldn't be written: {e}")))?;
        if packs.iter().all(|p| crate::rustic::parse::is_id(p)) {
            packs
        } else {
            // Recorded as named: the lists failed, or a name matched no
            // pack or more than one; said again, with why.
            let known = r.known_packs().map_err(|e| failed("list_packs", e))?;
            decide::whole_packs(&packs, &known).map_err(|e| failed("repair", e))?
        }
    };
    // A pack beside them that couldn't be read, and isn't known to be
    // damaged: left in, it would go with the mark.
    let unread: Vec<&str> = c.findings.unreadable().map(|p| p.line.as_str()).collect();
    if !unread.is_empty() {
        return Err(failed(
            "check_failed",
            format!(
                "nothing is repaired and the repository stays marked damaged, since not every pack could be read: {}",
                unread.join("; ")
            ),
        ));
    }
    // 2. It stands for any read owed.
    let tagged: Vec<String> = snaps
        .iter()
        .filter(|s| s.has_tag(READ_OWED))
        .map(|s| s.id.clone())
        .collect();
    owed::settled(r, dir, &tagged)?;
    // 3. The damaged packs out of the index, inside step 14's 1-6.
    if damaged.is_empty() {
        rep.say("no pack failed its read");
    } else {
        let Some(m) = machine else {
            return Err(failed(
                "repair_not_built",
                format!(
                    "pack(s) {} failed their read, and a pack can't be taken out of a REST repository by this tool: that needs a rustic-bko change (a command that drops named packs from the index and the server); until then copy the repository to a local drive and repair it there",
                    damaged.join(", ")
                ),
            ));
        };
        let host = snaps.last().map(|s| s.hostname.clone()).unwrap_or_default();
        let mut action = || -> Result<(), Stop> {
            take_out(m, &damaged, &mut |l| rep.say(l))?;
            r.repair_index().map_err(|e| failed("repair_index", e))
        };
        let mut lines = Vec::new();
        owed::around_pack_writes(
            r,
            dir,
            &o.repository_id,
            &host,
            &mut owed::Tracked::default(),
            &mut action,
            &mut |_| Ok(()),
            &mut |l| lines.push(l.to_string()),
        )?;
        for l in lines {
            rep.say(&l);
        }
    }
    // 4. The snapshots whose blobs or trees went with them; any other
    // failed check keeps the mark.
    let tagged_damaged = tag_lost(r, rep)?;
    // On the drive before the mark goes: later backups would reuse a bad
    // pack it still had.
    if let Some(e) = sys.sync_target() {
        return Err(failed(
            "sync_failed",
            format!(
                "{e}; what the repair changed may not be on it: run `bko-backup check --repair` again"
            ),
        ));
    }
    owed::clear_damage(dir).map_err(|e| failed("state", e))?;
    rep.say(&format!(
        "repaired: {} pack(s) taken out of the index, {tagged_damaged} snapshot(s) tagged bko-damaged (each can't be restored whole while its blobs are missing; its other files can); the next backup uploads again the blobs of files still on the machine, and the first due prune after a checked backup forgets this machine's damaged snapshots still missing blobs (their other files go with them), keeping those whole again",
        damaged.len()
    ));
    Ok(())
}

/// Step 4 of the repair: a check without `--read-data` of each snapshot
/// not tagged `bko-damaged`; those whose blobs or trees are now missing
/// tagged `bko-unchecked` and `bko-damaged`.  How many were, a backup
/// counted once (a cut tag change can leave two copies of it).
///
/// # Errors
///
/// A check or tag that failed, or a snapshot whose check failed otherwise
/// (the mark then stays).
fn tag_lost(r: &crate::rustic::Rustic, rep: &mut Report) -> Result<usize, Stop> {
    // The index `repair index` just wrote, from the drive.
    r.fresh().map_err(|e| failed("check_failed", e))?;
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    let mut tagged_damaged = std::collections::BTreeSet::new();
    let mut other = Vec::new();
    for s in snaps.iter().filter(|s| !s.has_tag(DAMAGED_TAG)) {
        let c = r
            .check(std::slice::from_ref(&s.id), ReadData::None)
            .map_err(|e| failed("check_failed", e))?;
        match lost(&c) {
            Lost::Nothing => {}
            Lost::Data => {
                let t = r
                    .tag(
                        &s.id,
                        &TagChange::Add(vec![UNCHECKED.into(), DAMAGED_TAG.into()]),
                    )
                    .map_err(|e| failed("tag_failed", e))?;
                rep.say(&format!(
                    "snapshot {} lost blobs or trees with the damaged pack(s): tagged bko-unchecked and bko-damaged (now {})",
                    s.id, t.id
                ));
                tagged_damaged.insert((s.first_id(), &s.tree));
            }
            Lost::Other(lines) => other.push(format!("snapshot {}: {}", s.id, lines.join("; "))),
        }
    }
    if other.is_empty() {
        Ok(tagged_damaged.len())
    } else {
        Err(failed(
            "check_failed",
            format!(
                "a snapshot's check failed otherwise, so the repository stays marked damaged: {}",
                other.join(" / ")
            ),
        ))
    }
}

/// What a check without `--read-data` of one snapshot says it lost.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    Nothing,
    /// Blobs or trees the index no longer has: tagged `bko-damaged`.
    Data,
    /// It failed otherwise (its first lines): not damage this repair can
    /// tell, so the mark stays.
    Other(Vec<String>),
}

pub(crate) fn lost(c: &crate::rustic::Checked) -> Lost {
    if c.findings.missing_blobs > 0 || c.findings.missing_trees > 0 {
        Lost::Data
    } else if c.passed {
        Lost::Nothing
    } else {
        Lost::Other(
            c.findings
                .errors
                .iter()
                .filter(|e| !e.contains("check found errors"))
                .take(5)
                .cloned()
                .collect(),
        )
    }
}

/// Each pack of IDS taken out of the machine M's repository
/// (`Machine::take_out_pack`: into `damaged-packs/`, kept), each said; one
/// that is gone already (lost, or moved by a repair that was stopped) is
/// said and left to `repair index`.
///
/// # Errors
///
/// A pack's file couldn't be moved.
pub fn take_out(m: &Machine, ids: &[String], say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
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
