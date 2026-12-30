//! What a run tells (docs/design/bko-backup.md, "CLI" and "Consistency
//! model"): each step, said on standard error and in the run's log; the
//! lines its result carries; the line on what was captured at one moment;
//! the run's last line; and the document, `bko-backup-run`, that
//! `run --json` prints and the log folder's result.json holds.

use crate::exit::{Exit, Stop};
use crate::hook::Ran;
use crate::system::{Capture, How};
use bko_holt::json::{Obj, Value};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

/// The most unreadable entries the result document lists (the log has them
/// all).
pub const UNREADABLE_LISTED: usize = 100;

/// Everything a run found worth telling, built as it goes.
#[derive(Debug, Default)]
pub struct Report {
    /// The lines the result carries (`note`), each once: what was left out
    /// or read live, what went wrong without failing the run, what was
    /// forgotten.
    pub said: Vec<String>,
    /// The capture table, a row for each file system.  Until step 10 has
    /// checked how each was captured: how the run means to.
    pub capture: Vec<Capture>,
    /// The snapshot the backup saved, by the ID it was saved with.
    pub first_id: Option<String>,
    /// Its ID now (each tag change saves it anew).
    pub id: Option<String>,
    /// Its read-back passed and `bko-unchecked` was removed, the drive
    /// synced after it.
    pub checked: bool,
    /// How many entries couldn't be read (`partial:N`).
    pub partial: usize,
    /// The backup's warnings about them.
    pub unreadable: Vec<String>,
    /// The run's log folder.
    pub log: Option<PathBuf>,
    pub dry_run: bool,
    /// Each hook command run (BB9), in order.
    pub hooks: Vec<Ran>,
    /// Step 16's stick write (`stick::Outcome::to_json`), when one was made.
    pub stick: Option<Value>,
    /// The run's `run.log`, once there is one.
    log_file: Option<File>,
}

impl Report {
    /// From now on, what is said also goes to FILE, the `run.log` in the
    /// run's log folder DIR.
    pub fn log_to(&mut self, file: File, dir: PathBuf) {
        self.log_file = Some(file);
        self.log = Some(dir);
    }

    /// Another handle on the run's log (hooks write their output to it).
    pub fn log_file(&self) -> Option<File> {
        self.log_file.as_ref()?.try_clone().ok()
    }

    /// Says LINE on standard error and, with the time, in the log.  A text
    /// of several lines is said line by line.  A write that fails is let
    /// go: the run matters more than what it says.
    pub fn say(&mut self, line: &str) {
        // autorewritten
        for one in line.lines() {
            crate::api::write_stderr(&format!("bko-backup: {one}\n"));
            if let Some(log) = &mut self.log_file {
                // Made whole first, so that it is one write: threads that
                // copy a hook's output to the log can't get inside the line.
                let stamped = format!("{} {one}\n", bko_holt::timestamp());
                let _ = log.write_all(stamped.as_bytes());
            }
        }
    }

    /// Says LINE, and keeps it for the result unless it is there already.
    pub fn note(&mut self, line: impl Into<String>) {
        let line = line.into();
        self.say(&line);
        if !self.said.contains(&line) {
            self.said.push(line);
        }
    }

    /// The snapshot as the last line and a failure name it: by its ID now,
    /// and by the one it was saved with if that was another.
    pub fn snapshot_words(&self) -> String {
        match (&self.id, &self.first_id) {
            (Some(now), Some(first)) if now != first => {
                format!("snapshot {now} (saved as {first})")
            }
            (Some(id), _) | (None, Some(id)) => format!("snapshot {id}"),
            (None, None) => "no snapshot".into(),
        }
    }
}

/// The capture table ROWS in one line (Consistency model), e.g. "3 of 4 file
/// systems captured at one moment (each its own moment; a btrfs's
/// subvolumes one after another); /boot/efi was read live and did not
/// change".
pub fn capture_line(rows: &[Capture]) -> String {
    // autorewritten
    let at_one_moment = rows
        .iter()
        .filter(|row| matches!(row.how, How::Snapshot | How::Quiescent))
        .count();
    let mut line = format!(
        "{at_one_moment} of {} file system{} captured at one moment",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" }
    );
    if at_one_moment > 0 {
        // Said even of one: it may be a btrfs, whose subvolumes are
        // snapshotted one after another.
        line.push_str(" (each its own moment; a btrfs's subvolumes one after another)");
    }
    for (how, read) in [
        (How::LiveUnchanged, "read live and did not change"),
        (How::Live, "read live (files read at different moments)"),
    ] {
        let paths: Vec<&str> = rows
            .iter()
            .filter(|row| row.how == how)
            .map(|row| row.path.as_str())
            .collect();
        let were = match paths.len() {
            0 => continue,
            1 => "was",
            _ => "were",
        };
        line = format!("{line}; {} {were} {read}", paths.join(", "));
    }
    line
}

/// The `bko-backup-run` document of a run that ended DONE (Ok: checked,
/// with that many entries unreadable; Err: why it stopped).
pub fn run_doc(r: &Report, done: &Result<usize, Stop>) -> Value {
    // autorewritten
    let (code, text) = match done {
        Ok(0) => ("checked", ""),
        Ok(_) => ("partial", ""),
        Err(stop) => (stop.code, stop.text.trim_end_matches('\n')),
    };
    let unreadable: Vec<&String> = r.unreadable.iter().take(UNREADABLE_LISTED).collect();
    let capture: Vec<Obj> = r
        .capture
        .iter()
        .map(|row| {
            Obj::new()
                .set("path", &row.path)
                .set("fstype", &row.fstype)
                .set("how", row.how.as_str())
        })
        .collect();
    let hooks: Vec<Value> = r.hooks.iter().map(Ran::to_json).collect();
    // JSON text is Unicode: other bytes in the path are shown as U+FFFD.
    let log = r.log.as_ref().map(|dir| dir.display().to_string());
    crate::api::header("bko-backup-run")
        .set("exit", crate::run::decide::exit_of(done).code())
        .set("code", code)
        .set("text", text)
        .set("dry_run", r.dry_run)
        .set("snapshot", r.id.as_ref())
        .set("first_id", r.first_id.as_ref())
        .set("checked", r.checked)
        .set("partial", r.partial)
        .set("unreadable", unreadable)
        .set("capture", capture)
        .set("capture_line", capture_line(&r.capture))
        .set("said", r.said.clone())
        .set("hooks", hooks)
        .set("stick", r.stick.clone())
        .set("log", log)
        .build()
}

/// The last line of a run that ended DONE (Ok: checked, with that many
/// entries unreadable; Err: why it stopped), without "bko-backup: " before
/// it.
pub fn last_line(r: &Report, done: &Result<usize, Stop>) -> String {
    // autorewritten
    let snapshot = r.snapshot_words();
    let captured = capture_line(&r.capture);
    match done {
        Ok(0) if r.dry_run => "dry run: every check passed; nothing was written".into(),
        Ok(0) => format!("checked: {snapshot}; {captured}"),
        Ok(n) => {
            let entries = if *n == 1 { "entry" } else { "entries" };
            format!(
                "checked but PARTIAL: {snapshot}, tagged partial:{n}: {n} {entries} couldn't be read and are listed in the log; {captured}"
            )
        }
        Err(stop) if stop.exit == Exit::Damaged => format!(
            "repository damaged: {} (runs stop until `bko-backup check --repair`)",
            stop.text
        ),
        Err(stop) => stop.text.clone(),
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
