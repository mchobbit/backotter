//! bko-backup's exit statuses (docs/design/bko-backup.md, "CLI"), and the
//! reason a command stopped before its result.

/// What a command's exit status says; the numbers are the statuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The backup was made and read back (or the command did its job).
    Checked = 0,
    /// Failed.  A snapshot saved but not yet checked stays `bko-unchecked`.
    /// Also what 0 becomes when the command's answer couldn't be written on
    /// standard output (lib.rs `answer`).
    Failed = 1,
    /// Bad arguments or config.
    Usage = 2,
    /// Refused, and said why: an unsupported system or layout, an uncovered
    /// file system, a token-only LUKS volume, another machine's repository.
    Refused = 3,
    /// Put off (target absent, system busy, another run): the timer tries
    /// again.
    Deferred = 4,
    /// Checked, but files that couldn't be read were left out (`partial:N`).
    Partial = 5,
    /// The repository is damaged; runs stop until `check --repair`.
    Damaged = 6,
}

impl Exit {
    /// Every status, from 0 up.
    pub const ALL: [Self; 7] = [
        Self::Checked,
        Self::Failed,
        Self::Usage,
        Self::Refused,
        Self::Deferred,
        Self::Partial,
        Self::Damaged,
    ];

    /// The process's exit status.
    pub const fn code(self) -> u8 {
        self as u8
    }
}

/// Why a command stopped before its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub exit: Exit,
    /// A short name for the reason, for `--json`'s documents and a run's
    /// result.
    pub code: &'static str,
    /// What standard error says after "bko-backup: "; it can be several lines.
    pub text: String,
}

impl Stop {
    pub fn new(exit: Exit, code: &'static str, text: impl Into<String>) -> Self {
        let text = text.into();
        Self { exit, code, text }
    }

    /// For WHAT, a command or the rest of one, that build step STEP is still
    /// to make: it fails rather than pretend that something was backed up.
    pub fn not_built(what: &str, step: &str) -> Self {
        let text = format!(
            "{what} is not built yet (build step {step} of docs/design/bko-backup.md); \
             nothing was done"
        );
        Self::new(Exit::Failed, "not_built", text)
    }
}

#[cfg(test)]
mod tests {
    use super::{Exit, Stop};

    /// The statuses that the timer's unit, scripts and people go by.
    #[test]
    fn each_status_has_its_number() {
        // autorewritten
        let documented = [
            (Exit::Checked, 0),
            (Exit::Failed, 1),
            (Exit::Usage, 2),
            (Exit::Refused, 3),
            (Exit::Deferred, 4),
            (Exit::Partial, 5),
            (Exit::Damaged, 6),
        ];
        assert_eq!(Exit::ALL.map(|exit| (exit, exit.code())), documented);
    }

    #[test]
    fn a_stop_keeps_what_it_is_given() {
        let text = "no drive\nplug it in\n";
        let want = Stop {
            exit: Exit::Deferred,
            code: "target_absent",
            text: text.to_string(),
        };
        assert_eq!(Stop::new(Exit::Deferred, "target_absent", text), want);
    }

    #[test]
    fn what_is_not_built_fails() {
        let text = "bko-backup setup is not built yet \
                    (build step BB7 of docs/design/bko-backup.md); nothing was done";
        assert_eq!(
            Stop::not_built("bko-backup setup", "BB7"),
            Stop::new(Exit::Failed, "not_built", text)
        );
    }
}
