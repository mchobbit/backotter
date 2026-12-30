//! `bko-backup prune [--dry-run]` (docs/design/bko-backup.md, "CLI"): the
//! way out of a full backup drive.  A run drops old backups only after one
//! that passed (step 14), and on a full drive none does.
//!
//! - What goes is what step 14's own forget drops (`forget::select`,
//!   config.json's keep policy), with no run's own snapshot: never the
//!   newest checked one, the newest complete one or a `bko-damaged` one.
//!   A copy left over by a cut tag change goes whatever its tags, and
//!   counts as none: its backup stays (`decide::leftovers`).
//! - Nothing goes while a run is at work (its lock), from a repository
//!   marked damaged, or from one that another machine backs up to.  A read
//!   owed is done first, as step 11 does it: what a prune deletes may be the
//!   only good copy of what the packs not read yet hold.  That read, and the
//!   list of the snapshots what goes is chosen from, are the drive's or
//!   server's own files, as step 11's.
//! - The room is won back in the same command, by the prune that needs the
//!   least of it (`Rustic::prune_least`).  It writes no pack, so there is
//!   none to read back (step 14's items 1-6).
//! - On a local drive what no snapshot uses is deleted at once, which rustic
//!   allows only when nobody else uses the repository: it is this machine's
//!   alone, runs wait for the lock, and a restic started by hand is told by
//!   its own.  On a REST server, where another machine given the same address
//!   can't be seen, it is only marked, as step 14's prune does it: a prune
//!   23 hours later deletes it.
//! - It prunes twice.  First before anything is dropped, so a prune that
//!   can't pass (no room for its new index, a kept snapshot's blobs lost)
//!   costs no snapshot; what failed backups left goes then, and makes that
//!   room.  Again once the dropped snapshots are off the drive (synced), so a
//!   drive pulled half way never holds one whose packs are gone.

use super::report::Report;
use super::{Host, Opened, Opening, Start, TargetRoom, failed, forget, hardware_check, host_of};
use super::{decide, open_repository, owed};
use crate::config::Keep;
use crate::exit::{Exit, Stop};
use crate::rustic::{Cache, Failed, PruneSaid, Snapshot};
use crate::state::{self, State};
use crate::store::Machine;
use bko_holt::report::human;

/// `bko-backup prune`: Ok once done, or, DRY, told.
///
/// # Errors
///
/// Why not: not set up, or one of the state's files that setup writes is
/// wrong (2); refused (3); a run or a restic at work, the target absent, or
/// the bundle just replaced (4); the repository damaged (6); a step that
/// failed (1).
pub fn prune(h: &mut dyn Host, dry: bool, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let state_dir = h.paths().state.clone();
    let st = state::load(&state_dir)?;
    let programs = h.open_bundle(&mut |l| rep.say(l))?;
    let opening = Opening::Run { dry };
    let mut machine = None;
    let say = &mut |l: &str| rep.say(l);
    let mut o = open_repository(h, &st, &programs, opening, &mut machine, None, say)?;
    let facts = h.host_facts();
    hardware_check(&o, &facts, h.now(), rep)?;
    let host = host_of(&facts, &st.install_id);
    if dry {
        return would(&o, &st, &host, h.now(), rep);
    }

    let room_before = h.target_room();
    let m = machine.as_ref();
    if let Some(m) = m {
        remove_unfinished(m, rep);
    }
    // As a run reads back: never this machine's copies.
    let cache = o.r.use_cache(Cache::None);
    let snaps = owed_read(&o, &st, rep);
    o.r.use_cache(cache);
    let snaps = snaps?;

    let first = least(&o, m, &snaps, &host, false, "no snapshot was dropped")?;
    let mut said = vec![first];
    let keep = &st.config.keep;
    let sel = forget::select(&snaps, &host, None, keep, h.now());
    if sel.forget.is_empty() {
        rep.say(&format!(
            "nothing falls out of the keep policy (daily {}, weekly {}, monthly {})",
            keep.daily, keep.weekly, keep.monthly
        ));
    } else {
        let dropped = drop_old(h, &o, m, &snaps, &host, &sel, rep);
        // Also when that failed: some may be gone by then.
        if let Some(m) = m {
            list_backups(&o, m, rep);
        }
        said.push(dropped?);
    }

    if let Some(e) = h.sync_target() {
        let text = format!("{e}: what was dropped and freed may not be so on it");
        return Err(failed("sync_failed", text));
    }
    if let Err(e) = forget::record_prune(&st.dir, &o.repository_id, h.now()) {
        rep.say(&format!(
            "the state's pruned couldn't be written ({e}): the next run may prune again"
        ));
    }
    let done = if o.fs_uuid.is_some() {
        freed(room_before, h.target_room())
    } else {
        marked(&said)
    };
    rep.say(&format!("{done}; {}", more(&snaps, &host, &st, h.now())));
    Ok(())
}

/// What failed backups left half written in M's repository removed, said;
/// a failure is only said.
fn remove_unfinished(m: &Machine, rep: &mut Report) {
    match m.remove_unfinished() {
        Ok(0) => {}
        Ok(n) => rep.say(&format!(
            "removed {n} file(s) a failed backup left half written"
        )),
        Err(e) => rep.say(&format!("half-written files stay: {e}")),
    }
}

/// M's backups.txt written from O's snapshots now; a failure is only said.
fn list_backups(o: &Opened, m: &Machine, rep: &mut Report) {
    let snaps = o.r.snapshots().map_err(|e| e.to_string());
    if let Err(e) = snaps.and_then(|s| m.write_backups_txt(&s)) {
        rep.say(&format!("backups.txt not written: {e}"));
    }
}

/// What was won on a local drive that had the room BEFORE and has AFTER now
/// (None: it can't be told).
fn freed(before: Option<TargetRoom>, after: Option<TargetRoom>) -> String {
    match (before, after) {
        (Some(before), Some(after)) => {
            let won = human(after.free.saturating_sub(before.free));
            format!("freed {won}: {after} on the backup drive")
        }
        _ => "freed what no snapshot uses".into(),
    }
}

/// A read owed done (its tag, once off, gives its snapshot a new ID), and
/// the snapshots there are then: O's files from the drive, not from this
/// machine's memory.
fn owed_read(o: &Opened, st: &State, rep: &mut Report) -> Result<Vec<Snapshot>, Stop> {
    o.r.fresh().map_err(|e| failed("sync_failed", e))?;
    let say = &mut |l: &str| rep.say(l);
    owed::pay(&o.r, &st.dir, &o.repository_id, &o.snaps, say)?;
    o.r.snapshots().map_err(|e| failed("snapshots", e))
}

/// SEL's snapshots (of SNAPS, HOST's) forgotten, each said, and the
/// backups left counted; then, the drive synced, the prune that frees what
/// only they used: what it said.
fn drop_old(
    h: &dyn Host,
    o: &Opened,
    m: Option<&Machine>,
    snaps: &[Snapshot],
    host: &str,
    sel: &forget::Selection,
    rep: &mut Report,
) -> Result<Option<PruneSaid>, Stop> {
    // autorewritten
    let left = |gone: usize| {
        format!(
            "{gone} of {} snapshot(s) dropped, their room not won back yet: run `bko-backup prune` again",
            sel.forget.len()
        )
    };
    forget::each("forget:", snaps, sel, &mut |l| rep.say(l));
    let mut gone = 0;
    for ids in sel.forget.chunks(forget::FORGET_CHUNK) {
        if let Err(e) = o.r.forget(ids) {
            if e.interrupted() {
                return Err(forget::interrupted("forget", &e));
            }
            let text = format!("the forget failed ({e}): {}", left(gone));
            return Err(failed("forget_failed", text));
        }
        gone += ids.len();
    }

    let mut kept = snaps.to_vec();
    kept.retain(|s| !sel.forget.contains(&s.id));
    let backups = decide::each_once(&kept).len();
    rep.say(&format!("forgot {gone} snapshot(s); {backups} kept"));
    if let Some(e) = h.sync_target() {
        return Err(failed("sync_failed", format!("{e}: {}", left(gone))));
    }
    least(o, m, &kept, host, false, &left(gone))
}

/// One prune; what it said.  Never while a restic is at work in the
/// repository in M's folder (a dry run has none, and deletes nothing):
/// what that has written so far is in no index yet, so it would go.  SNAPS
/// are the snapshots there are, HOST's among them; LEFT is what was dropped
/// by then, for its failure.
fn least(
    o: &Opened,
    m: Option<&Machine>,
    snaps: &[Snapshot],
    host: &str,
    dry: bool,
    left: &str,
) -> Result<Option<PruneSaid>, Stop> {
    // autorewritten
    let lock = m.map_or(Ok(None), Machine::restic_lock);
    if let Some(lock) = lock.map_err(|e| failed("store", e))? {
        let text = format!(
            "a restic is at work in the repository (its lock {lock}), so nothing is deleted now: {left}"
        );
        return Err(Stop::new(Exit::Deferred, "busy", text));
    }
    let instant = o.fs_uuid.is_some();
    o.r.prune_least(instant, dry)
        .map_err(|e| prune_failed(&e, snaps, host, left))
}

/// The Stop for a prune that failed with E: LEFT, what helps when its new
/// index had no room, and which of SNAPS (HOST's among them) stop it when
/// blobs are lost.
fn prune_failed(e: &Failed, snaps: &[Snapshot], host: &str, left: &str) -> Stop {
    // autorewritten
    if e.interrupted() {
        return forget::interrupted("prune", e);
    }
    let mut text = format!("the prune failed ({e}): {left}");
    if e.no_room() {
        text += "; its new index comes first and has no room: delete something else there, then run `bko-backup prune` again";
    }
    let damaged = forget::damaged_kept(snaps, host, &[]);
    if let Some(why) = forget::refused_for(&text, &damaged) {
        text = format!("{text}; {why}");
    }
    failed("prune_failed", text)
}

/// What the prunes that SAID so did on a REST server.
fn marked(said: &[Option<PruneSaid>]) -> String {
    // autorewritten
    let gone: u64 = said.iter().flatten().map(|s| s.due).sum();
    // The last one counts what those before it marked, as `young`.  An idle
    // one marked nothing, not even what it calls unused.
    let waits = match said.last() {
        Some(Some(s)) if s.idle => s.young,
        Some(Some(s)) => s.young + s.unused,
        _ => 0,
    };
    let deleted = format!("deleted {} an earlier prune marked", human(gone));
    let waiting = format!(
        "marked {}: `bko-backup prune` 23 hours from now deletes it",
        human(waits)
    );
    match (gone > 0, waits > 0) {
        (true, true) => format!("{deleted}; {waiting}"),
        (true, false) => deleted,
        (false, true) => waiting,
        (false, false) => "nothing to free".into(),
    }
}

/// How many more snapshots of HOST's a smaller keep policy could drop.
fn more(snaps: &[Snapshot], host: &str, st: &State, now: i64) -> String {
    // autorewritten
    let keep = st.config.keep;
    let smallest = Keep {
        daily: 0,
        weekly: 0,
        monthly: 0,
        ..keep
    };
    let dropped = |keep: &Keep| forget::select(snaps, host, None, keep, now).forget.len();
    match dropped(&smallest).saturating_sub(dropped(&keep)) {
        0 => "no smaller keep policy drops more".into(),
        n => format!(
            "a smaller `keep` in {} drops up to {n} more snapshot(s)",
            st.dir.join(state::CONFIG).display()
        ),
    }
}

/// `--dry-run`: what `prune` would do now.
fn would(o: &Opened, st: &State, host: &str, now: i64, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    let owed = owed::load(&st.dir).map_err(|e| failed("state", e))?;
    if let Some(why) = forget::prune_blocked(&o.snaps, &owed, host) {
        rep.say(why);
    }
    let sel = forget::select(&o.snaps, host, None, &st.config.keep, now);
    if sel.forget.is_empty() {
        rep.say("would forget nothing");
    }
    forget::each("would forget", &o.snaps, &sel, &mut |l| rep.say(l));

    let said = least(o, None, &o.snaps, host, true, "nothing would be dropped")?;
    // It counts those snapshots as kept: what only they use is in no size.
    let theirs = if sel.forget.is_empty() {
        ""
    } else {
        ", and what only the snapshots above use"
    };
    let line = match said {
        None => format!("would free what no snapshot uses{theirs}"),
        Some(s) if o.fs_uuid.is_some() => format!(
            "would free about {} that no snapshot uses{theirs}",
            human(s.unused + s.due + s.young)
        ),
        Some(s) => format!(
            "would delete about {} that an earlier prune marked, and mark about {} that no snapshot uses{theirs}",
            human(s.due),
            human(s.unused)
        ),
    };
    rep.say(&format!("{line}; {}", more(&o.snaps, host, st, now)));
    Ok(())
}
