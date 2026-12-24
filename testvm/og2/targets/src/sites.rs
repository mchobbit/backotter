//! The bugs a fuzz job has recorded already (docs/design/ottergrind2.md
//! §4.1, "After a finding"): libFuzzer ends at its first crash, og2lib's
//! fuzz.py records it and starts the fuzzer again, and the panic hook
//! (`known`) survives the recorded panics and findings from then on, as it
//! does `known.tsv`'s, so one easy bug doesn't end every run.
//!
//! Only in a fuzz job (`$OG2_JOB_DIR`), two files each way:
//!
//!   site.tsv       written by the hook just before it lets a panic abort:
//!                  KEY, SITE, PLACE (one line)
//!   sites.tsv      read once per process: the job's recorded ones, KEY or
//!                  SITE, then PLACE
//!   site-hits.tsv  this process's hits of them: count, KEY or SITE
//!
//! What counts as the same bug, never a wider thing than its SIG (§5.2):
//! KEY is the panic's file, line and column with its SIG's inputs (the
//! message with its numbers out, the top 3 own frames of its backtrace);
//! another line, message or caller is another KEY and aborts.  SITE leaves
//! the message out: fuzz.py lists it only once a place has shown several
//! (a message that quotes the input would make every hit a new bug).  An
//! oracle's finding has no place: its KEY and SITE are its SIG.

use std::backtrace::Backtrace;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::finding::MARK;
use crate::sig::{self, Parsed};

/// A panic as the job's lists name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub key: String,
    pub site: String,
    pub place: String,
}

/// PLACE of an oracle's finding (raised by `fuzz`, wherever it was found).
const ORACLE: &str = "oracle";

/// FILE:LINE:COL from the repo root, or `oracle` for a finding's panic.
pub fn place_of(file: &str, line: u32, col: u32, msg: &str) -> String {
    if msg.starts_with(MARK) {
        return ORACLE.into();
    }
    format!("{}:{line}:{col}", sig::repo_path(file)).replace(['\t', '\n', '\r'], " ")
}

/// The site of a panic at PLACE with MSG, TRACE its backtrace.
pub fn site_of(place: &str, msg: &str, trace: &str) -> Site {
    let p = sig::parse(&format!("panicked at {place}:\n{msg}\n\n{trace}"));
    let (key, site) = match &p {
        Some(o @ Parsed::Oracle(_)) => (o.sig(), o.sig()),
        Some(c @ Parsed::Crash(f)) => {
            (sig::sig_of(&format!("{place}\n{}", c.canonical())), sig::sig_of(&format!("{place}\n{}", f.frames.join("\n"))))
        }
        None => (sig::sig_of(&format!("{place}\n{msg}")), sig::sig_of(place)),
    };
    Site { key, site, place: place.into() }
}

fn job_dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("OG2_JOB_DIR").map(PathBuf::from)).as_ref()
}

/// sites.tsv's rows, (KEY or SITE, PLACE); none outside a job.
fn rows() -> &'static [(String, String)] {
    static ROWS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let text = job_dir().and_then(|d| std::fs::read_to_string(d.join("sites.tsv")).ok()).unwrap_or_default();
        text.lines().filter_map(|l| l.split_once('\t')).map(|(k, p)| (k.to_string(), p.to_string())).collect()
    })
}

struct Hits {
    counts: Vec<u64>,
    written: Option<Instant>,
}

static HITS: Mutex<Hits> = Mutex::new(Hits { counts: Vec::new(), written: None });

fn count(i: usize) {
    let (Some(dir), Ok(mut h)) = (job_dir(), HITS.lock()) else { return };
    h.counts.resize(rows().len(), 0);
    h.counts[i] += 1;
    if h.counts[i] == 1 || h.written.is_none_or(|w| w.elapsed().as_secs() >= 1) {
        let t: String =
            h.counts.iter().zip(rows()).filter(|&(n, _)| *n > 0).map(|(n, (k, _))| format!("{n}\t{k}\n")).collect();
        let tmp = dir.join(".site-hits.tsv.tmp");
        if std::fs::write(&tmp, t).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("site-hits.tsv"));
        }
        h.written = Some(Instant::now());
    }
}

/// The hook's question about a panic known.tsv doesn't name: whether the job
/// has recorded it and it can be survived here (CAUGHT: a `known::catch` is
/// on this thread's stack), counted then.  When not, site.tsv says what is
/// about to abort.
pub fn recorded(file: &str, line: u32, col: u32, msg: &str, caught: bool) -> bool {
    let Some(dir) = job_dir() else { return false };
    let place = place_of(file, line, col, msg);
    let trace = if place == ORACLE { String::new() } else { Backtrace::force_capture().to_string() };
    let s = site_of(&place, msg, &trace);
    if caught {
        if let Some(i) = rows().iter().position(|(k, _)| *k == s.key || *k == s.site) {
            count(i);
            return true;
        }
    }
    let _ = std::fs::write(dir.join("site.tsv"), format!("{}\t{}\t{}\n", s.key, s.site, s.place));
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &str = "   0: rust_begin_unwind\n   1: bko_holt::bytes::le32\n             at /w/holt/src/bytes.rs:9:5\n   \
                         2: bko_holt::probe::ext::probe\n             at /w/holt/src/probe/ext.rs:40:9\n";

    #[test]
    fn the_same_bug_is_one_key_and_another_is_not() {
        let msg = "index out of bounds: the len is 3 but the index is 7";
        let place = place_of("/w/holt/src/bytes.rs", 9, 5, msg);
        assert_eq!(place, "holt/src/bytes.rs:9:5");
        let a = site_of(&place, msg, TRACE);
        assert_eq!(site_of(&place, "index out of bounds: the len is 80 but the index is 81", TRACE), a);
        // the same function at another line: another bug
        let b = site_of("holt/src/bytes.rs:12:5", msg, TRACE);
        assert!(b.key != a.key && b.site != a.site);
        // the same line of a helper from another caller: another SIG, another bug
        let c = site_of(&place, msg, &TRACE.replace("ext", "xfs"));
        assert!(c.key != a.key && c.site != a.site);
        // another message there: another KEY, the same SITE
        let d = site_of(&place, "attempt to add with overflow", TRACE);
        assert!(d.key != a.key && d.site == a.site);
    }

    #[test]
    fn a_finding_is_its_sig() {
        let msg = "OG2-FINDING oracle=mem-file path=pbc class=differs module=probe: 1 and 2";
        assert_eq!(place_of("/w/testvm/og2/targets/src/lib.rs", 90, 1, msg), "oracle");
        let a = site_of("oracle", msg, "");
        assert_eq!(a.key, sig::sig_of("oracle\nmem-file\npbc\ndiffers\nprobe"));
        assert_eq!(site_of("oracle", &msg.replace("1 and 2", "3 and 4"), ""), a);
        assert_ne!(site_of("oracle", &msg.replace("pbc", "uuid"), "").key, a.key);
    }
}
