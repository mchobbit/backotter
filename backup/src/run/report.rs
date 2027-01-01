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
    /// go: the run matters more than what it says.  A control character in it
    /// (a tool's words may have any) is said as a space.
    pub fn say(&mut self, line: &str) {
        // autorewritten
        for one in line.lines() {
            let one = one.replace(char::is_control, " ");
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
    use crate::hook::exec::{End, Stage};
    use bko_holt::json::parse;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    const EACH: &str = " (each its own moment; a btrfs's subvolumes one after another)";

    /// A capture table of ROWS, each file system an ext4.
    fn table(rows: &[(&str, How)]) -> Vec<Capture> {
        rows.iter()
            .map(|&(path, how)| Capture {
                path: path.into(),
                fstype: "ext4".into(),
                how,
            })
            .collect()
    }

    /// A report on a snapshot with the ID now NOW, saved as FIRST.
    fn saved(now: Option<&str>, first: Option<&str>) -> Report {
        Report {
            id: now.map(Into::into),
            first_id: first.map(Into::into),
            ..Report::default()
        }
    }

    #[test]
    fn capture_lines() {
        // autorewritten
        use How::{Live, LiveUnchanged, Quiescent, Snapshot};
        let cases: [(&[(&str, How)], String); 7] = [
            (&[], "0 of 0 file systems captured at one moment".into()),
            (
                &[("/", Snapshot)],
                format!("1 of 1 file system captured at one moment{EACH}"),
            ),
            (
                &[("/", Quiescent), ("/home", Snapshot)],
                format!("2 of 2 file systems captured at one moment{EACH}"),
            ),
            (
                &[("/", Live)],
                "0 of 1 file system captured at one moment; / was read live (files read at different moments)".into(),
            ),
            (
                &[("/b", LiveUnchanged), ("/a", LiveUnchanged)],
                "0 of 2 file systems captured at one moment; /b, /a were read live and did not change".into(),
            ),
            (
                &[("/", Snapshot), ("/home", Snapshot), ("/srv", Quiescent), ("/boot/efi", LiveUnchanged)],
                format!("3 of 4 file systems captured at one moment{EACH}; /boot/efi was read live and did not change"),
            ),
            // The unchanged come first, wherever they are in the table.
            (
                &[("/z", Live), ("/boot", LiveUnchanged), ("/", Snapshot), ("/a", Live)],
                format!("1 of 4 file systems captured at one moment{EACH}; /boot was read live and did not change; /z, /a were read live (files read at different moments)"),
            ),
        ];
        for (rows, want) in cases {
            assert_eq!(capture_line(&table(rows)), want);
        }
    }

    #[test]
    fn snapshots_are_named() {
        // autorewritten
        for (now, first, want) in [
            (None, None, "no snapshot"),
            (None, Some("a"), "snapshot a"),
            (Some("b"), None, "snapshot b"),
            (Some("a"), Some("a"), "snapshot a"),
            (Some("b"), Some("a"), "snapshot b (saved as a)"),
        ] {
            let r = saved(now, first);
            assert_eq!(r.snapshot_words(), want);
            let doc = run_doc(&r, &Ok(0));
            assert_eq!(doc.get_str("snapshot"), now);
            assert_eq!(doc.get_str("first_id"), first);
        }
    }

    #[test]
    fn last_lines() {
        // autorewritten
        let real = Report {
            capture: table(&[("/", How::Snapshot)]),
            ..saved(Some("b"), Some("a"))
        };
        let dry = Report {
            dry_run: true,
            ..Report::default()
        };
        let captured = format!("1 of 1 file system captured at one moment{EACH}");
        let stop = |exit, text: &str| Err(Stop::new(exit, "code", text));
        for (r, done, want) in [
            (
                &real,
                Ok(0),
                format!("checked: snapshot b (saved as a); {captured}"),
            ),
            (
                &real,
                Ok(1),
                format!("checked but PARTIAL: snapshot b (saved as a), tagged partial:1: 1 entry couldn't be read and are listed in the log; {captured}"),
            ),
            (
                &real,
                Ok(2),
                format!("checked but PARTIAL: snapshot b (saved as a), tagged partial:2: 2 entries couldn't be read and are listed in the log; {captured}"),
            ),
            (
                &dry,
                Ok(0),
                "dry run: every check passed; nothing was written".into(),
            ),
            (
                &dry,
                Ok(3),
                "checked but PARTIAL: no snapshot, tagged partial:3: 3 entries couldn't be read and are listed in the log; 0 of 0 file systems captured at one moment".into(),
            ),
            (
                &real,
                stop(Exit::Damaged, "pack x\n"),
                "repository damaged: pack x\n (runs stop until `bko-backup check --repair`)".into(),
            ),
            (&real, stop(Exit::Failed, "no room\n"), "no room\n".into()),
            (&dry, stop(Exit::Refused, ""), String::new()),
        ] {
            assert_eq!(last_line(r, &done), want, "{done:?}");
        }
    }

    /// Checks R's document for DONE: MEMBERS (JSON) after the header, in
    /// that order.
    fn check_doc(r: &Report, done: &Result<usize, Stop>, members: &str) {
        // autorewritten
        let doc = run_doc(r, done);
        let want = format!(
            r#"{{"format": "bko-backup-run", "schema": {}, "version": "{}", "generated": "{}", {members}}}"#,
            crate::api::SCHEMA,
            crate::api::VERSION,
            doc.get_str("generated").unwrap(),
        );
        // As `{:?}` shows them: `==` takes an Int for a UInt.
        assert_eq!(format!("{doc:?}"), format!("{:?}", parse(&want).unwrap()));
    }

    #[test]
    fn whole_documents() {
        // autorewritten
        check_doc(
            &Report::default(),
            &Ok(0),
            r#""exit": 0, "code": "checked", "text": "", "dry_run": false,
               "snapshot": null, "first_id": null, "checked": false,
               "partial": 0, "unreadable": [], "capture": [],
               "capture_line": "0 of 0 file systems captured at one moment",
               "said": [], "hooks": [], "stick": null, "log": null"#,
        );
        let full = Report {
            said: vec!["two\nlines".into(), String::new()],
            capture: table(&[("/", How::Live), ("/é \"q\"", How::LiveUnchanged)]),
            checked: true,
            partial: usize::MAX,
            unreadable: vec!["/x: denied".into(), "/x: denied".into()],
            log: Some(OsStr::from_bytes(b"/var/log/run \xff").into()),
            dry_run: true,
            hooks: vec![
                Ran {
                    name: "pg".into(),
                    stage: Stage::Pre,
                    pending: true,
                    end: End::Exit(1),
                    secs: 3,
                    tail: vec!["not in the document".into()],
                },
                Ran {
                    name: "db".into(),
                    stage: Stage::Post,
                    pending: false,
                    end: End::Exit(0),
                    secs: 0,
                    tail: Vec::new(),
                },
            ],
            stick: Some(Obj::new().set("wrote", true).build()),
            ..saved(Some("b"), Some("a"))
        };
        // `partial` is the report's own count, whatever DONE says.
        let members = |ended: &str| {
            format!(
                r#"{ended}, "dry_run": true,
                   "snapshot": "b", "first_id": "a", "checked": true,
                   "partial": {}, "unreadable": ["/x: denied", "/x: denied"],
                   "capture": [
                       {{"path": "/", "fstype": "ext4", "how": "live"}},
                       {{"path": "/é \"q\"", "fstype": "ext4", "how": "live-unchanged"}}],
                   "capture_line": "0 of 2 file systems captured at one moment; /é \"q\" was read live and did not change; / was read live (files read at different moments)",
                   "said": ["two\nlines", ""],
                   "hooks": [
                       {{"name": "pg", "stage": "pre", "pending": true,
                         "ok": false, "end": "exited 1", "seconds": 3}},
                       {{"name": "db", "stage": "post", "pending": false,
                         "ok": true, "end": "exited 0", "seconds": 0}}],
                   "stick": {{"wrote": true}}, "log": "/var/log/run \ufffd""#,
                usize::MAX
            )
        };
        let partial = r#""exit": 5, "code": "partial", "text": """#;
        check_doc(&full, &Ok(1), &members(partial));
        // Only the line ends that close the text go.
        let stop = Stop::new(Exit::Damaged, "damaged", "\n pack x\r\npack y \r\n\n");
        let damaged = r#""exit": 6, "code": "damaged", "text": "\n pack x\r\npack y \r""#;
        check_doc(&full, &Err(stop), &members(damaged));
    }

    #[test]
    fn at_most_100_unreadable_are_listed() {
        // autorewritten
        for (there, listed) in [(99, 99), (100, 100), (101, 100), (250, 100)] {
            let names: Vec<String> = (0..there).map(|i| format!("/f{i}")).collect();
            let r = Report {
                partial: there,
                unreadable: names.clone(),
                ..Report::default()
            };
            let doc = run_doc(&r, &Ok(there));
            let want = Value::from(names[..listed].to_vec());
            assert_eq!(doc.get("unreadable"), Some(&want));
            assert_eq!(doc.get_u64("partial"), u64::try_from(there).ok());
        }
    }

    /// Every write of `say` and `note`, in order: a test starts itself again
    /// as a child that writes to a datagram socket, which keeps each write
    /// apart.  Linux only: elsewhere a full socket may refuse a write rather
    /// than wait.
    #[cfg(target_os = "linux")]
    mod writes {
        use super::*;
        use std::os::fd::{AsFd, OwnedFd};
        use std::os::unix::net::UnixDatagram;
        use std::process::{Command, Stdio};

        /// Set in the child.
        const CHILD: &str = "BKO_BACKUP_TEST_REPORT_CHILD";

        /// What the child does: its standard input is the socket, to log to.
        fn child() {
            // autorewritten
            let mut r = Report::default();
            assert!(r.log_file().is_none());
            r.say("no log yet\nnor now");
            let socket = std::io::stdin().as_fd().try_clone_to_owned().unwrap();
            let dir = PathBuf::from(OsStr::from_bytes(b"/logs/\xff"));
            r.log_to(socket.into(), dir.clone());
            assert_eq!(r.log, Some(dir));
            r.say("");
            r.say("one\n\n  two \r\nthree\r\x1b[2Jstill {three}\u{9b}");
            assert!(r.said.is_empty());
            // A dry run is logged as any other.
            r.dry_run = true;
            r.note("kept");
            r.note(String::from("a\nb\n"));
            r.note("kept");
            r.note("");
            assert_eq!(r.said, ["kept", "a\nb\n", ""]);
            let mut hook = r.log_file().unwrap();
            hook.write_all(b"a hook's\n").unwrap();
            // Open for reading only: each write to it fails.
            let unwritable = File::open(std::env::current_exe().unwrap()).unwrap();
            r.log_to(unwritable, "/logs/2".into());
            assert_eq!(r.log, Some("/logs/2".into()));
            r.note("not logged\nnor this");
            assert_eq!(r.said.len(), 4);
        }

        /// The child's writes to the socket: its log, and its standard error
        /// too unless that is STDERR.
        fn writes_of_child(stderr: Option<Stdio>) -> Vec<String> {
            // autorewritten
            let (ours, theirs) = UnixDatagram::pair().unwrap();
            let socket = || Stdio::from(OwnedFd::from(theirs.try_clone().unwrap()));
            let (_, module) = module_path!().split_once("::").unwrap();
            let name = format!("{module}::each_line_is_one_write");
            let mut running = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture", "--test-threads", "1"])
                .env(CHILD, "1")
                .env("SOURCE_DATE_EPOCH", "86400")
                .stdin(socket())
                .stdout(Stdio::null())
                .stderr(stderr.unwrap_or_else(socket))
                .spawn()
                .unwrap();
            // An empty datagram, sent once the child has ended, is the end.
            let ended = std::thread::spawn(move || {
                let status = running.wait();
                let _ = theirs.send(b"");
                status.unwrap()
            });
            let mut writes = Vec::new();
            let mut buf = [0; 4096];
            loop {
                match ours.recv(&mut buf).unwrap() {
                    0 => break,
                    n => writes.push(String::from_utf8_lossy(&buf[..n]).into_owned()),
                }
            }
            // A child that sent the empty one itself can't wait for a reader.
            drop(ours);
            assert!(ended.join().unwrap().success(), "{writes:#?}");
            assert!(!writes.is_empty(), "is `name` still the test's name?");
            writes
        }

        #[test]
        fn each_line_is_one_write() {
            // autorewritten
            if std::env::var_os(CHILD).is_some() {
                child();
                return;
            }
            let mut both = vec![
                "bko-backup: no log yet\n".to_string(),
                "bko-backup: nor now\n".into(),
            ];
            let mut log = Vec::new();
            for l in [
                "one",
                "",
                "  two ",
                "three  [2Jstill {three} ",
                "kept",
                "a",
                "b",
                "kept",
            ] {
                let logged = format!("1970-01-02T00:00:00Z {l}\n");
                both.extend([format!("bko-backup: {l}\n"), logged.clone()]);
                log.push(logged);
            }
            both.extend(
                [
                    "a hook's\n",
                    "bko-backup: not logged\n",
                    "bko-backup: nor this\n",
                ]
                .map(String::from),
            );
            log.push("a hook's\n".into());
            assert_eq!(writes_of_child(None), both);
            // With nobody left to read standard error, the log has it all.
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            assert_eq!(writes_of_child(Some(writer.into())), log);
        }
    }
}
