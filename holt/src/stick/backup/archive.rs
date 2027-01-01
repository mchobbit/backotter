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
    /// rustic-bko doesn't count it, and ends with 0 all the same.
    pub uncounted: bool,
}

/// What stands for the path when rustic-bko names none.
const UNNAMED: &str = "(a file rustic-bko didn't name)";
/// The same for a warning that this program doesn't know.
const WARNS: &str = "rustic-bko warns";
/// The starts of the warnings that mean nothing is missing: about the
/// backups on the stick, which are only looked at for what needn't be stored
/// again, the names of owners (their numbers are saved), the clock, or what
/// an error of its own follows.  Every other warning counts as something
/// missing: one that isn't known must never end in a PASS.
const HARMLESS: &[&str] = &[
    "using no ",
    "error determining backup size",
    "error getting group from gid ",
    "error getting user from uid ",
    "error: archival ",
    "error: scan ",
    "Error in cache backend ",
    "ignoring error reading parent snapshot",
    "ignoring error when loading parent tree ",
    "ignoring parent node ",
    "missing blobs in index for unchanged file ",
    "couldn't get elapsed time ",
    "no system time zone",
    "paths of PATH_MAX bytes or more can't be reached",
];

/// What rustic-bko's standard error ERR, under --json-progress, says it
/// couldn't read of the tree at AT.
pub(super) fn unread(err: &str, at: &str) -> Vec<Unread> {
    let mut out: Vec<Unread> = Vec::new();
    for l in err.lines() {
        let one = match json::parse(l) {
            Ok(v) if v.get_str("message_type") == Some("error") => {
                let said = v.str_at(&["error", "message"]).unwrap_or("");
                let item = v.get_str("item").unwrap_or("");
                Some(Unread {
                    path: item.to_string(),
                    why: last_cause(said),
                    lost: true,
                    uncounted: false,
                })
            }
            Ok(_) => None,
            Err(_) => warned(l),
        };
        let Some(mut u) = one else {
            continue;
        };
        u.path = match u.path.strip_prefix(at) {
            Some("") => "/".to_string(),
            Some(r) if r.starts_with('/') => r.to_string(),
            _ if u.path.is_empty() => UNNAMED.into(),
            // (A folder above the tree: nothing of the backup's.)
            _ if !u.lost && at.starts_with(u.path.trim_end_matches('/')) => continue,
            _ => u.path,
        };
        u.why = u.why.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = u.path != UNNAMED && u.path != WARNS;
        match out.iter_mut().find(|o| named && o.path == u.path) {
            Some(o) if u.lost && !o.lost => *o = u,
            Some(o) if o.lost == u.lost && !o.why.contains(&u.why) => {
                o.why = format!("{}; {}", o.why, u.why);
            }
            Some(_) => {}
            None => out.push(u),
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

/// A `[WARN]` line of the log: what it says is missing, if anything.
fn warned(line: &str) -> Option<Unread> {
    let l = line.split_once("[WARN] ")?.1;
    let l = l.strip_prefix("- ").unwrap_or(l);
    if let Some(u) = vanished(l) {
        return Some(u);
    }
    if let Some((path, why)) = metadata(l) {
        return Some(Unread {
            path,
            why,
            lost: false,
            uncounted: false,
        });
    }
    let harmless = HARMLESS.iter().any(|h| l.starts_with(h)) || l.contains("times are in UTC");
    (!harmless).then(|| Unread {
        path: WARNS.into(),
        why: l.to_string(),
        lost: false,
        uncounted: true,
    })
}

/// A name in a folder of which rustic-bko then found no file: it says so,
/// saves nothing of it, and ends with 0.  On a system in use that is a file
/// just deleted; here nothing is, so its folder is damaged.
fn vanished(l: &str) -> Option<Unread> {
    let r = l.strip_prefix("ignoring error: ")?;
    let named = [
        ("directory entry `", "` to a backup source entry"),
        ("source path `", "`. (kind:"),
    ]
    .iter()
    .find_map(|(a, b)| Some(r.split_once(a)?.1.split_once(b)?.0));
    Some(Unread {
        path: named.unwrap_or("").to_string(),
        why: if r.contains("(os error 2)") {
            "its folder has the name, and there is no such file".into()
        } else {
            r.to_string()
        },
        lost: true,
        uncounted: true,
    })
}

/// A line about metadata that wasn't saved: the path, and why.
fn metadata(l: &str) -> Option<(String, String)> {
    let split = |s: &str| {
        s.split_once(": ")
            .map(|(p, w)| (p.to_string(), w.to_string()))
    };
    if let Some(r) = l.strip_suffix(", saved without its metadata") {
        let (p, w) = split(r)?;
        return Some((p, format!("saved without its metadata: {w}")));
    }
    if let Some(p) = l.strip_suffix(" is not a directory, saved without its metadata") {
        let w = "saved without its metadata: it isn't a folder";
        return Some((p.to_string(), w.into()));
    }
    if let Some(r) = l.strip_prefix("ignoring extended attribute ") {
        let (name, rest) = r.split_once(" of /")?;
        let (p, w) = split(rest)?;
        let w = format!("saved without its extended attribute {name}: {w}");
        return Some((format!("/{p}"), w));
    }
    if let Some(r) = l.strip_prefix("ignoring error obtaining xargs: ") {
        // Error getting xattrs for `"PATH"`: `Os { ... message: "..." }`
        let p = r.split_once("for `\"")?.1.split_once("\"`")?.0;
        let w = r.rsplit_once("message: \"").map_or(r, |(_, m)| m);
        let w = w.trim_end_matches(['`', '}', ' ', '"']);
        let w = format!("saved without its extended attributes: {w}");
        return Some((p.replace("\\\"", "\"").replace("\\\\", "\\"), w));
    }
    for what in ["file flags", "attributes"] {
        if let Some(r) = l.strip_prefix(&format!("ignoring {what} of ")) {
            let (p, w) = split(r)?;
            return Some((p, format!("saved without its {what}: {w}")));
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
    let secs = v.get_u64("seconds_elapsed").unwrap_or(0);
    Some(Far::at(done, all, secs))
}

impl Far {
    /// DONE of ALL, SECS after it began.
    pub(super) fn at(done: u64, all: Option<u64>, secs: u64) -> Self {
        let of = all.filter(|n| *n >= done && *n > 0);
        let secs = Some(secs).filter(|n| *n > 0 && done > 0);
        let left = secs.zip(of).and_then(|(s, of)| {
            u64::try_from(u128::from(s) * u128::from(of - done) / u128::from(done)).ok()
        });
        Self { done, of, left }
    }

    /// How far a step came that ended with CODE; None if it didn't end well.
    pub(super) fn ended(self, code: Option<i32>, show: super::Show<'_>) -> Option<Self> {
        // (3: a backup that lacks files.)
        let tree = matches!(show, super::Show::Tree(_));
        (code == Some(0) || tree && code == Some(3)).then_some(Self {
            // How much the PC's tree has is our own count, and files change.
            // A check has rustic-bko's: short of it, it isn't made to look
            // whole.
            of: if tree {
                self.of.map(|_| self.done)
            } else {
                self.of
            },
            left: None,
            ..self
        })
    }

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
