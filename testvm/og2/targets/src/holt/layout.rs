//! `layout`: `load::run` planning a dump onto blank targets in a fake
//! rescue system (`Sys` over `testutil::Tree`, `FakeRunner`), exactly as
//! the golden plans do: through holt/tests/common (included by `#[path]`,
//! not copied), `--json`.  The input is a dump's JSON; the fuzz wrapper's
//! mutator (`jsonmut`) edits corpus dumps.
//!
//! Oracle (docs/design/ottergrind2.md §4.1):
//!   - a panic is a finding (load's exit 101);
//!   - exit 3 or 4: each problem carries a code; one coded `other` (an
//!     uncoded site, load/codes.rs) is a low-priority `weak-refusal`;
//!   - exit 0: the plan keeps golden_plans.rs's five invariants
//!     (tests/common/invariants.rs) and the quoting invariant: every
//!     string of the dump reads back through `shell_quote` as one word,
//!     itself, as sh reads it (`invariants::lex`), and no command of the
//!     plan leaves a quote open.

#[allow(dead_code, unused_imports, clippy::all)]
#[path = "../../../../../holt/tests/common/mod.rs"]
pub mod common;

use crate::finding::{weak, Finding, Verdict};
use bko_holt::json::{self, Value};
use common::invariants::{invariants, lex, Sections};

/// The strings of V (keys and values), each once.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Str(s) if !out.contains(s) => out.push(s.clone()),
        Value::Str(_) => {}
        Value::Arr(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Obj(kv) => {
            for (k, x) in kv {
                if !out.contains(k) {
                    out.push(k.clone());
                }
                strings(x, out);
            }
        }
        _ => {}
    }
}

/// The quoting invariant's first half: S, quoted as load quotes a shell
/// word, reads back as S alone.
pub fn quotes_back(s: &str) -> bool {
    let q = bko_holt::load::shell_quote(s);
    let w = lex(&q, &[]);
    matches!(w.as_slice(), [Some(x)] if x.text == s)
}

/// Whether a command line leaves no quote open (as `lex` reads quotes).
pub fn quotes_closed(s: &str) -> bool {
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\'' if !it.by_ref().any(|d| d == '\'') => return false,
            '\'' => {}
            '"' => {
                let mut closed = false;
                while let Some(d) = it.next() {
                    match d {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            it.next();
                        }
                        _ => {}
                    }
                }
                if !closed {
                    return false;
                }
            }
            '\\' => {
                it.next();
            }
            _ => {}
        }
    }
    true
}

/// The quoting invariant over a dump's strings.
pub fn check_quoting(dump: &Value) -> Verdict {
    let mut all = Vec::new();
    strings(dump, &mut all);
    for s in all.iter().filter(|s| s.len() <= 4096 && !s.contains('\0')) {
        if !quotes_back(s) {
            return Err(Finding::new(
                "invariant",
                "quoting.shell_quote",
                crate::finding::class_of(s),
                "load",
                format!("shell_quote({s:?}) = {:?} doesn't read back as itself", bko_holt::load::shell_quote(s)),
            ));
        }
    }
    Ok(())
}

pub fn layout(data: &[u8]) -> Verdict {
    let Ok(t) = std::str::from_utf8(data) else { return Ok(()) };
    let Ok(dump) = json::parse(t) else { return Ok(()) };
    if !matches!(dump, Value::Obj(_)) {
        return Ok(());
    }
    check_quoting(&dump)?;
    // As golden_plans.rs's plan (targets the disks' own sizes), --json.
    let Ok(p) = common::plan_onto(t, &|_, size| size, &["--json".to_string()]) else {
        return Ok(()); // the fake system couldn't be set up (over 10 disks)
    };
    let line = p.out.lines().next().unwrap_or("");
    let Ok(doc) = json::parse(line) else {
        return Err(Finding::new("json-doc", "load.--json", "not-json", "load", format!("exit {}: --json's first line isn't one JSON document: {:?}", p.code, line.chars().take(200).collect::<String>())));
    };
    match p.code {
        0 => {
            let text = doc.get_str("text").unwrap_or("").to_string();
            let planned = common::Planned { code: p.code, out: text.clone(), err: p.err.clone(), maps: p.maps.clone() };
            let c = invariants(&dump, &planned);
            if let Some(v) = c.violations.first() {
                let which = v.split(':').next().unwrap_or(v);
                return Err(Finding::new("invariant", which, "violated", "load", format!("{} violation(s): {}", c.violations.len(), c.violations.join("; "))));
            }
            let mut all = Vec::new();
            strings(&dump, &mut all);
            if !all.iter().any(|s| s.contains(['\n', '\r'])) {
                let sec = Sections::of(&text);
                for stage in common::STAGES {
                    for st in sec.steps(stage) {
                        if !quotes_closed(&st.cmd) {
                            return Err(Finding::new("invariant", &format!("quoting.{stage}"), "open-quote", "load", format!("a {stage} command leaves a quote open: {:?}", st.cmd)));
                        }
                    }
                }
            }
        }
        3 | 4 => {
            let uncoded: Vec<String> = doc
                .arr_at(&["problems"])
                .iter()
                .filter(|q| q.get_str("code").is_none_or(|c| c == "other"))
                .filter_map(|q| q.get_str("text").map(str::to_string))
                .collect();
            if doc.get_str("code") == Some("other") || !uncoded.is_empty() {
                let what = uncoded.first().cloned().unwrap_or_default();
                let kind = what.split(|c: char| !c.is_ascii_alphabetic() && c != ' ').next().unwrap_or("").chars().take(40).collect::<String>();
                weak("layout", &format!("weak-refusal {kind}"), &what, data);
            }
        }
        _ => {}
    }
    Ok(())
}
