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
    /// when putting it back (`Out::reset_bytes`).  An error may come with
    /// some of raw mode set: `restore` has been called by then.
    pub fn enter(lines: Lines, caps: Caps) -> io::Result<RawMode> {
        // autorewritten
        let now = settings(0)?;
        let mut raw = *ORIGINAL.get_or_init(|| now);
        make_raw(&mut raw.t);
        reset_for(lines, caps);
        restore_on_panic();
        // Said before it is done, so a panic at any moment puts it back.
        RAW_ON.store(true, Ordering::SeqCst);
        // From here on a drop puts it back, also when the next calls fail.
        let mode = RawMode(());
        ffi::set_attr(0, ffi::TCSADRAIN, &raw)?;
        // tcsetattr succeeds even if it could make only some of the changes.
        if !is_raw(&settings(0)?.t) {
            return Err(io::Error::other("the terminal didn't take raw mode"));
        }
        Ok(mode)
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
/// dropped, a panic's unwinding included.  Inside raw mode, which has all
/// this set already, it changes nothing and puts nothing back.
///
/// While quiet, SIGHUP and SIGTERM only set the flag (`signalled`), so
/// they can't end the program with echo off.  The reader gives up when
/// one came; dropping puts the settings back first, then the signal
/// ends the program as it would have (`ffi::default_hup_term`).  Plain
/// mode only: the full screen's `Term` has its own handlers.
pub struct Quiet {
    saved: TermiosBuf,
    /// Whether raw mode was on already.
    in_raw: bool,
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
        let quiet = Quiet { saved, in_raw: RAW_ON.load(Ordering::SeqCst) };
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
        // In raw mode these settings were on already, and it may have been
        // put back since (by the panic hook, before the unwinding).
        if !self.in_raw {
            let _ = ffi::set_attr(0, ffi::TCSADRAIN, &self.saved);
        }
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

    const LFLAGS: [ffi::Tcflag; 5] = [ffi::ICANON, ffi::ECHO, ffi::ECHONL, ffi::ISIG, ffi::IEXTEN];
    const IFLAGS: [ffi::Tcflag; 7] =
        [ffi::BRKINT, ffi::ICRNL, ffi::INLCR, ffi::IGNCR, ffi::ISTRIP, ffi::INPCK, ffi::IXON];

    #[test]
    fn raw_clears_its_bits_and_no_others() {
        // autorewritten
        let mut full = TermiosBuf::new(0);
        (full.t.c_iflag, full.t.c_oflag, full.t.c_cflag, full.t.c_lflag) = (!0, !0, !0, !0);
        full.t.c_cc = [7; ffi::NCCS];
        let mut want = full;
        LFLAGS.iter().for_each(|bit| want.t.c_lflag ^= bit);
        IFLAGS.iter().for_each(|bit| want.t.c_iflag ^= bit);
        want.t.c_cc[ffi::VMIN] = 1;
        want.t.c_cc[ffi::VTIME] = 0;
        make_raw(&mut full.t);
        assert_eq!(full.fields(), want.fields());
    }

    #[test]
    fn one_bit_left_is_not_raw() {
        // autorewritten
        let mut raw = Termios::default();
        make_raw(&mut raw);
        assert!(is_raw(&raw));
        assert!(is_raw(&Termios { c_oflag: 1, c_cflag: 1, ..raw }), "neither is raw mode's");
        for bit in LFLAGS {
            assert!(!is_raw(&Termios { c_lflag: bit, ..raw }), "c_lflag {bit:#x}");
        }
        for bit in IFLAGS {
            assert!(!is_raw(&Termios { c_iflag: bit, ..raw }), "c_iflag {bit:#x}");
        }
        for (at, value) in [(ffi::VMIN, 0), (ffi::VMIN, 2), (ffi::VTIME, 1)] {
            let mut t = raw;
            t.c_cc[at] = value;
            assert!(!is_raw(&t), "c_cc[{at}] {value}");
        }
    }

    #[test]
    fn differences_name_each_field_but_not_the_kernels_bits() {
        // autorewritten
        let (mut want, mut got) = (TermiosBuf::new(1), TermiosBuf::new(2));
        want.t.c_lflag = ffi::KERNEL_LFLAG;
        assert!(differences(&want, &got).is_empty());
        assert!(differences(&got, &want).is_empty());
        want.t.c_oflag = 0x10;
        got.t.c_oflag = 0x3;
        got.t.c_lflag = ffi::ECHO;
        got.t.c_cc[2] = 0x1a;
        let echo = format!("c_lflag is {:#x}, not 0x0", ffi::ECHO);
        let all = ["c_oflag is 0x3, not 0x10", &echo, "c_cc[2] is 0x1a, not 0x0"];
        assert_eq!(differences(&want, &got), all);
    }

    /// What needs a terminal on fd 0, or something else there.  Each test
    /// has this test program play a part (`player`) in a process of its
    /// own, and looks at what came out.  The part checks the settings
    /// itself.
    #[cfg(target_os = "linux")]
    mod on_fd_0 {
        use super::*;
        use std::env;
        use std::os::fd::{AsFd as _, AsRawFd as _};
        use std::os::unix::process::{parent_id, CommandExt as _};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        /// Which part to play.
        const PART: &str = "BKO_TTY_TEST_PART";
        /// In a shell: this test program again, `player` alone.
        const PLAYER: &str = r#""$BKO_TTY_TEST_EXE" --exact "$BKO_TTY_TEST_NAME" --nocapture"#;
        /// For stty: all that raw mode clears is set.
        const COOKED: &str = "sane rows 30 cols 100 echonl brkint inlcr igncr istrip inpck \
                              min 5 time 7";
        const SIGTERM: i32 = 15;
        const EIO: i32 = 5;
        const ENOTTY: i32 = 25;

        /// `program`, told to play `part`.
        fn cast(program: &str, part: &str) -> Command {
            let (_, module) = module_path!().split_once("::").unwrap();
            let mut c = Command::new(program);
            c.env(PART, part)
                .env("BKO_TTY_TEST_EXE", env::current_exe().unwrap())
                .env("BKO_TTY_TEST_NAME", format!("{module}::player"))
                .env("SHELL", "/bin/sh");
            c
        }

        /// What came out between the marks; without both, all of it is
        /// shown, a failed assertion of the player's too.
        fn between_marks(out: &[u8]) -> String {
            let out = String::from_utf8_lossy(out);
            let played = out.split_once("BEGIN").and_then(|(_, rest)| rest.split_once("END"));
            played.unwrap_or_else(|| panic!("the part wasn't played out:\n{out}")).0.to_string()
        }

        /// Run the shell line `sh` on a new pty and return what came out.
        /// `keys` are typed when READY is seen.  None: there is no `script`.
        fn on_a_pty(part: &str, sh: &str, keys: &str) -> Option<String> {
            // autorewritten
            if let Err(e) = Command::new("script").arg("--version").output() {
                // Not eprintln!, which is shown only for a test that fails.
                let note = format!("script: {e}: the test of {part:?} is passed over\n");
                io::stderr().write_all(note.as_bytes()).unwrap();
                return None;
            }
            // `timeout`, for a player that hangs or was stopped.
            let mut script = cast("timeout", part)
                .args(["-k", "5", "20", "script", "-qec", sh, "/dev/null"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            // Held to the end: `script` passes an end of file on as Ctrl-D.
            let mut typed = script.stdin.take().unwrap();
            let mut shown = script.stdout.take().unwrap();
            let (mut out, mut buf, mut ready) = (Vec::new(), [0; 4096], false);
            while let Ok(n @ 1..) = shown.read(&mut buf) {
                out.extend_from_slice(&buf[..n]);
                if !ready && out.windows(5).any(|w| w == b"READY") {
                    ready = true;
                    typed.write_all(keys.as_bytes()).unwrap();
                }
            }
            script.wait().unwrap();
            Some(between_marks(&out))
        }

        fn play(part: &str, stty: &str, keys: &str) -> Option<String> {
            on_a_pty(part, &format!("stty {stty}; exec {PLAYER}"), keys)
        }

        /// Not a test of its own: the part the environment names, if any.
        #[test]
        fn player() {
            // autorewritten
            let Ok(part) = env::var(PART) else { return };
            // Longer than `on_a_pty` waits: only for a player left alone.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(40));
                std::process::exit(1);
            });
            say("BEGIN");
            match part.as_str() {
                "raw" => play_raw(),
                "quiet" => play_quiet(),
                "quiet in raw" => play_quiet_in_raw(),
                "input" => play_input(),
                "look" => play_look(),
                "refused" => play_refused(),
                "orphan" => play_orphan(),
                "drain" => play_drain(),
                "follower" => play_follower(),
                "piped" => play_piped(),
                "typed ahead" => play_typed_ahead(),
                "no terminal" => play_no_terminal(),
                _ => panic!("no part {part}"),
            }
            say("END");
        }

        fn say(s: &str) {
            let mut out = io::stdout();
            out.write_all(s.as_bytes()).and_then(|()| out.flush()).unwrap();
        }

        fn stty(args: &str) {
            assert!(Command::new("stty").args(args.split(' ')).status().unwrap().success());
        }

        fn now() -> TermiosBuf {
            let mut t = TermiosBuf::new(0);
            ffi::get_attr(0, &mut t).unwrap();
            t
        }

        #[track_caller]
        fn assert_now(want: &TermiosBuf) {
            assert_eq!(now().fields(), want.fields());
        }

        /// Of SIGHUP (bit 0) and SIGTERM (bit 14), those with a handler.
        fn caught() -> u64 {
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let mask = status.lines().find_map(|l| l.strip_prefix("SigCgt:")).unwrap();
            u64::from_str_radix(mask.trim(), 16).unwrap() & BOTH
        }
        const BOTH: u64 = (1 << 14) | 1;

        /// SIGTERM to this process, back when its handler has run.
        fn terminate_and_wait() {
            // Never to $PPID alone: that is another program if this one is
            // killed before the shell starts.
            let id = std::process::id();
            let kill = format!("test $PPID = {id} && kill -TERM {id}");
            assert!(Command::new("sh").args(["-c", &kill]).status().unwrap().success());
            wait_until(Quiet::signalled);
        }

        #[track_caller]
        fn wait_until(seen: impl Fn() -> bool) {
            let start = Instant::now();
            while !seen() {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn read(input: &mut Input, timeout_ms: i32) -> String {
            let mut buf = [0; 4];
            match input.read(&mut buf, timeout_ms) {
                Ok(Got::Bytes(n)) => format!("{:?}", String::from_utf8_lossy(&buf[..n])),
                Ok(Got::Timeout) => "timeout".to_string(),
                Ok(Got::Interrupted) => "interrupted".to_string(),
                Ok(Got::Eof) => "eof".to_string(),
                Err(e) => e.to_string(),
            }
        }

        /// The reset bytes as `shout` makes them come out.
        fn shouted_reset(lines: Lines, caps: Caps, rows: u16, cols: u16) -> String {
            let reset = Out::reset_bytes(lines, caps, rows, cols);
            String::from_utf8(reset).unwrap().to_ascii_uppercase()
        }

        /// Raw mode's settings, but the terminal now turns output into
        /// capitals: what comes out small was sent after the original
        /// settings, which don't, were back.
        fn shout() {
            const OLCUC: ffi::Tcflag = 0o2;
            let mut t = now();
            t.t.c_oflag |= OLCUC;
            ffi::set_attr(0, ffi::TCSADRAIN, &t).unwrap();
        }

        #[test]
        fn raw_mode_is_put_back_once_after_the_reset_bytes() {
            let Some(out) = play("raw", COOKED, "") else { return };
            let (dropped, panicked) = out.split_once('|').unwrap();
            let first = shouted_reset(Lines::Dec, Caps::ALL, 30, 100);
            let second = shouted_reset(Lines::Utf8, Caps::NONE, 2, 7);
            assert_eq!(dropped, format!("A{first}B{second}C"));
            let message = panicked.strip_prefix(&shouted_reset(Lines::Ascii, Caps::ALL, 2, 7));
            let message = message.expect("the reset bytes come before the message");
            assert!(message.contains("oops") && message.ends_with('D'), "{message:?}");
        }

        fn play_raw() {
            // autorewritten
            let before = now();
            let mut raw = before;
            make_raw(&mut raw.t);
            restore();
            assert_now(&before);

            let mode = RawMode::enter(Lines::Dec, Caps::ALL).unwrap();
            assert_now(&raw);
            shout();
            say("A");
            drop(mode);
            assert_now(&before);
            say("B");

            // Entered twice: back to the first original, with the last
            // profile and the size of that moment, and only once.
            let mode = RawMode::enter(Lines::Dec, Caps::ALL).unwrap();
            shout();
            let again = RawMode::enter(Lines::Ascii, Caps::ALL).unwrap();
            assert_now(&raw);
            shout();
            again.set_reset(Lines::Utf8, Caps::NONE);
            stty("rows 2 cols 7");
            drop(mode);
            assert_now(&before);
            drop(again);
            restore();
            say("C|");

            let mode = RawMode::enter(Lines::Ascii, Caps::ALL).unwrap();
            shout();
            std::panic::catch_unwind(|| panic!("oops")).unwrap_err();
            assert_now(&before);
            drop(mode);

            // Its hook is set once only: another in its place stays alone.
            std::panic::set_hook(Box::new(|_| {}));
            let mode = RawMode::enter(Lines::Ascii, Caps::ALL).unwrap();
            std::panic::catch_unwind(|| panic!("unseen")).unwrap_err();
            let _ = std::panic::take_hook();
            assert_now(&raw);
            drop(mode);
            say("D");
        }

        #[test]
        fn fd_1_need_not_be_a_terminal() {
            let sh = format!("stty {COOKED}; {PLAYER} | cat");
            let Some(out) = on_a_pty("piped", &sh, "") else { return };
            let reset = Out::reset_bytes(Lines::Utf8, Caps::ALL, 30, 100);
            assert!(out.starts_with(&String::from_utf8(reset).unwrap()), "{out:?}");
        }

        fn play_piped() {
            // autorewritten
            let before = now();
            let there_and_back = || {
                let mode = RawMode::enter(Lines::Utf8, Caps::ALL).unwrap();
                assert!(is_raw(&now().t));
                drop(mode);
                assert_now(&before);
            };
            there_and_back();
            let quiet = Quiet::enter().unwrap();
            assert_eq!(now().t.c_lflag & ffi::ECHO, 0);
            drop(quiet);
            assert_now(&before);

            // Also when the reset bytes can't be written.
            let pipe = io::stdout().as_fd().try_clone_to_owned().unwrap();
            let full = File::options().write(true).open("/dev/full").unwrap();
            ffi::dup_onto(full.as_raw_fd(), 1).unwrap();
            there_and_back();
            ffi::dup_onto(pipe.as_raw_fd(), 1).unwrap();
        }

        /// What was typed before is still there to read; and echo, off
        /// before, stays off.
        #[test]
        fn nothing_typed_is_thrown_away() {
            let Some(out) = play("typed ahead", "sane -echo", "abc\n") else { return };
            assert!(out.ends_with(r#""abc\n""#), "{out:?}");
        }

        fn play_typed_ahead() {
            // autorewritten
            let before = now();
            say("READY");
            assert!(ffi::poll_in(0, 5000).unwrap());
            drop(RawMode::enter(Lines::Utf8, Caps::ALL).unwrap());
            assert_now(&before);
            assert!(ffi::poll_in(0, 0).unwrap(), "raw mode");
            drop(Quiet::enter().unwrap());
            assert_now(&before);
            assert!(ffi::poll_in(0, 0).unwrap(), "quiet");
            assert!(check_tty().1);
            say(&read(&mut Input::new(), 0));
        }

        #[test]
        fn quiet_is_undone_before_a_signal_ends_the_program() {
            let back = r#"test "$(stty -g)" = "$was" && echo back"#;
            let sh =
                format!("stty {COOKED}; was=$(stty -g); {PLAYER}; echo died $?; {back}; echo END");
            let Some(out) = on_a_pty("quiet", &sh, "") else { return };
            assert!(out.starts_with("quiet") && !out.contains("alive"), "{out:?}");
            assert!(out.ends_with("died 143\r\nback\r\n"), "{out:?}");
        }

        fn play_quiet() {
            // autorewritten
            let before = now();
            let mut silent = before;
            LFLAGS.iter().for_each(|bit| silent.t.c_lflag &= !bit);
            silent.t.c_cc[ffi::VMIN] = 1;
            silent.t.c_cc[ffi::VTIME] = 0;

            assert_eq!(caught(), 0);
            let quiet = Quiet::enter().unwrap();
            assert_now(&silent);
            assert_eq!((caught(), Quiet::signalled()), (BOTH, false));
            drop(quiet);
            assert_now(&before);
            assert_eq!(caught(), 0);

            // Kept: still caught after the drop, and the signal waits.
            keep_signals_caught(true);
            let quiet = Quiet::enter().unwrap();
            terminate_and_wait();
            drop(quiet);
            assert_now(&before);
            assert_eq!((caught(), ffi::take_signal()), (BOTH, Some(SIGTERM)));
            keep_signals_caught(false);
            give_back_signals();
            assert_eq!(caught(), 0);

            let quiet = Quiet::enter().unwrap();
            terminate_and_wait();
            say("quiet");
            drop(quiet);
            say("alive");
        }

        /// A password read inside raw mode, put back before the read ends.
        #[test]
        fn quiet_does_not_bring_raw_mode_back() {
            let Some(out) = play("quiet in raw", COOKED, "") else { return };
            assert!(out.contains("oops"), "{out:?}");
        }

        fn play_quiet_in_raw() {
            let before = now();
            let mode = RawMode::enter(Lines::Utf8, Caps::ALL).unwrap();
            let raw = now();
            assert!(is_raw(&raw.t));
            drop(Quiet::enter().unwrap());
            assert_now(&raw);

            let quiet = Quiet::enter().unwrap();
            restore();
            assert_now(&before);
            assert_eq!(caught(), BOTH);
            drop(quiet);
            assert_now(&before);
            assert_eq!(caught(), 0);

            // The hook puts the terminal back, then the unwinding drops
            // the `Quiet`.
            let again = RawMode::enter(Lines::Utf8, Caps::ALL).unwrap();
            let read = || {
                let _quiet = Quiet::enter().unwrap();
                panic!("oops");
            };
            std::panic::catch_unwind(read).unwrap_err();
            assert_now(&before);
            assert_eq!(caught(), 0);
            drop((again, mode));
            assert_now(&before);
        }

        #[test]
        fn input_is_read_as_it_comes() {
            let Some(out) = play("input", COOKED, "ab\rdef") else { return };
            assert_eq!(out, r#"timeout READY "ab\rd" "ef" interrupted"#);
        }

        fn play_input() {
            // autorewritten
            let mut raw = now();
            make_raw(&mut raw.t);
            ffi::set_attr(0, ffi::TCSADRAIN, &raw).unwrap();
            let mut input = Input::default();
            let start = Instant::now();
            let nothing = read(&mut input, 50);
            assert!(start.elapsed() >= Duration::from_millis(50));
            say(&format!("{nothing} READY "));
            let (four, rest) = (read(&mut input, 5000), read(&mut input, 5000));

            // To this very thread, which waits in poll, until it is seen.
            ffi::catch_hup_term();
            let thread = std::fs::read_link("/proc/thread-self").unwrap();
            let id = thread.file_name().unwrap().to_str().unwrap();
            // It ends by itself when the thread is gone.
            let kill = format!("while sleep 0.05 && kill -TERM {id}; do :; done 2>/dev/null");
            let mut killer =
                Command::new("sh").args(["-c", &kill]).stdin(Stdio::null()).spawn().unwrap();
            let signal = read(&mut input, 5000);
            killer.kill().unwrap();
            killer.wait().unwrap();
            say(&format!("{four} {rest} {signal}"));
        }

        #[test]
        fn size_and_check_tty() {
            let Some(out) = play("look", COOKED, "") else { return };
            assert_eq!(out, "");
        }

        fn play_look() {
            // autorewritten
            assert_eq!(size(), Size { rows: 30, cols: 100, assumed: false });
            for none in ["rows 0 cols 0", "rows 0 cols 9", "rows 9 cols 0"] {
                stty(none);
                assert_eq!(size(), Size { rows: 24, cols: 80, assumed: true }, "{none}");
            }
            stty("rows 1 cols 1");
            assert_eq!(size(), Size { rows: 1, cols: 1, assumed: false });
            let before = now();
            let n = before.fields().len();
            let ok = format!("check-tty: ok: raw mode set and put back, {n} fields as expected");
            assert_eq!(check_tty(), (vec![ok], true));
            assert_now(&before);
        }

        /// A background job whose shell has gone may read the settings, but
        /// setting them, or reading input, is an EIO.
        #[test]
        fn a_terminal_that_refuses() {
            let Some(out) = play("refused", "sane rows 30 cols 100", "line\n") else { return };
            let reset = Out::reset_bytes(Lines::Utf8, Caps::ALL, 30, 100);
            let want = format!("eof|{}|", String::from_utf8(reset).unwrap());
            assert!(out.ends_with(&want), "{out:?}");
        }

        fn play_refused() {
            say("READY");
            let sh = format!("exec 3<&0; BKO_TTY_TEST_SHELL=$$ {PLAYER} <&3 &");
            let mut shell = cast("sh", "orphan");
            let orphan = shell.args(["-c", &sh]).process_group(0).stdin(Stdio::inherit());
            say(&between_marks(&orphan.output().unwrap().stdout));
        }

        fn play_orphan() {
            // autorewritten
            let shell = env::var("BKO_TTY_TEST_SHELL").unwrap();
            wait_until(|| parent_id().to_string() != shell);
            // Of fd 0: fd 1 is a pipe.
            assert_eq!(size(), Size { rows: 30, cols: 100, assumed: false });
            assert_eq!(Quiet::enter().err().unwrap().raw_os_error(), Some(EIO));
            assert_eq!(caught(), 0);
            let eio = io::Error::from_raw_os_error(EIO);
            let lines = ["setting raw mode", "putting the settings back"]
                .map(|what| format!("check-tty: FAIL: {what}: {eio}"));
            assert_eq!(check_tty(), (lines.to_vec(), false));
            say(&read(&mut Input::new(), 5000));
            // Part of it may have been taken, so `enter` puts it back before
            // it returns, and nothing is left for `restore`.
            say("|");
            let refused = RawMode::enter(Lines::Utf8, Caps::ALL);
            assert_eq!(refused.err().unwrap().raw_os_error(), Some(EIO));
            say("|");
            restore();
            restore();
        }

        #[test]
        fn drain_flushes_and_leaves_a_follower_alone() {
            let Some(out) = play("drain", COOKED, "") else { return };
            assert!(out.starts_with("first, second") && out.ends_with("third, fourth"), "{out:?}");
        }

        fn play_drain() {
            // autorewritten
            assert!(ffi::session_leader());
            let before = now();
            io::stdout().write_all(b"first, ").unwrap();
            drain_if_leader();
            io::stderr().write_all(b"second").unwrap();
            assert_now(&before);
            // In the background, where setting anything would stop it.
            let mut follower = cast("sh", "follower");
            follower.args(["-c", &format!("exec {PLAYER}")]).process_group(0);
            assert!(follower.status().unwrap().success());
        }

        fn play_follower() {
            io::stdout().write_all(b"third, ").unwrap();
            drain_if_leader();
            io::stderr().write_all(b"fourth").unwrap();
        }

        #[test]
        fn without_a_terminal() {
            for (path, read) in [("/dev/null", "eof"), ("/", "Is a directory (os error 21)")] {
                let mut player = cast("sh", "no terminal");
                player.args(["-c", &format!("exec {PLAYER}")]).stdin(File::open(path).unwrap());
                assert_eq!(between_marks(&player.output().unwrap().stdout), read);
            }
        }

        fn play_no_terminal() {
            // autorewritten
            assert_eq!(size(), Size { rows: 24, cols: 80, assumed: true });
            let fail = "check-tty: FAIL: standard input is not a terminal".to_string();
            assert_eq!(check_tty(), (vec![fail], false));
            let raw = RawMode::enter(Lines::Utf8, Caps::ALL);
            assert_eq!(raw.err().unwrap().raw_os_error(), Some(ENOTTY));
            restore();
            // The signals stay as they were: default, then caught by the caller.
            for was in [0, BOTH] {
                assert_eq!(caught(), was);
                assert_eq!(Quiet::enter().err().unwrap().raw_os_error(), Some(ENOTTY));
                assert_eq!(caught(), was);
                ffi::catch_hup_term();
            }
            say(&read(&mut Input::new(), 0));
        }
    }
}
