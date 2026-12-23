//! What a run tells (docs/design/bko-backup.md, "CLI" and "Consistency
//! model"): each step said on standard error and in the run's log, the
//! lines every result carries (left out, read live, not built yet), the
//! capture table's last line, and `run --json`'s one document,
//! `bko-backup-run`.

use crate::exit::{Exit, Stop};
use crate::system::{Capture, How};
use bko_holt::json::{Obj, Value};
use std::io::Write;
use std::path::PathBuf;

/// The longest list of unreadable entries the result document carries
/// (all are in the log).
pub const UNREADABLE_LISTED: usize = 100;

/// Everything a run found worth telling, built as it goes.
#[derive(Debug, Default)]
pub struct Report {
    /// Lines every result carries: what is left out, read live, mounted for
    /// the run, and what later build steps would have done.
    pub said: Vec<String>,
    /// Those of them setup is to be run again for (`tree::plan_run`); None:
    /// the run didn't get to look.
    pub setup_again: Option<Vec<String>>,
    pub capture: Vec<Capture>,
    /// The snapshot the backup saved, by the ID it was saved with.
    pub first_id: Option<String>,
    /// Its ID now (each tag change saves it anew).
    pub id: Option<String>,
    /// Its read-back passed and `bko-unchecked` was removed, the drive
    /// synced after it.
    pub checked: bool,
    /// Entries it couldn't read (`partial:N`).
    pub partial: usize,
    pub unreadable: Vec<String>,
    /// The run's log folder.
    pub log: Option<PathBuf>,
    pub dry_run: bool,
    /// Each hook command run (BB9), in order.
    pub hooks: Vec<crate::hook::Ran>,
    /// Step 16's stick write (`stick::Outcome::to_json`), when one was made.
    pub stick: Option<Value>,
    log_file: Option<std::fs::File>,
}

impl Report {
    /// Every later line also goes to FILE (the run's `run.log`).
    pub fn log_to(&mut self, file: std::fs::File, dir: PathBuf) {
        self.log_file = Some(file);
        self.log = Some(dir);
    }

    /// Another handle on the run's log (hooks write their output to it).
    pub fn log_file(&self) -> Option<std::fs::File> {
        self.log_file.as_ref().and_then(|f| f.try_clone().ok())
    }

    /// Says LINE on standard error and in the log.
    pub fn say(&mut self, line: &str) {
        for l in line.lines() {
            crate::api::write_stderr(&format!("bko-backup: {l}\n"));
            if let Some(f) = &mut self.log_file {
                // One write: a hook's output, read on threads of its own,
                // never lands inside the line.
                let _ = f.write_all(format!("{} {l}\n", bko_holt::timestamp()).as_bytes());
            }
        }
    }

    /// Says LINE and keeps it for the result.
    pub fn note(&mut self, line: impl Into<String>) {
        let line = line.into();
        self.say(&line);
        if !self.said.contains(&line) {
            self.said.push(line);
        }
    }

    /// The snapshot as it is said in a failure: its ID now and the one it
    /// was saved with.
    pub fn snapshot_words(&self) -> String {
        match (&self.id, &self.first_id) {
            (Some(now), Some(first)) if now != first => {
                format!("snapshot {now} (saved as {first})")
            }
            (Some(now), _) => format!("snapshot {now}"),
            (None, Some(first)) => format!("snapshot {first}"),
            (None, None) => "no snapshot".into(),
        }
    }
}

/// The capture table's last line (Consistency model), e.g. "3 of 4 file
/// systems captured at one moment (each its own moment; a btrfs's
/// subvolumes one after another); /boot/efi was read live and did not
/// change".
pub fn capture_line(rows: &[Capture]) -> String {
    let n = rows.len();
    let still: Vec<&Capture> = rows
        .iter()
        .filter(|c| matches!(c.how, How::Snapshot | How::Quiescent))
        .collect();
    let unchanged: Vec<&str> = rows
        .iter()
        .filter(|c| c.how == How::LiveUnchanged)
        .map(|c| c.path.as_str())
        .collect();
    let live: Vec<&str> = rows
        .iter()
        .filter(|c| c.how == How::Live)
        .map(|c| c.path.as_str())
        .collect();
    let fs = |k: usize| {
        if k == 1 {
            "file system"
        } else {
            "file systems"
        }
    };
    // No moment spans file systems, nor a btrfs's subvolumes (snapshotted
    // one after another): said whenever one is counted.
    let mut s = format!(
        "{} of {n} {} captured at one moment{}",
        still.len(),
        fs(n),
        if still.is_empty() {
            ""
        } else {
            " (each its own moment; a btrfs's subvolumes one after another)"
        }
    );
    if !unchanged.is_empty() {
        s = format!(
            "{s}; {} {} read live and did not change",
            unchanged.join(", "),
            if unchanged.len() == 1 { "was" } else { "were" }
        );
    }
    if !live.is_empty() {
        s = format!(
            "{s}; {} {} read live (files read at different moments)",
            live.join(", "),
            if live.len() == 1 { "was" } else { "were" }
        );
    }
    s
}

/// `run --json`'s document for a run that ended DONE (Ok: checked with
/// N unreadable entries; Err: its Stop).
pub fn run_doc(r: &Report, done: &Result<usize, Stop>) -> Value {
    let exit = crate::run::decide::exit_of(done);
    let (code, text) = match done {
        Ok(0) => ("checked", String::new()),
        Ok(_) => ("partial", String::new()),
        Err(s) => (s.code, s.text.trim_end_matches('\n').to_string()),
    };
    let capture: Vec<Value> = r
        .capture
        .iter()
        .map(|c| {
            Obj::new()
                .set("path", c.path.as_str())
                .set("fstype", c.fstype.as_str())
                .set("how", c.how.as_str())
                .build()
        })
        .collect();
    let strs = |v: &[String]| Value::Arr(v.iter().map(|s| Value::Str(s.clone())).collect());
    crate::api::header("bko-backup-run")
        .set("exit", u64::from(exit.code()))
        .set("code", code)
        .set("text", text.as_str())
        .set("dry_run", r.dry_run)
        .set("snapshot", r.id.clone().map_or(Value::Null, Value::Str))
        .set(
            "first_id",
            r.first_id.clone().map_or(Value::Null, Value::Str),
        )
        .set("checked", r.checked)
        .set("partial", u64::try_from(r.partial).unwrap_or(u64::MAX))
        .set(
            "unreadable",
            strs(&r.unreadable[..r.unreadable.len().min(UNREADABLE_LISTED)]),
        )
        .set("capture", Value::Arr(capture))
        .set("capture_line", capture_line(&r.capture))
        .set("said", strs(&r.said))
        .set(
            "setup_again",
            r.setup_again.as_deref().map_or(Value::Null, strs),
        )
        .set(
            "hooks",
            Value::Arr(r.hooks.iter().map(crate::hook::Ran::to_json).collect()),
        )
        .set("stick", r.stick.clone().unwrap_or(Value::Null))
        .set(
            "log",
            r.log
                .as_ref()
                .map_or(Value::Null, |p| Value::Str(p.display().to_string())),
        )
        .build()
}

/// The run's last line on standard error.
pub fn last_line(r: &Report, done: &Result<usize, Stop>) -> String {
    match done {
        Ok(0) if r.dry_run => "dry run: every check passed; nothing was written".into(),
        Ok(0) => format!(
            "checked: {}; {}",
            r.snapshot_words(),
            capture_line(&r.capture)
        ),
        Ok(n) => format!(
            "checked but PARTIAL: {}, tagged partial:{n}: {n} entr{} couldn't be read and are listed in the log; {}",
            r.snapshot_words(),
            if *n == 1 { "y" } else { "ies" },
            capture_line(&r.capture)
        ),
        Err(s) if s.exit == Exit::Damaged => format!(
            "repository damaged: {} (runs stop until `bko-backup check --repair`)",
            s.text
        ),
        Err(s) => s.text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(p: &str, how: How) -> Capture {
        Capture {
            path: p.into(),
            fstype: "ext4".into(),
            how,
        }
    }

    #[test]
    fn capture_lines() {
        let rows = [
            row("/", How::Snapshot),
            row("/home", How::Snapshot),
            row("/srv", How::Quiescent),
            row("/boot/efi", How::LiveUnchanged),
        ];
        assert_eq!(
            capture_line(&rows),
            "3 of 4 file systems captured at one moment (each its own moment; a btrfs's subvolumes one after another); /boot/efi was read live and did not change"
        );
        let rows = [row("/", How::Live), row("/boot", How::Live)];
        assert_eq!(
            capture_line(&rows),
            "0 of 2 file systems captured at one moment; /, /boot were read live (files read at different moments)"
        );
        assert_eq!(
            capture_line(&[]),
            "0 of 0 file systems captured at one moment"
        );
    }

    #[test]
    fn documents() {
        let mut r = Report {
            first_id: Some("a".into()),
            id: Some("b".into()),
            checked: true,
            partial: 2,
            ..Report::default()
        };
        r.note("x");
        r.note("x");
        assert_eq!(r.said, ["x"]);
        let v = run_doc(&r, &Ok(2));
        assert_eq!(v.get_str("format"), Some("bko-backup-run"));
        assert_eq!(v.get_u64("exit"), Some(5));
        assert_eq!(v.get_str("code"), Some("partial"));
        assert_eq!(v.get_str("snapshot"), Some("b"));
        let v = run_doc(&r, &Err(Stop::new(Exit::Damaged, "damaged", "pack x\n")));
        assert_eq!(v.get_u64("exit"), Some(6));
        assert_eq!(v.get_str("text"), Some("pack x"));
        assert_eq!(r.snapshot_words(), "snapshot b (saved as a)");
        assert!(last_line(&r, &Ok(2)).contains("partial:2"));
        assert!(last_line(&r, &Err(Stop::new(Exit::Damaged, "d", "p"))).contains("check --repair"));
    }
}
