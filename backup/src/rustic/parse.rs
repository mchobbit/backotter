//! What rustic-bko writes, read: `snapshots --json`, `backup --json`, `cat
//! config`, `list packs`, `check`'s findings, `backup --help`, and the
//! errors that say a repository or a file isn't there.  Every form here
//! was read from rustic-bko 0.12.0+backotter.8 (docs/design/bko-backup.md,
//! BB2).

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
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether S is an ID or the start of one (8 to 64 lower-case hex
/// digits), as rustic-bko's messages shorten them.
pub fn is_id_prefix(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn text(v: &Value, key: &str, what: &str) -> Result<String, String> {
    v.get_str(key)
        .map(str::to_string)
        .ok_or_else(|| format!("{what}: no {key:?} string"))
}

fn strings(v: &Value, key: &str, what: &str) -> Result<Vec<String>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Arr(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{what}: {key:?} holds a non-string"))
            })
            .collect(),
        Some(_) => Err(format!("{what}: {key:?} isn't a list")),
    }
}

/// One snapshot object.
///
/// # Errors
///
/// A field it must have is missing or of the wrong kind.
pub fn snapshot(v: &Value) -> Result<Snapshot, String> {
    let id = text(v, "id", "snapshot")?;
    if !is_id(&id) {
        return Err(format!("snapshot: id {id:?} isn't an ID"));
    }
    let what = format!("snapshot {}", &id[..8]);
    let original = match v.get("original") {
        None | Some(Value::Null) => None,
        Some(o) => {
            let o = o
                .as_str()
                .filter(|o| is_id(o))
                .ok_or_else(|| format!("{what}: original isn't an ID"))?;
            // `snapshots --json` writes a snapshot never saved anew with
            // its own ID as its original; `backup --json` writes none.
            (o != id).then(|| o.to_string())
        }
    };
    let time = text(v, "time", &what)?;
    let utc = utc(&time).ok_or_else(|| format!("{what}: time {time:?} isn't RFC 3339"))?;
    let error_count = v
        .at(&["summary", "error_count"])
        .map_or(Some(0), Value::as_u64);
    Ok(Snapshot {
        original,
        utc,
        hostname: v.get_str("hostname").unwrap_or_default().to_string(),
        label: v.get_str("label").unwrap_or_default().to_string(),
        paths: strings(v, "paths", &what)?,
        tags: strings(v, "tags", &what)?,
        error_count: error_count
            .ok_or_else(|| format!("{what}: summary.error_count isn't a count"))?,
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
    let v = json::parse(out.trim()).map_err(|e| format!("snapshots --json: {e:?}"))?;
    let Value::Arr(items) = v else {
        return Err("snapshots --json: not a list".into());
    };
    let mut all = Vec::new();
    for item in &items {
        match item.get("snapshots") {
            Some(Value::Arr(group)) => {
                for s in group {
                    all.push(snapshot(s)?);
                }
            }
            Some(_) => return Err("snapshots --json: a group's snapshots isn't a list".into()),
            None => all.push(snapshot(item)?),
        }
    }
    all.sort_by(|a, b| a.utc.cmp(&b.utc).then_with(|| a.id.cmp(&b.id)));
    Ok(all)
}

/// The ID a snapshot first saved as FIRST has now, among SNAPS: FIRST
/// itself while it is there, else the newest snapshot whose `original`
/// is FIRST (bko-store's `renamed`).
pub fn renamed<'a>(snaps: &'a [Snapshot], first: &str) -> Option<&'a Snapshot> {
    if let Some(s) = snaps.iter().find(|s| s.id == first) {
        return Some(s);
    }
    snaps
        .iter()
        .filter(|s| s.original.as_deref() == Some(first))
        .max_by(|a, b| a.utc.cmp(&b.utc))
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
/// No config document, or one without an ID.
pub fn repo_config(out: &str) -> Result<RepoConfig, String> {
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
pub fn pack_ids(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l
                .strip_prefix("PackId(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(l);
            is_id(l).then(|| l.to_string())
        })
        .collect()
}

/// What `check` found, from its standard error (each line already
/// filtered): its `[ERROR]` and `[WARN]` lines, and the packs they name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// The packs a finding names (as written: often the first 8 hex
    /// digits), each once, in order: a pack that failed its read or its
    /// hash, or the index names and the backend hasn't.
    pub packs: Vec<String>,
    /// Blobs a snapshot needs that the index hasn't (`... is missing in
    /// index`): after a pack is taken out of the index, the snapshots
    /// that used it.
    pub missing_blobs: usize,
}

/// `check`'s findings in its standard error LINES.
pub fn findings(lines: &[String]) -> Findings {
    let mut f = Findings::default();
    for l in lines {
        let (is_err, rest) = if let Some(r) = l.strip_prefix("[ERROR] ") {
            (true, r)
        } else if let Some(r) = l.strip_prefix("[WARN] ") {
            (false, r)
        } else {
            continue;
        };
        if is_err {
            f.errors.push(rest.to_string());
        } else {
            f.warnings.push(rest.to_string());
        }
        if rest.contains("is missing in index") {
            f.missing_blobs += 1;
        }
        if let Some(p) = named_pack(rest) {
            if !f.packs.contains(&p) {
                f.packs.push(p);
            }
        }
    }
    f
}

/// The pack a check finding names: `... pack ID ...`, `hot pack ID`, or
/// `Type: Pack, Id: ID`.
fn named_pack(line: &str) -> Option<String> {
    let word = |s: &str| {
        let id: String = s
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        is_id_prefix(&id).then_some(id)
    };
    if let Some(i) = line.find("Type: Pack, Id: ") {
        return word(&line[i + "Type: Pack, Id: ".len()..]);
    }
    let mut at = 0;
    while let Some(i) = line[at..].find("pack ") {
        let start = at + i;
        // "pack" as a word of its own (not "unpack", "packs").
        let before_ok = start == 0
            || !line[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        if before_ok {
            if let Some(id) = word(&line[start + 5..]) {
                return Some(id);
            }
        }
        at = start + 5;
    }
    None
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

/// The line that says most about a failure: the `Message:` paragraph's
/// first line, else the last `error:` line, else the last line that isn't
/// rustic's boilerplate.
pub fn last_word(lines: &[String]) -> String {
    let boiler = |l: &str| {
        let t = l.trim();
        t.is_empty()
            || t.starts_with("[INFO]")
            || t.starts_with("Backtrace:")
            || t.starts_with("disabled backtrace")
            || t == "Some additional details ..."
            || t.starts_with("For more information, see")
    };
    if let Some(i) = lines.iter().position(|l| l.trim() == "Message:") {
        if let Some(m) = lines[i + 1..].iter().find(|l| !boiler(l)) {
            return m.trim().to_string();
        }
    }
    if let Some(e) = lines.iter().rev().find(|l| l.starts_with("error:")) {
        return e.trim().to_string();
    }
    lines
        .iter()
        .rev()
        .find(|l| !boiler(l))
        .map(|l| l.trim().to_string())
        .unwrap_or_default()
}

/// TEXT, an RFC 3339 time (`YYYY-MM-DDTHH:MM:SS[.F][Z|±HH:MM]`), in UTC:
/// seconds since 1970 and nanoseconds.
pub fn utc(text: &str) -> Option<(i64, u32)> {
    let bytes = text.as_bytes();
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = bytes.get(range)?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(digits).ok()?.parse().ok()
    };
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut at = 19;
    let mut nanos: u32 = 0;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        let start = at;
        while let Some(&digit) = bytes.get(at).filter(|c| c.is_ascii_digit()) {
            if at - start < 9 {
                nanos = nanos * 10 + u32::from(digit - b'0');
            }
            at += 1;
        }
        if at == start {
            return None;
        }
        for _ in (at - start)..9 {
            nanos *= 10;
        }
    }
    let offset = match bytes.get(at) {
        Some(b'Z' | b'z') if at + 1 == bytes.len() => 0,
        Some(&sign @ (b'+' | b'-')) if at + 6 == bytes.len() && bytes[at + 3] == b':' => {
            let (oh, om) = (num(at + 1..at + 3)?, num(at + 4..at + 6)?);
            if oh > 23 || om > 59 {
                return None;
            }
            let east = oh * 3600 + om * 60;
            if sign == b'-' { -east } else { east }
        }
        _ => return None,
    };
    let secs =
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some((secs, nanos))
}

/// Days from 1970-01-01 to Y-M-D (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
        let out = format!("PackId({A})\n{B}\nPackId(short)\n\n");
        assert_eq!(pack_ids(&out), [A, B]);
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn check_findings() {
        // As rustic-bko 0.12.0+backotter.8 wrote them for a pack whose
        // bytes were changed, then for the same pack taken out of the
        // index.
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
             error: `rustic_core` experienced an error related to `the repository`.\n",
        );
        let f = findings(&err);
        assert_eq!(f.packs, ["1d5d6697", "0a5a616e", "99aa00bb"]);
        assert_eq!(f.errors.len(), 5);
        assert_eq!(f.warnings.len(), 1);
        assert_eq!(f.missing_blobs, 2);
        assert_eq!(findings(&lines("[INFO] all good\n")), Findings::default());
        // Not "pack" as a word, or no ID after it.
        let none = findings(&lines(
            "[ERROR] unpack deadbeef failed\n[ERROR] packs 1234abcd\n[ERROR] pack none\n",
        ));
        assert_eq!(none.packs, Vec::<String>::new());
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
}
