//! A small JSON value: built by the probes, printed as the report, and parsed
//! back where the input is itself JSON (a LUKS2 header's JSON area, and the
//! tests reading the report).  Objects keep their keys in insertion order so
//! the report reads the same way every run.

use std::fmt::Write as _;

/// Equality is by value: `Int(n)` and `UInt(n)` are the same number for any
/// `n >= 0` (the reader makes `UInt` of every non-negative integer, the probes
/// often build `Int`), so a field read back from a dump compares equal to the
/// same field probed again.  `Float` equals only `Float`.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Str(String),
    Arr(Vec<Self>),
    Obj(Vec<(String, Self)>),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        // autorewritten
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::UInt(a), Self::UInt(b)) => a == b,
            (Self::Int(a), Self::UInt(b)) | (Self::UInt(b), Self::Int(a)) => {
                u64::try_from(*a) == Ok(*b)
            }
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Arr(a), Self::Arr(b)) => a == b,
            (Self::Obj(a), Self::Obj(b)) => a == b,
            _ => false,
        }
    }
}

impl Value {
    /// The value of KEY (the first, if it is there twice) when this is an
    /// object that has it.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `get` along a path of keys and array indexes ("partitions", "0", "uuid").
    pub fn at(&self, path: &[&str]) -> Option<&Self> {
        path.iter().try_fold(self, |v, step| match v {
            Self::Arr(a) => a.get(step.parse::<usize>().ok()?),
            _ => v.get(step),
        })
    }

    /// `get`, for writing.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Self> {
        match self {
            Self::Obj(kv) => kv.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `at`, for writing.
    pub fn at_mut(&mut self, path: &[&str]) -> Option<&mut Self> {
        path.iter().try_fold(self, |v, step| match v {
            Self::Arr(a) => a.get_mut(step.parse::<usize>().ok()?),
            _ => v.get_mut(step),
        })
    }

    /// Sets KEY of an object as `Obj::put` does: an earlier value of KEY is
    /// replaced in place, else KEY is added at the end.  Nothing happens
    /// to a value that isn't an object.
    pub fn put(&mut self, key: &str, v: impl Into<Self>) {
        if let Some(old) = self.get_mut(key) {
            *old = v.into();
        } else if let Self::Obj(kv) = self {
            kv.push((key.to_string(), v.into()));
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::UInt(n) => Some(n),
            Self::Int(n) => u64::try_from(n).ok(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Int(n) => Some(n),
            Self::UInt(n) => i64::try_from(n).ok(),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Self>> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Vec<(String, Self)>> {
        match self {
            Self::Obj(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Self>> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Self::as_str)
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(Self::as_u64)
    }

    /// KEY's number as load reads a dump's numbers (layout, fit, sizes,
    /// write-table: `RustAudit1` H7-09), in every spelling dump writes one:
    /// a JSON number (not negative, not a fraction), decimal text as u64's
    /// `FromStr` reads it (an optional '+'; LUKS2's JSON keeps its offsets
    /// and sizes as strings), or "0x" and hex digits only.  Nothing else
    /// (no "0X", no sign after "0x", no spaces).  `get_u64` is the strict
    /// one: numbers only.
    pub fn get_u64_lenient(&self, key: &str) -> Option<u64> {
        match self.get(key)? {
            Self::Str(text) => match text.strip_prefix("0x") {
                // from_str_radix takes a '+' too: "0x+1f" isn't a spelling.
                Some(hex) if hex.starts_with('+') => None,
                Some(hex) => u64::from_str_radix(hex, 16).ok(),
                None => text.parse().ok(),
            },
            other => other.as_u64(),
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Self::as_bool)
    }

    pub fn get_arr(&self, key: &str) -> Option<&Vec<Self>> {
        self.get(key).and_then(Self::as_array)
    }

    pub fn str_at(&self, path: &[&str]) -> Option<&str> {
        self.at(path).and_then(Self::as_str)
    }

    pub fn u64_at(&self, path: &[&str]) -> Option<u64> {
        self.at(path).and_then(Self::as_u64)
    }

    pub fn bool_at(&self, path: &[&str]) -> Option<bool> {
        self.at(path).and_then(Self::as_bool)
    }

    pub fn arr_at(&self, path: &[&str]) -> &[Self] {
        self.at(path)
            .and_then(Self::as_array)
            .map_or(&[], Vec::as_slice)
    }
}

macro_rules! from_integers {
    ($variant:ident($wide:ty): $($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Self { Self::$variant(n as $wide) }
        }
    )*};
}
from_integers!(UInt(u64): u8, u16, u32, u64, usize);
from_integers!(Int(i64): i8, i16, i32, i64);

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}
impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Self::Float(f)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::Str(s.to_string())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}
impl From<&String> for Value {
    fn from(s: &String) -> Self {
        Self::Str(s.clone())
    }
}
impl<T: Into<Self>> From<Option<T>> for Value {
    fn from(o: Option<T>) -> Self {
        o.map_or(Self::Null, Into::into)
    }
}
impl<T: Into<Self>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self {
        Self::Arr(v.into_iter().map(Into::into).collect())
    }
}
impl From<Obj> for Value {
    fn from(o: Obj) -> Self {
        Self::Obj(o.0)
    }
}

/// Builds a JSON object, its keys in the order they were first set.
/// `set` and `set_some` chain; `put` and `put_some` change it in place.
#[derive(Default, Debug, Clone)]
pub struct Obj(pub Vec<(String, Value)>);

impl Obj {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds KEY at the end, or replaces its earlier value in place.
    pub fn put(&mut self, key: &str, v: impl Into<Value>) {
        let v = v.into();
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = v,
            None => self.0.push((key.to_string(), v)),
        }
    }

    /// `put`, only when V is `Some`.
    pub fn put_some<T: Into<Value>>(&mut self, key: &str, v: Option<T>) {
        if let Some(v) = v {
            self.put(key, v);
        }
    }

    pub fn set(mut self, key: &str, v: impl Into<Value>) -> Self {
        self.put(key, v);
        self
    }

    pub fn set_some<T: Into<Value>>(mut self, key: &str, v: Option<T>) -> Self {
        self.put_some(key, v);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn build(self) -> Value {
        Value::Obj(self.0)
    }
}

// --- Printing -----------------------------------------------------------------

impl Value {
    /// The report's layout: two-space indents, and arrays of scalars that fit
    /// on one line kept on one line.
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        write_pretty(self, 0, &mut out);
        out.push('\n');
        out
    }

    /// All on one line, without spaces.
    pub fn compact(&self) -> String {
        let mut out = String::new();
        write_compact(self, &mut out);
        out
    }
}

/// Appends S to OUT as a JSON string, quotes included.
pub fn escape(s: &str, out: &mut String) {
    // autorewritten
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_compact(v: &Value, out: &mut String) {
    // autorewritten
    match v {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Value::UInt(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Float(f) if f.is_finite() => {
            let _ = write!(out, "{f}");
            // Rust prints 2.0 as "2", which would read back as an integer.
            if f.fract() == 0.0 {
                out.push_str(".0");
            }
        }
        // JSON has no infinity and no NaN.
        Value::Null | Value::Float(_) => out.push_str("null"),
        Value::Str(s) => escape(s, out),
        Value::Arr(a) => {
            out.push('[');
            write_separated(a, ",", out, write_compact);
            out.push(']');
        }
        Value::Obj(o) => {
            out.push('{');
            write_separated(o, ",", out, |(k, v), out| {
                escape(k, out);
                out.push(':');
                write_compact(v, out);
            });
            out.push('}');
        }
    }
}

/// The widest an array may be to stay on one line: its indent and its
/// `compact` text, so the key before it and the spaces after its commas
/// aren't counted.
const INLINE_WIDTH: usize = 100;

/// Writes V, whose first line is already indented by INDENT spaces.
fn write_pretty(v: &Value, indent: usize, out: &mut String) {
    // autorewritten
    let inner = indent + 2;
    match v {
        Value::Arr(a) if a.iter().all(is_scalar) && indent + v.compact().len() <= INLINE_WIDTH => {
            out.push('[');
            write_separated(a, ", ", out, write_compact);
            out.push(']');
        }
        Value::Arr(a) if !a.is_empty() => {
            out.push('[');
            write_separated(a, ",", out, |item, out| {
                new_line(inner, out);
                write_pretty(item, inner, out);
            });
            new_line(indent, out);
            out.push(']');
        }
        Value::Obj(o) if !o.is_empty() => {
            out.push('{');
            write_separated(o, ",", out, |(k, v), out| {
                new_line(inner, out);
                escape(k, out);
                out.push_str(": ");
                write_pretty(v, inner, out);
            });
            new_line(indent, out);
            out.push('}');
        }
        // A scalar, "[]" or "{}".
        _ => write_compact(v, out),
    }
}

fn is_scalar(v: &Value) -> bool {
    !matches!(v, Value::Arr(_) | Value::Obj(_))
}

fn write_separated<T>(
    items: &[T],
    separator: &str,
    out: &mut String,
    write_item: impl Fn(&T, &mut String),
) {
    // autorewritten
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(separator);
        }
        write_item(item, out);
    }
}

fn new_line(indent: usize, out: &mut String) {
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', indent));
}

// --- Parsing ------------------------------------------------------------------

/// Why TEXT isn't JSON, and where.  Its Display is "MESSAGE at byte OFFSET".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError {
    pub offset: usize,
    pub message: &'static str,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

/// How many arrays and objects may be open at once: the parser recurses, and
/// a hostile text must not run it out of stack.
const MAX_DEPTH: usize = 256;

pub fn parse(text: &str) -> Result<Value, ParseError> {
    // autorewritten
    let mut p = Parser {
        text,
        pos: 0,
        depth: 0,
    };
    p.skip_space();
    let v = p.value()?;
    p.skip_space();
    if p.pos != text.len() {
        return Err(p.err("trailing characters"));
    }
    Ok(v)
}

/// Each method that reads something starts at its first byte and leaves `pos`
/// just after it.
struct Parser<'a> {
    text: &'a str,
    /// In bytes, as `ParseError::offset`.
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn err(&self, message: &'static str) -> ParseError {
        ParseError {
            offset: self.pos,
            message,
        }
    }

    /// What is still to be read.  Bytes, as `string` steps through a
    /// character byte by byte, and a `str` can't be cut inside one.
    fn rest(&self) -> &[u8] {
        &self.text.as_bytes()[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.rest().first().copied()
    }

    /// Takes one byte.  `at_end` is the error when there is none.
    fn next(&mut self, at_end: &'static str) -> Result<u8, ParseError> {
        let c = self.peek().ok_or_else(|| self.err(at_end))?;
        self.pos += 1;
        Ok(c)
    }

    /// Takes TOKEN if it comes next, and says whether it did.
    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token.as_bytes());
        if found {
            self.pos += token.len();
        }
        found
    }

    fn skip_space(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Value, ParseError> {
        // autorewritten
        match self.peek() {
            None => Err(self.err("unexpected end")),
            Some(b'{') => self
                .list("}", "expected ',' or '}'", Self::member)
                .map(Value::Obj),
            Some(b'[') => self
                .list("]", "expected ',' or ']'", Self::value)
                .map(Value::Arr),
            Some(b'"') => self.string().map(Value::Str),
            Some(b't') if self.eat("true") => Ok(Value::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Value::Bool(false)),
            Some(b'n') if self.eat("null") => Ok(Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.err("unexpected character")),
        }
    }

    /// An array or object, from its opening bracket to CLOSE.  ITEM reads one
    /// element; UNCLOSED is the error when neither a comma nor CLOSE follows it.
    fn list<T>(
        &mut self,
        close: &str,
        unclosed: &'static str,
        item: impl Fn(&mut Self) -> Result<T, ParseError>,
    ) -> Result<Vec<T>, ParseError> {
        // autorewritten
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err("nested too deeply"));
        }
        self.pos += 1; // the opening bracket
        let mut items = Vec::new();
        self.skip_space();
        if !self.eat(close) {
            loop {
                self.skip_space();
                items.push(item(self)?);
                self.skip_space();
                if self.eat(close) {
                    break;
                }
                if !self.eat(",") {
                    return Err(self.err(unclosed));
                }
            }
        }
        self.depth -= 1;
        Ok(items)
    }

    /// One `"key": value` of an object.
    fn member(&mut self) -> Result<(String, Value), ParseError> {
        // autorewritten
        if self.peek() != Some(b'"') {
            return Err(self.err("expected a key"));
        }
        let key = self.string()?;
        self.skip_space();
        if !self.eat(":") {
            return Err(self.err("expected ':'"));
        }
        self.skip_space();
        Ok((key, self.value()?))
    }

    fn string(&mut self) -> Result<String, ParseError> {
        // autorewritten
        self.pos += 1; // the opening quote
        let mut out = String::new();
        loop {
            let start = self.pos;
            while !matches!(self.peek(), None | Some(b'"' | b'\\' | 0..0x20)) {
                self.pos += 1;
            }
            out.push_str(&self.text[start..self.pos]);
            match self.next("unterminated string")? {
                b'"' => return Ok(out),
                b'\\' => out.push(self.escaped_char()?),
                _ => return Err(self.err("control character in string")),
            }
        }
    }

    /// The character that an escape stands for, from just after its backslash.
    fn escaped_char(&mut self) -> Result<char, ParseError> {
        // autorewritten
        match self.next("unterminated escape")? {
            c @ (b'"' | b'\\' | b'/') => Ok(char::from(c)),
            b'b' => Ok('\u{8}'),
            b'f' => Ok('\u{c}'),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b't' => Ok('\t'),
            b'u' => self.unicode_escape(),
            _ => Err(self.err("bad escape")),
        }
    }

    /// The rest of a `\u` escape, from its digits.  They are one UTF-16 unit:
    /// a character past U+FFFF is two escapes, a high surrogate and a low one.
    fn unicode_escape(&mut self) -> Result<char, ParseError> {
        // autorewritten
        let unit = self.hex4()?;
        let code_point = if (0xd800..0xdc00).contains(&unit) {
            if !self.eat("\\u") {
                return Err(self.err("lone surrogate"));
            }
            let low = self.hex4()?;
            if !(0xdc00..0xe000).contains(&low) {
                return Err(self.err("bad surrogate pair"));
            }
            0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00)
        } else {
            unit
        };
        // All that isn't a character by now is a low surrogate that came first.
        char::from_u32(code_point).ok_or_else(|| self.err("lone surrogate"))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        // autorewritten
        let digits = self
            .rest()
            .get(..4)
            .ok_or_else(|| self.err("short \\u escape"))?;
        // Digit by digit: from_str_radix would take "+12f".
        let mut n = 0;
        for &c in digits {
            let digit = char::from(c).to_digit(16);
            n = n * 16 + digit.ok_or_else(|| self.err("bad \\u escape"))?;
        }
        self.pos += 4;
        Ok(n)
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        // autorewritten
        let start = self.pos;
        self.eat("-");
        let first_digit = self.peek();
        let whole_digits = self.digits("expected digits")?;
        if first_digit == Some(b'0') && whole_digits > 1 {
            return Err(self.err("leading zero"));
        }
        if self.eat(".") {
            self.digits("expected fraction digits")?;
        }
        if self.eat("e") || self.eat("E") {
            if !self.eat("+") {
                self.eat("-");
            }
            self.digits("expected exponent digits")?;
        }
        let text = &self.text[start..self.pos];
        if let Ok(n) = text.parse() {
            return Ok(Value::UInt(n));
        }
        if let Ok(n) = text.parse() {
            return Ok(Value::Int(n));
        }
        // It has a fraction or an exponent, or is an integer past 64 bits.
        match text.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Float(f)),
            // Past f64 `parse` gives an infinity, which no JSON text is.
            _ => Err(self.err("number out of range")),
        }
    }

    /// Skips a run of digits and gives its length.  MISSING is the error when
    /// there isn't even one.
    fn digits(&mut self, missing: &'static str) -> Result<usize, ParseError> {
        let start = self.pos;
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err(missing));
        }
        Ok(self.pos - start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TEXT's value; TEXT must parse.
    #[track_caller]
    fn read(text: &str) -> Value {
        match parse(text) {
            Ok(v) => v,
            Err(e) => panic!("refused {text:?}: {e}"),
        }
    }

    /// TEXT's error; TEXT must not parse.
    #[track_caller]
    fn refusal(text: &str) -> ParseError {
        match parse(text) {
            Ok(v) => panic!("accepted {text:?} as {v:?}"),
            Err(e) => e,
        }
    }

    // --- Values ---

    #[test]
    fn numbers_compare_by_value() {
        // autorewritten
        // RustAudit1 H1-03: the reader's UInt and a probe's Int are one number.
        assert_eq!(read("5"), Value::from(5i32));
        assert_eq!(Value::Int(0), Value::UInt(0));
        assert_eq!(Value::UInt(7), Value::Int(7));
        assert_eq!(
            read(r#"[1,{"a":2}]"#),
            Value::Arr(vec![
                Value::Int(1),
                Value::Obj(vec![("a".into(), Value::Int(2))])
            ])
        );
        assert_ne!(Value::Int(-1), Value::UInt(u64::MAX));
        assert_ne!(Value::Int(5), Value::UInt(6));
        assert_ne!(Value::Int(5), Value::UInt(4));
        assert_ne!(Value::Int(5), Value::Float(5.0));
        assert_ne!(Value::Int(0), Value::Null);
        assert_ne!(Value::Float(f64::NAN), Value::Float(f64::NAN));
    }

    #[test]
    fn conversions_into_a_value() {
        assert_eq!(Value::from("x"), Value::Str("x".into()));
        assert_eq!(Value::from(-3i32), Value::Int(-3));
        assert_eq!(Value::from(None::<u32>), Value::Null);
        assert_eq!(Value::from(Some(7u32)), Value::UInt(7));
        assert_eq!(
            Value::from(vec![1u8, 2]),
            Value::Arr(vec![Value::UInt(1), Value::UInt(2)])
        );
    }

    #[test]
    fn accessors_refuse_other_kinds() {
        // autorewritten
        assert_eq!(Value::Int(4).as_u64(), Some(4));
        assert_eq!(Value::Int(0).as_u64(), Some(0));
        assert_eq!(Value::Int(-4).as_u64(), None);
        assert_eq!(Value::UInt(4).as_i64(), Some(4));
        assert_eq!(Value::UInt(i64::MAX as u64).as_i64(), Some(i64::MAX));
        assert_eq!(Value::UInt(1 << 63).as_i64(), None);
        assert_eq!(Value::UInt(u64::MAX).as_i64(), None);
        assert_eq!(Value::Null.as_str(), None);
        assert_eq!(Value::Null.as_array(), None);
        assert_eq!(Value::Null.as_object(), None);
        assert_eq!(Value::Null.get("x"), None);
    }

    #[test]
    fn typed_getters() {
        // autorewritten
        let v = read(r#"{"s": "x", "n": 7, "b": true, "a": [null], "in": {"n": 8}, "n": 9}"#);
        assert_eq!(v.get_str("s"), Some("x"));
        assert_eq!(v.get_u64("n"), Some(7), "the first of two");
        assert_eq!(v.get_bool("b"), Some(true));
        assert_eq!(v.get_arr("a"), Some(&vec![Value::Null]));
        assert_eq!(v.str_at(&["s"]), Some("x"));
        assert_eq!(v.u64_at(&["in", "n"]), Some(8));
        assert_eq!(v.bool_at(&["b"]), Some(true));
        assert_eq!(v.arr_at(&["a"]), [Value::Null]);
        assert_eq!(v.arr_at(&["s"]), []);
    }

    #[test]
    fn get_u64_is_strict_and_get_u64_lenient_reads_text_too() {
        // autorewritten
        // (KEY's value, get_u64, get_u64_lenient)
        for (json, strict, lenient) in [
            ("7", Some(7), Some(7)),
            ("-1", None, None),
            ("1.5", None, None),
            ("true", None, None),
            (r#""2048""#, None, Some(2048)),
            (r#""+5""#, None, Some(5)),
            (r#""0x1f""#, None, Some(31)),
            (r#""0X1f""#, None, None),
            (r#""0x+1f""#, None, None),
            (r#""0x-1""#, None, None),
            (r#""0x""#, None, None),
            (r#""""#, None, None),
            (r#""-1""#, None, None),
            (r#"" 1""#, None, None),
            (r#""12a""#, None, None),
            (r#""12abc""#, None, None),
            (r#""18446744073709551616""#, None, None),
        ] {
            let v = read(&format!(r#"{{"key": {json}}}"#));
            assert_eq!(v.get_u64("key"), strict, "get_u64 of {json}");
            assert_eq!(v.get_u64_lenient("key"), lenient, "lenient of {json}");
            assert_eq!(v.get_u64("none"), None);
            assert_eq!(v.get_u64_lenient("none"), None);
        }
    }

    #[test]
    fn get_mut_and_at_mut_reach_inside() {
        // autorewritten
        let mut v = read(r#"{"a": {"b": [1, {"c": "x"}]}, "d": 2}"#);
        *v.at_mut(&["a", "b", "1", "c"]).unwrap() = Value::from("y");
        assert_eq!(v.str_at(&["a", "b", "1", "c"]), Some("y"));

        for missing in [&["a", "b", "2"][..], &["a", "b", "x"], &["d", "e"]] {
            assert_eq!(v.at_mut(missing), None, "{missing:?}");
        }
        let mut whole = v.clone();
        assert_eq!(v.at_mut(&[]), Some(&mut whole), "an empty path");

        v.get_mut("a")
            .and_then(|a| a.get_mut("b"))
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(Value::Null);
        assert_eq!(v.compact(), r#"{"a":{"b":[1,{"c":"y"},null]},"d":2}"#);
        assert_eq!(v.arr_at(&["a", "b"]).len(), 3);
    }

    #[test]
    fn put_replaces_in_place_or_adds_at_the_end() {
        let mut v = read(r#"{"a": {"b": []}, "d": 2}"#);
        v.put("a", 1u64);
        v.put("e", "z");
        assert_eq!(v.compact(), r#"{"a":1,"d":2,"e":"z"}"#);
    }

    #[test]
    fn a_number_has_nothing_to_change_inside() {
        let mut n = Value::from(3u64);
        n.put("a", 1u64);
        assert_eq!(n, Value::from(3u64));
        assert_eq!(n.get_mut("a"), None);
        assert_eq!(n.as_array_mut(), None);
    }

    // --- Obj ---

    #[test]
    fn obj_set_replaces_in_place() {
        let o = Obj::new().set("a", 1u8).set("b", 2u8).set("a", 3u8);
        assert_eq!(o.build().compact(), r#"{"a":3,"b":2}"#);
    }

    #[test]
    fn obj_leaves_out_none() {
        let mut o = Obj::new().set_some("x", None::<u8>);
        o.put_some("x", None::<u8>);
        assert!(o.is_empty());
        o = o.set_some("y", Some("z"));
        assert!(!o.is_empty());
        assert_eq!(o.clone().build().compact(), r#"{"y":"z"}"#);
        o.put_some("w", Some(1u8));
        assert_eq!(o.build().compact(), r#"{"y":"z","w":1}"#);
    }

    // --- Printing ---

    #[test]
    fn scalars_print() {
        // autorewritten
        for (v, text) in [
            (Value::Null, "null"),
            (Value::Bool(true), "true"),
            (Value::Bool(false), "false"),
            (Value::Int(-5), "-5"),
            (Value::UInt(u64::MAX), "18446744073709551615"),
            (Value::Float(1.5), "1.5"),
            (Value::Float(2.0), "2.0"),
            (Value::Float(-0.0), "-0.0"),
            (Value::Float(f64::NAN), "null"),
            (Value::Float(f64::INFINITY), "null"),
        ] {
            assert_eq!(v.compact(), text, "{v:?}");
        }
    }

    #[test]
    fn strings_escape() {
        let v = Value::from("a\"b\\c\nd\re\tf\u{8}\u{c}\u{1}\u{1f} \u{7f}é😀");
        assert_eq!(
            v.compact(),
            r#""a\"b\\c\nd\re\tf\b\f\u0001\u001f \u007fé😀""#
        );
        assert_eq!(read(&v.compact()), v);
    }

    #[test]
    fn pretty_layout() {
        // autorewritten
        let v = Obj::new()
            .set("a", 1u32)
            .set("list", vec!["x", "y"])
            .set("empty", Value::Arr(vec![]))
            .set("eo", Obj::new())
            .set("nested", Obj::new().set("k", Value::Null))
            .set("objs", vec![Obj::new().set("n", 1u8).build()])
            .build();
        let expected = r#"{
  "a": 1,
  "list": ["x", "y"],
  "empty": [],
  "eo": {},
  "nested": {
    "k": null
  },
  "objs": [
    {
      "n": 1
    }
  ]
}
"#;
        assert_eq!(v.pretty(), expected);
        assert_eq!(read(&v.pretty()), v);
    }

    #[test]
    fn long_scalar_arrays_break_lines() {
        let words: Vec<String> = (0..40).map(|i| format!("feature{i}")).collect();
        let v = Value::from(words);
        let p = v.pretty();
        assert!(p.starts_with("[\n  \"feature0\",\n"), "{p}");
        assert_eq!(read(&p), v);
    }

    #[test]
    fn a_line_holds_100_columns_without_the_spaces_after_commas() {
        // ["x...",1] is WIDTH columns wide when printed compact.
        let array =
            |width: usize| Value::from(vec![Value::from("x".repeat(width - 6)), 1u8.into()]);
        assert_eq!(array(100).compact().len(), 100);
        assert_eq!(array(100).pretty().lines().count(), 1);
        assert_eq!(array(101).pretty().lines().count(), 4);
        // Inside an array the indent of 2 counts.
        let nested = |width| Value::from(vec![array(width)]).pretty().lines().count();
        assert_eq!(nested(98), 3);
        assert_eq!(nested(99), 6);
    }

    // --- Parsing ---

    #[test]
    fn parse_basics() {
        // autorewritten
        let v = read(r#" { "a" : [1, -2, 3.5, 1e3, true, false, null, "s"], "b": {} } "#);
        for (index, expected) in [
            ("0", Some(Value::UInt(1))),
            ("1", Some(Value::Int(-2))),
            ("2", Some(Value::Float(3.5))),
            ("3", Some(Value::Float(1000.0))),
            ("4", Some(Value::Bool(true))),
            ("5", Some(Value::Bool(false))),
            ("6", Some(Value::Null)),
            ("7", Some(Value::from("s"))),
            ("99", None),
            ("x", None),
        ] {
            assert_eq!(v.at(&["a", index]), expected.as_ref(), "a[{index}]");
        }
        assert_eq!(v.at(&["a", "4"]).and_then(Value::as_bool), Some(true));
        assert!(v.at(&["a", "6"]).unwrap().is_null());
        assert_eq!(v.at(&["a", "7"]).and_then(Value::as_str), Some("s"));
        assert_eq!(v.get("b"), Some(&Value::Obj(vec![])));
        assert_eq!(read("\t[\r\n1 ,\t2\n]\r"), read("[1,2]"), "white space");
        assert_eq!(read("[1E+3,5e-1]"), read("[1000.0,0.5]"), "exponents");
    }

    #[test]
    fn parse_big_numbers() {
        // autorewritten
        for (text, expected) in [
            ("18446744073709551615", Value::UInt(u64::MAX)),
            ("-9223372036854775808", Value::Int(i64::MIN)),
            (
                "18446744073709551616",
                Value::Float(18_446_744_073_709_551_616.0),
            ),
        ] {
            assert_eq!(read(text), expected, "{text}");
        }
    }

    #[test]
    fn parse_refuses_a_number_past_f64() {
        // autorewritten
        // OtterGrind2 346ac003824e5f46: these were read as an infinity, which
        // prints as null.  An integer past u64 goes the same way.
        let long = "9".repeat(400);
        for bad in ["2E367", "-2E367", "1e309", "[1, 2e999]", &long] {
            assert_eq!(refusal(bad).message, "number out of range", "{bad}");
        }
        // The largest there are, and what rounds to zero, still read and
        // print back as they are.
        for ok in [
            "1.7976931348623157e308",
            "-1.7976931348623157e308",
            "5e-324",
            "1e-400",
            "-0.0",
        ] {
            let v = read(ok);
            assert_eq!(read(&v.compact()), v, "{ok}");
            assert_eq!(read(&v.pretty()), v, "{ok}");
        }
    }

    #[test]
    fn parse_unicode_escapes() {
        assert_eq!(read(r#""\u00e9\ud83d\ude00\/""#), Value::from("é😀/"));
        assert_eq!(read(r#""\u012f\u012F""#), Value::from("įį"));
        // The first and the last pair of surrogates.
        assert_eq!(
            read(r#""\ud800\udc00\udbff\udfff""#),
            Value::from("\u{10000}\u{10ffff}")
        );
    }

    #[test]
    fn parse_wants_four_hex_digits_after_u() {
        // autorewritten
        // from_str_radix takes a '+': "\\u+12f" was read as U+012F.
        for bad in [
            r#""\u+12f""#,
            r#""\u-12f""#,
            r#""\u 12f""#,
            r#""\u12g0""#,
            r#""\uzzzz""#,
            r#""\ud83d\u+c00""#,
            r#""\u12é""#,
        ] {
            assert_eq!(refusal(bad).message, "bad \\u escape", "{bad}");
        }
    }

    #[test]
    fn parse_errors_say_what_and_where() {
        // autorewritten
        for (bad, error) in [
            ("", "unexpected end at byte 0"),
            ("[1,", "unexpected end at byte 3"),
            ("[1,]", "unexpected character at byte 3"),
            ("tru", "unexpected character at byte 0"),
            ("nul", "unexpected character at byte 0"),
            (".5", "unexpected character at byte 0"),
            ("1 2", "trailing characters at byte 2"),
            ("[1 2]", "expected ',' or ']' at byte 3"),
            // Objects
            ("{", "expected a key at byte 1"),
            ("{1:2}", "expected a key at byte 1"),
            (r#"{"a":1,}"#, "expected a key at byte 7"),
            (r#"{"a" 1}"#, "expected ':' at byte 5"),
            (r#"{"a":1 2}"#, "expected ',' or '}' at byte 7"),
            // Numbers
            ("-", "expected digits at byte 1"),
            ("01", "leading zero at byte 2"),
            ("1.", "expected fraction digits at byte 2"),
            ("1e", "expected exponent digits at byte 2"),
            ("1e309", "number out of range at byte 5"),
            // Strings
            ("\"abc", "unterminated string at byte 4"),
            ("\"\\", "unterminated escape at byte 2"),
            ("\"a\u{1}\"", "control character in string at byte 3"),
            ("\"\u{1f}\"", "control character in string at byte 2"),
            (r#""\x""#, "bad escape at byte 3"),
            (r#""\uzzzz""#, "bad \\u escape at byte 3"),
            (r#""\u12""#, "short \\u escape at byte 3"),
            (r#""\ud83d""#, "lone surrogate at byte 7"),
            (r#""\ude00""#, "lone surrogate at byte 7"),
            (r#""\ud83d\u0041""#, "bad surrogate pair at byte 13"),
        ] {
            assert_eq!(refusal(bad).to_string(), error, "{bad:?}");
        }
    }

    #[test]
    fn parse_error_display() {
        let e = refusal("[1,");
        assert_eq!(e.to_string(), format!("{} at byte 3", e.message));
        let d: &dyn std::error::Error = &e;
        assert_eq!(d.to_string(), e.to_string());
    }

    #[test]
    fn parse_depth_limit() {
        let nested = |depth| "[".repeat(depth) + &"]".repeat(depth);
        assert_eq!(refusal(&nested(MAX_DEPTH + 1)).message, "nested too deeply");
        read(&nested(MAX_DEPTH));
        // Only what is open counts, not what was closed before it.
        let closed = r#"[[],{},{"a":[1]}]"#;
        read(&format!("[{}]", vec![closed; MAX_DEPTH].join(",")));
    }
}
