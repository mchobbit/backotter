//! `bko-backup install [--switch]` (docs/design/distribution.md, "Built
//! (DI4)"): a tarball's bundle put in `/usr/local/lib/backotter`, or over
//! an older one, as `setup` does it (install.rs), and nothing more.  It
//! asks nothing and touches no settings, timer or cron file, so an upgrade
//! doesn't ask setup's questions again: backotter-get runs this.
//!
//! Run from the installed folder, or with the same bundle, it copies
//! nothing, but still makes the links and removes what a killed install left.
//!
//! With `--switch` the package's bundle may be there: backotter-get has the
//! service start this one, then removes the package.

use super::{SetupHost, dump, failed, install, stopped};
use crate::exit::Stop;
use crate::run::Start;
use crate::run::place::Kind;
use crate::run::report::Report;

// DECISION(install-without-setup): `bko-backup install` upgrades the tarball's copy without
// setup's questions. Alternative: run setup again at each upgrade, or let the script move the
// folders itself. Default, not asked.

/// `bko-backup install` over H.
///
/// # Errors
///
/// - Exit 3: as `Places::for_install`; the folder holds others' files too;
///   or it is the first install here, and setup would refuse this system
///   (`special::check`, the dump).
/// - Exit 4: a run, a check or setup has the lock.
/// - Exit 1: the running program, its bundle or the layout can't be read, or
///   the lock or a private mount namespace not had; as `install::stage`,
///   `Staged::commit` and `install::clear_leftovers`; or a signal came before
///   the bundle was put in place.
pub fn place_only(h: &mut dyn SetupHost, switch: bool, rep: &mut Report) -> Result<(), Stop> {
    // autorewritten
    let (exe, bytes) = h.running()?;
    let places = h.places();
    let first = places.for_install(&exe, switch)?;
    h.start(Start::Setup, &mut |_| {})?;

    let folder = exe
        .parent()
        .ok_or_else(|| failed("bundle", "the running program has no folder"))?;
    let bundle = install::find(folder, install::arch())?;
    // A system that setup refuses gets no copy.  An upgrade is never refused
    // for this, nor is a switch: the package's is in use here already.
    if first && !switch {
        rep.say("reading the layout (bko-holt dump)");
        let layout = dump(h, &[])?;
        crate::special::check(&layout, &h.special())?;
    }

    let home = places.folder(Kind::Local);
    let links = h.links();
    let staged = install::stage(&bundle, home, links.as_ref(), &bytes)?;
    // The last moment to stop with nothing changed.
    stopped(h.stop_flag())?;
    // Asked again: a package may have come while the bundle was written.
    places.for_install(&exe, switch)?;
    for line in staged.commit(links.as_ref())? {
        rep.say(&line);
    }
    for line in install::clear_leftovers(home)? {
        rep.say(&line);
    }
    Ok(())
}

/// `bko-backup install` on this machine.
///
/// # Errors
///
/// As `place_only`; not as root, or off Linux, refused.
pub fn on_this_machine(switch: bool, rep: &mut Report) -> Result<(), Stop> {
    #[cfg(target_os = "linux")]
    {
        // (Before the folders are looked at: `start` asks it after.)
        if bko_holt::sys::euid() != 0 {
            return Err(Stop::new(
                crate::exit::Exit::Refused,
                "not_root",
                "run it as root",
            ));
        }
        place_only(&mut crate::run::live::System::default(), switch, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (switch, rep);
        Err(Stop::new(
            crate::exit::Exit::Refused,
            "not_linux",
            "BackOtter is installed on Linux only",
        ))
    }
}
