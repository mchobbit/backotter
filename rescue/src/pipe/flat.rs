//! The GUI's answers, read (docs/design/ui.md, "bko-rescue-gui: the pipe
//! protocol and the skin", "Framing" and "Secrets").  Not json.rs: an
//! answer is one flat object (strings, integers, booleans, null, and
//! arrays of strings or of integers, nothing nested), and the strings of
//! `secret` and `secrets` go straight from the line buffer into `Secret`s,
//! a character at a time, so no `String` ever holds a secret.
//!
//! - The line must be UTF-8 (checked in place, no copy), else `NotUtf8`.
//! - Only the keys in `KEYS` are kept; any other key's value is read and
//!   thrown away (unknown fields are ignored), its strings never stored.
//! - A known key twice, or a value of the wrong kind for its key (nested,
//!   a fraction, an integer past i64, an array of strings and integers
//!   mixed) is `Field(KEY)`.  Anything else that isn't this JSON is
//!   `NotJson`.
//! - A secret past `secret::CAP` is no fault: a person can paste one.  Its
//!   key's value is `Over`, every byte of it (and of the other `secrets`)
//!   wiped, and pipe/mod.rs refuses it as the full screen's field would
//!   stop taking characters.
//! - Control characters in a secret are dropped, as the full screen's
//!   field drops them from the keyboard; other strings keep them for
//!   pipe/mod.rs to drop or refuse.
//! - Nothing here recurses, so no line can blow the stack.

use std::fmt;

use crate::secret::Secret;

/// The keys an answer (or the GUI's hello) may have.  Others are ignored.
pub const KEYS: &[&str] = &[
    "bko_rescue_ui",
    "type",
    "program",
    "version",
    "id",
    "answer",
    "n",
    "pick",
    "typed",
    "text",
    "secret",
    "secrets",
    "yes",
    "choices",
    "moved",
];

/// A kept field's value.
pub enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    /// Strings or integers, never mixed; `[]` is an empty one.
    Arr(Vec<Item>),
    /// `secret`'s string.
    Secret(Secret),
    /// `secrets`' strings.
    Secrets(Vec<Secret>),
    /// `secret`, or one of `secrets`, past `secret::CAP`: nothing kept.
    Over,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Int(i64),
    Str(String),
}

/// By hand, as `Secret` has no `Debug`: a secret's length only, never its
/// bytes.
impl fmt::Debug for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // autorewritten
        let length = |s: &Secret| format!("<{} bytes>", s.len());
        match self {
            Val::Null => write!(f, "Null"),
            Val::Bool(b) => write!(f, "Bool({b})"),
            Val::Int(n) => write!(f, "Int({n})"),
            Val::Str(s) => write!(f, "Str({s:?})"),
            Val::Arr(items) => write!(f, "Arr({items:?})"),
            Val::Secret(s) => write!(f, "Secret({})", length(s)),
            Val::Secrets(all) => {
                let lengths: Vec<String> = all.iter().map(length).collect();
                write!(f, "Secrets({lengths:?})")
            }
            Val::Over => write!(f, "Over"),
        }
    }
}

/// Why a line wasn't taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    NotUtf8,
    NotJson,
    /// A known key's value is wrong, or the key came twice.
    Field(&'static str),
}

impl Bad {
    /// The `error` message's `why`: the fault and the field, never the
    /// line's content.
    pub fn why(self) -> String {
        match self {
            Bad::NotUtf8 => "not utf-8".to_string(),
            Bad::NotJson => "not json".to_string(),
            Bad::Field(key) => format!("bad field {key}"),
        }
    }
}

/// An answer's kept fields, in the order they came.
#[derive(Debug, Default)]
pub struct Flat {
    fields: Vec<(&'static str, Val)>,
}

/// `str`, `int` and `bool` give None for a field of another kind too.
impl Flat {
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Val::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Val::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The field, taken out (a secret moves to its caller).
    pub fn take(&mut self, key: &str) -> Option<Val> {
        let i = self.fields.iter().position(|(k, _)| *k == key)?;
        Some(self.fields.remove(i).1)
    }
}

/// One answer line, without its newline.
pub fn parse(line: &[u8]) -> Result<Flat, Bad> {
    if std::str::from_utf8(line).is_err() {
        return Err(Bad::NotUtf8);
    }
    let mut p = P { b: line, i: 0 };
    p.object()
}

/// A key as read: at most KEY_MAX bytes kept; a longer one is no known
/// key.
const KEY_MAX: usize = 16;

struct KeyBuf {
    b: [u8; KEY_MAX],
    len: usize,
    over: bool,
}

/// Where a string's characters go.
enum Sink<'s> {
    Str(&'s mut String),
    /// Control characters dropped; `over` set (and nothing more kept) once
    /// it is full.
    Secret(&'s mut Secret, &'s mut bool),
    Key(&'s mut KeyBuf),
    Skip,
}

impl Sink<'_> {
    fn push(&mut self, c: char) {
        // autoreviewed: original kept
        match self {
            Sink::Str(s) => s.push(c),
            Sink::Secret(s, over) => {
                if !c.is_control() && !**over && !s.push_char(c) {
                    **over = true;
                }
            }
            Sink::Key(k) => {
                let mut tmp = [0u8; 4];
                let e = c.encode_utf8(&mut tmp).as_bytes();
                if k.len + e.len() <= KEY_MAX {
                    k.b[k.len..k.len + e.len()].copy_from_slice(e);
                    k.len += e.len();
                } else {
                    k.over = true;
                }
            }
            Sink::Skip => {}
        }
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn object(&mut self) -> Result<Flat, Bad> {
        // autoreviewed: original kept
        self.ws();
        if !self.eat(b'{') {
            return Err(Bad::NotJson);
        }
        let mut f = Flat::default();
        self.ws();
        if !self.eat(b'}') {
            loop {
                self.ws();
                let key = self.key()?;
                self.ws();
                if !self.eat(b':') {
                    return Err(Bad::NotJson);
                }
                self.ws();
                match key {
                    Some(k) => {
                        if f.has(k) {
                            return Err(Bad::Field(k));
                        }
                        let v = self.value(k)?;
                        f.fields.push((k, v));
                    }
                    None => self.skip_value()?,
                }
                self.ws();
                if self.eat(b',') {
                    continue;
                }
                if self.eat(b'}') {
                    break;
                }
                return Err(Bad::NotJson);
            }
        }
        self.ws();
        if self.i != self.b.len() {
            return Err(Bad::NotJson);
        }
        Ok(f)
    }

    /// A key: one of KEYS, or None for any other.
    fn key(&mut self) -> Result<Option<&'static str>, Bad> {
        // autoreviewed: original kept
        let mut k = KeyBuf {
            b: [0; KEY_MAX],
            len: 0,
            over: false,
        };
        self.string(&mut Sink::Key(&mut k))?;
        if k.over {
            return Ok(None);
        }
        Ok(KEYS.iter().copied().find(|x| x.as_bytes() == &k.b[..k.len]))
    }

    fn value(&mut self, k: &'static str) -> Result<Val, Bad> {
        // autoreviewed: original kept
        let secret = k == "secret";
        let secrets = k == "secrets";
        match self.peek() {
            Some(b'"') if secret => {
                let mut s = Secret::new();
                let mut over = false;
                self.string(&mut Sink::Secret(&mut s, &mut over))?;
                if over {
                    // `s` drops here, wiped.
                    return Ok(Val::Over);
                }
                Ok(Val::Secret(s))
            }
            Some(b'"') if !secrets => {
                let mut s = String::new();
                self.string(&mut Sink::Str(&mut s))?;
                Ok(Val::Str(s))
            }
            Some(b'[') if !secret => self.array(k, secrets),
            Some(b'-' | b'0'..=b'9') if !secret && !secrets => Ok(Val::Int(self.int(k)?)),
            Some(b't' | b'f' | b'n') if !secret && !secrets => match self.literal()? {
                Some(b) => Ok(Val::Bool(b)),
                None => Ok(Val::Null),
            },
            Some(b'"' | b'[' | b'{' | b'-' | b'0'..=b'9' | b't' | b'f' | b'n') => {
                Err(Bad::Field(k))
            }
            _ => Err(Bad::NotJson),
        }
    }

    fn array(&mut self, k: &'static str, secrets: bool) -> Result<Val, Bad> {
        // autoreviewed: original kept
        self.i += 1;
        let mut items: Vec<Item> = Vec::new();
        let mut keep: Vec<Secret> = Vec::new();
        let mut any_over = false;
        self.ws();
        if !self.eat(b']') {
            loop {
                self.ws();
                match self.peek() {
                    Some(b'"') if secrets => {
                        let mut s = Secret::new();
                        let mut over = false;
                        self.string(&mut Sink::Secret(&mut s, &mut over))?;
                        // An over-long one drops here, wiped; the rest at the end.
                        if over {
                            any_over = true;
                        } else {
                            keep.push(s);
                        }
                    }
                    Some(b'"') => {
                        if matches!(items.first(), Some(Item::Int(_))) {
                            return Err(Bad::Field(k));
                        }
                        let mut s = String::new();
                        self.string(&mut Sink::Str(&mut s))?;
                        items.push(Item::Str(s));
                    }
                    Some(b'-' | b'0'..=b'9') if !secrets => {
                        if matches!(items.first(), Some(Item::Str(_))) {
                            return Err(Bad::Field(k));
                        }
                        let n = self.int(k)?;
                        items.push(Item::Int(n));
                    }
                    Some(b'[' | b'{' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9') => {
                        return Err(Bad::Field(k));
                    }
                    _ => return Err(Bad::NotJson),
                }
                self.ws();
                if self.eat(b',') {
                    continue;
                }
                if self.eat(b']') {
                    break;
                }
                return Err(Bad::NotJson);
            }
        }
        if secrets && any_over {
            // `keep` drops here, wiped.
            Ok(Val::Over)
        } else if secrets {
            Ok(Val::Secrets(keep))
        } else {
            Ok(Val::Arr(items))
        }
    }

    /// An integer: JSON's grammar, no fraction or exponent, within i64.
    fn int(&mut self, k: &'static str) -> Result<i64, Bad> {
        // autoreviewed: original kept
        let neg = self.eat(b'-');
        let start = self.i;
        let mut n: i64 = 0;
        let mut over = false;
        while let Some(c @ b'0'..=b'9') = self.peek() {
            let d = i64::from(c - b'0');
            match n.checked_mul(10).and_then(|x| {
                if neg {
                    x.checked_sub(d)
                } else {
                    x.checked_add(d)
                }
            }) {
                Some(x) => n = x,
                None => over = true,
            }
            self.i += 1;
        }
        let digits = self.i - start;
        if digits == 0 || (digits > 1 && self.b[start] == b'0') {
            return Err(Bad::NotJson);
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) || over {
            return Err(Bad::Field(k));
        }
        Ok(n)
    }

    /// true, false (Some) or null (None).
    fn literal(&mut self) -> Result<Option<bool>, Bad> {
        // autoreviewed: original kept
        for (word, v) in [
            (&b"true"[..], Some(true)),
            (b"false", Some(false)),
            (b"null", None),
        ] {
            if self.b[self.i..].starts_with(word) {
                self.i += word.len();
                return Ok(v);
            }
        }
        Err(Bad::NotJson)
    }

    /// Any JSON number, for a field that isn't kept.
    fn skip_number(&mut self) -> Result<(), Bad> {
        // autoreviewed: original kept
        self.eat(b'-');
        let start = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        let digits = self.i - start;
        if digits == 0 || (digits > 1 && self.b[start] == b'0') {
            return Err(Bad::NotJson);
        }
        if self.eat(b'.') {
            let s = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == s {
                return Err(Bad::NotJson);
            }
        }
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'+') {
                self.eat(b'-');
            }
            let s = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == s {
                return Err(Bad::NotJson);
            }
        }
        Ok(())
    }

    fn skip_scalar(&mut self) -> Result<(), Bad> {
        match self.peek() {
            Some(b'"') => self.string(&mut Sink::Skip),
            Some(b'-' | b'0'..=b'9') => self.skip_number(),
            Some(b't' | b'f' | b'n') => self.literal().map(|_| ()),
            _ => Err(Bad::NotJson),
        }
    }

    /// An unknown field's value: a scalar or an array of scalars.
    fn skip_value(&mut self) -> Result<(), Bad> {
        // autoreviewed: original kept
        if !self.eat(b'[') {
            return self.skip_scalar();
        }
        self.ws();
        if self.eat(b']') {
            return Ok(());
        }
        loop {
            self.ws();
            self.skip_scalar()?;
            self.ws();
            if self.eat(b',') {
                continue;
            }
            if self.eat(b']') {
                return Ok(());
            }
            return Err(Bad::NotJson);
        }
    }

    fn hex4(&mut self) -> Result<u32, Bad> {
        // autoreviewed: original kept
        let mut v = 0u32;
        for _ in 0..4 {
            let d = match self.peek() {
                Some(c @ b'0'..=b'9') => c - b'0',
                Some(c @ b'a'..=b'f') => c - b'a' + 10,
                Some(c @ b'A'..=b'F') => c - b'A' + 10,
                _ => return Err(Bad::NotJson),
            };
            v = v * 16 + u32::from(d);
            self.i += 1;
        }
        Ok(v)
    }

    /// A string, its escapes undone, into `sink` a character at a time.
    /// The line is UTF-8 (`parse` checked), so a lead byte's character is
    /// whole.
    fn string(&mut self, sink: &mut Sink<'_>) -> Result<(), Bad> {
        // autoreviewed: original kept
        if !self.eat(b'"') {
            return Err(Bad::NotJson);
        }
        loop {
            let Some(b) = self.peek() else {
                return Err(Bad::NotJson);
            };
            self.i += 1;
            let c = match b {
                b'"' => return Ok(()),
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err(Bad::NotJson);
                    };
                    self.i += 1;
                    match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = match hi {
                                0xd800..=0xdbff => {
                                    if !(self.eat(b'\\') && self.eat(b'u')) {
                                        return Err(Bad::NotJson);
                                    }
                                    let lo = self.hex4()?;
                                    if !(0xdc00..=0xdfff).contains(&lo) {
                                        return Err(Bad::NotJson);
                                    }
                                    0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
                                }
                                0xdc00..=0xdfff => return Err(Bad::NotJson),
                                x => x,
                            };
                            char::from_u32(code).ok_or(Bad::NotJson)?
                        }
                        _ => return Err(Bad::NotJson),
                    }
                }
                0x00..=0x1f => return Err(Bad::NotJson),
                0x20..=0x7f => char::from(b),
                _ => {
                    let n = match b {
                        0xf0.. => 4,
                        0xe0.. => 3,
                        _ => 2,
                    };
                    let lead = u32::from(b) & (0x7f >> n);
                    let mut code = lead;
                    for _ in 1..n {
                        let Some(x) = self.peek() else {
                            return Err(Bad::NotJson);
                        };
                        code = (code << 6) | (u32::from(x) & 0x3f);
                        self.i += 1;
                    }
                    char::from_u32(code).ok_or(Bad::NotJson)?
                }
            };
            sink.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::CAP;

    fn p(line: &str) -> Result<Flat, Bad> {
        parse(line.as_bytes())
    }

    /// The line parses; its fields as Debug shows them, in their order.
    fn reads(line: &str, fields: &str) {
        let shown = format!("{:?}", p(line));
        assert_eq!(
            shown,
            format!("Ok(Flat {{ fields: [{fields}] }})"),
            "{line:?}"
        );
    }

    fn not_json(lines: &[&str]) {
        for line in lines {
            assert_eq!(p(line).unwrap_err(), Bad::NotJson, "{line:?}");
        }
    }

    fn bad_field(cases: &[(&str, &'static str)]) {
        for &(line, key) in cases {
            assert_eq!(p(line).unwrap_err(), Bad::Field(key), "{line:?}");
        }
    }

    /// What `{"secret":"CONTENT"}` keeps, or None if it is `Over`.
    fn secret(content: &str) -> Option<Vec<u8>> {
        match p(&format!(r#"{{"secret":"{content}"}}"#))
            .unwrap()
            .take("secret")
        {
            Some(Val::Secret(s)) => Some(s.expose().to_vec()),
            Some(Val::Over) => None,
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn a_flat_answer_reads() {
        // autorewritten
        let f = p(r#" {"id":3, "answer":"ok", "pick":null, "yes":true, "typed":["a","b\n"], "choices":[0,2,-1]} "#).unwrap();
        assert_eq!(f.int("id"), Some(3));
        assert_eq!(f.str("answer"), Some("ok"));
        assert!(matches!(f.get("pick"), Some(Val::Null)));
        assert_eq!(f.bool("yes"), Some(true));
        let strings = [Item::Str("a".into()), Item::Str("b\n".into())];
        assert!(matches!(f.get("typed"), Some(Val::Arr(v)) if *v == strings));
        let integers = [Item::Int(0), Item::Int(2), Item::Int(-1)];
        assert!(matches!(f.get("choices"), Some(Val::Arr(v)) if *v == integers));

        reads("{}", "");
        reads(r#"{"typed":[]}"#, r#"("typed", Arr([]))"#);
        reads(r#"{"secrets":[]}"#, r#"("secrets", Secrets([]))"#);
        // Only the two secret keys ask for a kind.
        reads(
            r#"{"id":"x","typed":null,"yes":[1]}"#,
            r#"("id", Str("x")), ("typed", Null), ("yes", Arr([Int(1)]))"#,
        );
    }

    #[test]
    fn every_known_key_is_kept() {
        // autorewritten
        assert_eq!(
            KEYS.join(" "),
            "bko_rescue_ui type program version id answer n pick typed text secret secrets yes choices moved"
        );
        for &key in KEYS {
            let value = match key {
                "secret" => r#""""#,
                "secrets" => "[]",
                _ => "false",
            };
            assert!(
                p(&format!(r#"{{"{key}":{value}}}"#)).unwrap().has(key),
                "{key}"
            );
        }
    }

    #[test]
    fn a_field_is_got_by_its_kind_and_taken_once() {
        // autorewritten
        let mut f = p(r#"{"n":1,"text":"t","yes":false,"id":4}"#).unwrap();
        assert!(f.has("text") && !f.has("pick") && !f.has("nosuch"));
        assert_eq!((f.str("n"), f.int("text"), f.bool("n")), (None, None, None));
        assert_eq!(
            (f.str("pick"), f.int("pick"), f.bool("pick")),
            (None, None, None)
        );
        assert_eq!(f.bool("yes"), Some(false));

        assert!(matches!(f.take("n"), Some(Val::Int(1))));
        assert!(f.take("n").is_none() && f.get("n").is_none() && !f.has("n"));
        // The others keep their order.
        assert_eq!(
            format!("{f:?}"),
            r#"Flat { fields: [("text", Str("t")), ("yes", Bool(false)), ("id", Int(4))] }"#
        );
    }

    #[test]
    fn unknown_fields_are_read_and_dropped() {
        // autorewritten
        reads(
            r#"{"later":[1.5e3,"x",true,null],"id":1,"also":-0.25,"x\u0041":"\ud83d\ude00"}"#,
            r#"("id", Int(1))"#,
        );
        // Unlike a known key, one may come twice.
        reads(r#"{"x":1,"x":[],"x":[ false , 1 ]}"#, "");
        for number in [
            "0",
            "-0.0",
            "1e+5",
            "1E-5",
            "1e5",
            "10.01E09",
            "99999999999999999999",
        ] {
            reads(&format!(r#"{{"x":{number}}}"#), "");
            reads(&format!(r#"{{"x":[{number}]}}"#), "");
        }
        for number in [
            "-", "01", "-01", "00.5", "1.", "1.e5", ".5", "-.5", "+1", "1e", "1e+", "1e+-5", "1eE5",
        ] {
            not_json(&[
                &format!(r#"{{"x":{number}}}"#),
                &format!(r#"{{"x":{number}"#),
            ]);
        }
        not_json(&[
            r#"{"x":{}}"#,
            r#"{"x":[[1]]}"#,
            r#"{"x":[{}]}"#,
            r#"{"x":tru}"#,
            r#"{"x":}"#,
            r#"{"x":[1,]}"#,
            r#"{"x":[,1]}"#,
            r#"{"x":[1 2]}"#,
            r#"{"x":[1"#,
            r#"{"x":["#,
            r#"{"x":"\x"}"#,
            "{\"x\":\"\u{1}\"}",
            r#"{"x":"\ud800"}"#,
        ]);
    }

    #[test]
    fn a_key_is_compared_whole_and_unescaped() {
        // autorewritten
        reads(r#"{"\u0069d":1}"#, r#"("id", Int(1))"#);
        bad_field(&[(r#"{"id":1,"\u0069\u0064":2}"#, "id")]);
        // Another case, padding, or a known key cut short or run on.
        for key in [
            "",
            "ID",
            "i",
            "idd",
            r"id\u0000",
            " id",
            "sixteen_bytes_xx",
            "seventeen_bytes_x",
        ] {
            reads(&format!(r#"{{"{key}":1}}"#), "");
        }
        // One longer than any known key is unknown, not cut to one.
        reads(r#"{"answerxxxxxxxxxxxxxxxxxxx":"ok"}"#, "");
        // Here all that fits is a known key: the last character is too much.
        reads(r#"{"bko_rescue_ui😀":1}"#, "");
        not_json(&["{\"id\u{1}\":1}", r#"{"i\d":1}"#]);
    }

    #[test]
    fn escapes_and_utf8_are_undone() {
        // autorewritten
        let text = |json: &str| {
            p(&format!(r#"{{"text":"{json}"}}"#)).map(|f| f.str("text").unwrap().to_string())
        };
        for (json, plain) in [
            (
                r#"a\"b\\c\/\t\u00e9\ud83d\ude00é"#,
                "a\"b\\c/\t\u{e9}\u{1f600}\u{e9}",
            ),
            (r"\b\f\n\r\t", "\u{8}\u{c}\n\r\t"),
            (r"\u00Ab\uABcd", "\u{ab}\u{abcd}"),
            (r"\ud800\udc00\udbff\udfff", "\u{10000}\u{10ffff}"),
            (r"\ud7ff\ue000\uffff", "\u{d7ff}\u{e000}\u{ffff}"),
            // The first and last character of each length.
            (
                "\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
                "\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
            ),
            // Controls stay in what is no secret.
            ("\u{7f}\u{85}\\u0000\\u0007", "\u{7f}\u{85}\0\u{7}"),
        ] {
            assert_eq!(text(json).as_deref(), Ok(plain), "{json:?}");
        }
        for json in [
            r"\x",
            r"\U0041",
            r"\u12",
            r"\u+123",
            r"\u12g4",
            r"\udc00",
            r"\udfff",
            r"\ud800",
            r"\ud800x",
            r"\ud800\n",
            r"\ud800\u0041",
            r"\ud800\ud800",
            r"\ud800\ue000",
            r"\ud800\udbff",
            "\u{1}",
            "\u{1f}",
            "\n",
        ] {
            assert_eq!(text(json), Err(Bad::NotJson), "{json:?}");
        }
    }

    #[test]
    fn secrets_go_into_secret_controls_dropped() {
        // autorewritten
        assert_eq!(
            secret(r#"hun\u0007ter\"2é"#).unwrap(),
            "hunter\"2é".as_bytes()
        );
        assert_eq!(
            secret("a\u{7f}b\u{85}c\\u009f\\n\\u0000d\u{a0}").unwrap(),
            "abcd\u{a0}".as_bytes()
        );
        assert_eq!(secret(r"\ud83d\ude00€").unwrap(), "\u{1f600}€".as_bytes());

        let mut f = p(r#"{"secrets":["a","",  "b\t c"]}"#).unwrap();
        match f.take("secrets") {
            Some(Val::Secrets(v)) => {
                let all: Vec<&[u8]> = v.iter().map(Secret::expose).collect();
                assert_eq!(all, [&b"a"[..], b"", b"b c"]);
            }
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn a_secret_past_the_cap_is_over() {
        // autorewritten
        let full = "x".repeat(CAP);
        let but_one = "x".repeat(CAP - 1);
        assert_eq!(secret(&full).unwrap(), full.as_bytes());
        assert_eq!(secret(&format!("{full}x")), None);
        // Bytes count, not characters, and only of what is kept.
        assert_eq!(secret(&"é".repeat(CAP / 2)).unwrap().len(), CAP);
        assert_eq!(
            secret(&format!("{full}\\n\u{7f}\u{85}")).unwrap(),
            full.as_bytes()
        );
        // A character that doesn't fit whole ends it, though a later one would.
        assert_eq!(secret(&format!("{but_one}é")), None);
        assert_eq!(secret(&format!("{but_one}éx")), None);
        assert_eq!(secret(&format!("{but_one}é\\n")), None);

        // The rest of the line is still read.
        reads(
            &format!(r#"{{"secret":"{full}x","id":4}}"#),
            r#"("secret", Over), ("id", Int(4))"#,
        );
        for secrets in [
            format!(r#""a","{full}x","b""#),
            format!(r#""{full}x""#),
            format!(r#""{full}x","{full}x""#),
        ] {
            reads(
                &format!(r#"{{"secrets":[{secrets}],"id":4}}"#),
                r#"("secrets", Over), ("id", Int(4))"#,
            );
        }
        reads(
            &format!(r#"{{"secrets":["{full}","{full}"]}}"#),
            r#"("secrets", Secrets(["<1024 bytes>", "<1024 bytes>"]))"#,
        );
        // And its faults win.
        bad_field(&[
            (&format!(r#"{{"secrets":["{full}x",1]}}"#), "secrets"),
            (&format!(r#"{{"secret":"{full}x","secret":""}}"#), "secret"),
        ]);
        not_json(&[
            &format!(r#"{{"secret":"{full}x"#),
            &format!(r#"{{"secret":"{full}x\x"}}"#),
            &format!(r#"{{"secret":"{full}x"}}x"#),
            &format!(r#"{{"secrets":["{full}x",]}}"#),
            &format!(r#"{{"secrets":["{full}x""#),
        ]);
    }

    #[test]
    fn debug_shows_a_secrets_length_only() {
        // autorewritten
        reads(
            r#"{"id":3,"pick":null,"yes":true,"text":"a\"b","typed":["a"],"choices":[1,2],"secret":"hunter2","secrets":["hunter2","é"]}"#,
            r#"("id", Int(3)), ("pick", Null), ("yes", Bool(true)), ("text", Str("a\"b")), ("typed", Arr([Str("a")])), ("choices", Arr([Int(1), Int(2)])), ("secret", Secret(<7 bytes>)), ("secrets", Secrets(["<7 bytes>", "<2 bytes>"]))"#,
        );
        // A value stays on its line in the long form too.
        let f = p(r#"{"choices":[1,2],"secrets":["a"]}"#).unwrap();
        let long = format!("{f:#?}");
        assert!(long.contains(" Arr([Int(1), Int(2)]),\n"), "{long}");
        assert!(long.contains(" Secrets([\"<1 bytes>\"]),\n"), "{long}");
    }

    #[test]
    fn integers_are_i64s() {
        // autorewritten
        for n in [
            "0",
            "7",
            "10",
            "9223372036854775807",
            "-9223372036854775808",
        ] {
            assert_eq!(
                p(&format!(r#"{{"id":{n}}}"#)).unwrap().int("id"),
                n.parse().ok(),
                "{n}"
            );
        }
        assert_eq!(p(r#"{"id":-0}"#).unwrap().int("id"), Some(0));
        // Told without looking further, so a cut line says the same.
        for n in [
            "9223372036854775808",
            "-9223372036854775809",
            "99999999999999999999",
            "92233720368547758080",
            "1.5",
            "1e3",
            "1E3",
            "1.",
            "1e",
            "-0.0",
            "99999999999999999999.5",
        ] {
            bad_field(&[
                (&format!(r#"{{"id":{n}}}"#), "id"),
                (&format!(r#"{{"id":{n}"#), "id"),
                (&format!(r#"{{"id":[{n}]}}"#), "id"),
            ]);
        }
        // Bad digits beat the fraction and the size.
        for n in [
            "-",
            "- 1",
            "+1",
            "01",
            "00",
            "-01",
            "01.5",
            "-.5",
            "0999999999999999999999",
            "12x",
        ] {
            not_json(&[
                &format!(r#"{{"id":{n}}}"#),
                &format!(r#"{{"id":{n}"#),
                &format!(r#"{{"id":[{n}]}}"#),
            ]);
        }
    }

    #[test]
    fn wrong_kinds_name_the_field() {
        // autorewritten
        bad_field(&[
            (r#"{"pick":[[1]]}"#, "pick"),
            (r#"{"pick":{}}"#, "pick"),
            (r#"{"choices":[1,"a"]}"#, "choices"),
            (r#"{"typed":["a",1]}"#, "typed"),
            (r#"{"typed":[true]}"#, "typed"),
            (r#"{"typed":["a",null]}"#, "typed"),
            (r#"{"secret":1}"#, "secret"),
            (r#"{"secret":["a"]}"#, "secret"),
            (r#"{"secret":null}"#, "secret"),
            (r#"{"secrets":"a"}"#, "secrets"),
            (r#"{"secrets":1}"#, "secrets"),
            (r#"{"secrets":[1]}"#, "secrets"),
            (r#"{"secrets":["a",["b"]]}"#, "secrets"),
        ]);
        // The first byte tells; what follows isn't read.
        let cases: [(&str, &str, &[&str]); 5] = [
            ("pick", "", &["{"]),
            ("typed", "[", &["{", "[", "tr", "f", "n"]),
            ("secret", "", &["{", "[", "tru", "f", "n", "-", "01"]),
            ("secrets", "", &["{", "\"", "tru", "f", "n", "-", "01"]),
            ("secrets", "[", &["{", "[", "tru", "f", "n", "-", "01"]),
        ];
        for (key, open, wrong) in cases {
            let start = format!(r#"{{"{key}":{open}"#);
            for value in wrong {
                bad_field(&[(&format!("{start}{value}"), key)]);
            }
            for value in ["", "+1", "True", "x", "}", ",", ":", "'"] {
                not_json(&[&format!("{start}{value}")]);
            }
        }
        // The first item decides an array's kind.
        bad_field(&[
            (r#"{"choices":[1,"a"#, "choices"),
            (r#"{"typed":["a",01"#, "typed"),
            (r#"{"typed":["a",-"#, "typed"),
        ]);
    }

    #[test]
    fn a_known_key_comes_once() {
        // autorewritten
        bad_field(&[
            (r#"{"id":1,"id":2}"#, "id"),
            (r#"{"id":1,"n":2,"id":1}"#, "id"),
            // Told before its value is looked at.
            (r#"{"id":1,"id":"#, "id"),
            (r#"{"id":1,"id" : }"#, "id"),
            (r#"{"secret":"a","secret":1"#, "secret"),
        ]);
        not_json(&[r#"{"id":1,"id"}"#, r#"{"id":1,"id""#, r#"{"id":1,"id"#]);
    }

    #[test]
    fn the_first_fault_wins() {
        bad_field(&[
            (r#"{"pick":{},"id":01}"#, "pick"),
            (r#"{"n":1.5,"pick":{}"#, "n"),
        ]);
        not_json(&[r#"{"id":01,"pick":{}}"#, r#"{"x":{},"pick":{}}"#]);
        // But the whole line's UTF-8 comes before all.
        assert_eq!(parse(b"{\"id\":1.5}\xff").unwrap_err(), Bad::NotUtf8);
        assert_eq!(parse(b"nonsense\xc3").unwrap_err(), Bad::NotUtf8);
    }

    #[test]
    fn what_isnt_this_json() {
        // autorewritten
        not_json(&[
            "",
            " ",
            "[]",
            "null",
            "\"id\"",
            "{",
            "{ ",
            "}",
            "{,}",
            "{,\"id\":1}",
            "{'id':1}",
            "{id:1}",
            "{1:1}",
            "{}{}",
            "{},",
            "{\"id\":1}x",
            "{\"id\"}",
            "{\"id\" 1}",
            "{\"id\":}",
            "{\"id\":",
            "{\"id\":1",
            "{\"id\":1,",
            "{\"id\":1,}",
            "{\"id\":1,,\"n\":2}",
            "{\"id\":1 \"n\":2}",
            "{\"id\":1]",
            "{\"id\":tru}",
            "{\"id\":nul",
            "{\"id\":nullx}",
            "{\"id\":truefalse}",
            "{\"id\":True}",
            "{\"text\":\"a}",
            "{\"text\":\"",
            "{\"text\":\"\\",
            "{\"text\":\"\\u",
            "{\"text\":\"\\u004",
            "{\"text\":\"\\ud800",
            "{\"text\":\"\\ud800\\",
            "{\"text\":\"\\ud800\\udc0",
            "{\"typed\":[",
            "{\"typed\":[}",
            "{\"typed\":[,1]}",
            "{\"typed\":[1,]}",
            "{\"typed\":[1,",
            "{\"typed\":[1 2]}",
            "{\"typed\":[1}",
            "{\"typed\":[\"a\"",
            "{\"secrets\":[\"a\",]}",
            "{\"secrets\":[\"a\" \"b\"]}",
            "{\"secrets\":[\"a\"",
        ]);
        assert_eq!(parse(b"{\"text\":\"\xff\"}").unwrap_err(), Bad::NotUtf8);
        assert_eq!(parse(b"{\"text\":\"\xc3\"}").unwrap_err(), Bad::NotUtf8);
    }

    #[test]
    fn jsons_four_spaces_go_between_any_two_tokens() {
        // autorewritten
        let line = r#" { "id" : 1 , "typed" : [ "a" , "b" ] , "x" : [ 1 , 2 ] } "#;
        for s in ["", " ", "\t", "\r", "\n", " \t\r\n "] {
            reads(
                &line.replace(' ', s),
                r#"("id", Int(1)), ("typed", Arr([Str("a"), Str("b")]))"#,
            );
            reads(&format!("{s}{{{s}}}{s}"), "");
            reads(
                &format!(r#"{{"typed":[{s}],"x":[{s}]}}"#),
                r#"("typed", Arr([]))"#,
            );
        }
        // Form feed, vertical tab, NUL, a no-break space, a byte order mark.
        for s in ["\u{c}", "\u{b}", "\0", "\u{a0}", "\u{feff}"] {
            not_json(&[
                &line.replace(' ', s),
                &format!("{s}{{}}"),
                &format!("{{{s}}}"),
                &format!("{{}}{s}"),
            ]);
        }
    }

    #[test]
    fn bad_says_why_without_content() {
        assert_eq!(Bad::Field("secret").why(), "bad field secret");
        assert_eq!(Bad::NotJson.why(), "not json");
        assert_eq!(Bad::NotUtf8.why(), "not utf-8");
    }
}
