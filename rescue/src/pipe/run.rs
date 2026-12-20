//! `bko-rescue --ui=pipe`'s session (docs/design/ui.md, "bko-rescue-gui:
//! the pipe protocol and the skin", "The Rust side" and "Shell and plain
//! mode under the GUI"): the fds moved, the handshake, the app as `run`
//! runs it, the shell's notice in the shell's place, and the bye.
//!
//! Beside `app::run`, not in it, so the terminal's path is untouched; the
//! session's setup is the same few lines.  No `Facts::gather` (it reads
//! the terminal): `Where` is this OS, neither ssh nor serial.

use crate::app::{self, sys, App, Exit, Opts, Where};
use crate::term::ffi;
use crate::term::profile::Os;

use super::wire::{FdWire, Wire};
use super::{End, Hello, Pipe};

/// The signals the session catches, as `app::run`'s.
const SIGS: &[i32] = &[ffi::SIGINT, ffi::SIGHUP, ffi::SIGTERM];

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
            eprintln!("bko-rescue: --ui=pipe: {}", crate::text::ascii(&e.to_string()));
            1
        }
    };
    crate::term::tty::keep_signals_caught(false);
    ffi::default(SIGS);
    ffi::raise_pending();
    code
}

/// The exit status a Quit gives, by why the pipe ended; and the bye, where
/// one can still be sent.
fn quit_code<W: Wire>(pipe: &mut Pipe<W>) -> i32 {
    // The app quit with no word from the pipe: a signal it saw first.
    let end = match pipe.end() {
        None if ffi::signal_pending() => Some(End::Signal),
        e => e,
    };
    match end {
        None | Some(End::Quit) => {
            pipe.bye("quit", 0);
            0
        }
        Some(End::Signal) => {
            let code = ffi::take_signal().map_or(128 + ffi::SIGTERM, |s| 128 + s);
            pipe.bye("signal", code);
            code
        }
        // As a hang-up would.
        Some(End::Eof) => {
            pipe.bye("quit", 128 + ffi::SIGHUP);
            128 + ffi::SIGHUP
        }
        Some(End::Epipe) => 128 + ffi::SIGHUP,
        // Its bye is sent.
        Some(End::Version | End::Faults) => EXIT_PROTOCOL,
    }
}

/// The handshake, then the app on `pipe` until it is done.
pub fn session<W: Wire>(pipe: &mut Pipe<W>, opts: Opts, base: impl FnOnce() -> Result<std::path::PathBuf, String>, os: Os) -> i32 {
    match pipe.hello(opts.dry_run, env!("CARGO_PKG_VERSION"), ffi::OS) {
        Hello::Ok => {}
        Hello::Failed => return EXIT_PROTOCOL,
        Hello::Signal => return quit_code(pipe),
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
    let code = drive(&mut app, pipe);
    // As `run`: the scan's mounts but the chosen repository's, then the
    // session's files, wiped.
    app.release_stores();
    drop(app);
    code
}

/// The app on `pipe`, with the shell's notice for a shell: the exit
/// status, its bye sent.
pub fn drive<W: Wire>(app: &mut App, pipe: &mut Pipe<W>) -> i32 {
    loop {
        match app.run(pipe) {
            // The GUI says there is no shell here; then the same step.
            Exit::Shell => {
                if !pipe.shell() {
                    return quit_code(pipe);
                }
            }
            Exit::Done(c) => {
                pipe.bye("done", c);
                return c;
            }
            Exit::Quit => return quit_code(pipe),
            // The pipe never answers Plain.
            Exit::Plain => {
                pipe.wire.note("bko-rescue: --ui=pipe: the app asked for plain mode, which the pipe never answers");
                pipe.bye("done", 1);
                return 1;
            }
        }
    }
}
