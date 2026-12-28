//! `bko-rescue --ui=pipe`'s session (docs/design/ui.md, "bko-rescue-gui:
//! the pipe protocol and the skin", "The Rust side" and "Shell and plain
//! mode under the GUI"): the fds moved, the handshake, the app as `run`
//! runs it, the shell's notice in the shell's place, and the bye.
//!
//! Beside `app::run`, not in it, so the terminal's path is untouched; the
//! session's setup is the same few lines.  No `Facts::gather` (it reads
//! the terminal): `Where` is this OS, neither ssh nor serial.

use std::io::Write as _;

use crate::app::{self, sys, App, Exit, Opts, Where};
use crate::term::ffi;
use crate::term::profile::Os;

use super::wire::{FdWire, Wire};
use super::{End, Hello, Pipe};

/// The signals the session catches, as `app::run`'s.
const SIGS: &[i32] = &[ffi::SIGINT, ffi::SIGQUIT, ffi::SIGHUP, ffi::SIGTERM];

/// The exit status when the handshake failed, or FAULTS_MAX faults came
/// in a row.
pub const EXIT_PROTOCOL: i32 = 3;

/// `bko-rescue --ui=pipe`: the exit status.
pub fn run_pipe(opts: Opts) -> i32 {
    crate::term::tty::keep_signals_caught(true);
    ffi::catch(SIGS);
    let code = match FdWire::take_std() {
        Ok(w) => session(&mut Pipe::new(w), opts, app::session_base, Os::this()),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "bko-rescue: --ui=pipe: {}", crate::text::ascii(&e.to_string()));
            1
        }
    };
    crate::term::tty::keep_signals_caught(false);
    ffi::default(SIGS);
    ffi::raise_pending();
    code
}

/// How the session ends: its exit status, and the bye still to send (None
/// when it was sent already, or can't be).  The bye goes last, after the
/// session's files are wiped, so a GUI that sees it may let go at once.
pub struct Ending {
    pub code: i32,
    pub bye: Option<&'static str>,
}

/// A signal caught: its exit status, the flag taken (so `run_pipe`
/// raises nothing more).
fn by_signal() -> Ending {
    let code = ffi::take_signal().map_or(128 + ffi::SIGTERM, |s| 128 + s);
    Ending { code, bye: Some("signal") }
}

/// The exit status a Quit gives, by why the pipe ended; and the bye, where
/// one can still be sent.
fn quit_code<W: Wire>(pipe: &mut Pipe<W>) -> Ending {
    // The app quit with no word from the pipe: a signal it saw first.
    let end = match pipe.end() {
        None if ffi::signal_pending() => Some(End::Signal),
        e => e,
    };
    match end {
        None | Some(End::Quit) => Ending { code: 0, bye: Some("quit") },
        Some(End::Signal) => by_signal(),
        // As a hang-up would.
        Some(End::Eof) => Ending { code: 128 + ffi::SIGHUP, bye: Some("quit") },
        Some(End::Epipe) => Ending { code: 128 + ffi::SIGHUP, bye: None },
        // Its bye is sent.
        Some(End::Version | End::Faults) => Ending { code: EXIT_PROTOCOL, bye: None },
    }
}

/// The handshake, then the app on `pipe` until it is done; the bye last.
pub fn session<W: Wire>(pipe: &mut Pipe<W>, opts: Opts, base: impl FnOnce() -> Result<std::path::PathBuf, String>, os: Os) -> i32 {
    match pipe.hello(opts.dry_run, env!("CARGO_PKG_VERSION"), ffi::OS) {
        Hello::Ok => {}
        Hello::Failed => return EXIT_PROTOCOL,
        Hello::Signal => {
            let e = quit_code(pipe);
            return say_bye(pipe, e);
        }
    }
    let base = match base() {
        Ok(b) => b,
        Err(e) => {
            pipe.wire.note(&format!("bko-rescue: {}: {}", app::strings::NO_RAM_FOR_SECRETS, crate::text::ascii(&e)));
            pipe.bye("done", 1);
            return 1;
        }
    };
    let session = match sys::Session::new(&base) {
        Ok(s) => s,
        Err(e) => {
            pipe.wire.note(&format!("bko-rescue: {}: {}: {}", app::strings::SESSION_FAILED, base.display(), crate::text::ascii(&e.to_string())));
            pipe.bye("done", 1);
            return 1;
        }
    };
    let scratch = session.dir.clone();
    let real = sys::RealSys::new(base, scratch);
    let mut app = App::new(Box::new(real), session, opts, Where { os, ssh: false, serial: false });
    let ending = drive(&mut app, pipe);
    // As `run`: the scan's mounts, then the session's files, wiped; only
    // then the bye.
    end(&mut app);
    drop(app);
    say_bye(pipe, ending)
}

/// What `run` does at its end, too: the scan's mounts given back.
pub fn end(app: &mut App) {
    app.release_at_end();
}

fn say_bye<W: Wire>(pipe: &mut Pipe<W>, e: Ending) -> i32 {
    if let Some(why) = e.bye {
        pipe.bye(why, e.code);
    }
    e.code
}

/// The app on `pipe`, with the shell's notice for a shell: how it ended,
/// the bye not yet sent.
pub fn drive<W: Wire>(app: &mut App, pipe: &mut Pipe<W>) -> Ending {
    loop {
        match app.run(pipe) {
            // The GUI says there is no shell here; then the same step.
            Exit::Shell => {
                if !pipe.shell() {
                    return quit_code(pipe);
                }
            }
            // A signal that came as it finished ends it, as `run_pipe`
            // would raise it: the bye says so.
            Exit::Done(_) if ffi::signal_pending() => return by_signal(),
            Exit::Done(c) => return Ending { code: c, bye: Some("done") },
            Exit::Quit => return quit_code(pipe),
            // The pipe never answers Plain.
            Exit::Plain => {
                pipe.wire.note("bko-rescue: --ui=pipe: the app asked for plain mode, which the pipe never answers");
                return Ending { code: 1, bye: Some("done") };
            }
        }
    }
}
