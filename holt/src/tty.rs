//! The terminal a person types on: what is typed hidden for a while, or
//! dropped.  By termios(3), not stty(1): a Ctrl-C ends a stty that is to put
//! the echo back.

use std::io::IsTerminal;
use std::os::fd::BorrowedFd;
use std::os::raw::c_int;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering::SeqCst};

/// `struct termios`, whatever its size here: 44 bytes on `FreeBSD`, 60 on
/// Linux, 72 on macOS.  It is only changed in its local flags.
#[repr(C, align(8))]
#[derive(Clone)]
struct Termios([u8; 128]);

impl Termios {
    /// Whether what is typed shows.
    fn show(&mut self, on: bool) {
        // (The flag is in the lowest byte of a number in this machine's order.)
        let size = if LFLAG == 24 { 8 } else { 4 };
        let low = if cfg!(target_endian = "little") {
            0
        } else {
            size - 1
        };
        let b = &mut self.0[LFLAG + low];
        *b = if on { *b | ECHO } else { *b & !ECHO };
    }
}

/// The local flags' place: the fourth of the flags.
#[cfg(target_os = "macos")]
const LFLAG: usize = 24;
#[cfg(not(target_os = "macos"))]
const LFLAG: usize = 12;
/// ECHO, the same on every system we have.
const ECHO: u8 = 0x08;
#[cfg(target_os = "linux")]
const TCIFLUSH: c_int = 0;
#[cfg(not(target_os = "linux"))]
const TCIFLUSH: c_int = 1;
const SIGQUIT: c_int = 3;
#[cfg(target_os = "linux")]
const SIGTSTP: c_int = 20;
#[cfg(not(target_os = "linux"))]
const SIGTSTP: c_int = 18;
const SIG_IGN: usize = 1;

unsafe extern "C" {
    fn tcgetattr(fd: c_int, t: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, when: c_int, t: *const Termios) -> c_int;
    fn tcflush(fd: c_int, queue: c_int) -> c_int;
    fn signal(sig: c_int, handler: usize) -> usize;
}

fn is_terminal(fd: i32) -> bool {
    // SAFETY: FD is standard input or a test's own, open while this looks.
    fd >= 0 && unsafe { BorrowedFd::borrow_raw(fd) }.is_terminal()
}

/// What the terminal FD has for us, whole lines and half ones, gone.  Nothing
/// where it is none: what comes through a pipe stays.
pub(crate) fn drop_typed(fd: i32) {
    if is_terminal(fd) {
        // SAFETY: it only takes two numbers.
        unsafe {
            tcflush(fd, TCIFLUSH);
        }
    }
}

/// What was, for a signal that ends the process (`put_back`): the terminal,
/// and its settings, never freed.
static WAS: AtomicPtr<Termios> = AtomicPtr::new(std::ptr::null_mut());
static FD: AtomicI32 = AtomicI32::new(-1);

/// The terminal as it was before `Quiet`, if one lives.  Async-signal-safe.
pub(crate) fn put_back() {
    let was = WAS.load(SeqCst);
    if !was.is_null() {
        // SAFETY: WAS is never freed; tcsetattr(3) is async-signal-safe.
        unsafe {
            tcsetattr(FD.load(SeqCst), 0, was);
        }
    }
}

/// Ctrl-\ while `Quiet` lives: the terminal as it was, and then its usual end.
extern "C" fn on_quit(sig: c_int) {
    put_back();
    crate::sys::die_of_raw(sig);
}

/// What is typed on a terminal doesn't show while this lives.  Dropping it
/// puts the terminal back as it was, in a panic too; so do a second Ctrl-C
/// (`sys::HeldSignals`) and Ctrl-\, which end the process.  Ctrl-Z does nothing
/// meanwhile: a shell would come back whose commands don't show.  One at a time.
#[must_use]
pub(crate) struct Quiet {
    fd: i32,
    was: &'static Termios,
    quit: usize,
    stop: usize,
}

impl Quiet {
    /// None where FD is no terminal.  SHOWED: what is typed showed before,
    /// whatever the terminal says: it was turned off for this.
    pub(crate) fn hold(fd: i32, showed: bool) -> Option<Self> {
        let mut was = Termios([0; 128]);
        // SAFETY: WAS is larger than any struct termios we have.
        if !is_terminal(fd) || unsafe { tcgetattr(fd, &raw mut was) } != 0 {
            return None;
        }
        if showed {
            was.show(true);
        }
        let was: &'static Termios = Box::leak(Box::new(was));
        FD.store(fd, SeqCst);
        WAS.store(std::ptr::from_ref(was).cast_mut(), SeqCst);
        // SAFETY: on_quit only calls async-signal-safe functions.
        let quit = unsafe { signal(SIGQUIT, on_quit as extern "C" fn(c_int) as usize) };
        // SAFETY: SIG_IGN has no precondition.
        let stop = unsafe { signal(SIGTSTP, SIG_IGN) };
        let q = Self {
            fd,
            was,
            quit,
            stop,
        };
        q.echo(false);
        Some(q)
    }

    /// For a question whose answer shows, and after it.
    pub(crate) fn echo(&self, on: bool) {
        let mut t = self.was.clone();
        t.show(on);
        // SAFETY: T is what tcgetattr gave, but for one flag.
        unsafe {
            tcsetattr(self.fd, 0, &raw const t);
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        put_back();
        WAS.store(std::ptr::null_mut(), SeqCst);
        for (sig, old) in [(SIGQUIT, self.quit), (SIGTSTP, self.stop)] {
            if old != usize::MAX {
                // SAFETY: OLD is the action signal(2) said SIG had.
                unsafe {
                    signal(sig, old);
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::sync::Mutex;

    unsafe extern "C" {
        fn openpty(a: *mut c_int, b: *mut c_int, n: *mut u8, t: *const u8, w: *const u8) -> c_int;
    }

    /// `WAS` is the process's: one test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    /// The person's end of a terminal, and the program's.
    fn pty() -> (std::fs::File, std::fs::File) {
        let (mut a, mut b) = (-1, -1);
        let no = std::ptr::null();
        // SAFETY: A and B take the two ends; the rest may be null.
        unsafe {
            assert_eq!(
                openpty(&raw mut a, &raw mut b, std::ptr::null_mut(), no, no),
                0
            );
            (std::fs::File::from_raw_fd(a), std::fs::File::from_raw_fd(b))
        }
    }

    fn settings(f: &std::fs::File) -> Termios {
        let mut t = Termios([0; 128]);
        // SAFETY: as in `Quiet::hold`.
        assert_eq!(unsafe { tcgetattr(f.as_raw_fd(), &raw mut t) }, 0);
        t
    }

    fn shows(f: &std::fs::File) -> bool {
        settings(f).0[LFLAG] & ECHO != 0
    }

    #[test]
    fn the_echo_is_always_put_back() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (_a, b) = pty();
        let fd = b.as_raw_fd();
        assert!(shows(&b));
        let q = Quiet::hold(fd, false).unwrap();
        assert!(!shows(&b));
        q.echo(true);
        assert!(shows(&b));
        q.echo(false);
        assert!(!shows(&b));
        // A second Ctrl-C and Ctrl-\ do this, and the process is gone.
        put_back();
        assert!(shows(&b));
        q.echo(false);
        drop(q);
        assert!(shows(&b));
        // A panic.
        let r = std::panic::catch_unwind(|| {
            let _q = Quiet::hold(fd, false);
            assert!(shows(&b), "a panic");
        });
        assert!(r.is_err() && shows(&b));
        // One that the stick's menu turned off for this comes back on.
        let mut off = settings(&b);
        off.show(false);
        // SAFETY: as in `Quiet::echo`.
        unsafe { tcsetattr(fd, 0, &raw const off) };
        let q = Quiet::hold(fd, true).unwrap();
        assert!(!shows(&b));
        drop(q);
        assert!(shows(&b));
        // One that was off already stays off, but for a question that shows.
        let mut off = settings(&b);
        off.0[LFLAG] &= !ECHO;
        // SAFETY: as in `Quiet::echo`.
        unsafe { tcsetattr(fd, 0, &raw const off) };
        let q = Quiet::hold(fd, false).unwrap();
        q.echo(true);
        assert!(shows(&b));
        drop(q);
        assert!(!shows(&b));
    }

    #[test]
    fn what_was_typed_is_dropped_on_a_terminal_only() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, mut b) = pty();
        a.write_all(b"u\nu\nhalf").unwrap();
        // (It comes through the kernel's hands.)
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop_typed(b.as_raw_fd());
        a.write_all(b"later\n").unwrap();
        let mut got = [0; 64];
        let n = b.read(&mut got).unwrap();
        assert_eq!(&got[..n], b"later\n");
        // A pipe's answers are all there from the start.
        let (mut r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"YES\n").unwrap();
        drop(w);
        drop_typed(r.as_raw_fd());
        assert!(Quiet::hold(r.as_raw_fd(), false).is_none());
        let mut t = String::new();
        r.read_to_string(&mut t).unwrap();
        assert_eq!(t, "YES\n");
    }

    const CHILD: &str = "BKO_HOLT_TEST_TTY_CHILD";

    /// In a process of its own (`quiet_and_signals`), with a terminal: it
    /// hides what is typed, and reads a line.
    #[test]
    fn quiet_child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let _held = crate::sys::HeldSignals::hold();
        let q = Quiet::hold(0, false).unwrap();
        println!("QUIET");
        let mut l = String::new();
        // (A first Ctrl-C is only recorded.)
        while std::io::stdin().read_line(&mut l).is_err() {}
        drop(q);
        println!("READ {l}");
    }

    /// Ctrl-C twice and Ctrl-\ end the process and put the echo back; Ctrl-Z
    /// does nothing.  Each typed on the process's own terminal.
    #[test]
    fn quiet_and_signals() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        const TIOCSCTTY: std::os::raw::c_ulong = 0x540e;
        unsafe extern "C" {
            fn setsid() -> c_int;
            fn ioctl(fd: c_int, what: std::os::raw::c_ulong, ...) -> c_int;
        }
        let start = |own: bool| {
            let (a, b) = pty();
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--exact", "tty::tests::quiet_child", "--nocapture"]);
            c.env(CHILD, "1").stdin(b.try_clone().unwrap());
            c.stdout(Stdio::piped());
            // SAFETY: only async-signal-safe calls, in the child.
            unsafe {
                c.pre_exec(move || {
                    for sig in [2, SIGQUIT, SIGTSTP] {
                        signal(sig, 0);
                    }
                    if own {
                        setsid();
                        ioctl(0, TIOCSCTTY, 0);
                    }
                    Ok(())
                });
            }
            if !own {
                c.process_group(0);
            }
            let mut c = c.spawn().unwrap();
            let mut out = BufReader::new(c.stdout.take().unwrap());
            let mut l = String::new();
            while !l.contains("QUIET") {
                l.clear();
                assert_ne!(out.read_line(&mut l).unwrap(), 0, "it ended");
            }
            assert!(!shows(&b));
            (a, b, c, out)
        };
        for (keys, by) in [(&b"\x03\x03"[..], 2), (b"\x1c", SIGQUIT)] {
            let (mut a, b, mut c, _out) = start(true);
            for k in keys {
                a.write_all(&[*k]).unwrap();
                std::thread::sleep(Duration::from_millis(200));
            }
            let t0 = Instant::now();
            let end = loop {
                if let Some(e) = c.try_wait().unwrap() {
                    break e;
                }
                if t0.elapsed() > Duration::from_secs(10) {
                    c.kill().unwrap();
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            assert_eq!(end.signal(), Some(by), "{keys:?}");
            assert!(shows(&b), "{keys:?} left the echo off");
        }
        // (Not with a session of its own: the kernel drops a Ctrl-Z where no
        // shell could start the process again.)
        let (mut a, b, mut c, mut out) = start(false);
        assert!(crate::sys::send_signal(
            i32::try_from(c.id()).unwrap(),
            SIGTSTP
        ));
        std::thread::sleep(Duration::from_millis(300));
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", c.id())).unwrap();
        let stopped = stat
            .rsplit(')')
            .next()
            .unwrap()
            .trim_start()
            .starts_with('T');
        if stopped {
            c.kill().unwrap();
        }
        assert!(!stopped, "Ctrl-Z stops it, with the echo off");
        a.write_all(b"here\n").unwrap();
        let mut rest = String::new();
        out.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("READ here"), "{rest}");
        assert!(c.wait().unwrap().success() && shows(&b));
    }
}
