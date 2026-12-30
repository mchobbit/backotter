//! Raw mode and putting it back, the window size, and reading with a
//! timeout.  Raw mode clears flags by hand (illumos has no cfmakeraw), in
//! a copy of what tcgetattr read (Haiku's struct is only ever changed that
//! way, and so is everyone's).

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock, PoisonError, TryLockError};

use super::ffi::{self, Termios, TermiosBuf};
use super::out::{Caps, Lines, Out};

/// What raw mode clears and sets.  `c_cflag` (the line's speed and
/// framing) and OPOST are left as the launcher set them.
pub fn make_raw(t: &mut Termios) {
    t.c_lflag &= !(ffi::ICANON | ffi::ECHO | ffi::ECHONL | ffi::ISIG | ffi::IEXTEN);
    let breaks_and_parity = ffi::BRKINT | ffi::INPCK | ffi::ISTRIP;
    let line_ends = ffi::ICRNL | ffi::INLCR | ffi::IGNCR;
    t.c_iflag &= !(breaks_and_parity | line_ends | ffi::IXON);
    // A read waits for one byte, for as long as it takes.
    t.c_cc[ffi::VMIN] = 1;
    t.c_cc[ffi::VTIME] = 0;
}

/// Whether `t` reads back as raw: every bit cleared, VMIN 1, VTIME 0.
pub fn is_raw(t: &Termios) -> bool {
    let mut raw = *t;
    make_raw(&mut raw);
    (raw.c_lflag, raw.c_iflag, raw.c_cc) == (t.c_lflag, t.c_iflag, t.c_cc)
}

/// The settings to go back to: those of the first `enter`, also when raw
/// mode is entered twice.
static ORIGINAL: OnceLock<TermiosBuf> = OnceLock::new();
/// Whether there is something to put back.
static RAW_ON: AtomicBool = AtomicBool::new(false);
/// The profile to reset the screen for; the bytes are made at restore
/// time, for the size the terminal has then.
static RESET: Mutex<Option<(Lines, Caps)>> = Mutex::new(None);

/// Raw mode, put back when dropped, on a panic (before the message
/// prints) and by `restore`.
pub struct RawMode(());

impl RawMode {
    /// Raw mode on fd 0.  `lines` and `caps` say how to reset the screen
    /// when putting it back (`Out::reset_bytes`).  After an error some of
    /// raw mode may be set, with nothing to drop: it takes a call of
    /// `restore` to put that back.
    pub fn enter(lines: Lines, caps: Caps) -> io::Result<RawMode> {
        // autorewritten
        let now = settings(0)?;
        let mut raw = *ORIGINAL.get_or_init(|| now);
        make_raw(&mut raw.t);
        reset_for(lines, caps);
        restore_on_panic();
        // Said before it is done, so a panic at any moment puts it back.
        RAW_ON.store(true, Ordering::SeqCst);
        ffi::set_attr(0, ffi::TCSADRAIN, &raw)?;
        // tcsetattr succeeds even if it could make only some of the changes.
        if !is_raw(&settings(0)?.t) {
            restore();
            return Err(io::Error::other("the terminal didn't take raw mode"));
        }
        Ok(RawMode(()))
    }

    /// The profile to reset for, after it changed.
    pub fn set_reset(&self, lines: Lines, caps: Caps) {
        reset_for(lines, caps);
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        restore();
    }
}

/// The settings `fd` has now.
fn settings(fd: i32) -> io::Result<TermiosBuf> {
    let mut now = TermiosBuf::new(0);
    ffi::get_attr(fd, &mut now)?;
    Ok(now)
}

fn reset_for(lines: Lines, caps: Caps) {
    *RESET.lock().unwrap_or_else(PoisonError::into_inner) = Some((lines, caps));
}

/// From now on a panic first puts the terminal back, then goes on to the
/// hook that was there, which prints the message.
fn restore_on_panic() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            prev(info);
        }));
    });
}

/// Put the terminal back, once: the reset bytes, then the original
/// settings (TCSADRAIN, so the bytes go out first).
pub fn restore() {
    // autorewritten
    if !RAW_ON.swap(false, Ordering::SeqCst) {
        return;
    }
    // Never waits for the lock: a panic may have come while it was held.
    let profile = match RESET.try_lock() {
        Ok(held) => *held,
        Err(TryLockError::Poisoned(held)) => *held.into_inner(),
        Err(TryLockError::WouldBlock) => None,
    };
    let reset = match profile {
        Some((lines, caps)) => {
            let Size { rows, cols, .. } = size();
            Out::reset_bytes(lines, caps, rows, cols)
        }
        None => b"\x1b[0m".to_vec(),
    };
    let mut out = io::stdout();
    let _ = out.write_all(&reset);
    let _ = out.flush();
    if let Some(original) = ORIGINAL.get() {
        let _ = ffi::set_attr(0, ffi::TCSADRAIN, original);
    }
}

/// Before the process exits: when it leads its session and fd 1 is a
/// terminal, wait until the terminal has sent all that was written to it
/// (tcsetattr TCSADRAIN with the settings as they are: tcdrain).  The
/// exit of a session's leader revokes its terminal on the BSDs and macOS,
/// and FreeBSD then throws away what the line hasn't sent yet ("If
/// revoking, flush output now", sys/kern/tty.c): the last screen, the
/// reset bytes and the last lines of plain mode, --check-tty and
/// --profile were lost on a pty whose reader hadn't read them yet (the
/// testvm/rescue tools, rescue-gui/bsd-test.sh) and would be on a slow
/// serial line when bko-rescue is exec'd as the console's program.
/// macOS waits for the drain itself; Linux and illumos only hang the
/// terminal up, so there it changes nothing.  A follower of the session
/// (bko-rescue run from a shell) is left alone: its exit revokes nothing,
/// and a tcsetattr from a background job would stop it (SIGTTOU).
pub fn drain_if_leader() {
    let _ = io::stdout().flush();
    if ffi::session_leader() {
        let _ = settings(1).and_then(|now| ffi::set_attr(1, ffi::TCSADRAIN, &now));
    }
}

/// Plain mode's password reading: echo, line editing and ISIG off on
/// fd 0 (read-modify-write, as raw mode), so the bytes come one at a
/// time, straight into a `Secret`, and are never shown.  Ctrl-C then
/// comes as a byte, which plain mode takes as quitting.  Put back when
/// dropped, a panic's unwinding included.
///
/// While quiet, SIGHUP and SIGTERM only set the flag (`signalled`), so
/// they can't end the program with echo off.  The reader gives up when
/// one came; dropping puts the settings back first, then the signal
/// ends the program as it would have (`ffi::default_hup_term`).  Plain
/// mode only: the full screen's `Term` has its own handlers.
pub struct Quiet {
    saved: TermiosBuf,
}

impl Quiet {
    pub fn enter() -> io::Result<Quiet> {
        // autorewritten
        let mut saved = TermiosBuf::new(0);
        ffi::get_attr(0, &mut saved)?;
        let mut silent = saved;
        // The input flags stay, so Enter still comes as a newline.
        silent.t.c_lflag &= !(ffi::ECHO | ffi::ECHONL | ffi::ICANON | ffi::ISIG | ffi::IEXTEN);
        silent.t.c_cc[ffi::VMIN] = 1;
        silent.t.c_cc[ffi::VTIME] = 0;
        // Caught before echo goes off, so no moment is left uncovered.
        ffi::catch_hup_term();
        // From here on a drop puts all back, also when the next call fails.
        let quiet = Quiet { saved };
        ffi::set_attr(0, ffi::TCSADRAIN, &silent)?;
        Ok(quiet)
    }

    /// Whether SIGHUP or SIGTERM came while quiet.
    pub fn signalled() -> bool {
        ffi::signal_pending()
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _ = ffi::set_attr(0, ffi::TCSADRAIN, &self.saved);
        // Echo is back: a signal that came now ends the program, unless
        // the caller keeps them (`keep_signals_caught`).
        give_back_signals();
    }
}

static KEEP_CAUGHT: AtomicBool = AtomicBool::new(false);

/// A caller that catches SIGHUP and SIGTERM itself for longer than a
/// password read (the app, which wipes its session's files before a
/// signal ends it) sets this: then dropping a `Quiet`, or the full
/// screen's `Term`, leaves them caught and the signal pending, for the
/// caller to act on.
pub fn keep_signals_caught(on: bool) {
    KEEP_CAUGHT.store(on, Ordering::SeqCst);
}

/// SIGHUP and SIGTERM back to their default, unless the caller keeps them.
pub(super) fn give_back_signals() {
    if !KEEP_CAUGHT.load(Ordering::SeqCst) {
        ffi::default_hup_term();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
    /// The terminal said a side of 0 (a serial line), or nothing: 80x24
    /// assumed.
    pub assumed: bool,
}

/// The window size of fd 0; an error, or a side of 0, is taken as 80x24.
pub fn size() -> Size {
    match ffi::win_size(0) {
        Ok(ws) if ws.ws_row > 0 && ws.ws_col > 0 => {
            Size { rows: ws.ws_row, cols: ws.ws_col, assumed: false }
        }
        _ => Size { rows: 24, cols: 80, assumed: true },
    }
}

pub enum Got {
    Bytes(usize),
    Timeout,
    /// A signal came (SIGHUP, SIGTERM): `ffi::take_signal` says which.
    Interrupted,
    /// The terminal hung up.
    Eof,
}

/// fd 0, read directly.
pub struct Input {
    file: ManuallyDrop<File>,
}

impl Default for Input {
    fn default() -> Self {
        Input::new()
    }
}

impl Input {
    pub fn new() -> Input {
        Input { file: ffi::stdin_file() }
    }

    /// Wait up to `timeout_ms` for bytes, and read what is there.
    pub fn read(&mut self, buf: &mut [u8], timeout_ms: i32) -> io::Result<Got> {
        // autoreviewed: original kept
        match ffi::poll_in(0, timeout_ms) {
            Ok(false) => return Ok(Got::Timeout),
            Ok(true) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(Got::Interrupted),
            Err(e) => return Err(e),
        }
        match self.file.read(buf) {
            Ok(0) => Ok(Got::Eof),
            Ok(n) => Ok(Got::Bytes(n)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Got::Interrupted),
            // EIO: the other end of a pty went away.  (Haiku's errnos are
            // negative; there it is an error, which ends the program too.)
            Err(e) if e.raw_os_error() == Some(5) => Ok(Got::Eof),
            Err(e) => Err(e),
        }
    }
}

/// `bko-rescue --check-tty`: the raw mode round trip, for checks.sh.  It
/// draws nothing.  Returns the lines to print and whether it passed.
pub fn check_tty() -> (Vec<String>, bool) {
    // autorewritten
    use std::io::IsTerminal as _;
    let faults = if io::stdin().is_terminal() {
        round_trip_faults()
    } else {
        vec!["standard input is not a terminal".to_string()]
    };
    if faults.is_empty() {
        let n = TermiosBuf::new(0).fields().len();
        let ok = format!("check-tty: ok: raw mode set and put back, {n} fields as expected");
        return (vec![ok], true);
    }
    (faults.iter().map(|fault| format!("check-tty: FAIL: {fault}")).collect(), false)
}

/// Read the settings, set raw mode, read it back, put the original back
/// and read that too; then say all that is wrong: a bit not cleared, or
/// any other field that changed.
fn round_trip_faults() -> Vec<String> {
    // autorewritten
    let mut faults = Vec::new();
    // Two reads with different fill bytes: a spare byte changed in either
    // is one the system's struct termios has and ours doesn't.
    let (mut orig, mut twin) = (TermiosBuf::new(0xa5), TermiosBuf::new(0x5a));
    if let Err(e) = ffi::get_attr(0, &mut orig).and_then(|()| ffi::get_attr(0, &mut twin)) {
        return vec![format!("tcgetattr: {e}")];
    }
    let spares = orig.spare.into_iter().zip(twin.spare);
    let over = spares.filter(|&pair| pair != (0xa5, 0x5a)).count();
    if over > 0 {
        faults.push(format!("tcgetattr wrote {over} bytes past our struct termios"));
    }

    let mut raw = orig;
    make_raw(&mut raw.t);
    let (mut during, mut after) = (TermiosBuf::new(0), TermiosBuf::new(0));
    let set = ffi::set_attr(0, ffi::TCSADRAIN, &raw).and_then(|()| ffi::get_attr(0, &mut during));
    // Whatever happened, the original goes back before anything else.
    let put = ffi::set_attr(0, ffi::TCSADRAIN, &orig);
    let reread = ffi::get_attr(0, &mut after);

    match set {
        Err(e) => faults.push(format!("setting raw mode: {e}")),
        Ok(()) => {
            if !is_raw(&during.t) {
                faults.push("raw mode's cleared bits didn't read back cleared".to_string());
            }
            faults.extend(differences(&raw, &during).iter().map(|d| format!("in raw mode, {d}")));
        }
    }
    match put.and(reread) {
        Err(e) => faults.push(format!("putting the settings back: {e}")),
        Ok(()) => {
            let left = differences(&orig, &after);
            faults.extend(left.iter().map(|d| format!("after putting back, {d}")));
        }
    }
    faults
}

/// The fields that differ, by name.  The lflag bits the kernel sets by
/// itself (`ffi::KERNEL_LFLAG`: PENDIN on the BSDs, set whenever ICANON
/// goes back on) are left out: they are status, not settings, and
/// putting the settings back exactly as read still sets them (RT3).
fn differences(want: &TermiosBuf, got: &TermiosBuf) -> Vec<String> {
    // autorewritten
    let settings_of = |buf: &TermiosBuf| {
        let mut buf = *buf;
        buf.t.c_lflag &= !ffi::KERNEL_LFLAG;
        buf.fields()
    };
    settings_of(want)
        .into_iter()
        .zip(settings_of(got))
        .filter(|((_, want), (_, got))| want != got)
        .map(|((name, want), (_, got))| format!("{name} is {got:#x}, not {want:#x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_clears_only_its_bits() {
        let mut t = Termios::default();
        t.c_lflag = !0;
        t.c_iflag = !0;
        t.c_oflag = 0x5;
        t.c_cflag = 0x1234;
        t.c_cc = [7; ffi::NCCS];
        let before = t;
        make_raw(&mut t);
        assert!(is_raw(&t));
        assert!(!is_raw(&before));
        assert_eq!(t.c_lflag & ffi::ICANON, 0);
        assert_eq!(t.c_lflag & ffi::ISIG, 0);
        assert_ne!(t.c_lflag, 0, "other lflag bits stay");
        assert_eq!(t.c_iflag & ffi::IXON, 0);
        assert_eq!((t.c_oflag, t.c_cflag), (0x5, 0x1234));
        assert_eq!((t.c_cc[ffi::VMIN], t.c_cc[ffi::VTIME]), (1, 0));
        let others = (0..ffi::NCCS).filter(|&i| i != ffi::VMIN && i != ffi::VTIME);
        assert!(others.into_iter().all(|i| t.c_cc[i] == 7));
    }

    #[test]
    fn differences_name_the_field() {
        let a = TermiosBuf::new(0);
        let mut b = a;
        b.t.c_oflag = 3;
        assert_eq!(differences(&a, &b), ["c_oflag is 0x3, not 0x0"]);
    }

    #[test]
    fn differences_leave_out_the_kernels_status_bits() {
        let a = TermiosBuf::new(0);
        let mut b = a;
        b.t.c_lflag |= ffi::KERNEL_LFLAG;
        assert!(differences(&a, &b).is_empty());
        b.t.c_lflag |= ffi::ECHO;
        assert_eq!(differences(&a, &b).len(), 1);
    }
}
