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

    fn checked(file: &Value, f: &Facts) -> Judged {
        judge(file, f).unwrap_or_else(|s| panic!("{s:#?}"))
    }

    fn code(file: &Value, f: &Facts) -> &'static str {
        judge(file, f).unwrap_err().why.code
    }

    /// `ubuefi`'s layout, accepted.
    fn accepted() -> Value {
        let file = made(&ubuefi(), &[]);
        accept(&file, &checked(&file, &ubuefi()), "2026-12-22T12:30:00Z")
    }

    #[test]
    fn a_layout_is_open_until_it_is_accepted() {
        let f = ubuefi();
        let file = made(&f, &[]);
        let j = checked(&file, &f);
        assert!(j.open() && !j.accepted && j.edits.is_empty());
        assert_eq!(j.token.len(), 64);
        let file = accept(&file, &j, "2026-12-22T12:30:00Z");
        let j = checked(&file, &f);
        assert!(j.accepted && !j.open());
        // It goes through a file.
        let again = json::parse(&file.pretty()).unwrap();
        assert!(!checked(&again, &f).open());
        // And one written another way is still the same layout.
        let again = json::parse(&file.compact()).unwrap();
        assert!(!checked(&again, &f).open());
        let when = file.str_at(&["mondo", "accepted", "when"]);
        assert_eq!(when, Some("2026-12-22T12:30:00Z"));
    }

    #[test]
    fn a_change_after_the_acceptance_undoes_it() {
        let f = ubuefi();
        for (path, to) in [
            ("/storage/disks/0/partitions/1/content/inodes", "999745"),
            ("/host/hostname", "\"other\""),
            ("/storage/fstab/1/options", "\"umask=0077\""),
        ] {
            let mut file = accepted();
            set(&mut file, path, json::parse(to).unwrap());
            let j = checked(&file, &f);
            assert!(j.open(), "{path}");
            assert_eq!(j.edits.len(), 1);
            assert_eq!(j.edits[0].path, path);
            assert_eq!(j.edits[0].file.as_ref().unwrap().compact(), to);
            // Then it can be accepted as it is.
            let file = accept(&file, &j, "2026-12-22T12:31:00Z");
            let j = checked(&file, &f);
            assert!(!j.open() && j.edits.len() == 1);
        }
    }

    #[test]
    fn a_key_added_or_taken_away_is_a_change() {
        let f = ubuefi();
        let mut file = accepted();
        file.put("more", json::parse("[1]").unwrap());
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(
            (j.edits[0].path.as_str(), &j.edits[0].made),
            ("/more", &None)
        );
        let mut file = accepted();
        if let Some(Value::Obj(b)) = file.get_mut("host") {
            b.clear();
        }
        let j = checked(&file, &f);
        assert_eq!(
            (j.edits[0].path.as_str(), &j.edits[0].file),
            ("/host/hostname", &None)
        );
        // A null isn't the same as nothing.
        let mut without = accepted();
        let swap = without.at_mut(&["storage", "disks", "0"]).unwrap();
        if let Value::Obj(all) = swap {
            all.retain(|(k, _)| k != "wwid");
        }
        assert_eq!(checked(&without, &f).edits.len(), 1);
    }

    #[test]
    fn the_files_own_list_of_open_points_counts_for_nothing() {
        let f = ubuefi();
        let mut file = made(&f, &[]);
        set(&mut file, "/mondo/open", Value::Arr(Vec::new()));
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(open(&j.made), ["efi_entry", "ext_features"]);
        // Nor does an acceptance somebody typed in.
        for hash in [String::new(), "0".repeat(64), j.token[1..].to_string()] {
            let accepted = Obj::new().set("when", "x").set("sha256", hash).build();
            set(&mut file, "/mondo/accepted", accepted);
            assert!(checked(&file, &f).open());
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
    fn every_part_of_the_token_counts() {
        let f = deb();
        let file = made(&f, &[]);
        let base = token(&file, &file, &[]);
        let mut seen = std::collections::BTreeSet::from([base.clone()]);
        let mut other = |file: &Value, made: &Value, edits: &[Edit]| {
            assert!(seen.insert(token(file, made, edits)));
        };
        let mut v = file.clone();
        set(&mut v, "/schema", 2u64);
        other(&v, &file, &[]);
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
            set(&mut v, path, json::parse(to).unwrap());
            other(&file, &v, &[]);
        }
        let edit = Edit {
            path: "/x".into(),
            made: None,
            file: Some(Value::Null),
        };
        other(&file, &file, std::slice::from_ref(&edit));
        other(
            &file,
            &file,
            &[Edit {
                made: Some(Value::Null),
                file: None,
                ..edit
            }],
        );
        // What isn't in it: notes, values, and the order of the open points.
        let mut v = file.clone();
        set(&mut v, "/mondo/notes", Value::Arr(Vec::new()));
        set(&mut v, "/mondo/version", "9");
        assert_eq!(token(&file, &v, &[]), base);
        let u = made(&ubuefi(), &[]);
        let mut turned = u.clone();
        turned
            .at_mut(&["mondo", "open"])
            .unwrap()
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(token(&u, &u, &[]), token(&u, &turned, &[]));
    }

    #[test]
    fn answers_are_taken_from_the_file_and_need_a_yes() {
        let mut f = deb();
        f.names.kept.retain(|n, _| !n.contains("initramfs"));
        let file = made(&f, &["boot.generator=dracut"]);
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(j.made.arr_at(&["mondo", "answers"]).len(), 1);
        // Another answer in the file: another layout.
        let other = r#"["boot.generator=initramfs-tools"]"#;
        let mut file = accept(&file, &j, "2026-12-22T12:30:00Z");
        assert!(!checked(&file, &f).open());
        set(&mut file, "/mondo/answers", json::parse(other).unwrap());
        let j = checked(&file, &f);
        assert!(j.open());
        assert_eq!(j.edits[0].path, "/boot/initramfs/generator");
        // Without it something is missing again.
        set(&mut file, "/mondo/answers", Value::Arr(Vec::new()));
        assert_eq!(code(&file, &f), "needs_answer");
        for wrong in [
            "[1]",
            "3",
            "[\"x=y\"]",
            "[\"boot.generator=dracut\", \"vdz9.start=5\"]",
            "[\"vda.table=gpt\"]",
        ] {
            set(&mut file, "/mondo/answers", json::parse(wrong).unwrap());
            assert_eq!(code(&file, &f), "layout_bad", "{wrong}");
        }
    }

    #[test]
    fn another_backups_layout_is_refused() {
        let file = accepted();
        assert_eq!(code(&file, &deb()), "layout_other_backup");
        let mut f = ubuefi();
        f.serial = Some("another".into());
        assert_eq!(code(&file, &f), "layout_other_backup");
        // The same serial, made at another time.
        let mut f = ubuefi();
        f.records_sha256 = "0".repeat(64);
        let s = judge(&file, &f).unwrap_err();
        assert_eq!(s.why.code, "layout_other_backup");
        assert!(s.why.text.contains("ubuefi-1"), "{}", s.why.text);
        let mut f = ubuefi();
        f.records_sha256 = String::new();
        let mut file = accepted();
        set(&mut file, "/mondo/backup/records_sha256", "");
        assert_eq!(code(&file, &f), "layout_other_backup");
    }

    #[test]
    fn what_is_no_layout_of_ours() {
        let f = ubuefi();
        for text in ["{}", "[]", "3", r#"{"format": "bko-holt", "schema": 1}"#] {
            assert_eq!(
                code(&json::parse(text).unwrap(), &f),
                "not_a_layout",
                "{text}"
            );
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
        let mut file = accepted();
        set(&mut file, "/mondo/schema", 1u64);
        let s = judge(&file, &ubuefi()).unwrap_err();
        assert_eq!(s.why.code, "layout_old");
        assert!(s.why.text.contains("make it again with"), "{}", s.why.text);
    }

    #[test]
    fn only_an_accepted_layout_has_bko_holts_format() {
        let f = ubuefi();
        let format = |v: &Value| v.get_str("format").unwrap().to_string();
        let file = made(&f, &[]);
        assert_eq!(format(&file), DRAFT);
        let j = checked(&file, &f);
        assert!(!j.loads && !j.slipped());
        assert_eq!(format(&current(&file, &j)), DRAFT);
        let good = accept(&file, &j, "2026-12-22T12:30:00Z");
        assert_eq!(format(&good), READY);
        assert_eq!(format(&current(&good, &checked(&good, &f))), READY);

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
        assert_eq!(format(&current(&edited, &j)), DRAFT);
        // The other way round bko-holt wouldn't load it, so it isn't done.
        let mut back = good.clone();
        set(&mut back, "/format", DRAFT);
        let j = checked(&back, &f);
        assert!(j.open() && !j.slipped() && !j.accepted);
        // The token is of what was accepted, not of its being accepted.
        assert_eq!(j.token, checked(&good, &f).token);
        let again = accept(&back, &j, "2026-12-22T12:30:00Z");
        assert_eq!(again.pretty(), good.pretty());
    }

    #[test]
    fn a_layout_with_nothing_open_is_one_at_once() {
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
    fn a_layout_that_cannot_be_used_is_bad_whoever_accepted_it() {
        let f = ubuefi();
        let mut file = accepted();
        set(
            &mut file,
            "/storage/disks/0/partitions/1/start_lba",
            2048u64,
        );
        set(&mut file, "/format", "bko-holt");
        let s = judge(&file, &f).unwrap_err();
        assert_eq!(s.why.code, "layout_bad");
        assert!(!s.faults.is_empty());
        // `load` takes the first of two, a reader perhaps the second.
        let text = accepted().compact();
        let twice = text.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1);
        let s = judge(&json::parse(&twice).unwrap(), &f).unwrap_err();
        assert_eq!(s.why.code, "layout_bad");
        assert!(
            s.why.text.contains("/schema has a key twice"),
            "{}",
            s.why.text
        );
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
}
