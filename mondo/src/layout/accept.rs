//! `--check` and `--accept`: a layout from a file against the backup.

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
    /// The file's `accepted.sha256` is the token.
    pub accepted: bool,
}

impl Judged {
    /// Whether the user's acceptance is wanting: exit 4.
    pub fn open(&self) -> bool {
        !self.accepted && (!self.edits.is_empty() || wanting(&self.made))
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
    let mondo = file.get("mondo").filter(|m| m.get_u64("schema") == Some(1));
    let Some(mondo) = mondo.filter(|_| file.get_str("format") == Some("bko-holt")) else {
        let text = "the file isn't a layout that `bko-mondo layout` made";
        return Err(Refusal::new("not_a_layout", text).into());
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
    let accepted = mondo.str_at(&["accepted", "sha256"]) == Some(&token);
    Ok(Judged {
        made,
        edits,
        token,
        accepted,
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

/// Where V has a key twice.
fn twice(v: &Value, path: &str, depth: u32) -> Option<String> {
    if depth > 64 {
        return Some(path.into());
    }
    for (i, v) in v.as_array().into_iter().flatten().enumerate() {
        if let Some(p) = twice(v, &format!("{path}/{i}"), depth + 1) {
            return Some(p);
        }
    }
    let keys = v.as_object().map_or(&[][..], |o| o);
    let mut seen = std::collections::BTreeSet::new();
    for (k, v) in keys {
        let path = format!("{path}/{}", pointer(k));
        if !seen.insert(k) {
            return Some(path);
        }
        if let Some(p) = twice(v, &path, depth + 1) {
            return Some(p);
        }
    }
    None
}

/// Where V has a number like `1e999`.  `twice` has seen to the depth.
fn endless(v: &Value, path: &str) -> Option<String> {
    if matches!(v, Value::Float(n) if !n.is_finite()) {
        return Some(path.into());
    }
    let list = v.as_array().into_iter().flatten().enumerate();
    let mut list = list.map(|(i, v)| (i.to_string(), v));
    let keys = v.as_object().into_iter().flatten();
    let mut keys = keys.map(|(k, v)| (pointer(k), v));
    let of = |(k, v): (String, &Value)| endless(v, &format!("{path}/{k}"));
    list.find_map(of).or_else(|| keys.find_map(of))
}

/// V without its `mondo` block.
fn bare(v: &Value) -> Value {
    match v {
        Value::Obj(all) => Value::Obj(all.iter().filter(|(k, _)| k != "mondo").cloned().collect()),
        v => v.clone(),
    }
}

/// Where FILE isn't MADE, without the `mondo` blocks.
pub fn compare(file: &Value, made: &Value) -> Vec<Edit> {
    let mut edits = Vec::new();
    walk(Some(&bare(file)), Some(&bare(made)), "", &mut edits);
    edits
}

fn walk(file: Option<&Value>, made: Option<&Value>, path: &str, out: &mut Vec<Edit>) {
    if let (Some(f), Some(m)) = (file, made) {
        if let (Some(f), Some(m)) = (f.as_object(), m.as_object()) {
            let get = |all: &'_ [(String, Value)], key: &str| {
                all.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
            };
            for (k, m) in m {
                let path = format!("{path}/{}", pointer(k));
                walk(get(f, k).as_ref(), Some(m), &path, out);
            }
            for (k, f) in f.iter().filter(|(k, _)| get(m, k).is_none()) {
                walk(Some(f), None, &format!("{path}/{}", pointer(k)), out);
            }
            return;
        }
        if let (Some(f), Some(m)) = (f.as_array(), m.as_array()) {
            for i in 0..f.len().max(m.len()) {
                walk(f.get(i), m.get(i), &format!("{path}/{i}"), out);
            }
            return;
        }
        // Text for text: 1 and 1.0 aren't the same to every reader.
        if f.compact() == m.compact() {
            return;
        }
    }
    out.push(Edit {
        path: path.into(),
        made: made.cloned(),
        file: file.cloned(),
    });
}

/// The edits as the report has them.
pub fn edits(all: &[Edit]) -> Value {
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
    let get = |path: &[&str]| made.at(path).cloned().unwrap_or(Value::Null);
    let mut open = made.arr_at(&["mondo", "open"]).to_vec();
    let key = |o: &Value| {
        let paths = o.get("paths").map(Value::compact);
        (
            o.get_str("code").unwrap_or("").to_string(),
            paths,
            o.compact(),
        )
    };
    open.sort_by_key(key);
    let mut answers = made.arr_at(&["mondo", "answers"]).to_vec();
    answers.sort_by_key(Value::compact);
    let mut bytes = Vec::new();
    for part in [
        "bko-mondo layout 1".to_string(),
        bare(file).compact(),
        get(&["mondo", "backup", "records_sha256"]).compact(),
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

/// FILE as it stands: its own values, with the `mondo` block worked out now.
/// Whoever shows its open points to the user must not show the file's.
#[must_use]
pub fn current(file: &Value, judged: &Judged) -> Value {
    let accepted = file.at(&["mondo", "accepted"]).filter(|_| judged.accepted);
    let mut mondo = judged.made.get("mondo").cloned().unwrap_or(Value::Null);
    mondo.put("accepted", accepted.cloned());
    let mut out = file.clone();
    out.put("mondo", mondo);
    out
}

/// FILE, accepted at WHEN: what `--accept` writes.
#[must_use]
pub fn accept(file: &Value, judged: &Judged, when: &str) -> Value {
    let mut out = current(file, judged);
    let accepted = Obj::new()
        .set("when", when)
        .set("sha256", judged.token.as_str());
    if let Some(m) = out.get_mut("mondo") {
        m.put("accepted", accepted);
    }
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
        set(&mut file, "/mondo/schema", 2u64);
        assert_eq!(code(&file, &f), "not_a_layout");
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
