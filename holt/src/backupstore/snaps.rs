//! The repository's snapshots, as `rustic-bko snapshots --json` lists them,
//! and what the store says of them: backups.txt, which are checked, and the
//! tags that say what one lacks.  As bko-store has it
//! (stick/layer/usr/local/bin/bko-store), from the same input the same bytes.

use crate::json::{self, Value};
use crate::report::rfc3339;
use std::fmt::Write as _;

/// The tag of a backup whose read-back check hasn't passed (yet).
pub const UNCHECKED: &str = "bko-unchecked";
/// The label of a raw volume's image (Linux), until it is merged into its
/// backup: no backup by itself.
const RAW_LABEL: &str = "bko-raw";

/// The tags that say what a snapshot left out, and what a restore will do
/// (bko-store's `LEFT_OUT`): backups.txt's last column.
const LEFT_OUT: [&str; 7] = [
    "excluded:",
    "unlisted:",
    "left-empty:",
    "partial:",
    "degraded:",
    "restore-refused",
    "restore-asks",
];

/// Whether a "checked" backup with TAG is checked, but not whole
/// (bko-store's `not_whole`): each of `LEFT_OUT` but a folder left out by
/// choice (`excluded:/PATH`, but /dev/NAME is a disk of a ZFS pool that
/// wasn't opened) and a partition left empty by choice.
pub fn not_whole(tag: &str) -> bool {
    LEFT_OUT.iter().any(|p| tag.starts_with(p))
        && (!tag.starts_with("excluded:/") || tag.starts_with("excluded:/dev/"))
        && !tag.starts_with("left-empty:")
}

/// NAME in a snapshot's tag (bko-stick-backup's `tag_name`): backslash,
/// blank, tab, newline and comma as fstab writes them.  rustic-bko splits a
/// `--tag` at its commas, and backups.txt is read back by its blanks.
pub fn tag_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '\\' => out.push_str("\\134"),
            ' ' => out.push_str("\\040"),
            '\t' => out.push_str("\\011"),
            '\n' => out.push_str("\\012"),
            ',' => out.push_str("\\054"),
            c => out.push(c),
        }
    }
    out
}

/// Whether S is a snapshot's whole ID: 64 lower-case hex digits.
pub fn is_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A snapshot, as far as the store needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    /// The ID it was first saved with: a tag change saves it anew.
    pub original: Option<String>,
    /// Its time, in seconds since 1970.
    pub time: u64,
    pub hostname: String,
    pub label: String,
    pub tags: Vec<String>,
}

impl Snapshot {
    /// Whether its read-back check hasn't passed.
    pub fn unchecked(&self) -> bool {
        self.tags.iter().any(|t| t == UNCHECKED)
    }
}

/// The snapshots in OUT, `snapshots --json`'s output, oldest first (by
/// time, then ID): an array of snapshots, or of groups, each with its array
/// `snapshots`.
///
/// # Errors
///
/// It isn't such an array, or an entry isn't a snapshot: no list at all then,
/// as one with a backup missing would make backups.txt lose its line.
pub fn parse(out: &str) -> Result<Vec<Snapshot>, String> {
    let bad = |why: &str| format!("the list of snapshots: {why}");
    let doc = json::parse(out.trim()).map_err(|e| bad(&e.to_string()))?;
    let mut all = Vec::new();
    for v in doc.as_array().ok_or_else(|| bad("it isn't an array"))? {
        match v.get("snapshots") {
            Some(g) => {
                let g = g.as_array();
                for v in g.ok_or_else(|| bad("a group's snapshots aren't an array"))? {
                    all.push(snapshot(v).map_err(|e| bad(&e))?);
                }
            }
            None => all.push(snapshot(v).map_err(|e| bad(&e))?),
        }
    }
    all.sort_by(|a, b| (a.time, &a.id).cmp(&(b.time, &b.id)));
    Ok(all)
}

/// The snapshot V, or what is wrong with it.
fn snapshot(v: &Value) -> Result<Snapshot, String> {
    if v.as_object().is_none() {
        return Err("an entry isn't a snapshot".into());
    }
    let id = v.get_str("id").filter(|i| is_id(i));
    let id = id.ok_or("a snapshot's ID isn't one")?.to_string();
    let bad = |k: &str| format!("snapshot {}: bad {k}", &id[..8]);
    // rustic-bko leaves out some that are empty; one that is there is right.
    let some = |k: &str| match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.as_str().map(Some).ok_or_else(|| bad(k)),
    };
    some("tree")?.ok_or_else(|| bad("tree"))?;
    let original = some("original")?.map(str::to_string);
    if original.as_deref().is_some_and(|o| !is_id(o)) {
        return Err(bad("original"));
    }
    let tags = match v.get("tags") {
        None | Some(Value::Null) => Vec::new(),
        Some(t) => t
            .as_array()
            .and_then(|a| a.iter().map(|t| t.as_str().map(str::to_string)).collect())
            .ok_or_else(|| bad("tags"))?,
    };
    Ok(Snapshot {
        original,
        time: some("time")?.and_then(utc).ok_or_else(|| bad("time"))?,
        hostname: some("hostname")?.unwrap_or_default().to_string(),
        label: some("label")?.unwrap_or_default().to_string(),
        tags,
        id,
    })
}

/// The snapshot first saved as FIRST, by the ID it has now (bko-store's
/// `renamed`): FIRST itself while it is there, else the newest whose
/// `original` it is.
pub fn renamed<'a>(snaps: &'a [Snapshot], first: &str) -> Option<&'a Snapshot> {
    snaps
        .iter()
        .find(|s| s.id == first)
        .or_else(|| snaps.iter().rfind(|s| s.original.as_deref() == Some(first)))
}

/// The newest snapshot whose read-back check passed (bko-store's `checked`).
pub fn newest_checked(snaps: &[Snapshot]) -> Option<&Snapshot> {
    snaps.iter().rfind(|s| !s.unchecked())
}

/// T, an RFC 3339 time (a fraction and an offset too), as seconds since
/// 1970; None when it isn't one, or is before 1970.
pub(super) fn utc(t: &str) -> Option<u64> {
    let secs = crate::tz::parse_utc(&format!("{}Z", t.get(..19)?))?;
    let mut rest = t.get(19..)?;
    if let Some(f) = rest.strip_prefix('.') {
        let digits = f.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = f.get(digits..)?;
    }
    let east = match rest {
        "" | "Z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let hm = rest.get(1..)?.replacen(':', "", 1);
            if hm.len() != 4 || !hm.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n: i64 = hm.parse().ok()?;
            sign * (n / 100 * 3600 + n % 100 * 60)
        }
    };
    u64::try_from(secs - east).ok()
}

/// SECS since 1970 as `YYYYMMDDHHMMSS`, UTC.
fn digits(secs: u64) -> String {
    rfc3339(secs).chars().filter(char::is_ascii_digit).collect()
}

/// A run's stamp, which names its folder in `logs/`: `YYYYMMDD-HHMMSS`, UTC.
pub fn stamp(secs: u64) -> String {
    let d = digits(secs);
    let (day, time) = d.split_at(d.len() - 6);
    format!("{day}-{time}")
}

/// A backup's name in backups.txt: `bkoYYMMDDHHMM`, UTC.
pub fn backup_name(s: &Snapshot) -> String {
    let d = digits(s.time);
    format!("bko{}", &d[d.len() - 12..d.len() - 2])
}

/// Whether C is white space to Python's `str.split` and `\s`, by which
/// bko-store writes and reads backups.txt: Unicode's, and the four ASCII
/// separators.
pub(super) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// TAG as one word on its line: any white space or control character in it
/// as `tag_name` writes one (its bytes in octal).  Ours have none; but a tag
/// is what anyone with the repository's password gave it, and a line's end in
/// one would make a line of its own, of a backup there isn't.
fn tag_word(tag: &str) -> String {
    let mut out = String::new();
    for c in tag.chars() {
        if is_space(c) || c.is_control() {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(out, "\\{b:03o}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

const HEAD: &str = "\
# BackOtter: this computer's backups, oldest first.  \"checked\": its
# read-back check passed.  The repository wins where this file differs.
# partial:N: N paths couldn't be read whole; degraded:NAME: the array or
# pool NAME was backed up with a member missing; left-empty:NAME: the
# partition NAME was left empty (a restore makes it again, empty).
# excluded:NAME: the folder or volume NAME was left out; restore-refused:
# a restore will refuse the backup as it is; restore-asks: a restore will
# need a decision.
# name  check  computer  snapshot  [what it left out, and what a restore will do]
";

/// backups.txt for SNAPS (`parse`'s, oldest first): a line for each backup.
/// HOSTNAME: the computer's name, for all of them; else each snapshot's own.
pub fn backups_txt(snaps: &[Snapshot], hostname: Option<&str>) -> String {
    let mut out = HEAD.to_string();
    for s in snaps.iter().filter(|s| s.label != RAW_LABEL) {
        let host = hostname
            .filter(|h| !h.is_empty())
            .or(Some(s.hostname.as_str()).filter(|h| !h.is_empty()))
            .unwrap_or("-");
        out.push_str(&backup_name(s));
        out.push_str(if s.unchecked() {
            "  unchecked  "
        } else {
            "  checked  "
        });
        // Each run of white space as one `_`: the line is read by its blanks.
        let mut gap = false;
        for c in host.chars() {
            let space = is_space(c);
            if !space {
                out.push(c);
            } else if !gap {
                out.push('_');
            }
            gap = space;
        }
        out.push_str("  ");
        out.push_str(&s.id[..8]);
        for t in &s.tags {
            if LEFT_OUT.iter().any(|p| t.starts_with(p)) {
                out.push_str("  ");
                out.push_str(&tag_word(t));
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) fn sid(n: u8) -> String {
        format!("{n:x}").repeat(64)
    }

    /// `snapshots --json` of ROWS: (ID digit, time, tags, original).
    pub(in super::super) fn listed(rows: &[(u8, &str, &[&str], Option<u8>)]) -> String {
        let one = |(n, time, tags, original): &(u8, &str, &[&str], Option<u8>)| {
            let tags: Vec<String> = tags.iter().map(|t| format!("{t:?}")).collect();
            let o = original.map_or(String::new(), |o| format!(r#""original":"{}","#, sid(o)));
            format!(
                r#"{{"time":"{time}","tree":"t","paths":["/"],"hostname":"beastie",{o}"tags":[{}],"id":"{}"}}"#,
                tags.join(","),
                sid(*n)
            )
        };
        let rows: Vec<String> = rows.iter().map(one).collect();
        format!(
            r#"[{{"group_key":{{"hostname":"beastie"}},"snapshots":[{}]}}]"#,
            rows.join(",")
        )
    }

    #[test]
    fn snapshots_oldest_first_and_by_their_first_id() {
        let l = listed(&[
            (3, "2026-12-27T10:00:00.123456789+01:00", &[UNCHECKED], None),
            (2, "2026-12-27T08:59:59Z", &["partial:2"], Some(9)),
            (1, "2026-12-20T00:00:00-0230", &[], None),
        ]);
        let s = parse(&l).unwrap();
        let ids: Vec<&str> = s.iter().map(|s| &s.id[..1]).collect();
        assert_eq!(ids, ["1", "2", "3"]);
        assert_eq!(renamed(&s, &sid(9)).unwrap().id, sid(2));
        assert_eq!(renamed(&s, &sid(3)).unwrap().id, sid(3));
        assert!(renamed(&s, &sid(7)).is_none());
        assert_eq!(newest_checked(&s).unwrap().id, sid(2));
        // Not grouped, and none.
        let bare = format!(
            r#"[{{"id":"{}","tree":"t","time":"2026-12-27T08:59:59Z","original":null}}]"#,
            sid(4)
        );
        assert_eq!(parse(&bare).unwrap()[0].id, sid(4));
        assert_eq!(parse("[]").unwrap(), []);
    }

    #[test]
    fn a_list_that_isnt_whole_is_none() {
        let good = format!(
            r#"{{"id":"{}","tree":"t","time":"2026-12-27T08:59:59Z","hostname":"h","tags":["a"]}}"#,
            sid(1)
        );
        parse(&format!("[{good}]")).unwrap();
        // No array: a snapshot by itself, a group, an error's document.
        for bad in [
            "oops",
            "",
            "null",
            "{}",
            &good,
            &format!(r#"{{"snapshots":[{good}]}}"#),
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        // A good one beside each of these doesn't make a list of it.
        for (is, bad, why) in [
            (sid(1), "zz".to_string(), "ID isn't one"),
            (r#""tree":"t","#.into(), String::new(), "bad tree"),
            ("2026-12-27T08".into(), "yesterday".into(), "bad time"),
            (r#""time""#.into(), r#""when""#.into(), "bad time"),
            (r#""h""#.into(), "5".into(), "bad hostname"),
            (r#"["a"]"#.into(), r#""a""#.into(), "bad tags"),
            (r#"["a"]"#.into(), "[1]".into(), "bad tags"),
            (
                r#""tags""#.into(),
                r#""original":"x","tags""#.into(),
                "bad original",
            ),
        ] {
            let other = good.replace(&is, &bad);
            assert_ne!(other, good);
            for l in [
                format!("[{good},{other}]"),
                format!(r#"[{{"group_key":{{}},"snapshots":[{good},{other}]}}]"#),
            ] {
                assert!(parse(&l).unwrap_err().contains(why), "{l}");
            }
        }
        for odd in ["1", "null", "{}", r#"{"snapshots":{}}"#, "[]"] {
            assert!(parse(&format!("[{good},{odd}]")).is_err(), "{odd}");
        }
    }

    #[test]
    fn a_tag_makes_no_line_and_no_word_of_its_own() {
        let mut s = parse(&listed(&[(1, "2026-12-20T01:02:03Z", &[], None)])).unwrap();
        let lines = backups_txt(&s, None).lines().count();
        for (tag, word) in [
            (
                "partial:1\nbko2612270000  checked  x  22222222",
                "partial:1\\012bko2612270000\\040\\040checked\\040\\040x\\040\\04022222222",
            ),
            ("degraded:a\r\u{b}\u{1b}b", "degraded:a\\015\\013\\033b"),
            (
                "degraded:\u{85}\u{2028}ü",
                "degraded:\\302\\205\\342\\200\\250ü",
            ),
            ("excluded:/mnt/My\\040Data", "excluded:/mnt/My\\040Data"),
        ] {
            s[0].tags = vec![tag.into()];
            let t = backups_txt(&s, None);
            assert_eq!(t.lines().count(), lines);
            let words: Vec<&str> = t.lines().last().unwrap().split("  ").collect();
            assert_eq!(words[3..], ["11111111", word]);
        }
    }

    #[test]
    fn times() {
        assert_eq!(utc("1970-01-02T00:00:00Z"), Some(86400));
        assert_eq!(utc("1970-01-02T00:00:00.5+01:00"), Some(82800));
        assert_eq!(utc("1970-01-02T00:00:00-0130"), Some(91800));
        assert_eq!(utc("1970-01-02T00:00:00"), Some(86400));
        for bad in [
            "",
            "1970-01-02",
            "1970-13-02T00:00:00Z",
            "1970-01-02T00:00:00.Z",
            "1970-01-02T00:00:00+1",
            "1970-01-02T00:00:00 Z",
            "1969-12-31T23:59:59Z",
            "1970-01-02T00:00:0é",
        ] {
            assert_eq!(utc(bad), None, "{bad}");
        }
        assert_eq!(stamp(1_798_365_723), "20261227-100203");
    }

    #[test]
    fn a_line_for_each_backup() {
        let l = listed(&[
            (
                1,
                "2026-12-20T01:02:03Z",
                &["excluded:/home", "chosen:/home", "other"],
                None,
            ),
            (2, "2026-12-21T01:02:03Z", &[UNCHECKED, "partial:3"], None),
        ]);
        let mut s = parse(&l).unwrap();
        let t = backups_txt(&s, None);
        let rows: Vec<&str> = t.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(
            rows,
            [
                "bko2612200102  checked  beastie  11111111  excluded:/home",
                "bko2612210102  unchecked  beastie  22222222  partial:3",
            ]
        );
        let t = backups_txt(&s, Some("my \t pc"));
        assert!(t.contains("  checked  my_pc  11111111"), "{t}");
        s[1].label = RAW_LABEL.into();
        s[0].hostname.clear();
        let t = backups_txt(&s, Some(""));
        assert!(
            t.ends_with("\nbko2612200102  checked  -  11111111  excluded:/home\n"),
            "{t}"
        );
    }

    #[test]
    fn tags_that_make_a_backup_less_than_whole() {
        for t in [
            "partial:1",
            "degraded:tank",
            "excluded:tank/vm",
            "excluded:/dev/sdb",
            "unlisted:volumes",
            "unlisted:boot-environments",
            "restore-refused",
            "restore-asks",
        ] {
            assert!(not_whole(t), "{t}");
            // And its line in backups.txt has it.
            let all = parse(&listed(&[(1, "2027-01-02T10:00:00Z", &[t], None)])).unwrap();
            assert!(
                backups_txt(&all, None).ends_with(&format!("  {t}\n")),
                "{t}"
            );
        }
        for t in [
            "excluded:/home",
            "excluded:/devel",
            "chosen:/home",
            "left-empty:da0p3",
            "bko-unchecked",
            "mine",
        ] {
            assert!(!not_whole(t), "{t}");
        }
        assert_eq!(
            tag_name("/mnt/My Data,\\\t\n"),
            "/mnt/My\\040Data\\054\\134\\011\\012"
        );
    }
}
