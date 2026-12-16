//! `bko-backup run`: the start of the run sequence (docs/design/
//! bko-backup.md, "Run sequence"): Linux and root, the lock, step 0's
//! namespace, and step 1's first check, config and state readable.  The
//! rest of the run is later build steps' (BB2 to BB11); until they land,
//! a run stops here, exit 1, having backed up nothing.

use crate::exit::{Exit, Stop};
use crate::{lock, ns, state};
use std::path::Path;

/// What a started run holds.  The lock goes with it; the namespace and
/// its mounts go with the process.
#[derive(Debug)]
pub struct Started {
    pub lock: lock::Lock,
    pub namespace: ns::Namespace,
    pub state: state::State,
}

/// The run up to the end of what is built, saying each step on standard
/// error (SAY).
///
/// # Errors
///
/// Why the run stopped: not Linux or not root (3, refused as in setup
/// step 1), another run holds the lock (4), no namespace (1), not set up
/// or bad config (2).
pub fn start(say: &mut dyn FnMut(&str)) -> Result<Started, Stop> {
    if !cfg!(target_os = "linux") {
        return Err(Stop::new(
            Exit::Refused,
            "not_linux",
            "backs up a running Linux system only",
        ));
    }
    if bko_holt::sys::euid() != 0 {
        return Err(Stop::new(Exit::Refused, "not_root", "run it as root"));
    }
    let lock = match lock::take(Path::new(lock::LOCK_DIR), lock::LOCK_FILE) {
        Ok(Some(l)) => l,
        Ok(None) => {
            return Err(Stop::new(
                Exit::Deferred,
                "busy",
                format!(
                    "another bko-backup run holds {}/{}",
                    lock::LOCK_DIR,
                    lock::LOCK_FILE
                ),
            ));
        }
        Err(e) => return Err(Stop::new(Exit::Failed, "lock_failed", e)),
    };
    let namespace = ns::enter().map_err(|e| Stop::new(Exit::Failed, "namespace_failed", e))?;
    say(&format!(
        "in a private mount namespace ({}; init's {}), {} a tmpfs of its own",
        namespace.id,
        namespace.init,
        namespace.run_dir.display()
    ));
    let state = state::load(Path::new(state::STATE_DIR))?;
    say(&format!(
        "machine {}, {} recorded disk(s)",
        state.install_id,
        state.config.disks.len()
    ));
    Ok(Started {
        lock,
        namespace,
        state,
    })
}
