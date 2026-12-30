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
#[cfg(test)]
mod tests {
    use super::{marked, prune};
    use crate::exit::{Exit, Stop};
    use crate::installid::InstallId;
    use crate::run::{Host, Paths, Start, TargetRoom, bundle::Programs, report::Report};
    use crate::rustic::local::{Drive, PackRead};
    use crate::rustic::parse::PruneSaid;
    use crate::store::{Machine, Store};
    use crate::tree::{Plan, Setup};
    use bko_holt::testutil::{TempDir, executable};
    use bko_holt::{DumpError, DumpRequest, json::Value, report::rfc3339};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::{cell::RefCell, fs, process::Command, sync::atomic::AtomicBool};

    /// The stand-in for rustic-bko, which notes the `Host`'s calls too.  Its
    /// folder has `snaps`, a snapshot a line; `system`, their system.json;
    /// `pruneN`, what the Nth prune says; `found`, what a check finds; and
    /// `calls`, the journal, to which the report's lines go as well.
    const SCRIPT: &str = r#"#!/bin/sh
umask 077
cd "${0%/*}" || exit
cached=
if [ "$1" = -P ]; then # the options that name the repository, then the cache
    shift 5
    case $1 in --cache-dir) cached="cached "; shift 2 ;; *) shift ;; esac
fi
case "$*" in
--version | *--help) echo "rustic-bko --add-file"; exit ;;
cat*) cat config; exit ;;
esac
echo "> $cached$*" >> calls

# `fails`: which one of the calls that begin so fails, and its exit status.
read -r nth status begin < fails
case "$*" in "$begin"*)
    echo "$((nth - 1)) $status $begin" > fails
    [ "$nth" != 1 ] || { cat why >&2; exit "$status"; } ;;
esac

case "$*" in
dump*) cat system ;;
snapshots*) echo "[$(paste -s -d , snaps)]" ;;
check*) [ ! -s found ] || { cat found; echo "[ERROR] check found errors!"; exit 1; } >&2 ;;
tag*)
    # The new ID is the old one without its first digit, and an `a`.
    for id; do :; done
    sed "/\"id\":\"$id/{s/\"id\":\"$id/\"id\":\"${id#?}a/;s/\"bko-read-owed\",//;}" snaps > new
    mv new snaps ;;
forget*)
    shift
    for id; do grep -v "^{\"id\":\"$id" snaps > new; mv new snaps; done
    # A restic that starts right then.
    [ ! -f restic ] || { mkdir repo/locks; mv restic repo/locks; } ;;
prune*)
    said=prune$(grep -c '^> .*prune --max' calls)
    [ ! -f "$said" ] || cat "$said" >&2 ;;
esac
"#;

    /// The machine's install ID, and its drive's file system.
    const ID: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
    const LOCAL: &str = r#""kind":"local","uuid":"0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b""#;
    const REST: &str = r#""kind":"rest","url":"rest:http://nas/r""#;

    /// 2026-12-20T00:00:00Z, the time at the first look of each `prune`.
    const NOW: i64 = 1_797_724_800;

    /// Snapshots: each its ID, the ID it was first saved with, its age in
    /// days, its host, and its tags, with a `+` between two.
    const THREE: &str = "1 1 3 h x, 2 2 2 h x, 3 3 1 h x";

    /// No call fails.
    const NONE: &str = "0 0 -";

    /// A machine set up, its folder on the drive AT: `SCRIPT` and its files,
    /// and the state.
    struct Bench {
        drive: TempDir,
        at: PathBuf,
        paths: Paths,
        /// The drive's free room each time it is asked, the last one first.
        rooms: RefCell<Vec<Option<u64>>>,
    }

    /// WHAT noted in the journal in AT; it can fail as the script's calls do.
    fn note(at: &Path, what: &str) -> Result<(), String> {
        let mut call = Command::new(at.join("rustic-bko"));
        let passed = call.arg(what).output().unwrap().status.success();
        passed.then_some(()).ok_or(format!("no {what}"))
    }

    type Say<'a> = &'a mut dyn FnMut(&str);

    /// A function that a prune has no use for.
    macro_rules! not_asked {
        ($($function:tt)*) => { $($function)* { unreachable!() } };
    }

    impl Host for Bench {
        fn paths(&self) -> &Paths {
            &self.paths
        }
        fn start(&mut self, how: Start, _: Say<'_>) -> Result<(), Stop> {
            note(&self.at, &format!("start {how:?}"))
                .map_err(|e| Stop::new(Exit::Deferred, "busy", e))
        }
        fn open_bundle(&mut self, _: Say<'_>) -> Result<Programs, Stop> {
            note(&self.at, "bundle").map_err(|e| Stop::new(Exit::Failed, "bundle", e))?;
            let program = self.at.join("rustic-bko");
            Ok(Programs {
                holt: (&program).into(),
                rustic: program.into(),
                backup: None,
                dir: PathBuf::new(),
            })
        }
        fn mount_target(
            &mut self,
            _: &str,
            dry: bool,
            _: Say<'_>,
        ) -> Result<Option<PathBuf>, Stop> {
            let mounted = note(&self.at, &format!("mount, dry {dry}")).is_ok();
            Ok(mounted.then(|| self.drive.path().into()))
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
        fn target_room(&self) -> Option<TargetRoom> {
            note(&self.at, "room").unwrap();
            let free = self.rooms.borrow_mut().pop()??;
            Some(TargetRoom {
                size: 64 << 30,
                free,
            })
        }
        fn host_facts(&self) -> Value {
            note(&self.at, "facts").unwrap();
            let facts = fs::read_to_string(self.at.join("facts")).unwrap();
            bko_holt::json::parse(&facts).unwrap()
        }
        fn stop_flag(&self) -> Option<&'static AtomicBool> {
            None
        }
        /// A second later at each look.
        fn now(&self) -> i64 {
            note(&self.at, "now").unwrap();
            let calls = fs::read_to_string(self.at.join("calls")).unwrap();
            NOW - 1 + i64::try_from(calls.matches("> now\n").count()).unwrap()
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

    /// What a prune says: UNUSED, DUE and YOUNG, as `PruneSaid` has them.
    fn sizes(unused: &str, due: &str, young: &str) -> String {
        format!(
            "[INFO] total prune: 2 packs, {unused}
[INFO] - complete deletion: 1 packs, {due}
[INFO] - keep marked: 1 packs, {young}\n"
        )
    }

    impl Bench {
        /// The repository on TARGET with SNAPS, this tool's; the keep
        /// policy keeps the newest day's.
        fn new(target: &str, snaps: &str) -> Self {
            // autorewritten
            let drive = TempDir::new("bkob-prune");
            let store = Store::open(drive.path(), "2026-12-16T00:00:00Z").unwrap();
            let machine = store.machine(&InstallId::parse(ID).unwrap()).unwrap();
            let at = machine.path().to_path_buf();
            let mut paths = Paths::system();
            (paths.state, paths.work) = (at.join("state"), at.join("work"));
            paths.cache = at.join("cache/rustic");
            let rooms = RefCell::new(vec![Some(3 << 30), Some(1 << 30)]);
            let b = Bench {
                drive,
                at,
                paths,
                rooms,
            };
            let line = |snap: &str| {
                let part: Vec<&str> = snap.split(' ').collect();
                let [id, first, age, host, tags] = part[..] else {
                    panic!("{snap}")
                };
                let tags = tags.replace('+', "\",\"");
                let time = rfc3339((NOW - age.parse::<i64>().unwrap() * 86_400).unsigned_abs());
                format!(
                    r#"{{"id":"{id:0>64}","original":"{first:0>64}","hostname":"{host}","time":"{time}","tree":"t{first}","tags":["{tags}","bko-backup"]}}"#
                )
            };
            let lines: Vec<String> = snaps.split_terminator(", ").map(line).collect();
            b.put("snaps", &(lines.join("\n") + "\n"));
            b.put("repo/data/ab/pack", "");
            let repo = "c".repeat(64);
            b.put("config", &format!(r#"{{"id":"{repo}","version":2}}"#));
            b.put(
                "system",
                &format!(r#"{{"format":"backotter-system","machine":{{"install_id":"{ID}","dmi":{{"system_uuid":"A"}}}}}}"#),
            );
            b.put("facts", r#"{"host":{"hostname":"h"}}"#);
            b.keep(target, 1);
            b.put("state/install-id", ID);
            b.put("state/password", "pw");
            b.put("why", "[ERROR] no\n");
            b.put("rustic-bko", SCRIPT);
            executable(b.at.join("rustic-bko"));
            b
        }

        /// The file NAME in the machine's folder with TEXT, closed to others.
        fn put(&self, name: &str, text: &str) {
            let file = self.at.join(name);
            let dir = file.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        }

        /// config.json, its keep policy the newest DAYS days.
        fn keep(&self, target: &str, days: u32) {
            let repo = "c".repeat(64);
            let config = format!(
                r#"{{"format":"bko-backup-config","schema":1,"asked_all":true,"disks":["D"],"repository_id":"{repo}","target":{{{target}}},
                    "keep":{{"daily":{days},"weekly":0,"monthly":0,"prune_days":7}}}}"#
            );
            self.put("state/config.json", &config);
        }

        /// `prune`, DRY or not, when the call FAILS fails (`fails`): all that
        /// it called (`> `) and said, in order, and how it ended.  An ID is
        /// cut to its last 4 digits.
        fn run(&mut self, dry: bool, fails: &str) -> String {
            // autorewritten
            self.put("fails", fails);
            self.put("calls", "");
            let calls = self.at.join("calls");
            let mut rep = Report::default();
            let log = fs::File::options().append(true).open(&calls).unwrap();
            rep.log_to(log, self.at.clone());
            let end = match prune(self, dry, &mut rep) {
                Ok(()) => "Ok".to_string(),
                Err(e) => format!("{:?} {}: {}", e.exit, e.code, e.text),
            };
            // All else is said, and not kept for a result.
            let kept = |l: &String| !l.starts_with("new hardware");
            assert!(!rep.said.iter().any(kept), "{:?}", rep.said);
            let journal = fs::read_to_string(&calls).unwrap();
            // What is said has the time before it.
            let line = |l: &str| match l.strip_prefix("> ") {
                Some(_) => l.to_string(),
                None => l.split_once(' ').unwrap().1.to_string(),
            };
            let mut lines: Vec<String> = journal.lines().map(line).collect();
            lines.push(end);
            let text = lines.join("\n").replace(&"0".repeat(60), "");
            text.replace(self.at.to_str().unwrap(), "AT")
        }

        /// `run`, from where the repository is open.
        fn opened(&mut self, dry: bool, fails: &str) -> String {
            let all = self.run(dry, fails);
            all[all.find("> facts").expect(&all)..].to_string()
        }

        /// `opened`, not dry, in short: the first word of each call, how it
        /// ended, and the snapshots there are then.
        fn stop(&mut self, fails: &str) -> String {
            // autorewritten
            let all = self.opened(false, fails);
            let calls = all.lines().filter_map(|l| l.strip_prefix("> "));
            let words = calls.map(|c| c.trim_start_matches("cached ").split(' ').next().unwrap());
            let words: Vec<&str> = words.collect();
            let snaps = fs::read_to_string(self.at.join("snaps")).unwrap();
            let ids = snaps.lines().map(|l| l[67..71].to_string());
            let ids: Vec<String> = ids.collect();
            let end = all.lines().last().unwrap();
            format!("{}\n{end}\nleft: {}\n", words.join(" "), ids.join(" "))
        }

        /// The names in backups.txt, which tell the day.
        fn listed(&self) -> Vec<String> {
            let text = fs::read_to_string(self.at.join("backups.txt")).unwrap_or_default();
            let rows = text.lines().filter(|l| l.starts_with("bko"));
            rows.map(|l| l[..9].to_string()).collect()
        }
    }

    /// Each call and line of a prune on a drive: what a failed backup left
    /// goes first, then a read owed is done; a prune, the old snapshots, and
    /// once those are off the drive a prune for what only they used.  5 is 4
    /// again and 6 is 2, as a tag change that was cut short leaves them; and
    /// 1 has a new ID once its read is done.
    #[test]
    fn step_by_step() {
        // autorewritten
        let snaps = "1 1 5 h bko-read-owed, 2 2 4 h partial:1, 3 3 1 h x, 4 4 3 other partial:1, 5 4 3 other bko-unchecked, 6 2 4 h bko-unchecked";
        let mut b = Bench::new(LOCAL, snaps);
        b.put("state/read-all", "");
        let half = format!("repo/data/ab/{}-tmp-", "d".repeat(64));
        b.put(&half, "");
        assert_eq!(
            b.opened(false, NONE),
            "> facts
> now
> room
removed 1 file(s) a failed backup left half written
> fresh
> list packs
a whole read is owed (the state's read-all is set): the whole repository is read
> snapshots --json
> fresh
> check --read-data 0001 0002 0004 0003
> snapshots --json
> tag --remove=bko-read-owed 0001
> snapshots --json
the whole read passed
> snapshots --json
> cached prune --max-repack=0 --instant-delete
> now
forget: snapshot 001a (2026-12-15T00:00:00Z, checked, out of the keep policy)
forget: snapshot 0002 (2026-12-16T00:00:00Z, checked, out of the keep policy)
forget: snapshot 0006 (2026-12-16T00:00:00Z, left over by a tag change that was cut short: \
snapshot 0002 is the same backup)
> cached forget 001a 0002 0006
forgot 3 snapshot(s); 2 kept
> sync
> cached prune --max-repack=0 --instant-delete
> cached snapshots --json
> sync
> now
> room
> now
freed 2 GiB: 3 GiB free of 64 GiB on the backup drive; no smaller keep policy drops more
Ok"
        );
        assert_eq!(b.listed(), ["bko261217", "bko261217", "bko261219"]);
        assert!(!b.at.join(half).exists() && !b.at.join("state/read-all").exists());
        let pruned = fs::read_to_string(b.at.join("state/pruned")).unwrap();
        // (The fourth look: the store had the first.)
        assert!(pruned.contains(r#""at": 1797724803"#), "{pruned}");
        assert!(pruned.contains(&"c".repeat(64)), "{pruned}");
    }

    /// Where each failure stops it, what is dropped by then, and what it says.
    #[test]
    fn what_stops_it() {
        // autorewritten
        let stop = |snaps, fails, file: &str, text| {
            let mut b = Bench::new(LOCAL, snaps);
            b.put(file, text);
            b.stop(fails)
        };
        // (A file that nothing reads.)
        let failing = |fails| stop(THREE, fails, "state/x", "");
        let owed = "1 1 3 h x, 2 2 2 h x, 3 3 1 h bko-read-owed";
        let damaged = "1 1 3 h x, 2 2 2 h bko-damaged+bko-read-owed, 3 3 1 h x, 4 2 2 h bko-damaged+bko-unchecked";
        let bad = "[ERROR] error checking pack dddddddd : Hash mismatch\n";
        let lost = "[ERROR] Blob ID ab is missing in index files\n";
        let stops = [
            failing("1 9 fresh"),
            stop(owed, NONE, "found", bad),
            failing("2 9 snapshots"),
            failing("1 9 prune"),
            failing("1 130 prune"),
            stop(THREE, "1 9 prune", "why", "error: write (os error 28)\n"),
            stop(damaged, "1 9 prune", "why", lost),
            stop(THREE, NONE, "repo/locks/L", ""),
            failing("1 9 forget"),
            failing("1 130 forget"),
            failing("1 9 sync"),
            failing("2 9 prune"),
            stop(damaged, "2 9 prune", "why", lost),
            stop(THREE, NONE, "restic", ""),
            failing("2 9 sync"),
        ];
        assert_eq!(
            stops.concat(),
            "facts now room fresh
Failed sync_failed: rustic-bko check: the backup drive can't be synced: no fresh
left: 0001 0002 0003
facts now room fresh list snapshots fresh check list list
Damaged damaged: repository damaged: the whole read found pack(s) dddddddd failing their read; \
later runs refuse until `bko-backup check --repair`
left: 0001 0002 0003
facts now room fresh snapshots
Failed snapshots: rustic-bko snapshots exited 9: [ERROR] no
left: 0001 0002 0003
facts now room fresh snapshots prune
Failed prune_failed: the prune failed (rustic-bko prune exited 9: [ERROR] no): no snapshot was \
dropped
left: 0001 0002 0003
facts now room fresh snapshots prune
Failed interrupted: stopped by a signal: prune: rustic-bko prune exited 130: [ERROR] no
left: 0001 0002 0003
facts now room fresh snapshots prune
Failed prune_failed: the prune failed (rustic-bko prune exited 9: no room left on the backup \
drive or server (error: write (os error 28))): no snapshot was dropped; its new index comes first \
and has no room: delete something else there, then run `bko-backup prune` again
left: 0001 0002 0003
facts now room fresh list snapshots fresh check snapshots tag snapshots snapshots prune
Failed prune_failed: the prune failed (rustic-bko prune exited 9: [ERROR] Blob ID ab is missing \
in index files): no snapshot was dropped; no prune can pass while these bko-damaged snapshot(s) \
are kept and their lost blobs missing: 0004, 002a; forgetting them is the user's call
left: 0001 002a 0003 0004
facts now room fresh snapshots
Deferred busy: a restic is at work in the repository (its lock L), so nothing is deleted now: no \
snapshot was dropped
left: 0001 0002 0003
facts now room fresh snapshots prune now forget snapshots
Failed forget_failed: the forget failed (rustic-bko forget exited 9: [ERROR] no): 0 of 2 \
snapshot(s) dropped, their room not won back yet: run `bko-backup prune` again
left: 0001 0002 0003
facts now room fresh snapshots prune now forget snapshots
Failed interrupted: stopped by a signal: forget: rustic-bko forget exited 130: [ERROR] no
left: 0001 0002 0003
facts now room fresh snapshots prune now forget sync snapshots
Failed sync_failed: no sync: 2 of 2 snapshot(s) dropped, their room not won back yet: run \
`bko-backup prune` again
left: 0003
facts now room fresh snapshots prune now forget sync prune snapshots
Failed prune_failed: the prune failed (rustic-bko prune exited 9: [ERROR] no): 2 of 2 snapshot(s) \
dropped, their room not won back yet: run `bko-backup prune` again
left: 0003
facts now room fresh list snapshots fresh check snapshots tag snapshots snapshots prune now \
forget sync prune snapshots
Failed prune_failed: the prune failed (rustic-bko prune exited 9: [ERROR] Blob ID ab is missing \
in index files): 2 of 2 snapshot(s) dropped, their room not won back yet: run `bko-backup prune` \
again; no prune can pass while these bko-damaged snapshot(s) are kept and their lost blobs \
missing: 002a; forgetting them is the user's call
left: 002a 0003
facts now room fresh snapshots prune now forget sync snapshots
Deferred busy: a restic is at work in the repository (its lock restic), so nothing is deleted \
now: 2 of 2 snapshot(s) dropped, their room not won back yet: run `bko-backup prune` again
left: 0003
facts now room fresh snapshots prune now forget sync prune snapshots sync
Failed sync_failed: no sync: what was dropped and freed may not be so on it
left: 0003
"
        );
    }

    #[test]
    fn locks_that_cant_be_looked_at() {
        // autorewritten
        let mut b = Bench::new(LOCAL, THREE);
        symlink("data", b.at.join("repo/locks")).unwrap();
        assert_eq!(
            b.stop(NONE),
            "facts now room fresh snapshots
Failed store: AT/repo/locks is a symbolic link
left: 0001 0002 0003
"
        );
    }

    /// 50 snapshots a call; one that fails says how many are gone, and
    /// backups.txt is written all the same.
    #[test]
    fn many_snapshots() {
        // autorewritten
        let snaps: Vec<String> = (10..63).map(|n| format!("{n} {n} {n} h x")).collect();
        let mut b = Bench::new(LOCAL, &snaps.join(", "));
        let said = b.stop("2 9 forget");
        assert_eq!(
            said,
            "facts now room fresh snapshots prune now forget forget snapshots
Failed forget_failed: the forget failed (rustic-bko forget exited 9: [ERROR] no): 50 of 52 \
snapshot(s) dropped, their room not won back yet: run `bko-backup prune` again
left: 0010 0011 0012
"
        );
        assert_eq!(b.listed().len(), 3);
        let said = b.opened(false, NONE);
        assert!(said.contains("\nforgot 2 snapshot(s); 1 kept\n"), "{said}");
    }

    /// What fails and stops nothing.
    #[test]
    fn what_is_only_said() {
        // autorewritten
        let mut b = Bench::new(LOCAL, THREE);
        fs::create_dir(b.at.join("backups.txt")).unwrap();
        fs::create_dir(b.at.join("state/pruned")).unwrap();
        symlink("ab", b.at.join("repo/data/ac")).unwrap();
        let said = b.opened(false, NONE);
        let lines = said.lines().filter(|l| !l.starts_with('>'));
        let lines: Vec<&str> = lines.collect();
        assert_eq!(
            lines.join("\n"),
            "half-written files stay: AT/repo/data/ac is a symbolic link
forget: snapshot 0001 (2026-12-17T00:00:00Z, checked, out of the keep policy)
forget: snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
forgot 2 snapshot(s); 1 kept
backups.txt not written: can't write AT/backups.txt: Is a directory (os error 21)
the state's pruned couldn't be written (can't write AT/state/pruned: Is a directory (os error \
21)): the next run may prune again
freed 2 GiB: 3 GiB free of 64 GiB on the backup drive; no smaller keep policy drops more
Ok"
        );
        let mut b = Bench::new(LOCAL, THREE);
        let said = b.opened(false, "3 9 snapshots");
        let line = "\nbackups.txt not written: rustic-bko snapshots exited 9: [ERROR] no\n";
        assert!(said.contains(line) && said.ends_with("\nOk"), "{said}");
        assert_eq!(b.listed(), [""; 0]);
    }

    #[test]
    fn nothing_to_drop() {
        // autorewritten
        let mut b = Bench::new(LOCAL, THREE);
        b.keep(LOCAL, 3);
        assert_eq!(
            b.opened(false, NONE),
            "> facts
> now
> room
> fresh
> snapshots --json
> cached prune --max-repack=0 --instant-delete
> now
nothing falls out of the keep policy (daily 3, weekly 0, monthly 0)
> sync
> now
> room
> now
freed 2 GiB: 3 GiB free of 64 GiB on the backup drive; a smaller `keep` in AT/state/config.json \
drops up to 2 more snapshot(s)
Ok"
        );
        assert!(!b.at.join("backups.txt").exists());
        // On TARGET with the room BEFORE and AFTER: the last line, and how often
        // the room was asked.  (2 can go only once its read is done.)
        let won = |target, before, after| {
            let mut b = Bench::new(target, "2 2 2 h bko-read-owed, 3 3 1 h x");
            b.keep(target, 2);
            b.put("prune1", &sizes("3 KiB", "2 KiB", "1 KiB"));
            b.rooms = RefCell::new(vec![after, before]);
            let said = b.opened(false, NONE);
            let last = said.lines().rev().nth(1).unwrap();
            format!("{last} ({})\n", said.matches("> room\n").count())
        };
        let said = [
            won(LOCAL, Some(2048), Some(1024)),
            won(LOCAL, None, Some(1024)),
            won(LOCAL, Some(1024), None),
            won(REST, Some(1024), Some(2048)),
        ];
        let more = "; a smaller `keep` in AT/state/config.json drops up to 1 more snapshot(s)";
        assert_eq!(
            said.concat().replace(more, ""),
            "freed 0 B: 1 KiB free of 64 GiB on the backup drive (2)
freed what no snapshot uses (2)
freed what no snapshot uses (2)
deleted 2 KiB an earlier prune marked; marked 4 KiB: `bko-backup prune` 23 hours from now \
deletes it (1)
"
        );
    }

    /// A REST server's packs are marked only, at each prune.
    #[test]
    fn a_rest_server() {
        // autorewritten
        let mut b = Bench::new(REST, THREE);
        b.put("prune1", &sizes("3 KiB", "2 KiB", "1 KiB"));
        b.put("prune2", &sizes("6 KiB", "0 B", "5 KiB"));
        assert_eq!(
            b.opened(false, NONE),
            "> facts
> now
> room
> snapshots --json
> cached prune --max-repack=0
> now
forget: snapshot 0001 (2026-12-17T00:00:00Z, checked, out of the keep policy)
forget: snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
> cached forget 0001 0002
forgot 2 snapshot(s); 1 kept
> sync
> cached prune --max-repack=0
> sync
> now
> now
deleted 2 KiB an earlier prune marked; marked 11 KiB: `bko-backup prune` 23 hours from now \
deletes it; no smaller keep policy drops more
Ok"
        );
        assert!(b.at.join("state/pruned").exists() && !b.at.join("backups.txt").exists());
    }

    #[test]
    fn what_was_marked() {
        // autorewritten
        let said = |unused, due, young, idle| {
            Some(PruneSaid {
                unused,
                due,
                young,
                idle,
            })
        };
        let wait = |size| format!("marked {size}: `bko-backup prune` 23 hours from now deletes it");
        for (prunes, want) in [
            (vec![], "nothing to free".to_string()),
            (vec![None], "nothing to free".into()),
            (vec![said(0, 0, 0, false)], "nothing to free".into()),
            (vec![said(1, 0, 2, false)], wait("3 B")),
            // It wrote no index, so it marked nothing.
            (vec![said(1, 0, 2, true)], wait("2 B")),
            // What is deleted adds up; what waits is as the last one has it.
            (
                vec![said(9, 1, 9, false), said(0, 2, 0, false)],
                "deleted 3 B an earlier prune marked".into(),
            ),
            (
                vec![said(9, 1, 0, false), None],
                "deleted 1 B an earlier prune marked".into(),
            ),
            (
                vec![None, said(4, 5, 0, false)],
                format!("deleted 5 B an earlier prune marked; {}", wait("4 B")),
            ),
        ] {
            assert_eq!(marked(&prunes), want, "{prunes:?}");
        }
    }

    /// A dry run tells, and leaves all as it is: a half-written file, a read
    /// owed, a restic at work.
    #[test]
    fn a_dry_run() {
        // autorewritten
        // 1 is 30 days old at the first look: its hardware counts still.
        let mut b = Bench::new(LOCAL, "1 1 30 h x, 2 2 2 h x, 3 3 1 h x");
        b.put("prune1", &sizes("3 KiB", "2 KiB", "1 KiB"));
        b.put("state/read-all", "");
        b.put("repo/locks/L", "");
        let half = format!("repo/data/ab/{}-tmp-", "d".repeat(64));
        b.put(&half, "");
        // The newest backup is another hardware's.
        b.put(
            "facts",
            r#"{"host":{"hostname":"h","dmi":{"product_uuid":"B"}}}"#,
        );
        assert_eq!(
            b.run(true, NONE),
            "> start Check
> bundle
> mount, dry true
rustic-bko: rustic-bko --add-file
repository AT/repo (cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc)
> snapshots --json
> dump 0003:/.bko-holt/system.json
> facts
> now
> dump 0002:/.bko-holt/system.json
> dump 0001:/.bko-holt/system.json
new hardware under this install ID (the newest backup's DMI UUID isn't this machine's B): taken \
as this machine replaced
> now
the state's read-all or read-packs is set: the read owed comes first
would forget snapshot 0001 (2026-11-20T00:00:00Z, checked, out of the keep policy)
would forget snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
> prune --max-repack=0 --instant-delete --dry-run
would free about 6 KiB that no snapshot uses, and what only the snapshots above use; no smaller \
keep policy drops more
Ok"
        );
        assert!(b.at.join(half).exists() && b.at.join("state/read-all").exists());
        assert!(!b.at.join("state/pruned").exists() && !b.at.join("backups.txt").exists());

        // Its last lines on TARGET with SNAPS, when the prune says SAID.
        let last = |target, snaps, said: &str, fails| {
            let mut b = Bench::new(target, snaps);
            b.put("prune1", said);
            b.put("why", "error: write (os error 28)\n");
            let all = b.opened(true, fails);
            all.split_once("> now\n> now\n").unwrap().1.to_string() + "\n"
        };
        let some = sizes("3 KiB", "2 KiB", "1 KiB");
        let told = [
            last(REST, THREE, &some, NONE),
            last(REST, "1 1 1 h bko-read-owed", "", NONE),
            last(LOCAL, "1 1 1 other x", &some, NONE),
            last(LOCAL, THREE, "", NONE),
            last(LOCAL, THREE, "", "1 9 prune"),
        ];
        assert_eq!(
            told.concat(),
            "would forget snapshot 0001 (2026-12-17T00:00:00Z, checked, out of the keep policy)
would forget snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
> prune --max-repack=0 --dry-run
would delete about 2 KiB that an earlier prune marked, and mark about 3 KiB that no snapshot \
uses, and what only the snapshots above use; no smaller keep policy drops more
Ok
a snapshot carries bko-read-owed: the read owed comes first
would forget nothing
> prune --max-repack=0 --dry-run
would free what no snapshot uses; no smaller keep policy drops more
Ok
the group has no checked snapshot
would forget nothing
> prune --max-repack=0 --instant-delete --dry-run
would free about 6 KiB that no snapshot uses; no smaller keep policy drops more
Ok
would forget snapshot 0001 (2026-12-17T00:00:00Z, checked, out of the keep policy)
would forget snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
> prune --max-repack=0 --instant-delete --dry-run
would free what no snapshot uses, and what only the snapshots above use; no smaller keep policy \
drops more
Ok
would forget snapshot 0001 (2026-12-17T00:00:00Z, checked, out of the keep policy)
would forget snapshot 0002 (2026-12-18T00:00:00Z, checked, out of the keep policy)
> prune --max-repack=0 --instant-delete --dry-run
Failed prune_failed: the prune failed (rustic-bko prune exited 9: no room left on the backup \
drive or server (error: write (os error 28))): nothing would be dropped; its new index comes \
first and has no room: delete something else there, then run `bko-backup prune` again
"
        );
        let mut b = Bench::new(LOCAL, THREE);
        fs::create_dir(b.at.join("state/read-all")).unwrap();
        assert_eq!(
            b.opened(true, NONE),
            "> facts
> now
> now
Failed state: AT/state/read-all isn't a plain file"
        );
    }

    /// Nothing is opened before the lock is had, and nothing done in a
    /// repository marked damaged.
    #[test]
    fn before_the_repository_is_open() {
        // autorewritten
        let mut b = Bench::new(LOCAL, THREE);
        let ended = [
            b.run(false, "1 9 start"),
            b.run(false, "1 9 bundle"),
            b.run(true, "1 9 mount"),
        ];
        assert_eq!(
            ended.join("\n"),
            "> start Check
Deferred busy: no start Check
> start Check
> bundle
Failed bundle: no bundle
> start Check
> bundle
> mount, dry true
Deferred target_absent: the backup drive (file system UUID 0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b) \
isn't plugged in, or is locked; the timer tries again"
        );
        b.put(
            "state/damaged",
            &format!(r#"{{"repository_id": "{}"}}"#, "c".repeat(64)),
        );
        let said = b.run(false, NONE);
        assert!(
            said.contains("\nDamaged damaged: ") && !said.contains("prune -"),
            "{said}"
        );
    }
}
