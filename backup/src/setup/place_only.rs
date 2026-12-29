//! `bko-backup install [--switch]` (docs/design/distribution.md, "Built
//! (DI4)"): a tarball's bundle put in `/usr/local/lib/backotter`, or over
//! an older one, as `setup` does it (install.rs), and nothing more.  It
//! asks nothing and touches no settings, timer or cron file.  So an upgrade
//! doesn't ask setup's questions again: backotter-get runs this.
//!
//! Run from the installed folder, or with the same bundle, it copies
//! nothing, but makes the links and removes what a killed install left.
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
/// Exit 3: as `Places::for_install`; or the folder holds others' files
/// too; or it is the first install here, and
/// setup would refuse this system (`special::check`, the dump).  Exit 4:
/// a run, a check or setup has the lock.  Exit 1: as `install::stage` and
/// `Staged::commit`.
pub fn place_only(h: &mut dyn SetupHost, switch: bool, rep: &mut Report) -> Result<(), Stop> {
    let (exe, bytes) = h.running()?;
    let places = h.places();
    let first = places.for_install(&exe, switch)?;
    h.start(Start::Setup, &mut |_| {})?;
    let folder = exe
        .parent()
        .ok_or_else(|| failed("bundle", "the running program has no folder"))?;
    let src = install::find(folder, install::arch())?;
    // A system that setup refuses gets no copy.  (A switch is no first
    // install, and an upgrade is never refused for this.)
    if first && !switch {
        rep.say("reading the layout (bko-holt dump)");
        crate::special::check(&dump(h, &[])?, &h.special())?;
    }
    let links = h.links();
    let home = places.folder(Kind::Local);
    let staged = install::stage(&src, home, links.as_ref(), &bytes)?;
    stopped(h.stop_flag())?;
    // (A package may have come since.)
    places.for_install(&exe, switch)?;
    for l in staged.commit(links.as_ref())? {
        rep.say(&l);
    }
    for l in install::clear_leftovers(home)? {
        rep.say(&l);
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
