//! `bko-rescue --demo` (RT6-RT8): every widget in a row, in full screen
//! or plain mode as the profile says, for the pty runs and later spikes.
//!
//! Back goes a page back.  `P` on the first page, and `p` on the
//! too-small notice, go on in plain mode at the same page.  Only a
//! password's length is ever shown.
//!
//! The last page before the summary runs a fake bko-holt, and only one
//! named with `--holt PATH` (`testvm/rescue/fake-bko-holt`): the demo
//! never starts the real bko-holt by itself.  The page
//!
//! - asks for a passphrase and writes it to a key file (0600, in a new
//!   0700 directory, no newline), and beside it the backup password typed
//!   before, as a password file;
//! - runs `PATH load ... --json --repo URL --password-file FILE
//!   --key-file NAME=FILE`, never with `--commit`, and with
//!   `BKO_HOLT_NO_COMMIT=1`;
//! - follows its events with the gauge, and removes both files as soon as
//!   the fake has exited.
//!
//! While the fake runs, SIGINT is caught, and in plain mode SIGHUP and
//! SIGTERM too (the full screen's `Term` catches those already).  The
//! page then stops the fake and removes the key file before the signal
//! ends the program.  The fake runs in a process group of its own, so a
//! Ctrl-C on the terminal reaches only bko-rescue.
//!
//! The events are holt-json.md's `bko-holt-events` (RT10h).  `Follow`
//! reads them, for the demo and for the real restore (`app/restore.rs`).
//! The demo stops the fake unless `start` says it is a dry run that
//! doesn't commit.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Instant;

use crate::json::{self, Value};
use crate::plain::{Plain, StdLine};
use crate::secret::{self, Secret};
use crate::term::ffi;
use crate::term::profile::Profile;
use crate::text::{cap, Clean};
use crate::ui::{Answer, Button, Chrome, Input, Menu, Message, Password, Progress, Question, Radio, TextView, Tick, Ui};
use crate::widgets::FullScreen;

/// What the pages were given, for the last one, and the fake to run.
#[derive(Default)]
pub struct Seen {
    pub machine: Option<usize>,
    pub address: String,
    pub password_chars: usize,
    /// The backup password, for the restore page's password file; wiped
    /// when the tour ends.
    pub password: Option<Secret>,
    pub action: Option<usize>,
    pub restore: Option<bool>,
    /// How the fake's restore ended, in words.
    pub run: Option<String>,
    /// `--holt PATH`: the fake bko-holt the restore page runs.
    pub holt: Option<String>,
    /// The pages are in plain mode, where nothing else catches SIGHUP
    /// and SIGTERM.
    pub plain: bool,
}

pub const PAGES: usize = 9;

/// The page that runs the fake.
pub const RESTORE_PAGE: usize = 7;

fn o(s: &str) -> Clean {
    Clean::ours(s)
}

/// One page.  `Ok` goes on, `Back` goes back.
pub fn page(ui: &mut dyn Ui, n: usize, seen: &mut Seen) -> Answer<()> {
    // autorewritten
    match n {
        0 => machine_page(ui, seen),
        1 => address_page(ui, seen),
        2 => password_page(ui, seen),
        3 => menu_page(ui, seen),
        4 => question_page(ui, seen),
        5 => plan_page(ui),
        6 => gauge_page(ui),
        RESTORE_PAGE => match seen.holt.clone() {
            Some(holt) => restore(ui, &holt, seen),
            None => no_fake_page(ui, seen),
        },
        _ => summary_page(ui, seen),
    }
}

/// A radio list.  The first page: it has a Shell button and no Back.
fn machine_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    // autorewritten
    let mut r = Radio::new(
        Chrome::ours("Machine", "Which machine is this?").first(),
        o("The stick knows these machines.  None of them was backed up from this computer.  Pick the one you are restoring."),
        vec![
            o("lovelace   Debian 13      newest backup 22 Nov 2026 02:00 CET"),
            o("babbage    Fedora 45      newest backup 21 Nov 2026 03:00 EST"),
            o("hopper     FreeBSD 15.0   newest backup 18 Nov 2026 01:00 UTC"),
        ],
        None,
    );
    r.none = o("Pick a machine first: move to it with the arrows.");
    r.after = o("The one you pick is restored onto this computer, so check the name.");
    r.buttons = vec![Button::ok(), Button::shell()];
    ui.radio(&r).map(|i| seen.machine = Some(i))
}

/// A field, which starts with what was typed before.
fn address_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    let mut i = Input::new(
        Chrome::ours("Machine", "Where is the backup?"),
        o("Type the address of your backup, as written on the sheet from when the backups were set up:"),
    );
    i.value = seen.address.clone();
    i.after = o("For example:  sftp://nas.local/backotter/lovelace");
    ui.input(&i).map(|s| seen.address = s)
}

/// The password is kept for the restore page's `--password-file`; one
/// typed before is wiped as the new one takes its place.
fn password_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    let p =
        Password::new(Chrome::ours("Repository", "The backup password"), o("Type the backup password.  Each key shows as a *."));
    ui.password(&p).map(|s| {
        seen.password_chars = s.chars();
        seen.password = Some(s);
    })
}

fn menu_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    // autorewritten
    let items = [
        ("Restore", "put the backup back onto this computer's disks"),
        ("Check", "read the backup through without writing anything"),
        ("Keyboard", "change the keyboard layout"),
        ("Report", "save a bug report on the stick"),
        ("Shell", "a root shell; leaving it comes back here"),
    ];
    let m = Menu::new(
        Chrome::ours("Menu", "What now?"),
        o("A menu: the arrows move, Enter picks."),
        items.map(|(name, what)| (o(name), o(what))).to_vec(),
    );
    ui.menu(&m).map(|i| seen.action = Some(i))
}

fn question_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    let mut q = Question::new(
        Chrome::ours("Review", "Restore now?"),
        o("Nothing will be written: this is the demo.  Yes and No both go on."),
    );
    q.no_first = true;
    q.buttons = vec![Button::back()];
    ui.yes_no(&q).map(|yes| seen.restore = Some(yes))
}

/// A text view: lines too long for the screen, more of them than fit on
/// it, and an escape sequence that must come out cleaned.
fn plan_page(ui: &mut dyn Ui) -> Answer<()> {
    // autorewritten
    let mut lines = vec![
        o("# == partition (2 disks)"),
        o("# GPT, 4 partitions, as lovelace's sda"),
        o("sfdisk --wipe always --wipe-partitions always /dev/nvme0n1 <<'EOF'"),
        o("/dev/nvme0n1p1 : start=2048, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=0F3A9B21-7C44-4E0D-9F11-2B6E8D0C5A17"),
    ];
    lines.extend((0..30).map(|i| Clean::line(&format!("line {i} of the plan \x1b[31m(an escape, cleaned)"), cap::LOG_LINE)));
    let mut v = TextView::new(Chrome::ours("Review", "Every command, in order"), lines);
    v.buttons.push(Button::back());
    ui.view(&v)
}

/// A gauge that fills in twenty steps by itself.
fn gauge_page(ui: &mut dyn Ui) -> Answer<()> {
    // autorewritten
    let mut p = Progress::new(Chrome::ours("Restore", "Restoring lovelace"), o("[>] Copy your files back"));
    p.buttons = vec![Button::back()];
    let mut step = 0u8;
    let mut tick = || {
        step += 1;
        if step > 20 {
            return Tick::Done;
        }
        Tick::At {
            text: (step == 20).then(|| o("[x] Copy your files back")),
            pct: Some(step * 5),
            line: o(&format!("{:.1} of 61.2 GB", f32::from(step) * 3.06)),
            next_ms: 150,
        }
    };
    ui.progress(&p, &mut tick)
}

/// The restore page without `--holt`.
fn no_fake_page(ui: &mut dyn Ui, seen: &mut Seen) -> Answer<()> {
    let mut m = Message::new(
        Chrome::ours("Restore", "Nothing to run"),
        o("This page runs a fake bko-holt and follows it with the gauge.  Name one with --holt PATH (testvm/rescue/fake-bko-holt) to see it.  The demo never runs the real bko-holt."),
    );
    m.buttons = vec![Button::ok(), Button::back()];
    ui.message(&m).map(|()| seen.run = Some("not run".to_string()))
}

/// The last page: what the other pages were given.
fn summary_page(ui: &mut dyn Ui, seen: &Seen) -> Answer<()> {
    // autorewritten
    let row = |picked: Option<usize>| picked.map_or("none".to_string(), |i| (i + 1).to_string());
    let restore = match seen.restore {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unanswered",
    };
    let given = format!(
        "Machine {}, action {}, restore {restore}, a password of {} characters, and the address:\n",
        row(seen.machine),
        row(seen.action),
        seen.password_chars,
    );
    let run = format!("\nThe fake's restore: {}.", seen.run.as_deref().unwrap_or("not reached"));
    // The address is cleaned by itself: it is one line, whatever is in it.
    let text = Clean::text(&given, cap::PROBLEM)
        .join("", &Clean::line(&seen.address, cap::LINE))
        .join("", &Clean::text(&run, cap::LINE));
    let mut m = Message::new(Chrome::ours("Done", "The end of the demo"), text);
    m.buttons = vec![Button::ok(), Button::back()];
    ui.message(&m)
}

/// Every page in turn on `ui`, from `start`.  Returns the page it
/// stopped on and the answer that stopped it: Ok after the last page,
/// Plain, Quit or Shell (which the demo doesn't open).
pub fn tour(ui: &mut dyn Ui, start: usize, seen: &mut Seen) -> (usize, Answer<()>) {
    // autoreviewed: original kept
    let mut n = start;
    loop {
        match page(ui, n, seen) {
            Answer::Ok(()) if n + 1 == PAGES => return (n, Answer::Ok(())),
            Answer::Ok(()) => n += 1,
            Answer::Back => n = n.saturating_sub(1),
            Answer::Button(_) => {}
            a => return (n, a),
        }
    }
}

/// `--demo`: full screen, or plain mode when the profile says so or the
/// user asks.  `holt` is `--holt`'s fake.  The exit status.
pub fn run(p: &Profile, holt: Option<&str>) -> i32 {
    // autorewritten
    let mut seen = Seen { holt: holt.map(str::to_string), ..Seen::default() };
    let mut at = 0;
    if p.plain.is_none() {
        match full_screen_tour(p, &mut seen) {
            Ok(n) => at = n,
            Err(status) => return status,
        }
    }
    seen.plain = true;
    let mut plain = Plain::new(StdLine::new(), p.lines);
    loop {
        let (n, a) = tour(&mut plain, at, &mut seen);
        match a {
            // No shell here, and plain mode already: the same page again.
            Answer::Shell | Answer::Plain => at = n,
            Answer::Quit => return i32::from(plain.error().is_some()),
            _ => return 0,
        }
    }
}

/// The tour in full screen.  `Ok` is the page to go on at in plain mode,
/// `Err` the exit status.  The terminal is back as it was by then.
fn full_screen_tour(p: &Profile, seen: &mut Seen) -> Result<usize, i32> {
    // autorewritten
    let mut screen = FullScreen::open(p).map_err(|e| {
        eprintln!("bko-rescue --demo: {e}");
        1
    })?;
    let mut at = 0;
    loop {
        let (n, a) = tour(&mut screen, at, seen);
        match a {
            // The demo opens no shell: the same page again.
            Answer::Shell => at = n,
            Answer::Plain => return Ok(n),
            Answer::Quit => {
                let error = screen.error().map(ToString::to_string);
                let status = screen.signal().map_or(i32::from(error.is_some()), |s| 128 + s);
                // The terminal first, or the error would go with the screen.
                drop(screen);
                if let Some(e) = error {
                    eprintln!("bko-rescue --demo: {e}");
                }
                return Err(status);
            }
            _ => return Err(0),
        }
    }
}

// ---- The restore page: the fake bko-holt, a key file, its events ----

/// The demo's one encrypted container, the NAME of `--key-file NAME=FILE`.
pub const KEY_NAME: &str = "sda3_crypt";

/// The password file's name in the run's directory.
pub const PASSWORD_NAME: &str = "password";

/// The command line after the program's path, as RT12's are: the
/// repository and, after these, `--password-file FILE --key-file
/// NAME=FILE`.  No `--commit`, ever.
pub const ARGS: &[&str] = &["load", "demo-system.json", "--json", "--through", "close", "--repo", DEMO_REPO];

/// The demo's repository: never reached, only named.
pub const DEMO_REPO: &str = "sftp://nas.local/backotter/lovelace";

/// The password file's text when none was typed on the password page (a
/// password file is never empty).
pub const DEMO_PASSWORD: &[u8] = b"demo-repository-password";

/// One event line at most (rescue-tui.md, "Hard limits in parsing").
pub const EVENT_LINE_MAX: usize = 64 * 1024;

/// The most of the fake's stderr kept for a message.
pub const STDERR_MAX: u64 = 64 * 1024;

/// The most stages a start event may name.
const STAGES_MAX: usize = 32;

/// The events file is read this much at a time, and at most
/// EVENTS_PER_POLL each look; the rest waits for the next.
const EVENTS_CHUNK: usize = 64 * 1024;
const EVENTS_PER_POLL: usize = 4 * 1024 * 1024;

const CANCEL: usize = 0;
const RAW: usize = 1;

/// The signals the restore page catches while the fake runs: SIGINT,
/// and in plain mode SIGHUP and SIGTERM.  Dropped after the `Run`, it
/// puts their default action back.  In plain mode a signal that came is
/// then raised again, so it ends the program once the fake is stopped
/// and the key file gone.  In full screen it is `Term`'s to take, which
/// puts the terminal back first.
struct Caught {
    plain: bool,
}

const PLAIN_SIGS: &[i32] = &[ffi::SIGINT, ffi::SIGHUP, ffi::SIGTERM];
const FULL_SIGS: &[i32] = &[ffi::SIGINT];

impl Caught {
    fn new(plain: bool) -> Caught {
        ffi::catch(if plain { PLAIN_SIGS } else { FULL_SIGS });
        Caught { plain }
    }
}

impl Drop for Caught {
    fn drop(&mut self) {
        if self.plain {
            ffi::default(PLAIN_SIGS);
            ffi::raise_pending();
        } else {
            ffi::default(FULL_SIGS);
        }
    }
}

/// The restore page: the passphrase, the run, then how it ended.
fn restore(ui: &mut dyn Ui, holt: &str, seen: &mut Seen) -> Answer<()> {
    // autorewritten
    let mut p = Password::new(
        Chrome::ours("Passphrases", "Unlock sda3_crypt"),
        o("The demo's disk is encrypted.  Type a passphrase for sda3_crypt: any will do.  The fake bko-holt checks only how it was handed on: as a file only bko-rescue can read, with no newline, gone once the fake has exited."),
    );
    p.after = o("Each key shows as a *.");
    let secret = match ui.password(&p) {
        Answer::Ok(s) => s,
        a => return a.map(|_| ()),
    };
    // Before the key file is written, and dropped only after the Run.
    let caught = Caught::new(seen.plain);
    let ended = follow(ui, holt, secret, seen);
    drop(caught);
    match ended {
        Ok(out) => show_outcome(ui, out, seen),
        Err(a) => a,
    }
}

/// How the run ended, with the fake's stderr behind a button if it wrote
/// any.
fn show_outcome(ui: &mut dyn Ui, out: Outcome, seen: &mut Seen) -> Answer<()> {
    // autorewritten
    seen.run = Some(out.short);
    let mut m = Message::new(Chrome::new(o("Restore"), out.title), out.text);
    if !out.raw.is_empty() {
        m.buttons.push(Button::other("Raw output", Some('o'), RAW));
    }
    let mut raw = TextView::new(Chrome::ours("Restore", "What the fake bko-holt wrote to stderr"), out.raw);
    raw.buttons.push(Button::back());
    loop {
        match ui.message(&m) {
            Answer::Button(RAW) => {
                if ui.view(&raw) == Answer::Quit {
                    return Answer::Quit;
                }
            }
            a => return a,
        }
    }
}

/// Start the fake and follow it to its end.  `Err` is the answer that
/// left the page: the Run is dropped by then, so the fake is stopped and
/// the key file gone.
fn follow(ui: &mut dyn Ui, holt: &str, secret: Secret, seen: &mut Seen) -> Result<Outcome, Answer<()>> {
    // autorewritten
    let mut run = match start_fake(holt, secret, seen.password.as_ref()) {
        Ok(r) => r,
        Err(e) => {
            let t = Clean::text(&format!("The fake bko-holt couldn't be started: {e}."), cap::PROBLEM);
            seen.run = Some("not started".to_string());
            return Err(ui.message(&Message::new(Chrome::ours("Restore", "Problem: nothing ran"), t)));
        }
    };
    let stopped = show_gauge(ui, &mut run)?;
    if stopped {
        run.stop();
    } else {
        run.wait();
    }
    Ok(run.outcome(stopped))
}

/// Start the fake with the passphrase and the backup password `typed`
/// (the demo's own when it is missing or empty).  Our copy of the
/// passphrase is wiped once the key file has it.
fn start_fake(holt: &str, secret: Secret, typed: Option<&Secret>) -> io::Result<Run> {
    let fallback = Secret::from_bytes(DEMO_PASSWORD);
    let password = typed.filter(|p| !p.is_empty()).unwrap_or(&fallback);
    let run = Run::start(holt, &secret, password, &std::env::temp_dir());
    drop(secret);
    run
}

/// The gauge while the fake runs.  True when Cancel is to stop it, false
/// when it ended by itself.  `Err` is an answer that leaves the page: a
/// signal, or `p` on the too-small notice (plain mode starts this page
/// again).
fn show_gauge(ui: &mut dyn Ui, run: &mut Run) -> Result<bool, Answer<()>> {
    // autorewritten
    let mut p = Progress::new(Chrome::ours("Restore", "Restoring lovelace"), run.follow.text(0));
    p.buttons = vec![Button::other("Cancel", None, CANCEL)];
    loop {
        match ui.progress(&p, &mut || tick(run)) {
            Answer::Ok(()) => return Ok(false),
            Answer::Button(CANCEL) => match ui.yes_no(&stop_question()) {
                Answer::Ok(true) => {
                    // It may have ended while the question was up: then it
                    // wasn't stopped, and says how it ended.
                    run.poll();
                    return Ok(!run.finished());
                }
                Answer::Ok(false) | Answer::Back | Answer::Button(_) => p.text = run.follow.text(run.ms()),
                a => return Err(a.map(|_| ())),
            },
            a => return Err(a),
        }
    }
}

/// One look at the run, for the gauge.
fn tick(run: &mut Run) -> Tick {
    run.poll();
    if run.finished() {
        return Tick::Done;
    }
    let f = &run.follow;
    Tick::At { text: Some(f.text(run.ms())), pct: f.pct(), line: f.figures(), next_ms: 100 }
}

/// Cancel's question.  In full screen, Enter at first and Esc both give
/// Keep going.
fn stop_question() -> Question {
    // autorewritten
    let mut q = Question::new(
        Chrome::ours("Restore", "Stop the restore?"),
        o("Stopping now leaves the disks half made.  It's the fake, so nothing is lost."),
    );
    q.yes = o("Stop");
    q.no = o("Keep going");
    q.no_first = true;
    q.esc_no = true;
    q
}

/// How a run ended, for its message.
pub struct Outcome {
    pub title: Clean,
    pub text: Clean,
    /// The summary page's words.
    pub short: String,
    /// The fake's stderr, its last 64 KiB, a line each.
    pub raw: Vec<Clean>,
}

/// Overwrite PATH with zeros to its length, then unlink it (holt-json.md,
/// Secrets 6).  Only a regular file (lstat) is overwritten: anything else
/// in its place is only unlinked.
fn wipe_file(path: &Path) {
    // Unlinked even when it can't be overwritten.
    let _ = overwrite(path);
    let _ = fs::remove_file(path);
}

fn overwrite(path: &Path) -> io::Result<()> {
    // autorewritten
    use std::io::Write as _;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Ok(());
    }
    let mut f = OpenOptions::new().write(true).open(path)?;
    let zeros = [0u8; 4096];
    let mut left = meta.len();
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        if f.write_all(&zeros[..n]).is_err() {
            break;
        }
        left -= n as u64;
    }
    // Even after an error: the zeros that were written must reach the disk.
    f.sync_data()
}

/// The fake bko-holt running, its key file, events and stderr, all in
/// one new 0700 directory.  Dropping it stops the fake if it still runs
/// and removes the files and the directory.
pub struct Run {
    dir: PathBuf,
    key: Option<PathBuf>,
    password: Option<PathBuf>,
    events: Option<File>,
    stderr: Option<PathBuf>,
    child: Option<Child>,
    status: Option<ExitStatus>,
    /// Every event read: the fake has exited and the file is read to its
    /// end, or the fake was stopped.
    drained: bool,
    /// EVENTS_CHUNK bytes, made once.
    buf: Vec<u8>,
    started: Instant,
    pub follow: Follow,
}

/// A new directory under `base` that only we can read: made here with
/// mode 0700, never one that was there already (someone else's could be
/// read by them).
fn private_dir(base: &Path) -> io::Result<PathBuf> {
    // autoreviewed: original kept
    let pid = std::process::id();
    for i in 0..100 {
        let d = base.join(format!("bko-rescue-demo-{pid}-{i}"));
        match fs::DirBuilder::new().mode(0o700).create(&d) {
            Ok(()) => {
                // The umask can only take bits away; ram_dir checks it.
                secret::ram_dir(&d)?;
                return Ok(d);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name for the demo's directory"))
}

/// A new 0600 file, made with O_EXCL.
fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

impl Run {
    /// Write the key file and the password file and start `holt`.
    pub fn start(holt: &str, secret: &Secret, password: &Secret, base: &Path) -> io::Result<Run> {
        // autorewritten
        // The Run owns the directory from the start: an error drops it,
        // and Drop removes what was made.
        let mut run = Run {
            dir: private_dir(base)?,
            key: None,
            password: None,
            events: None,
            stderr: None,
            child: None,
            status: None,
            drained: false,
            buf: vec![0u8; EVENTS_CHUNK],
            started: Instant::now(),
            follow: Follow::new(),
        };
        let key = run.key.insert(secret.write_file(&run.dir, KEY_NAME)?);
        let password = run.password.insert(password.write_file(&run.dir, PASSWORD_NAME)?);
        let events = run.dir.join("events");
        let stdout = new_file(&events)?;
        run.events = Some(File::open(&events)?);
        let stderr_path = run.dir.join("stderr");
        let stderr = new_file(&stderr_path)?;
        run.stderr = Some(stderr_path);
        // NAME=FILE as bytes: the path needn't be UTF-8.
        let mut key_arg = OsString::from(format!("{KEY_NAME}="));
        key_arg.push(key);
        let child = Command::new(holt)
            .args(ARGS)
            .arg("--password-file")
            .arg(password)
            .arg("--key-file")
            .arg(key_arg)
            .env("BKO_HOLT_NO_COMMIT", "1")
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            // A group of its own: a Ctrl-C on the terminal is ours.
            .process_group(0)
            .spawn()?;
        run.child = Some(child);
        run.started = Instant::now();
        Ok(run)
    }

    /// Milliseconds since the start.
    pub fn ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Read what's new in the events file, EVENTS_CHUNK at a time and at
    /// most EVENTS_PER_POLL.  True when it read to the end, or the events
    /// stopped making sense.
    fn read_events(&mut self) -> bool {
        // autorewritten
        let ms = self.ms();
        let Some(f) = &mut self.events else { return true };
        let mut got = 0;
        while got < EVENTS_PER_POLL && self.follow.error.is_none() {
            // A regular file: this never blocks.
            match f.read(&mut self.buf) {
                Ok(0) => return true,
                Ok(n) => {
                    got += n;
                    self.follow.feed(&self.buf[..n], ms);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return true,
            }
        }
        self.follow.error.is_some()
    }

    /// The fake exited: take its status, then remove the key file and
    /// the password file at once, as load's would be once load exits.
    fn exited(&mut self, st: ExitStatus) {
        self.status = Some(st);
        self.child = None;
        self.remove_key();
    }

    /// Wipe and remove the key file and the password file, if they are
    /// still there.
    fn remove_key(&mut self) {
        for path in [self.key.take(), self.password.take()].into_iter().flatten() {
            wipe_file(&path);
        }
    }

    /// One look: whether the fake has exited, then new events.  Events
    /// that make no sense, or a run that says it commits, stop it.
    pub fn poll(&mut self) {
        // autorewritten
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(st)) => self.exited(st),
                Ok(None) => {}
                Err(_) => return self.stop(),
            }
        }
        // Read after the look at the child: once it has exited, a read to
        // the end has every event.
        let at_end = self.read_events();
        if self.follow.error.is_some() || self.follow.not_dry().is_some() {
            self.stop();
        } else if self.child.is_none() && at_end {
            self.drained = true;
        }
    }

    /// Whether the fake has exited and its events are all read.
    pub fn finished(&self) -> bool {
        self.child.is_none() && self.drained
    }

    /// Reap the fake, blocking.
    fn reap(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        if let Ok(st) = child.wait() {
            self.exited(st);
        } else {
            let _ = child.kill();
            self.remove_key();
        }
    }

    /// Wait for the fake to exit, still reading its events, so events
    /// that make no sense stop it as they do while the gauge runs.
    pub fn wait(&mut self) {
        self.poll();
        while !self.finished() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.poll();
        }
    }

    /// Stop the fake (SIGKILL) and reap it.  Events it left unread
    /// don't count then.
    pub fn stop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
        }
        self.reap();
        self.drained = true;
    }

    /// The last 64 KiB of the fake's stderr, a line each.
    fn stderr_lines(&self) -> Vec<Clean> {
        let Some(mut f) = self.stderr.as_ref().and_then(|p| File::open(p).ok()) else { return Vec::new() };
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(STDERR_MAX)));
        let mut tail = Vec::new();
        // No more than that, should something still write to it.
        let _ = f.take(STDERR_MAX).read_to_end(&mut tail);
        String::from_utf8_lossy(&tail).lines().map(|l| Clean::line(l, cap::LOG_LINE)).collect()
    }

    /// How it ended, once it has.
    pub fn outcome(&self, stopped: bool) -> Outcome {
        judge(&self.follow, self.status, self.stderr_lines(), stopped)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
        // Gone already, unless the fake was never started.
        self.remove_key();
        self.events = None;
        let _ = fs::remove_file(self.dir.join("events"));
        let _ = fs::remove_file(self.dir.join("stderr"));
        let _ = fs::remove_dir(&self.dir);
    }
}

/// The last words of every ending but Done.
const SAFE: &str = "Nothing in the backup has been changed.";

/// An ending's title, its text, and the summary page's words for it.
type Ending = (&'static str, String, String);

/// How a run ended, from what its events said (`f`), its exit status, its
/// stderr's lines and whether Cancel stopped it.  Whatever doesn't make it
/// plainly done (a refusal, problems, a stop, an internal error, a skip
/// for a reason this bko-rescue doesn't know) isn't Done (Principle 6).
pub fn judge(f: &Follow, status: Option<ExitStatus>, raw: Vec<Clean>, stopped: bool) -> Outcome {
    let (title, text, short) = we_stopped_it(f, stopped).unwrap_or_else(|| it_ended(f, status));
    Outcome { title: Clean::line(title, cap::LINE), text: Clean::text(&text, cap::PROBLEM), short, raw }
}

/// The ending when bko-rescue stopped the run.  What was wrong with the
/// run comes first: it is said whether or not Cancel was pressed too.
fn we_stopped_it(f: &Follow, cancelled: bool) -> Option<Ending> {
    // autorewritten
    let title = "Problem: the restore was stopped";
    if let Some(e) = &f.error {
        let text = format!("bko-holt's events didn't make sense, so it was stopped: {}.  {SAFE}", e.as_str());
        return Some((title, text, "stopped: bad events".to_string()));
    }
    if let Some(why) = f.not_dry() {
        let said = match why {
            NotDry::Commits => "bko-holt said it would write to the disks, which the demo never asks for",
            NotDry::NotDryRun => "bko-holt didn't say this is a dry run (BKO_HOLT_NO_COMMIT), which the demo always asks for",
            NotDry::Ran => "bko-holt ran a command instead of only showing it, which the demo never asks for",
        };
        return Some((title, format!("{said}, so it was stopped.  {SAFE}"), format!("stopped: {}", why.short())));
    }
    cancelled.then(|| {
        let text = format!("The fake bko-holt was stopped, so its restore stopped half way.  {SAFE}");
        ("Stopped", text, "stopped".to_string())
    })
}

/// The ending of a run that ended by itself, from its last events and its
/// exit status.
fn it_ended(f: &Follow, status: Option<ExitStatus>) -> Ending {
    // autorewritten
    let code = status.and_then(|s| s.code());
    let ended = match (code, status) {
        (Some(c), _) => format!("exit status {c}"),
        (None, Some(_)) => "killed by a signal".to_string(),
        (None, None) => "no exit status".to_string(),
    };
    if let Some(r) = &f.refusal {
        return ended_refused(r, &ended);
    }
    if f.ended == Some(101) {
        let said = f.failed.as_ref().map(|x| format!("  It said: {}", x.text.as_str())).unwrap_or_default();
        return (
            "Problem: bko-holt failed",
            format!("bko-holt stopped on an internal error: report it.{said}\n\n{SAFE}"),
            format!("internal error ({ended})"),
        );
    }
    if f.ended == Some(5) || f.stopped == Some(true) {
        return (
            "Stopped",
            format!("bko-holt stopped on request, between commands, and said so (exit 5).  {SAFE}"),
            format!("stopped by bko-holt ({ended})"),
        );
    }
    if let Some(problems) = &f.problems {
        return ended_blocked(problems, &ended);
    }
    if let Some(x) = &f.failed {
        return ended_failed(x, &ended);
    }
    let title = "Problem: the restore failed";
    match f.ended {
        Some(0) if code == Some(0) => ended_well(f),
        Some(e) => (
            title,
            format!("bko-holt's end event says exit {e}, and it ended with {ended}.  {SAFE}"),
            format!("failed ({ended})"),
        ),
        None => (
            title,
            format!("bko-holt ended with {ended} and without its end event.  {SAFE}"),
            format!("failed ({ended}, no end event)"),
        ),
    }
}

/// A refusal document came instead of events.
fn ended_refused(r: &Refusal, ended: &str) -> Ending {
    // autorewritten
    let (code, text) = (r.code.as_str(), r.text.as_str());
    let exit = r.exit.map_or("no exit status in it".to_string(), |e| format!("exit status {e}"));
    (
        "Problem: bko-holt refused the run",
        format!(
            "bko-holt refused it before doing anything: {text}\n\n(code {code}, {exit}; bko-holt ended with {ended}.)  {SAFE}"
        ),
        format!("refused: {code}"),
    )
}

/// bko-holt's checks found problems, so it ran nothing: their codes and
/// texts, a line each.
fn ended_blocked(problems: &[(Clean, Clean)], ended: &str) -> Ending {
    // autorewritten
    let mut list: String = problems.iter().map(|(code, text)| format!("\n  {}: {}", code.as_str(), text.as_str())).collect();
    if problems.is_empty() {
        list.push_str("\n  (it named none)");
    }
    let first = problems.first().map_or("none named", |(code, _)| code.as_str());
    (
        "Problem: nothing ran",
        format!("bko-holt's checks found problems, so it ran nothing:\n{list}\n\n{SAFE}"),
        format!("blocked: {first} ({ended})"),
    )
}

/// A stage failed: what it said, what that means, its last lines.
fn ended_failed(x: &Failure, ended: &str) -> Ending {
    // autorewritten
    let (stage, said) = (x.stage.as_str(), x.text.as_str());
    let mut text = format!("Stage {stage} failed: {said}\n\n{}", failure_help(x));
    // The tail, unless the text has it already (bko-holt's does).
    if x.tail.iter().any(|l| !said.contains(l.as_str())) {
        text.push_str("\n\nIts last lines:");
        for l in &x.tail {
            text.push_str("\n    ");
            text.push_str(l.as_str());
        }
    }
    text.push_str(&format!("\n\nbko-holt ended with {ended}.  {SAFE}"));
    ("Problem: the restore failed", text, format!("failed in {stage}: {} ({ended})", x.code.as_str()))
}

/// Exit status 0, in the end event and of the process: Done, if every
/// stage is known to be through.
fn ended_well(f: &Follow) -> Ending {
    // autorewritten
    let unclear = |what: &str, short: &str| {
        (
            "Problem: the restore can't be called done",
            format!("bko-holt ended with exit status 0, but {what}, so the disks' status would have to be read first.  {SAFE}"),
            format!("unclear: {short}"),
        )
    };
    if f.odd_skip {
        return unclear("it skipped a stage for a reason this bko-rescue doesn't know", "a stage skipped for an unknown reason");
    }
    if let Some((name, why)) = f.unfinished() {
        let stage = format!("stage {name} {why}");
        return unclear(&stage, &stage);
    }
    let dry = match f.would {
        0 => String::new(),
        n => format!("  It was a dry run: {n} commands would have run, and none did."),
    };
    let text = format!(
        "The fake restore went through every stage, {} events in all, and ended with exit status 0.{dry}  \
         The key file and the password file it was given are removed.",
        f.events
    );
    ("Done", text, "done".to_string())
}

/// A failure's words of help, by its code (holt-json.md, "Failures"); a
/// code this bko-rescue doesn't know gets the general ones.
fn failure_help(x: &Failure) -> String {
    // autoreviewed: original kept
    let program = x.program.as_ref().map(|p| format!(" ({})", p.as_str())).unwrap_or_default();
    match x.code.as_str() {
        "cmd_failed" => format!("A command{program} failed."),
        "wrong_passphrase" => "The passphrase didn't open the disk: it would be asked again.".to_string(),
        "archiver_failed" => "The copy failed: trying again copies again.".to_string(),
        "efi_vars" => format!("This computer's firmware took no boot entry{program}: the system can be installed without one."),
        "lock_held" => "Another bko-holt load is running here.".to_string(),
        _ => "Something in this stage went wrong: the log has the whole story.".to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Running,
    Done,
    /// A dry run's: its commands would run (`stage_done` with `checked:
    /// false`, after `cmd` events with `would: true`).
    Would,
    Skipped,
    /// Skipped for a reason this bko-rescue doesn't know (a `skip` state
    /// other than done and nothing).
    SkippedWhy,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Stage {
    pub name: Clean,
    pub state: State,
    /// When it started and how long it took, in ms.
    pub from_ms: u64,
    pub took_ms: Option<u64>,
    /// Its commands that would run, those that ran, and those that ended
    /// with status 0.
    pub would: usize,
    pub ran: usize,
    pub ran_well: usize,
    /// Its commands, as `start.stage_commands` counts them.
    pub commands: Option<u64>,
    /// A dry run's restore stage: what its archiver, run read-only, says
    /// a restore would copy (`stage_done.would_restore`, holt-json.md's
    /// open question 5).  None from a bko-holt before it.
    pub would_restore: Option<WouldRestore>,
}

impl Stage {
    fn new(name: &str) -> Stage {
        // autoreviewed: original kept
        Stage {
            name: Clean::line(name, 32),
            state: State::Waiting,
            from_ms: 0,
            took_ms: None,
            would: 0,
            ran: 0,
            ran_well: 0,
            commands: None,
            would_restore: None,
        }
    }
}

/// `stage_done.would_restore` (holt-json.md, the events' table): the
/// files and bytes a restore would copy, by the archiver's own dry run;
/// `not_run`, the stage's archiver commands left as `would`, whose files
/// aren't counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WouldRestore {
    pub files: Option<u64>,
    pub bytes: Option<u64>,
    pub not_run: u64,
}

impl WouldRestore {
    /// A `stage_done` event's, if it has the object.
    fn of(done: &Value) -> Option<WouldRestore> {
        let w = done.get("would_restore").filter(|w| matches!(w, Value::Obj(_)))?;
        Some(WouldRestore { files: w.get_u64("files"), bytes: w.get_u64("bytes"), not_run: w.get_u64("not_run").unwrap_or(0) })
    }

    /// "184,233 files, 41.7 GB"; None when the archiver gave neither
    /// figure.
    pub fn figures(&self) -> Option<String> {
        let files = self.files.map(|n| format!("{} file{}", thousands(n), if n == 1 { "" } else { "s" }));
        match (files, self.bytes.map(crate::app::plan::gb)) {
            (Some(files), Some(bytes)) => Some(format!("{files}, {bytes}")),
            (files, bytes) => files.or(bytes),
        }
    }

    /// "would restore 184,233 files, 41.7 GB", a stage's row.
    pub fn words(&self) -> Option<String> {
        self.figures().map(|f| format!("would restore {f}"))
    }
}

/// A `failed` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub stage: Clean,
    pub text: Clean,
    pub code: Clean,
    pub program: Option<Clean>,
    pub tail: Vec<Clean>,
    /// The command that failed, a word each (null when no step failed).
    pub argv: Vec<Clean>,
    /// Its exit status, or the signal that ended it.
    pub status: Option<i64>,
    pub signal: Option<i64>,
}

/// A `bko-holt-error` document as the stream's first line: bko-holt
/// refused before it began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: Clean,
    pub text: Clean,
    pub exit: Option<i64>,
}

/// A `warning` event: its text, and whether a command gave it (else the
/// archiver).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub cmd: bool,
    pub text: Clean,
}

/// Why a run isn't the dry run the demo asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotDry {
    /// `start.commit` isn't false.
    Commits,
    /// `start.dry_run` isn't true.
    NotDryRun,
    /// A `cmd` without `would: true`: it ran.
    Ran,
}

impl NotDry {
    fn short(self) -> &'static str {
        match self {
            NotDry::Commits => "it would commit",
            NotDry::NotDryRun => "not a dry run",
            NotDry::Ran => "a command ran",
        }
    }
}

/// The most problems a `problems` event's list is read for, and the most
/// lines of a failure's tail.
const PROBLEMS_MAX: usize = 64;
const TAIL_MAX: usize = 20;
/// The most warnings a run's texts are kept of, the commands' and the
/// archiver's each: the archiver may give one a file.
const WARNED_MAX: usize = 64;
/// More snapshots than a btrfs of ours has.
const MISSING_MAX: usize = 4096;
/// The most `cmd` lines kept.
pub const CMDS_MAX: usize = 5000;

/// bko-holt's events as they come (holt-json.md, `bko-holt-events`), as a
/// gauge shows them: one JSON object a line, `start` (format
/// `bko-holt-events`, schema 1, `stages`, `commit`, `dry_run`) first, then
/// `problems`, `stage`, `skip`, `cmd`, `cmd_done`, `progress`, `warning`,
/// `stopping`, `stage_done`, `restart_needed`, `failed`, and `end` (`exit`,
/// `stopped`) last;
/// or, instead of all of them, one `bko-holt-error` document.  An event
/// or field it doesn't know is skipped; a value it acts on and doesn't
/// know fails closed (a skip's unknown reason, a failure's unknown code);
/// anything else wrong is an `error`, after which nothing more is read.
#[derive(Clone, Debug, Default)]
pub struct Follow {
    pub stages: Vec<Stage>,
    pub started: bool,
    pub commit: Option<bool>,
    pub dry_run: Option<bool>,
    /// bko-holt load's own pid, from `start` (for the app's Cancel).
    pub pid: Option<u64>,
    /// `start`'s version, plan hash, log and the layout's hostname.
    pub version: Option<String>,
    pub plan_sha256: Option<String>,
    pub log: Option<String>,
    pub hostname: Option<Clean>,
    /// Each `cmd` as a line (`partition 1/6: wipefs --all /dev/nvme0n1`),
    /// the last CMDS_MAX: a dry run's log is these.
    pub cmds: Vec<Clean>,
    /// The "Now:" line: what the running command does.
    pub now: Option<Clean>,
    /// The same without the command's place in its stage, as the
    /// Restore's mock draws it ("Now: copying your files back.").
    pub doing: Option<Clean>,
    /// The archiver's figures: bytes so far and the total, when known.
    pub bytes: Option<u64>,
    pub total: Option<u64>,
    /// The archiver run the figures are of, part of parts.
    pub part: Option<(u64, u64)>,
    /// The `warning` events, and those whose texts are kept (WARNED_MAX).
    pub warnings: usize,
    pub warned: Vec<Warning>,
    /// Commands that would run (a dry run's), and those that ran.
    pub would: usize,
    pub ran: usize,
    /// A `stopping` event came.
    pub stopping: bool,
    /// A `keys_done` event came (holt-json.md's open question 25): the boot
    /// stage's key steps ran and bko-holt wiped its own keys; bko-rescue
    /// wipes its secrets (restore.rs).
    pub keys_done: bool,
    /// A `restart_needed` event came (Haiku, RT14): the stage the run goes
    /// on from once the machine has restarted.
    pub restart_next: Option<Clean>,
    pub failed: Option<Failure>,
    /// A `failed` event with the code `snapshots_failed`: the system is
    /// restored, but these btrfs snapshots of it aren't, or not completely.
    pub missing: Option<Vec<Warning>>,
    /// Of one of them something was left under another name (`kept_as`).
    pub kept: bool,
    /// One of them is no snapshot, but of what no mount of its btrfs showed (`rest`).
    pub rest: bool,
    /// A `problems` event's codes and texts: nothing ran.
    pub problems: Option<Vec<(Clean, Clean)>>,
    pub refusal: Option<Refusal>,
    /// A stage skipped for a reason this bko-rescue doesn't know.
    pub odd_skip: bool,
    pub ended: Option<i64>,
    /// `end.stopped`.
    pub stopped: Option<bool>,
    pub error: Option<Clean>,
    /// Events read, and those skipped as unknown.
    pub events: usize,
    pub unknown: usize,
    /// The last `cmd` was one that would run (it has no `cmd_done`).
    would_pending: bool,
    /// `start` named the run's stages (else the list is holt-json.md's,
    /// and which the run asked for isn't known).
    stages_named: bool,
    partial: Vec<u8>,
}

/// The stages' names in plain words (rescue-screens.md, "9. Restore").
pub fn stage_label(name: &str) -> Option<&'static str> {
    // autoreviewed: original kept
    Some(match name {
        "open" => "Open the disks",
        "partition" => "Make partitions",
        "assemble" => "Set up encryption",
        "format" => "Make filesystems",
        "mount" => "Ready the filesystems",
        "restore" => "Copy your files back",
        "boot" => "Make it bootable",
        "snapshots" => "Restore other subvolumes",
        "close" => "Finish",
        _ => return None,
    })
}

/// What a program does, in plain words, for the "Now:" line.
fn doing(prog: &str) -> String {
    // autorewritten
    let base = prog.rsplit('/').next().unwrap_or(prog);
    let what = match base {
        "sfdisk" | "sgdisk" | "parted" | "gpart" | "fdisk" | "disklabel" | "wipefs" => "making partitions",
        "cryptsetup" | "geli" => "setting up encryption",
        "mdadm" | "lvcreate" | "vgcreate" | "pvcreate" | "zpool" => "setting up RAID and volumes",
        "zfs" => "making datasets",
        "newfs" | "mkswap" => "making a filesystem",
        _ if base.starts_with("mkfs") || base.starts_with("mke2fs") => "making a filesystem",
        "mount" | "umount" => "readying the filesystems",
        "rustic-bko" | "restic-bko" => "copying your files back",
        "grub-install" | "grub-mkconfig" | "update-grub" | "efibootmgr" | "bootctl" => "making it bootable",
        _ => return format!("running {}", Clean::line(base, 64).as_str()),
    };
    what.to_string()
}

/// Bytes in GB or TB, decimal, three significant figures.
pub fn size(n: u64) -> String {
    let gb = n as f64 / 1e9;
    let (v, unit) = if gb >= 1000.0 { (gb / 1000.0, "TB") } else { (gb, "GB") };
    let decimals = match v {
        100.0.. => 0,
        10.0.. => 1,
        _ => 2,
    };
    format!("{v:.decimals$} {unit}")
}

/// 184233 as 184,233.
pub fn thousands(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", thousands(n / 1000), n % 1000)
    }
}

/// A time in seconds, or in minutes from two on.
fn secs(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 120 {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    }
}

/// V's KEY as one line, cut to `cap`; `or` when it has no such text.
fn line_of(v: &Value, key: &str, or: &str, cap: usize) -> Clean {
    Clean::line(v.get_str(key).unwrap_or(or), cap)
}

/// V's `text`, which may have more than one line.
fn text_of(v: &Value) -> Clean {
    Clean::text(v.get_str("text").unwrap_or("(no text)"), cap::PROBLEM)
}

/// V's KEY as a whole number, which may be negative.
fn int_of(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

/// The error for a first line whose format or schema isn't one we know.
fn unknown_format(format: &str, schema: Option<u64>) -> String {
    let schema = schema.map_or("(none)".to_string(), |n| n.to_string());
    format!("format {} schema {schema}, not one this bko-rescue knows", Clean::line(format, 32).as_str())
}

/// The "s" of a word that counts N things.
fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// A stage's name for the page: in plain words, or its own when it isn't
/// one we know.
fn label(st: &Stage) -> &str {
    stage_label(st.name.as_str()).unwrap_or(st.name.as_str())
}

/// A stage's row above the gauge, at `ms` since the start.
fn stage_row(st: &Stage, ms: u64) -> String {
    // autorewritten
    let would_run = || format!("would run {} command{}", st.would, plural(st.would));
    let (mark, after) = match st.state {
        State::Waiting => ("[ ]", String::new()),
        State::Running => ("[>]", format!("running for {}", secs(ms.saturating_sub(st.from_ms)))),
        State::Done => ("[x]", st.took_ms.map(secs).unwrap_or_default()),
        State::Would => ("[~]", st.would_restore.as_ref().and_then(WouldRestore::words).unwrap_or_else(would_run)),
        State::Skipped => ("[-]", "nothing to do".to_string()),
        State::SkippedWhy => ("[-]", "skipped, why unknown".to_string()),
        State::Failed => ("[!]", "FAILED".to_string()),
    };
    format!("  {mark} {:<26}{after}", label(st)).trim_end().to_string()
}

impl Follow {
    pub fn new() -> Follow {
        // Until start names them, the stages holt-json.md lists.
        let stages = ["partition", "assemble", "format", "mount", "restore", "boot", "close"];
        Follow { stages: stages.map(Stage::new).to_vec(), ..Follow::default() }
    }

    /// Only the first thing wrong is kept.
    fn fail(&mut self, why: String) {
        if self.error.is_none() {
            self.error = Some(Clean::line(&why, cap::LINE));
        }
    }

    /// A stage `start` named that the events don't show through (Principle
    /// 6: a stage not known to be done isn't done): its name and why.  A
    /// dry run's stage is through when all its commands would run.  None
    /// when start named no stages.
    pub fn unfinished(&self) -> Option<(String, String)> {
        // autorewritten
        if !self.stages_named {
            return None;
        }
        self.stages.iter().find_map(|s| {
            let why = match s.state {
                // An unknown skip has its own words (odd_skip).
                State::Done | State::Skipped | State::SkippedWhy => return None,
                State::Would => match s.commands {
                    Some(n) if n != s.would as u64 => format!("showed {} of its {n} commands", s.would),
                    _ => return None,
                },
                State::Waiting => "never began".to_string(),
                State::Running => "never finished".to_string(),
                State::Failed => "failed".to_string(),
            };
            Some((s.name.as_str().to_string(), why))
        })
    }

    /// The stages `start` named, the run's own; None when it named none.
    pub fn named(&self) -> Option<Vec<&str>> {
        self.stages_named.then(|| self.stages.iter().map(|s| s.name.as_str()).collect())
    }

    /// Why this run isn't the dry run the demo asked for, once `start` is
    /// read (holt-json.md, "The flow" 6: stop at once unless `dry_run` is
    /// true and `commit` false), or a command really ran.
    pub fn not_dry(&self) -> Option<NotDry> {
        // autoreviewed: original kept
        if !self.started {
            None
        } else if self.commit != Some(false) {
            Some(NotDry::Commits)
        } else if self.dry_run != Some(true) {
            Some(NotDry::NotDryRun)
        } else if self.ran > 0 {
            Some(NotDry::Ran)
        } else {
            None
        }
    }

    /// More bytes of the events file, at `ms` since the start.  Lines
    /// are taken whole; a line longer than EVENT_LINE_MAX is an error.
    pub fn feed(&mut self, bytes: &[u8], ms: u64) {
        // autoreviewed: original kept
        for &b in bytes {
            if self.error.is_some() {
                return;
            }
            if b == b'\n' {
                let line = std::mem::take(&mut self.partial);
                self.line(&line, ms);
            } else if self.partial.len() >= EVENT_LINE_MAX {
                self.partial.clear();
                self.fail(format!("an event line over {} KiB", EVENT_LINE_MAX / 1024));
            } else {
                self.partial.push(b);
            }
        }
    }

    /// The stage V names.  One that isn't in the list yet is added to it,
    /// up to STAGES_MAX.
    fn stage_mut(&mut self, v: &Value) -> Option<&mut Stage> {
        // autoreviewed: original kept
        let name = v.get_str("stage")?;
        if let Some(i) = self.stages.iter().position(|s| s.name.as_str() == name) {
            return Some(&mut self.stages[i]);
        }
        if self.stages.len() >= STAGES_MAX {
            return None;
        }
        self.stages.push(Stage::new(name));
        self.stages.last_mut()
    }

    /// The command of the event V really runs, or ran.
    fn one_ran(&mut self, v: &Value) {
        self.ran += 1;
        if let Some(s) = self.stage_mut(v) {
            s.ran += 1;
        }
    }

    /// The first line, a `bko-holt-error` document: the whole stream.
    fn refused(&mut self, v: &Value) {
        let schema = v.get_u64("schema");
        if schema != Some(1) {
            return self.fail(unknown_format("bko-holt-error", schema));
        }
        self.events += 1;
        self.refusal = Some(Refusal { code: line_of(v, "code", "(no code)", 64), text: text_of(v), exit: int_of(v, "exit") });
    }

    /// One whole line, without its newline: first whether an event may
    /// stand there, then what the event does.
    fn line(&mut self, raw: &[u8], ms: u64) {
        // autorewritten
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        if raw.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let Ok(s) = std::str::from_utf8(raw) else {
            return self.fail("an event line that isn't UTF-8".to_string());
        };
        let v = match json::parse(s) {
            Ok(v) => v,
            Err(e) => return self.fail(format!("an event line that isn't JSON ({})", e.message)),
        };
        if self.refusal.is_some() {
            return self.fail("a line after bko-holt's error document, which is the whole stream".to_string());
        }
        let Some(ev) = v.get_str("event").map(str::to_string) else {
            if self.events == 0 && v.get_str("format") == Some("bko-holt-error") {
                return self.refused(&v);
            }
            return self.fail("an event with no \"event\"".to_string());
        };
        if self.ended.is_some() {
            return self.fail("an event after end".to_string());
        }
        self.events += 1;
        if !self.started && ev != "start" {
            return self.fail(format!("{} before start", Clean::line(&ev, 32).as_str()));
        }
        match ev.as_str() {
            "start" => self.on_start(&v),
            "problems" => self.on_problems(&v),
            "stage" => self.on_stage(&v, ms),
            "skip" => self.on_skip(&v),
            "cmd" => {
                let would = v.get_bool("would") == Some(true);
                self.would_pending = would;
                if would {
                    self.would += 1;
                    if let Some(s) = self.stage_mut(&v) {
                        s.would += 1;
                    }
                } else {
                    self.one_ran(&v);
                }
                let first = v.get_arr("argv").and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("?");
                let field = |k: &str| Clean::line(v.get_str(k).unwrap_or("?"), 128).as_str().to_string();
                // The dry run's archiver, run read-only (holt-json.md's
                // open question 5): it reads the backup, nothing more.
                let runs_dry = would && v.get_bool("runs_dry") == Some(true);
                // A kind it doesn't know is shown as its text.
                let what = match v.get_str("kind") {
                    _ if runs_dry => "reading the backup for what would be copied back".to_string(),
                    None | Some("run") => doing(first),
                    Some("write") => format!("writing {}", field("path")),
                    Some("check") => format!("checking {}", field("dev")),
                    Some("note") => field("why"),
                    Some(k) => format!("a {} step: {}", Clean::line(k, 32).as_str(), Clean::line(first, 64).as_str()),
                };
                if let Some(a) = v.get_arr("argv") {
                    let words: Vec<&str> = a.iter().take(64).map(|x| x.as_str().unwrap_or("?")).collect();
                    let at = match (v.get_u64("n"), v.get_u64("of")) {
                        (Some(n), Some(of)) => format!(" {n}/{of}"),
                        _ => String::new(),
                    };
                    let st = v.get_str("stage").unwrap_or("?");
                    if self.cmds.len() >= CMDS_MAX {
                        self.cmds.remove(0);
                    }
                    // A file written, a check and a note have no argv: what
                    // is done instead, never a line with nothing on it.
                    let said = if words.is_empty() { what.clone() } else { words.join(" ") };
                    self.cmds.push(Clean::line(&format!("{st}{at}: {said}"), cap::LOG_LINE));
                }
                let mut t = if would && !runs_dry { format!("would run: {what}") } else { what };
                self.doing = Some(Clean::line(&t, cap::LINE));
                if let (Some(n), Some(of)) = (v.get_u64("n"), v.get_u64("of")) {
                    t.push_str(&format!(" (command {n} of {of} in this stage)"));
                }
                self.now = Some(Clean::line(&t, cap::LINE));
                // Each archiver run's bar starts again.
                if let Some(a) = v.get("archiver").filter(|a| a.get_u64("part").is_some()) {
                    self.part = a.get_u64("part").zip(a.get_u64("parts"));
                    self.bytes = None;
                    self.total = None;
                }
            }
            "cmd_done" => self.on_cmd_done(&v),
            "progress" => self.on_progress(&v),
            "warning" => self.on_warning(&v),
            "keys_done" => self.keys_done = true,
            "restart_needed" => self.restart_next = Some(line_of(&v, "next", "?", 32)),
            "stopping" => {
                self.stopping = true;
                self.now = Some(Clean::ours("stopping after the command now running"));
                self.doing = self.now.clone();
            }
            "stage_done" => self.on_stage_done(&v, ms),
            "failed" if v.get_str("code") == Some("snapshots_failed") => self.on_snapshots_failed(&v),
            "failed" => self.on_failed(&v),
            "end" => match int_of(&v, "exit") {
                Some(e) => {
                    self.ended = Some(e);
                    self.stopped = v.get_bool("stopped");
                }
                None => self.fail("an end with no exit".to_string()),
            },
            _ => self.unknown += 1,
        }
    }

    fn on_start(&mut self, v: &Value) {
        // autorewritten
        if self.started {
            return self.fail("a second start".to_string());
        }
        let (format, schema) = (v.get_str("format"), v.get_u64("schema"));
        if format != Some("bko-holt-events") || schema != Some(1) {
            return self.fail(unknown_format(format.unwrap_or("(none)"), schema));
        }
        self.started = true;
        self.commit = v.get_bool("commit");
        self.dry_run = v.get_bool("dry_run");
        self.pid = v.get_u64("pid");
        // Kept as they came, for the program and not for the screen.  One
        // too long is left out: cut, it would be another value.
        let short = |key: &str| v.get_str(key).filter(|s| s.len() <= 4096).map(str::to_string);
        self.version = short("version");
        self.plan_sha256 = short("plan_sha256");
        self.log = short("log");
        self.hostname = v.at(&["layout", "hostname"]).and_then(Value::as_str).map(|h| Clean::line(h, cap::HOSTNAME));
        if let Some(names) = v.get_arr("stages") {
            self.name_stages(names, v.get("stage_commands"));
        }
    }

    /// The stages `start` names take the place of the usual ones, each
    /// with its number of commands from `counts`.
    fn name_stages(&mut self, names: &[Value], counts: Option<&Value>) {
        // autorewritten
        if names.len() > STAGES_MAX || names.iter().any(|x| x.as_str().is_none()) {
            return self.fail("start's stages aren't a short list of names".to_string());
        }
        // A panic before the stages were known names none.
        if !names.is_empty() {
            self.stages = names.iter().filter_map(Value::as_str).map(Stage::new).collect();
            self.stages_named = true;
        }
        for s in &mut self.stages {
            s.commands = counts.and_then(|c| c.get_u64(s.name.as_str()));
        }
    }

    /// Each problem is an object with a code, or only its text.
    fn on_problems(&mut self, v: &Value) {
        let one = |p: &Value| match p.as_str() {
            Some(text) => (Clean::ours("other"), Clean::text(text, cap::PROBLEM)),
            None => (line_of(p, "code", "other", 64), text_of(p)),
        };
        self.problems = Some(v.arr_at(&["problems"]).iter().take(PROBLEMS_MAX).map(one).collect());
    }

    /// A stage begins: the one before it is through, and its command and
    /// figures leave the page.
    fn on_stage(&mut self, v: &Value, ms: u64) {
        // autorewritten
        for s in self.stages.iter_mut().filter(|s| s.state == State::Running) {
            s.state = State::Done;
        }
        if let Some(s) = self.stage_mut(v) {
            s.state = State::Running;
            s.from_ms = ms;
        }
        (self.now, self.doing) = (None, None);
        (self.bytes, self.total, self.part) = (None, None, None);
    }

    /// A reason it doesn't know fails closed: the run isn't then plainly
    /// done.
    fn on_skip(&mut self, v: &Value) {
        let known = matches!(v.get_str("state"), Some("done" | "nothing"));
        self.odd_skip |= !known;
        if let Some(s) = self.stage_mut(v) {
            s.state = if known { State::Skipped } else { State::SkippedWhy };
        }
    }

    /// A dry run's commands have no `cmd_done`: one after them means the
    /// command ran.
    fn on_cmd_done(&mut self, v: &Value) {
        if std::mem::take(&mut self.would_pending) {
            self.one_ran(v);
        }
        if int_of(v, "status") == Some(0) {
            if let Some(s) = self.stage_mut(v) {
                s.ran_well += 1;
            }
        }
    }

    /// A figure that is missing or null (a total not known yet) leaves the
    /// last one as it is.
    fn on_progress(&mut self, v: &Value) {
        self.bytes = v.get_u64("bytes").or(self.bytes);
        self.total = v.get_u64("total_bytes").or(self.total);
        self.part = v.get_u64("part").zip(v.get_u64("parts")).or(self.part);
    }

    fn on_warning(&mut self, v: &Value) {
        // autorewritten
        self.warnings += 1;
        let text = line_of(v, "text", "?", cap::PROBLEM);
        // One that says why nothing goes on is shown at once, not only at
        // the end, which may never come.
        if v.get_bool("now") == Some(true) {
            self.now = Some(text.clone());
        }
        let cmd = v.get_str("source") != Some("archiver");
        if self.warned.iter().filter(|w| w.cmd == cmd).count() < WARNED_MAX {
            self.warned.push(Warning { cmd, text });
        }
    }

    fn on_stage_done(&mut self, v: &Value, ms: u64) {
        if let Some(s) = self.stage_mut(v) {
            s.state = if v.get_bool("checked") == Some(false) { State::Would } else { State::Done };
            s.took_ms = Some(ms.saturating_sub(s.from_ms));
            s.would_restore = WouldRestore::of(v);
        }
        (self.now, self.doing) = (None, None);
    }

    /// Only snapshots failed: every stage is through all the same, so this
    /// isn't `on_failed`.
    fn on_snapshots_failed(&mut self, v: &Value) {
        // One the backup hasn't got isn't missing: a warning said so.
        let in_backup = |x: &&Value| x.get_str("state") != Some("not-in-backup");
        let missing: Vec<&Value> = v.arr_at(&["missing"]).iter().filter(in_backup).take(MISSING_MAX).collect();
        self.kept = missing.iter().any(|x| x.get_str("kept_as").is_some());
        self.rest = missing.iter().any(|x| x.get_bool("rest") == Some(true));
        let warning = |x: &&Value| Warning { cmd: true, text: line_of(x, "text", "?", cap::PROBLEM) };
        self.missing = Some(missing.iter().map(warning).collect());
    }

    fn on_failed(&mut self, v: &Value) {
        // autorewritten
        let stage = match self.stage_mut(v) {
            Some(s) => {
                s.state = State::Failed;
                // It names a command: that one ran, whether or not its own
                // event came.
                if int_of(v, "n").is_some() {
                    s.ran = s.ran.max(1);
                }
                s.name.clone()
            }
            None => line_of(v, "stage", "?", 32),
        };
        let log_line = |s: &str| Clean::line(s, cap::LOG_LINE);
        self.failed = Some(Failure {
            stage,
            text: text_of(v),
            code: line_of(v, "code", "(no code)", 64),
            program: v.get_str("program").map(|p| Clean::line(p, 64)),
            tail: v.arr_at(&["tail"]).iter().filter_map(Value::as_str).take(TAIL_MAX).map(log_line).collect(),
            argv: v.arr_at(&["argv"]).iter().take(64).map(|word| log_line(word.as_str().unwrap_or("?"))).collect(),
            status: int_of(v, "status"),
            signal: int_of(v, "signal"),
        });
    }

    /// The text above the gauge: a row a stage, then what runs now.
    pub fn text(&self, ms: u64) -> Clean {
        let rows: String = self.stages.iter().map(|st| stage_row(st, ms) + "\n").collect();
        // Every piece from outside is a Clean line already.
        Clean::text(&format!("{rows}\nNow: {}.", self.now_words()), cap::PROBLEM)
    }

    /// What runs now: the command, else the stage it is in.
    fn now_words(&self) -> &str {
        match &self.now {
            Some(now) => now.as_str(),
            None if !self.started => "starting bko-holt",
            None => self.stages.iter().find(|st| st.state == State::Running).map_or("between stages", label),
        }
    }

    /// The bar, from `progress` events; None before any, or while the
    /// total isn't known.
    pub fn pct(&self) -> Option<u8> {
        let (bytes, total) = (self.bytes?, self.total?);
        if total == 0 {
            return Some(100);
        }
        // In u128: a hundred times the bytes may not fit in a u64.
        Some((u128::from(bytes.min(total)) * 100 / u128::from(total)) as u8)
    }

    /// The line under the bar: the figures, from `progress` events (no
    /// file count: J17), which archiver run, and the warnings so far.
    pub fn figures(&self) -> Clean {
        // autorewritten
        let mut parts: Vec<String> = Vec::new();
        match (self.bytes, self.total) {
            (Some(b), Some(t)) => parts.push(format!("{} of {}", size(b.min(t)), size(t))),
            (Some(b), None) => parts.push(format!("{} so far", size(b))),
            _ => {}
        }
        if let Some((p, ps)) = self.part.filter(|&(_, ps)| ps > 1) {
            parts.push(format!("part {p} of {ps}"));
        }
        if self.warnings > 0 {
            parts.push(format!("{} warning{}", thousands(self.warnings as u64), plural(self.warnings)));
        }
        Clean::line(&parts.join("   "), cap::LINE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{fuzz_cases, Rng};
    use crate::ui::{Reply, Scripted, Words};
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::process::ExitStatusExt as _;

    // ---- What the tests share ----

    /// A dry run's events (holt-json.md, `bko-holt-events`), cut short in
    /// the restore stage.
    const GOOD: &str = r#"{"event":"start","format":"bko-holt-events","schema":1,"version":"0.2.6","generated":"2026-11-24T11:21:00Z","pid":4711,"commit":false,"dry_run":true,"stages":["partition","assemble","format","mount","restore","boot","close"],"stage_commands":{"partition":2},"plan_sha256":null,"log":null,"layout":null}
{"event":"stage","stage":"partition","commands":2}
{"event":"cmd","stage":"partition","n":1,"of":2,"kind":"run","argv":["wipefs","--all","/dev/sdb"],"why":"x","would":true}
{"event":"cmd","stage":"partition","n":2,"of":2,"kind":"run","argv":["sfdisk","/dev/sdb"],"why":"x","would":true}
{"event":"stage_done","stage":"partition","secs":0.01,"checked":false}
{"event":"skip","stage":"assemble","state":"nothing","why":""}
{"event":"stage","stage":"format","commands":9}
{"event":"cmd","stage":"format","n":3,"of":9,"kind":"run","argv":["/sbin/mke2fs","-t","ext4"],"why":"x","would":true}
{"event":"stage_done","stage":"format","secs":0.01,"checked":false}
{"event":"stage","stage":"restore","commands":1}
{"event":"cmd","stage":"restore","n":1,"of":1,"kind":"run","argv":["rustic-bko","restore"],"would":true,"archiver":{"part":2,"parts":21}}
{"event":"progress","stage":"restore","n":1,"part":2,"parts":21,"bytes":38200000000,"total_bytes":61200000000,"secs":82,"errors":0,"files":184233}
{"event":"warning","stage":"restore","n":1,"source":"archiver","text":"restore /x: no xattrs","item":"/x"}
{"event":"wobble","stage":"restore"}
"#;

    /// A dry run's first event, with two stages.
    const START: &str =
        r#"{"event":"start","format":"bko-holt-events","schema":1,"commit":false,"dry_run":true,"stages":["partition","boot"]}"#;
    const END: &str = r#"{"event":"end","exit":0,"stopped":false}"#;
    /// Both stages of START seen through.
    const THROUGH: &str = r#"{"event":"stage","stage":"partition"}
{"event":"cmd","stage":"partition","argv":["sfdisk"],"would":true}
{"event":"stage_done","stage":"partition","checked":false}
{"event":"skip","stage":"boot","state":"done"}"#;

    fn fed(s: &str) -> Follow {
        let mut f = Follow::new();
        f.feed(s.as_bytes(), 5000);
        f
    }

    /// A run with only its start event, which has the fields `more` too.
    fn only_start(more: &str) -> Follow {
        fed(&format!("{{\"event\":\"start\",\"format\":\"bko-holt-events\",\"schema\":1{more}}}\n"))
    }

    /// START, then the events of `body`, with no error in them.
    fn started(body: &str) -> Follow {
        let f = fed(&format!("{START}\n{body}\n"));
        assert_eq!(f.error, None, "{body}");
        f
    }

    fn feed(f: &mut Follow, ms: u64, body: &str) {
        f.feed(format!("{body}\n").as_bytes(), ms);
    }

    fn word(c: &Option<Clean>) -> Option<&str> {
        c.as_ref().map(Clean::as_str)
    }

    fn strs(v: &[Clean]) -> Vec<&str> {
        v.iter().map(Clean::as_str).collect()
    }

    fn exit(code: i32) -> Option<ExitStatus> {
        Some(ExitStatus::from_raw(code << 8))
    }

    fn killed() -> Option<ExitStatus> {
        Some(ExitStatus::from_raw(9))
    }

    /// When the Watched Ui lets its fake end.
    #[derive(Clone, Copy, PartialEq)]
    enum Ends {
        /// While Stop is asked: the answer waits until the fake has exited.
        AtQuestion,
        /// When the gauge is shown again, which is followed to its end.
        AtGauge,
        /// After the gauge, which says OK without a look at it.
        AfterGauge,
        /// By itself, or not at all.
        Never,
    }

    /// Scripted, and it keeps each dialog's titles, texts and buttons.  It
    /// also holds the gate of a fake that waits for one (`wait_for_gate`),
    /// so the fake ends at a known point of the page and not after some
    /// sleep.
    struct Watched {
        ui: Scripted,
        shown: Vec<String>,
        ticks: Vec<Tick>,
        /// The gated fake's directory.
        dir: Option<PathBuf>,
        ends: Ends,
    }

    impl Watched {
        fn new(replies: impl IntoIterator<Item = Reply>) -> Watched {
            Watched { ui: Scripted::new(replies), shown: Vec::new(), ticks: Vec::new(), dir: None, ends: Ends::Never }
        }

        /// The Ui for a fake in `dir`, whose files from the last run go.
        fn gated(dir: &Path, ends: Ends, replies: impl IntoIterator<Item = Reply>) -> Watched {
            for f in ["gate", "pid", "key-was"] {
                let _ = fs::remove_file(dir.join(f));
            }
            Watched { dir: Some(dir.to_path_buf()), ends, ..Watched::new(replies) }
        }

        fn keep(&mut self, c: &Chrome, parts: &[&str], buttons: &[Button]) {
            // autorewritten
            let first = if c.first { " (first)" } else { "" };
            let mut s = format!("{}: {}{first}\n", c.screen.as_str(), c.title.as_str());
            for p in parts.iter().filter(|p| !p.is_empty()) {
                s.push_str(p);
                s.push('\n');
            }
            for b in buttons {
                s.push_str(&format!("[{} {:?} {:?}]", b.label.as_str(), b.key.unwrap_or('-'), b.act));
            }
            self.shown.push(s);
        }

        fn kinds(&self) -> Vec<&str> {
            self.ui.asked.iter().map(|a| a.0).collect()
        }
    }

    impl Ui for Watched {
        fn menu(&mut self, d: &Menu) -> Answer<usize> {
            let items: Vec<String> = d.items.iter().map(|(t, x)| format!("{}: {}", t.as_str(), x.as_str())).collect();
            self.keep(&d.chrome, &[d.text.as_str(), &items.join("\n"), d.after.as_str()], &d.buttons);
            self.ui.menu(d)
        }
        fn radio(&mut self, d: &Radio) -> Answer<usize> {
            assert_eq!(d.chosen, None);
            let items = strs(&d.items).join("\n");
            self.keep(&d.chrome, &[d.text.as_str(), &items, d.none.as_str(), d.after.as_str()], &d.buttons);
            self.ui.radio(d)
        }
        fn input(&mut self, d: &Input) -> Answer<String> {
            self.keep(&d.chrome, &[d.text.as_str(), &d.value, d.after.as_str()], &d.buttons);
            self.ui.input(d)
        }
        fn password(&mut self, d: &Password) -> Answer<Secret> {
            self.keep(&d.chrome, &[d.text.as_str(), d.after.as_str()], &d.buttons);
            self.ui.password(d)
        }
        fn yes_no(&mut self, d: &Question) -> Answer<bool> {
            let how = format!("{}/{} no_first={} esc_no={}", d.yes.as_str(), d.no.as_str(), d.no_first, d.esc_no);
            self.keep(&d.chrome, &[d.text.as_str(), &how], &d.buttons);
            if let (Some(dir), Ends::AtQuestion) = (&self.dir, self.ends) {
                fs::write(dir.join("gate"), "").unwrap();
                let pid = fs::read_to_string(dir.join("pid")).unwrap();
                wait_until("the fake to exit", || is_zombie(pid.trim()));
            }
            self.ui.yes_no(d)
        }
        fn message(&mut self, d: &Message) -> Answer<()> {
            self.keep(&d.chrome, &[d.text.as_str()], &d.buttons);
            self.ui.message(d)
        }
        fn view(&mut self, d: &TextView) -> Answer<()> {
            self.keep(&d.chrome, &[&strs(&d.lines).join("\n")], &d.buttons);
            self.ui.view(d)
        }
        fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
            // autorewritten
            self.keep(&d.chrome, &[d.text.as_str(), d.after.as_str()], &d.buttons);
            if let Some(dir) = &self.dir {
                if self.ui.replies.front() != Some(&Reply::Ok) {
                    // An answer that leaves the gauge: once the fake runs and
                    // its first stage shows.
                    let begun =
                        |t: Tick| matches!(t, Tick::At { text: Some(t), .. } if t.as_str().contains("[>] Make partitions"));
                    wait_until("the first stage", || begun(tick()));
                } else if self.ends == Ends::AtGauge {
                    fs::write(dir.join("gate"), "").unwrap();
                    wait_until("the gauge to see the end", || tick() == Tick::Done);
                } else if self.ends == Ends::AfterGauge {
                    fs::write(dir.join("gate"), "").unwrap();
                    return self.ui.progress(d, &mut || Tick::Done);
                }
            }
            let ticks = &mut self.ticks;
            self.ui.progress(d, &mut || {
                let t = tick();
                ticks.push(t.clone());
                t
            })
        }
        fn words(&mut self, d: &Words) -> Answer<Secret> {
            self.ui.words(d)
        }
    }

    /// A new directory of the test's own.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bko-rescue-demo-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir(&d).unwrap();
        d
    }

    /// A fake in sh: checks the key file and the password file it is
    /// given, then runs `body`.  Once they are checked it leaves its pid
    /// in `pid`, then the key file's path in `key-was` (whole, by a
    /// rename).
    ///
    /// A child sh writes the file, not this process: a test in another
    /// thread that forks to start its own fake while this one writes would
    /// carry the open file into its child until that execs, and starting
    /// this fake then fails with ETXTBSY ("Text file busy").  The child
    /// has exited before the fake is started, its copy with it.
    fn sh_fake(dir: &Path, body: &str) -> String {
        // autorewritten
        let p = dir.join("fake");
        let d = dir.display();
        let script = format!(
            "#!/bin/sh\nfor a; do case $prev in --password-file) p=$a;; esac; case $a in {KEY_NAME}=*) k=${{a#{KEY_NAME}=}};; --commit) exit 7;; esac; prev=$a; done\n\
             [ \"$BKO_HOLT_NO_COMMIT\" = 1 ] || exit 8\n\
             [ \"$(cat \"$k\")\" = pw ] || exit 9\n\
             [ -s \"$p\" ] || exit 10\n\
             echo $$ >\"{d}/pid\"\n\
             echo \"$k\" >\"{d}/key-was.new\" && mv \"{d}/key-was.new\" \"{d}/key-was\"\n{body}\n"
        );
        let st = Command::new("/bin/sh")
            .args(["-c", "printf '%s' \"$1\" >\"$2.new\" && chmod 755 \"$2.new\" && mv \"$2.new\" \"$2\"", "sh"])
            .arg(script)
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success(), "writing the fake: {st}");
        p.to_string_lossy().to_string()
    }

    /// Lines for a fake's body: write these events.
    fn say(events: &str) -> String {
        format!("cat <<'EOF'\n{events}\nEOF")
    }

    /// A line for a fake's body: wait until the test opens `dir`'s gate.
    fn wait_for_gate(dir: &Path) -> String {
        format!("while [ ! -e '{}' ]; do sleep 0.01; done", dir.join("gate").display())
    }

    /// Wait until `f` holds, a millisecond at a time.  A minute means the
    /// test is stuck: it is never what a test relies on.
    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed().as_secs() < 60, "waited a minute for {what}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Whether process `pid`, a child of ours, has exited and not been
    /// reaped yet (a zombie, as try_wait would then see it).
    fn is_zombie(pid: &str) -> bool {
        let ps = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
        ps.stdout.trim_ascii_start().starts_with(b"Z")
    }

    fn wait_for_exit(run: &Run) {
        let pid = run.child.as_ref().unwrap().id().to_string();
        wait_until("the fake to exit", || is_zombie(&pid));
    }

    /// Run `fake` as the restore page would, its directory in `base`.
    fn start(fake: &str, base: &Path) -> Run {
        Run::start(fake, &Secret::from_bytes(b"pw"), &Secret::from_bytes(b"repo pw"), base).unwrap()
    }

    // ---- The pages ----

    #[test]
    fn what_each_page_shows() {
        // autorewritten
        let mut plan = "Review: Every command, in order
# == partition (2 disks)
# GPT, 4 partitions, as lovelace's sda
sfdisk --wipe always --wipe-partitions always /dev/nvme0n1 <<'EOF'
/dev/nvme0n1p1 : start=2048, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=0F3A9B21-7C44-4E0D-9F11-2B6E8D0C5A17
"
        .to_string();
        for i in 0..30 {
            plan.push_str(&format!("line {i} of the plan ?[31m(an escape, cleaned)\n"));
        }
        plan.push_str("[Close '-' Ok][Back '-' Back]");
        let pages = [
            "Machine: Which machine is this? (first)
The stick knows these machines.  None of them was backed up from this computer.  Pick the one you are restoring.
lovelace   Debian 13      newest backup 22 Nov 2026 02:00 CET
babbage    Fedora 45      newest backup 21 Nov 2026 03:00 EST
hopper     FreeBSD 15.0   newest backup 18 Nov 2026 01:00 UTC
Pick a machine first: move to it with the arrows.
The one you pick is restored onto this computer, so check the name.
[OK '-' Ok][Shell 's' Shell]",
            "Machine: Where is the backup?
Type the address of your backup, as written on the sheet from when the backups were set up:
sftp://typed.before
For example:  sftp://nas.local/backotter/lovelace
[OK '-' Ok][Back '-' Back]",
            "Repository: The backup password
Type the backup password.  Each key shows as a *.
[OK '-' Ok][Back '-' Back]",
            "Menu: What now?
A menu: the arrows move, Enter picks.
Restore: put the backup back onto this computer's disks
Check: read the backup through without writing anything
Keyboard: change the keyboard layout
Report: save a bug report on the stick
Shell: a root shell; leaving it comes back here
[OK '-' Ok][Back '-' Back]",
            "Review: Restore now?
Nothing will be written: this is the demo.  Yes and No both go on.
Yes/No no_first=true esc_no=false
[Back '-' Back]",
            &plan,
            "Restore: Restoring lovelace
[>] Copy your files back
[Back '-' Back]",
            "Restore: Nothing to run
This page runs a fake bko-holt and follows it with the gauge.  Name one with --holt PATH (testvm/rescue/fake-bko-holt) to see it.  The demo never runs the real bko-holt.
[OK '-' Ok][Back '-' Back]",
            "Done: The end of the demo
Machine none, action none, restore unanswered, a password of 0 characters, and the address:
sftp://typed.before
The fake's restore: not reached.
[OK '-' Ok][Back '-' Back]",
        ];
        assert_eq!(pages.len(), PAGES);
        for (n, want) in pages.into_iter().enumerate() {
            // Whatever isn't Ok goes through, and is kept nowhere.
            for (reply, answer) in [
                (Reply::Back, Answer::Back),
                (Reply::Shell, Answer::Shell),
                (Reply::Button(7), Answer::Button(7)),
                (Reply::Plain, Answer::Plain),
                (Reply::Quit, Answer::Quit),
            ] {
                let mut ui = Watched::new([reply]);
                let mut seen = Seen { address: "sftp://typed.before".to_string(), ..Seen::default() };
                assert_eq!(page(&mut ui, n, &mut seen), answer, "page {n}");
                assert_eq!(ui.shown, [want], "page {n}");
                assert_eq!((seen.machine, seen.address.as_str(), seen.password_chars), (None, "sftp://typed.before", 0));
                assert_eq!((seen.password.is_none(), seen.action, seen.restore, seen.run), (true, None, None, None));
            }
        }
    }

    #[test]
    fn the_gauge_page_counts_to_the_end() {
        let mut ui = Watched::new([Reply::Ok]);
        assert_eq!(page(&mut ui, 6, &mut Seen::default()), Answer::Ok(()));
        assert_eq!((ui.ticks.len(), ui.ticks.last()), (21, Some(&Tick::Done)));
        for (i, line) in [(0, "3.1 of 61.2 GB"), (9, "30.6 of 61.2 GB"), (18, "58.1 of 61.2 GB"), (19, "61.2 of 61.2 GB")] {
            let text = (i == 19).then(|| o("[x] Copy your files back"));
            let want = Tick::At { text, pct: Some(5 * (i as u8 + 1)), line: o(line), next_ms: 150 };
            assert_eq!(ui.ticks[i], want);
        }
    }

    #[test]
    fn the_summary_says_what_was_given() {
        // autorewritten
        let long = "x".repeat(cap::LINE + 1);
        let cases = [
            (Some(true), "a\u{1b}b\nc", Some("done"), "yes", "a?b?c".to_string(), "done.".to_string()),
            (None, "", Some(long.as_str()), "unanswered", String::new(), format!("{}>", "x".repeat(cap::LINE - 22))),
            (Some(false), long.as_str(), None, "no", format!("{}>", "x".repeat(cap::LINE - 1)), "not reached.".to_string()),
        ];
        for (restore, address, run, yes, shown, ended) in cases {
            let mut seen = Seen { machine: Some(2), action: Some(0), restore, password_chars: 9, ..Seen::default() };
            (seen.address, seen.run) = (address.to_string(), run.map(str::to_string));
            let mut ui = Watched::new([Reply::Ok]);
            assert_eq!(page(&mut ui, PAGES - 1, &mut seen), Answer::Ok(()));
            let want = format!(
                "Done: The end of the demo\nMachine 3, action 1, restore {yes}, a password of 9 characters, and the address:\n\
                 {shown}\nThe fake's restore: {ended}\n[OK '-' Ok][Back '-' Back]"
            );
            assert_eq!(ui.shown, [want]);
        }
    }

    #[test]
    fn the_tour_goes_forward_and_back() {
        // autorewritten
        let secret = |s: &str| Reply::Secret(s.as_bytes().to_vec());
        let mut ui = Watched::new([
            // Back on the first page, and a button, stay where they are.
            Reply::Back,
            Reply::Button(3),
            Reply::Pick(1),
            Reply::Text("sftp://x".into()),
            secret("long one"),
            // From the menu to the password and the address, and on again.
            Reply::Back,
            Reply::Back,
            Reply::Text(" sftp://y ".into()),
            secret("h\u{e9}c"),
            Reply::Pick(4),
            Reply::No,
            Reply::Ok,
            Reply::Ok,
            Reply::Ok,
            Reply::Ok,
        ]);
        let mut seen = Seen::default();
        assert_eq!(tour(&mut ui, 0, &mut seen), (PAGES - 1, Answer::Ok(())));
        assert_eq!(
            (seen.machine, seen.address.as_str(), seen.action, seen.restore),
            (Some(1), " sftp://y ", Some(4), Some(false))
        );
        assert_eq!((seen.password_chars, seen.password.unwrap().expose()), (3, "h\u{e9}c".as_bytes()));
        assert_eq!(seen.run.as_deref(), Some("not run"));
        let kinds = "radio radio radio input password menu password input password menu yes_no view progress message message";
        assert_eq!(ui.kinds().join(" "), kinds);
        assert!(ui.shown[7].contains("\nsftp://x\n"), "the address typed before is in its field");
        // Any other answer stops it at its page.
        let mut seen = Seen::default();
        assert_eq!(tour(&mut Scripted::new([Reply::Yes, Reply::Plain]), 4, &mut seen), (5, Answer::Plain));
        assert_eq!(seen.restore, Some(true));
        assert_eq!(tour(&mut Scripted::new([Reply::Quit]), 3, &mut Seen::default()), (3, Answer::Quit));
    }

    // ---- The events ----

    #[test]
    fn events_become_the_stages_the_bar_and_its_line() {
        // autoreviewed: original kept
        let f = fed(GOOD);
        assert_eq!(f.error, None);
        assert_eq!((f.events, f.unknown, f.commit, f.dry_run, f.pid), (14, 1, Some(false), Some(true), Some(4711)));
        assert_eq!((f.would, f.ran, f.not_dry()), (4, 0, None));
        let t = f.text(9000);
        let t = t.as_str();
        assert!(t.contains("[~] Make partitions           would run 2 commands\n"), "{t}");
        assert!(t.contains("[-] Set up encryption         nothing to do\n"), "{t}");
        assert!(t.contains("[~] Make filesystems          would run 1 command\n"), "{t}");
        assert!(t.contains("[>] Copy your files back      running for 4 s\n"), "{t}");
        assert!(t.contains("[ ] Make it bootable"), "{t}");
        assert!(t.ends_with("Now: would run: copying your files back (command 1 of 1 in this stage)."), "{t}");
        assert!(t.contains("[ ] Ready the filesystems\n"), "{t}");
        assert_eq!(f.pct(), Some(62));
        // No file count (J17): the part and the warnings instead.
        assert_eq!(f.figures().as_str(), "38.2 GB of 61.2 GB   part 2 of 21   1 warning");
        // The next archiver run's bar starts again; its total not known yet.
        let mut f = fed(GOOD);
        f.feed(b"{\"event\":\"cmd\",\"stage\":\"restore\",\"n\":2,\"of\":3,\"kind\":\"run\",\"argv\":[\"sh\",\"-c\",\"x\"],\"would\":true,\"archiver\":{\"part\":3,\"parts\":21}}\n", 6000);
        assert_eq!((f.pct(), f.figures().as_str()), (None, "part 3 of 21   1 warning"));
        f.feed(b"{\"event\":\"progress\",\"stage\":\"restore\",\"n\":2,\"part\":3,\"parts\":21,\"bytes\":4113000448,\"total_bytes\":null}\n", 6000);
        assert_eq!((f.pct(), f.figures().as_str()), (None, "4.11 GB so far   part 3 of 21   1 warning"));
        assert!(f.text(6000).as_str().ends_with("Now: would run: running sh (command 2 of 3 in this stage)."));
        // The other kinds, one it doesn't know shown as its text.
        for (line, now) in [
            (r#"{"event":"cmd","stage":"boot","n":1,"of":4,"kind":"write","path":"/mnt/bko-target/etc/fstab","would":true}"#, "would run: writing /mnt/bko-target/etc/fstab (command 1 of 4 in this stage)"),
            (r#"{"event":"cmd","stage":"boot","n":2,"of":4,"kind":"check","dev":"/dev/sdb1","would":true}"#, "would run: checking /dev/sdb1 (command 2 of 4 in this stage)"),
            (r#"{"event":"cmd","stage":"boot","n":3,"of":4,"kind":"note","why":"the ESP is copied","would":true}"#, "would run: the ESP is copied (command 3 of 4 in this stage)"),
            (r#"{"event":"cmd","stage":"boot","n":4,"of":4,"kind":"teleport","argv":["beam"],"would":true}"#, "would run: a teleport step: beam (command 4 of 4 in this stage)"),
        ] {
            let mut f = fed(GOOD);
            f.feed(format!("{line}\n").as_bytes(), 6000);
            assert_eq!(f.now.as_ref().map(Clean::as_str), Some(now));
        }
        // The list of commands has a line for each: bko-holt gives those
        // without a command an empty argv.
        for (line, listed) in [
            (r#"{"event":"cmd","stage":"boot","n":1,"of":4,"kind":"write","argv":[],"path":"/mnt/bko-target/etc/fstab","would":true}"#, "boot 1/4: writing /mnt/bko-target/etc/fstab"),
            (r#"{"event":"cmd","stage":"boot","n":2,"of":4,"kind":"check","argv":[],"dev":"/dev/sdb1","would":true}"#, "boot 2/4: checking /dev/sdb1"),
            (r#"{"event":"cmd","stage":"boot","n":3,"of":4,"kind":"note","argv":[],"why":"the ESP is copied","would":true}"#, "boot 3/4: the ESP is copied"),
            (r#"{"event":"cmd","stage":"boot","n":4,"of":4,"kind":"run","argv":["umount","/mnt"],"why":"x","would":true}"#, "boot 4/4: umount /mnt"),
        ] {
            let mut f = fed(GOOD);
            f.feed(format!("{line}\n").as_bytes(), 6000);
            assert_eq!(f.cmds.last().map(Clean::as_str), Some(listed));
        }
    }

    #[test]
    fn start_says_what_the_run_is() {
        // autorewritten
        let f = only_start(
            r#","pid":7,"commit":false,"dry_run":true,"version":"0.3.0","plan_sha256":"ab12","log":"/var/log/x","layout":{"hostname":"love\u001blace"},"stages":["open","own"],"stage_commands":{"own":3}"#,
        );
        assert_eq!((f.started, f.pid, f.commit, f.dry_run), (true, Some(7), Some(false), Some(true)));
        assert_eq!(
            (f.version.as_deref(), f.plan_sha256.as_deref(), f.log.as_deref()),
            (Some("0.3.0"), Some("ab12"), Some("/var/log/x"))
        );
        assert_eq!(word(&f.hostname), Some("love?lace"));
        assert_eq!(f.named(), Some(vec!["open", "own"]));
        assert_eq!(f.stages.iter().map(|s| s.commands).collect::<Vec<_>>(), [None, Some(3)]);
        // Nothing named: holt-json.md's stages, and it isn't known which.
        for more in ["", r#","stages":[],"stage_commands":{"boot":2}"#, r#","stages":null"#] {
            let f = only_start(more);
            assert_eq!((f.error.clone(), f.named(), f.unfinished()), (None, None, None), "{more}");
            let names: Vec<_> = f.stages.iter().map(|s| s.name.as_str()).collect();
            assert_eq!(names, ["partition", "assemble", "format", "mount", "restore", "boot", "close"]);
            assert_eq!(f.stages[5].commands, more.contains("boot").then_some(2));
        }
        // Limits: a text over 4096 bytes is left out, a name is cut.
        let (fits, over) = ("v".repeat(4096), "v".repeat(4097));
        let f =
            only_start(&format!(r#","version":"{fits}","log":"{over}","layout":{{"hostname":"{over}"}},"stages":["{over}"]"#));
        assert_eq!((f.version, f.log), (Some(fits), None));
        assert_eq!((f.hostname.unwrap().width(), f.stages[0].name.width()), (cap::HOSTNAME, 32));
        let list = |n: usize| only_start(&format!(r#","stages":[{}]"#, vec!["\"s\""; n].join(",")));
        assert_eq!((list(STAGES_MAX).stages.len(), list(STAGES_MAX).error), (STAGES_MAX, None));
        for f in [list(STAGES_MAX + 1), only_start(r#","stages":["boot",3]"#)] {
            assert_eq!(word(&f.error), Some("start's stages aren't a short list of names"));
            assert_eq!((f.started, f.stages.len(), f.named()), (true, 7, None));
        }
    }

    #[test]
    fn what_stops_it() {
        // autorewritten
        let start = |more: &str| format!(r#"{{"event":"start"{more}}}"#);
        let refusal = |more: &str| format!(r#"{{"format":"bko-holt-error"{more}}}"#);
        let refused = refusal(r#","schema":1"#);
        assert_eq!((STAGES_MAX, TAIL_MAX, MISSING_MAX, CMDS_MAX), (32, 20, 4096, 5000), "the tests use their names");
        for (input, want, events) in [
            (format!(r#"{{"event":"{}"}}"#, "e".repeat(33)), "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeee> before start", 1),
            (r#"{"event":"stage","stage":"x"}"#.to_string(), "stage before start", 1),
            (
                start(r#","format":"bko-holt-events","schema":2"#),
                "format bko-holt-events schema 2, not one this bko-rescue knows",
                1,
            ),
            (start(r#","format":"o\u0007","schema":1"#), "format o? schema 1, not one this bko-rescue knows", 1),
            (start(""), "format (none) schema (none), not one this bko-rescue knows", 1),
            (refusal(r#","schema":2"#), "format bko-holt-error schema 2, not one this bko-rescue knows", 0),
            (refusal(""), "format bko-holt-error schema (none), not one this bko-rescue knows", 0),
            (r#"{"format":"bko-holt-plan","schema":1}"#.into(), "an event with no \"event\"", 0),
            (r#"{"event":3}"#.into(), "an event with no \"event\"", 0),
            (format!("{START}\n{refused}"), "an event with no \"event\"", 1),
            (format!("{refused}\n{START}"), "a line after bko-holt's error document, which is the whole stream", 1),
            (format!("{START}\n{START}"), "a second start", 2),
            (format!("{START}\n{END}\n{END}"), "an event after end", 2),
            (format!("{START}\n{{\"event\":\"end\"}}"), "an end with no exit", 2),
        ] {
            // Only the first error counts, and nothing is read after it.
            let f = fed(&format!("{input}\nnot json\n{START}\n"));
            assert_eq!((word(&f.error), f.events), (Some(want), events), "{input}");
        }
        for junk in ["not json", "\u{1b}", "{} {}", "\u{a0}"] {
            let e = fed(&format!("{junk}\n")).error.unwrap();
            assert!(e.as_str().starts_with("an event line that isn't JSON ("), "{junk:?}: {}", e.as_str());
        }
        let mut f = Follow::new();
        f.feed(b"\xff\n", 0);
        f.fail("another".to_string());
        assert_eq!(word(&f.error), Some("an event line that isn't UTF-8"));
        assert_eq!(fed("\"\r\n").error, fed("\"\n").error, "a \\r before the newline goes");
    }

    #[test]
    fn lines_are_taken_whole() {
        // autorewritten
        // Blank lines are nothing, and a \r before the newline goes.
        let f = fed(&format!("\n \t\r\n{START}\r\n{END}"));
        assert_eq!((f.error, f.events, f.ended), (None, 1, None), "the last line has no newline yet");
        // The longest line there may be, and one byte more.
        let long = |n: usize| format!("{START}{}", " ".repeat(n - START.len()));
        let mut f = fed(&long(EVENT_LINE_MAX));
        assert_eq!((f.error.clone(), f.partial.len()), (None, EVENT_LINE_MAX));
        f.feed(b"\n", 0);
        assert!(f.started);
        let f = fed(&long(EVENT_LINE_MAX + 1));
        assert_eq!((word(&f.error), f.started, f.partial.len()), (Some("an event line over 64 KiB"), false, 0));
        // Cut anywhere, it reads the same.
        let whole = format!("{:?}", fed(GOOD));
        for at in 0..GOOD.len() {
            let mut f = fed(&GOOD[..at]);
            f.feed(&GOOD.as_bytes()[at..], 5000);
            assert_eq!(format!("{f:?}"), whole, "cut at {at}");
        }
    }

    #[test]
    fn a_stage_begins_and_ends() {
        // autorewritten
        let mut f = started("");
        feed(&mut f, 1000, r#"{"event":"stage","stage":"partition"}"#);
        feed(&mut f, 1000, r#"{"event":"cmd","argv":["x"],"would":true,"archiver":{"part":1,"parts":2}}"#);
        feed(&mut f, 1000, r#"{"event":"progress","bytes":1,"total_bytes":2}"#);
        assert_eq!((f.part, f.bytes, f.total, f.now.is_some(), f.doing.is_some()), (Some((1, 2)), Some(1), Some(2), true, true));
        // The next one ends it, and starts with nothing shown.  A stage
        // that start didn't name is added.
        feed(&mut f, 3000, r#"{"event":"stage","stage":"extra"}"#);
        assert_eq!((f.part, f.bytes, f.total, &f.now, &f.doing), (None, None, None, &None, &None));
        let states = |f: &Follow| f.stages.iter().map(|s| (s.state, s.from_ms, s.took_ms)).collect::<Vec<_>>();
        assert_eq!(states(&f), [(State::Done, 1000, None), (State::Waiting, 0, None), (State::Running, 3000, None)]);
        assert!(f.text(0).as_str().starts_with("  [x] Make partitions\n"), "how long it took isn't known");
        // stage_done: checked or not said is done; a clock gone back is 0.
        f.now = Some(o("x"));
        f.doing = Some(o("x"));
        feed(&mut f, 7500, r#"{"event":"stage_done","stage":"extra"}"#);
        assert_eq!((&f.now, &f.doing), (&None, &None));
        feed(&mut f, 500, r#"{"event":"stage_done","stage":"partition","checked":true}"#);
        feed(&mut f, 80, r#"{"event":"stage_done","stage":"boot","checked":false}"#);
        assert_eq!(states(&f), [(State::Done, 1000, Some(0)), (State::Would, 0, Some(80)), (State::Done, 3000, Some(4500))]);
        // No more stages than STAGES_MAX; an event that names none adds none.
        for i in 0..STAGES_MAX {
            feed(&mut f, 0, &format!(r#"{{"event":"stage","stage":"more{i}"}}"#));
        }
        feed(&mut f, 0, r#"{"event":"stage"}"#);
        assert_eq!((f.stages.len(), f.error), (STAGES_MAX, None));
    }

    #[test]
    fn commands_that_would_run_and_that_ran() {
        // autorewritten
        let would = r#"{"event":"cmd","stage":"boot","n":1,"of":2,"argv":["a","b",3],"would":true}"#;
        let ran = r#"{"event":"cmd","stage":"boot","argv":["/sbin/zfs"]}"#;
        let not = r#"{"event":"cmd","stage":"boot","would":false}"#;
        let done = r#"{"event":"cmd_done","stage":"boot","status":0}"#;
        let bad = r#"{"event":"cmd_done","stage":"boot","status":1}"#;
        let old = r#"{"event":"cmd_done","stage":"boot","exit":0}"#;
        for (events, all, stage, why) in [
            (vec![would], (1, 0), (1, 0, 0), None),
            (vec![not], (0, 1), (0, 1, 0), Some(NotDry::Ran)),
            (vec![ran, END], (0, 1), (0, 1, 0), Some(NotDry::Ran)),
            (vec![ran, done], (0, 1), (0, 1, 1), Some(NotDry::Ran)),
            (vec![ran, bad, ran, done], (0, 2), (0, 2, 1), Some(NotDry::Ran)),
            // A command that would run has no cmd_done: it ran after all.
            (vec![would, done], (1, 1), (1, 1, 1), Some(NotDry::Ran)),
            (vec![would, old, old], (1, 1), (1, 1, 0), Some(NotDry::Ran)),
        ] {
            let f = started(&events.join("\n"));
            let s = &f.stages[1];
            assert_eq!(((f.would, f.ran), (s.would, s.ran, s.ran_well), f.not_dry()), (all, stage, why), "{events:?}");
        }
        let f = started(&format!("{would}\n{ran}"));
        assert_eq!(strs(&f.cmds), ["boot 1/2: a b ?", "boot: /sbin/zfs"]);
        assert_eq!((word(&f.doing), word(&f.now)), (Some("making datasets"), Some("making datasets")));
        let f = started(&format!(r#"{{"event":"cmd","argv":[{}]}}"#, vec!["\"w\""; 65].join(",")));
        assert_eq!(f.cmds[0].as_str(), format!("?: {}", ["w"; 64].join(" ")));
        // Only the last CMDS_MAX are kept.
        let many: Vec<String> = (0..CMDS_MAX + 2).map(|i| format!(r#"{{"event":"cmd","argv":["{i}"],"would":true}}"#)).collect();
        let f = started(&many.join("\n"));
        assert_eq!((f.cmds.len(), f.cmds[0].as_str(), f.would), (CMDS_MAX, "?: 2", CMDS_MAX + 2));
    }

    #[test]
    fn what_the_running_command_does() {
        // autorewritten
        for (cmd, doing) in [
            (r#""argv":[]"#, "running ?"),
            (r#""kind":"write""#, "writing ?"),
            (r#""kind":"note","why":"a\u001bb""#, "a?b"),
            (r#""kind":"run","argv":["zfs"],"would":true"#, "would run: making datasets"),
            (r#""argv":["rustic-bko"],"would":true,"runs_dry":true"#, "reading the backup for what would be copied back"),
            (r#""argv":["rustic-bko"],"runs_dry":true"#, "copying your files back"),
        ] {
            let f = started(&format!(r#"{{"event":"cmd","n":1,"of":2,{cmd}}}"#));
            assert_eq!(word(&f.doing), Some(doing), "{cmd}");
            assert_eq!(f.now.unwrap().as_str(), format!("{doing} (command 1 of 2 in this stage)"));
        }
        for (programs, does) in [
            ("sfdisk sgdisk parted gpart fdisk disklabel wipefs", "making partitions"),
            ("cryptsetup geli", "setting up encryption"),
            ("mdadm lvcreate vgcreate pvcreate zpool", "setting up RAID and volumes"),
            ("zfs /sbin/zfs", "making datasets"),
            ("mount umount", "readying the filesystems"),
            ("rustic-bko restic-bko /opt/bin/restic-bko", "copying your files back"),
            ("grub-install grub-mkconfig update-grub efibootmgr bootctl", "making it bootable"),
            ("mkfs mkfs.ext4 /usr/sbin/mkfs.vfat mke2fs newfs mkswap", "making a filesystem"),
            ("/mount/sh", "running sh"),
            ("newfs_msdos", "running newfs_msdos"),
            ("frob\u{1b}[2J", "running frob?[2J"),
        ] {
            for p in programs.split(' ') {
                assert_eq!(super::doing(p), does, "{p}");
            }
        }
    }

    #[test]
    fn progress_keeps_what_it_is_not_told() {
        // autorewritten
        let mut f = started("");
        for (event, bytes, total, part) in [
            (r#""bytes":5,"total_bytes":null"#, Some(5), None, None),
            (r#""total_bytes":9,"part":1"#, Some(5), Some(9), None),
            (r#""bytes":-1,"part":1,"parts":3"#, Some(5), Some(9), Some((1, 3))),
            (r#""bytes":7,"parts":4"#, Some(7), Some(9), Some((1, 3))),
        ] {
            feed(&mut f, 0, &format!(r#"{{"event":"progress",{event}}}"#));
            assert_eq!((f.bytes, f.total, f.part), (bytes, total, part), "{event}");
        }
        // An archiver's run starts the bar again; one with no part doesn't.
        feed(&mut f, 0, r#"{"event":"cmd","would":true,"archiver":{}}"#);
        assert_eq!((f.bytes, f.part), (Some(7), Some((1, 3))));
        feed(&mut f, 0, r#"{"event":"cmd","would":true,"archiver":{"part":2}}"#);
        assert_eq!((f.bytes, f.total, f.part), (None, None, None));
    }

    /// Every warning counts; the first WARNED_MAX of the commands' and of
    /// the archiver's are kept with their texts, on one line and clean.
    #[test]
    fn warnings_are_counted_and_kept_to_a_limit() {
        // autorewritten
        let n = WARNED_MAX + 10;
        let many: Vec<String> =
            (0..n).map(|i| format!(r#"{{"event":"warning","source":"archiver","text":"/{i}: no xattrs"}}"#)).collect();
        let mut f = started(&many.join("\n"));
        feed(&mut f, 0, r#"{"event":"warning","source":"cmd","text":"x: \u001b[2J one\n two"}"#);
        feed(&mut f, 0, r#"{"event":"warning"}"#);
        assert_eq!((f.warnings, f.warned.len()), (n + 2, WARNED_MAX + 2), "the archiver's leave the commands' room");
        assert_eq!(f.warned[WARNED_MAX - 1], Warning { cmd: false, text: o("/63: no xattrs") });
        assert_eq!(
            f.warned[WARNED_MAX..],
            [Warning { cmd: true, text: o("x: ?[2J one? two") }, Warning { cmd: true, text: o("?") }]
        );
        assert_eq!(f.now, None);
        // One that says `now` is shown at once: the end may never come.
        feed(&mut f, 0, r#"{"event":"warning","text":"the disk is gone","now":true}"#);
        feed(&mut f, 0, r#"{"event":"warning","text":"another","now":false}"#);
        assert_eq!((word(&f.now), &f.doing), (Some("the disk is gone"), &None));
    }

    #[test]
    fn what_a_restore_would_copy() {
        // autorewritten
        let of = |json: &str| {
            // The last stage_done is the one that counts.
            let mut f = started(r#"{"event":"stage_done","stage":"boot","would_restore":{"files":5}}"#);
            feed(&mut f, 0, &format!(r#"{{"event":"stage_done","stage":"boot","checked":false,"would_restore":{json}}}"#));
            f.stages[1].would_restore.clone()
        };
        let all = WouldRestore { files: Some(31904), bytes: Some(710_088_947), not_run: 2 };
        assert_eq!(all.words().as_deref(), Some("would restore 31,904 files, 710 MB"));
        assert_eq!(of(r#"{"files":31904,"bytes":710088947,"not_run":2}"#), Some(all));
        assert_eq!(of(r#"{"files":1}"#).unwrap().words().as_deref(), Some("would restore 1 file"));
        assert_eq!(of(r#"{"bytes":61200000000}"#).unwrap().words().as_deref(), Some("would restore 61.2 GB"));
        assert_eq!(of(r#"{"files":-1}"#).unwrap().words(), None);
        // An older bko-holt says nothing of it.
        assert_eq!((of("null"), of("[]")), (None, None));
    }

    #[test]
    fn the_small_events() {
        // autorewritten
        let f = started(r#"{"event":"keys_done"}"#);
        assert!(f.keys_done && !f.stopping);
        assert_eq!(
            word(&started(r#"{"event":"restart_needed","next":"a stage of more than 32 characters"}"#).restart_next),
            Some("a stage of more than 32 charact>")
        );
        assert_eq!(word(&started(r#"{"event":"restart_needed"}"#).restart_next), Some("?"));
        let f = started(r#"{"event":"stopping","signal":"SIGTERM"}"#);
        assert!(f.stopping && f.now == f.doing);
        assert_eq!(word(&f.now), Some("stopping after the command now running"));
        let f = started("{\"event\":\"wobble\"}\n{\"event\":\"wobble\"}");
        assert_eq!((f.unknown, f.events, f.stopped), (2, 3, None));
        let f = started(r#"{"event":"end","exit":-3,"stopped":true}"#);
        assert_eq!((f.ended, f.stopped), (Some(-3), Some(true)));
        // One skip for a reason it doesn't know is enough to be odd.
        let f = started(r#"{"event":"skip","stage":"boot","state":"nothing"}"#);
        assert_eq!((f.odd_skip, f.stages[1].state), (false, State::Skipped));
        let done = r#"{"event":"skip","stage":"partition","state":"done"}"#;
        let f = started(&format!("{}\n{done}", r#"{"event":"skip","stage":"boot","state":"frob"}"#));
        assert_eq!((f.odd_skip, f.stages[0].state, f.stages[1].state), (true, State::Skipped, State::SkippedWhy));
    }

    #[test]
    fn a_failure_keeps_what_it_says() {
        // autorewritten
        // A tail of TAIL_MAX lines and an argv of 64 words at most.
        let (tail, argv) = (vec![r#""l\u001b""#; TAIL_MAX + 1].join(","), vec!["\"w\""; 70].join(","));
        let f = started(&format!(
            r#"{{"event":"failed","stage":"boot","n":1,"code":"cmd_failed","program":"grub\u0007","text":"a\n b\u001b","tail":[7,{tail}],"argv":[7,{argv}],"status":2,"signal":9}}"#
        ));
        let x = f.failed.unwrap();
        assert_eq!(
            (x.stage.as_str(), x.code.as_str(), x.text.as_str(), word(&x.program)),
            ("boot", "cmd_failed", "a\n b?", Some("grub?"))
        );
        assert_eq!((strs(&x.tail), strs(&x.argv)), (vec!["l?"; TAIL_MAX], [vec!["?"], vec!["w"; 63]].concat()));
        assert_eq!((x.status, x.signal), (Some(2), Some(9)));
        assert_eq!((f.stages[1].state, f.stages[1].ran, f.ran), (State::Failed, 1, 0), "it names a command: that ran");
        // Nothing said, and no command named.
        let f = started(r#"{"event":"failed","stage":null}"#);
        let x = f.failed.unwrap();
        assert_eq!((x.stage.as_str(), x.code.as_str(), x.text.as_str()), ("?", "(no code)", "(no text)"));
        assert_eq!((x.program, x.tail, x.argv, x.status, x.signal), (None, vec![], vec![], None, None));
        assert_eq!(started(r#"{"event":"failed","stage":"boot"}"#).stages[1].ran, 0);
        // More than one command ran already: the count stays.
        let cmd = r#"{"event":"cmd","stage":"boot"}"#;
        let f = started(&format!("{cmd}\n{cmd}\n{}", r#"{"event":"failed","stage":"boot","n":2}"#));
        assert_eq!((f.stages[1].ran, f.ran), (2, 2));
    }

    /// The system is restored, but some btrfs snapshots of it aren't: no
    /// stage failed.
    #[test]
    fn snapshots_that_failed() {
        // autorewritten
        let failed = |missing: &str| {
            let f = started(&format!(r#"{{"event":"failed","stage":"boot","code":"snapshots_failed","missing":{missing}}}"#));
            assert_eq!((&f.failed, f.stages[1].state), (&None, State::Waiting));
            f
        };
        let f = failed(r#"[{"text":"a\nb"},{"state":"not-in-backup","text":"c","kept_as":"x"},{"state":"failed"}]"#);
        assert_eq!(f.missing.unwrap(), [Warning { cmd: true, text: o("a?b") }, Warning { cmd: true, text: o("?") }]);
        assert!(!f.kept, "the one kept isn't one of these");
        assert!(!f.rest && failed(r#"[{"text":"a"},{"kept_as":"x.old"}]"#).kept);
        assert!(failed(r#"[{"text":"a"},{"path":"/","text":"b","rest":true}]"#).rest);
        assert!(!failed(r#"[{"text":"a"},{"state":"not-in-backup","text":"b","rest":true}]"#).rest);
        assert_eq!(failed("null").missing, Some(vec![]));
        let many = vec![r#"{"n":1}"#; MISSING_MAX + 1].join(",");
        assert_eq!(failed(&format!("[{many}]")).missing.unwrap().len(), MISSING_MAX);
    }

    // ---- What the gauge shows ----

    #[test]
    fn a_row_for_each_state() {
        // autorewritten
        let mut f = fed(
            r#"{"event":"start","format":"bko-holt-events","schema":1,"stages":["open","partition","assemble","format","mount","restore","boot","own","close"]}
{"event":"cmd","stage":"partition","argv":["x"],"would":true}
{"event":"stage_done","stage":"partition","checked":false}
{"event":"skip","stage":"assemble","state":"nothing"}
{"event":"skip","stage":"format","state":"frob"}
{"event":"stage_done","stage":"mount"}
{"event":"stage_done","stage":"restore","checked":false,"would_restore":{"files":2}}
{"event":"failed","stage":"boot"}
{"event":"stage_done","stage":"own","checked":false}
{"event":"stage","stage":"close"}
"#,
        );
        f.stages[4].took_ms = Some(120_000);
        let rows = "  [ ] Open the disks
  [~] Make partitions           would run 1 command
  [-] Set up encryption         nothing to do
  [-] Make filesystems          skipped, why unknown
  [x] Ready the filesystems     2 min
  [~] Copy your files back      would restore 2 files
  [!] Make it bootable          FAILED
  [~] own                       would run 0 commands
  [>] Finish                    running for 119 s
";
        assert_eq!(f.text(124_999).as_str(), format!("{rows}\nNow: Finish."));
        assert!(f.text(0).as_str().contains("running for 0 s"), "a clock gone back");
        f.now = Some(o("doing it"));
        assert_eq!(f.text(124_999).as_str(), format!("{rows}\nNow: doing it."));
        // With nothing running, and before start.
        assert!(started("").text(0).as_str().ends_with("  [ ] Make it bootable\n\nNow: between stages."));
        assert!(Follow::new().text(0).as_str().ends_with("  [ ] Finish\n\nNow: starting bko-holt."));
        // More than a problem's text is cut.
        f.now = Some(Clean::line(&"x".repeat(3000), 3000));
        assert_eq!(f.text(0).width(), cap::PROBLEM);
    }

    #[test]
    fn the_bar_and_its_line() {
        // autorewritten
        let gb = 1_000_000_000;
        for (bytes, total, part, warnings, pct, line) in [
            (None, None, None, 0, None, ""),
            (None, Some(gb), Some((1, 1)), 0, None, ""),
            (Some(gb), Some(3 * gb), None, 1234, Some(33), "1.00 GB of 3.00 GB   1,234 warnings"),
            (Some(9 * gb), Some(3 * gb), None, 0, Some(100), "3.00 GB of 3.00 GB"),
            (Some(0), Some(0), None, 0, Some(100), "0.00 GB of 0.00 GB"),
            (Some(u64::MAX / 2), Some(u64::MAX), None, 0, Some(49), "9223372 TB of 18446744 TB"),
        ] {
            let f = Follow { bytes, total, part, warnings, ..Follow::default() };
            assert_eq!((f.pct(), f.figures().as_str()), (pct, line));
        }
        let sizes = [0, 9_994_000_000, 10_000_000_000, 99_940_000_000, 100_000_000_000, 999_400_000_000, 1_000_000_000_000];
        assert_eq!(sizes.map(size), ["0.00 GB", "9.99 GB", "10.0 GB", "99.9 GB", "100 GB", "999 GB", "1.00 TB"]);
        assert_eq!([0, 999, 1000, 184_233, 1_002_030].map(thousands), ["0", "999", "1,000", "184,233", "1,002,030"]);
        assert_eq!([999, 119_999, 120_000, 3_600_000].map(secs), ["0 s", "119 s", "2 min", "60 min"]);
    }

    // ---- How it ended ----

    /// Each kind of ending, whole (holt-json.md, demo.rs's changes 4-8).
    /// SAFE in a text stands for the words that nothing was changed.
    #[test]
    fn every_ending() {
        // autorewritten
        let failed = r#"{"event":"failed","stage":"boot","code":"cmd_failed","program":"grub","text":"it broke:\n    EFI","tail":["EFI"]}"#;
        let end = |code: i32| format!(r#"{{"event":"end","exit":{code}}}"#);
        let stopped = "Problem: the restore was stopped";
        let broke = "Problem: the restore failed";
        let unclear = "Problem: the restore can't be called done";
        let cases = [
            // Its events after start, its status; the title, the text, the summary's words.
            (format!("{THROUGH}\n{END}"), exit(0), "Done", "The fake restore went through every stage, 6 events in all, and ended with exit status 0.  It was a dry run: 1 commands would have run, and none did.  The key file and the password file it was given are removed.", "done"),
            (format!("{{\"event\":\"stage_done\",\"stage\":\"partition\"}}\n{{\"event\":\"stage_done\",\"stage\":\"boot\"}}\n{END}"), exit(0), "Done", "The fake restore went through every stage, 4 events in all, and ended with exit status 0.  The key file and the password file it was given are removed.", "done"),
            (format!("{{\"event\":\"skip\",\"stage\":\"boot\"}}\n{END}"), exit(0), unclear, "bko-holt ended with exit status 0, but it skipped a stage for a reason this bko-rescue doesn't know, so the disks' status would have to be read first.  SAFE", "unclear: a stage skipped for an unknown reason"),
            (END.to_string(), exit(0), unclear, "bko-holt ended with exit status 0, but stage partition never began, so the disks' status would have to be read first.  SAFE", "unclear: stage partition never began"),
            (format!("{THROUGH}\n{END}"), exit(3), broke, "bko-holt's end event says exit 0, and it ended with exit status 3.  SAFE", "failed (exit status 3)"),
            (END.to_string(), exit(3), broke, "bko-holt's end event says exit 0, and it ended with exit status 3.  SAFE", "failed (exit status 3)"),
            (format!("{{\"event\":\"skip\",\"stage\":\"boot\"}}\n{END}"), exit(3), broke, "bko-holt's end event says exit 0, and it ended with exit status 3.  SAFE", "failed (exit status 3)"),
            (end(4), killed(), broke, "bko-holt's end event says exit 4, and it ended with killed by a signal.  SAFE", "failed (killed by a signal)"),
            (THROUGH.to_string(), None, broke, "bko-holt ended with no exit status and without its end event.  SAFE", "failed (no exit status, no end event)"),
            (format!("{failed}\n{END}"), exit(0), broke, "Stage boot failed: it broke:\n    EFI\n\nA command (grub) failed.\n\nbko-holt ended with exit status 0.  SAFE", "failed in boot: cmd_failed (exit status 0)"),
            (failed.replace("[\"EFI\"]", "[\"EFI\",\"more\"]"), exit(1), broke, "Stage boot failed: it broke:\n    EFI\n\nA command (grub) failed.\n\nIts last lines:\n    EFI\n    more\n\nbko-holt ended with exit status 1.  SAFE", "failed in boot: cmd_failed (exit status 1)"),
            (format!("{failed}\n{}", end(101)), exit(101), "Problem: bko-holt failed", "bko-holt stopped on an internal error: report it.  It said: it broke:\n    EFI\n\nSAFE", "internal error (exit status 101)"),
            (end(101), exit(1), "Problem: bko-holt failed", "bko-holt stopped on an internal error: report it.\n\nSAFE", "internal error (exit status 1)"),
            (format!("{failed}\n{}", end(5)), exit(5), "Stopped", "bko-holt stopped on request, between commands, and said so (exit 5).  SAFE", "stopped by bko-holt (exit status 5)"),
            (r#"{"event":"end","exit":0,"stopped":true}"#.to_string(), exit(0), "Stopped", "bko-holt stopped on request, between commands, and said so (exit 5).  SAFE", "stopped by bko-holt (exit status 0)"),
            (format!("{}\n{}", r#"{"event":"problems","problems":[{"code":"not_root","text":"run it as root"},"an old string",{}]}"#, end(4)), exit(4), "Problem: nothing ran", "bko-holt's checks found problems, so it ran nothing:\n\n  not_root: run it as root\n  other: an old string\n  other: (no text)\n\nSAFE", "blocked: not_root (exit status 4)"),
            (r#"{"event":"problems"}"#.to_string(), exit(4), "Problem: nothing ran", "bko-holt's checks found problems, so it ran nothing:\n\n  (it named none)\n\nSAFE", "blocked: none named (exit status 4)"),
            (r#"{"event":"cmd","argv":["wipefs"]}"#.to_string(), killed(), stopped, "bko-holt ran a command instead of only showing it, which the demo never asks for, so it was stopped.  SAFE", "stopped: a command ran"),
        ];
        let check = |f: &Follow, status, cancelled, title: &str, text: &str, short: &str| {
            let out = judge(f, status, vec![o("its stderr")], cancelled);
            let text = text.replace("SAFE", "Nothing in the backup has been changed.");
            assert_eq!((out.title.as_str(), out.text.as_str(), out.short.as_str()), (title, text.as_str(), short));
            assert_eq!(strs(&out.raw), ["its stderr"]);
        };
        for (body, status, title, text, short) in cases {
            check(&started(&body), status, false, title, text, short);
        }
        // A bko-holt-error document, which is the whole stream.
        let refused = "Problem: bko-holt refused the run";
        let f = fed("{\"format\":\"bko-holt-error\",\"schema\":1,\"exit\":2,\"code\":\"no_commit\",\"text\":\"not\\nso\"}\n");
        assert_eq!((f.error.clone(), f.started, f.events), (None, false, 1));
        check(&f, exit(2), false, refused, "bko-holt refused it before doing anything: not\nso\n\n(code no_commit, exit status 2; bko-holt ended with exit status 2.)  SAFE", "refused: no_commit");
        let f = fed("{\"format\":\"bko-holt-error\",\"schema\":1}\n");
        check(&f, None, false, refused, "bko-holt refused it before doing anything: (no text)\n\n(code (no code), no exit status in it; bko-holt ended with no exit status.)  SAFE", "refused: (no code)");
        // Cancel: stopped, whatever its events had said.
        let half = "The fake bko-holt was stopped, so its restore stopped half way.  SAFE";
        check(&started(&end(101)), killed(), true, "Stopped", half, "stopped");
        check(&Follow::new(), None, true, "Stopped", half, "stopped");
        // But what was wrong with the run is said, Cancel or not.  Unless
        // start says both, it isn't a dry run that doesn't commit.
        let bad = "bko-holt's events didn't make sense, so it was stopped: stage before start.  SAFE";
        let commits = "bko-holt said it would write to the disks, which the demo never asks for, so it was stopped.  SAFE";
        let not = "bko-holt didn't say this is a dry run (BKO_HOLT_NO_COMMIT), which the demo always asks for, so it was stopped.  SAFE";
        for cancelled in [false, true] {
            check(&fed("{\"event\":\"stage\"}\n"), killed(), cancelled, stopped, bad, "stopped: bad events");
            for said in ["", ",\"commit\":true,\"dry_run\":true"] {
                check(&only_start(said), killed(), cancelled, stopped, commits, "stopped: it would commit");
            }
            for said in [",\"commit\":false", ",\"commit\":false,\"dry_run\":false"] {
                check(&only_start(said), None, cancelled, stopped, not, "stopped: not a dry run");
            }
        }
        // At most PROBLEMS_MAX problems, and a problem's text of them.
        let many = vec!["\"a long enough old string\""; PROBLEMS_MAX + 1].join(",");
        let f = started(&format!(r#"{{"event":"problems","problems":[{many}]}}"#));
        assert_eq!(f.problems.as_ref().unwrap().len(), PROBLEMS_MAX);
        assert_eq!(judge(&f, None, vec![], false).text.width(), cap::PROBLEM);
    }

    /// Principle 6: a stage not known to be done isn't done.
    #[test]
    fn a_stage_not_seen_through() {
        // autorewritten
        // A skipped stage's commands (boot has 3) aren't asked for.
        let counted =
            |n: usize| START.replace("\"stages\"", &format!("\"stage_commands\":{{\"partition\":{n},\"boot\":3}},\"stages\""));
        let (none, one, two) = (counted(0), counted(1), counted(2));
        let through = format!("{THROUGH}\n");
        for (start, body, want) in [
            (START, "", Some(("partition", "never began"))),
            (START, "{\"event\":\"stage\",\"stage\":\"partition\"}\n", Some(("partition", "never finished"))),
            (START, "{\"event\":\"failed\",\"stage\":\"partition\"}\n", Some(("partition", "failed"))),
            (START, "{\"event\":\"skip\",\"stage\":\"partition\"}\n", Some(("boot", "never began"))),
            (START, through.as_str(), None),
            (two.as_str(), through.as_str(), Some(("partition", "showed 1 of its 2 commands"))),
            (none.as_str(), through.as_str(), Some(("partition", "showed 1 of its 0 commands"))),
            (one.as_str(), through.as_str(), None),
        ] {
            let f = fed(&format!("{start}\n{body}"));
            assert_eq!(f.unfinished(), want.map(|(s, why)| (s.to_string(), why.to_string())), "{body}");
        }
    }

    #[test]
    fn a_failures_help() {
        // autorewritten
        let efi = "This computer's firmware took no boot entry (dd): the system can be installed without one.";
        for (code, help) in [
            ("cmd_failed", "A command (dd) failed."),
            ("efi_vars", efi),
            ("wrong_passphrase", "The passphrase didn't open the disk: it would be asked again."),
            ("archiver_failed", "The copy failed: trying again copies again."),
            ("lock_held", "Another bko-holt load is running here."),
            ("frobbed", "Something in this stage went wrong: the log has the whole story."),
        ] {
            let mut x = started(&format!(r#"{{"event":"failed","code":"{code}","program":"dd"}}"#)).failed.unwrap();
            assert_eq!(failure_help(&x), help);
            x.program = None;
            assert_eq!(failure_help(&x), help.replace(" (dd)", ""));
        }
    }

    /// Random bytes, and good lines cut and changed, never panic, and
    /// whatever comes out is shown only as Clean text inside its caps.
    #[test]
    fn fuzz_the_follower() {
        // autorewritten
        let mut rng = Rng::new(0x5eed_f011);
        let good: Vec<&[u8]> = GOOD.lines().map(str::as_bytes).collect();
        let junk: &[&[u8]] =
            &[b"\n", b"{", b"}", b"\"", b"\\u0000", b"\x1b[2J", b"\xff", b"[", b"1e999", b"-1", b"null", b",", b":"];
        for _ in 0..fuzz_cases(100_000) / 20 {
            let mut stream: Vec<u8> = Vec::new();
            for _ in 0..rng.below(12) {
                let mut line = rng.pick(&good).to_vec();
                let at = rng.below(line.len() as u64) as usize;
                match rng.below(4) {
                    0 => line.truncate(at),
                    1 => line[at] = rng.below(256) as u8,
                    2 => drop(line.splice(at..at, rng.pick(junk).iter().copied())),
                    _ => {}
                }
                stream.extend(line);
                stream.push(b'\n');
            }
            stream.extend((0..rng.below(64)).map(|_| rng.below(256) as u8));
            let mut f = Follow::new();
            let mut rest = stream.as_slice();
            while !rest.is_empty() {
                let (now, later) = rest.split_at(rest.len().min(1 + rng.below(40) as usize));
                f.feed(now, rng.below(100_000));
                rest = later;
            }
            let t = f.text(rng.below(1_000_000));
            assert!(t.chars().all(|c| c == '\n' || crate::text::allowed(c)));
            assert!(f.stages.len() <= STAGES_MAX && f.partial.len() <= EVENT_LINE_MAX);
            assert!(f.warned.len() <= f.warnings && f.warned.iter().all(|w| w.text.chars().all(crate::text::allowed)));
            let _ = (f.pct(), f.figures());
        }
    }

    // ---- The run and its files ----

    /// The key and password files are zeroed, then unlinked (holt-json.md,
    /// Secrets 6): a second link to one sees only zeros.
    #[test]
    fn key_files_are_zeroed_then_unlinked() {
        // autorewritten
        let d = scratch("wipe");
        let (key, other) = (d.join("key"), d.join("other"));
        for len in [0, 1, 4096, 8400] {
            fs::write(&key, vec![b'k'; len]).unwrap();
            fs::hard_link(&key, &other).unwrap();
            wipe_file(&key);
            assert!(fs::symlink_metadata(&key).is_err(), "unlinked");
            assert_eq!(fs::read(&other).unwrap(), vec![0; len], "zeroed to its length");
            fs::remove_file(&other).unwrap();
        }
        // A symlink in its place is unlinked, its target untouched.
        fs::write(&other, "kept").unwrap();
        std::os::unix::fs::symlink(&other, &key).unwrap();
        wipe_file(&key);
        assert!(fs::symlink_metadata(&key).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"kept");
        wipe_file(&key);
        fs::remove_dir_all(&d).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn its_directory_and_files_are_always_new() {
        // autorewritten
        let d = scratch("new");
        let name = |i: u32| d.join(format!("bko-rescue-demo-{}-{i}", std::process::id()));
        // Never one that was there already.
        fs::create_dir(name(0)).unwrap();
        fs::write(name(1), "").unwrap();
        for i in 2..100 {
            assert_eq!(private_dir(&d).unwrap(), name(i));
        }
        assert_eq!(mode(&name(2)), 0o700);
        assert_eq!(private_dir(&d).unwrap_err().to_string(), "no free name for the demo's directory");
        assert_eq!(private_dir(&d.join("none")).unwrap_err().kind(), io::ErrorKind::NotFound);
        let f = d.join("file");
        new_file(&f).unwrap();
        assert_eq!(mode(&f), 0o600);
        assert_eq!(new_file(&f).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_the_fake_is_given() {
        // autorewritten
        let d = scratch("given");
        let was = d.display();
        let fake = sh_fake(
            &d,
            &format!(
                "printf '%s\\n' \"$@\" >'{was}/args'; cat >'{was}/stdin'; ps -o pgid= -p $$ >'{was}/group'\n{}",
                wait_for_gate(&d)
            ),
        );
        let mut run = start(&fake, &d);
        let dir = run.dir.clone();
        assert_eq!((dir.parent(), mode(&dir)), (Some(d.as_path()), 0o700));
        for (name, holds) in [(KEY_NAME, "pw"), (PASSWORD_NAME, "repo pw"), ("events", ""), ("stderr", "")] {
            assert_eq!((mode(&dir.join(name)), fs::read_to_string(dir.join(name)).unwrap().as_str()), (0o600, holds), "{name}");
        }
        run.poll();
        assert!(!run.finished() && dir.join(KEY_NAME).exists());
        let pid = run.child.as_ref().unwrap().id().to_string();
        fs::write(d.join("gate"), "").unwrap();
        wait_for_exit(&run);
        run.poll();
        assert!(run.finished());
        // At its exit both secrets go, and the rest with the Run.
        assert!(!dir.join(KEY_NAME).exists() && !dir.join(PASSWORD_NAME).exists() && dir.join("events").exists());
        drop(run);
        assert!(!dir.exists());
        let dir = dir.display();
        let args = format!(
            "load demo-system.json --json --through close --repo sftp://nas.local/backotter/lovelace \
             --password-file {dir}/password --key-file sda3_crypt={dir}/sda3_crypt"
        );
        assert_eq!(fs::read_to_string(d.join("args")).unwrap().lines().collect::<Vec<_>>().join(" "), args);
        assert_eq!(fs::read_to_string(d.join("stdin")).unwrap(), "");
        assert_eq!(fs::read_to_string(d.join("group")).unwrap().trim(), pid, "a process group of its own");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A big events file is read EVENTS_PER_POLL a look, and all of it in
    /// the end.
    #[test]
    fn a_big_events_file_is_read_in_pieces() {
        // autorewritten
        let d = scratch("big");
        let line = format!("{{\"event\":\"progress\",\"bytes\":1}}{}\n", " ".repeat(993));
        let n = 2 * EVENTS_PER_POLL / line.len();
        fs::write(d.join("events.txt"), format!("{START}\n{}{END}\n", line.repeat(n))).unwrap();
        let fake = sh_fake(&d, &format!("{}\ncat '{}'", wait_for_gate(&d), d.join("events.txt").display()));
        let mut run = start(&fake, &d);
        // An end read while the fake still runs isn't the events' end.
        run.poll();
        fs::write(d.join("gate"), "").unwrap();
        wait_for_exit(&run);
        for look in 1..=2 {
            run.poll();
            assert!(!run.finished(), "look {look}");
            assert_eq!(run.events.as_mut().unwrap().stream_position().unwrap(), (look * EVENTS_PER_POLL) as u64);
        }
        run.poll();
        assert!(run.finished());
        assert_eq!((run.follow.error.clone(), run.follow.ended, run.follow.events), (None, Some(0), n + 2));
        drop(run);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn wait_reads_to_the_end_or_stops_it() {
        // autorewritten
        let d = scratch("wait");
        let through = format!("{START}\n{THROUGH}\n{END}");
        for (body, short) in [
            (say(&through), "done"),
            (format!("{}\nkill -9 $$", say(&through)), "failed (killed by a signal)"),
            ("exit 3".to_string(), "failed (exit status 3, no end event)"),
            // Its events stop it, long before it would end.
            ("echo bad\nexec sleep 30".to_string(), "stopped: bad events"),
            (format!("{}\nexec sleep 30", say(&START.replace("true", "false"))), "stopped: not a dry run"),
            (
                format!("{}\nexec sleep 30", say(&START.replace("\"commit\":false", "\"commit\":true"))),
                "stopped: it would commit",
            ),
            (
                format!("{}\nexec sleep 30", say(&format!("{START}\n{{\"event\":\"cmd\",\"would\":false}}"))),
                "stopped: a command ran",
            ),
        ] {
            let t = Instant::now();
            let mut run = start(&sh_fake(&d, &body), &d);
            run.wait();
            assert!(run.finished() && t.elapsed().as_secs() < 20);
            assert_eq!(run.outcome(false).short, short);
        }
        // Stopped by `stop`: events there but not read yet don't count.
        let mut run = start(&sh_fake(&d, &format!("{}\nexec sleep 30", say(START))), &d);
        let events = run.dir.join("events");
        wait_until("its start event", || fs::metadata(&events).unwrap().len() > START.len() as u64);
        run.stop();
        assert!(run.finished());
        assert_eq!((run.status.and_then(|s| s.signal()), run.follow.events), (Some(9), 0));
        drop(run);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_end_of_stderr_is_kept() {
        // autorewritten
        let d = scratch("stderr");
        let mut run = start(&sh_fake(&d, ""), &d);
        run.wait();
        let err = run.stderr.clone().unwrap();
        fs::write(&err, b"one\x1b[31m\r\n\ntw\xffo").unwrap();
        assert_eq!(strs(&run.stderr_lines()), ["one?[31m", "", "tw?o"]);
        // 64 KiB are 8192 lines of eight bytes: "a" is before them.
        fs::write(&err, format!("a\n{}{}", "1234567\n".repeat(8191), "z".repeat(8))).unwrap();
        let lines = run.stderr_lines();
        assert_eq!((lines.len(), lines[0].as_str(), lines[8191].as_str()), (8192, "1234567", "zzzzzzzz"));
        fs::write(&err, "y".repeat(600)).unwrap();
        assert_eq!(run.stderr_lines()[0].width(), cap::LOG_LINE);
        fs::remove_file(&err).unwrap();
        assert!(run.stderr_lines().is_empty());
        drop(run);
        fs::remove_dir_all(&d).unwrap();
    }

    // ---- The restore page ----

    fn pw() -> Reply {
        Reply::Secret(b"pw".to_vec())
    }

    /// The key file that the last fake in `dir` was given is gone, and
    /// with its directory the password file.
    fn key_is_gone(dir: &Path) {
        let key = fs::read_to_string(dir.join("key-was")).unwrap();
        assert!(!Path::new(key.trim()).parent().unwrap().exists(), "{key}");
    }

    #[test]
    fn the_restore_page_runs_the_fake_and_removes_the_key() {
        // autorewritten
        let d = scratch("run");
        let events = say(&format!("{START}\n{THROUGH}\n{END}"));
        // The password handed on: the one typed on its page, or the demo's
        // own when none was, or an empty one.
        for (typed, handed) in
            [(None, "demo-repository-password"), (Some(""), "demo-repository-password"), (Some("typed-pw"), "typed-pw")]
        {
            let fake = sh_fake(&d, &format!("[ \"$(cat \"$p\")\" = {handed} ] || exit 12\n{events}"));
            let mut ui = Watched::new([pw(), Reply::Ok, Reply::Ok]);
            let password = typed.map(|t| Secret::from_bytes(t.as_bytes()));
            let mut seen = Seen { holt: Some(fake), password, ..Seen::default() };
            assert_eq!(page(&mut ui, RESTORE_PAGE, &mut seen), Answer::Ok(()));
            assert_eq!(seen.run.as_deref(), Some("done"), "{:?}", ui.shown);
            assert_eq!(ui.kinds(), ["password", "progress", "message"]);
            assert_eq!(
                ui.shown[0],
                "Passphrases: Unlock sda3_crypt
The demo's disk is encrypted.  Type a passphrase for sda3_crypt: any will do.  The fake bko-holt checks only how it was handed on: as a file only bko-rescue can read, with no newline, gone once the fake has exited.
Each key shows as a *.
[OK '-' Ok][Back '-' Back]"
            );
            assert!(ui.shown[1].starts_with("Restore: Restoring lovelace\n  [ ] Make partitions\n"), "{}", ui.shown[1]);
            assert!(ui.shown[1].ends_with("\n\nNow: starting bko-holt.\n[Cancel '-' Other(0)]"), "{}", ui.shown[1]);
            assert!(ui.shown[2].starts_with("Restore: Done\nThe fake restore went through every stage, 6 events in all"));
            assert!(ui.shown[2].ends_with("\n[OK '-' Ok]"), "no stderr, no Raw output: {}", ui.shown[2]);
            key_is_gone(&d);
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn raw_output_shows_its_stderr() {
        // autorewritten
        let d = scratch("raw");
        let fake = sh_fake(&d, "printf 'grub: \\033[31merror\\nmore\\n' >&2\nexit 3");
        let raw = || Reply::Button(RAW);
        for (after, answer, views) in [
            (vec![raw(), Reply::Back, raw(), Reply::Ok, Reply::Back], Answer::Back, 2),
            (vec![raw(), Reply::Plain, Reply::Quit], Answer::Quit, 1),
            (vec![raw(), Reply::Quit], Answer::Quit, 1),
        ] {
            let mut ui = Watched::new([pw(), Reply::Ok].into_iter().chain(after));
            let mut seen = Seen::default();
            assert_eq!(restore(&mut ui, &fake, &mut seen), answer);
            assert_eq!(seen.run.as_deref(), Some("failed (exit status 3, no end event)"));
            assert!(ui.shown[2].ends_with("\n[OK '-' Ok][Raw output 'o' Other(1)]"), "{}", ui.shown[2]);
            assert_eq!(ui.kinds().iter().filter(|k| **k == "view").count(), views);
            assert_eq!(
                ui.shown[3],
                "Restore: What the fake bko-holt wrote to stderr\ngrub: ?[31merror\nmore\n[Close '-' Ok][Back '-' Back]"
            );
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_fake_that_never_starts() {
        // autorewritten
        // Left at the passphrase: nothing is run.
        let mut seen = Seen::default();
        assert_eq!(restore(&mut Scripted::new([Reply::Back]), "/nonexistent/fake", &mut seen), Answer::Back);
        assert_eq!(seen.run, None);
        let mut ui = Watched::new([pw(), Reply::Ok]);
        assert_eq!(restore(&mut ui, "/nonexistent/fake", &mut seen), Answer::Ok(()));
        assert_eq!(seen.run.as_deref(), Some("not started"));
        let e = Command::new("/nonexistent/fake").spawn().unwrap_err();
        assert_eq!(
            ui.shown[1],
            format!("Restore: Problem: nothing ran\nThe fake bko-holt couldn't be started: {e}.\n[OK '-' Ok]")
        );
        // Nothing is left behind.
        let d = scratch("none");
        assert!(Run::start("/nonexistent/fake", &Secret::new(), &Secret::new(), &d).is_err());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Cancel asks first.  Whatever is answered, the end that is told is
    /// the fake's own if it had one.
    #[test]
    fn cancel_and_its_question() {
        // autorewritten
        let d = scratch("cancel");
        let cancel = || Reply::Button(CANCEL);
        let begun = say(&format!("{START}\n{{\"event\":\"stage\",\"stage\":\"partition\"}}"));
        let ends = format!("{begun}\n{}\n{}", wait_for_gate(&d), say(&format!("{THROUGH}\n{END}")));
        let sleeps = format!("{begun}\nexec sleep 30");
        for (body, when, replies, answer, run) in [
            (&sleeps, Ends::Never, vec![cancel(), Reply::Yes, Reply::Ok], Answer::Ok(()), Some("stopped")),
            // It ended while the question was up.
            (&ends, Ends::AtQuestion, vec![cancel(), Reply::Yes, Reply::Ok], Answer::Ok(()), Some("done")),
            // Keep going, by No, by Esc or by some button: followed on.
            (&ends, Ends::AtGauge, vec![cancel(), Reply::No, Reply::Ok, Reply::Ok], Answer::Ok(()), Some("done")),
            (&ends, Ends::AtGauge, vec![cancel(), Reply::Back, Reply::Ok, Reply::Ok], Answer::Ok(()), Some("done")),
            (&ends, Ends::AtGauge, vec![cancel(), Reply::Button(9), Reply::Ok, Reply::Ok], Answer::Ok(()), Some("done")),
            // Answers that leave the page, at the question or at the gauge
            // itself: the fake is stopped.
            (&sleeps, Ends::Never, vec![cancel(), Reply::Plain], Answer::Plain, None),
            (&sleeps, Ends::Never, vec![cancel(), Reply::Quit], Answer::Quit, None),
            (&sleeps, Ends::Never, vec![Reply::Plain], Answer::Plain, None),
            (&sleeps, Ends::Never, vec![Reply::Quit], Answer::Quit, None),
            (&sleeps, Ends::Never, vec![Reply::Button(9)], Answer::Button(9), None),
        ] {
            let fake = sh_fake(&d, body);
            let question = (replies[0] == cancel()).then_some(
                "Restore: Stop the restore?\nStopping now leaves the disks half made.  It's the fake, so nothing is lost.\n\
                 Stop/Keep going no_first=true esc_no=true\n",
            );
            let mut ui = Watched::gated(&d, when, [pw()].into_iter().chain(replies));
            let mut seen = Seen::default();
            let t = Instant::now();
            assert_eq!(restore(&mut ui, &fake, &mut seen), answer, "{:?}", ui.shown);
            assert!(t.elapsed().as_secs() < 20, "it didn't wait for the fake's sleep");
            assert_eq!(seen.run.as_deref(), run, "{:?}", ui.shown);
            assert_eq!(ui.shown.get(2).map(String::as_str), question);
            let goes_on = ui.shown.get(3).is_some_and(|s| s.contains("[>] Make partitions           running for "));
            assert_eq!(goes_on, when == Ends::AtGauge);
            key_is_gone(&d);
        }
        // A gauge left too early: the page still waits for the fake's end.
        let mut ui = Watched::gated(&d, Ends::AfterGauge, [pw(), Reply::Ok, Reply::Ok]);
        let mut seen = Seen::default();
        assert_eq!(restore(&mut ui, &sh_fake(&d, &ends), &mut seen), Answer::Ok(()));
        assert_eq!(seen.run.as_deref(), Some("done"), "{:?}", ui.shown);
        fs::remove_dir_all(&d).unwrap();
    }
}
