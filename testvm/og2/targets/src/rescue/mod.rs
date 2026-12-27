//! rescue's 5 targets (docs/design/ottergrind2.md §4.1): its parsers of
//! untrusted bytes grouped by what they read, each target picking a
//! parser by its first byte, as `text` does for holt.
//!
//!   plan_stick    `app::plan::read_plan`, `read_status`, `app::stick::read`,
//!                 `app::pending::read_fat_id` (the bytes as a file)
//!   repo_restore  `app::repo::config_id`, `snapshots`,
//!                 `app::restore::scan_tail` (private: the overlay), `read_lock`,
//!                 `app::restlogin::Address::read` and `scrub`
//!   time          `app::time::parse_rfc3339`, `Rule::parse` (and `at`),
//!                 `tzif_rule`, `Zone::of`
//!   keys_term     the keyboard JSON (`app::keyboard`), `term::keys::Decoder::feed`,
//!                 `term::out::Lines::parse`, `term::profile::parse_colour`
//!   text_secrets  `text::Clean` (oracle: no ESC, no control byte but `\n`,
//!                 text.rs:1-8), `bip39`, `Secret::from_bytes`, the GUI's
//!                 answer line (`pipe::flat::parse`), plain mode's
//!                 `read_line` over a byte script (`Plain` over a scripted line)

use crate::finding::{Finding, Verdict};
use crate::util::{arm, text};
use bko_rescue::json;
use std::hint::black_box;

fn d<T: std::fmt::Debug>(t: T) {
    black_box(format!("{t:?}"));
}

pub fn plan_stick(data: &[u8]) -> Verdict {
    use bko_rescue::app::{plan, stick};
    let (a, rest) = arm(data, 4);
    if a == 3 {
        // A stick's FAT identity off its device: the bytes as a file.
        let f = crate::holt::docs::scratch_dir().join("fat.img");
        if std::fs::write(&f, rest).is_ok() {
            d(bko_rescue::app::pending::read_fat_id(&f));
        }
        return Ok(());
    }
    let Ok(v) = json::parse(&text(rest)) else { return Ok(()) };
    match a {
        0 => d(plan::read_plan(&v)),
        1 => d(plan::read_status(&v)),
        _ => {
            d(stick::read(&v, None).map(|s| s.machines.iter().map(|m| (m.ok(), m.no_layout(), m.layout_too_big(), m.layouts_since_secs(), m.name())).collect::<Vec<_>>()));
            d(stick::read(&v, Some("0.2.6")).is_ok());
        }
    }
    Ok(())
}

pub fn repo_restore(data: &[u8]) -> Verdict {
    use bko_rescue::app::{repo, restlogin::Address, restore};
    let (a, rest) = arm(data, 5);
    match a {
        0 => d(repo::config_id(rest)),
        1 => d(repo::snapshots(rest)),
        2 => d(restore::read_lock(rest)),
        3 => {
            #[cfg(feature = "overlay")]
            {
                let (whole, b) = match rest.split_first() {
                    Some((w, b)) => (w & 1 == 1, b),
                    None => (true, rest),
                };
                d(bko_rescue::fuzz_api::scan_tail(b, whole));
            }
            let _ = rest;
        }
        _ => {
            // A rest-server's address with its login's password, from the
            // session's file (the first line), and what rustic-bko said.
            let (url, said) = rest.split_at(rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len()));
            let f = crate::holt::docs::scratch_dir().join("repo-url");
            if std::fs::write(&f, url).is_ok() {
                if let Ok(a) = Address::read(&f) {
                    black_box(a.scrub(said));
                }
            }
        }
    }
    Ok(())
}

pub fn time(data: &[u8]) -> Verdict {
    use bko_rescue::app::time::{parse_rfc3339, tzif_rule, Rule, Zone};
    let (a, rest) = arm(data, 3);
    let t = text(rest);
    match a {
        0 => {
            for l in t.lines() {
                if let Some((secs, off)) = parse_rfc3339(l) {
                    black_box(bko_rescue::app::time::civil(secs, off));
                    black_box(bko_rescue::app::time::stamp(secs));
                }
            }
        }
        1 => {
            for l in t.lines() {
                if let Some(r) = Rule::parse(l) {
                    for at in [0, 1_700_000_000, -1, i64::from(i32::MAX), 4_102_444_800, -2_208_988_800] {
                        d(r.at(at));
                    }
                    d(r.names());
                }
            }
        }
        _ => {
            d(tzif_rule(rest));
            // A machine's time section naming a zone read from these bytes.
            let read = |_: &str| Some(rest.to_vec());
            let v = json::parse(r#"{"zone":"Europe/Berlin","rule":"CET-1CEST,M3.5.0,M10.5.0/3"}"#).ok();
            let z = Zone::of(v.as_ref(), &read);
            d(z.show(1_700_000_000, 3600));
        }
    }
    Ok(())
}

/// A key decoder fed every byte must stay sane: no key out of nothing,
/// pending cleared by a timeout.
pub fn keys_term(data: &[u8]) -> Verdict {
    use bko_rescue::app::keyboard;
    use bko_rescue::term::{keys::Decoder, out::Lines, profile::parse_colour};
    let (a, rest) = arm(data, 3);
    match a {
        0 => {
            let mut dec = Decoder::new();
            let mut keys = Vec::new();
            for &b in rest {
                dec.feed(b, &mut keys);
            }
            dec.timeout(&mut keys);
            if dec.pending() {
                return Err(Finding::new("state", "term.keys.Decoder.timeout", "pending", "term::keys", "still pending after a timeout"));
            }
            for k in &keys {
                black_box(k.name());
            }
        }
        1 => {
            let t = text(rest);
            for l in t.lines() {
                d(Lines::parse(l));
                d(parse_colour(l));
            }
        }
        _ => {
            let Ok(v) = json::parse(&text(rest)) else { return Ok(()) };
            let kb = Some(&v);
            d(keyboard::canonical(kb).map(|x| (x.name(), x.short())));
            let desk = keyboard::desktop(kb);
            d(desk.iter().map(|x| x.name()).collect::<Vec<_>>());
            d(keyboard::boot_prompt(kb).map(|x| x.name()));
            d(keyboard::key_prompt(kb, "luks", &["cryptroot".into()], &["/dev/vda3".into()]));
            d(keyboard::moved_chars(&desk, b"p@ss{word}"));
        }
    }
    Ok(())
}

/// What `text_secrets` holds a `Clean` to (text.rs:1-8): no ESC, no C0 or
/// C1 control (a newline only in `Clean::text`), no DEL, every character
/// one cell wide (so its width is its count of characters), the cap kept.
pub fn clean_ok(c: &bko_rescue::text::Clean, newlines: bool, cap: usize) -> Result<(), String> {
    let s = c.as_str();
    if let Some(ch) = s.chars().find(|&ch| (ch.is_control() && !(newlines && ch == '\n')) || ch == '\u{1b}' || ch == '\u{7f}') {
        return Err(format!("{:?} kept {ch:?}", s.chars().take(200).collect::<String>()));
    }
    if c.width() != s.chars().count() {
        return Err(format!("width {} for {} characters", c.width(), s.chars().count()));
    }
    if s.chars().count() > cap {
        return Err(format!("{} characters over the cap {cap}", s.chars().count()));
    }
    Ok(())
}

/// Plain mode's line: bytes from a script, what was written and whether
/// echo was put back.
struct Script {
    input: std::collections::VecDeque<u8>,
    out: String,
    quiet: Vec<bool>,
}

impl bko_rescue::plain::Line for Script {
    fn write(&mut self, s: &str) -> std::io::Result<()> {
        if self.out.len() < 1 << 20 {
            self.out.push_str(s);
        }
        Ok(())
    }
    fn read(&mut self, _: Option<u64>) -> std::io::Result<bko_rescue::plain::Byte> {
        Ok(self.input.pop_front().map_or(bko_rescue::plain::Byte::Eof, bko_rescue::plain::Byte::Got))
    }
    fn quiet(&mut self, on: bool) -> std::io::Result<()> {
        self.quiet.push(on);
        Ok(())
    }
    fn now_ms(&mut self) -> u64 {
        0
    }
}

pub fn text_secrets(data: &[u8]) -> Verdict {
    use bko_rescue::text::Clean;
    let (a, rest) = arm(data, 4);
    match a {
        0 => {
            let t = text(rest);
            let cap = 1 + usize::from(rest.first().copied().unwrap_or(0)) * 8;
            for (newlines, c, cap) in [(true, Clean::text(&t, cap), cap), (false, Clean::line(&t, cap), cap), (true, Clean::text(&t, usize::MAX), usize::MAX)] {
                if let Err(e) = clean_ok(&c, newlines, cap) {
                    return Err(Finding::new("sanitise", if newlines { "text.Clean.text" } else { "text.Clean.line" }, "control", "text", e));
                }
                for l in c.lines() {
                    if let Err(e) = clean_ok(&l, false, usize::MAX) {
                        return Err(Finding::new("sanitise", "text.Clean.lines", "control", "text", e));
                    }
                }
                for w in bko_rescue::text::wrap(&c, 72) {
                    if let Err(e) = clean_ok(&w, false, usize::MAX) {
                        return Err(Finding::new("sanitise", "text.wrap", "control", "text", e));
                    }
                }
            }
        }
        1 => {
            let t = text(rest);
            for w in t.split_whitespace() {
                d(bko_rescue::bip39::typed(w));
                d(bko_rescue::bip39::complete(w));
                d(bko_rescue::bip39::starting(w).len());
            }
        }
        2 => {
            d(bko_rescue::pipe::flat::parse(rest));
            let s = bko_rescue::secret::Secret::from_bytes(rest);
            let n = s.len();
            if s.expose() != &rest[..n] || (n < rest.len() && !s.is_full()) {
                return Err(Finding::new("secret", "secret.Secret.from_bytes", "differs", "secret", format!("kept {n} of {} bytes, not their start", rest.len())));
            }
            black_box((s.chars(), s.non_ascii()));
        }
        _ => return plain(rest),
    }
    Ok(())
}

/// Plain mode over a byte script: a dialog by the first byte, the rest
/// typed.  Oracle (plain.rs's own fuzz test): no control byte or escape
/// out but `\n`, an answer the dialog has, echo always back on.
fn plain(data: &[u8]) -> Verdict {
    use bko_rescue::plain::Plain;
    use bko_rescue::term::out::Lines;
    use bko_rescue::text::Clean;
    use bko_rescue::ui::{Answer, Chrome, Input, Menu, Password, Question, Ui};
    let (a, rest) = arm(data, 4);
    let o = |s: &str| Clean::ours(s);
    let line = Script { input: rest.iter().copied().collect(), out: String::new(), quiet: Vec::new() };
    let mut p = Plain::new(line, Lines::Utf8);
    match a {
        0 => {
            let m = Menu::new(Chrome::ours("a", "b"), o("x"), vec![(o("one"), o("1")), (o("two"), o("2"))]);
            if let Answer::Ok(i) = p.menu(&m) {
                if i >= 2 {
                    return Err(Finding::new("answer", "plain.menu", "out-of-range", "plain", format!("menu answered {i} of 2")));
                }
            }
        }
        1 => {
            let _ = p.password(&Password::new(Chrome::ours("a", "b"), o("x")));
        }
        2 => {
            if let Answer::Ok(s) = p.input(&Input::new(Chrome::ours("a", "b"), o("x"))) {
                if s.chars().any(char::is_control) {
                    return Err(Finding::new("sanitise", "plain.input", "control", "plain", format!("{s:?}")));
                }
            }
        }
        _ => {
            let _ = p.yes_no(&Question::new(Chrome::ours("a", "b"), o("x")));
        }
    }
    let f = p.into_line();
    if let Some(b) = f.out.bytes().find(|&b| !(b == b'\n' || (0x20..0x7f).contains(&b) || b >= 0x80)) {
        return Err(Finding::new("sanitise", "plain.out", "control", "plain", format!("byte {b:#x} written: {:?}", f.out.chars().take(300).collect::<String>())));
    }
    if f.out.contains('\u{9b}') {
        return Err(Finding::new("sanitise", "plain.out", "csi", "plain", "U+009B written"));
    }
    let on = f.quiet.iter().filter(|&&q| q).count();
    if on != f.quiet.len() - on {
        return Err(Finding::new("state", "plain.quiet", "echo-off", "plain", format!("echo off {on} times, on {} times", f.quiet.len() - on)));
    }
    Ok(())
}
