//! What rustic-bko writes, read: `snapshots --json`, `backup --json`, `cat
//! config`, `list packs`, `check`'s findings, `backup --help`, and the
//! errors that say a repository or a file isn't there.  Every form here
//! was read from rustic-bko 0.12.0+backotter.8 (docs/design/bko-backup.md,
//! BB2).

use std::collections::BTreeSet;

use bko_holt::json::{self, Value};

/// One snapshot as `snapshots --json` and `backup --json` give it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// 64 hex digits.
    pub id: String,
    /// The ID it was first saved with, when a tag change (or another
    /// rewrite) saved it anew; rustic keeps the first one through later
    /// rewrites.  None for one never saved anew (rustic-bko's own
    /// `original`, its ID, is left out).
    pub original: Option<String>,
    /// Its root tree's ID; empty when the list doesn't give one.
    pub tree: String,
    /// As rustic-bko wrote it (RFC 3339, its offset the system's).
    pub time: String,
    /// The same time in UTC: seconds since 1970 and nanoseconds.
    pub utc: (i64, u32),
    pub hostname: String,
    pub label: String,
    pub paths: Vec<String>,
    pub tags: Vec<String>,
    /// `summary.error_count`: files or directories the backup couldn't
    /// read (rustic writes it only when it isn't 0).
    pub error_count: u64,
}

impl Snapshot {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// The ID it was first saved with: `original`, else its own.
    pub fn first_id(&self) -> &str {
        self.original.as_deref().unwrap_or(&self.id)
    }
}

/// Whether S is a whole ID: 64 lower-case hex digits.
pub fn is_id(s: &str) -> bool {
    s.len() == 64 && is_lower_hex(s)
}

/// Whether S is an ID or the start of one (8 to 64 lower-case hex
/// digits), as rustic-bko's messages shorten them.
pub fn is_id_prefix(s: &str) -> bool {
    (8..=64).contains(&s.len()) && is_lower_hex(s)
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// V's string KEY; WHAT names V in the error.
fn text(v: &Value, key: &str, what: &str) -> Result<String, String> {
    v.get_str(key)
        .map(str::to_string)
        .ok_or_else(|| format!("{what}: no {key:?} string"))
}

/// V's list of strings KEY, empty when V has none; WHAT names V in the
/// error.
fn strings(v: &Value, key: &str, what: &str) -> Result<Vec<String>, String> {
    // autorewritten
    match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Arr(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("{what}: {key:?} holds a non-string")),
        Some(_) => Err(format!("{what}: {key:?} isn't a list")),
    }
}

/// One snapshot object.
///
/// # Errors
///
/// A field it must have is missing or of the wrong kind.
pub fn snapshot(v: &Value) -> Result<Snapshot, String> {
    // autorewritten
    let id = text(v, "id", "snapshot")?;
    if !is_id(&id) {
        return Err(format!("snapshot: id {id:?} isn't an ID"));
    }
    let what = format!("snapshot {}", &id[..8]);
    let original = match v.get("original") {
        None | Some(Value::Null) => None,
        // `snapshots --json` writes a snapshot never saved anew with its
        // own ID as its original; `backup --json` writes none.
        Some(original) => match original.as_str() {
            Some(first) if is_id(first) => (first != id).then(|| first.to_string()),
            _ => return Err(format!("{what}: original isn't an ID")),
        },
    };
    let time = text(v, "time", &what)?;
    let utc = utc(&time).ok_or_else(|| format!("{what}: time {time:?} isn't RFC 3339"))?;
    let or_empty = |key| v.get_str(key).unwrap_or_default().to_string();
    Ok(Snapshot {
        original,
        tree: or_empty("tree"),
        utc,
        hostname: or_empty("hostname"),
        label: or_empty("label"),
        paths: strings(v, "paths", &what)?,
        tags: strings(v, "tags", &what)?,
        error_count: match v.at(&["summary", "error_count"]) {
            None => 0,
            Some(count) => count
                .as_u64()
                .ok_or_else(|| format!("{what}: summary.error_count isn't a count"))?,
        },
        time,
        id,
    })
}

/// `snapshots --json`: a list of groups (`{"group_key", "snapshots"}`),
/// or of snapshots; every snapshot, oldest first (by time, then ID).
///
/// # Errors
///
/// It isn't such a list.
pub fn snapshots(out: &str) -> Result<Vec<Snapshot>, String> {
    // autorewritten
    let v = json::parse(out.trim()).map_err(|e| format!("snapshots --json: {e:?}"))?;
    let Value::Arr(items) = v else {
        return Err("snapshots --json: not a list".into());
    };
    let mut all = Vec::new();
    for item in &items {
        let group = match item.get("snapshots") {
            Some(Value::Arr(group)) => group,
            Some(_) => return Err("snapshots --json: a group's snapshots isn't a list".into()),
            None => std::slice::from_ref(item),
        };
        for s in group {
            all.push(snapshot(s)?);
        }
    }
    all.sort_by(|a, b| (a.utc, &a.id).cmp(&(b.utc, &b.id)));
    Ok(all)
}

/// The ID a snapshot first saved as FIRST has now, among SNAPS: FIRST
/// itself while it is there, else the newest snapshot whose `original`
/// is FIRST (bko-store's `renamed`).
pub fn renamed<'a>(snaps: &'a [Snapshot], first: &str) -> Option<&'a Snapshot> {
    snaps.iter().find(|s| s.id == first).or_else(|| {
        snaps
            .iter()
            .filter(|s| s.original.as_deref() == Some(first))
            .max_by_key(|s| s.utc)
    })
}

/// The snapshot ID as a tag change left it, by the snapshots BEFORE and
/// AFTER the change: the one saved by it (not there before, its first ID
/// that of ID), else ID itself (it was tagged so already, and nothing was
/// saved).  Never an older copy of it (`renamed` takes the first one),
/// which a tag change that was cut short leaves in the repository.
pub fn retagged<'a>(before: &[Snapshot], after: &'a [Snapshot], id: &str) -> Option<&'a Snapshot> {
    let first = before.iter().find(|s| s.id == id)?.first_id();
    after
        .iter()
        .find(|s| s.first_id() == first && !before.iter().any(|b| b.id == s.id))
        .or_else(|| after.iter().find(|s| s.id == id))
}

/// The repository's config as `cat config` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoConfig {
    /// 64 hex digits: system.json's `repository_id`.
    pub id: String,
    pub version: u64,
}

/// `cat config`'s standard output.
///
/// # Errors
///
/// No config document, or one without an ID or a version.
pub fn repo_config(out: &str) -> Result<RepoConfig, String> {
    // autorewritten
    let v = json::parse(out.trim()).map_err(|e| format!("cat config: {e:?}"))?;
    let id = text(&v, "id", "cat config")?;
    if !is_id(&id) {
        return Err(format!("cat config: id {id:?} isn't an ID"));
    }
    let version = v
        .get_u64("version")
        .ok_or("cat config: no version number")?;
    Ok(RepoConfig { id, version })
}

/// `list packs`: one `PackId(HEX)` (or bare HEX) a line; every whole ID.
///
/// # Errors
///
/// A line that isn't blank and isn't a whole pack ID: an output of
/// another form must fail, never give a shorter list (Run step 14 would
/// read fewer packs).
pub fn pack_ids(out: &str) -> Result<Vec<String>, String> {
    lines_of(out)
        .map(|l| {
            pack_id(l)
                .map(str::to_string)
                .ok_or_else(|| format!("list packs: {l:?} isn't a whole pack ID"))
        })
        .collect()
}

/// The whole IDs of `list indexpacks`'s OUT, one pack a line (`TYPE ID
/// SIZE TIME`, the ID bare or as `PackId(ID)`), each once: the packs the
/// index names, whether the backend has them or not (`check --repair`: a
/// pack lost from the backend, or one an earlier repair moved out, is in
/// this list and not in `list packs`').
///
/// # Errors
///
/// A line that isn't blank and doesn't carry a whole pack ID second: an
/// output of another form must fail, never give a shorter list.
pub fn index_pack_ids(out: &str) -> Result<Vec<String>, String> {
    index_packs(out, |_| true)
}

/// `index_pack_ids`, only the tree packs (TYPE `Tree`).
///
/// # Errors
///
/// As `index_pack_ids`, for a line of any TYPE.
pub fn index_tree_pack_ids(out: &str) -> Result<Vec<String>, String> {
    index_packs(out, |tpe| tpe == "Tree")
}

/// The packs of `list indexpacks`'s OUT whose type WANTED takes.
fn index_packs(out: &str, wanted: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    // autorewritten
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for l in lines_of(out) {
        let mut words = l.split_whitespace();
        let tpe = words.next().unwrap_or_default();
        let id = words
            .next()
            .and_then(pack_id)
            .ok_or_else(|| format!("list indexpacks: {l:?} doesn't name a whole pack ID"))?;
        if wanted(tpe) && seen.insert(id) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

/// OUT's lines, trimmed, without the blank ones.
fn lines_of(out: &str) -> impl Iterator<Item = &str> {
    out.lines().map(str::trim).filter(|l| !l.is_empty())
}

/// The whole ID that WORD is, bare or as `PackId(ID)`.
fn pack_id(word: &str) -> Option<&str> {
    let id = word
        .strip_prefix("PackId(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(word);
    is_id(id).then_some(id)
}

/// The packs in AFTER that BEFORE hasn't (Run step 14: the packs a prune
/// wrote, `list packs` after it less the list before it), sorted, each
/// once.
pub fn added_packs(before: &[String], after: &[String]) -> Vec<String> {
    let before: BTreeSet<&String> = before.iter().collect();
    let after: BTreeSet<&String> = after.iter().collect();
    after.difference(&before).map(|p| (*p).clone()).collect()
}

/// How many `[ERROR]` or `[WARN]` lines a call's result lists (each
/// list), beyond which they are only counted (all are in the log).
pub const MAX_LISTED: usize = 100_000;

/// What a check finding says about a pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackTrouble {
    /// Its bytes fail their hash, MAC or length, or the backend's file
    /// isn't the size the index gives: damaged data (`error checking
    /// pack`, `Hash mismatch`, `size computed by index`).
    Corrupt,
    /// It couldn't be read (`error reading pack`, `Error reading file
    /// Type: Pack`): a backend or transport failure as well as damage;
    /// the finding's line says which kind of error it was.  On a local
    /// repository the driver reads such a pack once more (`Lost`).
    Unreadable,
    /// It couldn't be read twice, and the drive a local repository is on
    /// still answers: a bad sector (`Rustic::check`).
    Lost,
    /// The index names it and the backend hasn't it (`... is referenced
    /// by the index ... but not present!`); or a pack `check_packs` was
    /// told to read is only in the index (`pack ID: named to be read, but
    /// it is not in the repository, only in the index`, by its whole ID).
    Missing,
    /// A pack `check_packs` was told to read that the index hasn't (`pack
    /// ID: named to be read, but the index has no such pack`, by its whole
    /// ID), whether the backend has it or not: no blob the index gives is
    /// in it, so nothing later reuses it, and it isn't damage; but the
    /// named read didn't happen (the list is stale: a pack a later prune
    /// marked for deletion or deleted, or one not yet indexed), so Run
    /// step 14 owes a whole read (`read-all`) instead.
    NotIndexed,
    /// The pack read intact but the index's entry for it is wrong
    /// (header, blob type or offset): `repair index` mends it.
    IndexOnly,
    /// The local cache's copy differs from the backend's, or couldn't be
    /// read: the repository's copy may be fine.
    Cache,
    /// No damage: a pack the index doesn't name (a stopped backup's
    /// leftover; `not referenced in index`), a pack with no time set, a
    /// hot data pack, or a finding of a form not known here.
    Other,
}

impl PackTrouble {
    /// Whether the pack's data in the repository is lost or damaged.
    pub fn is_damage(self) -> bool {
        matches!(
            self,
            PackTrouble::Corrupt | PackTrouble::Missing | PackTrouble::Lost
        )
    }
}

/// A check finding that names a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFinding {
    /// As written: often the first 8 hex digits (`list_packs` gives the
    /// whole ID).
    pub id: String,
    pub kind: PackTrouble,
    /// The finding (its first line, `[ERROR] ` or `[WARN] ` taken off).
    pub line: String,
}

/// What `check` found, from its standard error (each line already
/// filtered), read a line at a time (`add`), so a long run of per-file
/// findings can't push the pack findings out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    /// Its `[ERROR]` lines, the first `MAX_LISTED`.
    pub errors: Vec<String>,
    /// Its `[WARN]` lines, the first `MAX_LISTED`.
    pub warnings: Vec<String>,
    /// `[ERROR]` and `[WARN]` lines counted but not listed.
    pub left_out: usize,
    /// Every finding that names a pack, once for each pack and kind, in
    /// order.
    pub packs: Vec<PackFinding>,
    /// Blobs a snapshot needs that the index hasn't (`... is missing in
    /// index`): after a pack is taken out of the index, the snapshots
    /// that used it.
    pub missing_blobs: usize,
    /// Trees a snapshot needs that the index hasn't, at the top (`error
    /// checking trees : ...`, whose message, on the lines after it, says
    /// `Tree ID ... not found in index`): a snapshot whose root tree went
    /// with a damaged pack.  Its check stops there, so no `is missing in
    /// index` line is written for it.
    pub missing_trees: usize,
    /// Trees that couldn't be walked for another reason (`error checking
    /// trees : ...`: a tree pack that can't be read, or whose bytes are
    /// wrong).  The check stops there too, before it reads or names a pack.
    pub unread_trees: usize,
    /// The last `[ERROR]` line was `error checking trees` and its message
    /// hasn't yet been read.
    in_trees_error: bool,
}

impl Findings {
    /// Reads one line of `check`'s standard error.
    pub fn add(&mut self, line: &str) {
        // autorewritten
        let error = line.strip_prefix("[ERROR] ");
        let Some(finding) = error.or_else(|| line.strip_prefix("[WARN] ")) else {
            // A message's later line: only a tree error's are read.
            if self.in_trees_error && says_tree_missing(line) {
                self.in_trees_error = false;
                self.unread_trees -= 1;
                self.missing_trees += 1;
            }
            return;
        };

        self.in_trees_error = false;
        if error.is_some_and(|e| e.starts_with("error checking trees")) {
            if says_tree_missing(finding) {
                self.missing_trees += 1;
            } else {
                // Until a later line of its message says otherwise.
                self.unread_trees += 1;
                self.in_trees_error = true;
            }
        }
        if finding.contains("is missing in index") {
            self.missing_blobs += 1;
        }

        let list = if error.is_some() {
            &mut self.errors
        } else {
            &mut self.warnings
        };
        if list.len() < MAX_LISTED {
            list.push(finding.to_string());
        } else {
            self.left_out += 1;
        }

        if let Some(id) = named_pack(finding) {
            self.add_pack(PackFinding {
                id,
                kind: pack_trouble(finding),
                line: finding.to_string(),
            });
        }
    }

    /// Adds NEW, unless its pack is there already with the same trouble.
    fn add_pack(&mut self, new: PackFinding) {
        let known = |p: &PackFinding| p.id == new.id && p.kind == new.kind;
        if !self.packs.iter().any(known) {
            self.packs.push(new);
        }
    }

    /// The packs whose data is lost or damaged (`PackTrouble::is_damage`),
    /// each once, in order.
    pub fn damaged(&self) -> Vec<&str> {
        self.packs_with(PackTrouble::is_damage)
    }

    /// The named packs the index hasn't (`PackTrouble::NotIndexed`, whole
    /// IDs), each once, in order: a `check_packs` that found these owes a
    /// whole read (Run step 14), not damage.
    pub fn not_indexed(&self) -> Vec<&str> {
        self.packs_with(|kind| kind == PackTrouble::NotIndexed)
    }

    /// The packs with a trouble that WANTED takes, each once, in order.
    fn packs_with(&self, wanted: impl Fn(PackTrouble) -> bool) -> Vec<&str> {
        let mut seen = std::collections::HashSet::new();
        self.packs
            .iter()
            .filter(|p| wanted(p.kind))
            .map(|p| p.id.as_str())
            .filter(|id| seen.insert(*id))
            .collect()
    }

    /// The findings of packs that couldn't be read.
    pub fn unreadable(&self) -> impl Iterator<Item = &PackFinding> {
        self.packs
            .iter()
            .filter(|p| p.kind == PackTrouble::Unreadable)
    }

    /// The pack findings of OTHER, a later check's, added to these.
    pub fn add_packs(&mut self, other: Findings) {
        for e in other.errors {
            if named_pack(&e).is_some() && !self.errors.contains(&e) {
                self.errors.push(e);
            }
        }
        for p in other.packs {
            self.add_pack(p);
        }
    }

    /// NOW, what a second read of some packs found (none for one that is
    /// whole), in the place of the findings that name those packs NAMES.
    pub fn read_again(&mut self, names: &BTreeSet<String>, now: Vec<PackFinding>) {
        self.packs.retain(|p| !names.contains(&p.id));
        self.errors
            .retain(|e| !named_pack(e).is_some_and(|id| names.contains(&id)));
        for f in now {
            self.errors.push(f.line.clone());
            self.packs.push(f);
        }
    }
}

/// `check`'s findings in its standard error LINES.
pub fn findings(lines: &[String]) -> Findings {
    let mut found = Findings::default();
    for line in lines {
        found.add(line);
    }
    found
}

/// Whether a tree error's message, or a line of it, says the index hasn't
/// the tree.
fn says_tree_missing(line: &str) -> bool {
    line.contains("Tree ID") && line.contains("not found in index")
}

/// How a finding about a pack's file, not its contents, names the pack.
const PACK_FILE: &str = "Type: Pack, Id: ";

/// What a FINDING (its level taken off) that names a pack says of it, by
/// `rustic_core`'s `CheckError` texts (commands/check.rs).  The first test
/// that fits decides: a finding can hold the words of two.
fn pack_trouble(finding: &str) -> PackTrouble {
    // autorewritten
    use PackTrouble as T;
    let starts = |words: &str| finding.starts_with(words);
    let says = |words: &str| finding.contains(words);

    if says(PACK_FILE) {
        return if starts("Cached file ") || starts("Error reading cached file ") {
            T::Cache
        } else if starts("Error reading file ") {
            T::Unreadable
        } else if starts("cold file for hot file ") {
            T::Missing
        } else {
            T::Other
        };
    }

    if starts("error reading pack ") {
        T::Unreadable
    } else if starts("error checking pack ") {
        T::Corrupt
    } else if says(": named to be read, but the index has no such pack") {
        T::NotIndexed
    } else if says(": named to be read, but ")
        || (says("is referenced by the index") && says("but not present"))
    {
        T::Missing
    } else if says("not referenced in index") {
        T::Other
    } else if says("Header length in pack file")
        || says("Header from pack file does not match the index")
        || says("blob type does not match")
        || says("offset in index")
    {
        T::IndexOnly
    } else if says("Hash mismatch")
        || says("data size does not match")
        || says("size computed by index")
        || says("Actual uncompressed length")
    {
        T::Corrupt
    } else {
        T::Other
    }
}

/// The pack a check FINDING names: `... pack ID ...`, `hot pack ID`, or
/// `Type: Pack, Id: ID`.
fn named_pack(finding: &str) -> Option<String> {
    if let Some((_, rest)) = finding.split_once(PACK_FILE) {
        return leading_id(rest);
    }
    finding
        .match_indices("pack ")
        // "pack" as a word of its own (not "unpack", "packs").
        .filter(|(at, _)| !finding[..*at].ends_with(char::is_alphanumeric))
        .find_map(|(at, pack)| leading_id(&finding[at + pack.len()..]))
}

/// The ID, whole or shortened, that TEXT starts with, in lower case.
fn leading_id(text: &str) -> Option<String> {
    let digits = text.split(|c: char| !c.is_ascii_hexdigit()).next()?;
    let id = digits.to_ascii_lowercase();
    is_id_prefix(&id).then_some(id)
}

/// Whether a backup's `[WARN]` line (W, its level taken off) is about its
/// parent snapshot, not about the system's files: `rustic_core`'s archiver
/// (archiver/parent.rs) gives these when the index lacks blobs the parent
/// used (a damaged pack taken out, open question 19) and reads the file
/// again whole, or when a parent tree can't be loaded and reads that
/// folder without a parent.  Nothing is left out of the snapshot, but
/// rustic-bko 0.12.0+backotter.10 counts each as incomplete, so the backup
/// exits 3 under strict exit.
pub fn is_parent_warning(w: &str) -> bool {
    (w.starts_with("missing blobs in index for unchanged file ")
        && w.ends_with("; re-reading file"))
        || w.starts_with("ignoring error when loading parent tree ")
}

/// Whether a backup that saved its snapshot is partial (Run step 9): it
/// exited 3 (EXIT3), and not only for its parent: UNREADABLE warnings
/// other than the PARENT ones, or source errors (`summary.error_count`).
/// An exit 3 with no warning at all is partial: nothing says it isn't.
pub fn partial(exit3: bool, unreadable: usize, parent: usize, error_count: u64) -> bool {
    let only_for_its_parent = parent > 0 && unreadable == 0 && error_count == 0;
    exit3 && !only_for_its_parent
}

/// Whether `backup --help` (HELP) offers `--add-file`, which every
/// backup needs to carry its own layout (decision 3; bko-stick-backup's
/// check).
pub fn has_add_file(help: &str) -> bool {
    help.contains("--add-file")
}

/// Whether standard error says the repository has no config (rustic's
/// "No repository config file found"): nothing at that path, or, for a
/// REST server, any answer to `HEAD config` but a success (rustic's REST
/// backend takes a 401, 403 or 500 the same as a 404).
pub fn says_no_config(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|l| l.contains("No repository config file found"))
}

/// Whether standard error says the password opens no key.
pub fn says_wrong_password(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        l.contains("The password that has been entered, seems to be incorrect")
            || l.contains("No suitable key found for the given password")
    })
}

/// Whether standard error says the server couldn't be reached at all
/// (rustic's REST backend gives up after its backoff: refused, no route,
/// no such host, TLS).
pub fn says_unreachable(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|l| l.contains("error sending request for url") || l.contains("Backoff failed"))
}

/// Whether `dump`'s standard error says the path isn't in the snapshot
/// (``Node `NAME` not found in tree.``).
pub fn says_not_in_tree(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|l| l.trim_start().starts_with("Node `") && l.contains("` not found in tree"))
}

/// Whether standard error says a repository's file couldn't be written for
/// want of room: the drive full (ENOSPC), a quota used up (EDQUOT), or a
/// rest-server that has either (507).  Not a `[WARN]`: that is the cache's
/// disk, the system's own.
pub fn says_no_room(lines: &[String]) -> bool {
    lines.iter().filter(|l| !l.starts_with("[WARN]")).any(|l| {
        l.contains("(os error 28)")
            || l.contains("(os error 122)")
            || l.contains("507 Insufficient Storage")
    })
}

/// The line that says most about a failure: the `Message:` paragraph's
/// first line, else the last `error:` line, else the last line that isn't
/// rustic's boilerplate.
pub fn last_word(lines: &[String]) -> String {
    // autorewritten
    let message = lines
        .iter()
        .skip_while(|l| l.trim() != "Message:")
        .skip(1)
        .find(|l| !is_boilerplate(l));
    message
        .or_else(|| lines.iter().rfind(|l| l.starts_with("error:")))
        .or_else(|| lines.iter().rfind(|l| !is_boilerplate(l)))
        .map(|l| l.trim().to_string())
        .unwrap_or_default()
}

/// Whether LINE is one rustic writes around any failure, or blank.
fn is_boilerplate(line: &str) -> bool {
    let line = line.trim();
    line.is_empty()
        || line.starts_with("[INFO]")
        || line.starts_with("Backtrace:")
        || line.starts_with("disabled backtrace")
        || line == "Some additional details ..."
        || line.starts_with("For more information, see")
}

/// What a `prune` says it does, in bytes as its sizes round them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneSaid {
    /// What no snapshot uses (`total prune:`, packs in no index among it):
    /// deleted now with `--instant-delete`, else marked.
    pub unused: u64,
    /// What an earlier prune marked at least 23 hours ago (`complete
    /// deletion:`): deleted.
    pub due: u64,
    /// What one marked later (`keep marked:`): deleted too with
    /// `--instant-delete`, else kept until then.
    pub young: u64,
    /// `nothing to do!`: no index written, so nothing was marked, not even
    /// the packs in no index.
    pub idle: bool,
}

/// `prune`'s `[INFO]` lines; None when they don't give all three sizes.
pub fn prune_said(lines: &[String]) -> Option<PruneSaid> {
    // autorewritten
    // What follows WORDS on the first line that starts with them.
    let after = |words: &str| {
        lines
            .iter()
            .find_map(|l| l.strip_prefix("[INFO]")?.trim_start().strip_prefix(words))
    };
    // The size is the line's last column, after counts of packs or blobs.
    let size = |words: &str| size_of(after(words)?.rsplit(',').next()?);
    Some(PruneSaid {
        unused: size("total prune:")?,
        due: size("- complete deletion:")?,
        young: size("- keep marked:")?,
        idle: after("nothing to do!").is_some(),
    })
}

/// A size as rustic writes it (`0 B`, `132.7 MiB`), in bytes.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "rounded to a tenth of its unit already"
)]
fn size_of(text: &str) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    let number: f64 = number.parse().ok()?;
    let power = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
        .iter()
        .position(|u| *u == unit)?;
    let bytes = number * (1u64 << (10 * power)) as f64;
    // f64 also parses "inf", "nan" and "-1".
    (bytes.is_finite() && bytes >= 0.0).then_some(bytes.round() as u64)
}

/// TEXT, an RFC 3339 time (`YYYY-MM-DDTHH:MM:SS[.F][Z|±HH:MM]`), in UTC:
/// seconds since 1970 and nanoseconds.
pub fn utc(text: &str) -> Option<(i64, u32)> {
    // autorewritten
    // By bytes: a slice of TEXT itself could cut a character in two, and
    // panic.
    let (clock, rest) = text.as_bytes().split_first_chunk::<19>()?;
    let [b'-', b'-', b'T' | b't' | b' ', b':', b':'] =
        [clock[4], clock[7], clock[10], clock[13], clock[16]]
    else {
        return None;
    };
    let year = number(&clock[..4], 0..=9999)?;
    let month = number(&clock[5..7], 1..=12)?;
    let day = number(&clock[8..10], 1..=31)?;
    let hour = number(&clock[11..13], 0..=23)?;
    let minute = number(&clock[14..16], 0..=59)?;
    // 60 is a leap second.
    let second = number(&clock[17..], 0..=60)?;

    let (nanos, zone) = match rest.strip_prefix(b".") {
        Some(rest) => fraction(rest)?,
        None => (0, rest),
    };
    let days = days_from_civil(year, month, day);
    let local = days * 86_400 + hour * 3600 + minute * 60 + second;
    Some((local - seconds_east(zone)?, nanos))
}

/// The number DIGITS write, if it is one of ALLOWED.
fn number(digits: &[u8], allowed: std::ops::RangeInclusive<i64>) -> Option<i64> {
    let n = digits.iter().try_fold(0, |n, b| {
        b.is_ascii_digit().then(|| n * 10 + i64::from(b - b'0'))
    })?;
    allowed.contains(&n).then_some(n)
}

/// The fraction of a second TEXT starts with (its digits, at least one),
/// in nanoseconds, those past the ninth cut off; and what follows it.
fn fraction(text: &[u8]) -> Option<(u32, &[u8])> {
    let len = text.iter().take_while(|b| b.is_ascii_digit()).count();
    let (digits, rest) = text.split_at(len);
    let nanos = digits
        .iter()
        .chain(b"000000000")
        .take(9)
        .fold(0, |n, digit| n * 10 + u32::from(digit - b'0'));
    (len > 0).then_some((nanos, rest))
}

/// How far ZONE (`Z` or `±HH:MM`, and nothing after it) is ahead of UTC.
fn seconds_east(zone: &[u8]) -> Option<i64> {
    match zone {
        b"Z" | b"z" => Some(0),
        [sign @ (b'+' | b'-'), hhmm @ ..] if hhmm.len() == 5 && hhmm[2] == b':' => {
            let east = number(&hhmm[..2], 0..=23)? * 3600 + number(&hhmm[3..], 0..=59)? * 60;
            Some(if *sign == b'-' { -east } else { east })
        }
        _ => None,
    }
}

/// Days from 1970-01-01 to Y-M-D (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Counted from 1 March, so that a leap day is its year's last day.
    let (year, month) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    // From March on, five months have 153 days: 31, 30, 31, 30, 31.
    let day_of_year = (153 * month + 2) / 5 + d - 1;
    // 0000-03-01 is 719,468 days before 1970-01-01.
    year * 365 + leap_days + day_of_year - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";
    const B: &str = "7c2c22f2f2304352068eb776886da960c44e99e24cb02589bc5b3f027edce2af";
    const C: &str = "65a5cd1d78354fedc8867ba09276a2d8a255e86d0f01078072334baef40f1c15";

    fn snap_json(id: &str, time: &str, tags: &str, extra: &str) -> String {
        format!(
            r#"{{"time":"{time}","program_version":"rustic 0.12.0+backotter.8","tree":"e1","paths":["/"],"hostname":"h1","username":"","uid":0,"gid":0,"tags":[{tags}]{extra},"id":"{id}"}}"#
        )
    }

    #[test]
    fn times() {
        assert_eq!(utc("1970-01-01T00:00:00Z"), Some((0, 0)));
        assert_eq!(
            utc("2026-12-16T03:01:04.38034483+01:00"),
            Some((1_797_386_464, 380_344_830))
        );
        assert_eq!(
            utc("2026-12-16T02:01:04.38034483Z").unwrap().0,
            1_797_386_464
        );
        assert_eq!(utc("2000-03-01T00:00:00-00:30").unwrap().0, 951_870_600);
        assert_eq!(
            utc("2026-12-16T03:01:04.1234567891Z").unwrap().1,
            123_456_789
        );
        for bad in [
            "",
            "2026-12-16",
            "2026-12-16T03:01:04",
            "2026-13-16T03:01:04Z",
            "2026-12-16T03:01:04.Z",
            "2026-12-16T03:01:04+0100",
            "2026-12-16T03:01:04Zx",
        ] {
            assert_eq!(utc(bad), None, "{bad}");
        }
    }

    #[test]
    fn snapshots_grouped_or_flat() {
        let grouped = format!(
            r#"[{{"group_key":{{"hostname":"h1","label":"","paths":["/"]}},"snapshots":[{},{}]}}]"#,
            snap_json(
                B,
                "2026-12-16T03:01:05+01:00",
                r#""bko-unchecked""#,
                &format!(r#","original":"{A}""#)
            ),
            snap_json(
                C,
                "2026-12-16T02:01:04Z",
                r#""bko-unchecked","excluded:/x""#,
                r#","summary":{"error_count":2,"files_new":1}"#
            ),
        );
        let s = snapshots(&grouped).unwrap();
        // Oldest first: C (02:01:04Z) before B (02:01:05Z).
        assert_eq!(
            s.iter().map(|s| &s.id[..8]).collect::<Vec<_>>(),
            ["65a5cd1d", "7c2c22f2"]
        );
        assert_eq!(s[0].error_count, 2);
        assert!(s[0].has_tag("excluded:/x"));
        assert_eq!(s[1].original.as_deref(), Some(A));
        assert_eq!(s[1].first_id(), A);
        assert_eq!(s[0].first_id(), C);
        assert_eq!(s[1].paths, ["/"]);
        // Its own ID as its original (rustic-bko's for one never saved
        // anew): none.
        let flat = format!(
            "[{}]\n",
            snap_json(
                A,
                "2026-12-16T03:01:04Z",
                "",
                &format!(r#","original":"{A}""#)
            )
        );
        let f = snapshots(&flat).unwrap();
        assert_eq!(f[0].original, None);
        assert_eq!(f[0].first_id(), A);
        assert_eq!(f[0].tags, Vec::<String>::new());
        assert_eq!(f[0].error_count, 0);
        assert_eq!(snapshots("[]").unwrap(), []);
        for bad in [
            "",
            "{}",
            r#"[{"snapshots":{}}]"#,
            r#"[{"id":"x","time":"2026-12-16T03:01:04Z"}]"#,
            &format!(r#"[{{"id":"{A}"}}]"#),
            &format!(r#"[{{"id":"{A}","time":"2026-12-16T03:01:04Z","tags":"x"}}]"#),
            &format!(r#"[{{"id":"{A}","time":"2026-12-16T03:01:04Z","original":"abc"}}]"#),
        ] {
            assert!(snapshots(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn renamed_as_bko_store() {
        let mk = |id: &str, orig: Option<&str>, t: i64| Snapshot {
            id: id.into(),
            original: orig.map(Into::into),
            tree: String::new(),
            time: String::new(),
            utc: (t, 0),
            hostname: String::new(),
            label: String::new(),
            paths: vec![],
            tags: vec![],
            error_count: 0,
        };
        let snaps = [
            mk(A, None, 1),
            mk(B, Some(C), 2),
            mk(&"d".repeat(64), Some(C), 3),
        ];
        assert_eq!(renamed(&snaps, A).unwrap().id, A);
        assert_eq!(renamed(&snaps, C).unwrap().id, "d".repeat(64));
        assert!(renamed(&snaps, &"e".repeat(64)).is_none());
    }

    /// A tag change on ID is followed to what it saved, also with an older
    /// copy of the snapshot there: the first one itself, or one saved
    /// from it.
    #[test]
    fn retagged_past_an_older_copy() {
        let d = "d".repeat(64);
        let mk = |id: &str, orig: Option<&str>, tag: &str| {
            let orig = orig.map_or_else(String::new, |o| format!(r#","original":"{o}""#));
            let tag = format!(r#","tags":["{tag}"]{orig}"#);
            let s = snap_json(id, "2026-12-16T03:01:04Z", "", &tag);
            snapshot(&json::parse(&s).unwrap()).unwrap()
        };
        let old = mk(A, None, "bko-unchecked");
        let id = |s: Option<&Snapshot>| s.map(|s| s.id.clone());
        // B, first saved as A, now D; A beside it, or not.
        let before = [old.clone(), mk(B, Some(A), "x")];
        let after = [old.clone(), mk(&d, Some(A), "y")];
        assert_eq!(id(retagged(&before, &after, B)), Some(d.clone()));
        assert_eq!(id(retagged(&before[1..], &after[1..], B)), Some(d.clone()));
        // The older copy itself changed, the newer one beside it.
        let after = [before[1].clone(), mk(&d, Some(A), "y")];
        assert_eq!(id(retagged(&before, &after, A)), Some(d));
        // Tagged so already: nothing saved, B as it was.
        assert_eq!(id(retagged(&before, &before, B)), Some(B.into()));
        // Gone, and nothing new; or not there at all.
        assert_eq!(id(retagged(&before, &before[..1], B)), None);
        assert_eq!(id(retagged(&before, &before, C)), None);
    }

    #[test]
    fn configs() {
        let c = repo_config(&format!(
            "{{\"version\":2,\"id\":\"{A}\",\"chunker_polynomial\":\"3f281b98d6bf63\"}}\n"
        ))
        .unwrap();
        assert_eq!(
            c,
            RepoConfig {
                id: A.into(),
                version: 2
            }
        );
        assert!(repo_config("").is_err());
        assert!(repo_config(r#"{"version":2,"id":"eede"}"#).is_err());
        assert!(repo_config(&format!(r#"{{"id":"{A}"}}"#)).is_err());
    }

    #[test]
    fn packs_listed() {
        let out = format!("PackId({A})\n {B}\n\n");
        assert_eq!(pack_ids(&out).unwrap(), [A, B]);
        assert_eq!(pack_ids("").unwrap(), Vec::<String>::new());
        // A line of another form fails the list, never shortens it.
        for bad in [
            format!("PackId({A})\nPackId(short)\n"),
            format!("{A}\nPackId({B}) mark\n"),
            format!("Pack {A}\n"),
        ] {
            assert!(pack_ids(&bad).is_err(), "{bad:?}");
        }
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn check_findings() {
        use PackTrouble as T;
        // As rustic-bko 0.12.0+backotter.8 wrote them for a pack whose
        // bytes were changed, then for the same pack taken out of the
        // index; and rustic_core's other pack findings.
        let err = lines(
            "[INFO] using config /run/bko-backup/archiver-profile.toml\n\
             [ERROR] Cached file Type: Pack, Id: 1d5d6697 is not identical to backend!\n\
             [ERROR] error checking pack 0a5a616e : `rustic_core` experienced an error related to `cryptographic operations`.\n\
             \n\
             Message:\n\
             Data decryption failed, MAC check failed.\n\
             [ERROR] file \"big\" blob a189d4ee is missing in index\n\
             [ERROR] file \"s\" blob 4c47b3e8 is missing in index\n\
             [WARN] pack 0a5a616e not referenced in index. Can be a parallel backup job. To repair: 'rustic repair index'.\n\
             [ERROR] pack 99aa00bb: Hash mismatch. Computed hash: 0123abcd\n\
             [ERROR] pack 12345678 mark: None is referenced by the index with size 1234 but not present! To repair: 'rustic repair index'.\n\
             [ERROR] error reading pack 2222aaaa : `rustic_core` experienced an error related to `the backend`.\n\
             [ERROR] pack 3333bbbb: Header from pack file does not match the index\n\
             [ERROR] pack 4444cccc: No time is set! Run prune to correct this!\n\
             [ERROR] pack 99aa00bb: Hash mismatch. Computed hash: 0123abcd\n\
             error: `rustic_core` experienced an error related to `the repository`.\n",
        );
        let f = findings(&err);
        assert_eq!(
            f.packs
                .iter()
                .map(|p| (p.id.as_str(), p.kind))
                .collect::<Vec<_>>(),
            [
                ("1d5d6697", T::Cache),
                ("0a5a616e", T::Corrupt),
                ("0a5a616e", T::Other),
                ("99aa00bb", T::Corrupt),
                ("12345678", T::Missing),
                ("2222aaaa", T::Unreadable),
                ("3333bbbb", T::IndexOnly),
                ("4444cccc", T::Other),
            ]
        );
        assert_eq!(f.damaged(), ["0a5a616e", "99aa00bb", "12345678"]);
        let u: Vec<_> = f.unreadable().collect();
        assert_eq!(u.len(), 1);
        assert!(u[0].line.contains("`the backend`"), "{:?}", u[0]);
        assert_eq!(f.errors.len(), 10);
        assert_eq!(f.warnings.len(), 1);
        assert_eq!(f.left_out, 0);
        assert_eq!(f.missing_blobs, 2);
        // A stopped backup's leftover pack, and a cache that differs: no
        // damage.
        let benign = findings(&lines(
            "[WARN] pack 0a5a616e not referenced in index. Can be a parallel backup job. To repair: 'rustic repair index'.\n\
             [ERROR] Cached file Type: Pack, Id: 1d5d6697 is not identical to backend!\n",
        ));
        assert_eq!(benign.packs.len(), 2);
        assert_eq!(benign.damaged(), Vec::<&str>::new());
        assert_eq!(findings(&lines("[INFO] all good\n")), Findings::default());
        // Not "pack" as a word, or no ID after it.
        let none = findings(&lines(
            "[ERROR] unpack deadbeef failed\n[ERROR] packs 1234abcd\n[ERROR] pack none\n",
        ));
        assert_eq!(none.packs, Vec::<PackFinding>::new());
    }

    #[test]
    fn named_packs_findings() {
        use PackTrouble as T;
        // As rustic-bko 0.12.0+backotter.10 writes them for
        // --read-data-packs-from.
        let f = findings(&lines(&format!(
            "[INFO] reading the 2 named packs in full, and no other\n\
             [ERROR] pack {A}: named to be read, but the index has no such pack\n\
             [ERROR] pack 12345678 mark: None is referenced by the index with size 9 but not present! To repair: 'rustic repair index'.\n\
             [ERROR] pack {B}: named to be read, but it is not in the repository, only in the index\n"
        )));
        assert_eq!(
            f.packs
                .iter()
                .map(|p| (p.id.as_str(), p.kind))
                .collect::<Vec<_>>(),
            [
                (A, T::NotIndexed),
                ("12345678", T::Missing),
                (B, T::Missing)
            ]
        );
        // Not in the index: stale, a whole read owed, not damage.
        assert_eq!(f.damaged(), ["12345678", B]);
        assert_eq!(f.not_indexed(), [A]);
        assert_eq!(
            findings(&lines("[INFO] x\n")).not_indexed(),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn added() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(
            added_packs(&s(&[A, "x"]), &s(&[B, A, B, "c"])),
            s(&[B, "c"])
        );
        assert_eq!(added_packs(&s(&[A, B]), &s(&[B])), Vec::<String>::new());
        assert_eq!(added_packs(&[], &s(&[A])), s(&[A]));
    }

    #[test]
    fn index_packs_listed() {
        let out = format!(
            "Data PackId({A}) 1234 2026-12-16 10:00:00\nTree {B} 99 \n\nData PackId({A}) 1 x\n"
        );
        assert_eq!(index_pack_ids(&out).unwrap(), [A, B]);
        assert_eq!(index_tree_pack_ids(&out).unwrap(), [B]);
        assert_eq!(index_pack_ids("").unwrap(), Vec::<String>::new());
        for bad in [
            "Data PackId(short) 1 x\n".to_string(),
            format!("{A}\n"),
            "Data\n".to_string(),
        ] {
            assert!(index_pack_ids(&bad).is_err(), "{bad:?}");
            assert!(index_tree_pack_ids(&bad).is_err(), "{bad:?}");
        }
    }

    /// A snapshot whose root tree's pack was taken out: `rustic_core`'s
    /// `ErrorCheckingTrees`, its message on the lines after.
    #[test]
    fn trees_missing_from_the_index() {
        let f = findings(&lines(
            "[ERROR] error checking trees : `rustic_core` experienced an error related to `internal operations`.\n\
             \n\
             Message:\n\
             Tree ID `0a5a616e` not found in index\n\
             [ERROR] check found errors!\n",
        ));
        assert_eq!((f.missing_trees, f.unread_trees), (1, 0));
        assert_eq!(f.missing_blobs, 0);
        // Another tree error (a backend failure) isn't one.
        let f = findings(&lines(
            "[ERROR] error checking trees : `rustic_core` experienced an error related to `backend`.\n\
             Message:\n\
             reading failed\n\
             [WARN] Tree ID `x` not found in index\n\
             Tree ID `0a5a616e` not found in index\n",
        ));
        assert_eq!((f.missing_trees, f.unread_trees), (0, 1));
        let f = findings(&lines(
            "[ERROR] error checking trees : Tree ID `0a5a616e` not found in index\n",
        ));
        assert_eq!((f.missing_trees, f.unread_trees), (1, 0));
    }

    /// What a pack's second read found takes the place of every finding
    /// that names it, and of no other.
    #[test]
    fn packs_read_again() {
        let mut f = findings(&lines(
            "[ERROR] error reading pack aaaaaaaa : the backend\n\
             [ERROR] error checking pack aaaaaaaa : Hash mismatch\n\
             [ERROR] check found errors!\n",
        ));
        assert_eq!(f.damaged(), ["aaaaaaaa"]);
        f.add_packs(findings(&lines(
            "[ERROR] error checking trees : the backend\n\
             [ERROR] error reading pack aaaaaaaa : the backend\n\
             [ERROR] error reading pack bbbbbbbb : the backend\n",
        )));
        assert_eq!(f.packs.len(), 3);
        assert_eq!((f.errors.len(), f.unread_trees), (4, 0));
        let names = std::iter::once("aaaaaaaa".to_string()).collect();
        let lost = PackFinding {
            id: A.into(),
            kind: PackTrouble::Lost,
            line: format!("pack {A}, read once more: Input/output error"),
        };
        let mut again = f.clone();
        again.read_again(&names, vec![lost.clone()]);
        assert_eq!(again.damaged(), [A]);
        assert_eq!(again.unreadable().count(), 1);
        assert_eq!(again.errors.last(), Some(&lost.line));
        // Whole: no finding is left of it.
        f.read_again(&names, Vec::new());
        assert!(f.damaged().is_empty());
        assert_eq!(
            f.errors,
            [
                "check found errors!",
                "error reading pack bbbbbbbb : the backend"
            ]
        );
    }

    #[test]
    fn findings_listed_up_to_a_limit() {
        let mut f = Findings::default();
        f.add("[ERROR] pack 12345678 mark: None is referenced by the index with size 1 but not present!");
        for _ in 0..MAX_LISTED + 5 {
            f.add("[ERROR] file \"x\" blob a189d4ee is missing in index");
        }
        assert_eq!(f.errors.len(), MAX_LISTED);
        assert_eq!(f.left_out, 6);
        assert_eq!(f.missing_blobs, MAX_LISTED + 5);
        assert_eq!(f.damaged(), ["12345678"]);
    }

    #[test]
    fn messages() {
        let absent = lines(
            "[INFO] using config /p.toml\nerror: `rustic_core` experienced an error related to `the configuration`.\n\nMessage:\nNo repository config file found for `rest:http://bko:***@127.0.0.1:18431/auth/r/`. Please check the repository.\n\n\nSome additional details ...\n\nBacktrace:\ndisabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)\n",
        );
        assert!(says_no_config(&absent));
        assert!(!says_wrong_password(&absent));
        assert!(last_word(&absent).starts_with("No repository config file found"));
        let wrong = lines(
            "error: `rustic_core` experienced an error related to `credentials handling`.\n\nMessage:\nThe password that has been entered, seems to be incorrect. No suitable key found for the given password. Please check your password and try again.\n",
        );
        assert!(says_wrong_password(&wrong));
        let gone = lines(
            "[WARN] Error error sending request for url (http://127.0.0.1:9/x/config) at 1s, retrying\nerror: `rustic_core` experienced an error related to `the backend`.\n\nMessage:\nBackoff failed, please check the logs for more information.\n",
        );
        assert!(says_unreachable(&gone));
        assert!(!says_no_config(&gone));
        let node = lines("Message:\nNode `nope` not found in tree.\n\nWe believe this is a bug\n");
        assert!(says_not_in_tree(&node));
        assert!(!says_not_in_tree(&absent));
        assert_eq!(
            last_word(&lines(
                "[INFO] x\nerror: the argument '--json' cannot be used with '--all'\n\nUsage: ...\n"
            )),
            "error: the argument '--json' cannot be used with '--all'"
        );
        assert_eq!(
            last_word(&lines("[INFO] x\nsomething odd\n\n")),
            "something odd"
        );
        assert_eq!(last_word(&[]), "");
        assert!(has_add_file("      --add-file <PATH=FILE>\n"));
        assert!(!has_add_file("      --as-path <PATH>\n"));
    }

    /// A full drive's or server's words, as rustic-bko .10 gives them: the
    /// cause stands far from the message and before the last line.
    #[test]
    fn no_room_left() {
        let drive = "[ERROR] error backing up /run/bko-backup/tree: `rustic_core` experienced an error related to `input/output operations`.\n\nMessage:\nFailed to write to the buffer: `/run/bko-backup/machine/repo/data/9a/9a00-tmp-`. Please check the file and try again.\n\n\nCaused by:\nNo space left on device (os error 28)\n : (source: Os { code: 28, kind: StorageFull, message: \"No space left on device\" })\n\nBacktrace:\ndisabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)\nerror: Not all snapshots were generated successfully!\n";
        assert!(says_no_room(&lines(drive)));
        for (from, to) in [
            (
                "No space left on device (os error 28)",
                "Disk quota exceeded (os error 122)",
            ),
            (
                "No space left on device (os error 28)",
                "HTTP status server error (507 Insufficient Storage) for url (http://127.0.0.1:8000/m/data/9a00)",
            ),
        ] {
            assert!(says_no_room(&lines(&drive.replace(from, to))), "{to}");
        }
        let other = drive.replace(
            "No space left on device (os error 28)",
            "Input/output error (os error 5)",
        );
        assert!(!says_no_room(&lines(&other)));
        // The cache's disk is the system's: a warning, not the target's.
        assert!(!says_no_room(&lines(
            "[WARN] Error in cache backend writing Index,9a00: No space left on device (os error 28)\nerror: something else\n"
        )));
    }

    #[test]
    fn what_a_prune_frees() {
        let said = "[INFO] repository local:/r: password is correct.\n[INFO] to repack:          0 packs,          0 blobs,        0 B\n[INFO] this removes:                         0 blobs,        0 B\n[INFO] to delete:          2 packs,         12 blobs,   30.0 MiB\n[INFO] unindexed:          5 packs,         ?? blobs,  132.7 MiB\n[INFO] total prune:                         12 blobs,  162.7 MiB\n[INFO] remaining:                          118 blobs,   12.1 MiB\n[INFO] unused size after prune:        0 B (0.00% of remaining size)\n[INFO] packs marked for deletion:          3,    1.5 GiB\n[INFO]  - complete deletion:               2,    1.0 GiB\n[INFO]  - keep marked:                     1,  512 KiB\n[INFO]  - recover:                         0,        0 B\n";
        let want = PruneSaid {
            unused: 170_603_315,
            due: 1 << 30,
            young: 512 << 10,
            idle: false,
        };
        assert_eq!(prune_said(&lines(said)), Some(want));
        assert_eq!(
            prune_said(&lines(&format!("{said}[INFO] nothing to do!\n"))),
            Some(PruneSaid { idle: true, ..want })
        );
        assert_eq!(prune_said(&lines(&said.replace("MiB", "MB"))), None);
        assert_eq!(prune_said(&lines("[INFO] nothing to do!\n")), None);
    }

    /// After a damaged pack is taken out, the next backup's parent
    /// warnings make rustic-bko exit 3 with nothing left out: not partial.
    #[test]
    fn parent_warnings_are_not_partial() {
        assert!(is_parent_warning(
            "missing blobs in index for unchanged file /run/bko-backup/tree/etc/a b; re-reading file"
        ));
        assert!(is_parent_warning(
            "ignoring error when loading parent tree 1234abcd: blob not found"
        ));
        assert!(!is_parent_warning(
            "- error: archival /etc/shadow: Permission denied (os error 13)"
        ));
        assert!(!is_parent_warning(
            "missing blobs in index for unchanged file /x"
        ));
        assert!(!partial(false, 3, 0, 1));
        assert!(!partial(true, 0, 2, 0));
        assert!(partial(true, 1, 2, 0));
        assert!(partial(true, 0, 2, 1));
        assert!(partial(true, 0, 0, 0));
    }
}
