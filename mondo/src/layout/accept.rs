//! `--check` and `--accept`: a layout from a file against the backup.

use super::assemble::{DRAFT, READY, SCHEMA};
use super::facts::Facts;
use super::verify::pointer;
use super::{Answers, Edit, Stop, make, verify};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use crate::sha256;

/// A file that can be used, and what is still open in it.
#[derive(Debug, Clone)]
pub struct Judged {
    /// The layout made again, with the file's own answers.  Its open points
    /// count, not the file's.
    pub made: Value,
    pub edits: Vec<Edit>,
    pub token: String,
    /// The file's `accepted.sha256` is the token, and its format says so.
    pub accepted: bool,
    /// By its format bko-holt loads it.
    pub loads: bool,
}

impl Judged {
    /// Whether the user's acceptance is wanting: exit 4.  Also for a draft
    /// with nothing open, which only `--accept` can turn into a layout.
    pub fn open(&self) -> bool {
        !self.accepted && (!self.loads || !self.edits.is_empty() || wanting(&self.made))
    }

    /// Whether bko-holt would load what nobody has accepted: the file was
    /// changed after `--accept`, or its format by hand.
    pub fn slipped(&self) -> bool {
        self.open() && self.loads
    }
}

/// Whether MADE has something only the user can say yes to.
pub fn wanting(made: &Value) -> bool {
    let any = |key| !made.arr_at(&["mondo", key]).is_empty();
    any("open") || any("answers")
}

fn bad(why: &str) -> Stop {
    Refusal::new("layout_bad", format!("the layout can't be used: {why}")).into()
}

/// Steps 1 to 5 of `--check`.
///
/// # Errors
///
/// `not_a_layout`, `layout_other_backup`, `layout_bad`, or a refusal of
/// `make`'s.
pub fn judge(file: &Value, facts: &Facts) -> Result<Judged, Stop> {
    // autoreviewed: original kept
    let format = file.get_str("format");
    let mondo = file
        .get("mondo")
        .filter(|_| matches!(format, Some(DRAFT | READY)));
    let schema = mondo.and_then(|m| m.get_u64("schema"));
    let (Some(mondo), Some(SCHEMA)) = (mondo, schema) else {
        // The first version's: bko-holt loads those, whoever accepted them.
        let text = match schema {
            Some(1) => {
                "the layout was made by an older bko-mondo, which let bko-holt load what nobody \
                 had accepted.  Don't load it: make it again with `bko-mondo layout --output`, \
                 and accept that one"
            }
            _ => "the file isn't a layout that this version of `bko-mondo layout` made",
        };
        let code = if schema == Some(1) {
            "layout_old"
        } else {
            "not_a_layout"
        };
        return Err(Refusal::new(code, text).into());
    };
    other(mondo, facts)?;
    // `load` takes the first of two and a reader may see the second.
    if let Some(path) = twice(file, "", 0) {
        return Err(bad(&format!("{} has a key twice", show(path.as_bytes()))));
    }
    // Written out it is `null`, and so no edit that could be shown.
    if let Some(path) = endless(file, "") {
        let path = show(path.as_bytes());
        return Err(bad(&format!("{path} is a number too big for any reader")));
    }
    let list = mondo.get("answers").and_then(Value::as_array);
    let list = list.ok_or_else(|| bad("its answers aren't a list of texts"))?;
    let answers: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
    if answers.len() != list.len() {
        return Err(bad("its answers aren't a list of texts"));
    }
    let answers = Answers::parse(&answers).map_err(|e| bad(&e))?;
    let faults = verify::structure(file);
    if let Some(f) = faults.first() {
        let more = match faults.len() {
            1 => String::new(),
            n => format!(" (and {} more)", n - 1),
        };
        let mut stop = bad(&format!("{}: {}{more}", show(f.path.as_bytes()), f.text));
        stop.faults = faults;
        return Err(stop);
    }
    let made = make::make(facts, &answers).map_err(|mut stop| {
        if stop.why.code == make::USAGE {
            stop.why = bad(&stop.why.text).why;
        }
        stop
    })?;
    let edits = compare(file, &made);
    let token = token(file, &made, &edits);
    let loads = format == Some(READY);
    let accepted = loads && mondo.str_at(&["accepted", "sha256"]) == Some(&token);
    Ok(Judged {
        made,
        edits,
        token,
        accepted,
        loads,
    })
}

fn other(mondo: &Value, facts: &Facts) -> Result<(), Stop> {
    // autoreviewed: original kept
    let get = |k| mondo.str_at(&["backup", k]);
    let serial = facts.serial.as_deref();
    let same = get("records_sha256") == Some(&facts.records_sha256);
    if same && get("serial") == serial && !facts.records_sha256.is_empty() {
        return Ok(());
    }
    let of = |s: Option<&str>| s.map_or_else(|| "none".into(), |s| show(s.as_bytes()));
    let text = format!(
        "the layout is of another backup (serial {}, these media: {})",
        of(get("serial")),
        of(serial)
    );
    Err(Refusal::new("layout_other_backup", text).into())
}

/// Where V has a key twice.  Also where it is too deep to look any further.
fn twice(v: &Value, path: &str, depth: u32) -> Option<String> {
    // autorewritten
    if depth > 64 {
        return Some(path.into());
    }
    match v {
        Value::Arr(all) => {
            let mut all = all.iter().enumerate();
            all.find_map(|(i, v)| twice(v, &format!("{path}/{i}"), depth + 1))
        }
        Value::Obj(all) => {
            let mut seen = std::collections::BTreeSet::new();
            all.iter().find_map(|(k, v)| {
                let path = format!("{path}/{}", pointer(k));
                if seen.insert(k) {
                    twice(v, &path, depth + 1)
                } else {
                    Some(path)
                }
            })
        }
        _ => None,
    }
}

/// Where V has a number like `1e999`.  `twice` has seen to the depth.
fn endless(v: &Value, path: &str) -> Option<String> {
    // autorewritten
    match v {
        Value::Float(n) if !n.is_finite() => Some(path.into()),
        Value::Arr(all) => {
            let mut all = all.iter().enumerate();
            all.find_map(|(i, v)| endless(v, &format!("{path}/{i}")))
        }
        Value::Obj(all) => {
            let mut all = all.iter();
            all.find_map(|(k, v)| endless(v, &format!("{path}/{}", pointer(k))))
        }
        _ => None,
    }
}

/// V without its `mondo` block and its format.  That one only says whether
/// the rest was accepted, so an acceptance can't be of it: `judge` holds the
/// two to each other.
fn bare(v: &Value) -> Value {
    let Value::Obj(all) = v else {
        return v.clone();
    };
    let own = all.iter().filter(|(k, _)| k != "mondo" && k != "format");
    Value::Obj(own.cloned().collect())
}

/// Where FILE isn't MADE, without the `mondo` blocks and the formats.
pub fn compare(file: &Value, made: &Value) -> Vec<Edit> {
    let mut edits = Vec::new();
    walk(Some(&bare(file)), Some(&bare(made)), "", &mut edits);
    edits
}

/// Adds to OUT where FILE isn't MADE, both found at PATH.  `None`: not there.
fn walk(file: Option<&Value>, made: Option<&Value>, path: &str, out: &mut Vec<Edit>) {
    // autorewritten
    match (file, made) {
        (Some(file @ Value::Obj(in_file)), Some(made @ Value::Obj(in_made))) => {
            let below = |key: &str| format!("{path}/{}", pointer(key));
            for (key, m) in in_made {
                walk(file.get(key), Some(m), &below(key), out);
            }
            for (key, f) in in_file.iter().filter(|(k, _)| made.get(k).is_none()) {
                walk(Some(f), None, &below(key), out);
            }
        }
        (Some(Value::Arr(file)), Some(Value::Arr(made))) => {
            for i in 0..file.len().max(made.len()) {
                walk(file.get(i), made.get(i), &format!("{path}/{i}"), out);
            }
        }
        // Text for text: 1 and 1.0 aren't the same to every reader.
        (Some(file), Some(made)) if file.compact() == made.compact() => {}
        _ => out.push(Edit {
            path: path.into(),
            made: made.cloned(),
            file: file.cloned(),
        }),
    }
}

/// The edits as the report has them.
pub fn edits(all: &[Edit]) -> Value {
    // autorewritten
    let one = |e: &Edit| {
        Obj::new()
            .set("path", e.path.as_str())
            .set("made", e.made.clone())
            .set("file", e.file.clone())
            // Null in the file isn't the same as not there.
            .set("in_made", e.made.is_some())
            .set("in_file", e.file.is_some())
            .build()
    };
    Value::Arr(all.iter().map(one).collect())
}

/// What an acceptance of FILE is for: its values and answers, MADE's backup
/// and open points, EDITS.  In lower-case hex.
pub fn token(file: &Value, made: &Value, all: &[Edit]) -> String {
    // autorewritten
    let records = made.at(&["mondo", "backup", "records_sha256"]);
    // Sorted: another order of the same answers or points is no news.
    let mut answers = made.arr_at(&["mondo", "answers"]).to_vec();
    answers.sort_by_cached_key(Value::compact);
    let mut open = made.arr_at(&["mondo", "open"]).to_vec();
    open.sort_by_cached_key(|point| {
        let code = point.get_str("code").unwrap_or("").to_string();
        let paths = point.get("paths").map(Value::compact);
        (code, paths, point.compact())
    });

    let mut bytes = Vec::new();
    for part in [
        "bko-mondo layout 2".to_string(),
        bare(file).compact(),
        records.unwrap_or(&Value::Null).compact(),
        Value::Arr(answers).compact(),
        Value::Arr(open).compact(),
        edits(all).compact(),
    ] {
        // With its length no part can run into the next.
        bytes.extend(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        bytes.extend(part.as_bytes());
    }
    sha256::hex(&bytes)
}

/// FILE as it stands: its own values, with the `mondo` block and the format
/// worked out now.  Whoever shows its open points to the user must not show the
/// file's; and whoever writes this down must not get something to load.
#[must_use]
pub fn current(file: &Value, judged: &Judged) -> Value {
    let accepted = file.at(&["mondo", "accepted"]).filter(|_| judged.accepted);
    let format = if judged.open() { DRAFT } else { READY };
    marked(file, judged, accepted.cloned(), format)
}

/// FILE, accepted at WHEN: what `--accept` writes.
#[must_use]
pub fn accept(file: &Value, judged: &Judged, when: &str) -> Value {
    let accepted = Obj::new()
        .set("when", when)
        .set("sha256", judged.token.as_str());
    marked(file, judged, Some(accepted.build()), READY)
}

/// FILE's own values, with the `mondo` block that was made, ACCEPTED in it,
/// and FORMAT.
fn marked(file: &Value, judged: &Judged, accepted: Option<Value>, format: &str) -> Value {
    let mut mondo = judged.made.get("mondo").cloned().unwrap_or(Value::Null);
    mondo.put("accepted", accepted);
    let mut out = file.clone();
    out.put("mondo", mondo);
    out.put("format", format);
    out
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Found, lvm};
    use super::*;
    use crate::json;

    const WHEN: &str = "2026-12-22T12:30:00Z";

    fn value(text: &str) -> Value {
        json::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn checked(file: &Value, f: &Facts) -> Judged {
        judge(file, f).unwrap_or_else(|s| panic!("{s:#?}"))
    }

    fn code(file: &Value, f: &Facts) -> &'static str {
        judge(file, f).unwrap_err().why.code
    }

    /// Why FILE is no layout of `ubuefi`'s that can be used.
    fn why(file: &Value) -> String {
        let why = judge(file, &ubuefi()).unwrap_err().why;
        assert_eq!(why.code, "layout_bad", "{}", why.text);
        let text = why.text.strip_prefix("the layout can't be used: ");
        text.unwrap_or_else(|| panic!("{}", why.text)).to_string()
    }

    /// FILE, accepted as it is.
    fn accepted_as(file: &Value, f: &Facts) -> Value {
        accept(file, &checked(file, f), WHEN)
    }

    /// `ubuefi`'s layout, accepted.
    fn accepted() -> Value {
        accepted_as(&made(&ubuefi(), &[]), &ubuefi())
    }

    /// Adds KEY to an object, also one that it has.
    fn add(object: &mut Value, key: &str, v: impl Into<Value>) {
        let Value::Obj(all) = object else {
            panic!("no object for {key}");
        };
        all.push((key.into(), v.into()));
    }

    // ---- the verdict

    #[test]
    fn a_layout_is_open_until_it_is_accepted() {
        // autorewritten
        let f = ubuefi();
        let file = made(&f, &[]);
        let j = checked(&file, &f);
        assert!(j.open() && !j.accepted && j.edits.is_empty());
        assert_eq!(j.token.len(), 64);
        let file = accept(&file, &j, WHEN);
        let j = checked(&file, &f);
        assert!(j.accepted && !j.open());
        assert_eq!(at(&file, "/mondo/accepted/when").as_str(), Some(WHEN));
        // It goes through a file, and one written another way is still the
        // same layout.
        for text in [file.pretty(), file.compact()] {
            assert!(!checked(&value(&text), &f).open());
        }
    }

    #[test]
    fn what_needs_a_yes() {
        // autorewritten
        let edit = Edit {
            path: "/x".into(),
            made: None,
            file: None,
        };
        let nothing = r#"{"mondo": {"open": [], "answers": []}}"#;
        let point = r#"{"mondo": {"open": [{}], "answers": []}}"#;
        let answer = r#"{"mondo": {"open": [], "answers": ["a=b"]}}"#;
        for (made, edits, loads, needs) in [
            (nothing, vec![], true, false),
            // Only `--accept` can make a layout of a draft.
            (nothing, vec![], false, true),
            (nothing, vec![edit], true, true),
            (point, vec![], true, true),
            (answer, vec![], true, true),
        ] {
            let mut j = Judged {
                made: value(made),
                edits,
                token: String::new(),
                accepted: false,
                loads,
            };
            assert_eq!(wanting(&j.made), made != nothing);
            assert_eq!(j.open(), needs, "{j:?}");
            assert_eq!(j.slipped(), needs && loads, "{j:?}");
            j.accepted = true;
            assert!(!j.open() && !j.slipped(), "{j:?}");
        }
        assert!(!wanting(&value("{}")));
    }

    #[test]
    fn a_change_after_the_acceptance_undoes_it() {
        // autorewritten
        let f = ubuefi();
        for (path, to) in [
            ("/storage/disks/0/partitions/1/content/inodes", "999745"),
            ("/host/hostname", "\"other\""),
            ("/storage/fstab/1/options", "\"umask=0077\""),
        ] {
            let mut file = accepted();
            set(&mut file, path, value(to));
            let j = checked(&file, &f);
            assert!(j.open(), "{path}");
            assert_eq!(j.edits.len(), 1);
            assert_eq!(j.edits[0].path, path);
            assert_eq!(j.edits[0].file.as_ref().unwrap().compact(), to);
            // Then it can be accepted as it is.
            let j = checked(&accept(&file, &j, WHEN), &f);
            assert!(!j.open() && j.edits.len() == 1);
        }
    }

    #[test]
    fn a_key_added_or_taken_away_is_a_change() {
        // autorewritten
        let f = ubuefi();
        let mut file = accepted();
        file.put("more", value("[1]"));
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(j.edits[0].path, "/more");
        assert_eq!(j.edits[0].made, None);

        let mut file = accepted();
        set(&mut file, "/host", Obj::new());
        let j = checked(&file, &f);
        assert_eq!(j.edits[0].path, "/host/hostname");
        assert_eq!(j.edits[0].file, None);

        // A null isn't the same as nothing.
        let mut file = accepted();
        let disk = file.at_mut(&["storage", "disks", "0"]).unwrap();
        assert!(disk.get("wwid").unwrap().is_null());
        if let Value::Obj(all) = disk {
            all.retain(|(k, _)| k != "wwid");
        }
        assert_eq!(checked(&file, &f).edits.len(), 1);
    }

    #[test]
    fn the_files_own_list_of_open_points_counts_for_nothing() {
        // autorewritten
        let f = ubuefi();
        let mut file = made(&f, &[]);
        set(&mut file, "/mondo/open", Value::Arr(Vec::new()));
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(open(&j.made), ["efi_entry", "ext_features"]);
        // Nor does an acceptance somebody typed in, whatever the format.
        for format in [DRAFT, READY] {
            set(&mut file, "/format", format);
            for hash in [
                String::new(),
                "0".repeat(64),
                j.token[1..].to_string(),
                j.token.to_uppercase(),
            ] {
                let accepted = Obj::new().set("when", "x").set("sha256", hash);
                set(&mut file, "/mondo/accepted", accepted);
                let j = checked(&file, &f);
                assert!(j.open() && !j.accepted);
            }
        }
    }

    #[test]
    fn a_new_open_point_undoes_the_acceptance() {
        // As a later version would find one more: the backup is the same.
        let file = accepted();
        let mut f = ubuefi();
        f.df_inodes = Found::Absent;
        let j = checked(&file, &f);
        assert!(j.open());
        assert!(open(&j.made).contains(&"ext_inodes"));
    }

    #[test]
    fn answers_are_taken_from_the_file_and_need_a_yes() {
        // autorewritten
        let mut f = deb();
        f.names.kept.retain(|n, _| !n.contains("initramfs"));
        let file = made(&f, &["boot.generator=dracut"]);
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(j.made.arr_at(&["mondo", "answers"]).len(), 1);
        let mut file = accept(&file, &j, WHEN);
        assert!(!checked(&file, &f).open());
        // Another answer in the file: another layout.
        let other = r#"["boot.generator=initramfs-tools"]"#;
        set(&mut file, "/mondo/answers", value(other));
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(j.edits[0].path, "/boot/initramfs/generator");
        // Without it something is missing again, and the refusal is `make`'s.
        set(&mut file, "/mondo/answers", Value::Arr(Vec::new()));
        let stop = judge(&file, &f).unwrap_err();
        assert_eq!(stop.why.code, "needs_answer");
        assert_eq!(stop, stopped(&f, &[]));
        for wrong in [
            "[1]",
            "3",
            "[\"x=y\"]",
            "[\"boot.generator=dracut\", \"vdz9.start=5\"]",
            "[\"vda.table=gpt\"]",
        ] {
            set(&mut file, "/mondo/answers", value(wrong));
            assert_eq!(code(&file, &f), "layout_bad", "{wrong}");
        }
    }

    // ---- what is refused

    #[test]
    fn what_is_no_layout_of_ours() {
        // autorewritten
        let f = ubuefi();
        for text in [
            "{}",
            "[]",
            "3",
            r#"{"format": "bko-holt", "schema": 1}"#,
            r#"{"format": "bko-holt", "mondo": 2}"#,
            r#"{"format": "bko-holt", "mondo": {"schema": "2"}}"#,
            r#"{"format": "bko-holt", "mondo": {"schema": 2.0}}"#,
            // Of two the first counts.
            r#"{"format": "bko-holt", "mondo": null, "mondo": {"schema": 2}}"#,
            // An old one has our format too.
            r#"{"format": "bko-mondo", "mondo": {"schema": 1}}"#,
        ] {
            assert_eq!(code(&value(text), &f), "not_a_layout", "{text}");
        }
        let mut file = accepted();
        set(&mut file, "/mondo/schema", 3u64);
        assert_eq!(code(&file, &f), "not_a_layout");
        // bko-holt takes its own old name too.
        for format in ["bko-laydump", "bko-mondo", ""] {
            let mut file = accepted();
            set(&mut file, "/format", format);
            assert_eq!(code(&file, &f), "not_a_layout", "{format}");
        }
    }

    #[test]
    fn the_first_versions_layouts_have_to_be_made_again() {
        for format in [DRAFT, READY] {
            let mut file = accepted();
            set(&mut file, "/format", format);
            set(&mut file, "/mondo/schema", 1u64);
            let why = judge(&file, &ubuefi()).unwrap_err().why;
            assert_eq!(why.code, "layout_old");
            assert!(why.text.contains("make it again with"), "{}", why.text);
        }
    }

    #[test]
    fn another_backups_layout_is_refused() {
        // autorewritten
        let file = accepted();
        let refused = |file: &Value, f: &Facts, serials: &str| {
            let why = judge(file, f).unwrap_err().why;
            assert_eq!(why.code, "layout_other_backup");
            let want = format!("the layout is of another backup ({serials})");
            assert_eq!(why.text, want);
        };
        refused(&file, &deb(), "serial ubuefi-1, these media: deb-1");
        let mut f = ubuefi();
        f.serial = Some("an\nother".into());
        refused(&file, &f, "serial ubuefi-1, these media: an\\012other");
        f.serial = None;
        refused(&file, &f, "serial ubuefi-1, these media: none");
        // The same serial, made at another time.
        let mut f = ubuefi();
        f.records_sha256 = "0".repeat(64);
        refused(&file, &f, "serial ubuefi-1, these media: ubuefi-1");
        // Two without a hash needn't be the same.
        f.records_sha256 = String::new();
        let mut file = accepted();
        set(&mut file, "/mondo/backup/records_sha256", "");
        refused(&file, &f, "serial ubuefi-1, these media: ubuefi-1");

        let mut file = accepted();
        set(&mut file, "/mondo/backup/serial", Value::Null);
        refused(&file, &ubuefi(), "serial none, these media: ubuefi-1");
        // With no serial on either side the records tell.
        let mut f = ubuefi();
        f.serial = None;
        checked(&file, &f);
    }

    #[test]
    fn a_layout_that_cannot_be_used_is_bad_whoever_accepted_it() {
        // autorewritten
        let f = ubuefi();
        let mut file = accepted();
        let start = "/storage/disks/0/partitions/1/start_lba";
        set(&mut file, start, 2048u64);
        assert_eq!(file.get_str("format"), Some(READY));
        let s = judge(&file, &f).unwrap_err();
        assert_eq!(s.why.code, "layout_bad");
        assert!(!s.faults.is_empty());

        // The text has the first fault, the list all of them.
        let mut file = accepted();
        let fault = "has a control character, or is 4 KiB or longer";
        for (key, more) in [("b\n", ""), ("a", " (and 1 more)"), ("c", " (and 2 more)")] {
            file.put(key, "\t");
            assert_eq!(why(&file), format!("/b\\012: {fault}{more}"));
        }
        let faults = judge(&file, &f).unwrap_err().faults;
        let paths: Vec<&str> = faults.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["/b\n", "/a", "/c"]);
    }

    #[test]
    fn a_key_that_is_there_twice_is_refused() {
        // autorewritten
        // `load` takes the first of two, a reader perhaps the second.
        let text = accepted().compact();
        let text = text.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1);
        assert_eq!(why(&value(&text)), "/schema has a key twice");

        for (more, path) in [
            (r#"{"a": 1, "b": 2, "a": 1}"#, "/more/a"),
            (r#"[0, [{"x": {"a": 1, "a": 1}}]]"#, "/more/1/0/x/a"),
            (r#"{"~a/\n": 1, "~a/\n": 1}"#, "/more/~0a~1\\012"),
            // The first in the order of the file.
            (r#"{"a": {"b": 1, "b": 1}, "a": 1}"#, "/more/a/b"),
            (r#"{"a": 1, "a": {"b": 1, "b": 1}}"#, "/more/a"),
        ] {
            let mut file = accepted();
            file.put("more", value(more));
            assert_eq!(why(&file), format!("{path} has a key twice"));
        }
        // The same key in two places is none.
        let mut file = accepted();
        file.put("more", value(r#"[{"a": 1}, {"a": {"a": 1}}]"#));
        checked(&file, &ubuefi());
        // Our own block is looked at too.
        add(&mut file, "mondo", Value::Null);
        assert_eq!(why(&file), "/mondo has a key twice");
    }

    #[test]
    fn nothing_deeper_than_64_is_looked_at() {
        // autorewritten
        // `/mondo/notes` is at depth 2; `verify` doesn't look in there.
        let with = |lists: usize| {
            let mut file = accepted();
            let deep = (0..lists).fold(Value::Null, |v, _| Value::Arr(vec![v]));
            set(&mut file, "/mondo/notes", deep);
            file
        };
        checked(&with(62), &ubuefi());
        let path = format!("/mondo/notes{}", "/0".repeat(63));
        assert_eq!(why(&with(63)), format!("{path} has a key twice"));
    }

    #[test]
    fn a_number_without_an_end_is_refused() {
        // autorewritten
        // `json::parse` lets none through, but as text it would be `null`.
        for n in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let list = Value::Arr(vec![Value::Null, Value::Float(n)]);
            for (more, path) in [
                (Value::Float(n), "/more"),
                (list.clone(), "/more/1"),
                (Obj::new().set("a/b", list).build(), "/more/a~1b/1"),
            ] {
                let text = format!("{path} is a number too big for any reader");
                let mut file = accepted();
                file.put("more", more.clone());
                assert_eq!(why(&file), text);
                let mut file = accepted();
                file.get_mut("mondo").unwrap().put("more", more);
                assert_eq!(why(&file), format!("/mondo{text}"));
            }
        }
        let mut file = accepted();
        file.put("more", f64::MAX);
        checked(&file, &ubuefi());
    }

    #[test]
    fn the_first_reason_is_the_one_that_is_given() {
        // autorewritten
        let f = ubuefi();
        // Everything is wrong at once, and is put right from the first on.
        let mut file = accepted();
        set(&mut file, "/format", "x");
        set(&mut file, "/mondo/schema", 1u64);
        set(&mut file, "/mondo/backup/serial", "x");
        set(&mut file, "/mondo/version", f64::INFINITY);
        set(&mut file, "/mondo/answers", value("[1, \"x\"]"));
        add(&mut file, "more", "\t");
        add(&mut file, "twice", 1u64);
        add(&mut file, "twice", 1u64);

        assert_eq!(code(&file, &f), "not_a_layout");
        set(&mut file, "/format", READY);
        assert_eq!(code(&file, &f), "layout_old");
        set(&mut file, "/mondo/schema", SCHEMA);
        assert_eq!(code(&file, &f), "layout_other_backup");
        set(&mut file, "/mondo/backup/serial", "ubuefi-1");
        assert_eq!(why(&file), "/twice has a key twice");
        if let Value::Obj(all) = &mut file {
            all.retain(|(k, _)| k != "twice");
        }
        let text = "/mondo/version is a number too big for any reader";
        assert_eq!(why(&file), text);
        set(&mut file, "/mondo/version", "x");
        assert_eq!(why(&file), "its answers aren't a list of texts");
        set(&mut file, "/mondo/answers", value("[\"x\"]"));
        assert_eq!(why(&file), "--set x: it has the form NAME=VALUE");
        // Well formed, but the backup has no such partition.
        let answer = "vdz9.start=5";
        set(&mut file, "/mondo/answers", vec![answer]);
        assert!(why(&file).starts_with("/more: "));
        set(&mut file, "/more", "x");
        assert_eq!(why(&file), stopped(&f, &[answer]).why.text);
        set(&mut file, "/mondo/answers", Value::Arr(Vec::new()));
        checked(&file, &f);
    }

    #[test]
    fn a_refusal_while_it_is_made_again_stops_it_too() {
        let mut f = rlvm();
        let file = made(&f, &[]);
        let text = lvm::VgText {
            group: Value::Null,
            odd: vec![("root".into(), "thin".into())],
        };
        f.lvm_backups = [("rl_rocky10-lvm".to_string(), Found::Here(text))].into();
        assert_eq!(code(&file, &f), "lvm_segment");
    }

    // ---- edits and token

    #[test]
    fn where_two_layouts_differ() {
        // autorewritten
        // An edit as `PATH MADE FILE`, a `-` for what isn't there.
        let text = |v: &Option<Value>| v.as_ref().map_or("-".into(), Value::compact);
        let line = |e: &Edit| format!("{} {} {}", e.path, text(&e.made), text(&e.file));
        for (made, file, want) in [
            (r#"{"a": 1}"#, r#"{"a": 1}"#, &[][..]),
            // MADE's keys in its order, then what only FILE has.
            (
                r#"{"c": 1, "b": 2, "a": 3}"#,
                r#"{"z": 0, "a": 4, "y": 0, "c": 5}"#,
                &["/c 1 5", "/b 2 -", "/a 3 4", "/z - 0", "/y - 0"],
            ),
            (r#"{"a": 1, "b": 2}"#, r#"{"b": 2, "a": 1}"#, &[]),
            (
                r#"{"/": 1, "k": 1}"#,
                r#"{"~": 1, "k": 1}"#,
                &["/~1 1 -", "/~0 - 1"],
            ),
            ("[1, 2, 3]", "[1, 0]", &["/1 2 0", "/2 3 -"]),
            ("[1]", "[1, [2], null]", &["/1 - [2]", "/2 - null"]),
            (r#"[{"a": [1]}]"#, r#"[{"a": [2]}]"#, &["/0/a/0 1 2"]),
            // Another type is one edit for all that is in it.
            (
                r#"{"a": [1, 2]}"#,
                r#"{"a": {"b": 1}}"#,
                &[r#"/a [1,2] {"b":1}"#],
            ),
            (r#"{"a": []}"#, r#"{"a": {}}"#, &["/a [] {}"]),
            ("1", "[1]", &[" 1 [1]"]),
            // Not the same to every reader.
            (
                "[1, 0.0, null]",
                "[1.0, -0.0]",
                &["/0 1 1.0", "/1 0.0 -0.0", "/2 null -"],
            ),
            // At the top alone these two are no values of the layout's.
            (
                r#"{"mondo": 1, "format": 1, "a": {"mondo": 1, "format": 1}}"#,
                r#"{"mondo": 2, "a": {"mondo": 2}}"#,
                &["/a/mondo 1 2", "/a/format 1 -"],
            ),
            // Of two in FILE the first counts, unless MADE has none.
            (r#"{"a": 1}"#, r#"{"a": 1, "a": 2}"#, &[]),
            ("{}", r#"{"a": 1, "a": 2}"#, &["/a - 1", "/a - 2"]),
        ] {
            let all = compare(&value(file), &value(made));
            let got: Vec<String> = all.iter().map(line).collect();
            assert_eq!(got, want, "{made} {file}");
        }
        // The same number, however it is held.
        assert_eq!(compare(&Value::Int(1), &Value::UInt(1)), []);
    }

    #[test]
    fn the_report_tells_a_null_from_nothing() {
        let all = compare(&value(r#"{"b": null}"#), &value(r#"{"a": null}"#));
        let want = concat!(
            r#"[{"path":"/a","made":null,"file":null,"in_made":true,"in_file":false},"#,
            r#"{"path":"/b","made":null,"file":null,"in_made":false,"in_file":true}]"#
        );
        assert_eq!(edits(&all).compact(), want);
    }

    #[test]
    fn every_part_of_the_token_counts() {
        // autorewritten
        let f = deb();
        let file = made(&f, &[]);
        let base = token(&file, &file, &[]);
        let mut seen = std::collections::BTreeSet::from([base.clone()]);
        let mut is_new = |file: &Value, made: &Value, edits: &[Edit]| {
            assert!(seen.insert(token(file, made, edits)));
        };
        let mut v = file.clone();
        set(&mut v, "/schema", 2u64);
        is_new(&v, &file, &[]);
        for (path, to) in [
            ("/mondo/backup/records_sha256", "\"x\""),
            ("/mondo/answers", "[\"vda.use=yes\"]"),
            ("/mondo/open", "[]"),
            ("/mondo/open/0/risk", "\"none\""),
            ("/mondo/open/0/what", "\"x\""),
            ("/mondo/open/0/code", "\"x\""),
            ("/mondo/open/0/level", "\"differs\""),
            ("/mondo/open/0/change", "[\"vda.use=yes\"]"),
        ] {
            let mut v = file.clone();
            set(&mut v, path, value(to));
            is_new(&file, &v, &[]);
        }
        let null = Some(Value::Null);
        for (made, there) in [(None, null.clone()), (null, None)] {
            let edit = Edit {
                path: "/x".into(),
                made,
                file: there,
            };
            is_new(&file, &file, &[edit]);
        }
        // What isn't in it: the file's own block and format, notes, values.
        let mut v = file.clone();
        set(&mut v, "/mondo", Value::Null);
        set(&mut v, "/format", READY);
        assert_eq!(token(&v, &file, &[]), base);
        let mut v = file.clone();
        set(&mut v, "/mondo/notes", Value::Arr(Vec::new()));
        set(&mut v, "/mondo/version", "9");
        assert_eq!(token(&file, &v, &[]), base);
    }

    /// Accepted files are out there, so not a byte of this may change.
    #[test]
    fn what_the_token_is_the_hash_of() {
        // autorewritten
        let hash = |parts: [&str; 6]| {
            let mut bytes = Vec::new();
            for part in parts {
                bytes.extend(u64::try_from(part.len()).unwrap().to_be_bytes());
                bytes.extend(part.as_bytes());
            }
            sha256::hex(&bytes)
        };
        // By code, then by paths, then by all of it; what is missing first.
        let open = [
            r#"{"what":"no code"}"#,
            r#"{"code":"a","what":"no paths"}"#,
            r#"{"code":"a","kind":"z","paths":["/a"]}"#,
            r#"{"code":"a","kind":"x","paths":["/b"]}"#,
            r#"{"code":"a","kind":"y","paths":["/b"]}"#,
            r#"{"change":[],"code":"b"}"#,
        ];
        let file = value(r#"{"format": "x", "b": 1, "mondo": 1, "a": 2}"#);
        let edit = Edit {
            path: "/a".into(),
            made: None,
            file: Some(Value::UInt(2)),
        };
        let want = hash([
            "bko-mondo layout 2",
            r#"{"b":1,"a":2}"#,
            r#""12ab""#,
            r#"["a=2","b=1","c=0"]"#,
            &format!("[{}]", open.join(",")),
            r#"[{"path":"/a","made":null,"file":2,"in_made":false,"in_file":true}]"#,
        ]);
        let mut turned = open;
        turned.reverse();
        let mut mixed = open;
        mixed.swap(0, 3);
        mixed.swap(2, 5);
        for open in [open, turned, mixed] {
            let made = value(&format!(
                r#"{{"mondo": {{"backup": {{"records_sha256": "12ab"}},
                    "answers": ["b=1", "c=0", "a=2"], "open": [{}]}}}}"#,
                open.join(",")
            ));
            assert_eq!(token(&file, &made, std::slice::from_ref(&edit)), want);
        }
        // With nothing there to hash.
        let want = hash(["bko-mondo layout 2", "3", "null", "[]", "[]", "[]"]);
        assert_eq!(token(&value("3"), &value("{}"), &[]), want);
    }

    // ---- the file as it is shown and written

    #[test]
    fn only_an_accepted_layout_has_bko_holts_format() {
        // autorewritten
        let f = ubuefi();
        let format = |v: &Value| v.get_str("format").unwrap().to_string();
        let file = made(&f, &[]);
        assert_eq!(format(&file), DRAFT);
        let j = checked(&file, &f);
        assert!(!j.loads && !j.slipped());
        assert_eq!(format(&current(&file, &j)), DRAFT);
        let good = accept(&file, &j, WHEN);
        assert_eq!(format(&good), READY);
        // Shown, an accepted one is as it stands, acceptance and all.
        assert_eq!(current(&good, &checked(&good, &f)).pretty(), good.pretty());

        // The format alone swapped: nobody has accepted anything.
        let mut swapped = file.clone();
        set(&mut swapped, "/format", READY);
        let j = checked(&swapped, &f);
        assert!(j.open() && j.slipped() && !j.accepted);
        assert_eq!(j.edits, []);
        assert_eq!(format(&current(&swapped, &j)), DRAFT);
        // Changed after it was accepted.
        let mut edited = good.clone();
        set(&mut edited, "/host/hostname", "other");
        let j = checked(&edited, &f);
        assert!(j.open() && j.slipped());
        let shown = current(&edited, &j);
        assert_eq!(format(&shown), DRAFT);
        assert!(at(&shown, "/mondo/accepted").is_null());
        assert_eq!(at(&shown, "/host/hostname").as_str(), Some("other"));
        // The other way round bko-holt wouldn't load it, so it isn't done.
        let mut back = good.clone();
        set(&mut back, "/format", DRAFT);
        let j = checked(&back, &f);
        assert!(j.open() && !j.slipped() && !j.accepted);
        // The token is of what was accepted, not of its being accepted.
        assert_eq!(j.token, checked(&good, &f).token);
        assert_eq!(accept(&back, &j, WHEN).pretty(), good.pretty());
    }

    #[test]
    fn the_mondo_block_is_never_the_files_own() {
        // autorewritten
        let f = ubuefi();
        let good = accepted();
        let mut file = good.clone();
        set(&mut file, "/mondo/open", Value::Arr(Vec::new()));
        set(&mut file, "/mondo/notes", "forged");
        let j = checked(&file, &f);
        // Neither is in the token.
        assert!(j.accepted);
        assert_eq!(current(&file, &j).pretty(), good.pretty());
        assert_eq!(accept(&file, &j, WHEN).pretty(), good.pretty());
    }

    #[test]
    fn a_layout_with_nothing_open_is_one_at_once() {
        // autorewritten
        // No ext4, no XFS and no firmware entry is ever without a guess, so
        // the rest of the way is tried with a layout that has none.
        let f = deb();
        let mut file = made(&f, &[]);
        set(&mut file, "/mondo/open", Value::Arr(Vec::new()));
        assert!(!wanting(&file));
        let j = Judged {
            made: file.clone(),
            edits: Vec::new(),
            token: String::new(),
            accepted: false,
            loads: true,
        };
        assert!(!j.open());
        assert_eq!(current(&file, &j).get_str("format"), Some(READY));
        // Made a draft by hand it needs `--accept` to be loaded.
        assert!(Judged { loads: false, ..j }.open());
    }

    #[test]
    fn where_the_block_and_the_format_are_put() {
        // autorewritten
        let j = |made: &str| Judged {
            made: value(made),
            edits: Vec::new(),
            token: "t".into(),
            accepted: false,
            loads: false,
        };
        let whole = j(r#"{"mondo": {"accepted": 1, "x": 2}}"#);
        let none = j("{}");
        for (file, j, shown, written) in [
            // In their places, or at the end.
            (
                r#"{"format":0,"a":1,"mondo":0,"b":2}"#,
                &whole,
                r#"{"format":"bko-mondo-draft","a":1,"mondo":{"accepted":null,"x":2},"b":2}"#,
                r#"{"format":"bko-holt","a":1,"mondo":{"accepted":{"when":"w","sha256":"t"},"x":2},"b":2}"#,
            ),
            (
                r#"{"a":1}"#,
                &none,
                r#"{"a":1,"mondo":null,"format":"bko-mondo-draft"}"#,
                r#"{"a":1,"mondo":null,"format":"bko-holt"}"#,
            ),
            ("[1]", &whole, "[1]", "[1]"),
        ] {
            let file = value(file);
            assert_eq!(current(&file, j).compact(), shown);
            assert_eq!(accept(&file, j, "w").compact(), written);
        }
    }
}
