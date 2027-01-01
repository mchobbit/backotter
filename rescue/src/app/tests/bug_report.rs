//! The bug report's flows (report.rs): what a redacted report's making
//! keeps secret, and how; each way through and out of its screens; and its
//! save to the stick, or beside it when the stick can't be written.
//!
//! The dialogs are answered by their buttons' labels (`Hands`), so an
//! answer also proves that its button is there.  `Watch` stands before the
//! fake system: it sees the strip file as report-bug would find it, and
//! can have a program fail or hang.

use super::*;
use crate::ui::Act;

/// Made-up secrets, each with a word found nowhere else.
const HINT: &str = "zebra41 and the tall quay";
const ADDRESS: &str = "sftp://otto@attic77.example/bko/lovelace";
const KEY: &str = "/media/usb/velvet_key";
const SECRET_WORDS: [&str; 3] = ["zebra41", "attic77", "velvet_key"];

const NAME: &str = "bko-report-20261123-142630.txt";
const TWIN: &str = "bko-report-20261123-142630-UNREDACTED.txt";

const MAKING: &str = "Making a report";
const SAVED: &str = "Report saved";
const VIEW: &str = "The report";
const ASK_YES: &str = "Advanced: a report that isn't redacted";
const FAILED: &str = "The report couldn't be made";
const RAW: &str = "What the program said";

// ---- The Ui ----

#[derive(Clone, Copy, Debug)]
enum Do {
    /// The gauge, until its program ends.
    Run,
    /// The button of this label.
    Press(&'static str),
    /// This in the field, then its OK.
    Type(&'static str),
    Esc,
    Shell,
    Plain,
    Quit,
}
use Do::{Press, Run, Type};

/// Leaves, and where each leads.
const LEAVES: [(Do, Go); 3] = [(Do::Shell, Go::Shell), (Do::Plain, Go::Plain), (Do::Quit, Go::Quit)];

/// A Ui that does what it is told and keeps each dialog whole.
#[derive(Default)]
struct Hands {
    todo: VecDeque<Do>,
    full: bool,
    titles: Vec<String>,
    messages: Vec<Message>,
    inputs: Vec<Input>,
    views: Vec<TextView>,
    gauges: Vec<Progress>,
}

impl Hands {
    fn next<T>(&mut self, c: &Chrome, buttons: &[Button], ok: impl FnOnce(Do) -> Option<T>) -> Answer<T> {
        // autorewritten
        assert_eq!(c.screen.as_str(), if c.title.as_str() == RAW { "Repository" } else { "Report" });
        self.titles.push(c.title.as_str().to_string());
        let todo = self.todo.pop_front().unwrap_or_else(|| panic!("nothing to do at {:?}", self.titles));
        let act = match todo {
            Do::Shell => return Answer::Shell,
            Do::Plain => return Answer::Plain,
            Do::Quit => return Answer::Quit,
            Do::Esc => Act::Back,
            Press(label) => buttons.iter().find(|b| b.label.as_str() == label).unwrap_or_else(|| panic!("no {label:?} at {:?}", self.titles)).act,
            Run | Type(_) => Act::Ok,
        };
        match act {
            Act::Ok => Answer::Ok(ok(todo).unwrap_or_else(|| panic!("{todo:?} at {:?}", self.titles))),
            Act::Back => Answer::Back,
            Act::Shell => Answer::Shell,
            Act::Other(n) => Answer::Button(n),
        }
    }

    /// The last message titled TITLE.
    fn message(&self, title: &str) -> &Message {
        self.messages.iter().rev().find(|m| m.chrome.title.as_str() == title).unwrap_or_else(|| panic!("no {title:?}: {:?}", self.titles))
    }

    fn text(&self, title: &str) -> &str {
        self.message(title).text.as_str()
    }
}

/// Each button's label and key.
fn labels(b: &[Button]) -> Vec<(&str, Option<char>)> {
    b.iter().map(|b| (b.label.as_str(), b.key)).collect()
}

impl Ui for Hands {
    fn message(&mut self, d: &Message) -> Answer<()> {
        self.messages.push(d.clone());
        self.next(&d.chrome, &d.buttons, |x| matches!(x, Press(_)).then_some(()))
    }
    fn view(&mut self, d: &TextView) -> Answer<()> {
        self.views.push(d.clone());
        self.next(&d.chrome, &d.buttons, |x| matches!(x, Press(_)).then_some(()))
    }
    fn input(&mut self, d: &Input) -> Answer<String> {
        self.inputs.push(d.clone());
        self.next(&d.chrome, &d.buttons, |x| if let Type(t) = x { Some(t.to_string()) } else { None })
    }
    fn progress(&mut self, d: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
        self.gauges.push(d.clone());
        let done = tick() == Tick::Done;
        self.next(&d.chrome, &d.buttons, |x| (done && matches!(x, Run)).then_some(()))
    }
    fn full_screen(&self) -> bool {
        self.full
    }
    fn menu(&mut self, _: &crate::ui::Menu) -> Answer<usize> {
        unreachable!("no menu in a report")
    }
    fn radio(&mut self, _: &Radio) -> Answer<usize> {
        unreachable!("no list in a report")
    }
    fn password(&mut self, _: &Password) -> Answer<crate::secret::Secret> {
        unreachable!("no password in a report")
    }
    fn yes_no(&mut self, _: &Question) -> Answer<bool> {
        unreachable!("no question in a report")
    }
    fn words(&mut self, _: &Words) -> Answer<crate::secret::Secret> {
        unreachable!("no words in a report")
    }
}

// ---- The system ----

/// A program started, and the session's strip file and `mnt` as it found
/// them.
struct Started {
    line: String,
    env: Vec<(String, String)>,
    plain: bool,
    timeout_ms: u64,
    /// The strip file's mode and text.
    strip: Option<(u32, String)>,
    /// The mode of the mount point.
    mnt: Option<u32>,
}

/// What the next program of a name does in place of the fake's.
enum Says {
    /// It ends so.
    Ends(Output),
    /// It writes this report, then ends well.
    Writes(Vec<u8>),
    /// The fake's, after this has happened.
    After(Box<dyn FnOnce()>),
    Hangs,
}

#[derive(Default)]
struct Log {
    started: Vec<Started>,
    says: VecDeque<(&'static str, Says)>,
    killed: usize,
    /// Each folder whose room was asked for, and how many programs had
    /// been started by then.
    rooms: Vec<(PathBuf, usize)>,
}

struct Watch {
    /// The fake system.
    real: Box<dyn Sys>,
    log: Rc<RefCell<Log>>,
    session: PathBuf,
    /// Another name of the strip file's bytes: what is left in them once
    /// it is gone.
    strip_bytes: PathBuf,
}

struct Hanging(Rc<RefCell<Log>>);

impl sys::Job for Hanging {
    fn poll(&mut self) -> Option<Output> {
        None
    }
    fn kill(&mut self) {
        self.0.borrow_mut().killed += 1;
    }
}

fn mode(p: &Path) -> Option<u32> {
    fs::symlink_metadata(p).ok().map(|m| m.permissions().mode() & 0o7777)
}

impl Sys for Watch {
    fn start(&mut self, c: Cmd) -> Box<dyn sys::Job> {
        // autorewritten
        let strip = self.session.join("strip");
        if strip.exists() {
            let _ = fs::remove_file(&self.strip_bytes);
            fs::hard_link(&strip, &self.strip_bytes).unwrap();
        }
        let mut log = self.log.borrow_mut();
        log.started.push(Started {
            line: c.line(),
            env: c.env.clone(),
            plain: c.stdin.is_none() && c.repo_file.is_none(),
            timeout_ms: c.timeout_ms,
            strip: mode(&strip).map(|m| (m, fs::read_to_string(&strip).unwrap())),
            mnt: mode(&self.session.join("mnt")),
        });
        let next = log.says.iter().position(|(p, _)| c.prog.ends_with(p));
        match next.and_then(|i| log.says.remove(i)) {
            Some((_, Says::Ends(out))) => Box::new(Ready(out)),
            Some((_, Says::Writes(b))) => {
                write_new(Path::new(&c.args[2]), &b).unwrap();
                Box::new(Ready(ok(Vec::new())))
            }
            Some((_, Says::Hangs)) => Box::new(Hanging(self.log.clone())),
            Some((_, Says::After(f))) => {
                f();
                self.real.start(c)
            }
            None => self.real.start(c),
        }
    }
    fn start_load(&mut self, c: Cmd, how: sys::How, e: &Path, s: &Path) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
        self.real.start_load(c, how, e, s)
    }
    fn attach(&mut self, pid: Option<u32>, e: &Path, s: &Path, u: Option<&str>) -> Result<Box<dyn sys::Running>, String> {
        self.real.attach(pid, e, s, u)
    }
    fn alive(&self, pid: u32) -> bool {
        self.real.alive(pid)
    }
    fn proc_start(&self, pid: u32) -> Option<String> {
        self.real.proc_start(pid)
    }
    fn exists(&self, p: &Path) -> bool {
        self.real.exists(p)
    }
    fn shell(&mut self) {
        self.real.shell();
    }
    fn now(&self) -> i64 {
        self.real.now()
    }
    fn read(&self, p: &Path, max: usize) -> Option<Vec<u8>> {
        self.real.read(p, max)
    }
    fn read_tail(&self, p: &Path, max: usize) -> Option<Vec<u8>> {
        self.real.read_tail(p, max)
    }
    fn which(&self, name: &str) -> Option<PathBuf> {
        self.real.which(name)
    }
    fn ports(&self) -> Option<Vec<sys::Port>> {
        self.real.ports()
    }
    fn reachable(&mut self, host: &str, port: u16, ms: u64) -> bool {
        self.real.reachable(host, port, ms)
    }
    fn run_base(&self) -> PathBuf {
        self.real.run_base()
    }
    fn pending_base(&self) -> PathBuf {
        self.real.pending_base()
    }
    fn sleep_ms(&mut self, ms: u64) {
        self.real.sleep_ms(ms);
    }
    fn room(&self, dir: &Path) -> Option<(u64, u64)> {
        let mut log = self.log.borrow_mut();
        let started = log.started.len();
        log.rooms.push((dir.into(), started));
        self.real.room(dir)
    }
    fn partitions(&self) -> Vec<PathBuf> {
        self.real.partitions()
    }
    fn fat_id(&self, dev: &Path) -> Option<pending::FatId> {
        self.real.fat_id(dev)
    }
}

// ---- An app with secrets typed ----

struct Bench {
    t: T,
    log: Rc<RefCell<Log>>,
}

/// The app past its start, on a machine with a hint, an address and a key
/// file typed; its partition is /dev/sdc3.
fn bench_with(dry_run: bool, f: impl FnOnce(&mut Fake)) -> Bench {
    // autorewritten
    let mut t = t_with("stick-three", "lovelace", LINUX, dry_run, f);
    let mut ui = Shots::new(script(&[&start(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let app = &mut t.app;
    app.machine = Some(0);
    app.stick.as_mut().unwrap().machines[0].hint = Some(HINT.into());
    app.typed = ADDRESS.into();
    app.ssh_key_typed = KEY.into();
    let log = Rc::new(RefCell::new(Log::default()));
    // The fake is taken out, another in its place until Watch has it.
    let stand_in = sys::RealSys::new(PathBuf::new(), PathBuf::new());
    let real = std::mem::replace(&mut app.sys, Box::new(stand_in));
    app.sys = Box::new(Watch { real, log: log.clone(), session: app.session.dir.clone(), strip_bytes: t.base.0.join("strip-bytes") });
    Bench { t, log }
}

fn bench() -> Bench {
    bench_with(false, |_| {})
}

impl Bench {
    fn report(&mut self, todo: &[Do]) -> (Option<Go>, Hands) {
        let mut ui = Hands { todo: todo.iter().copied().collect(), full: true, ..Hands::default() };
        let go = self.t.app.report(&mut ui);
        assert!(ui.todo.is_empty(), "left to do at {:?}: {:?}", ui.titles, ui.todo);
        (go, ui)
    }

    /// PROG's next run does this.
    fn says(&self, prog: &'static str, says: Says) {
        self.log.borrow_mut().says.push_back((prog, says));
    }

    fn fails(&self, prog: &'static str, stderr: &str) {
        self.says(prog, Says::Ends(Output { code: Some(3), stderr: stderr.into(), ..Output::default() }));
    }

    fn base(&self, rel: &str) -> PathBuf {
        self.t.base.0.join(rel)
    }

    /// The command lines run with WORD in them.
    fn lines(&self, word: &str) -> Vec<String> {
        self.log.borrow().started.iter().map(|r| r.line.clone()).filter(|l| l.contains(word)).collect()
    }

    /// A file outside the reports' folder to save, as a report.
    fn file(&self, body: &str) -> PathBuf {
        let f = self.base(NAME);
        fs::write(&f, body).unwrap();
        f
    }

    /// The stick's reports, by name.
    fn on_stick(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.base("stick/backotter/reports")).map(|rd| rd.flatten().map(|e| e.file_name().into_string().unwrap()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    /// No secret on a screen, on a command line, in an environment, or in
    /// a file under the run directory (the pending folder and the fake's
    /// stick are there too); the strip file wiped, then removed.
    fn assert_no_secret_left(&self, ui: &Hands) {
        // autorewritten
        let has = |t: &str| SECRET_WORDS.iter().any(|w| t.contains(w));
        let screens = format!("{:?}{:?}{:?}{:?}", ui.messages, ui.inputs, ui.views, ui.gauges);
        assert!(!has(&screens), "{screens}");
        for r in &self.log.borrow().started {
            assert!(!has(&format!("{} {:?}", r.line, r.env)) && r.plain, "{}", r.line);
        }
        fn walk(dir: &Path, f: &mut dyn FnMut(&Path)) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                match e.file_type().unwrap().is_dir() {
                    true => walk(&e.path(), f),
                    false => f(&e.path()),
                }
            }
        }
        walk(&self.t.base.0, &mut |p| {
            assert!(!has(&String::from_utf8_lossy(&fs::read(p).unwrap())) && !has(&p.display().to_string()), "{}", p.display());
        });
        assert!(mode(&self.t.app.session.path("strip")).is_none(), "the strip file is still there");
        let used = self.log.borrow().started.iter().any(|r| r.line.contains("--strip-file"));
        let bytes = fs::read(self.base("strip-bytes")).ok();
        assert_eq!(bytes.is_some(), used, "Watch kept the strip file's bytes");
        if let Some(b) = bytes {
            assert!(!b.is_empty() && b.iter().all(|x| *x == 0), "the strip file was removed, not wiped");
        }
    }
}

// ---- Redaction ----

#[test]
fn the_secrets_are_in_the_strip_file_alone_while_report_bug_runs() {
    // autorewritten
    let mut b = bench();
    let (go, ui) = b.report(&[Run, Press("OK")]);
    assert_eq!(go, None);
    assert_eq!(ui.titles, [MAKING, SAVED]);
    {
        let log = b.log.borrow();
        let run = &log.started[0];
        let strip = b.t.app.session.path("strip");
        assert_eq!(run.line, format!("/fake/bin/bko-holt report-bug --output {} --strip-file {}", b.base("reports").join(NAME).display(), strip.display()));
        assert_eq!(run.strip, Some((0o600, format!("{HINT}\n{ADDRESS}\n{KEY}\n"))));
        assert_eq!(run.timeout_ms, report::REPORT_MS);
        // Gone before anything else is run.
        assert_eq!(log.started.len(), 3);
        assert!(log.started[1..].iter().all(|r| r.strip.is_none()));
    }
    b.assert_no_secret_left(&ui);
}

#[test]
fn only_what_there_is_goes_in_the_strip_file() {
    // autorewritten
    for (hint, typed, key, want) in [
        (Some(HINT), "", "", Some(format!("{HINT}\n"))),
        (None, ADDRESS, "", Some(format!("{ADDRESS}\n"))),
        (None, "", KEY, Some(format!("{KEY}\n"))),
        (None, "", "", None),
    ] {
        let mut b = bench();
        b.t.app.stick.as_mut().unwrap().machines[0].hint = hint.map(str::to_string);
        b.t.app.typed = typed.into();
        b.t.app.ssh_key_typed = key.into();
        b.report(&[Run, Press("OK")]);
        let log = b.log.borrow();
        assert_eq!(log.started[0].line.contains(" --strip-file "), want.is_some());
        assert!(!log.started[0].line.contains("--no-redact"));
        assert_eq!(log.started[0].strip.as_ref().map(|(_, t)| t.clone()), want);
    }
    // No machine chosen: no hint, another machine's least of all.
    let mut b = bench();
    b.t.app.machine = None;
    b.report(&[Run, Press("OK")]);
    assert_eq!(b.log.borrow().started[0].strip.as_ref().unwrap().1, format!("{ADDRESS}\n{KEY}\n"));
}

#[test]
fn no_strip_file_no_report() {
    // autorewritten
    for (todo, want) in [(Press("OK"), None), (Do::Esc, None), (Do::Shell, Some(Go::Shell)), (Do::Plain, Some(Go::Plain)), (Do::Quit, Some(Go::Quit))] {
        let mut b = bench();
        // In its place, something that can't be removed.
        let strip = b.t.app.session.path("strip");
        fs::create_dir(&strip).unwrap();
        fs::write(strip.join("x"), b"x").unwrap();
        let (go, ui) = b.report(&[todo]);
        assert_eq!(go, want);
        let text = ui.text(FAILED);
        assert!(text.starts_with(s::REPORT_NO_STRIP) && text.len() > s::REPORT_NO_STRIP.len() + 2, "no why: {text}");
        assert_eq!(labels(&ui.message(FAILED).buttons), [("OK", None)]);
        assert!(b.log.borrow().started.is_empty());
        assert!(fs::read_dir(b.base("reports")).unwrap().next().is_none());
        fs::remove_dir_all(&strip).unwrap();
        b.assert_no_secret_left(&ui);
    }
}

#[test]
fn with_no_bko_holt_nothing_runs_and_no_secret_is_left() {
    let mut b = bench();
    b.t.app.holt = None;
    let (go, ui) = b.report(&[]);
    assert_eq!((go, ui.titles.len()), (None, 0), "back to the screen that asked");
    assert!(b.log.borrow().started.is_empty());
    assert!(fs::read_dir(b.base("reports")).unwrap().next().is_none());
    b.assert_no_secret_left(&ui);
    // A strip file that can't be written is told of all the same.
    fs::create_dir(b.t.app.session.path("strip")).unwrap();
    let (go, ui) = b.report(&[Press("OK")]);
    assert_eq!((go, ui.text(FAILED).starts_with(s::REPORT_NO_STRIP)), (None, true));
}

#[test]
fn leaving_any_screen_leads_there_with_nothing_left_behind() {
    // autorewritten
    let fails = |b: &Bench| b.fails("bko-holt", "report-bug: no\n");
    let works = |_: &Bench| {};
    // (The screen, what is set up for it, the way there.)
    type Screen<'a> = (&'a str, &'a dyn Fn(&Bench), &'a [Do]);
    let screens: [Screen; 8] = [
        (MAKING, &works, &[]),
        (MAKING, &|b| b.says("bko-holt", Says::Hangs), &[]),
        (FAILED, &fails, &[Run]),
        (RAW, &fails, &[Run, Press("Raw output")]),
        (SAVED, &works, &[Run]),
        (VIEW, &works, &[Run, Press("View it")]),
        (ASK_YES, &works, &[Run, Press("Advanced")]),
        (MAKING, &works, &[Run, Press("Advanced"), Type("yes")]),
    ];
    for (title, set_up, way) in screens {
        for (leave, want) in LEAVES {
            let mut b = bench();
            set_up(&b);
            let (go, ui) = b.report(&[way, &[leave]].concat());
            assert_eq!(go, Some(want), "{title} {leave:?}");
            assert_eq!(ui.titles.last().unwrap(), title);
            b.assert_no_secret_left(&ui);
        }
    }
    // Back while it is made: the step before, not the screen that asked.
    let mut b = bench();
    b.says("bko-holt", Says::Hangs);
    let (go, ui) = b.report(&[Do::Esc]);
    assert_eq!((go, b.log.borrow().killed), (Some(Go::Back), 1), "still running");
    b.assert_no_secret_left(&ui);
}

// ---- A report that isn't made ----

#[test]
fn a_report_that_fails_says_so_and_shows_what_was_said() {
    // autorewritten
    let ends = |code, text: &str| Says::Ends(Output { code, stderr: text.into(), ..Output::default() });
    // A failure; killed by a signal; and exit 0 with no report written.
    for says in [ends(Some(1), "dump: it broke\n"), ends(None, "dump: it broke\n"), ends(Some(0), "dump: it broke\n")] {
        let mut b = bench();
        b.says("bko-holt", says);
        let (go, ui) = b.report(&[Run, Press("Raw output"), Press("Back"), Press("OK")]);
        assert_eq!(go, None);
        assert_eq!(ui.titles, [MAKING, FAILED, RAW, FAILED]);
        assert_eq!(ui.text(FAILED), s::REPORT_FAILED);
        assert_eq!(labels(&ui.message(FAILED).buttons), [("OK", None), ("Raw output", Some('o'))]);
        assert!(ui.views[0].lines.iter().any(|l| l.as_str().contains("dump: it broke")), "{:?}", ui.views);
        assert!(b.lines("mount").is_empty(), "nothing to save");
        b.assert_no_secret_left(&ui);
    }
    // A file it left behind isn't taken for a report when it failed.
    let mut b = bench();
    fs::DirBuilder::new().mode(0o700).create(b.base("reports")).unwrap();
    fs::write(b.base("reports").join(NAME), b"half a rep").unwrap();
    b.fails("bko-holt", "no\n");
    let (go, ui) = b.report(&[Run, Do::Esc]);
    assert_eq!((go, ui.titles.last().map(String::as_str)), (None, Some(FAILED)));
}

#[test]
fn a_reports_folder_others_can_read_gets_no_report() {
    // autorewritten
    for (todo, want) in [(Press("OK"), None), (Do::Esc, Some(Go::Back)), (Do::Shell, Some(Go::Shell))] {
        let mut b = bench();
        let dir = b.base("reports");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let (go, ui) = b.report(&[todo]);
        assert_eq!(go, want);
        assert_eq!(ui.titles, [FAILED]);
        assert!(ui.text(FAILED).contains("can be read by others"), "{}", ui.text(FAILED));
        assert!(b.log.borrow().started.is_empty());
    }
    let mut b = bench();
    b.report(&[Run, Press("OK")]);
    assert_eq!(mode(&b.base("reports")), Some(0o700));
}

// ---- Report saved, View it ----

#[test]
fn report_saved_and_its_buttons() {
    // autorewritten
    let mut b = bench();
    let (go, ui) = b.report(&[Run, Press("View it"), Press("Back"), Press("View it"), Do::Esc, Do::Esc]);
    assert_eq!(go, None);
    assert_eq!(ui.titles, [MAKING, SAVED, VIEW, SAVED, VIEW, SAVED]);
    assert_eq!(ui.gauges[0].text.as_str(), s::MAKING_REPORT);
    assert_eq!(ui.text(SAVED), format!("{}\n\n{}\n\n{}", s::report_on_stick(REPORT_REL), s::REPORT_GITHUB, s::REPORT_REDACTED));
    // Advanced has no letter: never pressed by a stray key.
    assert_eq!(labels(&ui.message(SAVED).buttons), [("OK", None), ("View it", Some('v')), ("Advanced", None)]);
    assert_eq!(labels(&ui.views[0].buttons), [("Close", None), ("Back", None)]);
    assert!(ui.views[0].lines.iter().map(Clean::as_str).eq(["a redacted report", "host-1"]), "{:?}", ui.views[0].lines);
}

#[test]
fn a_report_in_ram_only_offers_the_shell() {
    let mut b = bench();
    b.fails("mount", "mount: no\n");
    let (go, ui) = b.report(&[Run, Press("Shell")]);
    assert_eq!(go, Some(Go::Shell));
    let ram = b.base("reports").join(NAME);
    assert_eq!(ui.text(SAVED), format!("{}\n{}\n\n{}\n\n{}", s::report_in_ram(&ram.display().to_string()), s::report_why_ram("mount: no"), s::REPORT_GITHUB, s::REPORT_REDACTED));
    assert_eq!(labels(&ui.message(SAVED).buttons), [("OK", None), ("View it", Some('v')), ("Advanced", None), ("Shell", Some('s'))]);
    assert!(ram.is_file());
}

#[test]
fn view_it_shows_clean_lines_and_not_too_many() {
    let mut b = bench();
    let long: String = (0..20_001).map(|i| format!("line {i}\n")).collect();
    b.says("bko-holt", Says::Writes([b"\x1b[31mred \xff\n".as_slice(), long.as_bytes()].concat()));
    let (_, ui) = b.report(&[Run, Press("View it"), Press("Back"), Press("OK")]);
    let lines = &ui.views[0].lines;
    assert_eq!((lines.len(), lines[0].as_str(), lines[19_999].as_str()), (20_000, "?[31mred ?", "line 19998"));
}

#[test]
fn view_it_shows_nothing_of_a_report_over_its_cap() {
    for (len, lines) in [(report::VIEW_MAX, 1), (report::VIEW_MAX + 1, 0)] {
        let mut b = bench();
        b.says("bko-holt", Says::Writes(vec![b'x'; len]));
        let (go, ui) = b.report(&[Run, Press("View it"), Press("Back"), Press("OK")]);
        assert_eq!(go, None);
        assert_eq!(ui.views[0].lines.len(), lines, "{len} bytes");
    }
}

// ---- Advanced ----

#[test]
fn nothing_but_a_typed_yes_makes_an_unredacted_report() {
    // autorewritten
    let mut b = bench();
    let (go, ui) = b.report(&[Run, Press("Advanced"), Type("no"), Type("ye"), Type(""), Press("Back"), Press("Advanced"), Do::Esc, Press("OK")]);
    assert_eq!(go, None);
    assert_eq!(ui.titles, [MAKING, SAVED, ASK_YES, ASK_YES, ASK_YES, ASK_YES, SAVED, ASK_YES, SAVED]);
    assert!(b.lines("--no-redact").is_empty());
    assert_eq!(b.on_stick(), [NAME]);
    let fields: Vec<(&str, Option<&str>)> = ui.inputs.iter().map(|d| (d.value.as_str(), d.notice.as_ref().map(Clean::as_str))).collect();
    let again = Some(s::TYPE_YES_FIRST);
    assert_eq!(fields, [("", None), ("no", again), ("ye", again), ("", again), ("", None)]);
    let d = &ui.inputs[0];
    assert_eq!(d.text.as_str(), format!("{}\n\n{}", s::ADVANCED_TEXT, s::ADVANCED_WARN));
    assert_eq!((d.max, d.label.as_ref().map(|(l, w)| (l.as_str(), *w))), (3, Some((s::TYPE_YES, 5))));
    assert_eq!(labels(&d.buttons), [("Make it", None), ("Back", None)]);
    // Plain mode says how to go back, too.
    let mut ui = Hands { todo: [Run, Press("Advanced"), Do::Quit].into(), ..Hands::default() };
    assert_eq!(bench().t.app.report(&mut ui), Some(Go::Quit));
    assert_eq!(ui.inputs[0].text.as_str(), format!("{}\n\n{}\n\n{}", s::ADVANCED_TEXT, s::ADVANCED_WARN, s::ADVANCED_PLAIN));
}

#[test]
fn the_twin_is_made_beside_the_first_with_no_strip_file() {
    // autorewritten
    for yes in ["yes", "YES", "Yes", " yes "] {
        let mut b = bench();
        b.t.app.attach = vec!["/run/x/events".into()];
        let (go, ui) = b.report(&[Run, Press("Advanced"), Type(yes), Run, Press("View it"), Press("Back"), Press("OK")]);
        assert_eq!(go, None);
        let (ram, strip) = (b.base("reports"), b.t.app.session.path("strip"));
        assert_eq!(
            b.lines("report-bug"),
            [
                format!("/fake/bin/bko-holt report-bug --output {} --strip-file {} --attach /run/x/events", ram.join(NAME).display(), strip.display()),
                format!("/fake/bin/bko-holt report-bug --output {} --no-redact --attach /run/x/events", ram.join(TWIN).display()),
            ]
        );
        for r in b.log.borrow().started.iter().filter(|r| r.line.contains("--no-redact")) {
            assert!(r.strip.is_none());
            assert_eq!(r.timeout_ms, report::REPORT_MS);
        }
        assert_eq!(b.on_stick(), [TWIN, NAME]);
        assert_eq!(ui.text(SAVED), format!("{}\n\n{}", s::report_both(REPORT_REL, &format!("backotter/reports/{TWIN}")), s::REPORT_PRIVATE));
        assert_eq!(labels(&ui.message(SAVED).buttons), [("OK", None), ("View it", Some('v'))]);
        // View it is still the redacted one.
        assert_eq!(ui.views[0].lines[0].as_str(), "a redacted report");
        b.assert_no_secret_left(&ui);
    }
}

#[test]
fn a_twin_that_fails_can_be_asked_for_again() {
    let mut b = bench();
    b.says("bko-holt", Says::Writes(b"the first\n".to_vec()));
    b.fails("bko-holt", "no\n");
    let (go, ui) = b.report(&[Run, Press("Advanced"), Type("yes"), Run, Press("OK"), Press("Advanced"), Type("yes"), Run, Press("OK")]);
    assert_eq!(go, None);
    assert_eq!(ui.titles, [MAKING, SAVED, ASK_YES, MAKING, FAILED, SAVED, ASK_YES, MAKING, SAVED]);
    assert_eq!(ui.messages[2].text, ui.messages[0].text, "as if it hadn't been asked for");
    assert_eq!(b.on_stick(), [TWIN, NAME]);
}

#[test]
fn a_twin_saved_or_not_beside_a_first_saved_or_not() {
    // autorewritten
    // The twin's name is taken on the stick: it alone stays in RAM.
    let mut b = bench();
    reports_on_stick(&b.t, &[TWIN]);
    let (_, ui) = b.report(&[Run, Press("Advanced"), Type("yes"), Run, Press("OK")]);
    let ram = b.base("reports");
    let text = ui.text(SAVED);
    assert!(text.starts_with(&s::report_both(REPORT_REL, &ram.join(TWIN).display().to_string())) && text.contains(&s::report_in_ram(&ram.display().to_string())), "{text}");
    assert_eq!(labels(&ui.message(SAVED).buttons), [("OK", None), ("View it", Some('v')), ("Shell", Some('s'))]);
    // The first's name is taken: the twin is saved, and what its save
    // removed is said.
    let mut b = bench();
    let old: Vec<String> = (1..=5).map(|d| format!("bko-report-202611{d:02}-090000.txt")).collect();
    reports_on_stick(&b.t, &old.iter().map(String::as_str).chain([NAME]).collect::<Vec<_>>());
    let (_, ui) = b.report(&[Run, Press("Advanced"), Type("yes"), Run, Press("OK")]);
    let text = ui.text(SAVED);
    assert!(!ui.messages[0].text.as_str().contains(&s::reports_removed(1)) && text.contains(&s::reports_removed(1)), "{text}");
    assert!(text.starts_with(&s::report_both(&b.base("reports").join(NAME).display().to_string(), &format!("backotter/reports/{TWIN}"))), "{text}");
    assert_eq!(labels(&ui.message(SAVED).buttons).last(), Some(&("Shell", Some('s'))));
    // Both saved: what the first's save removed is still said.
    let mut b = bench();
    reports_on_stick(&b.t, &old.iter().map(String::as_str).collect::<Vec<_>>());
    let (_, ui) = b.report(&[Run, Press("Advanced"), Type("yes"), Run, Press("OK")]);
    assert!(ui.messages.len() == 2 && ui.messages.iter().all(|m| m.text.as_str().contains(&s::reports_removed(1))), "{:?}", ui.messages);
}

#[test]
fn the_firsts_clock_words_stay_when_the_twins_save_has_none() {
    // autorewritten
    let mut b = bench();
    let future = "bko-report-20990101-000000.txt";
    let there = reports_on_stick(&b.t, &[future]).join(future);
    b.says("bko-holt", Says::Writes(b"the first\n".to_vec()));
    // Copied off before the twin's save.
    b.says("bko-holt", Says::After(Box::new(move || fs::remove_file(there).unwrap())));
    let (_, ui) = b.report(&[Run, Press("Advanced"), Type("yes"), Run, Press("OK")]);
    let clock = s::reports_clock("2026-11-23 14:26:30", "2099-01-01 00:00:00");
    assert_eq!(ui.messages.len(), 2);
    for m in &ui.messages {
        assert!(m.text.as_str().contains(&clock), "{}", m.text.as_str());
    }
}

// ---- The save ----

#[test]
fn the_partition_is_mounted_for_the_save_only() {
    // autorewritten
    let mut b = bench();
    let f = b.file("the report");
    // A restore log's folder: the fake leaves nothing of it at `mnt`.
    let rel = "backotter/machines/m1/restore-logs";
    assert_eq!(b.t.app.save_to_stick_dir(&f, rel, None), Ok((format!("{rel}/{NAME}"), report::Pruned::default())));
    let mnt = b.t.app.session.path("mnt");
    let (mount, umount) = report::mount_argv(Os::Linux, "/dev/sdc3", &mnt);
    assert_eq!(b.lines("mount"), [format!("/fake/bin/{}", mount.join(" ")), format!("/fake/bin/{}", umount.join(" "))]);
    for r in &b.log.borrow().started {
        assert_eq!((r.mnt, r.timeout_ms), (Some(0o700), 60_000), "{}", r.line);
    }
    assert!(!mnt.exists(), "the mount point is still there");
    assert_eq!(fs::read_to_string(b.base("stick").join(rel).join(NAME)).unwrap(), "the report");
    assert!(f.is_file(), "a copy, not a move");
}

#[test]
fn the_room_is_asked_of_the_mount_point_once_mounted() {
    let mut b = bench();
    let f = b.file("x");
    b.t.app.save_to_stick(&f).unwrap();
    assert_eq!(b.log.borrow().rooms, [(b.t.app.session.path("mnt"), 1)]);
}

#[test]
fn restore_logs_are_pruned_only_when_asked_and_need_no_room() {
    // autorewritten
    let rel = "backotter/machines/m1/restore-logs";
    let logs: Vec<String> = (1..=4).map(|d| format!("202611{d:02}T090000Z.log.gz")).collect();
    for (keep, left) in [(None, 5), (Some(3), 3)] {
        let mut b = bench();
        // Too little for a report.
        b.t.seen.borrow_mut().room = Some((1, 4096));
        let dir = b.t.app.session.path("mnt").join(rel);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).unwrap();
        logs.iter().for_each(|l| fs::write(dir.join(l), b"old").unwrap());
        let new = b.base("20261123T142630Z.log.gz");
        fs::write(&new, b"new").unwrap();
        let (_, pruned) = b.t.app.save_to_stick_dir(&new, rel, keep).unwrap();
        assert_eq!((pruned.removed, pruned.clock), (5 - left, None));
        assert_eq!(fs::read_dir(b.base("stick").join(rel)).unwrap().count(), left);
    }
}

#[test]
fn a_save_that_fails_says_why_and_still_unmounts() {
    // autorewritten
    let taken = |b: &Bench| {
        reports_on_stick(&b.t, &[NAME]);
    };
    let nothing = |_: &Bench| {};
    let mount = |b: &Bench| b.fails("mount", "mount: bad\nmount: worse\n");
    let umount = |b: &Bench| b.fails("umount", "umount: busy\n");
    let both = |b: &Bench| {
        taken(b);
        umount(b);
    };
    // (Set up, why, how many mounts and unmounts are run.)
    type Case<'a> = (&'a dyn Fn(&Bench), Option<&'a str>, usize);
    let cases: [Case; 5] = [
        (&nothing, None, 2),
        (&mount, Some("mount: bad"), 1),
        (&umount, Some("umount: busy"), 2),
        (&taken, Some("File exists"), 2),
        // The copy's reason, not the unmount's.
        (&both, Some("File exists"), 2),
    ];
    for (set_up, why, runs) in cases {
        let mut b = bench();
        set_up(&b);
        let f = b.file("new");
        let r = b.t.app.save_to_stick(&f);
        match why {
            None => assert_eq!(r, Ok((REPORT_REL.to_string(), report::Pruned::default()))),
            Some(w) => assert!(r.as_ref().is_err_and(|e| e.starts_with(w)), "{r:?}"),
        }
        assert_eq!(b.lines("mount").len(), runs, "{why:?}");
        assert!(!b.base("pending").exists(), "the stick is in: nothing waits for it");
    }
    // The one there is as it was.
    let mut b = bench();
    let dir = reports_on_stick(&b.t, &[NAME]);
    let f = b.file("new");
    b.t.app.save_to_stick(&f).unwrap_err();
    assert_eq!(fs::read_to_string(dir.join(NAME)).unwrap(), "an older report\n");
}

#[test]
fn a_program_that_isnt_here_or_says_nothing() {
    let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let mut b = bench();
    assert_eq!(report::run_argv(&mut b.t.app, &argv(&["mount_msdosfs", "/dev/da0s3"])), Err("mount_msdosfs isn't here".to_string()));
    assert_eq!(report::run_argv(&mut b.t.app, &argv(&["umount", "/x"])), Ok(()));
    for (code, stderr, want) in [(Some(1), "", "it failed"), (None, "killed\n", "killed"), (Some(1), "a\x1bb\nc\n", "a?b")] {
        b.says("umount", Says::Ends(Output { code, stderr: stderr.into(), ..Output::default() }));
        assert_eq!(report::run_argv(&mut b.t.app, &argv(&["umount", "/x"])), Err(want.to_string()));
    }
}

#[test]
fn with_no_plain_partition_nothing_is_mounted() {
    // autorewritten
    for dev in [None, Some("/dev/../etc/x"), Some("LABEL=BACKOTTER")] {
        let mut b = bench();
        b.t.app.stick.as_mut().unwrap().dev = dev.map(str::to_string);
        let f = b.file("x");
        assert_eq!(b.t.app.save_to_stick(&f).unwrap_err(), "this stick has no BACKOTTER partition here");
        assert!(b.log.borrow().started.is_empty());
        assert!(!b.base("pending").exists());
    }
    let mut b = bench();
    b.t.app.stick = None;
    let f = b.file("x");
    assert_eq!(b.t.app.save_to_stick(&f).unwrap_err(), "this stick has no BACKOTTER partition here");
}

// ---- The stick gone ----

/// The app of a system run from RAM (its copy made at boot is there), the
/// partition read at start gone.
fn pulled() -> Bench {
    let b = bench();
    b.t.seen.borrow_mut().exists.push(sys::RAM_COPY_SOURCE.into());
    b
}

#[test]
fn with_the_stick_pulled_a_private_copy_waits_for_it() {
    // autorewritten
    let mut b = pulled();
    b.t.app.watch.last = Some(1);
    let (go, ui) = b.report(&[Run, Press("Shell")]);
    assert_eq!(go, Some(Go::Shell));
    let copy = b.base("pending").join(REPORT_REL);
    assert!(ui.text(SAVED).contains(&s::report_why_ram(&s::stick_gone_pending(&copy.display().to_string()))), "{}", ui.text(SAVED));
    assert_eq!(fs::read_to_string(&copy).unwrap(), "a redacted report\nhost-1\n");
    assert_eq!(mode(&copy), Some(0o600));
    for d in ["pending", "pending/backotter", "pending/backotter/reports"] {
        assert_eq!(mode(&b.base(d)), Some(0o700), "{d}");
    }
    assert!(b.lines("mount").is_empty());
    assert_eq!(b.t.app.watch.last, None, "looked for again before the next screen");
    b.assert_no_secret_left(&ui);
}

#[test]
fn a_copy_that_cant_wait_isnt_promised() {
    // autorewritten
    // The pending folder can be read by others; a path that leaves it.
    let mut b = pulled();
    let f = b.file("x");
    fs::create_dir(b.base("pending")).unwrap();
    fs::set_permissions(b.base("pending"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(b.t.app.save_to_stick(&f).unwrap_err(), s::STICK_GONE);
    assert!(fs::read_dir(b.base("pending")).unwrap().next().is_none());
    for rel in ["../out", "backotter/../../out", "/out", "backotter//logs", "./out"] {
        let mut b = pulled();
        let f = b.file("x");
        assert_eq!(b.t.app.save_to_stick_dir(&f, rel, None).unwrap_err(), s::STICK_GONE, "{rel}");
        assert!(!b.base("out").exists() && pending::waiting(&b.base("pending")).is_empty(), "{rel}");
    }
}

#[test]
fn when_the_stick_is_gone() {
    // autorewritten
    let id = |serial: &str, labels: &[&str]| pending::FatId { serial: serial.into(), labels: labels.iter().map(|l| l.to_string()).collect() };
    let at_start = || id("3F2A-9C71", &["BACKOTTER"]);
    let dev = || PathBuf::from("/dev/sdc3");
    // (What the app read at start and what is there now, whether the
    // stick is gone.)
    let is_gone = |set_up: &dyn Fn(&mut App, &mut Seen)| {
        let mut b = bench();
        set_up(&mut b.t.app, &mut b.t.seen.borrow_mut());
        let f = b.file("x");
        let r = b.t.app.save_to_stick(&f);
        let waits = r.as_ref().is_err_and(|e| e.starts_with(s::STICK_GONE));
        assert_eq!(waits, b.lines("mount").is_empty() && !pending::waiting(&b.base("pending")).is_empty(), "{r:?}");
        waits
    };
    let partition = |app: &mut App, seen: &mut Seen, now: Option<pending::FatId>| {
        app.stick.as_mut().unwrap().fat_id = Some(at_start());
        seen.exists.push(dev());
        seen.parts = now.into_iter().map(|id| (dev(), id)).collect();
    };
    // Read from the copy made at boot, on any system.
    for os in [Os::Linux, Os::FreeBsd] {
        assert!(is_gone(&|app, _| {
            app.wh.os = os;
            app.stick.as_mut().unwrap().from_ram_copy = true;
        }));
    }
    // Its partition gone, with that copy and without it.
    assert!(is_gone(&|_, seen| seen.exists.push(sys::RAM_COPY_SOURCE.into())));
    assert!(!is_gone(&|_, _| {}));
    // Its partition there: the same one, with the copy there too.
    assert!(!is_gone(&|_, seen| seen.exists.extend([dev(), sys::RAM_COPY_SOURCE.into()])));
    // By its serial and either label, case aside; both are needed.
    assert!(!is_gone(&|app, seen| partition(app, seen, Some(id("3f2a-9c71", &["OTHER", "backotter"])))));
    assert!(is_gone(&|app, seen| partition(app, seen, Some(id("3F2A-9C71", &["DATA"])))));
    assert!(is_gone(&|app, seen| partition(app, seen, Some(id("0123-4567", &["BACKOTTER"])))));
    assert!(is_gone(&|app, seen| partition(app, seen, None)));
    // One not read at start isn't checked.
    assert!(!is_gone(&|app, seen| {
        partition(app, seen, Some(id("0123-4567", &["DATA"])));
        app.stick.as_mut().unwrap().fat_id = None;
    }));
}

#[test]
fn no_other_system_looks_for_a_pulled_stick() {
    // autorewritten
    // As Linux would call it gone, twice over: FreeBSD mounts all the same.
    let mut b = bench_with(false, |f| f.tools.push("mount_msdosfs"));
    b.t.app.wh.os = Os::FreeBsd;
    b.t.app.stick.as_mut().unwrap().fat_id = Some(the_stick("3F2A-9C71"));
    b.t.seen.borrow_mut().exists.push(sys::RAM_COPY_SOURCE.into());
    b.says("mount_msdosfs", Says::Ends(ok(Vec::new())));
    let f = b.file("x");
    assert_eq!(b.t.app.save_to_stick(&f).unwrap().0, REPORT_REL);
    b.t.seen.borrow_mut().exists.push("/dev/sdc3".into());
    b.fails("mount_msdosfs", "mount_msdosfs: no\n");
    assert_eq!(b.t.app.save_to_stick(&f).unwrap_err(), "mount_msdosfs: no");
}

#[test]
fn a_dry_run_leaves_nothing_waiting_either() {
    let version = api_with(&[], &[], true);
    let mut b = bench_with(true, |f| f.version = Some(version));
    b.t.app.stick.as_mut().unwrap().from_ram_copy = true;
    let f = b.file("x");
    assert_eq!(b.t.app.save_to_stick(&f).unwrap_err(), s::REPORT_DRY_RUN);
    assert_eq!(b.t.app.save_to_stick_dir(&f, "backotter/machines/m1", Some(1)).unwrap_err(), s::REPORT_DRY_RUN);
    assert!(b.log.borrow().started.is_empty());
    assert!(!b.base("pending").exists());
}
