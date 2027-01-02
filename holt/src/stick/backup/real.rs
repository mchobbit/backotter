//! `Pc` on `FreeBSD`'s rescue stick.

use super::{End, LOG, Opts, Pc, R, Ran, Said, Show, Stick, archive, room, run, screen};
use crate::json::Value;
use crate::other::Family;
use crate::source::host::{Host, RealHost};
use crate::source::{self, freebsd};
use crate::stick::slice4::{self, BootStick, Free, Plan};
use crate::sys::{self, Sys};
use crate::tty::{self, Quiet};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Our own folder in memory: /var is (freebsd/build.sh).  It holds the
/// password, mode 0600, and goes at the end; a killed run's at the next start.
const WORK: &str = "/var/run/bko-holt/stick-backup";
const LOCK: &str = "/var/run/bko-holt/stick-backup.lock";
const RUSTIC: &str = "/usr/local/bin/rustic-bko";
/// The most of a command's output kept in memory.
const MOST: usize = 64 << 20;

struct Real {
    sys: Sys,
    host: RealHost,
    /// `WORK`, `LOG` and `RUSTIC`.
    work: PathBuf,
    log_file: PathBuf,
    rustic: PathBuf,
    log: String,
    plan: Option<Plan>,
    store: Option<slice4::Store>,
    /// The stick's name, once it is written to.
    disk: Option<String>,
    /// The source may be open.
    source: bool,
    /// When `progress` last said something.
    told: Option<Instant>,
    /// Names with a blank in them.
    whole: Vec<String>,
    /// What is typed doesn't show.
    quiet: Option<Quiet>,
    /// The stick's disk, open for reading since before it was let go.
    held: Option<std::fs::File>,
    /// The screen says that the stick is asked again.
    asked_again: bool,
}

pub(super) fn main(o: &Opts) -> u8 {
    let no = |why: &str| {
        eprintln!("bko-stick-backup: {why}");
        2
    };
    if Family::current() != Some(Family::FreeBsd) {
        return no("this is for the FreeBSD rescue stick only");
    }
    if sys::euid() != 0 {
        return no("run it as root");
    }
    let mut pc = Real::new(WORK.into(), LOG.into(), RUSTIC.into());
    let kept = stay_in_memory();
    if let Err(e) = pc.host.mkdir(freebsd::RUN_DIR) {
        return no(&format!("{}: {e}", freebsd::RUN_DIR));
    }
    // N9.  (The commands it runs hold the lock too: while one of a killed
    // run's still works, a new run doesn't start.  Most end with it.)
    let lock = match pc.host.lock(LOCK) {
        Ok(Some(l)) => l,
        Ok(None) => {
            return no("another backup to the stick is running: wait for it, or stop it");
        }
        Err(e) => return no(&e),
    };
    let mut o = o.clone();
    if crate::load::jsonout::no_commit().is_some() {
        o.dry = true;
    }
    let held = sys::HeldSignals::hold_keys();
    let _ = std::fs::remove_file(LOG);
    if let Err(e) = kept {
        pc.log(&format!("this program can't be kept in memory: {e}"));
    }
    let end = run(&mut pc, &o);
    pc.forget();
    if let Err(e) = slice4::put_away(&pc.sys) {
        eprintln!("bko-stick-backup: {e}");
    }
    drop(held);
    drop(lock);
    if o.poweroff && matches!(end, End::Pass | End::Partial) {
        let _ = Command::new("/sbin/shutdown").args(["-p", "now"]).status();
    }
    end.code()
}

/// A new file P of our own, mode 0600.
fn private(p: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)
}

/// The rows and columns of the terminal at standard output, as it says them.
fn window() -> Option<(usize, usize)> {
    #[repr(C)]
    #[derive(Default)]
    struct WinSize {
        row: u16,
        col: u16,
        x: u16,
        y: u16,
    }
    #[cfg(target_os = "linux")]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;
    /// sys/ttycom.h: `_IOR('t', 104, struct winsize)`.
    #[cfg(not(target_os = "linux"))]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
    unsafe extern "C" {
        fn ioctl(fd: i32, what: std::ffi::c_ulong, ...) -> i32;
    }
    let mut w = WinSize::default();
    // SAFETY: W is a winsize, and lives through the call.
    let r = unsafe { ioctl(1, TIOCGWINSZ, &raw mut w) };
    (r == 0).then(|| (w.row.into(), w.col.into()))
}

/// The terminal's width.
fn cols() -> usize {
    let cols = window().map_or(0, |(_, cols)| cols);
    if cols < 20 { screen::COLS } else { cols }
}

/// Whether standard input has something to read, or its end, within WAIT.
fn readable(wait: Duration) -> bool {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    #[cfg(target_os = "linux")]
    type Count = std::os::raw::c_ulong;
    #[cfg(not(target_os = "linux"))]
    type Count = std::os::raw::c_uint;
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, n: Count, timeout: i32) -> i32;
    }
    let mut p = PollFd {
        fd: 0,
        events: 1, // POLLIN
        revents: 0,
    };
    // SAFETY: P is one pollfd, and lives through the call.
    let n = unsafe {
        poll(
            &raw mut p,
            1,
            i32::try_from(wait.as_millis()).unwrap_or(1000),
        )
    };
    n > 0
}

/// A line of standard input, without its end; None at the end of it, or once
/// STOP says so.
fn line(stop: impl Fn() -> bool) -> Option<Vec<u8>> {
    use std::os::fd::FromRawFd;
    // SAFETY: standard input stays open, and ManuallyDrop never closes it.
    let f = unsafe { std::fs::File::from_raw_fd(0) };
    let mut f = std::mem::ManuallyDrop::new(f);
    let mut out = Vec::new();
    loop {
        if stop() {
            return None;
        }
        if !readable(Duration::from_millis(200)) {
            continue;
        }
        let mut b = [0u8];
        match f.read(&mut b) {
            Ok(1) if b[0] == b'\n' => break,
            Ok(1) => out.push(b[0]),
            Ok(_) if out.is_empty() => return None,
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(out)
}

/// The password typed as B; an error when it isn't UTF-8.
fn secret(b: Vec<u8>) -> R<String> {
    String::from_utf8(b).map_err(|_| "the password typed isn't UTF-8 text, and rustic-bko can't take it.  Set the terminal to UTF-8, or type it with other characters".into())
}

/// The name of standard input's terminal.
fn tty_name() -> Option<String> {
    unsafe extern "C" {
        fn ttyname_r(fd: i32, buf: *mut std::ffi::c_char, len: usize) -> i32;
    }
    let mut b = [0u8; 128];
    // SAFETY: B lives through the call, which writes at most its length, a NUL
    // at the end of it.
    let r = unsafe { ttyname_r(0, b.as_mut_ptr().cast(), b.len()) };
    let c = std::ffi::CStr::from_bytes_until_nul(&b).ok()?;
    (r == 0).then(|| c.to_string_lossy().into_owned())
}

/// Whether the terminal NAME is one of the PC's own screen and keyboard:
/// elsewhere (a serial line) the far end sends the characters.
fn is_console(name: &str) -> bool {
    name.strip_prefix("/dev/ttyv")
        .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether the disk that F was opened on is gone, though another one may have
/// its name by now, or the same one that was put back.
fn gone(f: &std::fs::File) -> bool {
    use std::os::unix::fs::FileExt;
    const ENXIO: i32 = 6;
    let read = f.read_at(&mut [0; 4096], 0);
    read.is_err_and(|e| e.raw_os_error() == Some(ENXIO))
}

/// What a SCSI disk (a USB stick is one) says to one SYNCHRONIZE CACHE, from
/// `camcontrol cmd -v`'s exit status and words: "SCSI sense: [Deferred error:
/// ]MEDIUM ERROR asc:c,0 (Write error)".
fn said(ran: Option<(i32, String)>) -> Said {
    let text = match ran {
        Some((0, _)) => return Said::Done,
        Some((_, text)) => text,
        None => return Said::Passing("no answer".into()),
    };
    let after = |what: &str| {
        text.lines()
            .rev()
            .find_map(|l| Some(l.split_once(what)?.1.trim()))
    };
    let Some(sense) = after("SCSI sense: ") else {
        // (The bus, or the stick is busy.)
        let why = after("SCSI status: ").or_else(|| after("CAM status: "));
        return Said::Passing(why.map_or("no answer".into(), |s| format!("an error ({s})")));
    };
    // (Of an earlier command: what that one wrote is lost.)
    let now = sense.strip_prefix("Deferred error: ");
    let deferred = now.is_some();
    let sense = now.unwrap_or(sense);
    let key = sense.split_once(" asc:").map_or(sense, |(k, _)| k);
    let what = match key {
        "NOT READY" => "not ready",
        "MEDIUM ERROR" => "medium error",
        "HARDWARE ERROR" => "hardware error",
        "UNIT ATTENTION" => WAS_RESET,
        "ABORTED COMMAND" => "aborted",
        _ => "an error",
    };
    let detail = sense.replacen(" (", ": ", 1);
    let detail = detail.strip_suffix(')').unwrap_or(&detail);
    let of = if deferred {
        ", of an earlier command"
    } else {
        ""
    };
    let why = format!("{what} ({detail}{of})");
    match key {
        "RECOVERED ERROR" => Said::Done,
        "ILLEGAL REQUEST" if !deferred => Said::NoCommand,
        "NO SENSE" | "NOT READY" | "UNIT ATTENTION" | "ABORTED COMMAND" if !deferred => {
            Said::Passing(why)
        }
        _ => Said::Error(why),
    }
}

/// (Never taken for an answer of it.)
const NO_STICK: &str = "no stick was looked at";
const WAS_RESET: &str = "it was reset";

/// How often a stick is asked, a second apart.
const TRIES: usize = 5;

/// How long a stick may take: seconds for an answer, and seconds after which
/// it isn't asked again (but once, before the writing).
struct Limit(u64, u64);
/// (One that hung before hangs again.)
const FIRST: Limit = Limit(10, 30);
const LATER: Limit = Limit(60, 120);
/// For camcontrol to end by itself, over the time for an answer.
const SPARE: u64 = 30;

impl Limit {
    /// The longest it can take, in minutes: the last question asked just
    /// before the end, or the second one.
    fn minutes(&self) -> u64 {
        let one = self.0 + SPARE;
        (self.1.max(one) + 1 + one).div_ceil(60)
    }

    fn says(&self) -> String {
        format!(
            "Waiting for the stick to answer (up to {} minutes)",
            self.minutes()
        )
    }
}

/// What WORK gives.  TELL, if it takes longer than AFTER.
fn told<T>(after: Duration, tell: impl FnOnce() + Send, work: impl FnOnce() -> T) -> T {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|s| {
        s.spawn(move || {
            if rx.recv_timeout(after) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                tell();
            }
        });
        let r = work();
        drop(tx);
        r
    })
}

/// PC's stick asked (ASK) until it gives a sure answer, `TRIES` times at most,
/// not once it is GONE, and not for long if it hangs.  ODD, `first`'s, is the
/// same again; a reset is asked about once more, and another answer spoils it.
fn flush_scsi<T>(
    pc: &mut T,
    odd: Option<&str>,
    ask: impl Fn(&T) -> Said,
    gone: impl Fn(&T) -> bool,
    unclear: impl Fn(&mut T, &str),
) -> Said {
    let (mut last, mut other, start) = (None, false, Instant::now());
    let mut n = 0;
    loop {
        n += 1;
        let e = match (ask(pc), last) {
            (Said::Passing(e), _) if odd == Some(&e) && !other => return Said::Odd(e),
            (Said::Passing(e), _) => e,
            (Said::Done, Some(e)) => return Said::DoneAfter(e),
            (sure, _) => return sure,
        };
        other |= !e.starts_with(WAS_RESET);
        let end = n == TRIES || gone(pc) || start.elapsed() > Duration::from_secs(LATER.1);
        if end {
            return Said::Passing(e);
        }
        unclear(pc, &e);
        last = Some(e);
    }
}

/// The same before the first write.  The same unclear answer each time, twice
/// at least, may be a good stick's (`Odd`).  A reset is no answer: its own
/// silence may bring one.
fn first<T>(
    pc: &mut T,
    ask: impl Fn(&T) -> Said,
    gone: impl Fn(&T) -> bool,
    unclear: impl Fn(&mut T, &str),
) -> Said {
    let (mut all, start) = (Vec::<String>::new(), Instant::now());
    for n in 1..=TRIES {
        match ask(pc) {
            Said::Passing(e) => all.push(e),
            sure => return sure,
        }
        if n == TRIES || gone(pc) || (n > 1 && start.elapsed() > Duration::from_secs(FIRST.1)) {
            break;
        }
        unclear(pc, &all[n - 1]);
    }
    let last = all[all.len() - 1].clone();
    all.retain(|e| !e.starts_with(WAS_RESET));
    if !gone(pc) && all.len() > 1 && all.iter().all(|e| *e == all[0]) {
        return Said::Odd(all.remove(0));
    }
    Said::Passing(last)
}

/// The slice DEV of a disk that isn't a SCSI one, told by the kernel to write
/// out what it has in its own memory.  Which error may pass isn't told by the
/// kernel, so none is taken to.  It is opened for writing, as the kernel wants for this, and
/// nothing is written to it.
#[cfg(target_os = "freebsd")]
fn flush(dev: &str) -> Said {
    use std::os::fd::AsRawFd;
    /// sys/disk.h: `_IO('d', 135)`.
    const DIOCGFLUSH: std::ffi::c_ulong = 0x2000_6487;
    const EOPNOTSUPP: i32 = 45;
    unsafe extern "C" {
        fn ioctl(fd: i32, what: std::ffi::c_ulong, ...) -> i32;
    }
    let f = match std::fs::OpenOptions::new().write(true).open(dev) {
        Ok(f) => f,
        // (Partition 4 may not be there before the first write.)
        Err(e) => return Said::Passing(e.to_string()),
    };
    // SAFETY: DIOCGFLUSH takes no argument; F is open.
    if unsafe { ioctl(f.as_raw_fd(), DIOCGFLUSH) } == 0 {
        return Said::Done;
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(EOPNOTSUPP) => Said::NoCommand,
        _ => Said::Error(e.to_string()),
    }
}

#[cfg(not(target_os = "freebsd"))]
fn flush(_: &str) -> Said {
    Said::NoCommand
}

/// This program, its libraries too, kept in memory: once the stick it runs
/// from is pulled out, it can still close what it can, and say so.
fn stay_in_memory() -> std::io::Result<()> {
    #[cfg(target_os = "freebsd")]
    {
        const MEMLOCK: i32 = 6;
        unsafe extern "C" {
            fn mlockall(flags: i32) -> i32;
            fn getrlimit(what: i32, limit: *mut [i64; 2]) -> i32;
            fn setrlimit(what: i32, limit: *const [i64; 2]) -> i32;
        }
        let mut was = [0i64; 2];
        // SAFETY: a struct rlimit is two rlim_t of 64 bits, which outlive
        // the calls; mlockall takes no pointer, and 1 is MCL_CURRENT.
        unsafe {
            let had = getrlimit(MEMLOCK, &raw mut was) == 0;
            // (The limit of a console's shell may be 64 KiB.)
            if had {
                setrlimit(MEMLOCK, &[i64::MAX; 2]);
            }
            let err = (mlockall(1) != 0).then(std::io::Error::last_os_error);
            if had {
                setrlimit(MEMLOCK, &raw const was);
            }
            if let Some(e) = err {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// C is killed when this program is: a rustic-bko left alone would go on, and
/// hold the stick and the lock, for hours.  (What it stored stays sound, as
/// after a power cut.)
#[cfg(target_os = "freebsd")]
fn dies_with_us(c: &mut Command) {
    unsafe extern "C" {
        fn procctl(kind: i32, id: i64, cmd: i32, arg: *mut std::ffi::c_void) -> i32;
    }
    const PROC_PDEATHSIG_CTL: i32 = 11;
    // SAFETY: only procctl(2) runs in the child, about itself (P_PID, 0), and
    // it reads one int, which lives through the call.
    unsafe {
        c.pre_exec(|| {
            let mut kill = 9i32;
            let arg = (&raw mut kill).cast();
            match procctl(0, 0, PROC_PDEATHSIG_CTL, arg) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
}

#[cfg(not(target_os = "freebsd"))]
fn dies_with_us(_: &mut Command) {}

impl Real {
    /// Whether the stick is a SCSI disk, as one on USB is.
    fn scsi(&self) -> bool {
        let n = self.disk.as_ref().and_then(|d| d.strip_prefix("da"));
        n.is_some_and(|n| n.parse::<u32>().is_ok())
    }

    /// SYNCHRONIZE CACHE, once.  (The kernel's own flush asks a stick again
    /// that says it lost data, and passes on only the next, good answer.)
    fn sync_cache(&self, secs: u64) -> Said {
        let Some(d) = &self.disk else {
            return Said::Error(NO_STICK.into());
        };
        let t = secs.to_string();
        let a = ["cmd", d, "-v", "-t", &t, "-c", "35 0 0 0 0 0 0 0 0 0"];
        let limit = Duration::from_secs(secs + SPARE);
        said(self.sys.run_said("camcontrol", &a, limit))
    }

    fn flush_other(&self) -> Said {
        (self.disk.as_ref()).map_or(Said::Error(NO_STICK.into()), |d| {
            flush(&format!("/dev/{d}s4"))
        })
    }

    /// F, and a line on the screen when the stick is slow.  (No limit is known
    /// of a disk that the kernel asks.)
    fn waiting(&mut self, limit: &Limit, f: impl FnOnce(&mut Self) -> Said) -> Said {
        let l = if self.scsi() {
            limit.says()
        } else {
            "Waiting for the stick to answer".into()
        };
        let lines = if std::io::stdout().is_terminal() {
            self.folded(&l)
        } else {
            vec![l]
        };
        let tell = move || lines.iter().for_each(|l| println!("{l}"));
        told(Duration::from_secs(3), tell, || f(self))
    }

    fn unclear(&mut self, why: &str) {
        self.log(&format!("the stick gives no clear answer: {why}"));
        if !self.asked_again {
            self.asked_again = true;
            self.say("The stick gives no clear answer yet: asking it again");
        }
        std::thread::sleep(Duration::from_secs(1));
    }

    fn noted(&mut self, said: Said) -> Said {
        self.asked_again = false;
        match &said {
            Said::Done => self.log("the stick has written out its own memory"),
            Said::DoneAfter(e) => self.log(&format!(
                "the stick has written out its own memory, but not at the first try: {e}"
            )),
            Said::NoCommand => self.log("the stick can't be told to write out its own memory"),
            // (One that was just pulled out: the kernel takes a moment until
            // it says so.)
            Said::Error(_) | Said::Passing(_) => {
                for _ in 0..15 {
                    if self.stick_gone() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            Said::Odd(e) => self.log(&format!("the stick can't confirm it: {e}")),
        }
        said
    }

    /// The disk, kept open from before the first unmount: `stick_gone` asks it.
    fn hold_stick(&mut self) {
        if let (None, Some(d)) = (&self.held, &self.disk) {
            self.held = std::fs::File::open(format!("/dev/{d}")).ok();
        }
    }

    /// No core dump of it, or of what it runs, can hold the password.
    fn new(work: PathBuf, log_file: PathBuf, rustic: PathBuf) -> Self {
        sys::no_core_dumps();
        Self {
            sys: Sys::host(),
            host: RealHost {
                log_path: freebsd::LOG.into(),
            },
            work,
            log_file,
            rustic,
            log: String::new(),
            plan: None,
            store: None,
            disk: None,
            source: false,
            told: None,
            whole: Vec::new(),
            quiet: None,
            held: None,
            asked_again: false,
        }
    }

    /// The password gone from memory's file system.
    fn forget(&self) {
        let p = self.work("password");
        if let Ok(m) = std::fs::metadata(&p) {
            let n = usize::try_from(m.len()).unwrap_or(0);
            let f = std::fs::OpenOptions::new().write(true).open(&p);
            let _ = f.and_then(|mut f| f.write_all(&vec![0; n]));
        }
        let _ = std::fs::remove_dir_all(&self.work);
    }

    fn work(&self, name: &str) -> PathBuf {
        self.work.join(name)
    }

    /// Our own folder, new.
    fn tidy_work(&self) -> R<()> {
        self.forget();
        self.host.mkdir(&self.work.to_string_lossy())?;
        let p = self.work("empty.toml");
        std::fs::write(&p, "").map_err(|e| format!("{}: {e}", p.display()))
    }

    /// PROMPT, and the line typed after it; SHOWN: as it is typed.
    fn prompt(&mut self, prompt: &str, shown: bool) -> Option<Vec<u8>> {
        let tty = std::io::stdin().is_terminal();
        let quiet = self.quiet.is_some();
        // (Before the prompt: a password typed at once must not show.)
        if !shown {
            self.quiet(true);
        } else if let Some(q) = &self.quiet {
            q.echo(true);
        }
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let l = line(sys::stop_taken);
        if let Some(q) = &self.quiet {
            q.echo(false);
        }
        self.quiet(quiet);
        if !tty || !shown || l.is_none() {
            println!();
        }
        l
    }
}

impl Pc for Real {
    fn say(&mut self, l: &str) {
        if std::io::stdout().is_terminal() {
            self.folded(l).iter().for_each(|l| println!("{l}"));
        } else {
            println!("{l}");
        }
        self.log(l);
    }

    fn show(&mut self, l: &str) {
        println!("{l}");
    }

    fn folded(&self, l: &str) -> Vec<String> {
        screen::fold(l, cols(), &self.whole)
    }

    fn whole(&mut self, names: Vec<String>) {
        self.whole
            .extend(names.into_iter().filter(|n| n.contains(' ')));
    }

    fn height(&self, l: &str) -> usize {
        screen::height(l, cols())
    }

    fn rows(&self) -> Option<usize> {
        let both = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        window().filter(|_| both).map(|(rows, _)| rows)
    }

    fn drop_typed(&mut self) {
        tty::drop_typed(0);
    }

    fn quiet(&mut self, on: bool) {
        if !on {
            self.quiet = None;
        } else if self.quiet.is_none() {
            // (The stick's menu turned the echo off already, for this only.)
            self.quiet = Quiet::hold(0, std::env::var_os("BKO_ECHO_OFF").is_some());
        }
    }

    fn progress_ends(&mut self, far: Option<archive::Far>) {
        if self.told.take().is_none() {
            return;
        }
        let tty = std::io::stdout().is_terminal();
        match far.map(|f| f.says()) {
            Some(l) if tty => println!("\r{l:<74}"),
            Some(l) => println!("{l}"),
            None if tty => println!(),
            None => {}
        }
    }

    fn progress(&mut self, f: archive::Far) {
        let tty = std::io::stdout().is_terminal();
        let every = Duration::from_secs(if tty { 4 } else { 60 });
        if self.told.is_some_and(|t| t.elapsed() < every) {
            return;
        }
        self.told = Some(Instant::now());
        if tty {
            print!("\r{:<74}", f.says());
            let _ = std::io::stdout().flush();
        } else {
            println!("{}", f.says());
        }
    }

    fn log(&mut self, l: &str) {
        let l = format!("{} {l}\n", crate::timestamp());
        self.log.push_str(&l);
        let f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.log_file);
        let _ = f.and_then(|mut f| f.write_all(l.as_bytes()));
    }

    fn log_text(&self) -> String {
        let open = std::fs::read(freebsd::LOG).unwrap_or_default();
        let open = String::from_utf8_lossy(&open);
        format!("{}\nThe PC's disks, step by step:\n{open}", self.log)
    }

    fn terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn ask(&mut self, prompt: &str) -> Option<String> {
        let a = self.prompt(prompt, true);
        let a = a.map(|b| String::from_utf8_lossy(&b).into_owned());
        self.log(&format!(
            "{prompt}{}",
            a.as_deref().unwrap_or("(no answer)")
        ));
        a
    }

    fn ask_secret(&mut self, prompt: &str) -> R<Option<String>> {
        self.prompt(prompt, false).map(secret).transpose()
    }

    fn on_console(&self) -> bool {
        tty_name().is_some_and(|n| is_console(&n))
    }

    fn stopped(&self) -> Option<&'static str> {
        sys::stop_taken().then(sys::stop_signal_name)
    }

    fn wait(&mut self, secs: u64) {
        std::thread::sleep(Duration::from_secs(secs));
    }

    fn now(&self) -> u64 {
        let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        d.map_or(0, |d| d.as_secs())
    }

    fn tidy(&mut self) -> R<()> {
        for l in slice4::put_away(&self.sys)? {
            self.say(&format!("An earlier run was cut off.  {l}"));
        }
        if self.host.lexists(freebsd::STATE) {
            self.say("An earlier run was cut off, and left this PC's disks open: closing them");
            self.source = true;
            self.close_source()?;
        }
        self.tidy_work()
    }

    fn open_source(&mut self, uncovered: bool) -> R<Value> {
        self.source = true;
        let o = source::open::Opts {
            disks: Vec::new(),
            keys: Vec::new(),
            altroot: source::ALTROOT.into(),
            allow_uncovered: uncovered,
            state_path: freebsd::STATE.into(),
            work: freebsd::WORK.into(),
        };
        let at = |dir: &str| match dir {
            "" => Sys::host(),
            d => Sys::host().with_tree(d),
        };
        let (code, doc) = freebsd::open(&self.host, &o, &at);
        if code == 0 {
            return Ok(doc);
        }
        let of = |k: &str, w: &str| {
            let l = doc.arr_at(&[k]).iter();
            l.filter_map(|r| r.get_str(w).map(str::to_string))
                .collect::<Vec<_>>()
                .join("; ")
        };
        let why = of("refused", "text");
        Err(if why.is_empty() {
            "this PC's disks can't be opened".into()
        } else {
            why
        })
    }

    fn close_source(&mut self) -> R<()> {
        if !std::mem::take(&mut self.source) {
            return Ok(());
        }
        let (code, doc) = source::close(&self.host, freebsd::STATE);
        if code == 0 {
            return Ok(());
        }
        Err(format!(
            "closing this PC's disks: {}",
            doc.get("close_problems").map_or("?".into(), Value::compact)
        ))
    }

    fn tree(&self) -> Sys {
        Sys::host().with_tree(source::ALTROOT)
    }

    fn tree_at(&self) -> String {
        source::ALTROOT.into()
    }

    fn used(&mut self, at: &[String]) -> Option<u64> {
        let mut n = 0u64;
        for m in at {
            let p = format!("{}{}", source::ALTROOT, m.trim_end_matches('/'));
            let (all, free, _) = self.sys.df_usage(&p)?;
            n = n.saturating_add(all.saturating_sub(free));
        }
        Some(n)
    }

    fn root_meta(&mut self) -> R<Value> {
        crate::other::rootmeta::snapshot_root(Path::new(source::ALTROOT))
    }

    fn dump(&mut self, exclude: &[String]) -> R<Value> {
        let r = crate::DumpRequest {
            altroot: Some(source::ALTROOT.into()),
            exclude: exclude.to_vec(),
            keyboard_desktop: true,
            ..Default::default()
        };
        let t = crate::dump_layout(&r)
            .map_err(|e| format!("this PC's disks can't be described: {}", e.message))?;
        crate::json::parse(&t).map_err(|e| format!("the layout: {e}"))
    }

    fn look(&mut self, wipe: bool, flags: &str) -> R<Stick> {
        let p = BootStick::find(&self.sys)
            .and_then(|s| s.look_for(&self.sys, wipe, flags))
            .map_err(|r| r.why)?;
        let s = Stick {
            says: p.says(),
            backups: p.has_backups(),
            new_free: (!p.has_backups()).then(|| p.new_free()),
            image: p.image_id().to_string(),
        };
        self.disk = Some(p.disk_name().to_string());
        self.plan = Some(p);
        Ok(s)
    }

    fn look_at_backups(&mut self) -> R<Free> {
        let p = self.plan.as_ref().ok_or("no stick")?;
        match p.look_at_backups(&self.sys) {
            Ok(Some(f)) => Ok(f),
            Ok(None) => {
                let _ = p.look_ends(&self.sys);
                Err("how much room the stick has can't be told".into())
            }
            Err(e) => Err(e.why),
        }
    }

    fn look_ends(&mut self) -> R<()> {
        let p = self.plan.as_ref().ok_or("no stick")?;
        p.look_ends(&self.sys).map_err(|e| e.why)
    }

    fn carry_out(&mut self) -> R<()> {
        let p = self.plan.take().ok_or("no stick")?;
        let mut said = Vec::new();
        let r = p.carry_out(&self.sys, &mut |l| {
            println!("{l}");
            said.push(l.to_string());
        });
        for l in said {
            self.log(&l);
        }
        self.store = Some(r.map_err(|e| e.why)?);
        Ok(())
    }

    fn take_off(&mut self) -> R<()> {
        self.hold_stick();
        let s = self.store.as_ref().ok_or("the stick isn't open")?;
        s.take_off(&self.sys).map_err(|e| e.why)
    }

    fn put_on(&mut self) -> R<()> {
        let s = self.store.as_ref().ok_or("the stick isn't open")?;
        s.put_on(&self.sys).map_err(|e| e.why)
    }

    fn free(&mut self) -> Option<Free> {
        self.store.as_ref()?.free(&self.sys)
    }

    fn close_stick(&mut self) -> R<()> {
        self.hold_stick();
        match self.store.take() {
            Some(s) => s.close(&self.sys).map_err(|e| e.why),
            None => Ok(()),
        }
    }

    fn read_again(&mut self) -> R<()> {
        let d = self.disk.as_ref().ok_or(NO_STICK)?;
        slice4::read_again(&self.sys, d).map_err(|e| e.why)
    }

    fn read_ends(&mut self) -> R<()> {
        slice4::read_ends(&self.sys).map_err(|e| e.why)
    }

    fn flush(&mut self, odd: Option<&str>) -> Said {
        let done = self.waiting(&LATER, |r| match r.scsi() {
            true => flush_scsi(
                r,
                odd,
                |r| r.sync_cache(LATER.0),
                Real::stick_gone,
                Real::unclear,
            ),
            false => r.flush_other(),
        });
        self.noted(done)
    }

    fn first_flush(&mut self) -> Said {
        let done = self.waiting(&FIRST, |r| match r.scsi() {
            true => first(
                r,
                |r| r.sync_cache(FIRST.0),
                Real::stick_gone,
                Real::unclear,
            ),
            // (Partition 4 may not be there yet, to ask the disk through.)
            false => match r.flush_other() {
                Said::Passing(_) => Said::NoCommand,
                said => said,
            },
        });
        self.noted(done)
    }

    fn stick_gone(&self) -> bool {
        let dev = self.disk.as_ref().map(|d| format!("/dev/{d}"));
        dev.is_some_and(|d| !self.sys.exists(&d)) || self.held.as_ref().is_some_and(gone)
    }

    fn top(&self) -> PathBuf {
        PathBuf::from(slice4::AT)
    }

    fn speed(&mut self) -> R<u64> {
        const N: u64 = 64;
        let p = self.top().join(".bko-speed-test");
        let r = (|| {
            let _ = std::fs::remove_file(&p);
            let mut block = vec![0u8; 1 << 20];
            std::fs::File::open("/dev/random")?.read_exact(&mut block)?;
            let mut f = private(&p)?;
            let start = Instant::now();
            let mut n = 0;
            while n < N && !sys::stop_taken() {
                match f.write_all(&block).and_then(|()| f.sync_data()) {
                    Ok(()) => n += 1,
                    // (Little room: measured by less.)
                    Err(e) if n > 0 && e.kind() == std::io::ErrorKind::StorageFull => break,
                    Err(e) => return Err(e),
                }
            }
            let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            Ok::<u64, std::io::Error>((n << 20) * 1000 / ms.max(1))
        })();
        let _ = std::fs::remove_file(&p);
        r.map_err(|e| match e.kind() {
            std::io::ErrorKind::StorageFull => "the stick is full.  Use a larger stick".into(),
            _ => format!("the stick can't be written to: {e}"),
        })
    }

    fn keep_password(&mut self, p: &str) -> R<()> {
        let at = self.work("password");
        let _ = std::fs::remove_file(&at);
        private(&at)
            .and_then(|mut f| f.write_all(p.as_bytes()))
            .map_err(|e| format!("the password can't be kept in memory: {e}"))
    }

    fn password_of(&mut self, file: &str) -> R<String> {
        let real = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
        let table = self.sys.run("mount", &["-p"]).unwrap_or_default();
        let on = crate::mounts::parse_fstab(&table)
            .into_iter()
            .filter(|m| real.starts_with(&m.file))
            .max_by_key(|m| m.file.len());
        if on.is_none_or(|m| m.vfstype != "tmpfs") {
            return Err(format!(
                "--password-file {file}: it must be in memory (a tmpfs, such as /tmp here), not on a disk"
            ));
        }
        let b = crate::bytes::read_bounded(&real, 4096).map_err(|e| format!("{file}: {e}"))?;
        let t = String::from_utf8(b).map_err(|_| format!("{file}: not UTF-8"))?;
        let t = t.strip_suffix('\n').unwrap_or(&t);
        if t.is_empty() || t.contains('\n') {
            return Err(format!("--password-file {file}: it must hold one line"));
        }
        Ok(t.to_string())
    }

    fn rustic(&mut self, repo: &Path, args: &[String], show: Show<'_>) -> Ran {
        let mut c = Command::new(&self.rustic);
        c.arg("-P")
            .arg(self.work("empty.toml"))
            .args(["--no-cache", "-r"])
            .arg(repo)
            .arg("--password-file")
            .arg(self.work("password"));
        if matches!(show, Show::No | Show::Last) {
            c.arg("--no-progress");
        }
        c.args(args)
            .env_clear()
            .env(
                "PATH",
                "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin",
            )
            .env("LC_ALL", "C.UTF-8")
            .env("HOME", &self.work)
            .env("TMPDIR", &self.work)
            .env("RUSTIC_STRICT_EXIT", "true")
            .process_group(0);
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        self.log(&format!("$ rustic-bko {}", source::shell_words(&words)));
        let ran = self.watched(&mut c, show);
        if ran.code != Some(0) {
            let why = ran.why();
            self.log(&format!("  -> {why}"));
        }
        ran
    }

    fn private(&mut self, name: &str, text: &str) -> R<String> {
        let p = self.work(name);
        let _ = std::fs::remove_file(&p);
        private(&p)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(p.to_string_lossy().into_owned())
    }

    fn read_back(&mut self, repo: &Path, snap: &str, id: &str) -> R<()> {
        let out = self.work("readback.json");
        let _ = std::fs::remove_file(&out);
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut c = Command::new(exe);
        c.arg("snapshot-layout")
            .arg(&out)
            .arg("--repo")
            .arg(repo)
            .arg("--password-file")
            .arg(self.work("password"))
            .args(["--snapshot", snap, "--install-id", id, "--archiver"])
            .arg(&self.rustic)
            .arg("--json")
            .process_group(0);
        let ran = self.watched(&mut c, Show::No);
        let _ = std::fs::remove_file(&out);
        match ran.code {
            Some(0) => Ok(()),
            _ => Err(format!(
                "a restore wouldn't find the disk layout in the backup: {}",
                ran.why()
            )),
        }
    }
}

impl Real {
    /// C run to its end, its output kept; SHOW: its progress on the screen.  A
    /// stop signal goes on to it as SIGINT, and it is waited for: rustic-bko
    /// then ends without a snapshot, and what is stored stays sound.
    fn watched(&mut self, c: &mut Command, show: Show<'_>) -> Ran {
        dies_with_us(c);
        let spawned = c
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                return Ran {
                    err: format!("it can't be run: {e}"),
                    ..Ran::default()
                };
            }
        };
        // (How much there is: 0 until it is counted.  It ends before the
        // PC's disks are closed.)
        let all = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let count = match show {
            Show::Tree(skip) => {
                let (skip, all, stop) = (skip.to_vec(), Arc::clone(&all), Arc::clone(&stop));
                Some(std::thread::spawn(move || {
                    let n = room::reads(Path::new(source::ALTROOT), &skip, &stop);
                    all.store(n.unwrap_or(0), Ordering::Relaxed);
                }))
            }
            _ => None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (o, e) = (child.stdout.take(), child.stderr.take());
        let out = std::thread::spawn(move || {
            let of = || Some(all.load(Ordering::Relaxed)).filter(|n| *n > 0);
            lines(o, MOST, |l| match archive::far(l, of()) {
                Some(f) => tx.send(f).is_err(),
                None => true,
            })
        });
        let err = std::thread::spawn(move || lines(e, MOST, |_| true));
        let mut told = false;
        let shows = matches!(show, Show::Yes | Show::Tree(_));
        let mut last = None;
        let code = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.code(),
                Ok(None) => {}
                Err(_) => break None,
            }
            if sys::stop_taken() && !told && show != Show::Last {
                told = true;
                self.say("Stopping...");
                sys::send_signal(i32::try_from(child.id()).unwrap_or(0), 2);
            }
            if let Some(f) = rx.try_iter().last().filter(|_| shows && !told) {
                self.progress(f);
                last = Some(f);
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        stop.store(true, Ordering::Relaxed);
        if let Some(c) = count {
            let _ = c.join();
        }
        let out = out.join().unwrap_or_default().0;
        // (Its last words came when it was already gone.)
        let last = rx.try_iter().last().or(last);
        self.progress_ends(last.filter(|_| !told).and_then(|f| f.ended(code, show)));
        // (A reader that failed kept nothing: as much as cut.)
        let (err, cut) = err.join().unwrap_or((String::new(), true));
        Ran {
            code,
            out,
            err,
            cut,
        }
    }
}

/// What F gives, the lines that KEEP takes, at most MOST bytes of them; and
/// whether there was more.
fn lines(f: Option<impl Read>, most: usize, keep: impl Fn(&str) -> bool) -> (String, bool) {
    let (mut out, mut cut) = (String::new(), false);
    let Some(f) = f else { return (out, true) };
    let mut f = std::io::BufReader::new(f);
    let mut b = Vec::new();
    loop {
        b.clear();
        match f.read_until(b'\n', &mut b) {
            Ok(0) => return (out, cut),
            Err(_) => return (out, true),
            Ok(_) => {
                let l = String::from_utf8_lossy(&b);
                if !keep(l.trim_end()) {
                } else if !cut && out.len() + l.len() <= most {
                    out.push_str(&l);
                } else {
                    cut = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tree;

    const PW: &str = "correct horse";

    /// The password's way from the keyboard to rustic-bko, by the code that
    /// the stick runs, with a made-up rustic-bko.
    #[test]
    fn n6_the_password_goes_by_a_private_file_only() {
        let t = Tree::new("n6-real");
        t.file(
            "/bin/rustic-bko",
            &format!(
                "#!/bin/sh\nd={}\necho \"$*\" >$d/argv\nenv >$d/env\nulimit -c >$d/core\nls -l $d/work >$d/files\nfor a; do case $p in --password-file) cat $a >$d/got;; esac; p=$a; done\n",
                t.root().display()
            ),
        );
        let p = |n: &str| t.p(n);
        std::fs::set_permissions(
            p("/bin/rustic-bko"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let mut r = Real::new(p("/work"), p("/log"), p("/bin/rustic-bko"));
        r.tidy_work().unwrap();
        r.keep_password(PW).unwrap();
        // (Another test that forks may hold the script open for a moment.)
        let mut go = || r.rustic(Path::new("/repo"), &["init".into()], Show::No);
        let mut ran = go();
        while ran.err.contains("Text file busy") {
            ran = go();
        }
        assert_eq!(ran.code, Some(0), "{ran:?}");
        let read = |n: &str| std::fs::read_to_string(t.p(n)).unwrap();
        assert_eq!(read("/got"), PW);
        assert!(read("/argv").contains("--password-file"));
        for f in ["/argv", "/env", "/log"] {
            assert!(!read(f).contains("horse"), "{f}");
        }
        assert_eq!(read("/core").trim(), "0");
        let l = read("/files");
        let l = l.lines().find(|l| l.ends_with(" password")).unwrap();
        assert!(l.starts_with("-rw-------"), "{l}");
        r.forget();
        assert!(!p("/work").exists());
    }

    #[test]
    fn w3_a_log_that_is_cut_short_says_so() {
        let text = "one\ntwo\nlonger\nx\n";
        let of = |most, keep: &dyn Fn(&str) -> bool| lines(Some(text.as_bytes()), most, keep);
        assert_eq!(of(99, &|_| true), (text.into(), false));
        assert_eq!(of(17, &|_| true), (text.into(), false));
        // (No line after the first that was dropped.)
        assert_eq!(of(10, &|_| true), ("one\ntwo\n".into(), true));
        assert_eq!(of(8, &|l| l.len() == 3), ("one\ntwo\n".into(), false));
        assert!(lines(None::<&[u8]>, 9, |_| true).1);
    }

    /// Changed, it would be another password, which nobody knows.
    #[test]
    fn w18_a_password_that_is_not_utf_8_is_refused() {
        assert_eq!(secret("pässword ".into()), Ok("pässword ".into()));
        let e = secret(b"p\xe4ssword".to_vec()).unwrap_err();
        assert!(e.contains("isn't UTF-8"), "{e}");
    }

    #[test]
    fn w18_the_keyboard_is_named_at_the_pcs_own_screen_only() {
        for (n, yes) in [
            ("/dev/ttyv0", true),
            ("/dev/ttyvb", true),
            ("/dev/ttyu0", false),
            ("/dev/pts/0", false),
            ("/dev/ttyv", false),
        ] {
            assert_eq!(is_console(n), yes, "{n}");
        }
    }
}

#[cfg(test)]
mod flush_tests {
    use super::*;

    fn sense(s: &str) -> Said {
        said(Some((
            1,
            format!(
                "camcontrol: error sending command\n(pass2:umass-sim0:0:0:0): SYNCHRONIZE CACHE(10). CDB: 35 00 00 00 00 00 00 00 00 00 \n(pass2:umass-sim0:0:0:0): CAM status: SCSI Status Error\n(pass2:umass-sim0:0:0:0): SCSI status: Check Condition\n(pass2:umass-sim0:0:0:0): SCSI sense: {s}\n"
            ),
        )))
    }

    const RESET: &str = "UNIT ATTENTION asc:29,0 (Power on, reset, or bus device reset occurred)";
    const MEDIUM: &str = "MEDIUM ERROR asc:c,0 (Write error)";

    #[test]
    fn only_a_sure_answer_means_no_such_command() {
        assert_eq!(said(Some((0, String::new()))), Said::Done);
        assert_eq!(sense("RECOVERED ERROR asc:c,1 (Write error)"), Said::Done);
        for s in [
            "ILLEGAL REQUEST asc:20,0 (Invalid command operation code)",
            "ILLEGAL REQUEST asc:24,0 (Invalid field in CDB)",
            "ILLEGAL REQUEST asc:21,0 (Logical block address out of range)",
        ] {
            assert_eq!(sense(s), Said::NoCommand);
            assert!(matches!(
                sense(&format!("Deferred error: {s}")),
                Said::Error(_)
            ));
        }
        for s in [
            MEDIUM,
            "HARDWARE ERROR asc:44,0 (Internal target failure)",
            "DATA PROTECT asc:27,0 (Write protected)",
            "Deferred error: UNIT ATTENTION asc:29,0 (Power on)",
            "something new",
        ] {
            assert!(matches!(sense(s), Said::Error(_)), "{s}");
        }
        assert_eq!(
            sense(MEDIUM),
            Said::Error("medium error (MEDIUM ERROR asc:c,0: Write error)".into())
        );
        assert_eq!(
            sense(&format!("Deferred error: {MEDIUM}")),
            Said::Error(
                "medium error (MEDIUM ERROR asc:c,0: Write error, of an earlier command)".into()
            )
        );
        for s in [
            RESET,
            "NOT READY asc:4,1 (x)",
            "ABORTED COMMAND asc:0,6 (x)",
        ] {
            assert!(matches!(sense(s), Said::Passing(_)), "{s}");
        }
        assert_eq!(said(None), Said::Passing("no answer".into()));
        let busy = "(pass2:umass-sim0:0:0:0): CAM status: Command timeout\n";
        assert_eq!(
            said(Some((1, busy.into()))),
            Said::Passing("an error (Command timeout)".into())
        );
    }

    /// What ANSWERS come to (the last one again and again), and how often it
    /// asked.  FIRST: before the first write.
    fn flushed(answers: &[&str], odd: Option<&str>, gone: bool, before: bool) -> (Said, usize) {
        let n = std::cell::Cell::new(0);
        let ask = |_: &()| {
            n.set(n.get() + 1);
            match answers[(n.get() - 1).min(answers.len() - 1)] {
                "" => Said::Done,
                s => sense(s),
            }
        };
        let r = if before {
            first(&mut (), ask, |()| gone, |(), _| {})
        } else {
            flush_scsi(&mut (), odd, ask, |()| gone, |(), _| {})
        };
        (r, n.get())
    }

    fn text(s: Said) -> String {
        match s {
            Said::Error(e) | Said::Passing(e) | Said::Odd(e) => e,
            s => format!("{s:?}"),
        }
    }

    #[test]
    fn a_good_answer_never_wipes_out_an_error() {
        let later = |a: &[&str], gone| flushed(a, None, gone, false);
        assert_eq!(later(&[""], false), (Said::Done, 1));
        for (answers, asked) in [(&[MEDIUM, ""][..], 1), (&[RESET, MEDIUM, ""], 2)] {
            let (r, n) = later(answers, false);
            assert!(matches!(r, Said::Error(e) if e.starts_with("medium error (")));
            assert_eq!(n, asked);
        }
        // What passes is asked again, five times in all.
        // And a good answer after that isn't one at the first try.
        for a in [
            &[RESET, RESET, ""][..],
            &["NOT READY asc:4,1 (x)", RESET, ""],
        ] {
            let after = Said::DoneAfter(text(sense(RESET)));
            assert_eq!(later(a, false), (after, 3));
        }
        for (answers, gone, asked) in [(&[RESET][..], false, 5), (&[RESET, ""], true, 1)] {
            let (r, n) = later(answers, gone);
            assert!(matches!(r, Said::Passing(e) if e.starts_with("it was reset (")));
            assert_eq!(n, asked);
        }
    }

    #[test]
    fn a_stick_that_answers_oddly_each_time_is_found_before_the_first_write() {
        const ODD: &str = "ABORTED COMMAND asc:0,0 (No additional sense information)";
        const BUSY: &str = "NOT READY asc:4,1 (Logical unit is in process of becoming ready)";
        let before = |a: &[&str]| flushed(a, None, false, true);
        for a in [&[ODD][..], &[ODD, RESET, ODD], &[RESET, ODD]] {
            let (r, n) = before(a);
            assert!(matches!(r, Said::Odd(_)), "{a:?}: {r:?}");
            assert_eq!(n, 5);
        }
        assert_eq!(text(before(&[RESET, ODD]).0), text(sense(ODD)));
        // A reset is no answer, and one answer isn't the same one each time.
        for a in [
            &[RESET][..],
            &[RESET, RESET, RESET, RESET, ODD],
            &[ODD, RESET],
        ] {
            let (r, n) = before(a);
            assert!(matches!(r, Said::Passing(_)), "{a:?}: {r:?}");
            assert_eq!(n, 5);
        }
        // What passed.
        assert_eq!(before(&[""]), (Said::Done, 1));
        assert_eq!(before(&[RESET, ""]), (Said::Done, 2));
        // Its own error, at once; and answers that differ.
        for (a, asked) in [(&[MEDIUM, ""][..], 1), (&[ODD, MEDIUM, ODD], 2)] {
            let (r, n) = before(a);
            assert!(
                matches!(&r, Said::Error(e) if e.starts_with("medium")),
                "{r:?}"
            );
            assert_eq!(n, asked);
        }
        assert!(matches!(before(&[BUSY, ODD]), (Said::Passing(_), 5)));
        let (r, n) = flushed(&[ODD], None, true, true);
        assert!(matches!(r, Said::Passing(_)) && n == 1);
        // Later the same answer is "can't confirm", at once; any other counts.
        let odd = text(sense(ODD));
        let later = |a: &[&str]| flushed(a, Some(&odd), false, false);
        assert_eq!(later(&[ODD]), (Said::Odd(odd.clone()), 1));
        assert_eq!(later(&[RESET, ODD]), (Said::Odd(odd.clone()), 2));
        assert!(matches!(later(&[BUSY, ODD]), (Said::Passing(_), 5)));
        assert_eq!(later(&[""]), (Said::Done, 1));
        assert!(matches!(later(&[MEDIUM]), (Said::Error(_), 1)));
        assert!(matches!(later(&[RESET]), (Said::Passing(_), 5)));
    }

    #[test]
    fn a_slow_stick_is_waited_for_in_words() {
        use std::sync::atomic::AtomicBool;
        let (said, ms) = (AtomicBool::new(false), Duration::from_millis);
        let tell = || said.store(true, Ordering::SeqCst);
        // (It ends well before the time is up, too.)
        let start = Instant::now();
        assert_eq!(told(Duration::from_secs(60), tell, || 1), 1);
        assert!(!said.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(30));
        let work = || {
            let start = Instant::now();
            while !said.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(ms(1));
            }
            2
        };
        assert_eq!(told(ms(5), tell, work), 2);
        assert!(said.load(Ordering::SeqCst));
        // The limits: 40 s, 1 s and 40 s; 120 s, 1 s and 90 s.
        assert_eq!((FIRST.minutes(), LATER.minutes()), (2, 4));
        assert_eq!(
            LATER.says(),
            "Waiting for the stick to answer (up to 4 minutes)"
        );
    }
}
