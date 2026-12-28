//! Reads owed and damage recorded (docs/design/bko-backup.md, Run steps
//! 11, 13 and 14): the state's `read-all`, `read-packs`, `read-share` and
//! `damaged` files, the repository's `bko-read-owed` tag, the owed read a
//! run does first, and step 14's items 1-6 around anything that may write
//! packs (`check --repair`'s `repair index`; the run's prune, forget.rs).
//!
//! Each state change is written as every state file is (a new file
//! synced, renamed over the old, the directory synced), in the order the
//! spec gives, so a run stopped anywhere leaves a read owed, never lost.

use super::decide::{self, DAMAGED_TAG, Owed, READ_OWED, Verdict};
use crate::exit::{Exit, Stop};
use crate::rustic::{self, Checked, ReadData, Rustic, Snapshot, TagChange};
use crate::state::{self, DAMAGED, READ_ALL, READ_PACKS, READ_SHARE};
use bko_holt::json::{Obj, Value};
use std::path::Path;

/// What the state says is owed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwedState {
    /// `read-all` is there, whatever it holds.
    pub read_all: bool,
    /// `read-packs`, as it is.
    pub read_packs: Option<String>,
}

/// # Errors
///
/// A file that is there but isn't the tool's own.
pub fn load(dir: &Path) -> Result<OwedState, String> {
    Ok(OwedState {
        read_all: state::read_state_file(dir, READ_ALL)?.is_some(),
        read_packs: state::read_state_file(dir, READ_PACKS)?,
    })
}

/// `read-all` and `read-packs` removed, in that order.
///
/// # Errors
///
/// One couldn't be removed.
pub fn clear(dir: &Path) -> Result<(), String> {
    state::remove_file(dir, READ_ALL)?;
    state::remove_file(dir, READ_PACKS)
}

/// The JSON of the state file NAME; None when there is none, or one for
/// another repository than `REPOSITORY_ID`: stale (a repository set up
/// anew).
fn record_for(dir: &Path, name: &str, repository_id: &str) -> Result<Option<Value>, String> {
    let Some(text) = state::read_state_file(dir, name)? else {
        return Ok(None);
    };
    let record = bko_holt::json::parse(&text)
        .map_err(|e| format!("{}: not JSON: {e:?}", dir.join(name).display()))?;
    let ours = record.get_str("repository_id") == Some(repository_id);
    Ok(ours.then_some(record))
}

/// The share of the old packs (1 to 7) the state says a run of
/// `REPOSITORY_ID` reads next; None when it says none, or one for another
/// repository.
///
/// # Errors
///
/// The file is there but isn't the tool's own, or names no share.
pub fn next_share(dir: &Path, repository_id: &str) -> Result<Option<u32>, String> {
    // autorewritten
    let Some(record) = record_for(dir, READ_SHARE, repository_id)? else {
        return Ok(None);
    };
    let next = record.get("next").and_then(Value::as_i64);
    match next.map(u32::try_from) {
        Some(Ok(share @ 1..=7)) => Ok(Some(share)),
        _ => Err(format!(
            "{}: \"next\" isn't 1 to 7",
            dir.join(READ_SHARE).display()
        )),
    }
}

/// State's `read-share` written: the share after SHARE, which a run of
/// `REPOSITORY_ID` has just read back well, so seven good runs in a row
/// read all seven, whichever days they fall on.
///
/// # Errors
///
/// It couldn't be written.
pub fn share_read(dir: &Path, repository_id: &str, share: u32) -> Result<(), String> {
    let record = Obj::new()
        .set("repository_id", repository_id)
        .set("next", i64::from(share % 7 + 1))
        .build();
    state::write_file(dir, READ_SHARE, record.pretty().as_bytes())
}

/// The damage the state records for a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damage {
    /// The damaged packs: whole IDs where they could be found.
    pub packs: Vec<String>,
    /// When it was found; `?` when the record doesn't say.
    pub found: String,
}

/// The damage recorded for `REPOSITORY_ID`.  The record alone makes the
/// repository damaged, even one that names no packs; one for another
/// repository is stale (`record_for`).
///
/// # Errors
///
/// The file is there but isn't the tool's own, or isn't JSON.
pub fn damage(dir: &Path, repository_id: &str) -> Result<Option<Damage>, String> {
    // autorewritten
    let record = record_for(dir, DAMAGED, repository_id)?;
    Ok(record.map(|record| Damage {
        packs: record
            .arr_at(&["packs"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        found: record.get_str("found").unwrap_or("?").to_string(),
    }))
}

/// The repository marked damaged in the state: SHORT, the packs as the
/// check named them, made whole by `Rustic::known_packs` (the backend's
/// packs and the index's: a pack lost from the backend is only in the
/// index); all as named when one can't be.  The packs recorded, and why
/// the mark couldn't be written.
pub fn record_damage(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    short: &[String],
    found_by: &str,
    say: &mut dyn FnMut(&str),
) -> (Vec<String>, Result<(), String>) {
    // autorewritten
    let whole = match r.known_packs() {
        Ok(known) => decide::whole_packs(short, &known).map_err(|e| {
            format!(
                "the damaged packs can't all be found by their whole IDs ({e}): recorded as named"
            )
        }),
        Err(e) => Err(format!(
            "rustic-bko couldn't list the packs ({e}): the damaged packs are recorded as the check named them"
        )),
    };
    let packs = whole.unwrap_or_else(|why| {
        say(&why);
        short.to_vec()
    });
    let record = Obj::new()
        .set("repository_id", repository_id)
        .set("packs", packs.clone())
        .set("found", bko_holt::timestamp())
        .set("found_by", found_by)
        .build();
    let written = state::write_file(dir, DAMAGED, record.pretty().as_bytes());
    (packs, written)
}

/// Run step 13: the repository marked damaged (`record_damage`), and the
/// run's Stop: exit 6, even when the mark couldn't be written.
pub fn mark_damaged(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    short: &[String],
    found_by: &str,
    say: &mut dyn FnMut(&str),
) -> Stop {
    // autorewritten
    let (packs, written) = record_damage(r, dir, repository_id, short, found_by, say);
    let mut text = format!(
        "repository damaged: {found_by} found pack(s) {} failing their read; later runs refuse until `bko-backup check --repair`",
        packs.join(", ")
    );
    if let Err(e) = written {
        text = format!("{text} (and the mark couldn't be written: {e})");
    }
    Stop::new(Exit::Damaged, "damaged", text)
}

/// The damage mark removed (`check --repair`'s end).
///
/// # Errors
///
/// It couldn't be removed.
pub fn clear_damage(dir: &Path) -> Result<(), String> {
    state::remove_file(dir, DAMAGED)
}

fn failed(what: &str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, "read_failed", format!("{what}: {e}"))
}

/// A rustic-bko call that failed: `interrupted` when a signal stopped it
/// (or the stop flag kept it from starting), so `status` shows the real
/// cause; else `failed`'s.
fn rfailed(what: &str, e: &rustic::Failed) -> Stop {
    if !e.interrupted() {
        return failed(what, e);
    }
    let text = format!("stopped by a signal: {what}: {e}");
    Stop::new(Exit::Failed, "interrupted", text)
}

/// Step 14's C, the snapshot tagged `bko-read-owed` around the action, and
/// its ID as the tag changes leave it (each saves it anew), so the run's
/// result names the snapshot as it is, a stop or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracked {
    /// The snapshot to tag, by its first ID: the run's own, just checked.
    /// None, or not found checked in the group: the group's newest
    /// checked (`check --repair`'s).
    pub want: Option<String>,
    /// C is the snapshot `want` names.
    pub is_want: bool,
    /// C's ID now; None: no C (yet).
    pub id: Option<String>,
    /// A tag change on C failed: its ID now isn't known (the change may
    /// have been saved before the failure).
    pub unsure: bool,
}

/// One tag change on ID (WHAT says it in an error): its new ID.  TRACK
/// follows when ID is C's.
fn tag_tracked(
    r: &Rustic,
    id: &str,
    change: &TagChange,
    what: &str,
    track: &mut Tracked,
) -> Result<String, Stop> {
    // autorewritten
    let is_c = track.id.as_deref() == Some(id);
    match r.tag(id, change) {
        Ok(saved) => {
            if is_c {
                track.id = Some(saved.id.clone());
            }
            Ok(saved.id)
        }
        Err(e) => {
            track.unsure |= is_c;
            Err(rfailed(what, &e))
        }
    }
}

/// `bko-read-owed` removed from each snapshot IDS names (their new IDs
/// found by the driver), then `read-all` and `read-packs`.
///
/// # Errors
///
/// A tag change or a removal failed: the rest stays owed.
pub fn settled(r: &Rustic, dir: &Path, ids: &[String]) -> Result<(), Stop> {
    settled_at(r, dir, ids, &mut Tracked::default(), &mut |_| Ok(()))
}

/// `settled`, AT asked between the tags and the state's files
/// (`Point::Untagged`).
fn settled_at(
    r: &Rustic,
    dir: &Path,
    ids: &[String],
    track: &mut Tracked,
    at: &mut dyn FnMut(Point) -> Result<(), Stop>,
) -> Result<(), Stop> {
    // autorewritten
    let untag = TagChange::Remove(vec![READ_OWED.into()]);
    for id in ids {
        tag_tracked(r, id, &untag, "removing bko-read-owed", track)?;
    }
    at(Point::Untagged)?;
    clear(dir).map_err(|e| failed("the state", e))
}

/// The IDs a whole read names: every snapshot not tagged `bko-damaged`
/// (open question 19: a damaged one's missing blobs would fail every such
/// read while it is kept), each backup once (`decide::leftovers`).
/// Empty when there is none: then `check` reads
/// every snapshot, which only `check --repair` does.
pub fn whole_read_ids(snaps: &[Snapshot]) -> Vec<String> {
    // Each backup once first: a damaged one's leftover copy may lack the
    // tag, and would be named in its place.
    decide::each_once(snaps)
        .into_iter()
        .filter(|s| !s.has_tag(DAMAGED_TAG))
        .map(|s| s.id.clone())
        .collect()
}

/// The whole read: `check --read-data` of `whole_read_ids`.
///
/// # Errors
///
/// It couldn't check.
pub fn whole_read(r: &Rustic, snaps: &[Snapshot]) -> Result<Checked, rustic::Failed> {
    r.check(&whole_read_ids(snaps), ReadData::All)
}

/// The outcome of an owed read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paid {
    /// Nothing was owed, or the named packs were read.
    Packs,
    /// The whole repository was read: it stands for the run's own check.
    Whole,
}

/// Run step 11's first read: what a prune or a repair left owed, before
/// the new snapshot's own check.  SNAPS the repository's snapshots now.
///
/// # Errors
///
/// A damaged pack (exit 6, marked), or a read that failed or couldn't run
/// (exit 1; the tag and the state's files stay for the next run).
pub fn pay(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    snaps: &[Snapshot],
    say: &mut dyn FnMut(&str),
) -> Result<Paid, Stop> {
    // autorewritten
    let st = load(dir).map_err(|e| failed("the state", e))?;
    // The packs matter only while a snapshot is tagged: most runs owe
    // nothing and list none.
    let packs = if snaps.iter().any(|s| s.has_tag(READ_OWED)) {
        r.list_packs().map_err(|e| rfailed("the owed read", &e))?
    } else {
        Vec::new()
    };
    match decide::owed(snaps, st.read_all, st.read_packs.as_deref(), &packs) {
        Owed::Nothing { stale } => {
            if stale {
                say(
                    "the state's read-all or read-packs is stale (no snapshot carries bko-read-owed): removed",
                );
                clear(dir).map_err(|e| failed("the state", e))?;
            }
            Ok(Paid::Packs)
        }
        Owed::Packs { ids, tagged } => {
            say(&format!(
                "a read is owed: the {} pack(s) a prune or a repair wrote, read in full",
                ids.len()
            ));
            pay_packs(r, dir, repository_id, &tagged, say)
        }
        Owed::All { tagged, why } => {
            say(&format!(
                "a whole read is owed ({why}): the whole repository is read"
            ));
            pay_whole(r, dir, repository_id, &tagged, &mut Tracked::default(), say)
        }
    }
}

/// The packs `read-packs` names read in full, then the snapshots TAGGED
/// settled.
fn pay_packs(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    tagged: &[String],
    say: &mut dyn FnMut(&str),
) -> Result<Paid, Stop> {
    // autorewritten
    let checked = r
        .check_packs(tagged, &dir.join(READ_PACKS))
        .map_err(|e| rfailed("the owed read of the packs", &e))?;
    match decide::verdict(&checked) {
        Verdict::Passed => {
            settled(r, dir, tagged)?;
            say("the owed read passed");
            Ok(Paid::Packs)
        }
        Verdict::Damaged(packs) => {
            let found_by = "the owed read";
            Err(mark_damaged(r, dir, repository_id, &packs, found_by, say))
        }
        Verdict::NotIndexed(packs) => {
            say(&format!(
                "pack(s) {} named to be read aren't in the index: the whole repository is read instead",
                packs.join(", ")
            ));
            pay_whole(r, dir, repository_id, tagged, &mut Tracked::default(), say)
        }
        Verdict::Failed(lines) => Err(failed(
            "the owed read of the packs failed (the read stays owed)",
            lines.join("; "),
        )),
    }
}

/// The whole repository read, then the snapshots TAGGED settled, TRACK
/// following C (no `Point` is asked here).
fn pay_whole(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    tagged: &[String],
    track: &mut Tracked,
    say: &mut dyn FnMut(&str),
) -> Result<Paid, Stop> {
    // autorewritten
    // The tagged IDs may have changed since (none here does it), so the
    // snapshots are listed again for the read's own IDs.
    let snaps = r.snapshots().map_err(|e| rfailed("the whole read", &e))?;
    let checked = whole_read(r, &snaps).map_err(|e| rfailed("the whole read", &e))?;
    match decide::verdict(&checked) {
        Verdict::Passed => {
            settled_at(r, dir, tagged, track, &mut |_| Ok(()))?;
            say("the whole read passed");
            Ok(Paid::Whole)
        }
        Verdict::Damaged(packs) => {
            let found_by = "the whole read";
            Err(mark_damaged(r, dir, repository_id, &packs, found_by, say))
        }
        // No wider read is left to fall back on.
        Verdict::NotIndexed(found) | Verdict::Failed(found) => Err(failed(
            "the whole read failed (the read stays owed)",
            found.join("; "),
        )),
    }
}

/// The points of Run step 14's items 1-6 at which a run may stop (a
/// signal, a power cut): after each change the spec orders, so a test can
/// stop a run at each and the next run's step 11 is seen to read as the
/// spec says.  A run asks its `Host` at each (`Host::step14`; the
/// machine's: whether a signal came).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    /// 1: the before-list made (nothing changed yet).
    Listed,
    /// 2: `read-all` written, C not yet tagged.
    ReadAll,
    /// 2: C tagged `bko-read-owed`.
    Tagged,
    /// 3: the prune (or repair) done.
    Acted,
    /// 4: the after-list made.
    ListedAgain,
    /// 5: `read-packs` written, `read-all` not yet removed.
    ReadPacks,
    /// 5: `read-all` removed, the read of 6 not yet made.
    ReadAllRemoved,
    /// 5 (no pack written) or 6 (the read passed): `bko-read-owed`
    /// removed, `read-all` or `read-packs` not yet.
    Untagged,
}

impl Point {
    pub const ALL: [Point; 8] = [
        Point::Listed,
        Point::ReadAll,
        Point::Tagged,
        Point::Acted,
        Point::ListedAgain,
        Point::ReadPacks,
        Point::ReadAllRemoved,
        Point::Untagged,
    ];
}

/// Run step 14's items 1-6 around ACTION (anything that may write packs:
/// the run's prune, `check --repair`'s `repair index`), HOST the group's
/// host: the packs it wrote read in full before anything relies on them.
/// C is the snapshot TRACK wants (the run's own) when it is a checked one
/// of the group, else the group's newest checked; TRACK follows its ID
/// through each tag change, on the error paths too.  AT is asked after
/// each change (`Point`); its error stops it there, what was recorded
/// left as it is.
///
/// An ACTION that fails may have written packs before it stopped: items
/// 4-6 are carried out all the same (more read, never fewer), and its
/// error is returned once they passed.
///
/// # Errors
///
/// A damaged pack (exit 6, marked); a step that failed (what was recorded
/// stays, so the next run's step 11 reads as the spec says); else
/// ACTION's.
#[allow(
    clippy::too_many_arguments,
    reason = "the repository, its state, the group, C's tracking, the action and the hooks"
)]
pub fn around_pack_writes(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    host: &str,
    track: &mut Tracked,
    action: &mut dyn FnMut() -> Result<(), Stop>,
    at: &mut dyn FnMut(Point) -> Result<(), Stop>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Stop> {
    // autorewritten
    // 1. The before-list, in this run only.
    let before = r
        .list_packs()
        .map_err(|e| rfailed("list packs (before)", &e))?;
    at(Point::Listed)?;

    // 2. read-all, then the tag on C.
    state::write_file(dir, READ_ALL, b"").map_err(|e| failed("the state", e))?;
    at(Point::ReadAll)?;
    let c = tag_c(r, host, track)?;
    let tagged = c.as_slice();
    at(Point::Tagged)?;

    // 3. The action.  Its error waits for the end: whatever it wrote
    // before it stopped is read all the same.
    let acted = action();
    if acted.is_ok() {
        at(Point::Acted)?;
    }

    // 4. The after-list: the packs it wrote.
    let after = r
        .list_packs()
        .map_err(|e| rfailed("list packs (after)", &e))?;
    at(Point::ListedAgain)?;
    let added = rustic::parse::added_packs(&before, &after);

    if added.is_empty() {
        // 5. None: nothing to read.
        settled_at(r, dir, tagged, track, at)?;
        say("no pack was written: nothing more to read");
    } else {
        // 5. read-packs, and only once it is on disk read-all removed.
        let list = added.join("\n") + "\n";
        state::write_file(dir, READ_PACKS, list.as_bytes()).map_err(|e| failed("the state", e))?;
        at(Point::ReadPacks)?;
        state::remove_file(dir, READ_ALL).map_err(|e| failed("the state", e))?;
        at(Point::ReadAllRemoved)?;
        say(&format!(
            "{} pack(s) written: read in full now",
            added.len()
        ));
        // 6. Their read.
        check_written(r, dir, repository_id, tagged, track, at, say)?;
    }
    acted
}

/// Item 2's C chosen and tagged `bko-read-owed`: its new ID, None when the
/// group has no checked snapshot.
fn tag_c(r: &Rustic, host: &str, track: &mut Tracked) -> Result<Option<String>, Stop> {
    // autorewritten
    let snaps = r.snapshots().map_err(|e| rfailed("snapshots", &e))?;
    let wanted = track
        .want
        .as_deref()
        .and_then(|first| rustic::parse::renamed(&snaps, first))
        .filter(|s| s.hostname == host && s.label.is_empty())
        .filter(|s| !s.has_tag(rustic::UNCHECKED) && !s.has_tag(DAMAGED_TAG));
    track.is_want = wanted.is_some();
    let Some(c) = wanted.or_else(|| decide::newest_checked(&snaps, host, None)) else {
        return Ok(None);
    };
    // Before the change: a failed one leaves this ID, `unsure`.
    track.id = Some(c.id.clone());
    let owed = TagChange::Add(vec![READ_OWED.into()]);
    tag_tracked(r, &c.id, &owed, "tagging bko-read-owed", track).map(Some)
}

/// Item 6: the packs `read-packs` names read in full, and the trees of
/// TAGGED (C) checked; with no C, every snapshot's but the damaged ones'.
fn check_written(
    r: &Rustic,
    dir: &Path,
    repository_id: &str,
    tagged: &[String],
    track: &mut Tracked,
    at: &mut dyn FnMut(Point) -> Result<(), Stop>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Stop> {
    // autorewritten
    let ids = if tagged.is_empty() {
        whole_read_ids(&r.snapshots().map_err(|e| rfailed("snapshots", &e))?)
    } else {
        tagged.to_vec()
    };
    if ids.is_empty() {
        clear(dir).map_err(|e| failed("the state", e))?;
        say("no snapshot uses the packs written: nothing to read");
        return Ok(());
    }
    let checked = r
        .check_packs(&ids, &dir.join(READ_PACKS))
        .map_err(|e| rfailed("the read of the packs written (it stays owed)", &e))?;
    match decide::verdict(&checked) {
        Verdict::Passed => {
            settled_at(r, dir, tagged, track, at)?;
            say("the packs written read back");
            Ok(())
        }
        Verdict::Damaged(packs) => Err(mark_damaged(
            r,
            dir,
            repository_id,
            &packs,
            "the read of the packs written",
            say,
        )),
        Verdict::NotIndexed(packs) => {
            say(&format!(
                "pack(s) {} written aren't in the index: the whole repository is read instead",
                packs.join(", ")
            ));
            pay_whole(r, dir, repository_id, tagged, track, say).map(drop)
        }
        Verdict::Failed(lines) => Err(failed(
            "the read of the packs written failed (it stays owed)",
            lines.join("; "),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::{Cache, Repo};
    use bko_holt::testutil::TempDir;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    /// How a call of `driver`'s fails, after `rustic-bko WHAT`.
    const NOT_STARTED: &str =
        ": /nonexistent/rustic-bko couldn't be started: No such file or directory (os error 2)";

    /// A stop (or halt) flag already set.
    static STOP: AtomicBool = AtomicBool::new(true);

    /// An empty state folder in T.
    fn state_folder(t: &TempDir) -> PathBuf {
        let d = t.path().join("st");
        state::ensure_dir(&d).unwrap();
        d
    }

    /// A driver whose rustic-bko isn't there: every call fails, none runs.
    fn driver(t: &TempDir) -> Rustic {
        let work = t.path().join("run");
        let repo = Repo::rest("rest:http://nas/r").unwrap();
        Rustic::new("/nonexistent/rustic-bko", &work, "/pw", repo, Cache::None).unwrap()
    }

    fn snapshot(id: &str, tags: &[&str]) -> Snapshot {
        // autorewritten
        Snapshot {
            id: id.into(),
            original: None,
            tree: String::new(),
            time: String::new(),
            utc: (0, 0),
            hostname: "h".into(),
            label: String::new(),
            paths: vec![],
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            error_count: 0,
        }
    }

    /// `read-all` and `read-packs` as a run that owes a read may leave them.
    fn owe(d: &Path) -> OwedState {
        state::write_file(d, READ_ALL, b"").unwrap();
        state::write_file(d, READ_PACKS, b"x\n").unwrap();
        load(d).unwrap()
    }

    /// A folder in the place of D's NAME: it can't be read, nor written
    /// over or removed as a file.
    fn folder_instead(d: &Path, name: &str) {
        state::remove_file(d, name).unwrap();
        std::fs::create_dir(d.join(name)).unwrap();
    }

    /// The error for D's NAME holding TEXT, which isn't JSON.
    fn not_json(d: &Path, name: &str, text: &str) -> String {
        let e = bko_holt::json::parse(text).unwrap_err();
        format!("{}: not JSON: {e:?}", d.join(name).display())
    }

    fn text_of(d: &Path, name: &str) -> String {
        std::fs::read_to_string(d.join(name)).unwrap()
    }

    #[test]
    fn state_files() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        assert_eq!(load(&d).unwrap(), OwedState::default());
        state::write_file(&d, READ_ALL, b"").unwrap();
        state::write_file(&d, READ_PACKS, b" x\n").unwrap();
        let both = OwedState {
            read_all: true,
            read_packs: Some(" x\n".into()),
        };
        assert_eq!(load(&d).unwrap(), both, "read-packs as it is");
        clear(&d).unwrap();
        assert_eq!(load(&d).unwrap(), OwedState::default());
        clear(&d).unwrap();
        state::write_file(&d, READ_PACKS, b"").unwrap();
        assert_eq!(load(&d).unwrap().read_packs.as_deref(), Some(""));
    }

    #[test]
    fn loads_and_clears_read_all_first() {
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        folder_instead(&d, READ_ALL);
        state::write_file(&d, READ_PACKS, b"x\n").unwrap();
        assert!(clear(&d).unwrap_err().contains("/read-all: "));
        assert!(d.join(READ_PACKS).exists(), "stopped at the first");
        folder_instead(&d, READ_PACKS);
        assert!(load(&d).unwrap_err().contains("/read-all"));
    }

    #[test]
    fn shares_of_the_old_packs() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        assert_eq!(next_share(&d, "r1").unwrap(), None);
        let mut read = Vec::new();
        let mut n = 6;
        for _ in 0..7 {
            read.push(n);
            share_read(&d, "r1", n).unwrap();
            assert_eq!(next_share(&d, "r2").unwrap(), None, "another's");
            n = next_share(&d, "r1").unwrap().unwrap();
        }
        assert_eq!(read, [6, 7, 1, 2, 3, 4, 5]);
        share_read(&d, "r1", u32::MAX).unwrap();
        let text = "{\n  \"repository_id\": \"r1\",\n  \"next\": 4\n}\n";
        assert_eq!(text_of(&d, READ_SHARE), text);
    }

    #[test]
    fn bad_shares() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let share = |text: &str| {
            state::write_file(&d, READ_SHARE, text.as_bytes()).unwrap();
            next_share(&d, "r1")
        };
        let no_share = format!("{}: \"next\" isn't 1 to 7", d.join(READ_SHARE).display());
        for bad in ["0", "8", "\"2\"", "2.0", "null", "-1", "4294967297"] {
            let text = format!(r#"{{"repository_id": "r1", "next": {bad}}}"#);
            assert_eq!(share(&text).unwrap_err(), no_share, "{bad}");
        }
        assert_eq!(share(r#"{"repository_id": "r1"}"#).unwrap_err(), no_share);
        let cut = r#"{"repository_id": "r1", "next": }"#;
        assert_eq!(share(cut).unwrap_err(), not_json(&d, READ_SHARE, cut));
        // Whose it is comes first: a bad share of another's is no error.
        for others in [r#"{"repository_id": "r2", "next": 8}"#, r#"{"next": 8}"#] {
            assert_eq!(share(others).unwrap(), None, "{others}");
        }
        assert_eq!(share("[]").unwrap(), None);
    }

    #[test]
    fn damage_marks() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        assert_eq!(damage(&d, "r1").unwrap(), None);
        let mark = |text: &str| state::write_file(&d, DAMAGED, text.as_bytes()).unwrap();
        let of = |packs: &[&str], found: &str| {
            Some(Damage {
                packs: packs.iter().map(|p| (*p).to_string()).collect(),
                found: found.into(),
            })
        };
        mark(r#"{"repository_id": "r1", "packs": ["p1", 2, "p3"], "found": "then"}"#);
        assert_eq!(damage(&d, "r1").unwrap(), of(&["p1", "p3"], "then"));
        assert_eq!(damage(&d, "r2").unwrap(), None, "another repository's");
        mark(r#"{"repository_id": "r1"}"#);
        assert_eq!(damage(&d, "r1").unwrap(), of(&[], "?"), "still a mark");
        mark("nope");
        let e = damage(&d, "r1").unwrap_err();
        assert_eq!(e, not_json(&d, DAMAGED, "nope"));
        clear_damage(&d).unwrap();
        assert_eq!(damage(&d, "r1").unwrap(), None);
    }

    #[test]
    fn damage_is_recorded_as_named_when_the_packs_cant_be_listed() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let r = driver(&t);
        let short = ["p1".to_string(), "p2".to_string()];
        let mut said = Vec::new();
        let stop = mark_damaged(&r, &d, "r1", &short, "the check", &mut |l| {
            assert!(!d.join(DAMAGED).exists(), "said before it is written");
            said.push(l.to_string());
        });
        let text = "repository damaged: the check found pack(s) p1, p2 failing their read; later runs refuse until `bko-backup check --repair`";
        assert_eq!(stop, Stop::new(Exit::Damaged, "damaged", text));
        assert_eq!(
            said,
            [format!(
                "rustic-bko couldn't list the packs (rustic-bko list packs{NOT_STARTED}): the damaged packs are recorded as the check named them"
            )]
        );
        let mark = damage(&d, "r1").unwrap().unwrap();
        assert_eq!(mark.packs, short);
        assert!(state::is_time(&mark.found), "{}", mark.found);
        let file = format!(
            r#"{{
  "repository_id": "r1",
  "packs": ["p1", "p2"],
  "found": "{}",
  "found_by": "the check"
}}
"#,
            mark.found
        );
        assert_eq!(text_of(&d, DAMAGED), file);

        // A mark that can't be written: still exit 6, and said.
        folder_instead(&d, DAMAGED);
        let (packs, written) = record_damage(&r, &d, "r1", &short, "the check", &mut |_| ());
        assert_eq!(packs, short);
        let why = written.unwrap_err();
        let stop = mark_damaged(&r, &d, "r1", &short, "the check", &mut |_| ());
        let text = format!("{text} (and the mark couldn't be written: {why})");
        assert_eq!(stop, Stop::new(Exit::Damaged, "damaged", text));
    }

    #[test]
    fn settling_ends_at_a_tag_that_stays() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let mut r = driver(&t);
        let owed = owe(&d);
        let ids = ["a".repeat(64)];
        let failed = |code, text: String| Err(Stop::new(Exit::Failed, code, text));

        let e = format!("removing bko-read-owed: rustic-bko snapshots{NOT_STARTED}");
        assert_eq!(settled(&r, &d, &ids), failed("read_failed", e));
        // The watch of the snapshots isn't a signal; the stop flag is.
        r.halt_on(Some(&STOP));
        assert_eq!(settled(&r, &d, &ids).unwrap_err().code, "read_failed");
        r.halt_on(None);
        r.stop_on(&STOP);
        let e = "stopped by a signal: removing bko-read-owed: rustic-bko snapshots was stopped (bko-backup is stopping)";
        assert_eq!(settled(&r, &d, &ids), failed("interrupted", e.into()));
        assert_eq!(load(&d).unwrap(), owed, "the read stays owed");

        settled(&r, &d, &[]).unwrap();
        assert_eq!(load(&d).unwrap(), OwedState::default());
    }

    #[test]
    fn nothing_owed_calls_nothing() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let r = driver(&t);
        let snaps = [snapshot("a", &["bko-unchecked"])];
        let none = &mut |l: &str| panic!("said: {l}");
        assert_eq!(pay(&r, &d, "r1", &snaps, none), Ok(Paid::Packs));

        for name in [READ_ALL, READ_PACKS] {
            state::write_file(&d, name, b"").unwrap();
            let mut said = Vec::new();
            let paid = pay(&r, &d, "r1", &snaps, &mut |l| {
                assert!(d.join(name).exists(), "said before {name} is removed");
                said.push(l.to_string());
            });
            assert_eq!(paid, Ok(Paid::Packs));
            assert_eq!(
                said,
                [
                    "the state's read-all or read-packs is stale (no snapshot carries bko-read-owed): removed"
                ]
            );
            assert_eq!(load(&d).unwrap(), OwedState::default());
        }
    }

    #[test]
    fn an_owed_read_that_cant_be_made_stays_owed() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let mut r = driver(&t);
        let owed = owe(&d);
        let snaps = [snapshot("a", &[]), snapshot("b", &[READ_OWED])];
        let none = &mut |l: &str| panic!("said: {l}");

        let e = format!("the owed read: rustic-bko list packs{NOT_STARTED}");
        let stop = Stop::new(Exit::Failed, "read_failed", e);
        assert_eq!(pay(&r, &d, "r1", &snaps, none), Err(stop));
        r.stop_on(&STOP);
        let stop = pay(&r, &d, "r1", &snaps, none).unwrap_err();
        assert_eq!((stop.exit, stop.code), (Exit::Failed, "interrupted"));
        assert_eq!(load(&d).unwrap(), owed);

        // A bad state file is refused before any call.
        folder_instead(&d, READ_ALL);
        let e = format!("the state: {}", load(&d).unwrap_err());
        let stop = Stop::new(Exit::Failed, "read_failed", e);
        assert_eq!(pay(&r, &d, "r1", &snaps, none), Err(stop));
    }

    #[test]
    fn whole_reads_leave_damaged_snapshots_out() {
        // autorewritten
        let snaps = [
            snapshot("a", &[]),
            snapshot("b", &[DAMAGED_TAG, "bko-unchecked"]),
            snapshot("c", &["bko-unchecked"]),
        ];
        assert_eq!(whole_read_ids(&snaps), ["a", "c"]);
        // The copies a cut tag change left: a backup once, and nothing of
        // a damaged one, whose older copy lacks the same blobs.
        let copy = |id: &str, first: &str, tags: &[&str]| Snapshot {
            original: Some(first.into()),
            tree: first.into(),
            ..snapshot(id, tags)
        };
        let snaps = [
            copy("a", "1", &["bko-unchecked"]),
            copy("b", "1", &[]),
            copy("c", "2", &[]),
            copy("d", "2", &[DAMAGED_TAG, "bko-unchecked"]),
        ];
        assert_eq!(whole_read_ids(&snaps), ["b"]);
    }

    #[test]
    fn a_whole_read_names_those_ids() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let r = driver(&t);
        // An ID that isn't whole is refused before the call, so the
        // error tells whether the snapshot was named.
        let said = |snaps: &[Snapshot]| whole_read(&r, snaps).unwrap_err().to_string();
        let started = format!("rustic-bko check{NOT_STARTED}");
        assert_eq!(said(&[snapshot("short", &[DAMAGED_TAG])]), started);
        assert_eq!(said(&[]), started, "every snapshot");
        assert_ne!(said(&[snapshot("short", &[])]), started);
    }

    #[test]
    fn points_in_the_order_a_run_reaches_them() {
        assert_eq!(
            format!("{:?}", Point::ALL),
            "[Listed, ReadAll, Tagged, Acted, ListedAgain, ReadPacks, ReadAllRemoved, Untagged]"
        );
    }

    #[test]
    fn no_action_without_the_list_before_it() {
        // autorewritten
        let t = TempDir::new("bkob-owed");
        let d = state_folder(&t);
        let mut track = Tracked::default();
        let done = around_pack_writes(
            &driver(&t),
            &d,
            "r1",
            "h",
            &mut track,
            &mut || panic!("the action ran"),
            &mut |p| panic!("{p:?} asked"),
            &mut |l| panic!("said: {l}"),
        );
        let e = format!("list packs (before): rustic-bko list packs{NOT_STARTED}");
        assert_eq!(done, Err(Stop::new(Exit::Failed, "read_failed", e)));
        assert_eq!(load(&d).unwrap(), OwedState::default());
        assert_eq!(track, Tracked::default());
    }
}
