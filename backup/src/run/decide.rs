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
    use crate::rustic::Findings;
    use bko_holt::json::parse;

    const A: &str = "aaaaaaaa00000000000000000000000000000000000000000000000000000001";
    const B: &str = "bbbbbbbb00000000000000000000000000000000000000000000000000000002";
    const C: &str = "cccccccc00000000000000000000000000000000000000000000000000000003";

    fn snap(id: &str, t: i64, host: &str, tags: &[&str]) -> Snapshot {
        Snapshot {
            id: id.into(),
            original: None,
            tree: String::new(),
            time: String::new(),
            utc: (t, 0),
            hostname: host.into(),
            label: String::new(),
            paths: vec!["/".into()],
            tags: tags.iter().map(|s| (*s).to_string()).collect(),
            error_count: 0,
        }
    }

    #[test]
    fn passes_over_only_unchecked_unreadable() {
        let bad = NewestSystem::Doc("x".into(), Err("ParseError".into()));
        let missing = NewestSystem::Missing("x".into());
        let good = NewestSystem::Doc("x".into(), Ok(Value::Null));
        let unchecked = snap(A, 10, "h", &[UNCHECKED]);
        let checked = snap(A, 10, "h", &[]);
        assert!(passes_over(&unchecked, &bad));
        assert!(passes_over(&unchecked, &missing));
        assert!(!passes_over(&unchecked, &good));
        assert!(!passes_over(&checked, &bad));
        assert!(!passes_over(&checked, &missing));
        assert!(!passes_over(&snap(A, 10, "h", &[DAMAGED_TAG]), &bad));
    }

    /// A checked backup whose system.json can't be read is named, and the
    /// time it carried is looked for in an older one, never made up.
    #[test]
    fn what_the_checked_backups_carry_on() {
        const FIRST: &str = "1970-01-10T00:00:00Z";
        let snaps = [
            snap(A, 1_000_000, "h", &[]),
            snap(B, 2_000_000, "h", &[]),
            snap(C, 3_000_000, "h", &[]),
        ];
        let doc = |n: u64, since: &str| {
            let t = format!(r#"{{"format": "backotter-system", "sequence": {n}{since}}}"#);
            Ok(Some(parse(&t).unwrap()))
        };
        let key = format!(r#", "layouts_since": "{FIRST}""#);
        let bad = || Err("a bad sector".to_string());
        // What each of A, B and C gives; the ones read, and what they carry.
        let go = |known: bool, all: [Result<Option<Value>, String>; 3]| {
            let mut read = Vec::new();
            let c = carried(&snaps, "h", known, &mut |s| {
                let i = snaps.iter().position(|x| x.id == s.id).unwrap();
                read.push(i);
                all[i].clone()
            });
            (read, c.sequence, c.since, c.unread.len())
        };
        let first = Some(FIRST.to_string());
        // The newest says it: no other is read.
        let all = [bad(), bad(), doc(3, &key)];
        assert_eq!(go(false, all), (vec![2], Some(3), first.clone(), 0));
        // It can't be read: the one before it says it.
        let all = [bad(), doc(2, &key), bad()];
        assert_eq!(go(false, all), (vec![2, 1], Some(2), first.clone(), 1));
        // None that can be read does: not known, never a later time.
        let all = [doc(1, ""), bad(), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1, 0], Some(3), None, 1));
        // The run after that one, the older one read again.
        let all = [bad(), doc(2, &key), doc(3, "")];
        assert_eq!(go(false, all), (vec![2, 1], Some(3), first, 0));
        // The first backup says none: its own time.
        let all = [doc(1, ""), doc(2, ""), doc(3, "")];
        let since = Some("1970-01-12T13:46:40Z".to_string());
        assert_eq!(go(false, all), (vec![2, 1, 0], Some(3), since, 0));
        // The state knows it: the newest alone, said when it can't be read.
        assert_eq!(go(true, [bad(), bad(), bad()]), (vec![2], None, None, 1));
        // One that holds none ends it.
        let all = [bad(), Ok(None), doc(3, "")];
        let since = Some("1970-02-04T17:20:00Z".to_string());
        assert_eq!(go(false, all), (vec![2, 1], Some(3), since, 0));
    }

    /// However many backups were made while the oldest one's system.json
    /// couldn't be read, it is still reached: none of theirs is the time.
    #[test]
    fn an_unread_backup_is_reached_past_any_number_of_later_ones() {
        const FIRST: &str = "1970-01-01T00:16:40Z";
        let key = system::SINCE_UNREAD_KEY;
        let later = format!(r#"{{"format": "backotter-system", "sequence": 2, "{key}": true}}"#);
        let first = format!(
            r#"{{"format": "backotter-system", "sequence": 1, "layouts_since": "{FIRST}"}}"#
        );
        let snaps: Vec<Snapshot> = (1..=201)
            .map(|n| snap(&format!("{n:064x}"), n * 1000, "h", &[]))
            .collect();
        let go = |oldest: Result<&str, &str>| {
            let c = carried(&snaps, "h", false, &mut |s| {
                let text = if s.id == snaps[0].id {
                    oldest.map_err(String::from)?
                } else {
                    &later
                };
                Ok(Some(parse(text).unwrap()))
            });
            (c.since, c.unread.len())
        };
        assert_eq!(go(Err("a bad sector")), (None, 1));
        assert_eq!(go(Ok(&first)), (Some(FIRST.to_string()), 0));
    }

    #[test]
    fn weekdays() {
        assert_eq!(iso_weekday(0), 4, "1970-01-01 was a Thursday");
        assert_eq!(iso_weekday(3 * 86_400), 7);
        assert_eq!(iso_weekday(4 * 86_400), 1);
        // 2026-12-16 (Wednesday) 23:59:59 UTC.
        assert_eq!(iso_weekday(1_797_465_599), 3);
        assert_eq!(iso_weekday(-1), 3, "1969-12-31 was a Wednesday");
    }

    #[test]
    fn the_newest_checked_of_the_group() {
        let s = [
            snap(A, 10, "h", &[]),
            snap(B, 20, "h", &[UNCHECKED]),
            snap(C, 30, "other", &[]),
        ];
        assert_eq!(newest_checked(&s, "h", None).unwrap().id, A);
        assert_eq!(newest_checked(&s, "h", Some(A)), None);
        assert_eq!(newest_checked(&s, "other", None).unwrap().id, C);
        let mut d = snap(C, 40, "h", &[UNCHECKED, DAMAGED_TAG]);
        assert_eq!(newest_checked(&[d.clone()], "h", None), None);
        d.tags = vec![DAMAGED_TAG.into()];
        assert_eq!(newest_checked(&[d], "h", None), None);
        let mut l = snap(C, 40, "h", &[]);
        l.label = "x".into();
        assert_eq!(newest_checked(&[l], "h", None), None, "another group");
    }

    /// A tag change cut short, then another on the copy it saved: three
    /// copies, and the one with the last tags stands for all of them.
    #[test]
    fn one_copy_of_a_backup_stands() {
        let copy = |id: &str, tags: &[&str]| Snapshot {
            original: (id != A).then(|| A.into()),
            tree: B.into(),
            ..snap(id, 10, "h", tags)
        };
        let s = [
            copy(A, &[UNCHECKED]),
            copy(C, &[READ_OWED]),
            copy(B, &[]),
            snap(&A.replace('a', "d"), 10, "h", &[]),
        ];
        let left: Vec<(&str, &str)> = leftovers(&s)
            .iter()
            .map(|(l, by)| (l.id.as_str(), by.id.as_str()))
            .collect();
        assert_eq!(left, [(A, C), (B, C)]);
        assert_eq!(each_once(&s), [&s[1], &s[3]]);
        // A damaged backup's older copy isn't a checked one.
        let s = [copy(C, &[]), copy(B, &[UNCHECKED, DAMAGED_TAG])];
        assert_eq!(newest_checked(&s, "h", None), None);
    }

    #[test]
    fn the_read_back_reads() {
        assert_eq!(read_plan(None, 3), ReadData::All);
        assert_eq!(
            read_plan(Some(A), 3),
            ReadData::New {
                parent: A.into(),
                n: 3,
                m: 7
            }
        );
        assert!(matches!(read_plan(Some(A), 9), ReadData::New { n: 7, .. }));
    }

    #[test]
    fn tags_of_a_pass() {
        assert_eq!(pass_tags(0), [TagChange::Remove(vec![UNCHECKED.into()])]);
        assert_eq!(
            pass_tags(4),
            [
                TagChange::Add(vec!["partial:4".into()]),
                TagChange::Remove(vec![UNCHECKED.into()])
            ]
        );
    }

    #[test]
    fn what_is_owed() {
        let packs = vec![A.to_string(), B.to_string()];
        let none = [snap(C, 1, "h", &[])];
        assert_eq!(
            owed(&none, false, None, &packs),
            Owed::Nothing { stale: false }
        );
        assert_eq!(
            owed(&none, true, None, &packs),
            Owed::Nothing { stale: true }
        );
        assert_eq!(
            owed(&none, false, Some(A), &packs),
            Owed::Nothing { stale: true }
        );
        let tagged = [snap(C, 1, "h", &[READ_OWED])];
        assert_eq!(
            owed(&tagged, false, Some(&format!("{A}\n{B}\n")), &packs),
            Owed::Packs {
                ids: packs.clone(),
                tagged: vec![C.into()]
            }
        );
        for (all, rp, want) in [
            (true, Some(A), "read-all"),
            (false, None, "no read-packs"),
            (false, Some("nope"), "isn't a list"),
            (false, Some(""), "isn't a list"),
            (false, Some(C), "no longer has"),
        ] {
            match owed(&tagged, all, rp, &packs) {
                Owed::All { tagged, why } => {
                    assert_eq!(tagged, [C]);
                    assert!(why.contains(want), "{why}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    fn checked(lines: &[&str]) -> Checked {
        let mut f = Findings::default();
        for l in lines {
            f.add(l);
        }
        Checked {
            passed: f.errors.is_empty(),
            findings: f,
        }
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict(&checked(&[])), Verdict::Passed);
        assert_eq!(
            verdict(&checked(&[
                "[ERROR] error checking pack 15c67743 : Hash mismatch",
                "[ERROR] something else",
            ])),
            Verdict::Damaged(vec!["15c67743".into()])
        );
        assert_eq!(
            verdict(&checked(&[&format!(
                "[ERROR] pack {A}: named to be read, but the index has no such pack"
            )])),
            Verdict::NotIndexed(vec![A.into()])
        );
        assert!(matches!(
            verdict(&checked(&["[ERROR] error reading pack 15c67743 : timeout"])),
            Verdict::Failed(_)
        ));
        let not_passed = Checked {
            passed: false,
            findings: Findings::default(),
        };
        assert!(matches!(verdict(&not_passed), Verdict::Failed(_)));
    }

    #[test]
    fn short_pack_ids() {
        let list = vec![A.to_string(), B.to_string()];
        assert_eq!(
            whole_packs(&["aaaaaaaa".into(), A.into(), "bbbbbbbb".into()], &list).unwrap(),
            [A, B]
        );
        assert!(whole_packs(&["cccccccc".into()], &list).is_err());
        let twin = vec![A.to_string(), format!("aaaaaaaa{}", &B[8..])];
        assert!(
            whole_packs(&["aaaaaaaa".into()], &twin)
                .unwrap_err()
                .contains("2 packs")
        );
    }

    fn luks(content: &str) -> Value {
        parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "partitions": [{{"name": "vda3", "content": {content}}}]}}]}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn the_keyslot_rule() {
        let ok = luks(
            r#"{"type": "crypto_LUKS", "version": "2", "uuid": "U", "keyslots": [{"id": "0"}, {"id": "1"}], "tokens": [{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}]}"#,
        );
        assert!(token_only(&ok).is_empty());
        let recovery = luks(
            r#"{"type": "crypto_LUKS", "version": "2", "uuid": "U", "keyslots": [{"id": "1"}, {"id": "2"}], "tokens": [{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}, {"id": "1", "type": "systemd-recovery", "keyslots": ["2"]}]}"#,
        );
        assert!(
            token_only(&recovery).is_empty(),
            "a recovery keyslot is usable"
        );
        for ty in ["systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis"] {
            let only = luks(&format!(
                r#"{{"type": "crypto_LUKS", "version": "2", "uuid": "U", "keyslots": [{{"id": "1"}}], "tokens": [{{"id": "0", "type": "{ty}", "keyslots": [1]}}]}}"#
            ));
            let t = token_only(&only);
            assert_eq!(t.len(), 1, "{ty}");
            assert!(t[0].contains("vda3") && t[0].contains(ty), "{}", t[0]);
        }
        let empty = luks(
            r#"{"type": "crypto_LUKS", "version": "2", "uuid": "U", "keyslots": [], "tokens": []}"#,
        );
        assert!(token_only(&empty)[0].contains("none"));
        // A header the dump couldn't read: no keyslot of it is known.
        let unread = luks(
            r#"{"type": "crypto_LUKS", "version": "2", "uuid": "U", "json_error": "unexpected character at 0"}"#,
        );
        assert_eq!(token_only(&unread), token_only(&empty));
        let l1 =
            luks(r#"{"type": "crypto_LUKS", "version": "1", "uuid": "U", "keyslots_active": 0}"#);
        assert_eq!(token_only(&l1).len(), 1);
        let l1ok =
            luks(r#"{"type": "crypto_LUKS", "version": "1", "uuid": "U", "keyslots_active": 2}"#);
        assert!(token_only(&l1ok).is_empty());
        let s = token_only_stop(&token_only(&empty));
        assert_eq!(s.exit, Exit::Refused);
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

    #[test]
    fn probes() {
        let cfg = RepoConfig {
            id: A.into(),
            version: 2,
        };
        assert_eq!(probe_result(Probe::Opens(cfg.clone()), "r", false), Ok(cfg));
        let code = |p: Probe, rest: bool| probe_result(p, "r", rest).unwrap_err();
        assert_eq!(
            code(Probe::Unreachable("x".into()), true).exit,
            Exit::Deferred
        );
        assert_eq!(code(Probe::NoConfig, false).exit, Exit::Failed);
        let rest = code(Probe::NoConfig, true);
        assert!(rest.text.contains("can't tell"), "{}", rest.text);
        assert_eq!(code(Probe::WrongPassword, false).code, "wrong_password");
        assert_eq!(
            repository_id_check(A, B, "r").unwrap_err().exit,
            Exit::Refused
        );
        assert!(repository_id_check(A, A, "r").is_ok());
    }

    #[test]
    fn install_ids() {
        let id = InstallId::parse("0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0").unwrap();
        let doc = |mid: &str| {
            NewestSystem::Doc(
                A.into(),
                parse(&format!(
                    r#"{{"format": "backotter-system", "machine": {{"install_id": "{mid}", "folder": "x"}}}}"#
                ))
                .map_err(|e| format!("{e:?}")),
            )
        };
        assert!(install_id_check(&NewestSystem::NoSnapshot, &id).is_ok());
        assert!(install_id_check(&doc("0F1E2D3C-4B5A-4968-8776-A5B4C3D2E1F0"), &id).is_ok());
        let e = install_id_check(&doc("11111111-4b5a-4968-8776-a5b4c3d2e1f0"), &id).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "another_machine"));
        assert!(e.text.contains("another machine"), "{}", e.text);
        let e = install_id_check(&NewestSystem::Missing(A.into()), &id).unwrap_err();
        assert_eq!(e.exit, Exit::Refused);
        let e = install_id_check(&NewestSystem::Doc(A.into(), Err("bad".into())), &id).unwrap_err();
        assert_eq!(e.exit, Exit::Refused);
        let other = NewestSystem::Doc(
            A.into(),
            parse(r#"{"format": "x"}"#).map_err(|e| format!("{e:?}")),
        );
        assert_eq!(
            install_id_check(&other, &id).unwrap_err().exit,
            Exit::Refused
        );
    }

    /// With no system.json read, only a local repository is taken as this
    /// machine's, and only where one couldn't be read.
    #[test]
    fn whose_repository_when_none_is_read() {
        let unread = || Some(Stop::new(Exit::Failed, "snapshot_read", "x"));
        let passed = || Some(NewestSystem::Missing(A.into()));
        assert_eq!(
            none_read(None, None, true).unwrap(),
            NewestSystem::NoSnapshot
        );
        for rest in [false, true] {
            assert_eq!(Some(none_read(None, passed(), rest).unwrap()), passed());
        }
        for passed in [None, passed()] {
            let e = none_read(unread(), passed.clone(), true).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "snapshot_read"));
            assert_eq!(
                none_read(unread(), passed, false).unwrap(),
                NewestSystem::NoSnapshot
            );
        }
    }

    #[test]
    fn dump_refusals() {
        assert_eq!(
            dump_stop(
                2,
                "--only-disk S123: no whole disk here has that name or serial"
            )
            .code,
            "recorded_disk_missing"
        );
        assert_eq!(dump_stop(3, "unsupported").exit, Exit::Refused);
        assert_eq!(dump_stop(2, "--sysroot x").exit, Exit::Failed);
        assert_eq!(dump_stop(1, "x").exit, Exit::Failed);
    }

    #[test]
    fn exit_statuses() {
        assert_eq!(exit_of(&Ok(0)), Exit::Checked);
        assert_eq!(exit_of(&Ok(3)), Exit::Partial);
        for e in Exit::ALL {
            assert_eq!(exit_of(&Err(Stop::new(e, "x", "y"))), e);
        }
    }
}
