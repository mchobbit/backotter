//! P1-P5's bodies and the host checks' cases (see prop/mod.rs).

use super::{hex, jstr, Gen};
use crate::finding::{Finding, Verdict};
use crate::util::{arm, crc32, sha256_hex, text};
use bko_holt::json::{self, Value};

// --- P1 json ----------------------------------------------------------------------------------

fn gen_float(g: &mut Gen) -> f64 {
    let f = match g.byte() % 3 {
        0 => g.pick(&[0.0, -0.0, 0.1, 0.5, 1.5, -2.25, 1e300, -1e300, 5e-324, f64::MAX, f64::MIN, f64::MIN_POSITIVE, f64::EPSILON, 9_223_372_036_854_775_808.0, 123_456_789.125, 1e21, 1e-7, 3.0]),
        1 => g.edge_i64() as f64 / (f64::from(g.byte()) + 1.0),
        _ => f64::from_bits(g.u64()),
    };
    if f.is_finite() { f } else { 0.25 }
}

/// A value of depth at most MAX_DEPTH: every JSON form, edge numbers,
/// strings of any character, objects with distinct keys.
pub fn gen_value(g: &mut Gen, depth: usize) -> Value {
    let kinds = if depth >= 6 { 6 } else { 8 };
    match g.below(kinds) {
        0 => Value::Null,
        1 => Value::Bool(g.byte() & 1 == 1),
        2 => Value::Int(g.edge_i64()),
        3 => {
            let u = g.edge_u64();
            if i64::try_from(u).is_ok() { Value::Int(u as i64) } else { Value::UInt(u) }
        }
        4 => Value::Float(gen_float(g)),
        5 => Value::Str(g.string(24, false)),
        6 => Value::Arr((0..g.len(5)).map(|_| gen_value(g, depth + 1)).collect()),
        _ => {
            let mut kv: Vec<(String, Value)> = Vec::new();
            for _ in 0..g.len(5) {
                let k = g.string(12, false);
                if !kv.iter().any(|(x, _)| *x == k) {
                    let v = gen_value(g, depth + 1);
                    kv.push((k, v));
                }
            }
            Value::Obj(kv)
        }
    }
}

/// The class of the first leaf of V that the printer and parser may
/// treat apart: a string's control, DEL or astral character, a big or
/// negative number, a float, else `plain`.
fn json_class(v: &Value) -> &'static str {
    match v {
        Value::Str(s) => {
            if s.chars().any(|c| c == '\u{7f}') {
                "del"
            } else if s.chars().any(char::is_control) {
                "control"
            } else if s.chars().any(|c| c as u32 > 0xffff) {
                "astral"
            } else if s.is_empty() {
                "empty"
            } else {
                "plain"
            }
        }
        Value::UInt(_) => "max",
        Value::Int(n) if *n < 0 => "negative",
        Value::Float(_) => "float",
        Value::Arr(a) => a.iter().map(json_class).find(|c| *c != "plain").unwrap_or("plain"),
        Value::Obj(kv) => kv
            .iter()
            .flat_map(|(k, v)| [json_class(&Value::Str(k.clone())), json_class(v)])
            .find(|c| *c != "plain")
            .unwrap_or("plain"),
        _ => "plain",
    }
}

fn round_trip(v: &Value) -> Verdict {
    for (form, s) in [("compact", v.compact()), ("pretty", v.pretty())] {
        match json::parse(&s) {
            Ok(w) if w == *v => {}
            Ok(w) => {
                return Err(Finding::new("round-trip", &format!("json.{form}"), json_class(v), "json",
                    format!("parse({form}(v)) != v: printed {:?}, read back {:?}", trunc(&s), trunc(&w.compact()))));
            }
            Err(e) => {
                return Err(Finding::new("round-trip", &format!("json.{form}"), json_class(v), "json",
                    format!("parse refuses what {form} printed: {e:?} on {:?}", trunc(&s))));
            }
        }
    }
    Ok(())
}

fn trunc(s: &str) -> String {
    s.chars().take(300).collect()
}

/// P1: arm 0 a generated value's round trip, arm 1 the text as a document
/// (when it parses: its printing read back equal, and printed again the
/// same).
pub fn json(data: &[u8]) -> Verdict {
    let (a, rest) = arm(data, 2);
    if a == 0 {
        return round_trip(&gen_value(&mut Gen::new(rest), 0));
    }
    let Ok(v) = json::parse(&text(rest)) else { return Ok(()) };
    round_trip(&v)?;
    let c = v.compact();
    match json::parse(&c) {
        Ok(w) if w.compact() == c => Ok(()),
        _ => Err(Finding::new("fixed-point", "json.compact", json_class(&v), "json", format!("print(parse(s)) is no fixed point: {:?}", trunc(&c)))),
    }
}

// --- P2 bytes ---------------------------------------------------------------------------------

/// og2's own base64 (RFC 4648, padded): the differential's other side.
pub fn b64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                o.push(char::from(A[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                o.push('=');
            }
        }
    }
    o
}

fn pad_class(n: usize) -> &'static str {
    match n % 3 {
        0 if n == 0 => "empty",
        0 => "unpadded",
        1 => "pad2",
        _ => "pad1",
    }
}

fn gen_bytes(g: &mut Gen) -> Vec<u8> {
    match g.byte() % 4 {
        0 => {
            let n = g.pick(&[0usize, 1, 2, 3, 4, 5, 6, 63, 64, 65, 255, 256, 1023, 1024]);
            (0..n).map(|_| g.byte()).collect()
        }
        1 => vec![g.pick(&[0u8, 0xff, b'=', 0x80]); g.len(200)],
        _ => g.bytes(300),
    }
}

/// P2: base64 both ways, utf16le, crc32 and sha256 against og2's own.
pub fn bytes(data: &[u8]) -> Verdict {
    use bko_holt::bytes as hb;
    let mut g = Gen::new(data);
    let b = gen_bytes(&mut g);
    let e = hb::base64(&b);
    if e != b64(&b) {
        return Err(Finding::new("differential", "bytes.base64", pad_class(b.len()), "bytes", format!("base64({}) = {e:?}, RFC 4648 {:?}", hex(&b), b64(&b))));
    }
    if hb::unbase64(&e).as_deref() != Some(&b[..]) {
        return Err(Finding::new("round-trip", "bytes.unbase64", pad_class(b.len()), "bytes",
            format!("unbase64({e:?}) = {:?}, not {}", hb::unbase64(&e).map(|x| hex(&x)), hex(&b))));
    }
    if hb::crc32(&b) != crc32(&b) {
        return Err(Finding::new("differential", "bytes.crc32", pad_class(b.len()), "bytes", format!("crc32({}) = {:08x}, og2's {:08x}", hex(&b), hb::crc32(&b), crc32(&b))));
    }
    if hex(&hb::sha256(&b)) != sha256_hex(&b) {
        return Err(Finding::new("differential", "bytes.sha256", pad_class(b.len()), "bytes", format!("sha256({}) differs from og2's", hex(&b))));
    }
    let s = g.string(40, true);
    let mut u: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if g.chance(128) {
        u.extend_from_slice(&[0, 0]);
        u.extend(g.bytes(6));
    }
    if hb::utf16le(&u) != s {
        return Err(Finding::new("round-trip", "bytes.utf16le", if s.chars().any(|c| c as u32 > 0xffff) { "astral" } else { "plain" }, "bytes",
            format!("utf16le({}) = {:?}, not {s:?}", hex(&u), hb::utf16le(&u))));
    }
    Ok(())
}

/// A P2 host case: the bytes and holt's base64, unbase64, crc32, sha256 of
/// them (Python's base64, zlib and hashlib check each).
pub fn bytes_case(g: &mut Gen) -> String {
    use bko_holt::bytes as hb;
    let b = gen_bytes(g);
    let e = hb::base64(&b);
    format!(
        "{{\"hex\":\"{}\",\"b64\":{},\"unb64\":{},\"crc32\":{},\"sha256\":\"{}\"}}",
        hex(&b),
        jstr(&e),
        hb::unbase64(&e).map_or("null".into(), |x| format!("\"{}\"", hex(&x))),
        hb::crc32(&b),
        hex(&hb::sha256(&b))
    )
}

// --- P3 shell quoting -------------------------------------------------------------------------

/// One POSIX sh word read as dash and bash read it (a command's argument,
/// not interactive): quotes, backslashes; any character the shell would
/// split, expand, glob or treat as an operator unquoted is an error.
pub fn sh_word(q: &str) -> Result<String, String> {
    let c: Vec<char> = q.chars().collect();
    let mut i = 0;
    let mut out = String::new();
    while i < c.len() {
        match c[i] {
            '\'' => {
                let end = c[i + 1..].iter().position(|&x| x == '\'').ok_or("an unclosed single quote")?;
                out.extend(&c[i + 1..i + 1 + end]);
                i += end + 2;
            }
            '"' => {
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err("an unclosed double quote".into()),
                        Some('"') => break,
                        Some('\\') if matches!(c.get(i + 1), Some('$' | '`' | '"' | '\\' | '\n')) => {
                            if c[i + 1] != '\n' {
                                out.push(c[i + 1]);
                            }
                            i += 2;
                        }
                        Some('$' | '`') => return Err("an expansion in double quotes".into()),
                        Some(&x) => {
                            out.push(x);
                            i += 1;
                        }
                    }
                }
                i += 1;
            }
            '\\' => {
                match c.get(i + 1) {
                    None => return Err("a backslash at the end".into()),
                    Some('\n') => {}
                    Some(&x) => out.push(x),
                }
                i += 2;
            }
            x if x.is_whitespace() && x.is_ascii() => return Err(format!("an unquoted {x:?} splits the word")),
            x @ (';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '[' | '{' | '}' | '\0') => {
                return Err(format!("an unquoted {x:?}"));
            }
            x @ ('#' | '~') if i == 0 => return Err(format!("an unquoted {x:?} at the word's start")),
            x => {
                out.push(x);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn quote_class(s: &str) -> &'static str {
    if s.is_empty() {
        "empty"
    } else if s.ends_with('\'') {
        "ends-quote"
    } else if s.contains('\'') {
        "quote"
    } else if s.chars().any(|c| !c.is_ascii_alphanumeric()) {
        "special"
    } else {
        "plain"
    }
}

fn gen_quotable(g: &mut Gen) -> String {
    let mut s = g.string(24, true);
    match g.byte() % 6 {
        0 => s.push('\''),
        1 => s.insert(0, '\''),
        2 => s = s.replace('a', "'"),
        _ => {}
    }
    s
}

/// P3 in-process: `shell_quote(s)` read back by `sh_word` is `s`.
pub fn quote(data: &[u8]) -> Verdict {
    let s = gen_quotable(&mut Gen::new(data));
    let q = bko_holt::load::shell_quote(&s);
    match sh_word(&q) {
        Ok(w) if w == s => Ok(()),
        Ok(w) => Err(Finding::new("invariant", "quoting.sh_word", quote_class(&s), "load", format!("shell_quote({s:?}) = {q:?} reads back as {w:?}"))),
        Err(e) => Err(Finding::new("invariant", "quoting.sh_word", quote_class(&s), "load", format!("shell_quote({s:?}) = {q:?}: {e}"))),
    }
}

/// A P3 host case: the string and its quoting, for `sh -c "printf %s Q"`.
pub fn quote_case(g: &mut Gen) -> String {
    let s = gen_quotable(g);
    format!("{{\"s\":{},\"hex\":\"{}\",\"quoted\":{},\"class\":\"{}\"}}", jstr(&s), hex(s.as_bytes()), jstr(&bko_holt::load::shell_quote(&s)), quote_class(&s))
}

// --- P4 names ---------------------------------------------------------------------------------

/// libblkid's kept ASCII (`blkid_encode_string`): letters, digits, "#+-.:=@_".
fn udev_kept(c: char) -> bool {
    c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c)
}

/// udev_encode's output alphabet: kept ASCII, non-ASCII, and `\xNN`.
pub fn udev_form(e: &str) -> Result<(), String> {
    let b = e.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            if !(b.get(i + 1) == Some(&b'x') && b.len() >= i + 4 && b[i + 2..i + 4].iter().all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())) {
                return Err(format!("a backslash at {i} starts no \\xNN"));
            }
            i += 4;
        } else if b[i].is_ascii() && !udev_kept(char::from(b[i])) {
            return Err(format!("{:?} at {i} left unescaped", char::from(b[i])));
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn name_class(s: &str) -> &'static str {
    if s.is_empty() {
        "empty"
    } else if s.contains(' ') {
        "space"
    } else if s.contains('\\') {
        "backslash"
    } else if s.chars().any(|c| !c.is_ascii()) {
        "non-ascii"
    } else if s.chars().any(|c| c.is_ascii_control()) {
        "control"
    } else {
        "plain"
    }
}

/// P4: udev's escapes both ways (encode through the overlay) and the
/// encoded alphabet; `safe_name` with holt's own extras never passes `/`,
/// `.`, `..` or NUL.
pub fn names(data: &[u8]) -> Verdict {
    let mut g = Gen::new(data);
    let s = g.string(24, false);
    let d = bko_holt::report::udev_decode(&s);
    std::hint::black_box(&d);
    #[cfg(feature = "overlay")]
    {
        let e = bko_holt::fuzz_api::udev_encode(&s);
        if let Err(why) = udev_form(&e) {
            return Err(Finding::new("round-trip", "udev.encode", name_class(&s), "report", format!("udev_encode({s:?}) = {e:?}: {why}")));
        }
        let back = bko_holt::report::udev_decode(&e);
        if back != s {
            return Err(Finding::new("round-trip", "udev.decode", name_class(&s), "report", format!("udev_decode(udev_encode({s:?})) = {back:?}")));
        }
    }
    for extra in [&b"-_"[..], b"-"] {
        let n = if g.chance(64) { g.pick(&["/", ".", "..", "a/b", "\0", "a\0", "-", "_"]).to_string() } else { s.clone() };
        if bko_holt::sys::safe_name(&n, extra) && (n.contains('/') || n.contains('\0') || n == "." || n == ".." || n.is_empty()) {
            return Err(Finding::new("invariant", "sys.safe_name", name_class(&n), "sys", format!("safe_name({n:?}, {:?}) passes", String::from_utf8_lossy(extra))));
        }
    }
    Ok(())
}

// --- P5 time ----------------------------------------------------------------------------------

fn tz_name(g: &mut Gen, wide: bool) -> String {
    if g.chance(48) {
        let sign = if g.byte() & 1 == 1 { '+' } else { '-' };
        return format!("<{sign}{:02}{}>", g.below(15), if g.chance(64) { "30" } else { "" });
    }
    let n = if wide && g.chance(16) { g.pick(&[2usize, 17]) } else { 3 + g.below(4) };
    (0..n).map(|_| char::from(b'A' + g.byte() % 26)).collect()
}

fn tz_time(g: &mut Gen, max_h: u32, signed: bool) -> String {
    let h = g.below(max_h as usize + 1);
    let sign = if signed && g.chance(64) { "-" } else if g.chance(16) { "+" } else { "" };
    let mut s = format!("{sign}{h}");
    if g.chance(64) {
        s += &format!(":{:02}", g.pick(&[0, 15, 30, 45, 59]));
        if g.chance(48) {
            s += &format!(":{:02}", g.below(60));
        }
    }
    s
}

fn tz_date(g: &mut Gen, wide: bool) -> String {
    let d = match g.byte() % 8 {
        0 => format!("J{}", 1 + g.below(365)),
        1 => format!("{}", g.below(366)),
        _ => format!("M{}.{}.{}", 1 + g.below(12), 1 + g.below(5), g.below(7)),
    };
    if g.chance(96) {
        let t = if wide { tz_time(g, 167, true) } else { tz_time(g, 24, false) };
        format!("{d}/{t}")
    } else {
        d
    }
}

/// A POSIX TZ rule. WIDE: RFC 8536's extensions and names of bad lengths
/// too (a host check on glibc uses the plain ones).
pub fn gen_rule(g: &mut Gen, wide: bool) -> String {
    let mut r = tz_name(g, wide) + &tz_time(g, if wide { 24 } else { 14 }, true);
    if g.chance(200) {
        r += &tz_name(g, wide);
        if g.chance(64) {
            r += &tz_time(g, if wide { 24 } else { 14 }, true);
        }
        if g.chance(220) {
            r += &format!(",{},{}", tz_date(g, wide), tz_date(g, wide));
        }
    }
    r
}

/// Instants: whole years 1900-2200, the edges of i32, and around a
/// rule's likely changes (the year's months, ±1 s).
pub fn gen_instants(g: &mut Gen) -> Vec<i64> {
    let mut v = Vec::new();
    for _ in 0..8 {
        let t = match g.byte() % 4 {
            0 => g.pick(&[0, -1, 1, i64::from(i32::MAX), i64::from(i32::MIN), 4_102_444_800, 951_782_400, -2_208_988_800]),
            _ => {
                let year = 1971 + g.below(130) as i64;
                let day = g.below(366) as i64;
                let secs = g.below(86_400) as i64;
                (year - 1970) * 31_556_952 + day * 86_400 + secs + g.pick(&[-1, 0, 1])
            }
        };
        v.push(t);
    }
    v
}

fn rescue_at(rule: &str, at: &[i64]) -> Option<Vec<(i32, String)>> {
    let r = bko_rescue::app::time::Rule::parse(rule)?;
    Some(at.iter().map(|&t| { let (o, a) = r.at(t); (o, a.to_string()) }).collect())
}

#[cfg(feature = "overlay")]
fn holt_at(rule: &str, at: &[i64]) -> Option<Vec<(i32, String)>> {
    bko_holt::fuzz_api::tz_rule(rule, at)
}

#[cfg(not(feature = "overlay"))]
fn holt_at(rule: &str, at: &[i64]) -> Option<Vec<(i32, String)>> {
    rescue_at(rule, at)
}

/// P5 in-process: holt's rule against bko-rescue's (which reads the same
/// text), on generated rules and instants; the answer is the standard or
/// the summer one.
pub fn time(data: &[u8]) -> Verdict {
    let mut g = Gen::new(data);
    let rule = gen_rule(&mut g, true);
    let at = gen_instants(&mut g);
    let (h, r) = (holt_at(&rule, &at), rescue_at(&rule, &at));
    match (&h, &r) {
        (Some(h), Some(r)) => {
            for (i, (x, y)) in h.iter().zip(r).enumerate() {
                if x != y {
                    return Err(Finding::new("differential", "tz.at", if x.1 == y.1 { "offset" } else { "abbreviation" }, "tz",
                        format!("rule {rule:?} at {}: holt {x:?}, bko-rescue {y:?}", at[i])));
                }
            }
            Ok(())
        }
        (None, None) => Ok(()),
        _ => Err(Finding::new("differential", "tz.parse", if h.is_some() { "holt-only" } else { "rescue-only" }, "tz",
            format!("rule {rule:?}: holt {}, bko-rescue {}", if h.is_some() { "reads it" } else { "refuses it" }, if r.is_some() { "reads it" } else { "refuses it" }))),
    }
}

/// A P5 host case: a plain rule, instants and holt's answers (bko-rescue's
/// without the overlay), for glibc's `time.localtime` under `TZ=RULE`.
pub fn time_case(g: &mut Gen) -> String {
    let rule = gen_rule(g, false);
    let at = gen_instants(g);
    let ours = holt_at(&rule, &at);
    let ours = ours.map_or("null".into(), |v| format!("[{}]", v.iter().map(|(o, a)| format!("[{o},{}]", jstr(a))).collect::<Vec<_>>().join(",")));
    format!("{{\"rule\":{},\"at\":[{}],\"ours\":{ours},\"impl\":\"{}\"}}", jstr(&rule), at.iter().map(i64::to_string).collect::<Vec<_>>().join(","),
        if crate::OVERLAY { "holt" } else { "bko-rescue" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sh_word_reads_quoting() {
        assert_eq!(sh_word("abc").unwrap(), "abc");
        assert_eq!(sh_word("'a b'").unwrap(), "a b");
        assert_eq!(sh_word("'it'\\''s'").unwrap(), "it's");
        assert_eq!(sh_word("\"a\\$b\"").unwrap(), "a$b");
        assert!(sh_word("'it''").is_err());
        assert!(sh_word("a b").is_err());
        assert!(sh_word("$x").is_err());
        assert!(sh_word("~x").is_err());
    }

    #[test]
    fn b64_known() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
    }

    #[test]
    fn udev_form_checks() {
        assert!(udev_form("a\\x20b").is_ok());
        assert!(udev_form("a b").is_err());
        assert!(udev_form("a\\x2").is_err());
        assert!(udev_form("é").is_ok());
    }
}
