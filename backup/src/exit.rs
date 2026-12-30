//! bko-backup's exit statuses (docs/design/bko-backup.md, "CLI"), and the
//! reason a command stopped before its result.

/// What a command's exit status says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// 0: the backup was made and read back (or the command did its job).
    Checked,
    /// 1: failed; a snapshot already saved stays `bko-unchecked`.  Also what
    /// 0 becomes when the command's answer couldn't be written on standard
    /// output (lib.rs `answer`).
    Failed,
    /// 2: bad arguments or config.
    Usage,
    /// 3: refused, and said why: an unsupported system or layout, an
    /// uncovered file system, a token-only LUKS volume, another machine's
    /// repository.
    Refused,
    /// 4: deferred (target absent, system busy, another run): the timer
    /// tries again.
    Deferred,
    /// 5: checked, but files that couldn't be read were left out
    /// (`partial:N`).
    Partial,
    /// 6: the repository is damaged; runs stop until `check --repair`.
    Damaged,
}

impl Exit {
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
        match self {
            Self::Checked => 0,
            Self::Failed => 1,
            Self::Usage => 2,
            Self::Refused => 3,
            Self::Deferred => 4,
            Self::Partial => 5,
            Self::Damaged => 6,
        }
    }
}

/// Why a command stopped: its exit status, a short code for `--json`'s
/// error document, and the line said on standard error (without
/// "bko-backup: " before it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub exit: Exit,
    pub code: &'static str,
    pub text: String,
}

impl Stop {
    pub fn new(exit: Exit, code: &'static str, text: impl Into<String>) -> Self {
        Stop {
            exit,
            code,
            text: text.into(),
        }
    }

    /// A command, or the rest of one, that a later build step makes.  It
    /// fails (exit 1) rather than pretend: nothing was backed up.
    pub fn not_built(what: &str, step: &str) -> Self {
        Stop::new(
            Exit::Failed,
            "not_built",
            format!(
                "{what} is not built yet (build step {step} of docs/design/bko-backup.md); nothing was done"
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_the_spec_s() {
        let codes: Vec<u8> = Exit::ALL.iter().map(|e| e.code()).collect();
        assert_eq!(codes, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn not_built_fails() {
        let s = Stop::not_built("bko-backup setup", "BB7");
        assert_eq!(s.exit, Exit::Failed);
        assert_eq!(s.code, "not_built");
        assert!(s.text.contains("BB7"), "{}", s.text);
    }
}
