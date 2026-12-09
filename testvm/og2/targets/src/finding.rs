//! An oracle's finding: what a differential, a round trip, an invariant or
//! a planted secret's survival found, beside the crashes libFuzzer sees
//! itself.  Its fields are the signature's inputs for an oracle finding
//! (docs/design/ottergrind2.md §5.2): the oracle's id, the first differing
//! field's path pattern (indices replaced), the value's class, and the
//! module the oracle names.
//!
//! Under libFuzzer a finding is raised as a panic whose message is its
//! `Display` (`OG2-FINDING oracle=.. path=.. class=.. module=..: detail`),
//! which `sig::parse` reads back.  A low-priority one (a `weak-refusal`)
//! is noted in `JOB/weak.tsv` instead and the input passes.

use std::fmt;
use std::io::Write as _;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The oracle: `mem-file`, `round-trip`, `invariant`, `secret`, ...
    pub oracle: String,
    /// Where the outputs first differ, indices replaced by `N`.
    pub path: String,
    /// The value class: empty, max, negative, non-utf8, control, ...
    pub class: String,
    /// The module the oracle names (`probe`, `load`, `redact`, `text`, ...).
    pub module: String,
    /// What was seen, for the log (not part of the signature).
    pub detail: String,
}

pub type Verdict = Result<(), Finding>;

/// The marker that starts a finding's panic message.
pub const MARK: &str = "OG2-FINDING";

impl Finding {
    pub fn new(oracle: &str, path: &str, class: &str, module: &str, detail: impl Into<String>) -> Finding {
        Finding {
            oracle: oracle.into(),
            path: indices_out(path),
            class: class.into(),
            module: module.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{MARK} oracle={} path={} class={} module={}: {}",
            self.oracle, self.path, self.class, self.module, self.detail
        )
    }
}

/// A path pattern: every run of digits replaced by `N` (`parts[3].uuid`
/// is `parts[N].uuid`); spaces become `_` so the field stays one word.
pub fn indices_out(path: &str) -> String {
    let mut out = String::new();
    let mut in_digits = false;
    for c in path.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('N');
            }
            in_digits = true;
        } else {
            in_digits = false;
            out.push(if c.is_whitespace() { '_' } else { c });
        }
    }
    if out.is_empty() {
        "-".into()
    } else {
        out
    }
}

/// A value's class for a signature: what kind of value made the oracle
/// fail, not the value.
pub fn class_of(v: &str) -> &'static str {
    if v.is_empty() {
        "empty"
    } else if v.contains('\u{fffd}') {
        "non-utf8"
    } else if v.chars().any(char::is_control) {
        "control"
    } else if v.starts_with('-') && v[1..].chars().all(|c| c.is_ascii_digit()) && v.len() > 1 {
        "negative"
    } else if v.chars().all(|c| c.is_ascii_digit()) {
        if v.len() >= 10 {
            "big"
        } else {
            "number"
        }
    } else if !v.is_ascii() {
        "non-ascii"
    } else if v.len() > 255 {
        "long"
    } else {
        "text"
    }
}

/// The first place two texts differ: (byte offset, a short excerpt of
/// each there).
pub fn first_difference(a: &str, b: &str) -> (usize, String, String) {
    let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let cut = |s: &str| {
        let start = at.saturating_sub(40);
        let mut s0 = start;
        while s0 > 0 && !s.is_char_boundary(s0) {
            s0 -= 1;
        }
        let mut e = (at + 80).min(s.len());
        while e < s.len() && !s.is_char_boundary(e) {
            e += 1;
        }
        s.get(s0..e).unwrap_or("").to_string()
    };
    (at, cut(a), cut(b))
}

static WEAK: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A low-priority finding (a refusal with no code, `weak-refusal`):
/// written once per KIND to `$OG2_JOB_DIR/weak.tsv` with the first input
/// that showed it (`weak/KIND.bin`); the input passes.  Returns whether it
/// was new to this process.
pub fn weak(target: &str, kind: &str, detail: &str, input: &[u8]) -> bool {
    let key = format!("{target}\t{kind}");
    {
        let Ok(mut seen) = WEAK.lock() else { return false };
        if seen.contains(&key) {
            return false;
        }
        seen.push(key.clone());
    }
    if let Some(dir) = std::env::var_os("OG2_JOB_DIR") {
        let dir = std::path::PathBuf::from(dir);
        let name = indices_out(kind).replace(['/', '\t'], "_");
        let _ = std::fs::create_dir_all(dir.join("weak"));
        let _ = std::fs::write(dir.join("weak").join(format!("{target}-{name}.bin")), input);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("weak.tsv")) {
            let d: String = detail.chars().map(|c| if c == '\t' || c == '\n' { ' ' } else { c }).take(300).collect();
            let _ = writeln!(f, "{key}\t{d}");
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_patterns() {
        let f = Finding::new("mem-file", "parts[12].uuid", "differs", "probe", "x");
        assert_eq!(f.to_string(), "OG2-FINDING oracle=mem-file path=parts[N].uuid class=differs module=probe: x");
        assert_eq!(indices_out(""), "-");
        assert_eq!(class_of(""), "empty");
        assert_eq!(class_of("-12"), "negative");
        assert_eq!(class_of("a\u{1b}b"), "control");
    }

    #[test]
    fn first_difference_finds_it() {
        let (at, a, b) = first_difference("abcdef", "abcxef");
        assert_eq!(at, 3);
        assert!(a.contains("abcdef") && b.contains("abcxef"));
    }
}
