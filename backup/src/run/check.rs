//! `bko-backup check [--full] [--repair]` (docs/design/bko-backup.md,
//! "CLI", Run step 13, open question 19).
//!
//! - `check`: `check --read-data` of the newest snapshot; `--full`: of every
//!   snapshot not tagged `bko-damaged`.  Never untags anything.  A pack
//!   that fails its read marks the repository damaged (exit 6).
//! - `check --repair`: the way out of a damaged pack.  The whole repository
//!   read; that read stands for any read owed (`bko-read-owed` removed,
//!   then `read-all` and `read-packs`); the packs that failed it taken out
//!   of the index, inside Run step 14's items 1-6 (`list packs` before and
//!   after, `read-all` and the tag on C meanwhile); then a check without
//!   `--read-data` of each snapshot, and those whose blobs are now missing
//!   tagged `bko-unchecked` and `bko-damaged`; the damage mark removed.
//!   The next backup uploads the missing blobs again.  Never `repair
//!   snapshots`.
//!
//! Taking a pack out: on a local repository the pack's file is moved out
//! of `repo/` into the machine's folder (`damaged-packs/ID`, kept, never
//! deleted), then `rustic-bko repair index` (BB2's round trip: the index
//! then drops it).  A REST server's files can't be moved by this tool, and
//! no rustic-bko command drops a named pack from a repository: refused,
//! saying the fork change it needs.

use super::decide::{self, DAMAGED_TAG, READ_OWED, Verdict};
use super::owed;
use super::report::Report;
use super::{Host, Start, bundle, open_repository};
use crate::exit::{Exit, Stop};
use crate::rustic::{ReadData, Repo, TagChange, UNCHECKED};
use crate::state;
use std::path::Path;

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// The folder in the machine's folder that takes the packs `--repair`
/// moves out of `repo/`.
pub const DAMAGED_PACKS: &str = "damaged-packs";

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
    if st.rest_login {
        return Err(Stop::not_built("a REST target with a login", "BB12"));
    }
    bundle::verify(&paths.bundle)?;
    let mut machine = None;
    let o = open_repository(h, &st, false, &mut machine, None, &mut |l| rep.say(l))?;
    if repair {
        return self::repair(&o, &st.dir, rep);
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

fn repair(o: &super::Opened, dir: &Path, rep: &mut Report) -> Result<(), Stop> {
    let r = &o.r;
    // 1. The whole read.
    rep.say("reading the whole repository");
    let c = owed::whole_read(r, &o.snaps).map_err(|e| failed("check_failed", e))?;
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
    // 2. It stands for any read owed.
    let tagged: Vec<String> = o
        .snaps
        .iter()
        .filter(|s| s.has_tag(READ_OWED))
        .map(|s| s.id.clone())
        .collect();
    owed::settled(r, dir, &tagged)?;
    // 3. The damaged packs out of the index, inside step 14's 1-6.
    let list = r.list_packs().map_err(|e| failed("list_packs", e))?;
    let damaged = decide::whole_packs(&short, &list).map_err(|e| failed("repair", e))?;
    if damaged.is_empty() {
        rep.say("no pack failed its read");
    } else {
        let Repo::Local(repo) = r.repo() else {
            return Err(failed(
                "repair_not_built",
                format!(
                    "pack(s) {} failed their read, and a pack can't be taken out of a REST repository by this tool: that needs a rustic-bko change (a command that drops named packs from the index and the server); until then copy the repository to a local drive and repair it there",
                    damaged.join(", ")
                ),
            ));
        };
        let repo = repo.clone();
        let host = o
            .snaps
            .last()
            .map(|s| s.hostname.clone())
            .unwrap_or_default();
        let mut action = || -> Result<(), Stop> {
            take_out(&repo, &damaged, &mut |l| rep.say(l))?;
            r.repair_index().map_err(|e| failed("repair_index", e))
        };
        let mut lines = Vec::new();
        owed::around_pack_writes(r, dir, &o.repository_id, &host, &mut action, &mut |l| {
            lines.push(l.to_string());
        })?;
        for l in lines {
            rep.say(&l);
        }
    }
    // 4. The snapshots whose blobs went with them.
    let snaps = r.snapshots().map_err(|e| failed("snapshots", e))?;
    let mut tagged_damaged = 0;
    for s in snaps.iter().filter(|s| !s.has_tag(DAMAGED_TAG)) {
        let c = r
            .check(std::slice::from_ref(&s.id), ReadData::None)
            .map_err(|e| failed("check_failed", e))?;
        if c.findings.missing_blobs > 0 {
            let t = r
                .tag(
                    &s.id,
                    &TagChange::Add(vec![UNCHECKED.into(), DAMAGED_TAG.into()]),
                )
                .map_err(|e| failed("tag_failed", e))?;
            rep.say(&format!(
                "snapshot {} lost blobs with the damaged pack(s): tagged bko-unchecked and bko-damaged (now {})",
                s.id, t.id
            ));
            tagged_damaged += 1;
        }
    }
    owed::clear_damage(dir).map_err(|e| failed("state", e))?;
    rep.say(&format!(
        "repaired: {} pack(s) taken out of the index, {tagged_damaged} snapshot(s) tagged bko-damaged; the next backup uploads the missing blobs again",
        damaged.len()
    ));
    Ok(())
}

/// Each pack of IDS moved from REPO's `data/XX/ID` into
/// `REPO/../damaged-packs/ID` (the machine's folder; kept), each said.
///
/// # Errors
///
/// A pack's file isn't there or couldn't be moved.
pub fn take_out(repo: &Path, ids: &[String], say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
    let parent = repo
        .parent()
        .ok_or_else(|| failed("repair", format!("{} has no parent", repo.display())))?;
    let aside = parent.join(DAMAGED_PACKS);
    if !aside.is_dir() {
        state::ensure_dir(&aside).map_err(|e| failed("repair", e))?;
    }
    for id in ids {
        if !crate::rustic::parse::is_id(id) {
            return Err(failed("repair", format!("{id:?} isn't a whole pack ID")));
        }
        let from = repo.join("data").join(&id[..2]).join(id);
        let to = aside.join(id);
        match from.symlink_metadata() {
            Ok(m) if m.is_file() => {}
            Ok(_) => {
                return Err(failed(
                    "repair",
                    format!("{} isn't a plain file", from.display()),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                say(&format!("pack {id} isn't in the repository any more"));
                continue;
            }
            Err(e) => return Err(failed("repair", format!("{}: {e}", from.display()))),
        }
        std::fs::rename(&from, &to).map_err(|e| {
            failed(
                "repair",
                format!("can't move {} to {}: {e}", from.display(), to.display()),
            )
        })?;
        say(&format!(
            "pack {id} moved out of the repository to {}",
            to.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_taken_out_and_kept() {
        let t = bko_holt::testutil::TempDir::new("bkob-repair");
        let repo = t.path().join("m/repo");
        let id = "ab".to_string() + &"0".repeat(62);
        std::fs::create_dir_all(repo.join("data/ab")).unwrap();
        std::fs::write(repo.join("data/ab").join(&id), b"pack").unwrap();
        let mut said = Vec::new();
        take_out(&repo, std::slice::from_ref(&id), &mut |l| {
            said.push(l.to_string());
        })
        .unwrap();
        assert!(!repo.join("data/ab").join(&id).exists());
        assert_eq!(
            std::fs::read(t.path().join("m").join(DAMAGED_PACKS).join(&id)).unwrap(),
            b"pack"
        );
        take_out(&repo, std::slice::from_ref(&id), &mut |l| {
            said.push(l.to_string());
        })
        .unwrap();
        assert!(said[1].contains("isn't in the repository"), "{said:?}");
        assert!(take_out(&repo, &["../x".into()], &mut |_| {}).is_err());
    }
}
