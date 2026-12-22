//! Known panics and `known.tsv` (docs/design/ottergrind2.md §4.1, §5.2).
//!
//! libFuzzer ends a job at its first crash, and D9's five KNOWN debug
//! overflows (holt/src/d9.rs `KNOWN`, ledger H2-03) are one bit flip away
//! in common superblocks.  So `install` stacks a panic hook over whatever
//! hook is there (libfuzzer-sys's, which aborts): a panic matching a
//! `known.tsv` panic row (its file, its line, its message's start) is
//! silent and unwinds, `catch` catches it and counts it (`known-hits.tsv`
//! in `$OG2_JOB_DIR`, the first input of each kept under `known/`); any
//! other panic goes to the hook below, which aborts under libFuzzer,
//! unless this job has recorded it already (`sites`): that one is counted
//! there, and ends the input where the abort would have.
//!
//! known.tsv's columns (tab-separated; `#` lines are comments):
//!
//!   sig      a finding's SIG (16 hex digits), or `-` on a panic row
//!   status   `known` (counted, not reported) or `fork-reported` (a fork
//!            item was filed: counted, replayed, not filed again)
//!   file     a panic row's source file from the repo root
//!            (`holt/src/probe/ext.rs`); `-` on a SIG row
//!   line     a panic row's line: a number, or `=TEXT`, the line's text
//!            trimmed (D9's way: it survives the line moving); `-`
//!   message  the start of a panic row's message; `-`
//!   note     why it is known
//!
//! The hook matches panic rows only; SIG rows are og2's dedup's (og2lib).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write as _;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineAt {
    Num(u32),
    Text(String),
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub sig: String,
    pub status: String,
    pub file: String,
    pub line: LineAt,
    pub message: String,
    pub note: String,
}

impl Row {
    /// A panic row (the hook's), not a SIG row.
    pub fn is_panic(&self) -> bool {
        self.file != "-"
    }

    /// `file: line` as the hit list shows it.
    pub fn place(&self) -> String {
        match &self.line {
            LineAt::Num(n) => format!("{}:{n}", self.file),
            LineAt::Text(t) => format!("{}: {t}", self.file),
            LineAt::Any => self.file.clone(),
        }
    }
}

/// Reads known.tsv's text.
///
/// # Errors
///
/// A row without six columns, a status not known, a bad SIG.
pub fn parse(text: &str) -> Result<Vec<Row>, String> {
    let mut out = Vec::new();
    for (n, l) in text.lines().enumerate() {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() != 6 {
            return Err(format!("known.tsv:{}: {} columns, not 6", n + 1, f.len()));
        }
        if !matches!(f[1], "known" | "fork-reported") {
            return Err(format!("known.tsv:{}: status {:?}", n + 1, f[1]));
        }
        if f[0] != "-" && !(f[0].len() == 16 && f[0].bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(format!("known.tsv:{}: SIG {:?} isn't 16 hex digits", n + 1, f[0]));
        }
        if f[0] == "-" && f[2] == "-" {
            return Err(format!("known.tsv:{}: neither a SIG nor a file", n + 1));
        }
        let line = match f[3] {
            "-" | "" => LineAt::Any,
            t if t.starts_with('=') => LineAt::Text(t[1..].trim().to_string()),
            t => LineAt::Num(t.parse().map_err(|_| format!("known.tsv:{}: line {t:?}", n + 1))?),
        };
        out.push(Row {
            sig: f[0].into(),
            status: f[1].into(),
            file: f[2].into(),
            line,
            message: if f[4] == "-" { String::new() } else { f[4].into() },
            note: f[5].into(),
        });
    }
    Ok(out)
}

/// Where known.tsv is: `$OG2_KNOWN`, or the repo's testvm/og2/known.tsv.
pub fn path() -> PathBuf {
    std::env::var_os("OG2_KNOWN")
        .map_or_else(|| crate::repo_root().join("testvm/og2/known.tsv"), PathBuf::from)
}

/// known.tsv's rows, read once.  A file that isn't there or doesn't read
/// is said once on stderr and counts as empty (every panic then aborts).
pub fn rows() -> &'static [Row] {
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let p = path();
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
            Ok(r) => r,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "og2-targets: {}: {e}; no panic is known", p.display());
                Vec::new()
            }
        }
    })
}

/// The text of FILE's line N (1-based), trimmed: FILE as the panic gives
/// it when it's there, else from the repo root by ROW_FILE.
fn source_line(loc_file: &str, row_file: &str, n: u32) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<PathBuf, Vec<String>>>> = Mutex::new(None);
    let p = Path::new(loc_file);
    let path = if p.is_absolute() && p.exists() { p.to_path_buf() } else { crate::repo_root().join(row_file) };
    let mut g = CACHE.lock().ok()?;
    let cache = g.get_or_insert_with(HashMap::new);
    if !cache.contains_key(&path) {
        let t = std::fs::read_to_string(&path).ok()?;
        cache.insert(path.clone(), t.lines().map(|l| l.trim().to_string()).collect());
    }
    cache.get(&path)?.get(n.checked_sub(1)? as usize).cloned()
}

/// Whether a panic's file (as rustc named it: absolute, or from the
/// workspace) is ROW_FILE (from the repo root).
pub fn same_file(loc_file: &str, row_file: &str) -> bool {
    let loc = loc_file.replace('\\', "/");
    loc == row_file
        || loc.ends_with(&format!("/{row_file}"))
        || (!loc.starts_with('/') && row_file.ends_with(&format!("/{loc}")))
}

/// The panic row a panic at FILE:LINE with MESSAGE matches, by index.
pub fn matching(rows: &[Row], file: &str, line: u32, message: &str) -> Option<usize> {
    rows.iter().position(|r| {
        r.is_panic()
            && same_file(file, &r.file)
            && message.starts_with(&r.message)
            && match &r.line {
                LineAt::Any => true,
                LineAt::Num(n) => *n == line,
                LineAt::Text(t) => source_line(file, &r.file, line).as_deref() == Some(t.as_str()),
            }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caught {
    Known(usize),
    /// Recorded by this job already (`sites`).
    Site,
    Other,
}

thread_local! {
    static LAST: RefCell<Option<Caught>> = const { RefCell::new(None) };
    /// The `catch` calls on this thread's stack.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    static INPUT: RefCell<(String, Vec<u8>)> = const { RefCell::new((String::new(), Vec::new())) };
}

/// The input being run on this thread (a known hit keeps the first).
pub fn set_input(target: &str, data: &[u8]) {
    INPUT.with(|i| {
        let mut i = i.borrow_mut();
        if i.0 != target {
            i.0 = target.to_string();
        }
        i.1.clear();
        i.1.extend_from_slice(data);
    });
}

fn message_of(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// Stacks the hook over the one there now (once per process).  A test or
/// a fuzz target calls it before its first input; libfuzzer-sys has set
/// its own by then.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let below = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let (file, line, col) =
                info.location().map_or((String::new(), 0, 0), |l| (l.file().to_string(), l.line(), l.column()));
            let msg = message_of(info.payload());
            match matching(rows(), &file, line, &msg) {
                Some(i) => {
                    let _ = LAST.try_with(|l| *l.borrow_mut() = Some(Caught::Known(i)));
                }
                None if crate::sites::recorded(&file, line, col, &msg, DEPTH.try_with(Cell::get).unwrap_or(0) > 0) => {
                    let _ = LAST.try_with(|l| *l.borrow_mut() = Some(Caught::Site));
                }
                None => {
                    let _ = LAST.try_with(|l| *l.borrow_mut() = Some(Caught::Other));
                    below(info);
                }
            }
        }));
    });
}

/// A known panic, caught: its row's index in `rows()` (`SITE`: one of `sites`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownHit(pub usize);

/// The `KnownHit` of a panic this job recorded.
pub const SITE: usize = usize::MAX;

/// F, with a known panic caught and counted (Err); any other panic goes on
/// unwinding (under libFuzzer it never gets here: the hook aborts).  One
/// this job has recorded unwinds to the outermost `catch`: what an oracle
/// would say after it (one side of a differential panicked) is that bug
/// again, not another.
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, KnownHit> {
    let _ = LAST.try_with(|l| l.borrow_mut().take());
    let depth = DEPTH.with(|d| d.replace(d.get() + 1));
    let r = catch_unwind(AssertUnwindSafe(f));
    DEPTH.with(|d| d.set(depth));
    match r {
        Ok(v) => Ok(v),
        Err(p) => match LAST.with(|l| l.borrow_mut().take()) {
            Some(Caught::Known(i)) => {
                record(i);
                Err(KnownHit(i))
            }
            Some(Caught::Site) if depth == 0 => Err(KnownHit(SITE)),
            Some(Caught::Site) => {
                LAST.with(|l| *l.borrow_mut() = Some(Caught::Site));
                resume_unwind(p)
            }
            _ => resume_unwind(p),
        },
    }
}

struct Hits {
    counts: Vec<u64>,
    first: Vec<String>,
    written: Option<Instant>,
}

static HITS: Mutex<Option<Hits>> = Mutex::new(None);

fn record(i: usize) {
    let Ok(mut g) = HITS.lock() else { return };
    let n = rows().len();
    let h = g.get_or_insert_with(|| Hits { counts: vec![0; n], first: vec![String::new(); n], written: None });
    if i >= h.counts.len() {
        return;
    }
    h.counts[i] += 1;
    let job = std::env::var_os("OG2_JOB_DIR").map(PathBuf::from);
    let first = h.counts[i] == 1;
    if first {
        let (target, data) = INPUT.with(|x| x.borrow().clone());
        let name = format!("known/{target}-{i}-{}.bin", &crate::util::sha256_hex(&data)[..16]);
        if let Some(dir) = &job {
            let _ = std::fs::create_dir_all(dir.join("known"));
            let _ = std::fs::write(dir.join(&name), &data);
        }
        h.first[i] = name;
    }
    let due = first || h.written.is_none_or(|w| w.elapsed().as_secs() >= 1);
    if let (Some(dir), true) = (job, due) {
        let mut t = String::from("# count\tplace\tmessage\tfirst input (in the job dir)\n");
        for (j, r) in rows().iter().enumerate() {
            if h.counts.get(j).copied().unwrap_or(0) > 0 {
                t += &format!("{}\t{}\t{}\t{}\n", h.counts[j], r.place(), r.message, h.first[j]);
            }
        }
        let tmp = dir.join(".known-hits.tsv.tmp");
        if std::fs::write(&tmp, t).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("known-hits.tsv"));
        }
        h.written = Some(Instant::now());
    }
}

/// This process's known hits so far: (row index, count).
pub fn hits() -> Vec<(usize, u64)> {
    HITS.lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| h.counts.iter().copied().enumerate().filter(|&(_, c)| c > 0).collect()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rows() {
        let r = parse("# c\n-\tknown\tholt/src/x.rs\t=a * b\tattempt to multiply\tn\n0123456789abcdef\tfork-reported\t-\t-\t-\tf\n").unwrap();
        assert_eq!(r.len(), 2);
        assert!(r[0].is_panic() && !r[1].is_panic());
        assert_eq!(r[0].line, LineAt::Text("a * b".into()));
        assert!(parse("-\tknown\t-\t-\t-\tx\n").is_err());
        assert!(parse("-\tmaybe\tf\t1\tm\tx\n").is_err());
        assert!(parse("xyz\tknown\t-\t-\t-\tx\n").is_err());
    }

    #[test]
    fn files_match_by_suffix() {
        assert!(same_file("/w/copy/holt/src/probe/ext.rs", "holt/src/probe/ext.rs"));
        assert!(same_file("holt/src/probe/ext.rs", "holt/src/probe/ext.rs"));
        assert!(same_file("src/probe/ext.rs", "holt/src/probe/ext.rs"));
        assert!(!same_file("/w/rescue/src/probe/ext.rs", "holt/src/probe/ext.rs"));
    }

    #[test]
    fn the_repo_known_tsv_reads_and_its_lines_are_there() {
        let text = std::fs::read_to_string(path()).unwrap();
        let rows = parse(&text).unwrap();
        assert!(rows.iter().filter(|r| r.is_panic()).count() >= 5, "D9's five KNOWN");
        for r in rows.iter().filter(|r| r.is_panic()) {
            let src = std::fs::read_to_string(crate::repo_root().join(&r.file)).unwrap();
            if let LineAt::Text(t) = &r.line {
                let n = src.lines().filter(|l| l.trim() == t).count();
                assert_eq!(n, 1, "{}: the line {t:?} is there once", r.file);
            }
        }
    }
}
