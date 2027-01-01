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
/// (`sys::HeldSignals`) and Ctrl-\, which end the process.  One at a time.
#[must_use]
pub(crate) struct Quiet {
    fd: i32,
    was: &'static Termios,
    quit: usize,
}

impl Quiet {
    /// None where FD is no terminal.
    pub(crate) fn hold(fd: i32) -> Option<Self> {
        let mut was = Termios([0; 128]);
        // SAFETY: WAS is larger than any struct termios we have.
        if !is_terminal(fd) || unsafe { tcgetattr(fd, &raw mut was) } != 0 {
            return None;
        }
        let was: &'static Termios = Box::leak(Box::new(was));
        FD.store(fd, SeqCst);
        WAS.store(std::ptr::from_ref(was).cast_mut(), SeqCst);
        // SAFETY: on_quit only calls async-signal-safe functions.
        let quit = unsafe { signal(SIGQUIT, on_quit as extern "C" fn(c_int) as usize) };
        let q = Self { fd, was, quit };
        q.echo(false);
        Some(q)
    }

    /// For a question whose answer shows, and after it.
    pub(crate) fn echo(&self, on: bool) {
        let mut t = self.was.clone();
        // (The flag is in the lowest byte of a number in this machine's order.)
        let size = if LFLAG == 24 { 8 } else { 4 };
        let low = if cfg!(target_endian = "little") {
            0
        } else {
            size - 1
        };
        let b = &mut t.0[LFLAG + low];
        *b = if on { *b | ECHO } else { *b & !ECHO };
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
        if self.quit != usize::MAX {
            // SAFETY: QUIT is the action signal(2) said SIGQUIT had.
            unsafe {
                signal(SIGQUIT, self.quit);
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
        let q = Quiet::hold(fd).unwrap();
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
            let _q = Quiet::hold(fd);
            assert!(shows(&b), "a panic");
        });
        assert!(r.is_err() && shows(&b));
        // One that was off already stays off, but for a question that shows.
        let mut off = settings(&b);
        off.0[LFLAG] &= !ECHO;
        // SAFETY: as in `Quiet::echo`.
        unsafe { tcsetattr(fd, 0, &raw const off) };
        let q = Quiet::hold(fd).unwrap();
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
        assert!(Quiet::hold(r.as_raw_fd()).is_none());
        let mut t = String::new();
        r.read_to_string(&mut t).unwrap();
        assert_eq!(t, "YES\n");
    }
}
