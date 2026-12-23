//! A finding's signature from a fuzz job's log (docs/design/ottergrind2.md
//! §5.2).  `parse` reads libFuzzer's, AddressSanitizer's and Rust's own
//! output (a panic, a stack overflow, a backtrace or ASan stack) and an
//! og2 oracle's `OG2-FINDING` line; `Parsed::canonical` is the text the SIG
//! hashes, `Parsed::sig` the SIG: the first 16 hex digits of its SHA-256.
//!
//! The canonical text: the kind, then its inputs, one a line (joined by
//! `\n`, no final newline).  One definition with og2lib's sig.py, which
//! computes the other kinds the same way; testvm/og2/sig-golden.tsv holds
//! vectors both sides' tests check (tests/sig_golden.rs here).
//!
//!   crash  `crash`, CLASS, MESSAGE, then FRAME1..FRAME3
//!          CLASS: panic, abort, stack-overflow, oom, timeout, leak,
//!          asan-KIND (KIND as ASan names it, lower case);
//!          MESSAGE: the panic's or sanitizer's message, numbers and
//!          addresses replaced by `N` (`normalize`), blanks collapsed, at
//!          most 300 bytes (empty when there is none);
//!          FRAMEn: the top frames in holt's or rescue's own code, as
//!          `FILE::FN` (FILE from the repo root, `holt/src/probe/ext.rs`, a
//!          crate-relative `src/...` given its crate's dir; FN the
//!          function's last name, generics and hash left out), no line;
//!          fewer than 3 lines when fewer are there.  With no stack in the
//!          log, the panic's own file stands for the top frame (`FILE::?`).
//!   oracle `oracle`, ORACLE, PATH (`indices_out`), CLASS, MODULE.
//!
//! Not the source or the target: S1 and S5 hitting one panic share a SIG.

use crate::finding::{indices_out, Finding, MARK};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    pub class: String,
    /// Normalized (numbers out).
    pub message: String,
    /// Up to 3 own frames, top first.
    pub frames: Vec<String>,
    /// The panic's place, when the log has one: (file from the repo root,
    /// line), and its message as it was.
    pub at: Option<(String, u32)>,
    pub raw_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Crash(Crash),
    Oracle(Finding),
}

impl Parsed {
    pub fn canonical(&self) -> String {
        match self {
            Parsed::Crash(c) => crash_canonical(&c.class, &c.message, &c.frames),
            Parsed::Oracle(f) => oracle_canonical(&f.oracle, &f.path, &f.class, &f.module),
        }
    }

    pub fn sig(&self) -> String {
        sig_of(&self.canonical())
    }

    /// As one line of JSON: kind, sig, the fields, and whether a panic row
    /// of known.tsv matches it (`-fork` mode's crashes are matched so).
    pub fn json(&self, known: bool) -> String {
        let q = |s: &str| {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o.push('"');
            o
        };
        match self {
            Parsed::Crash(c) => format!(
                "{{\"kind\":\"crash\",\"sig\":{},\"class\":{},\"message\":{},\"frames\":[{}],\"at\":{},\"known\":{known}}}",
                q(&self.sig()),
                q(&c.class),
                q(&c.message),
                c.frames.iter().map(|f| q(f)).collect::<Vec<_>>().join(","),
                c.at.as_ref().map_or("null".to_string(), |(f, l)| q(&format!("{f}:{l}")))
            ),
            Parsed::Oracle(f) => format!(
                "{{\"kind\":\"oracle\",\"sig\":{},\"oracle\":{},\"path\":{},\"class\":{},\"module\":{},\"detail\":{},\"known\":{known}}}",
                q(&self.sig()),
                q(&f.oracle),
                q(&f.path),
                q(&f.class),
                q(&f.module),
                q(&f.detail)
            ),
        }
    }

    /// Whether a panic row of known.tsv matches this crash's place and
    /// message.
    pub fn known_panic(&self, rows: &[crate::known::Row]) -> bool {
        match self {
            Parsed::Crash(c) => c
                .at
                .as_ref()
                .is_some_and(|(f, l)| crate::known::matching(rows, f, *l, &c.raw_message).is_some()),
            Parsed::Oracle(_) => false,
        }
    }
}

/// A crash's canonical text: MESSAGE normalized here, at most 3 frames.
pub fn crash_canonical(class: &str, message: &str, frames: &[String]) -> String {
    let mut v = vec!["crash".to_string(), class.to_string(), normalize(message)];
    v.extend(frames.iter().take(3).cloned());
    v.join("\n")
}

/// An oracle finding's canonical text: PATH's indices out here.
pub fn oracle_canonical(oracle: &str, path: &str, class: &str, module: &str) -> String {
    ["oracle", oracle, &indices_out(path), class, module].join("\n")
}

/// The SIG of a canonical text: the first 16 hex digits of its SHA-256.
pub fn sig_of(canonical: &str) -> String {
    crate::util::sha256_hex(canonical.as_bytes())[..16].to_string()
}

/// A message with every number and address replaced by `N`: a run of
/// digits not inside a word (so `u64` and `sha256` stay), a `0x` hex
/// number; blanks collapsed; at most 300 bytes.
pub fn normalize(msg: &str) -> String {
    let b: Vec<char> = msg.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let prev_word = i > 0 && (b[i - 1].is_ascii_alphabetic() || b[i - 1] == '_');
        if c == '0' && b.get(i + 1) == Some(&'x') && b.get(i + 2).is_some_and(char::is_ascii_hexdigit) && !prev_word {
            i += 2;
            while i < b.len() && b[i].is_ascii_hexdigit() {
                i += 1;
            }
            out.push('N');
            continue;
        }
        if c.is_ascii_digit() {
            while i < b.len() && b[i].is_ascii_digit() {
                if prev_word {
                    out.push(b[i]);
                }
                i += 1;
            }
            if !prev_word {
                out.push('N');
            }
            continue;
        }
        if c.is_whitespace() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    let mut s = out.trim().to_string();
    if s.len() > 300 {
        let mut e = 300;
        while !s.is_char_boundary(e) {
            e -= 1;
        }
        s.truncate(e);
    }
    s
}

/// A source path as from the repo root: `holt/src/...` or `rescue/src/...`
/// (rustc may name it absolute, or from its workspace).
pub fn repo_path(file: &str) -> String {
    let f = file.replace('\\', "/");
    for c in ["holt/src/", "rescue/src/"] {
        if let Some(i) = f.rfind(&format!("/{c}")) {
            return f[i + 1..].to_string();
        }
        if f.starts_with(c) {
            return f;
        }
    }
    f
}

/// A frame's function as `FN`: the last path part of a demangled name,
/// its hash (`::h0123456789abcdef`) and generics left out; a closure keeps
/// its function (`probe::{{closure}}` and `probe::{closure#0}` are `probe`).
pub fn fn_name(func: &str) -> String {
    let mut f = func.trim().to_string();
    if let Some(i) = f.rfind("::h") {
        if f.len() - i == 19 && f[i + 3..].bytes().all(|b| b.is_ascii_hexdigit()) {
            f.truncate(i);
        }
    }
    // Generics: drop every <...> that isn't the whole name's start.
    let mut out = String::new();
    let mut depth = 0;
    for c in f.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let parts: Vec<&str> = out.split("::").filter(|p| !p.is_empty() && !p.starts_with('{')).collect();
    parts.last().map_or_else(|| out.clone(), |s| (*s).to_string())
}

/// The repo dir of an own frame's crate (`holt`, `rescue`), None when the
/// function is not holt's or rescue's.
fn crate_dir(func: &str) -> Option<&'static str> {
    let f = func.trim_start_matches('<');
    if f.starts_with("bko_holt::") {
        Some("holt")
    } else if f.starts_with("bko_rescue::") {
        Some("rescue")
    } else {
        None
    }
}

/// An own frame's file from the repo root; a crate-relative one (`src/..`,
/// `./src/..`: bko-holt built in holt/) takes its crate's dir from the
/// function's crate.
pub fn own_file(file: &str, func: &str) -> String {
    let p = repo_path(file);
    if p.starts_with("holt/src/") || p.starts_with("rescue/src/") {
        return p;
    }
    let i = if p.starts_with("src/") {
        0
    } else {
        match p.rfind("/src/") {
            Some(i) => i + 1,
            None => return p,
        }
    };
    match crate_dir(func) {
        Some(d) => format!("{d}/{}", &p[i..]),
        None => p,
    }
}

/// An own frame as `FILE::FN` (FILE: the stack's `FILE:LINE:COL`, or None),
/// None when the function is not holt's or rescue's: it names their crate,
/// or, as a fuzz build's names have none (nightly's debug info: `read_gpt`,
/// `{closure#0}`), FILE is in their src/; there a closure is no frame of
/// its own, its function's comes below it.  A leading `0xADDR - ` (a full
/// backtrace's) is left out.
pub fn frame_of(func: &str, file: Option<&str>) -> Option<String> {
    let mut func = func.trim();
    if let Some(rest) = func.strip_prefix("0x") {
        if let Some((hex, after)) = rest.split_once(" - ") {
            if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                func = after;
            }
        }
    }
    let path = file.map(|f| f.rsplitn(3, ':').last().unwrap_or(f));
    if crate_dir(func).is_none() {
        let p = repo_path(path?);
        if !(p.starts_with("holt/src/") || p.starts_with("rescue/src/")) || fn_name(func).starts_with('{') {
            return None;
        }
    }
    let file = path.map_or_else(|| file_of_path(func), |f| own_file(f, func));
    Some(format!("{file}::{}", fn_name(func)))
}

/// A frame's file when the function names no file: from its module path
/// (`bko_holt::probe::ext::probe` is `holt/src/probe/ext`).
pub fn file_of_path(func: &str) -> String {
    let f = func.trim_start_matches('<');
    let f = f.split(" as ").next().unwrap_or(f);
    let mut parts: Vec<&str> = f.split("::").collect();
    parts.pop();
    let krate = match parts.first() {
        Some(&"bko_holt") => "holt",
        Some(&"bko_rescue") => "rescue",
        _ => "?",
    };
    format!("{krate}/src/{}", parts.iter().skip(1).copied().collect::<Vec<_>>().join("/"))
}

/// Own frames in a log's stacks: ASan's `#N 0xADDR in FUNC FILE:LINE:COL`
/// and Rust's backtrace (`N: FUNC` then `at FILE:LINE:COL`).
fn frames(log: &str) -> Vec<String> {
    let lines: Vec<&str> = log.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut push = |func: &str, file: Option<&str>| {
        if let Some(fr) = frame_of(func, file) {
            if out.last() != Some(&fr) {
                out.push(fr);
            }
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        if t.starts_with('#') {
            if let Some(rest) = t.split_once(" in ").map(|x| x.1) {
                // FUNC FILE:LINE:COL, or FILE alone; FUNC may hold spaces
                // (`<a as b>::c`).
                let (func, file) = match rest.rfind(' ') {
                    Some(j) if rest[j + 1..].contains(".rs:") || rest.ends_with(".rs") => (&rest[..j], Some(&rest[j + 1..])),
                    _ => (rest, None),
                };
                push(func, file);
            }
        } else if let Some((n, func)) = t.split_once(": ") {
            if n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty() {
                let file = lines
                    .get(i + 1)
                    .and_then(|x| x.trim_start().strip_prefix("at "))
                    .filter(|x| x.contains(".rs:"));
                push(func, file.map(str::trim));
            }
        }
    }
    out
}

/// The signature's parts from a fuzz job's log (or a replay's output).
/// None when it shows no crash and no finding.
pub fn parse(log: &str) -> Option<Parsed> {
    if let Some(l) = log.lines().find(|l| l.contains(MARK)) {
        if let Some(f) = parse_finding(&l[l.find(MARK)?..]) {
            return Some(Parsed::Oracle(f));
        }
    }
    let lines: Vec<&str> = log.lines().collect();
    let mut class = None;
    let mut message = String::new();
    let mut at = None;
    // A Rust panic: `panicked at FILE:LINE:COL:` then the message (1.73
    // on), or `panicked at 'MSG', FILE:LINE:COL` (before).
    for (i, l) in lines.iter().enumerate() {
        if let Some(rest) = l.split_once("panicked at ").map(|x| x.1) {
            if let Some(old) = rest.strip_prefix('\'') {
                if let Some((m, place)) = old.rsplit_once("', ") {
                    message = m.to_string();
                    at = place_of(place);
                }
            } else {
                at = place_of(rest.trim_end_matches(':'));
                let mut m = Vec::new();
                for x in &lines[i + 1..] {
                    if x.is_empty() || x.starts_with("note:") || x.starts_with("stack backtrace") || x.starts_with("==") || x.starts_with("thread '") {
                        break;
                    }
                    m.push(*x);
                }
                message = m.join("\n");
            }
            class = Some("panic".to_string());
            break;
        }
    }
    let has = |s: &str| log.contains(s);
    if has("has overflowed its stack") {
        class = Some("stack-overflow".into());
        message.clear();
    }
    if let Some(l) = lines.iter().find(|l| l.contains("ERROR: AddressSanitizer: ")) {
        let kind = l.split("AddressSanitizer: ").nth(1).unwrap_or("").split_whitespace().next().unwrap_or("unknown");
        class = Some(format!("asan-{}", kind.to_ascii_lowercase().trim_end_matches(':')));
        if message.is_empty() {
            message = l.split("AddressSanitizer: ").nth(1).unwrap_or("").to_string();
        }
    } else if has("ERROR: LeakSanitizer: detected memory leaks") {
        class = Some("leak".into());
    } else if has("ERROR: libFuzzer: out-of-memory") || has("==ERROR: libFuzzer: out-of-memory") {
        class = Some("oom".into());
        message = lines.iter().find(|l| l.contains("out-of-memory")).map_or(String::new(), |l| l.split("libFuzzer: ").nth(1).unwrap_or("").to_string());
    } else if has("ERROR: libFuzzer: timeout") {
        class = Some("timeout".into());
        message.clear();
    } else if class.is_none() && (has("ERROR: libFuzzer: deadly signal") || has("ERROR: libFuzzer: crash")) {
        class = Some("abort".into());
    }
    let class = class?;
    let mut frames = frames(log);
    if frames.is_empty() {
        if let Some((f, _)) = &at {
            frames.push(format!("{f}::?"));
        }
    }
    frames.truncate(3);
    Some(Parsed::Crash(Crash {
        class,
        message: normalize(&message),
        frames,
        at,
        raw_message: message,
    }))
}

fn place_of(s: &str) -> Option<(String, u32)> {
    let s = s.trim();
    let mut it = s.rsplitn(3, ':');
    let _col = it.next()?;
    let line = it.next()?.parse().ok()?;
    let file = it.next()?;
    Some((repo_path(file), line))
}

fn parse_finding(l: &str) -> Option<Finding> {
    let rest = l.strip_prefix(MARK)?.trim_start();
    let (head, detail) = rest.split_once(": ").unwrap_or((rest, ""));
    let mut f = Finding::new("", "", "", "", detail);
    for kv in head.split_whitespace() {
        let (k, v) = kv.split_once('=')?;
        match k {
            "oracle" => f.oracle = v.into(),
            "path" => f.path = v.into(),
            "class" => f.class = v.into(),
            "module" => f.module = v.into(),
            _ => {}
        }
    }
    (!f.oracle.is_empty()).then_some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_numbers_not_words() {
        assert_eq!(normalize("index out of bounds: the len is 3 but the index is 70000"), "index out of bounds: the len is N but the index is N");
        assert_eq!(normalize("u64 at 0x7ffe12ab sha256"), "u64 at N sha256");
        assert_eq!(normalize("  a \n  b "), "a b");
    }

    #[test]
    fn a_rust_panic_with_a_backtrace() {
        let log = "INFO: Seed: 1\nthread '<unnamed>' panicked at /w/og2-wt/holt/src/parttable.rs:351:29:\nrange end index 128 out of range for slice of length 127\nstack backtrace:\n   0: rust_begin_unwind\n   1: core::slice::index::slice_end_index_len_fail\n   2: bko_holt::parttable::read_gpt::h0123456789abcdef\n             at /w/og2-wt/holt/src/parttable.rs:351:29\n   3: bko_holt::parttable::read_table\n             at /w/og2-wt/holt/src/parttable.rs:400:5\n   4: og2_targets::holt::devices::table\n   5: bko_holt::probe::probe_all\n==1== ERROR: libFuzzer: deadly signal\n";
        let p = parse(log).unwrap();
        let Parsed::Crash(c) = &p else { panic!() };
        assert_eq!(c.class, "panic");
        assert_eq!(c.message, "range end index N out of range for slice of length N");
        assert_eq!(c.frames, ["holt/src/parttable.rs::read_gpt", "holt/src/parttable.rs::read_table", "holt/src/probe::probe_all"]);
        assert_eq!(c.at, Some(("holt/src/parttable.rs".into(), 351)));
        assert_eq!(p.sig().len(), 16);
        // Another run of the same bug, other numbers and paths: one SIG.
        let log2 = log.replace("128", "4096").replace("/w/og2-wt", "/x/plant-gpt").replace(":351:29", ":352:1");
        assert_eq!(parse(&log2).unwrap().sig(), p.sig());
    }

    #[test]
    fn asan_frames_and_kinds() {
        let log = "==9==ERROR: AddressSanitizer: heap-buffer-overflow on address 0x602 at pc 0x55 bp 0x7f\nREAD of size 1\n    #0 0x55 in bko_holt::lzma::decode /h/holt/src/lzma.rs:200:9\n    #1 0x56 in og2_targets::holt::bytes::lzma /h/testvm/og2/targets/src/holt/bytes.rs:10:5\n    #2 0x57 in <bko_holt::bytes::MemSource as bko_holt::bytes::ByteSource>::read_at /h/holt/src/bytes.rs:90:1\n";
        let Parsed::Crash(c) = parse(log).unwrap() else { panic!() };
        assert_eq!(c.class, "asan-heap-buffer-overflow");
        assert_eq!(c.frames, ["holt/src/lzma.rs::decode", "holt/src/bytes.rs::read_at"]);
    }

    #[test]
    fn other_classes() {
        let so = "thread 'main' has overflowed its stack\nfatal runtime error: stack overflow\n==1== ERROR: libFuzzer: deadly signal";
        let Parsed::Crash(c) = parse(so).unwrap() else { panic!() };
        assert_eq!(c.class, "stack-overflow");
        let oom = "==3== ERROR: libFuzzer: out-of-memory (malloc(3000000000))\n";
        let Parsed::Crash(c) = parse(oom).unwrap() else { panic!() };
        assert_eq!((c.class.as_str(), c.message.as_str()), ("oom", "out-of-memory (malloc(N))"));
        let to = "ALARM: working on the last Unit for 61 seconds\n==4== ERROR: libFuzzer: timeout after 61 seconds\n";
        let Parsed::Crash(c) = parse(to).unwrap() else { panic!() };
        assert_eq!(c.class, "timeout");
        assert!(parse("INFO: Done 1000 runs in 2 second(s)\n").is_none());
        let old = "thread 'main' panicked at 'attempt to add with overflow', holt/src/x.rs:3:4\n";
        let Parsed::Crash(c) = parse(old).unwrap() else { panic!() };
        assert_eq!(c.frames, ["holt/src/x.rs::?"]);
    }

    #[test]
    fn an_oracle_finding() {
        let f = Finding::new("mem-file", "probe_all", "differs", "probe", "mem 1 file 2");
        let log = format!("thread '<unnamed>' panicked at testvm/og2/targets/src/lib.rs:80:9:\n{f}\n");
        let p = parse(&log).unwrap();
        assert_eq!(p, Parsed::Oracle(Finding { detail: "mem 1 file 2".into(), ..f.clone() }));
        assert_eq!(p.canonical(), "oracle\nmem-file\nprobe_all\ndiffers\nprobe");
        assert!(p.json(false).starts_with("{\"kind\":\"oracle\""));
    }
}
