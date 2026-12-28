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

    fn p(s: &str) -> Result<Flat, Bad> {
        parse(s.as_bytes())
    }

    #[test]
    fn a_flat_answer_reads() {
        let f = p(r#" {"id":3, "answer":"ok", "pick":null, "yes":true, "typed":["a","b\n"], "choices":[0,2,-1]} "#).unwrap();
        assert_eq!(f.int("id"), Some(3));
        assert_eq!(f.str("answer"), Some("ok"));
        assert!(matches!(f.get("pick"), Some(Val::Null)));
        assert_eq!(f.bool("yes"), Some(true));
        assert!(
            matches!(f.get("typed"), Some(Val::Arr(v)) if v == &[Item::Str("a".into()), Item::Str("b\n".into())])
        );
        assert!(
            matches!(f.get("choices"), Some(Val::Arr(v)) if v == &[Item::Int(0), Item::Int(2), Item::Int(-1)])
        );
        assert!(
            matches!(p(r#"{"typed":[]}"#).unwrap().get("typed"), Some(Val::Arr(v)) if v.is_empty())
        );
        assert!(p("{}").unwrap().get("id").is_none());
    }

    #[test]
    fn unknown_fields_are_read_and_dropped() {
        let f =
            p(r#"{"later":[1.5e3,"x",true,null],"id":1,"also":-0.25,"x\u0041":"\ud83d\ude00"}"#)
                .unwrap();
        assert_eq!(f.int("id"), Some(1));
        assert_eq!(f.fields.len(), 1);
        // A key longer than any known one is unknown, not cut to one.
        assert_eq!(
            p(r#"{"answerxxxxxxxxxxxxxxxxxxx":"ok"}"#)
                .unwrap()
                .fields
                .len(),
            0
        );
    }

    #[test]
    fn escapes_and_utf8_are_undone() {
        let f = p(r#"{"text":"a\"b\\c\/\t\u00e9\ud83d\ude00é"}"#).unwrap();
        assert_eq!(f.str("text"), Some("a\"b\\c/\t\u{e9}\u{1f600}\u{e9}"));
    }

    #[test]
    fn secrets_go_into_secret_controls_dropped() {
        let mut f = p(r#"{"secret":"hun\u0007ter\"2é","secrets":["a","",  "b c"]}"#).unwrap();
        match f.take("secret") {
            Some(Val::Secret(s)) => assert_eq!(s.expose(), "hunter\"2é".as_bytes()),
            v => panic!("{v:?}"),
        }
        match f.take("secrets") {
            Some(Val::Secrets(v)) => assert_eq!(
                v.iter().map(|s| s.expose().to_vec()).collect::<Vec<_>>(),
                [b"a".to_vec(), vec![], b"b c".to_vec()]
            ),
            v => panic!("{v:?}"),
        }
        let big = format!(r#"{{"secret":"{}"}}"#, "x".repeat(crate::secret::CAP + 1));
        assert!(matches!(p(&big).unwrap().take("secret"), Some(Val::Over)));
        let big = format!(
            r#"{{"secrets":["a","{}","b"],"id":4}}"#,
            "x".repeat(crate::secret::CAP + 1)
        );
        let mut f = p(&big).unwrap();
        assert!(matches!(f.take("secrets"), Some(Val::Over)));
        assert_eq!(f.int("id"), Some(4));
        let fits = format!(r#"{{"secret":"{}"}}"#, "x".repeat(crate::secret::CAP));
        assert!(p(&fits).is_ok());
    }

    #[test]
    fn a_secrets_debug_shows_its_length_only() {
        let f = p(r#"{"secret":"hunter2","secrets":["hunter2"]}"#).unwrap();
        let d = format!("{f:?}");
        assert!(!d.contains("hunter2") && d.contains("<7 bytes>"), "{d}");
    }

    #[test]
    fn wrong_kinds_name_the_field() {
        for (line, k) in [
            (r#"{"id":1,"id":2}"#, "id"),
            (r#"{"pick":[[1]]}"#, "pick"),
            (r#"{"pick":{}}"#, "pick"),
            (r#"{"pick":1.5}"#, "pick"),
            (r#"{"pick":1e3}"#, "pick"),
            (r#"{"pick":99999999999999999999}"#, "pick"),
            (r#"{"choices":[1,"a"]}"#, "choices"),
            (r#"{"typed":["a",1]}"#, "typed"),
            (r#"{"typed":[true]}"#, "typed"),
            (r#"{"secret":1}"#, "secret"),
            (r#"{"secret":["a"]}"#, "secret"),
            (r#"{"secret":null}"#, "secret"),
            (r#"{"secrets":"a"}"#, "secrets"),
            (r#"{"secrets":[1]}"#, "secrets"),
        ] {
            assert_eq!(p(line).unwrap_err(), Bad::Field(k), "{line}");
        }
        assert_eq!(
            p("{\"id\":-9223372036854775808}").unwrap().int("id"),
            Some(i64::MIN)
        );
    }

    #[test]
    fn what_isnt_this_json() {
        for line in [
            "",
            " ",
            "[]",
            "null",
            "{",
            "}",
            "{\"id\"}",
            "{\"id\":}",
            "{\"id\":1,}",
            "{,}",
            "{\"id\":1}x",
            "{\"id\":01}",
            "{\"id\":-}",
            "{\"text\":\"a}",
            "{\"text\":\"\\x\"}",
            "{\"text\":\"\\u12\"}",
            "{\"text\":\"\\udc00\"}",
            "{\"text\":\"\\ud800x\"}",
            "{\"text\":\"\u{1}\"}",
            "{\"x\":{}}",
            "{\"x\":[[1]]}",
            "{\"x\":1.}",
            "{\"x\":tru}",
            "{'id':1}",
            "{\"id\":1 \"n\":2}",
        ] {
            assert_eq!(p(line).unwrap_err(), Bad::NotJson, "{line:?}");
        }
        assert_eq!(parse(b"{\"text\":\"\xff\"}").unwrap_err(), Bad::NotUtf8);
        assert_eq!(parse(b"{\"text\":\"\xc3\"}").unwrap_err(), Bad::NotUtf8);
    }

    #[test]
    fn bad_says_why_without_content() {
        assert_eq!(Bad::Field("secret").why(), "bad field secret");
        assert_eq!(Bad::NotJson.why(), "not json");
        assert_eq!(Bad::NotUtf8.why(), "not utf-8");
    }
}
