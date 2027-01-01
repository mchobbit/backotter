//! The run's decisions (docs/design/bko-backup.md, "Run sequence"), apart
//! from doing them, so each is a unit test: what a probe of the repository
//! means, the install-ID check, the LUKS keyslot rule, the read-back's read,
//! the owed read, what a check's findings mean, the tag changes of a pass,
//! and the exit status.

use crate::exit::{Exit, Stop};
use crate::installid::InstallId;
use crate::rustic::{Checked, Probe, ReadData, RepoConfig, Snapshot, TagChange, UNCHECKED};
use crate::system;
use bko_holt::json::Value;

/// The tag on the group's newest checked snapshot while a read of the packs
/// a prune or a repair wrote is owed (Run step 14; approved by the user
/// 2026-12-16).
pub const READ_OWED: &str = "bko-read-owed";

/// The tag `check --repair` puts on a snapshot whose blobs a damaged pack
/// took with it (open question 19), beside `bko-unchecked`.  Run step 14
/// forgets such a snapshot of this tool's, of the run's group, once the
/// run's own is checked (a checked one made after it), on a run whose
/// prune is due and not blocked, while it is still missing blobs.
pub const DAMAGED_TAG: &str = "bko-damaged";

/// The tag on every snapshot this tool saves (Run step 9): step 14's keep
/// policy counts and forgets these alone, never another tool's in the
/// same repository (bko-stick-backup's, which writes the same layout).
pub const OWN_TAG: &str = "bko-backup";

/// The group's newest checked snapshot (Run step 11's C): of HOST, no
/// label (the run's `--group-by host,label` group), without
/// `bko-unchecked` or `bko-damaged`, and not EXCEPT (the run's own); each
/// backup once (`leftovers`).
pub fn newest_checked<'a>(
    snaps: &'a [Snapshot],
    host: &str,
    except: Option<&str>,
) -> Option<&'a Snapshot> {
    // autorewritten
    // The left-over copies go first: one whose standing copy is damaged
    // isn't a checked backup.
    each_once(snaps)
        .into_iter()
        .filter(|s| s.hostname == host && s.label.is_empty())
        .filter(|s| !s.has_tag(UNCHECKED) && !s.has_tag(DAMAGED_TAG))
        .filter(|s| Some(s.id.as_str()) != except)
        .max_by_key(|s| (s.utc, &s.id))
}

/// What the group's checked backups carry on to the next one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Carried {
    /// The largest `sequence` of those read.
    pub sequence: Option<u64>,
    /// Their `layouts_since`; None as well when one that couldn't be read
    /// may have an earlier one.
    pub since: Option<String>,
    /// Those whose system.json couldn't be read: ID, why.
    pub unread: Vec<(String, String)>,
}

/// The newest checked backup's system.json (READ gives a snapshot's, None
/// when it has none), for `sequence` and `layouts_since`.  Unless the
/// state has a `layouts_since` (KNOWN), those before it are read too until
/// one says it: each carries it on, but for the first of all and one made
/// while it couldn't be read.
pub fn carried(
    snaps: &[Snapshot],
    host: &str,
    known: bool,
    read: &mut dyn FnMut(&Snapshot) -> Result<Option<Value>, String>,
) -> Carried {
    // autorewritten
    let mut out = Carried::default();
    let mut times = Vec::new();
    let mut said = false;
    let mut rest = snaps.to_vec();
    // (No limit: stopping before one that can't be read would make up a time.)
    while let Some(s) = newest_checked(&rest, host, None).cloned() {
        match read(&s) {
            Ok(Some(doc)) => {
                out.sequence = out.sequence.max(system::sequence_of(&doc));
                // The one it says, else the snapshot's own time.
                times.push(system::snapshot_since(Some(&doc), Some(&s)));
                said = doc
                    .get_str(bko_holt::stick::LAYOUTS_SINCE_KEY)
                    .and_then(system::stamp)
                    .is_some();
            }
            Ok(None) => break,
            Err(why) => out.unread.push((s.id.clone(), why)),
        }
        if known || said {
            break;
        }
        // Every copy of this backup, not S alone.
        rest.retain(|o| o.first_id() != s.first_id());
    }
    if said || out.unread.is_empty() {
        out.since = system::earliest(times);
    }
    out
}

/// Whether T is a tag this tool changes on a saved snapshot.
fn state_tag(t: &str) -> bool {
    [UNCHECKED, DAMAGED_TAG, READ_OWED].contains(&t)
        || t.starts_with("partial:")
        || t.starts_with("inconsistent:")
}

/// The tags of S that no tag change touches, sorted: their order says
/// nothing.
fn lasting_tags(s: &Snapshot) -> Vec<&str> {
    let mut tags: Vec<&str> = s.tags.iter().map(String::as_str).collect();
    tags.retain(|t| !state_tag(t));
    tags.sort_unstable();
    tags
}

/// Whether A and B are one backup saved twice: the same first ID and the
/// same tree (a known one), alike but for the tags this tool changes.
fn same_backup(a: &Snapshot, b: &Snapshot) -> bool {
    a.utc == b.utc
        && a.first_id() == b.first_id()
        && !a.tree.is_empty()
        && a.tree == b.tree
        && a.hostname == b.hostname
        && a.label == b.label
        && a.paths == b.paths
        && lasting_tags(a) == lasting_tags(b)
}

/// The copies left over in SNAPS by a tag change that was cut short, each
/// with the copy of its backup that stands.  rustic-bko saves a snapshot
/// anew with its new tags, then deletes the old one: a power cut (or a
/// kill) between the two leaves both.  The one that stands has the later
/// tags, as far as they tell: `bko-damaged` never comes off, `bko-unchecked`
/// goes on only with it, `partial:N` and `inconsistent:WHAT` only go on;
/// `bko-read-owed` does both, and on means a read too many, never one too
/// few.
pub fn leftovers(snaps: &[Snapshot]) -> Vec<(&Snapshot, &Snapshot)> {
    // autorewritten
    // The greatest stands; the ID only settles a tie.
    let rank = |s: &Snapshot| {
        (
            s.has_tag(DAMAGED_TAG),
            !s.has_tag(UNCHECKED),
            s.has_tag(READ_OWED),
            s.tags.len(),
        )
    };
    snaps
        .iter()
        .filter_map(|s| {
            let stands = snaps
                .iter()
                .filter(|o| same_backup(s, o))
                .max_by(|a, b| (rank(a), &a.id).cmp(&(rank(b), &b.id)))?;
            (stands.id != s.id).then_some((s, stands))
        })
        .collect()
}

/// SNAPS less its `leftovers`: each backup once.
pub fn each_once(snaps: &[Snapshot]) -> Vec<&Snapshot> {
    let left = leftovers(snaps);
    snaps
        .iter()
        .filter(|s| !left.iter().any(|(l, _)| l.id == s.id))
        .collect()
}

/// The ISO weekday (1 Monday to 7 Sunday) of SECS since 1970, UTC: Run
/// step 11's N of `--read-data-subset N/7` while the state records none
/// (`owed::next_share`).
pub fn iso_weekday(secs: i64) -> u32 {
    let days = secs.div_euclid(86_400);
    // Day 0, 1970-01-01, was a Thursday: 3 days after a Monday.
    let since_monday = (days + 3).rem_euclid(7);
    u32::try_from(since_monday + 1).unwrap_or(1)
}

/// Run step 11's read of the new snapshot: with a checked snapshot C in
/// its group, the packs it adds over C in full and of the rest those
/// `SHARE/7` chooses; with none, all of it (open question 4).
pub fn read_plan(c: Option<&str>, share: u32) -> ReadData {
    // autorewritten
    // DECISION(read-back-share): after each backup, its new packs and a seventh of the older ones
    // are read back. Alternative: read all, or only the new ones. User, 2026-12-14.
    match c {
        Some(parent) => ReadData::New {
            parent: parent.to_string(),
            n: share.clamp(1, 7),
            m: 7,
        },
        None => ReadData::All,
    }
}

/// The tag changes a passed read-back makes (Run step 12), in order:
/// `partial:N` added when N files couldn't be read, then `bko-unchecked`
/// removed (rustic-bko can't add and remove in one call).
pub fn pass_tags(partial: usize) -> Vec<TagChange> {
    let mut changes = Vec::new();
    if partial > 0 {
        changes.push(TagChange::Add(vec![format!("partial:{partial}")]));
    }
    changes.push(TagChange::Remove(vec![UNCHECKED.to_string()]));
    changes
}

/// What a read the state or the repository says is owed comes to (Run
/// step 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owed {
    /// No snapshot carries `bko-read-owed`: nothing is owed.  STALE: the
    /// state's `read-all` or `read-packs` is there, and is removed.
    Nothing { stale: bool },
    /// The packs IDS read in full, the trees of TAGGED checked
    /// (`check_packs`).
    Packs {
        ids: Vec<String>,
        tagged: Vec<String>,
    },
    /// The whole repository read (WHY), in place of the snapshot's own
    /// check.
    All { tagged: Vec<String>, why: String },
}

/// The pack IDs of a `read-packs` file (TEXT): whole IDs separated by
/// white space, at least one; None when it isn't such a list.
pub fn read_packs_ids(text: &str) -> Option<Vec<String>> {
    let ids: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let whole = |id: &String| crate::rustic::parse::is_id(id);
    (!ids.is_empty() && ids.iter().all(whole)).then_some(ids)
}

/// Run step 11's owed read: SNAPS the repository's snapshots, `READ_ALL` and
/// `READ_PACKS` the state's files, PACKS `list packs`.  Owed while a snapshot
/// carries `bko-read-owed`, whatever the state says; then the named packs
/// only when `read-all` isn't set and `read-packs` parses and names only
/// packs the repository has; else the whole read (more read, never less).
pub fn owed(
    snaps: &[Snapshot],
    read_all: bool,
    read_packs: Option<&str>,
    packs: &[String],
) -> Owed {
    // autorewritten
    let tagged: Vec<String> = snaps
        .iter()
        .filter(|s| s.has_tag(READ_OWED))
        .map(|s| s.id.clone())
        .collect();
    if tagged.is_empty() {
        return Owed::Nothing {
            stale: read_all || read_packs.is_some(),
        };
    }
    match packs_owed(read_all, read_packs, packs) {
        Ok(ids) => Owed::Packs { ids, tagged },
        Err(why) => Owed::All { tagged, why },
    }
}

/// The packs an owed read can be kept to (arguments as `owed`'s), or why it
/// takes the whole repository.
fn packs_owed(
    read_all: bool,
    read_packs: Option<&str>,
    packs: &[String],
) -> Result<Vec<String>, String> {
    // autorewritten
    if read_all {
        return Err("the state's read-all is set".into());
    }
    let text = read_packs.ok_or("the state has no read-packs")?;
    let ids =
        read_packs_ids(text).ok_or("the state's read-packs isn't a list of whole pack IDs")?;
    match ids.iter().find(|id| !packs.contains(id)) {
        Some(gone) => Err(format!(
            "the state's read-packs names pack {gone}, which the repository no longer has"
        )),
        None => Ok(ids),
    }
}

/// What a check found, as the run takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// Packs whose data is lost or damaged (as the check names them,
    /// often by their first 8 hex digits): Run step 13.
    Damaged(Vec<String>),
    /// Named packs the index hasn't (`check_packs`): no damage, but the
    /// named read didn't happen; a whole read is owed instead.
    NotIndexed(Vec<String>),
    /// Anything else it found: the run fails (exit 1), the snapshot stays
    /// unchecked; its first lines.
    Failed(Vec<String>),
}

/// The verdict of check C.  Damage first: a damaged pack takes Run step
/// 13's path whatever else was found.
pub fn verdict(c: &Checked) -> Verdict {
    // autorewritten
    let owned = |ids: Vec<&str>| -> Vec<String> { ids.into_iter().map(str::to_string).collect() };
    let damaged = c.findings.damaged();
    if !damaged.is_empty() {
        return Verdict::Damaged(owned(damaged));
    }
    if c.passed {
        return Verdict::Passed;
    }
    let not_indexed = c.findings.not_indexed();
    // The errors that aren't about those packs.
    let other: Vec<String> = c
        .findings
        .errors
        .iter()
        .filter(|e| !not_indexed.iter().any(|id| e.contains(id)))
        .take(10)
        .cloned()
        .collect();
    if !other.is_empty() {
        Verdict::Failed(other)
    } else if !not_indexed.is_empty() {
        Verdict::NotIndexed(owned(not_indexed))
    } else {
        Verdict::Failed(vec!["rustic-bko check found errors".into()])
    }
}

/// The whole IDs of the packs SHORT names (a check names a pack by its
/// first 8 hex digits, or whole), each matched against LIST (`list
/// packs`), each once.
///
/// # Errors
///
/// A name no pack in LIST starts with, or more than one does.
pub fn whole_packs(short: &[String], list: &[String]) -> Result<Vec<String>, String> {
    // autorewritten
    let mut out: Vec<String> = Vec::new();
    for s in short {
        let hits: Vec<&String> = list.iter().filter(|p| p.starts_with(s.as_str())).collect();
        let whole = match hits[..] {
            [one] => one,
            [] => {
                return Err(format!(
                    "pack {s}: no pack in the repository's list has that ID"
                ));
            }
            _ => {
                return Err(format!(
                    "pack {s}: {} packs in the repository's list start with it",
                    hits.len()
                ));
            }
        };
        if !out.contains(whole) {
            out.push(whole.clone());
        }
    }
    Ok(out)
}

/// Decision 11's keyslot rule over LAYOUT's LUKS volumes: each one none of
/// whose keyslots a passphrase or recovery key opens (every keyslot held
/// by a `systemd-tpm2`, `systemd-fido2`, `systemd-pkcs11` or clevis token;
/// `systemd-recovery`'s counts as usable), said.  LUKS1: the dump's count
/// of active keyslots, 0 refused (a clevis keyslot on LUKS1 is kept in
/// `LUKSMeta`, which the dump doesn't read).
pub fn token_only(layout: &Value) -> Vec<String> {
    // autoreviewed: original kept
    let mut out = Vec::new();
    let mut devs: Vec<&Value> = Vec::new();
    for disk in layout.arr_at(&["storage", "disks"]) {
        devs.push(disk);
        devs.extend(disk.arr_at(&["partitions"]));
    }
    for k in ["md_arrays", "dm_devices", "loop_devices", "other_devices"] {
        devs.extend(layout.arr_at(&["storage", k]));
    }
    for d in devs {
        let Some(c) = d.get("content") else { continue };
        if c.get_str("type") != Some("crypto_LUKS") {
            continue;
        }
        let name = d.get_str("name").unwrap_or("?");
        let uuid = c.get_str("uuid").unwrap_or("?");
        if c.get_str("version") == Some("1") {
            if c.get_u64("keyslots_active") == Some(0) {
                out.push(format!("{name} (LUKS1, UUID {uuid}) has no active keyslot"));
            }
            continue;
        }
        let word = |v: &Value| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        };
        let slots: Vec<String> = c
            .arr_at(&["keyslots"])
            .iter()
            .filter_map(|k| k.get("id").and_then(word))
            .collect();
        let mut machine: Vec<(String, String)> = Vec::new();
        for t in c.arr_at(&["tokens"]) {
            let ty = t.get_str("type").unwrap_or("?");
            if bko_holt::source::parse::MACHINE_TOKENS.contains(&ty) {
                for k in t.arr_at(&["keyslots"]).iter().filter_map(word) {
                    machine.push((k, ty.to_string()));
                }
            }
        }
        let typable = slots
            .iter()
            .filter(|s| !machine.iter().any(|(k, _)| k == *s))
            .count();
        if typable == 0 {
            let held: Vec<String> = slots
                .iter()
                .map(|s| {
                    let tys: Vec<&str> = machine
                        .iter()
                        .filter(|(k, _)| k == s)
                        .map(|(_, t)| t.as_str())
                        .collect();
                    format!("{s} ({})", tys.join(", "))
                })
                .collect();
            out.push(format!(
                "{name} (LUKS2, UUID {uuid}): no keyslot a passphrase or recovery key opens (keyslots: {})",
                if held.is_empty() { "none".to_string() } else { held.join(", ") }
            ));
        }
    }
    out
}

/// The refusal of decision 11 for the volumes `TOKEN_ONLY` names.
pub fn token_only_stop(token_only: &[String]) -> Stop {
    Stop::new(
        Exit::Refused,
        "luks_token_only",
        format!(
            "{}\nA restore opens each kept LUKS2 header with a key one of its keyslots takes: add a passphrase or recovery keyslot (`systemd-cryptenroll --recovery-key`) and keep it, then run again",
            token_only.join("\n")
        ),
    )
}

/// What a probe of the repository (SHOWN, on a REST server when REST)
/// means for a run: its config, or why the run stops.  A drive's or a
/// server's absence defers (4); a repository that isn't there, or a
/// password it doesn't take, fails (1): setup made it, so something is
/// wrong that the timer can't mend.
///
/// # Errors
///
/// The Stop.
pub fn probe_result(p: Probe, shown: &str, rest: bool) -> Result<RepoConfig, Stop> {
    // autorewritten
    let (exit, code, text) = match p {
        Probe::Opens(config) => return Ok(config),
        Probe::WrongPassword => (
            Exit::Failed,
            "wrong_password",
            format!(
                "the repository {shown} doesn't take the password in /var/lib/backotter/password"
            ),
        ),
        Probe::NoConfig if rest => (
            Exit::Failed,
            "no_repository",
            format!(
                "the server at {shown} gave no repository config: no repository there, a login it refused, or a server error (rustic-bko's REST backend can't tell which)"
            ),
        ),
        Probe::NoConfig => (
            Exit::Failed,
            "no_repository",
            format!("no repository at {shown}: run `bko-backup setup` again"),
        ),
        Probe::Unreachable(why) => (
            Exit::Deferred,
            "target_absent",
            format!("the server at {shown} can't be reached ({why}); the timer tries again"),
        ),
        Probe::Failed(f) => (Exit::Failed, "repository_failed", f.to_string()),
    };
    Err(Stop::new(exit, code, text))
}

/// The repository opened is the one setup recorded (Run step 1).
///
/// # Errors
///
/// Exit 3: another repository is at the target.
pub fn repository_id_check(got: &str, recorded: &str, shown: &str) -> Result<(), Stop> {
    // autorewritten
    if got == recorded {
        return Ok(());
    }
    Err(Stop::new(
        Exit::Refused,
        "another_repository",
        format!(
            "the repository at {shown} is {got}, not the one setup recorded ({recorded}): run `bko-backup setup` again"
        ),
    ))
}

/// What the newest snapshot holds at `/.bko-holt/system.json`.
#[derive(Debug, Clone, PartialEq)]
pub enum NewestSystem {
    /// The repository has no snapshot yet.
    NoSnapshot,
    /// The newest snapshot (ID) has no system.json.
    Missing(String),
    /// Its system.json, parsed (or why it doesn't parse).
    Doc(String, Result<Value, String>),
}

/// Whether the install-ID check passes over snapshot S, whose system.json
/// read as READ, for an older one: S is `bko-unchecked` (its read-back
/// failed or never ran) and its system.json isn't there or doesn't parse.
/// Such a snapshot says nothing of whose repository this is: a read-back
/// that failed on that very file (F3: the copy saved isn't the one built)
/// would otherwise refuse every later run as another machine's.  A checked
/// snapshot's is never passed over.
pub fn passes_over(s: &Snapshot, read: &NewestSystem) -> bool {
    s.has_tag(UNCHECKED)
        && matches!(
            read,
            NewestSystem::Missing(_) | NewestSystem::Doc(_, Err(_))
        )
}

/// What the install-ID check judges when no snapshot read says whose
/// repository this is: PASSED, the first passed over (`passes_over`), or
/// no snapshot.  UNREAD, why `check` couldn't read the newest one it went
/// past, says nothing of that either.  A local repository is in the folder
/// this install ID names, and holds the ID setup recorded, which is enough
/// for a repair; a REST one has only that ID, which a second machine's
/// copy of this state has too.
///
/// # Errors
///
/// UNREAD, on a REST server.
pub fn none_read(
    unread: Option<Stop>,
    passed: Option<NewestSystem>,
    rest: bool,
) -> Result<NewestSystem, Stop> {
    // autorewritten
    match unread {
        Some(stop) if rest => Err(stop),
        Some(_) => Ok(NewestSystem::NoSnapshot),
        None => Ok(passed.unwrap_or(NewestSystem::NoSnapshot)),
    }
}

/// Run step 1's install-ID check: the newest snapshot's system.json names
/// this install ID (decision 10, open question 11).
///
/// # Errors
///
/// Exit 3: another machine's repository, or a newest snapshot without a
/// system.json of this format.
pub fn install_id_check(newest: &NewestSystem, id: &InstallId) -> Result<(), Stop> {
    // autorewritten
    let refuse = |text: String| Err(Stop::new(Exit::Refused, "another_machine", text));
    let (s, doc) = match newest {
        NewestSystem::NoSnapshot => return Ok(()),
        NewestSystem::Missing(s) => {
            return refuse(format!(
                "the repository's newest snapshot {s} holds no /.bko-holt/system.json: not a repository this tool writes into"
            ));
        }
        NewestSystem::Doc(s, Err(e)) => {
            return refuse(format!(
                "the repository's newest snapshot {s}: its /.bko-holt/system.json can't be read ({e})"
            ));
        }
        NewestSystem::Doc(s, Ok(doc)) => (s, doc),
    };
    if doc.get_str("format") != Some(system::FORMAT) {
        return refuse(format!(
            "the repository's newest snapshot {s}: its /.bko-holt/system.json isn't a {} document",
            system::FORMAT
        ));
    }
    let ours = system::system_id(id);
    // DECISION(two-machines-one-repository): another machine's repository is refused; a
    // restored copy needs `setup --new-id`. Alternative: ask once at setup.
    // User, 2026-12-14.
    match doc.str_at(&["machine", "install_id"]) {
        Some(theirs) if theirs.eq_ignore_ascii_case(&ours) => Ok(()),
        theirs => refuse(format!(
            "another machine's repository: its newest snapshot {s} is machine {} ({}), this machine is {ours} ({id}); a restored copy on a second machine: `bko-backup setup --new-id` on one",
            theirs.unwrap_or("?"),
            doc.str_at(&["machine", "folder"]).unwrap_or("?"),
        )),
    }
}

/// The run's Stop for a dump that wrote no layout: a recorded disk that
/// isn't there (`--only-disk` names no disk here) and the systems and
/// layouts the dump refuses are refused (3); anything else failed (1).
pub fn dump_stop(code: u8, message: &str) -> Stop {
    // autorewritten
    match code {
        2 if message.starts_with("--only-disk") => Stop::new(
            Exit::Refused,
            "recorded_disk_missing",
            format!("a disk setup recorded isn't here: {message}"),
        ),
        3 => Stop::new(
            Exit::Refused,
            "dump_refused",
            format!("bko-holt dump: {message}"),
        ),
        _ => Stop::new(
            Exit::Failed,
            "dump_failed",
            format!("bko-holt dump: {message}"),
        ),
    }
}

/// The exit status of a run that ended DONE: checked, or checked but
/// PARTIAL (`partial:N`, N > 0); else its Stop's.
pub fn exit_of(done: &Result<usize, Stop>) -> Exit {
    match done {
        Ok(0) => Exit::Checked,
        Ok(_) => Exit::Partial,
        Err(stop) => stop.exit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::{Failed, Findings};
    use bko_holt::json::parse;

    const A: &str = "aaaaaaaa00000000000000000000000000000000000000000000000000000001";
    const B: &str = "bbbbbbbb00000000000000000000000000000000000000000000000000000002";
    const C: &str = "cccccccc00000000000000000000000000000000000000000000000000000003";

    fn strings(all: &[&str]) -> Vec<String> {
        all.iter().map(ToString::to_string).collect()
    }

    fn snap(id: &str, t: i64, host: &str, tags: &[&str]) -> Snapshot {
        // autorewritten
        Snapshot {
            id: id.into(),
            original: None,
            tree: String::new(),
            time: String::new(),
            utc: (t, 0),
            hostname: host.into(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: strings(tags),
            error_count: 0,
        }
    }

    /// A copy of one backup (first ID A), saved as ID with TAGS.
    fn copy(id: &str, tags: &[&str]) -> Snapshot {
        Snapshot {
            original: (id != A).then(|| A.into()),
            tree: "tree".into(),
            ..snap(id, 10, "h", tags)
        }
    }

    // ---- snapshots

    #[test]
    fn the_newest_checked_of_the_group() {
        // autorewritten
        let newest = |snaps: &[Snapshot], host: &str, except: Option<&str>| {
            newest_checked(snaps, host, except).map(|s| s.id.clone())
        };
        let s = [
            snap(A, 10, "h", &[]),
            snap(B, 20, "h", &[UNCHECKED]),
            snap(C, 30, "other", &[]),
        ];
        assert_eq!(newest(&s, "h", None).unwrap(), A);
        assert_eq!(newest(&s, "h", Some(A)), None);
        assert_eq!(newest(&s, "h", Some(B)).unwrap(), A);
        assert_eq!(newest(&s, "other", None).unwrap(), C);
        assert_eq!(newest(&s, "H", None), None);
        for tags in [&[UNCHECKED, DAMAGED_TAG][..], &[DAMAGED_TAG]] {
            assert_eq!(newest(&[snap(C, 40, "h", tags)], "h", None), None);
        }
        let labelled = Snapshot {
            label: "x".into(),
            ..snap(C, 40, "h", &[])
        };
        assert_eq!(newest(&[labelled], "h", None), None, "another group");
    }

    #[test]
    fn the_newest_by_seconds_then_nanoseconds_then_id() {
        // autorewritten
        let at = |id: &str, utc: (i64, u32)| Snapshot {
            utc,
            ..snap(id, 0, "h", &[])
        };
        for (a, b, c, newest) in [
            ((2, 0), (1, 9), (1, 9), A),
            ((1, 8), (1, 9), (1, 7), B),
            ((1, 9), (1, 9), (1, 9), C),
        ] {
            let mut s = [at(A, a), at(B, b), at(C, c)];
            for _ in 0..s.len() {
                assert_eq!(newest_checked(&s, "h", None).unwrap().id, newest);
                s.rotate_left(1);
            }
        }
    }

    /// A tag change cut short, then another on the copy it saved: three
    /// copies, and the one with the last tags stands for all of them.
    #[test]
    fn one_copy_of_a_backup_stands() {
        // autorewritten
        let s = [
            copy(A, &[UNCHECKED]),
            copy(C, &[READ_OWED]),
            copy(B, &[]),
            snap(&A.replace('a', "d"), 10, "h", &[]),
        ];
        assert_eq!(leftovers(&s), [(&s[0], &s[1]), (&s[2], &s[1])]);
        assert_eq!(each_once(&s), [&s[1], &s[3]]);
        // The same snapshot listed twice isn't left over for itself.
        assert!(leftovers(&[copy(A, &[]), copy(A, &[])]).is_empty());
    }

    /// Where the copy that stands is no checked one, or the run's own, its
    /// older copy isn't the newest checked backup either.
    #[test]
    fn a_leftover_copy_is_never_the_newest_checked() {
        let damaged = [copy(C, &[]), copy(B, &[UNCHECKED, DAMAGED_TAG])];
        assert_eq!(newest_checked(&damaged, "h", None), None);
        let own = [copy(A, &[UNCHECKED]), copy(B, &[]), copy(C, &[READ_OWED])];
        assert_eq!(newest_checked(&own, "h", None).unwrap().id, C);
        assert_eq!(newest_checked(&own, "h", Some(C)), None);
    }

    #[test]
    fn the_copy_with_the_later_tags_stands() {
        // autorewritten
        for (left, stands) in [
            (
                &[READ_OWED, "partial:1", "inconsistent:zfs"][..],
                &[UNCHECKED, DAMAGED_TAG][..],
            ),
            (&[UNCHECKED, READ_OWED, "partial:1"], &[]),
            (&["partial:1", "inconsistent:zfs"], &[READ_OWED]),
            (&[], &["partial:1"]),
        ] {
            // The larger ID is the leftover's: the tags decide.
            let s = [copy(C, left), copy(B, stands)];
            assert_eq!(leftovers(&s), [(&s[0], &s[1])], "{left:?}, {stands:?}");
        }
        let s = [copy(C, &[]), copy(B, &[])];
        assert_eq!(leftovers(&s), [(&s[1], &s[0])], "the larger ID");
    }

    #[test]
    fn what_makes_two_snapshots_one_backup() {
        // autorewritten
        let one = copy(A, &["x", "y"]);
        let are_copies = |change: &dyn Fn(&mut Snapshot)| {
            let mut other = copy(B, &["x", "y"]);
            change(&mut other);
            !leftovers(&[one.clone(), other]).is_empty()
        };
        let tagged = |tags: &[&str]| are_copies(&|s| s.tags = strings(tags));
        assert!(are_copies(&|_| ()));
        assert!(are_copies(&|s| s.time = "another offset".into()));
        assert!(are_copies(&|s| s.error_count = 1));
        assert!(tagged(&["y", "x"]), "in any order");
        for state in [
            UNCHECKED,
            DAMAGED_TAG,
            READ_OWED,
            "partial:3",
            "inconsistent:zfs",
        ] {
            assert!(tagged(&["x", state, "y"]), "{state}");
        }

        for other in [&["x"][..], &["x", "y", "y"], &["x", "y", OWN_TAG]] {
            assert!(!tagged(other), "{other:?}");
        }
        assert!(!are_copies(&|s| s.original = None));
        assert!(!are_copies(&|s| s.tree = "another".into()));
        assert!(!are_copies(&|s| s.utc.0 += 1));
        assert!(!are_copies(&|s| s.utc.1 += 1));
        assert!(!are_copies(&|s| s.hostname = "other".into()));
        assert!(!are_copies(&|s| s.label = "x".into()));
        assert!(!are_copies(&|s| s.paths.push("/home".into())));
        // Trees the list doesn't give may be two.
        let unknown = [A, B].map(|id| Snapshot {
            tree: String::new(),
            ..copy(id, &[])
        });
        assert!(leftovers(&unknown).is_empty());
    }

    type Read = Result<Option<Value>, String>;

    /// A system.json with SEQUENCE and, unless it's empty, `layouts_since`.
    fn system_json(sequence: u64, since: &str) -> Value {
        let since = match since {
            "" => String::new(),
            time => format!(r#", "layouts_since": "{time}""#),
        };
        let text = format!(r#"{{"format": "backotter-system", "sequence": {sequence}{since}}}"#);
        parse(&text).unwrap()
    }

    /// What SNAPS of host h carry on, and the indexes of those read, in
    /// order; each gives its own of READS.
    fn carry(snaps: &[Snapshot], known: bool, reads: &[Read]) -> (Vec<usize>, Carried) {
        let mut read = Vec::new();
        let carried = carried(snaps, "h", known, &mut |s| {
            let i = snaps.iter().position(|x| x.id == s.id).unwrap();
            read.push(i);
            reads[i].clone()
        });
        (read, carried)
    }

    /// A checked backup whose system.json can't be read is named, and the
    /// time it carried is looked for in an older one, never made up.
    #[test]
    fn what_the_checked_backups_carry_on() {
        // autorewritten
        const FIRST: &str = "1970-01-10T00:00:00Z";
        const TIME_OF_A: &str = "1970-01-12T13:46:40Z";
        const TIME_OF_B: &str = "1970-01-24T03:33:20Z";
        const TIME_OF_C: &str = "1970-02-04T17:20:00Z";
        const LATER: &str = "1970-03-01T00:00:00Z";
        let snaps = [
            snap(A, 1_000_000, "h", &[]),
            snap(B, 2_000_000, "h", &[]),
            snap(C, 3_000_000, "h", &[]),
        ];
        let doc = |sequence: u64, since: &str| Ok(Some(system_json(sequence, since)));
        let bad = || Err("a bad sector".to_string());
        let other_format = |since: &str| {
            let text = format!(r#"{{"format": "x", "sequence": 9, "layouts_since": "{since}"}}"#);
            Ok(Some(parse(&text).unwrap()))
        };
        let go = |known: bool, reads: [Read; 3]| {
            let (read, c) = carry(&snaps, known, &reads);
            for (id, why) in &c.unread {
                let i = snaps.iter().position(|s| s.id == *id).unwrap();
                assert_eq!(reads[i], Err(why.clone()));
            }
            (read, c.sequence, c.since, c.unread.len())
        };
        let since = |t: &str| Some(t.to_string());

        // The newest says it: no other is read.
        let all = [bad(), bad(), doc(3, FIRST)];
        assert_eq!(go(false, all), (vec![2], Some(3), since(FIRST), 0));
        // It can't be read: the one before it says it.
        let all = [bad(), doc(2, FIRST), bad()];
        assert_eq!(go(false, all), (vec![2, 1], Some(2), since(FIRST), 1));
        // None that can be read does: not known, never a later time.
        let all = [doc(1, ""), bad(), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1, 0], Some(3), None, 1));
        // The run after that one, the older one read again.
        let all = [bad(), doc(2, FIRST), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1], Some(3), since(FIRST), 0));
        // The first backup says none: its own time.
        let all = [doc(1, ""), doc(2, ""), doc(3, "")];
        let want = (vec![2, 1, 0], Some(3), since(TIME_OF_A), 0);
        assert_eq!(go(false, all), want);
        // The state knows it: the newest alone, said when it can't be read.
        assert_eq!(go(true, [bad(), bad(), bad()]), (vec![2], None, None, 1));
        let all = [doc(1, FIRST), doc(2, FIRST), doc(3, "")];
        assert_eq!(go(true, all), (vec![2], Some(3), since(TIME_OF_C), 0));
        // One that holds none ends it.
        let all = [bad(), Ok(None), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1], Some(3), since(TIME_OF_C), 0));
        // The largest sequence and the earliest time, whichever has them.
        let all = [bad(), doc(7, LATER), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1], Some(7), since(TIME_OF_C), 0));
        // What isn't a time says nothing.
        let all = [bad(), doc(2, FIRST), doc(3, "soon")];
        assert_eq!(go(false, all), (vec![2, 1], Some(3), since(FIRST), 0));
        // Another format's sequence doesn't count; the time it says does.
        let all = [bad(), other_format(LATER), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1], Some(3), since(TIME_OF_C), 0));
        let all = [bad(), other_format(FIRST), bad()];
        assert_eq!(go(false, all), (vec![2, 1], None, since(FIRST), 1));
        // One without a time, then the end: the earlier of the two read.
        let all = [Ok(None), doc(2, ""), doc(3, "")];
        let want = (vec![2, 1, 0], Some(3), since(TIME_OF_B), 0);
        assert_eq!(go(false, all), want);
    }

    /// Copies of one backup are one, even where their trees tell them
    /// apart; another host's and an unchecked one are none.
    #[test]
    fn each_backup_is_read_once() {
        // autorewritten
        let snaps = [
            copy(A, &[]),
            Snapshot {
                tree: "rewritten".into(),
                ..copy(B, &[])
            },
            snap(C, 20, "other", &[]),
            snap(&C.replace('c', "d"), 30, "h", &[UNCHECKED]),
        ];
        let reads = [1, 2, 3, 4].map(|n| Ok(Some(system_json(n, ""))));
        let (read, carried) = carry(&snaps, false, &reads);
        assert_eq!((read, carried.sequence), (vec![1], Some(2)));
        assert_eq!(carry(&[], false, &[]), (vec![], Carried::default()));
    }

    /// However many backups were made while the oldest one's system.json
    /// couldn't be read, it is still reached: none of theirs is the time.
    #[test]
    fn an_unread_backup_is_reached_past_any_number_of_later_ones() {
        // autorewritten
        const FIRST: &str = "1970-01-01T00:16:40Z";
        let key = system::SINCE_UNREAD_KEY;
        let later = format!(r#"{{"format": "backotter-system", "sequence": 2, "{key}": true}}"#);
        let snaps: Vec<Snapshot> = (1..=201)
            .map(|n| snap(&format!("{n:064x}"), n * 1000, "h", &[]))
            .collect();
        let mut reads = vec![Ok(Some(parse(&later).unwrap())); snaps.len()];
        reads[0] = Err("a bad sector".into());
        let (read, c) = carry(&snaps, false, &reads);
        assert_eq!(read.len(), snaps.len());
        assert_eq!((c.since, c.unread.len()), (None, 1));
        reads[0] = Ok(Some(system_json(1, FIRST)));
        let (_, c) = carry(&snaps, false, &reads);
        assert_eq!((c.since, c.unread.len()), (Some(FIRST.to_string()), 0));
    }

    // ---- read-back

    #[test]
    fn weekdays() {
        assert_eq!(iso_weekday(0), 4, "1970-01-01 was a Thursday");
        assert_eq!(iso_weekday(3 * 86_400), 7);
        assert_eq!(iso_weekday(4 * 86_400), 1);
        // 2026-12-16 (Wednesday) 23:59:59 UTC.
        assert_eq!(iso_weekday(1_797_465_599), 3);
        assert_eq!(iso_weekday(1_797_465_600), 4);
        assert_eq!(iso_weekday(-1), 3, "1969-12-31 was a Wednesday");
        assert_eq!((iso_weekday(i64::MIN), iso_weekday(i64::MAX)), (7, 7));
    }

    #[test]
    fn the_read_back_reads() {
        assert_eq!(read_plan(None, 3), ReadData::All);
        for (share, n) in [(0, 1), (1, 1), (3, 3), (7, 7), (9, 7)] {
            let parent = A.to_string();
            let want = ReadData::New { parent, n, m: 7 };
            assert_eq!(read_plan(Some(A), share), want, "{share}");
        }
    }

    #[test]
    fn tags_of_a_pass() {
        let checked = TagChange::Remove(vec![UNCHECKED.into()]);
        assert_eq!(pass_tags(0), [checked.clone()]);
        for n in [1, 4] {
            let partial = TagChange::Add(vec![format!("partial:{n}")]);
            assert_eq!(pass_tags(n), [partial, checked.clone()]);
        }
    }

    #[test]
    fn a_read_packs_file() {
        // autorewritten
        let ids = read_packs_ids;
        assert_eq!(ids(A).unwrap(), [A]);
        assert_eq!(ids(&format!("\n{B}\t{A}  {B}\r\n")).unwrap(), [B, A, B]);
        for empty in ["", " \n"] {
            assert_eq!(ids(empty), None);
        }
        for bad in ["nope", &A[1..], &A.to_uppercase()] {
            assert_eq!(ids(bad), None, "{bad}");
            assert_eq!(ids(&format!("{B}\n{bad}\n{B}")), None, "{bad}");
        }
    }

    #[test]
    fn what_is_owed() {
        // autorewritten
        let packs = strings(&[A, B]);
        let none = [snap(C, 1, "h", &[UNCHECKED])];
        for (all, text, stale) in [
            (false, None, false),
            (true, None, true),
            (false, Some(A), true),
            (false, Some(""), true),
        ] {
            assert_eq!(owed(&none, all, text, &packs), Owed::Nothing { stale });
        }

        // Every one that carries the tag, of any host, in order.
        let snaps = [
            snap(C, 1, "h", &[READ_OWED]),
            snap(B, 2, "h", &[]),
            snap(A, 3, "other", &[UNCHECKED, READ_OWED]),
        ];
        let tagged = strings(&[C, A]);
        assert_eq!(
            owed(&snaps, false, Some(&format!("{B}\n{A}\n")), &packs),
            Owed::Packs {
                ids: strings(&[B, A]),
                tagged: tagged.clone()
            }
        );
        let gone = C.replace('c', "d");
        // Two that are gone: the first in the file's order is named.
        let two_gone = format!("{A} {gone} {C}");
        let names_gone =
            format!("the state's read-packs names pack {gone}, which the repository no longer has");
        let no_list = "the state's read-packs isn't a list of whole pack IDs";
        for (all, text, why) in [
            (true, Some(A), "the state's read-all is set"),
            (true, None, "the state's read-all is set"),
            (false, None, "the state has no read-packs"),
            (false, Some("nope"), no_list),
            (false, Some(""), no_list),
            (false, Some(two_gone.as_str()), names_gone.as_str()),
        ] {
            let want = Owed::All {
                tagged: tagged.clone(),
                why: why.into(),
            };
            assert_eq!(owed(&snaps, all, text, &packs), want);
        }
    }

    // ---- verdict

    fn checked(lines: &[&str]) -> Checked {
        let mut findings = Findings::default();
        for line in lines {
            findings.add(line);
        }
        Checked {
            passed: findings.errors.is_empty(),
            findings,
        }
    }

    #[test]
    fn verdicts() {
        // autorewritten
        let corrupt = "[ERROR] error checking pack 15c67743 : Hash mismatch";
        let not_indexed =
            format!("[ERROR] pack {A}: named to be read, but the index has no such pack");
        let unreadable = "[ERROR] error reading pack 15c67743 : timeout";
        let damaged = Verdict::Damaged(vec!["15c67743".into()]);

        assert_eq!(verdict(&checked(&[])), Verdict::Passed);
        let c = checked(&["[ERROR] something else", &not_indexed, corrupt]);
        assert_eq!(verdict(&c), damaged);
        assert_eq!(
            verdict(&checked(&[&not_indexed])),
            Verdict::NotIndexed(vec![A.into()])
        );
        // Whatever rustic-bko's own word is, damage counts.
        let passed = |line: &str| Checked {
            passed: true,
            ..checked(&[line])
        };
        assert_eq!(verdict(&passed(corrupt)), damaged);
        assert_eq!(verdict(&passed(&not_indexed)), Verdict::Passed);

        // Beside another error, a pack not indexed isn't what failed.
        assert_eq!(
            verdict(&checked(&[&not_indexed, unreadable])),
            Verdict::Failed(vec!["error reading pack 15c67743 : timeout".into()])
        );
        let not_passed = Checked {
            passed: false,
            findings: Findings::default(),
        };
        assert_eq!(
            verdict(&not_passed),
            Verdict::Failed(vec!["rustic-bko check found errors".into()])
        );
    }

    #[test]
    fn a_failed_check_says_its_first_lines() {
        let errors: Vec<String> = (1..=12).map(|n| format!("trouble {n}")).collect();
        let mut c = checked(&[&format!(
            "[ERROR] pack {A}: named to be read, but the index has no such pack"
        )]);
        for e in &errors {
            c.findings.add(&format!("[ERROR] {e}"));
        }
        assert_eq!(verdict(&c), Verdict::Failed(errors[..10].to_vec()));
    }

    #[test]
    fn short_pack_ids() {
        // autorewritten
        let twin = format!("aaaaaaaa{}", &B[8..]);
        let whole = |short: &[&str], list: &[&str]| whole_packs(&strings(short), &strings(list));
        assert_eq!(whole(&[], &[A]).unwrap(), strings(&[]));
        assert_eq!(
            whole(&["bbbbbbbb", "aaaaaaaa", A, "bbbbbbbb"], &[A, B]).unwrap(),
            [B, A]
        );
        assert_eq!(whole(&[A], &[A, &twin]).unwrap(), [A]);
        // The first bad name, in the order given, is the one said.
        assert_eq!(
            whole(&["bbbbbbbb", "cccccccc", "aaaaaaaa"], &[A, B, &twin]).unwrap_err(),
            "pack cccccccc: no pack in the repository's list has that ID"
        );
        assert_eq!(
            whole(&["aaaaaaaa", "cccccccc"], &[A, B, &twin]).unwrap_err(),
            "pack aaaaaaaa: 2 packs in the repository's list start with it"
        );
        // Its start, not any part of it.
        assert!(whole(&["00000001"], &[A]).is_err());
    }

    // ---- keyslots

    fn layout(storage: &str) -> Value {
        parse(&format!(r#"{{"storage": {{{storage}}}}}"#)).unwrap()
    }

    /// What is said of partition vda3 with a LUKS volume of these MEMBERS.
    fn said_of_luks(members: &str) -> Vec<String> {
        token_only(&layout(&format!(
            r#""disks": [{{"name": "vda", "partitions": [{{"name": "vda3", "content":
                {{"type": "crypto_LUKS", "uuid": "U", {members}}}}}]}}]"#
        )))
    }

    /// ... of a LUKS2 one with these KEYSLOTS and TOKENS (their JSON).
    fn said_of_luks2(keyslots: &str, tokens: &str) -> Vec<String> {
        said_of_luks(&format!(
            r#""version": "2", "keyslots": [{keyslots}], "tokens": [{tokens}]"#
        ))
    }

    fn no_key_opens(keyslots: &str) -> [String; 1] {
        [format!(
            "vda3 (LUKS2, UUID U): no keyslot a passphrase or recovery key opens (keyslots: {keyslots})"
        )]
    }

    #[test]
    fn the_keyslot_rule() {
        // autorewritten
        let tpm2 = r#"{"type": "systemd-tpm2", "keyslots": ["1"]}"#;
        let recovery = r#"{"type": "systemd-recovery", "keyslots": ["2"]}"#;
        let usable = said_of_luks2(r#"{"id": "0"}, {"id": "1"}"#, tpm2);
        assert!(usable.is_empty(), "{usable:?}");
        let tokens = format!("{tpm2}, {recovery}");
        let usable = said_of_luks2(r#"{"id": "1"}, {"id": "2"}"#, &tokens);
        assert!(usable.is_empty(), "a recovery keyslot is usable");

        // A slot is the same one as a string and as a number.
        for (id, held) in [(r#""1""#, "1"), ("1", r#""1""#), ("1", "1")] {
            for kind in ["systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis"] {
                let said = said_of_luks2(
                    &format!(r#"{{"id": {id}}}"#),
                    &format!(r#"{{"type": "{kind}", "keyslots": [{held}]}}"#),
                );
                assert_eq!(said, no_key_opens(&format!("1 ({kind})")));
            }
        }
        // Each keyslot with every machine token that holds it; one that
        // isn't there doesn't matter, nor a recovery token on the same.
        let tokens =
            format!(r#"{{"type": "clevis", "keyslots": ["2", "1", "7"]}}, {recovery}, {tpm2}"#);
        assert_eq!(
            said_of_luks2(r#"{"id": "1"}, {"id": "2"}"#, &tokens),
            no_key_opens("1 (clevis, systemd-tpm2), 2 (clevis)")
        );
        assert_eq!(said_of_luks2("", tpm2), no_key_opens("none"));
        // A header the dump couldn't read: no keyslot of it is known.
        assert_eq!(
            said_of_luks(r#""version": "2", "json_error": "unexpected character at 0""#),
            no_key_opens("none")
        );
    }

    #[test]
    fn the_keyslot_rule_for_luks1() {
        assert_eq!(
            said_of_luks(r#""version": "1", "keyslots_active": 0"#),
            ["vda3 (LUKS1, UUID U) has no active keyslot"]
        );
        for usable in [r#", "keyslots_active": 2"#, ""] {
            let said = said_of_luks(&format!(r#""version": "1"{usable}"#));
            assert!(said.is_empty(), "{said:?}");
        }
    }

    /// Every device that can hold a volume is looked at, each disk before
    /// its partitions; other content is nothing to say.
    #[test]
    fn where_luks_volumes_are_looked_for() {
        // autorewritten
        let luks = |name: &str| {
            format!(
                r#"{{"name": "{name}", "content": {{"type": "crypto_LUKS", "version": "1", "keyslots_active": 0}}}}"#
            )
        };
        let l = layout(&format!(
            r#""other_devices": [{}], "loop_devices": [{}], "dm_devices": [{}], "md_arrays": [{}],
            "disks": [
                {{"name": "vda", "content": {{"type": "crypto_LUKS"}}, "partitions": [{}, {{"name": "vda2"}}]}},
                {{"name": "vdb", "content": {{"type": "ext4"}}, "partitions": [{}]}},
                {{"content": {{"type": "crypto_LUKS"}}}}
            ]"#,
            luks("nbd0"),
            luks("loop0"),
            luks("dm-0"),
            luks("md0"),
            luks("vda1"),
            luks("vdb1"),
        ));
        let said = token_only(&l);
        let names: Vec<&str> = said.iter().filter_map(|s| s.split(' ').next()).collect();
        assert_eq!(
            names,
            ["vda", "vda1", "vdb1", "?", "md0", "dm-0", "loop0", "nbd0"]
        );
        assert!(said[0].contains("(LUKS2, UUID ?)"), "{}", said[0]);
        assert!(token_only(&Value::Null).is_empty());
    }

    #[test]
    fn the_refusal_of_token_only_volumes() {
        let s = token_only_stop(&strings(&["vda3: x", "vdb1: y"]));
        assert_eq!((s.exit, s.code), (Exit::Refused, "luks_token_only"));
        assert!(s.text.starts_with("vda3: x\nvdb1: y\nA restore opens"));
        assert!(s.text.contains("systemd-cryptenroll --recovery-key"));
    }

    /// The corpus's LUKS2 volumes all have a passphrase keyslot.
    #[test]
    fn corpus_luks_passes() {
        let p = format!(
            "{}/../holt/tests/corpus/elementary8-luks/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let l = parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        assert!(token_only(&l).is_empty());
    }

    // ---- stops

    #[test]
    fn probes() {
        // autorewritten
        let config = RepoConfig {
            id: A.into(),
            version: 2,
        };
        let opens = Probe::Opens(config.clone());
        assert_eq!(probe_result(opens, "r", false), Ok(config));

        let stops = |p: Probe, rest: bool, stop: (Exit, &str), says: &str| {
            let e = probe_result(p, "REPO", rest).unwrap_err();
            assert_eq!((e.exit, e.code), stop);
            assert!(e.text.contains(says), "{}", e.text);
        };
        let password = (Exit::Failed, "wrong_password");
        stops(Probe::WrongPassword, false, password, "repository REPO ");
        let none = (Exit::Failed, "no_repository");
        stops(Probe::NoConfig, false, none, "no repository at REPO: ");
        stops(Probe::NoConfig, true, none, "the server at REPO ");
        stops(Probe::NoConfig, true, none, "can't tell");
        let absent = (Exit::Deferred, "target_absent");
        let unreachable = Probe::Unreachable("no route".into());
        stops(unreachable.clone(), false, absent, "the server at REPO ");
        stops(unreachable, true, absent, "(no route)");
        let failed = Probe::Failed(Failed {
            what: "cat config".into(),
            end: None,
            said: "a bad sector".into(),
            tail: Vec::new(),
        });
        let said = "rustic-bko cat config: a bad sector";
        stops(failed, false, (Exit::Failed, "repository_failed"), said);
    }

    #[test]
    fn the_repository_setup_recorded() {
        assert_eq!(repository_id_check(A, A, "REPO"), Ok(()));
        let e = repository_id_check(A, B, "REPO").unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "another_repository"));
        let says = format!("the repository at REPO is {A}, not the one setup recorded ({B}): ");
        assert!(e.text.starts_with(&says), "{}", e.text);
        assert!(repository_id_check(A, &A.to_uppercase(), "REPO").is_err());
    }

    #[test]
    fn passes_over_only_unchecked_unreadable() {
        // autorewritten
        let bad = NewestSystem::Doc("x".into(), Err("ParseError".into()));
        let missing = NewestSystem::Missing("x".into());
        let good = NewestSystem::Doc("x".into(), Ok(Value::Null));
        let unchecked = snap(A, 10, "h", &[UNCHECKED]);
        assert!(passes_over(&unchecked, &bad));
        assert!(passes_over(&unchecked, &missing));
        assert!(!passes_over(&unchecked, &good));
        assert!(!passes_over(&unchecked, &NewestSystem::NoSnapshot));
        for tags in [&[][..], &[DAMAGED_TAG]] {
            let checked = snap(A, 10, "h", tags);
            assert!(!passes_over(&checked, &bad));
            assert!(!passes_over(&checked, &missing));
        }
    }

    /// With no system.json read, only a local repository is taken as this
    /// machine's, and only where one couldn't be read.
    #[test]
    fn whose_repository_when_none_is_read() {
        // autorewritten
        let unread = || Some(Stop::new(Exit::Failed, "snapshot_read", "x"));
        let passed = || Some(NewestSystem::Missing(A.into()));
        for rest in [false, true] {
            assert_eq!(none_read(None, None, rest), Ok(NewestSystem::NoSnapshot));
            assert_eq!(none_read(None, passed(), rest).ok(), passed());
        }
        for passed in [None, passed()] {
            assert_eq!(none_read(unread(), passed.clone(), true).err(), unread());
            assert_eq!(
                none_read(unread(), passed, false),
                Ok(NewestSystem::NoSnapshot)
            );
        }
    }

    #[test]
    fn install_ids() {
        // autorewritten
        const OURS: &str = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0";
        const THEIRS: &str = "11111111-4B5A-4968-8776-a5b4c3d2e1f0";
        let id = InstallId::parse(OURS).unwrap();
        let doc = |text: &str| NewestSystem::Doc(A.into(), Ok(parse(text).unwrap()));
        let of_machine = |machine: &str| {
            doc(&format!(
                r#"{{"format": "backotter-system", "machine": {{{machine}}}}}"#
            ))
        };
        let named = |install_id: &str| {
            of_machine(&format!(r#""install_id": "{install_id}", "folder": "den""#))
        };
        assert_eq!(install_id_check(&NewestSystem::NoSnapshot, &id), Ok(()));
        assert_eq!(install_id_check(&named(OURS), &id), Ok(()));
        assert_eq!(install_id_check(&named(&OURS.to_uppercase()), &id), Ok(()));
        // A folder's name around the UUID doesn't make another machine.
        let root = InstallId::parse(&format!("root-{OURS}")).unwrap();
        assert_eq!(install_id_check(&named(OURS), &root), Ok(()));

        let another_format = doc(&format!(
            r#"{{"format": "x", "machine": {{"install_id": "{OURS}"}}}}"#
        ));
        for (newest, id, says) in [
            (
                NewestSystem::Missing(A.into()),
                &id,
                format!("newest snapshot {A} holds no /.bko-holt/system.json"),
            ),
            (
                NewestSystem::Doc(A.into(), Err("bad".into())),
                &id,
                format!("newest snapshot {A}: its /.bko-holt/system.json can't be read (bad)"),
            ),
            (
                another_format,
                &id,
                format!("newest snapshot {A}: its /.bko-holt/system.json isn't a backotter-system"),
            ),
            (
                named(THEIRS),
                &root,
                format!(
                    "another machine's repository: its newest snapshot {A} is machine {THEIRS} (den), this machine is {OURS} (root-{OURS});"
                ),
            ),
            (
                of_machine(""),
                &id,
                "is machine ? (?), this machine is".to_string(),
            ),
        ] {
            let e = install_id_check(&newest, id).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "another_machine"));
            assert!(e.text.contains(&says), "{}", e.text);
        }
    }

    #[test]
    fn dump_refusals() {
        // autorewritten
        let gone = "--only-disk S123: no whole disk here has that name or serial";
        for (code, message, exit, name) in [
            (2, gone, Exit::Refused, "recorded_disk_missing"),
            (3, gone, Exit::Refused, "dump_refused"),
            (3, "unsupported", Exit::Refused, "dump_refused"),
            (2, "--sysroot x", Exit::Failed, "dump_failed"),
            (2, "not --only-disk", Exit::Failed, "dump_failed"),
            (1, gone, Exit::Failed, "dump_failed"),
        ] {
            let s = dump_stop(code, message);
            assert_eq!((s.exit, s.code), (exit, name), "{code} {message}");
            let before = match name {
                "recorded_disk_missing" => "a disk setup recorded isn't here",
                _ => "bko-holt dump",
            };
            assert_eq!(s.text, format!("{before}: {message}"));
        }
    }

    #[test]
    fn exit_statuses() {
        assert_eq!(exit_of(&Ok(0)), Exit::Checked);
        assert_eq!(exit_of(&Ok(1)), Exit::Partial);
        assert_eq!(exit_of(&Ok(3)), Exit::Partial);
        for e in Exit::ALL {
            assert_eq!(exit_of(&Err(Stop::new(e, "x", "y"))), e);
        }
    }
}
