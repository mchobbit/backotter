//! `bko-rescue --ui=pipe` from start to end: the handshake, the app with its
//! dialogs on the pipe, a notice where it wants a shell, and the bye
//! (docs/design/ui.md, "bko-rescue-gui: the pipe protocol and the skin",
//! "The Rust side" and "Shell and plain mode under the GUI").
//!
//! Beside `app::run`, not in it, so the terminal's path is untouched; the
//! few lines that set up the session are in both.

use std::path::PathBuf;

use crate::app::{self, sys, App, Exit, Opts, Where};
use crate::term::ffi;
use crate::term::profile::Os;
use crate::text::ascii;

use super::wire::{FdWire, Wire};
use super::{End, Hello, Pipe};

/// The signals the session catches, as `app::run`'s.
const SIGS: &[i32] = &[ffi::SIGINT, ffi::SIGQUIT, ffi::SIGHUP, ffi::SIGTERM];

/// The exit status when the handshake failed, or FAULTS_MAX faults came
/// in a row.
pub const EXIT_PROTOCOL: i32 = 3;

/// `bko-rescue --ui=pipe`: the exit status.
pub fn run_pipe(opts: Opts) -> i32 {
    // autorewritten
    crate::term::tty::keep_signals_caught(true);
    ffi::catch(SIGS);
    let code = match FdWire::take_std() {
        Ok(w) => session(&mut Pipe::new(w), opts, app::session_base, Os::this()),
        Err(e) => {
            eprintln!("bko-rescue: --ui=pipe: {}", ascii(&e.to_string()));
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

/// Ended by the signal that was caught.  It is taken here, so `run_pipe`
/// doesn't raise it again.
fn by_signal() -> Ending {
    let sig = ffi::take_signal().unwrap_or(ffi::SIGTERM);
    Ending { code: 128 + sig, bye: Some("signal") }
}

/// How a Quit ends the session, by why the pipe ended.
fn quit_code<W: Wire>(pipe: &mut Pipe<W>) -> Ending {
    // autorewritten
    match pipe.end() {
        Some(End::Signal) => by_signal(),
        // Only if the app quit by itself; today a Quit is always the pipe's.
        None if ffi::signal_pending() => by_signal(),
        None | Some(End::Quit) => Ending { code: 0, bye: Some("quit") },
        // The GUI is gone: the status a hang-up gives.
        Some(End::Eof) => Ending { code: 128 + ffi::SIGHUP, bye: Some("quit") },
        Some(End::Epipe) => Ending { code: 128 + ffi::SIGHUP, bye: None },
        // Its bye is sent.
        Some(End::Version | End::Faults) => Ending { code: EXIT_PROTOCOL, bye: None },
    }
}

/// The handshake, then the app on `pipe` until it is done; the bye last.
pub fn session<W: Wire>(pipe: &mut Pipe<W>, opts: Opts, base: impl FnOnce() -> Result<PathBuf, String>, os: Os) -> i32 {
    // autorewritten
    match pipe.hello(opts.dry_run, env!("CARGO_PKG_VERSION"), ffi::OS) {
        Hello::Ok => {}
        // Its bye is sent, or can't be.
        Hello::Failed => return EXIT_PROTOCOL,
        Hello::Signal => return say_bye(pipe, by_signal()),
    }
    let mut app = match open_app(opts, base, os) {
        Ok(app) => app,
        Err(why) => {
            pipe.wire.note(&format!("bko-rescue: {why}"));
            return say_bye(pipe, Ending { code: 1, bye: Some("done") });
        }
    };
    let ending = drive(&mut app, pipe);
    // As `run`: the scan's mounts but the chosen repository's, then the
    // session's files, wiped; only then the bye.
    app.release_stores();
    drop(app);
    say_bye(pipe, ending)
}

fn say_bye<W: Wire>(pipe: &mut Pipe<W>, e: Ending) -> i32 {
    if let Some(why) = e.bye {
        pipe.bye(why, e.code);
    }
    e.code
}

/// The app, with a new session directory under `base` for its files; Err:
/// what to tell the user.
fn open_app(opts: Opts, base: impl FnOnce() -> Result<PathBuf, String>, os: Os) -> Result<App, String> {
    let base = base().map_err(|e| format!("{}: {}", app::strings::NO_RAM_FOR_SECRETS, ascii(&e)))?;
    let session = sys::Session::new(&base)
        .map_err(|e| format!("{}: {}: {}", app::strings::SESSION_FAILED, base.display(), ascii(&e.to_string())))?;
    let real = sys::RealSys::new(base, session.dir.clone());
    // Not `Where::of`, whose facts are the terminal's: there is none here.
    Ok(App::new(Box::new(real), session, opts, Where { os, ssh: false, serial: false }))
}

/// The app on `pipe`, with the shell's notice for a shell: how it ended,
/// the bye not yet sent.
pub fn drive<W: Wire>(app: &mut App, pipe: &mut Pipe<W>) -> Ending {
    // autoreviewed: original kept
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
            Exit::Plain => {
                pipe.wire.note("bko-rescue: --ui=pipe: the app asked for plain mode, which the pipe never answers");
                return Ending { code: 1, bye: Some("done") };
            }
        }
    }
}
