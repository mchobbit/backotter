//! The targets over documents and secrets: `luksfetch`, `jsonin`,
//! `secrets`.

use crate::finding::{Finding, Verdict};
use crate::util::{arm, text};
use bko_holt::json::{self, Value};
use std::hint::black_box;
use std::path::PathBuf;

/// A private scratch dir of this thread (mode 0700), for the parsers that
/// take a path or write a new file.
pub fn scratch_dir() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    thread_local! {
        static DIR: PathBuf = {
            use std::sync::atomic::{AtomicU64, Ordering};
            static N: AtomicU64 = AtomicU64::new(0);
            let base = std::env::var_os("OG2_TMP").map_or_else(std::env::temp_dir, PathBuf::from);
            let d = base.join(format!("og2-docs-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700));
            d
        };
    }
    DIR.with(Clone::clone)
}

/// `luksfetch`: the first byte picks: a dump's JSON, whose
/// `storage.luks_headers` `luksfetch::entries` reads; or an entry's
/// bytes, which `check_bytes` holds to an entry (one with the size and
/// SHA-256 of the bytes after a marker byte, one without the size, one
/// with a wrong one).  Oracle: no panic; `check_bytes` passes the bytes
/// it was made from and refuses any other length.
pub fn luksfetch(data: &[u8]) -> Verdict {
    use bko_holt::luksfetch::{check_bytes, entries, Entry};
    let (a, rest) = arm(data, 2);
    if a == 0 {
        if let Ok(v) = json::parse(&text(rest)) {
            if let Ok(es) = entries(&v) {
                for e in &es {
                    black_box(check_bytes(e, rest));
                }
            }
        }
        return Ok(());
    }
    let sum = bko_holt::bytes::sha256_hex(rest);
    let e = Entry { device: "vda5".into(), label: None, file: "h.img".into(), bytes: Some(rest.len() as u64), sha256: sum.clone() };
    if let Some(why) = check_bytes(&e, rest) {
        return Err(Finding::new("check", "luksfetch.check_bytes", "refused", "luksfetch", format!("refuses the bytes its entry was made from: {why}")));
    }
    let wrong = Entry { bytes: Some(rest.len() as u64 + 1), ..e.clone() };
    if check_bytes(&wrong, rest).is_none() {
        return Err(Finding::new("check", "luksfetch.check_bytes.size", "passed", "luksfetch", "passes bytes of another size than the dump kept"));
    }
    let nosize = Entry { bytes: None, ..e };
    black_box(check_bytes(&nosize, rest));
    Ok(())
}

/// The archiver `jsonin`'s snapshot-layout arm runs: a script that prints
/// its dir's `body` whatever it is asked.
fn fake_archiver() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch_dir();
    let a = d.join("archiver");
    if !a.exists() {
        let _ = std::fs::write(&a, format!("#!/bin/sh\nexec cat '{}'\n", d.join("body").display()));
        let _ = std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o700));
    }
    a
}

/// `jsonin`: the documents holt reads from a stick or a snapshot, by the
/// first byte: `stick::parse_marker` (and `schema_warnings`);
/// `stick::checksum_ok` (a `sha256sum` line, a NUL, the body);
/// `luksheader::kept` and `check_file` (a dump's JSON; the header file is
/// the input itself); the snapshot-layout reader (`snaplayout::copy`, its
/// system.json from a fake archiver).  Oracle: no panic; a snapshot
/// layout `copy` accepts is in OUT, a new 0600 file, as JSON.  Arm 4:
/// `load::codes`' `Problem`/`Note::from_json` over a document's problems
/// and notes (a status or plan document read back), each read back to
/// itself through `to_json`.
pub fn jsonin(data: &[u8]) -> Verdict {
    let (a, rest) = arm(data, 5);
    let t = text(rest);
    match a {
        0 => {
            if let Ok(m) = bko_holt::stick::parse_marker(&t) {
                black_box(format!("{:?} {:?}", bko_holt::stick::schema_warnings(&m, &Value::Null), m.dump_schemas_read()));
            }
        }
        1 => {
            let (sum, body) = match rest.iter().position(|&b| b == 0) {
                Some(i) => (&rest[..i], &rest[i + 1..]),
                None => (rest, &[][..]),
            };
            black_box(bko_holt::stick::checksum_ok(sum, body).ok());
        }
        2 => {
            if let Ok(v) = json::parse(&t) {
                let hdr = scratch_dir().join("header.img");
                let _ = std::fs::write(&hdr, rest);
                for h in v.arr_at(&["storage", "luks_headers"]) {
                    if let Some(dev) = h.get_str("device") {
                        if let Some(k) = bko_holt::luksheader::kept(&v, dev) {
                            black_box(bko_holt::luksheader::check_file(&hdr.to_string_lossy(), k));
                        }
                    }
                }
            }
        }
        3 => return snapshot_layout(rest),
        _ => {
            use bko_holt::load::codes::{Note, Problem};
            let Ok(v) = json::parse(&t) else { return Ok(()) };
            let items: Vec<&Value> = match &v {
                Value::Arr(a) => a.iter().collect(),
                other => other.arr_at(&["problems"]).iter().chain(other.arr_at(&["notes"])).collect(),
            };
            for x in items {
                if let Some(p) = Problem::from_json(x) {
                    if Problem::from_json(&p.to_json()).as_ref() != Some(&p) {
                        return Err(Finding::new("round-trip", "codes.Problem", "differs", "load::codes", format!("{} read back otherwise", x.compact())));
                    }
                }
                black_box(Note::from_json(x));
            }
        }
    }
    Ok(())
}

fn snapshot_layout(body: &[u8]) -> Verdict {
    use bko_holt::luksfetch::Fetch;
    use bko_holt::snaplayout::{copy, Ask};
    use std::os::unix::fs::PermissionsExt;
    let d = scratch_dir();
    let archiver = fake_archiver();
    if std::fs::write(d.join("body"), body).is_err() {
        return Ok(());
    }
    let pw = d.join("password");
    let _ = std::fs::write(&pw, "og2-test-password\n");
    let out = d.join("layout.json");
    let _ = std::fs::remove_file(&out);
    let ask = Ask {
        fetch: Fetch {
            repo: "/og2/no-repo".into(),
            password_file: Some(pw.to_string_lossy().into_owned()),
            snapshot: "latest".into(),
            archiver: archiver.to_string_lossy().into_owned(),
            stdin_null: true,
            ssh_key: None,
            archiver_threads: None,
            repo_file: None,
        },
        install_id: None,
    };
    let r = copy(&ask, &out);
    if let Ok(v) = &r {
        black_box(v.compact());
        let m = std::fs::metadata(&out);
        let ok = m.as_ref().is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
            && std::fs::read_to_string(&out).ok().is_some_and(|t| json::parse(&t).is_ok());
        if !ok {
            return Err(Finding::new("output", "snaplayout.copy.out", "bad", "snaplayout", format!("copy took the document but OUT is {m:?}")));
        }
    }
    let _ = std::fs::remove_file(&out);
    Ok(())
}

/// The secret `secrets` plants, from the input's bytes: letters and
/// digits only (a word to `scrub_passwords`), 12 to 27 of them.
fn planted(seed: &[u8]) -> String {
    let h = crate::util::sha256_hex(seed);
    format!("Og2{}", &h[..9 + usize::from(seed.first().copied().unwrap_or(0)) % 16])
}

/// `secrets`: by the first byte,
///
///   0 `redact::scrub_passwords` over random text with a `password=SECRET`
///     item planted (after a blank; SECRET then a blank, a quote, a
///     newline, or the text's end): SECRET must not survive (no more
///     copies of it than the random text had);
///   1 `redact::scrub_recovery_keys` over random text with a recovery key
///     planted: no recovery-key-shaped string survives;
///   2 `recovery::check` of typed words: words it reads give a password
///     that `check` reads back as the same words;
///   3 `recovery::from_entropy` of 16 bytes: its words, typed back in any
///     case, are the same words;
///   4 `recoverycmd::verdict`: a password it writes is in a new 0600 file.
pub fn secrets(data: &[u8]) -> Verdict {
    use bko_holt::recovery;
    use bko_holt::redact::{scrub_passwords, scrub_recovery_keys};
    let (a, rest) = arm(data, 5);
    match a {
        0 => {
            let (cut, ending, rest) = match rest {
                [c, e, r @ ..] => (usize::from(*c), *e, r),
                _ => return Ok(()),
            };
            let t = text(rest);
            let mut at = (cut * t.len() / 255).min(t.len());
            while !t.is_char_boundary(at) {
                at -= 1;
            }
            let (pre, post) = t.split_at(at);
            let secret = planted(rest);
            let end = match ending % 5 {
                0 => " ",
                1 => "\n",
                2 => "\"",
                3 => "'",
                _ => "",
            };
            let post = if end.is_empty() { "" } else { post };
            let key = ["password", "PASSWORD", "Password"][usize::from(ending / 5) % 3];
            let s = format!("{pre} {key}={secret}{end}{post}");
            let before = pre.matches(&secret).count() + post.matches(&secret).count();
            let out = scrub_passwords(&s);
            if out.matches(&secret).count() > before {
                return Err(Finding::new("secret", "scrub_passwords", if end.is_empty() { "at-end" } else { "word" }, "redact", format!("a planted password survived: {:?}", out.chars().take(400).collect::<String>())));
            }
        }
        1 => {
            let t = text(rest);
            let mut at = t.len() / 2;
            while !t.is_char_boundary(at) {
                at -= 1;
            }
            let digits: String = crate::util::sha256_hex(rest).bytes().map(|b| char::from(b'0' + b % 10)).take(40).collect();
            let k: Vec<&str> = (0..8).map(|i| &digits[i * 5..i * 5 + 5]).collect();
            let s = format!("{}{}{}", &t[..at], k.join("-"), &t[at..]);
            let out = scrub_recovery_keys(&s);
            if let Some(w) = out.as_bytes().windows(47).find(|w| {
                w.iter().enumerate().all(|(i, c)| if i % 6 == 5 { *c == b'-' } else { c.is_ascii_digit() })
            }) {
                return Err(Finding::new("secret", "scrub_recovery_keys", "key", "redact", format!("a recovery key survived: {}", String::from_utf8_lossy(w))));
            }
        }
        2 => {
            let t = text(rest);
            black_box(recovery::typed_count(&t));
            if let Ok(w) = recovery::check(&t) {
                let pw = recovery::password(&w);
                match recovery::check(&pw) {
                    Ok(back) if back == w => {}
                    _ => return Err(Finding::new("round-trip", "recovery.password", "differs", "recovery", "the password of words check read isn't read back as them")),
                }
            }
        }
        3 => {
            if rest.len() < 17 {
                return Ok(());
            }
            let mut e = [0u8; 16];
            e.copy_from_slice(&rest[1..17]);
            let w = recovery::from_entropy(&e);
            let mut typed = w.words().join(if rest[0] & 1 == 0 { " " } else { ",\n" });
            if rest[0] & 2 != 0 {
                typed = typed.to_uppercase();
            }
            if rest[0] & 4 != 0 {
                typed = w.words().iter().enumerate().map(|(i, x)| format!("{}. {}", i + 1, if x.len() > 4 { &x[..4] } else { x })).collect::<Vec<_>>().join(" ");
            }
            match recovery::check(&typed) {
                Ok(back) if back == w => {}
                other => return Err(Finding::new("round-trip", "recovery.from_entropy", "differs", "recovery", format!("typed back as {typed:?}: {:?}", other.map(|_| "other words").map_err(|_| "refused")))),
            }
        }
        _ => {
            use std::os::unix::fs::PermissionsExt;
            let t = text(rest);
            let out = scratch_dir().join("recovery-password");
            let _ = std::fs::remove_file(&out);
            let (doc, code) = bko_holt::recoverycmd::verdict(&t, &out);
            black_box(doc.compact());
            let written = doc.get_bool("written") == Some(true);
            let m = std::fs::metadata(&out);
            if written && !m.as_ref().is_ok_and(|m| m.permissions().mode() & 0o077 == 0) {
                return Err(Finding::new("secret", "recoverycmd.verdict.out", "mode", "recoverycmd", format!("written, exit {code}, but OUT is {m:?}")));
            }
            if !written && m.is_ok() {
                return Err(Finding::new("secret", "recoverycmd.verdict.out", "left", "recoverycmd", format!("not written (exit {code}) but OUT is there")));
            }
            let _ = std::fs::remove_file(&out);
        }
    }
    Ok(())
}
