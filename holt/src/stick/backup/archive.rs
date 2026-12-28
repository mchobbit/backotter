//! rustic-bko's words: what it couldn't read, how far it is, how long it
//! still takes.

use crate::json::{self, Value};

/// Something the backup lacks, by its path in the PC's system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unread {
    pub path: String,
    pub why: String,
    /// It isn't in the backup at all; else only some of its metadata is
    /// missing.
    pub lost: bool,
}

/// What rustic-bko's standard error ERR, under --json-progress, says it
/// couldn't read of the tree at AT.
pub(super) fn unread(err: &str, at: &str) -> Vec<Unread> {
    let mut out: Vec<Unread> = Vec::new();
    for l in err.lines() {
        let one = match json::parse(l) {
            Ok(v) if v.get_str("message_type") == Some("error") => {
                let said = v.str_at(&["error", "message"]).unwrap_or("");
                let item = v.get_str("item").unwrap_or("");
                Some((item.to_string(), last_cause(said), true))
            }
            Ok(_) => None,
            Err(_) => warned(l),
        };
        let Some((path, why, lost)) = one else {
            continue;
        };
        let path = match path.strip_prefix(at) {
            Some("") => "/".to_string(),
            Some(r) if r.starts_with('/') => r.to_string(),
            _ if path.is_empty() => "(a file rustic-bko didn't name)".into(),
            // (A folder above the tree: nothing of the backup's.)
            _ if at.starts_with(path.trim_end_matches('/')) => continue,
            _ => path,
        };
        let why: String = why.split_whitespace().collect::<Vec<_>>().join(" ");
        match out.iter_mut().find(|u| u.path == path) {
            Some(u) if lost && !u.lost => (u.why, u.lost) = (why, true),
            Some(u) if u.lost == lost && !u.why.contains(&why) => {
                u.why = format!("{}; {why}", u.why);
            }
            Some(_) => {}
            None => out.push(Unread { path, why, lost }),
        }
    }
    out
}

/// The cause an error's message SAID ends with.
fn last_cause(said: &str) -> String {
    let s = said.rsplit("caused by: ").next().unwrap_or(said);
    // "PATH: IO error for operation on PATH: Permission denied"
    let s = s.rsplit(": ").next().unwrap_or(s);
    s.trim().to_string()
}

/// A line of the log about metadata that wasn't saved: the path, and why.
fn warned(line: &str) -> Option<(String, String, bool)> {
    let l = line.split_once("[WARN] ")?.1;
    let split = |s: &str| {
        s.split_once(": ")
            .map(|(p, w)| (p.to_string(), w.to_string()))
    };
    if let Some(r) = l.strip_suffix(", saved without its metadata") {
        let (p, w) = split(r)?;
        return Some((p, format!("saved without its metadata: {w}"), false));
    }
    if let Some(p) = l.strip_suffix(" is not a directory, saved without its metadata") {
        let w = "saved without its metadata: it isn't a folder";
        return Some((p.to_string(), w.into(), false));
    }
    if let Some(r) = l.strip_prefix("ignoring extended attribute ") {
        let (name, rest) = r.split_once(" of /")?;
        let (p, w) = split(rest)?;
        let w = format!("saved without its extended attribute {name}: {w}");
        return Some((format!("/{p}"), w, false));
    }
    if let Some(r) = l.strip_prefix("ignoring error obtaining xargs: ") {
        // Error getting xattrs for `"PATH"`: `Os { ... message: "..." }`
        let p = r.split_once("for `\"")?.1.split_once("\"`")?.0;
        let w = r.rsplit_once("message: \"").map_or(r, |(_, m)| m);
        let w = w.trim_end_matches(['`', '}', ' ', '"']);
        let w = format!("saved without its extended attributes: {w}");
        return Some((p.replace("\\\"", "\"").replace("\\\\", "\\"), w, false));
    }
    for what in ["file flags", "attributes"] {
        if let Some(r) = l.strip_prefix(&format!("ignoring {what} of ")) {
            let (p, w) = split(r)?;
            return Some((p, format!("saved without its {what}: {w}"), false));
        }
    }
    None
}

/// The new snapshot's ID, from rustic-bko's standard output under
/// --json-progress.
pub(super) fn saved(out: &str) -> Option<String> {
    out.lines()
        .filter_map(|l| json::parse(l).ok())
        .rfind(|v| v.get_str("message_type") == Some("summary"))
        .and_then(|v| v.get_str("snapshot_id").map(str::to_string))
}

/// The newest snapshot's size in OUT, `snapshots --json`'s output.
pub(super) fn last_size(out: &str) -> Option<u64> {
    fn walk<'a>(v: &'a Value, best: &mut Option<(&'a str, u64)>) {
        if let (Some(t), Some(n)) = (
            v.get_str("time"),
            v.u64_at(&["summary", "total_bytes_processed"]),
        ) {
            if best.is_none_or(|(b, _)| t > b) {
                *best = Some((t, n));
            }
        }
        for x in v.as_array().into_iter().flatten() {
            walk(x, best);
        }
        for (_, x) in v.as_object().into_iter().flatten() {
            walk(x, best);
        }
    }
    let v = json::parse(out).ok()?;
    let mut best = None;
    walk(&v, &mut best);
    best.map(|(_, n)| n)
}

/// How many entries the snapshot ID in OUT lacks something of, by its own
/// count.
pub(super) fn incomplete(out: &str, id: &str) -> u64 {
    fn walk(v: &Value, id: &str) -> Option<u64> {
        if v.get_str("id") == Some(id) {
            let n = |k| v.u64_at(&["summary", k]).unwrap_or(0);
            return Some(n("error_count").max(n("items_incomplete")));
        }
        let a = v.as_array().into_iter().flatten();
        let o = v.as_object().into_iter().flatten().map(|(_, x)| x);
        a.chain(o).find_map(|x| walk(x, id))
    }
    json::parse(out)
        .ok()
        .and_then(|v| walk(&v, id))
        .unwrap_or(0)
}

/// How far rustic-bko is, by a line of its --json-progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Far {
    pub done: u64,
    /// Of how much, when that is known.
    pub of: Option<u64>,
    /// The seconds it still takes.
    pub left: Option<u64>,
}

/// How far the line L says it is.  ALL: how much there is, for a command that
/// doesn't say.
pub(super) fn far(l: &str, all: Option<u64>) -> Option<Far> {
    let v = json::parse(l).ok()?;
    (v.get_str("message_type") == Some("status")).then_some(())?;
    let done = v.get_u64("bytes_done")?;
    if let Some(of) = v.get_u64("total_bytes").filter(|n| *n > 0) {
        return Some(Far {
            done,
            of: Some(of),
            left: v.get_u64("seconds_remaining"),
        });
    }
    let of = all.filter(|n| *n >= done && *n > 0);
    let secs = v.get_u64("seconds_elapsed").filter(|n| *n > 0 && done > 0);
    let left = secs.zip(of).and_then(|(s, of)| {
        u64::try_from(u128::from(s) * u128::from(of - done) / u128::from(done)).ok()
    });
    Some(Far { done, of, left })
}

impl Far {
    /// For the screen.
    pub(super) fn says(&self) -> String {
        let done = super::size(self.done);
        let Some(of) = self.of else {
            return format!("  {done} read so far");
        };
        let left = self
            .left
            .map(|s| format!(", about {} left", time(s)))
            .unwrap_or_default();
        let n = u128::from(self.done.min(of)) * 100 / u128::from(of.max(1));
        format!("  {n}% ({done} of {}){left}", super::size(of))
    }
}

/// SECS in words.
pub(super) fn time(secs: u64) -> String {
    let unit = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match secs.div_ceil(60) {
        0 | 1 => "1 minute".into(),
        m if m < 120 => unit(m, "minute"),
        m => unit((m + 30) / 60, "hour"),
    }
}
