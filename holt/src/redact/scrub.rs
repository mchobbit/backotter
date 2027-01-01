use super::spans::is_alnum;
use crate::json::Value;
use std::borrow::Cow;
use std::ops::Range;

/// What a recovery key is replaced by.
pub const RECOVERY_KEY_MARK: &str = "<recovery-key>";

/// What a secret's value is replaced by (a `password=` item's and the
/// like: `scrub_passwords`).
pub const PASSWORD_MARK: &str = "<password>";

/// What a network mount's whole options field is replaced by
/// (`scrub_mount_lines`, `scrub_value`, `Redactor::value`).
pub const MOUNT_OPTIONS_MARK: &str = "<mount-options>";

/// S with every recovery-key-shaped string replaced by
/// `RECOVERY_KEY_MARK`: Ubuntu Core's (eight groups of five digits joined
/// by '-', `crate::snapcore`) and systemd's, which GNOME OS's installer
/// enrolls (eight groups of eight modhex letters, `cbdefghijklnrtuv`,
/// joined by '-': systemd-cryptenroll --recovery-key;
/// docs/design/gnome-os.md).  It never reaches a plan, a dump or a bug
/// report.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_recovery_keys(s: &str) -> Cow<'_, str> {
    // autorewritten
    let mut out = Splice::new(s);
    let mut i = 0;
    while i < s.len() {
        if let Some(len) = recovery_key_len(&s.as_bytes()[i..]) {
            out.replace(i..i + len, RECOVERY_KEY_MARK);
            i += len;
        } else {
            i += 1;
        }
    }
    out.finish()
}

/// The length of the recovery key REST starts with, when it does.
fn recovery_key_len(rest: &[u8]) -> Option<usize> {
    // autorewritten
    let groups_of = |size: usize, in_group: fn(&u8) -> bool| {
        let len = 8 * size + 7;
        rest.get(..len)?
            .chunks(size + 1)
            .all(|chunk| {
                let (group, dash) = chunk.split_at(size);
                group.iter().all(in_group) && matches!(dash, [] | [b'-'])
            })
            .then_some(len)
    };
    groups_of(5, u8::is_ascii_digit).or_else(|| groups_of(8, |c| b"cbdefghijklnrtuv".contains(c)))
}

/// Whether HAY holds W as a word of its own: no ASCII letter or digit
/// right before or after it.
pub(super) fn contains_word(hay: &str, w: &str) -> bool {
    let (hay, w) = (hay.as_bytes(), w.as_bytes());
    let edge = |c: Option<&u8>| !c.is_some_and(|&c| is_alnum(c));
    !w.is_empty()
        && hay
            .windows(w.len())
            .enumerate()
            .any(|(i, x)| x == w && edge(hay[..i].last()) && edge(hay.get(i + w.len())))
}

/// A text with some of its spans replaced, first to last.
struct Splice<'a> {
    text: &'a str,
    /// What the text before `done` became.
    out: String,
    /// Where the last replaced span ends.
    done: usize,
}

impl<'a> Splice<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            out: String::new(),
            done: 0,
        }
    }

    /// SPAN, not empty and after the ones before it, becomes BY.
    fn replace(&mut self, span: Range<usize>, by: &str) {
        self.out.push_str(&self.text[self.done..span.start]);
        self.out.push_str(by);
        self.done = span.end;
    }

    /// The new text; the old one, borrowed, when nothing was replaced.
    fn finish(mut self) -> Cow<'a, str> {
        if self.done == 0 {
            return Cow::Borrowed(self.text);
        }
        self.out.push_str(&self.text[self.done..]);
        Cow::Owned(self.out)
    }
}

/// Where a secret's value ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Values {
    /// Free text: `"VALUE"`, `'VALUE'`, `\"VALUE\"` (to the next such
    /// quote, an escaped one too), the rest of a JSON string that starts
    /// with the item, or a word: to white space, or to a quote or backslash
    /// that ends it (`text_value_end`); in a list of options (the key after
    /// a `,`) to its `,` too.
    Text,
    /// As `Text`, and S is one item (a JSON string of boot.lilo's options,
    /// `password=my pass phrase`), whose value at its start runs to its end.
    Whole,
    /// S is a mount's options field (fstab's fourth, mountinfo's): a value
    /// runs to a `,` or white space, quotes and backslashes and all; `,,`
    /// (mount.cifs's escaped comma) is in it.
    MountOptions,
    /// As `MountOptions`, and S was in quotes (`Word::quoted`): white space
    /// is in a value too, and one at S's start runs to its end.
    QuotedOptions,
}

/// S with the secrets hidden that have one of the forms below, for anything
/// bko-holt shows or logs: load's standard output and error, its text plan,
/// every `--json` document and event, load.log (which the restored system
/// keeps as /var/log/bko-holt), and every text of a bug report (`Redactor`).
/// One rule for all of them:
/// - a network mount's options field (`is_network_mount`) as
///   `MOUNT_OPTIONS_MARK` whole, in fstab's, /proc/mounts', mountinfo's,
///   findmnt's and mount(8)'s lines and a mount command's `-o`; another
///   mount's options scrubbed as mount options (`scrub_mount_lines`);
/// - a URL's password, `SCHEME://USER:PASS@`, as `REDACTED`
///   (`load::plan::text_repo_redacted`, ext-audit 006);
/// - dracut's iSCSI password, `netroot=iscsi:USER:PASS@`, and curlftpfs's,
///   `curlftpfs#USER:PASS@`, as `PASSWORD_MARK` (`scrub_logins`);
/// - the value of a `KEYS` item as `PASSWORD_MARK`: `KEY=VALUE`,
///   `--KEY VALUE`, `"KEY": "VALUE"`, a line's `KEY: VALUE` (`COLON_KEYS`),
///   and a user name's password in a list of options (`USER_KEYS`).
///
/// A key is a word of its own, in any case (or after `_` or `--`, not
/// inside a word or a path), spaces or tabs around its `=`.  An empty
/// value (lilo's `password=""`) is no password.  The dump keeps every
/// such value, and load writes it, as it is; `plan_sha256` is over the
/// commands, not this text (`RustAudit1` HD1-01, audit P-7).
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_passwords(s: &str) -> Cow<'_, str> {
    scrub_secrets_as(s, Values::Text)
}

/// `scrub_passwords`, a value ended as MODE says.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(super) fn scrub_secrets_as(s: &str, mode: Values) -> Cow<'_, str> {
    // An options field is hidden whole before a key in it is seen, and a
    // URL's password before a login's.
    let text = scrub_mount_lines(s);
    let text = scrubbed_by(crate::load::plan::text_repo_redacted, text);
    let text = scrubbed_by(scrub_logins, text);
    scrubbed_by(|text| scrub_keys(text, mode), text)
}

/// What RULE makes of TEXT; TEXT itself, borrowed still if it was, when
/// RULE finds nothing.
fn scrubbed_by(rule: impl Fn(&str) -> Cow<'_, str>, text: Cow<'_, str>) -> Cow<'_, str> {
    let changed = match rule(&text) {
        Cow::Owned(changed) => Some(changed),
        Cow::Borrowed(_) => None,
    };
    changed.map_or(text, Cow::Owned)
}

/// S with the password as `PASSWORD_MARK` in the two logins that are no
/// URL's: an iSCSI root's on a kernel command line,
/// `netroot=iscsi:USER:PASS[:USER:PASS]@SERVER:...`, in quotes or not, and
/// fstab's `curlftpfs#USER:PASS@HOST`.
fn scrub_logins(s: &str) -> Cow<'_, str> {
    // autorewritten
    /// What is before a login, and whether a `/` ends it, as a URL's: a
    /// share's folder is after it (`curlftpfs#ftp://...` is a URL, hidden
    /// already).
    const BEFORE: [(&str, bool); 5] = [
        ("root=iscsi:", false),
        ("root=\"iscsi:", false),
        ("root='iscsi:", false),
        ("root=\\\"iscsi:", false),
        ("curlftpfs#", true),
    ];
    let mut starts: Vec<(usize, bool)> = BEFORE
        .iter()
        .flat_map(|&(before, share)| {
            s.match_indices(before)
                .map(move |(i, _)| (i + before.len(), share))
        })
        .collect();
    starts.sort_unstable();
    let mut out = Splice::new(s);
    for (start, share) in starts {
        // Inside the password before it.
        if start < out.done {
            continue;
        }
        let rest = &s[start..];
        let end = rest.find(|c: char| c.is_whitespace() || c == '"' || share && c == '/');
        // To the last `@`: a password may have one.
        let login = rest[..end.unwrap_or(rest.len())].rsplit_once('@');
        if let Some((user, pass)) = login.and_then(|(login, _)| login.split_once(':'))
            && !pass.is_empty()
        {
            let at = start + user.len() + 1;
            out.replace(at..at + pass.len(), PASSWORD_MARK);
        }
    }
    out.finish()
}

/// V with its secrets hidden, for a JSON document load prints or logs
/// (`load::jsonout::line`): each string as `scrub_passwords` hides it (a
/// string that is one item, `password=my pass phrase`, to its end); a
/// mount's options fields (`mount_entry`) as `scrub_mount_lines` hides a
/// line's; a string named by a key (`"password": "..."`), unless empty, as
/// `PASSWORD_MARK`.  Object keys stay.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_value(v: &Value) -> Value {
    // autorewritten
    match v {
        Value::Str(s) => Value::Str(scrub_secrets_as(s, Values::Whole).into_owned()),
        Value::Arr(a) => Value::Arr(a.iter().map(scrub_value).collect()),
        Value::Obj(kv) => {
            let mount = mount_entry(kv);
            Value::Obj(
                kv.iter()
                    .map(|(k, x)| (k.clone(), hidden_member(k, x, mount)))
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// `scrub_value` of X, the member K of an object that is what MOUNT says
/// (`mount_entry`).
fn hidden_member(k: &str, x: &Value, mount: Option<bool>) -> Value {
    // autorewritten
    let Value::Str(s) = x else {
        return scrub_value(x);
    };
    match mount.filter(|_| MOUNT_OPTION_KEYS.contains(&k)) {
        Some(true) => Value::Str(MOUNT_OPTIONS_MARK.to_string()),
        Some(false) => Value::Str(scrub_keys(s, Values::MountOptions).into_owned()),
        None if is_secret_key(k) && !s.is_empty() => Value::Str(PASSWORD_MARK.to_string()),
        None => scrub_value(x),
    }
}

/// The keys of a mount's options fields: fstab's and mountinfo's
/// `options`, mountinfo's `super_options`.
pub(super) const MOUNT_OPTION_KEYS: [&str; 2] = ["options", "super_options"];

/// Whether the object KV is a mount, and then whether a network one
/// (`is_network_mount`): an fstab line (`type` with `spec` or `file`) or a
/// mountinfo one (`fstype`).
pub(super) fn mount_entry(kv: &[(String, Value)]) -> Option<bool> {
    let get = |k: &str| kv.iter().find(|(x, _)| x == k).map(|(_, v)| v);
    let text = |k: &str| get(k).and_then(Value::as_str);
    let in_fstab = || get("spec").or_else(|| get("file")).is_some();
    let fstype = text("fstype").or_else(|| text("type").filter(|_| in_fstab()))?;
    let source = text("source").or_else(|| text("spec")).unwrap_or("");
    Some(is_network_mount(fstype, source))
}

/// The keys whose values are hidden, as `KEY=VALUE` and as a long
/// option's `--KEY VALUE`: lilo.conf's `password=`, CIFS's `pass=`,
/// `password2=` and `pass2=`, Ceph's `secret=` (audit r2bugreport-3),
/// ncpfs's `passwd=`, ecryptfs's `passphrase_passwd=` (`passwd` after
/// `_`), and any `--passphrase=`.  The order of a table of keys doesn't
/// matter: what must be after a key tells which one it is.
const KEYS: &[&str] = &[
    "password2",
    "password",
    "passphrase",
    "passwd",
    "pass2",
    "pass",
    "secret",
];

/// The keys whose values are hidden as `KEY: VALUE` too: a JSON member's
/// (`"password": "..."`), or a line's that starts with the key (YAML's, a
/// header's).  Not `pass` nor `passwd` (`passwd: password updated`).
const COLON_KEYS: &[&str] = &["password2", "password", "passphrase", "secret"];

/// The keys of a user name that may carry its password: mount.cifs's
/// `username=USER%PASS`, curlftpfs's `user=USER:PASS`; only in a list of
/// options, where the part after the `%` or `:` is hidden.
const USER_KEYS: &[&str] = &["username", "user"];

/// What every key of the three tables starts with (a quick test).
const KEY_STEMS: &[&str] = &["pass", "secret", "user"];

/// Whether K, a JSON member's name, is a secret's (`KEYS`, any case).
pub(super) fn is_secret_key(k: &str) -> bool {
    KEYS.iter().any(|x| k.eq_ignore_ascii_case(x))
}

/// S with the value of every item `scrub_passwords` names (`KEYS`,
/// `COLON_KEYS`, `USER_KEYS`) replaced by `PASSWORD_MARK`, values ended as
/// MODE says.  Not mount lines nor URLs (`scrub_secrets_as`).
pub(super) fn scrub_keys(s: &str, mode: Values) -> Cow<'_, str> {
    // autorewritten
    let text = s.as_bytes();
    let mut out = Splice::new(s);
    let mut i = 0;
    while let Some(start) = next_key(text, i) {
        let Some(value) = (Key { text, start, mode }).value() else {
            i = start + 1;
            continue;
        };
        if text[value.start..].starts_with(PASSWORD_MARK.as_bytes()) {
            // Hidden already (a mount's options field, before the text it
            // is in: `scrub_mount_lines`; a second pass).
            i = value.start + PASSWORD_MARK.len();
            continue;
        }
        i = value.end;
        if !value.is_empty() {
            out.replace(value, PASSWORD_MARK);
        }
    }
    out.finish()
}

/// Where the next word that may be a key starts in B, from FROM on.
fn next_key(b: &[u8], from: usize) -> Option<usize> {
    (from..b.len()).find(|&i| {
        matches!(b[i], b'p' | b's' | b'u' | b'P' | b'S' | b'U')
            && KEY_STEMS.iter().any(|stem| word_at(b, i, stem))
            && key_may_start(&b[..i])
    })
}

/// Whether a key may start after BEFORE: not inside a word or a path;
/// after `_`, after `--` (not `-` alone), after a JSON string's `\n`, `\t`
/// and `\r`, and after dracut's `rd.iscsi.`, `rd.iscsi.in.` and `cifs` it
/// may.
fn key_may_start(before: &[u8]) -> bool {
    // autorewritten
    const LEADS: [&[u8]; 6] = [b"--", b"\\n", b"\\t", b"\\r", b"rd.iscsi.", b"rd.iscsi.in."];
    let Some(&last) = before.last() else {
        return true;
    };
    !(is_alnum(last) || b"-./".contains(&last))
        || LEADS.iter().any(|lead| before.ends_with(lead))
        || before
            .strip_suffix(b"cifs")
            .is_some_and(|b| !b.last().is_some_and(|&c| is_alnum(c)))
}

/// Whether WORD (lower case) is at I in B, in any case.
fn word_at(b: &[u8], i: usize, word: &str) -> bool {
    b.get(i..i + word.len())
        .is_some_and(|x| x.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether B holds one of WORDS (lower case), in any case.
fn has_any(b: &[u8], words: &[&str]) -> bool {
    b.iter().enumerate().any(|(i, c)| {
        let c = c.to_ascii_lowercase();
        words
            .iter()
            .any(|w| w.as_bytes()[0] == c && word_at(b, i, w))
    })
}

/// A word of TEXT, at START, that may be a key; its value ends as MODE says.
struct Key<'t> {
    text: &'t [u8],
    start: usize,
    mode: Values,
}

impl Key<'_> {
    /// The span of the value to hide, when the word is a key with one:
    /// empty for some empty values, at a `PASSWORD_MARK` when it is hidden
    /// already.
    fn value(&self) -> Option<Range<usize>> {
        // autorewritten
        // KEY=VALUE, blanks around the `=` or not
        let assigned = self
            .ends(KEYS)
            .find_map(|end| past(self.text, skip_blanks(self.text, end), b"="));
        if let Some(v) = assigned {
            return self.assigned_value(skip_blanks(self.text, v));
        }
        self.option_value()
            .or_else(|| self.user_password())
            .or_else(|| self.member_value())
            .or_else(|| self.line_value())
    }

    /// Where the word ends as each of KEYS that it is, in any case
    /// (`password` and `pass` both are at `password=`).
    fn ends(&self, keys: &'static [&str]) -> impl Iterator<Item = usize> {
        keys.iter()
            .filter(|key| word_at(self.text, self.start, key))
            .map(|key| self.start + key.len())
    }

    /// Whether LEAD is right before the word.
    fn follows(&self, lead: &[u8]) -> bool {
        self.text[..self.start].ends_with(lead)
    }

    /// `KEY=VALUE`'s, which starts at V.
    fn assigned_value(&self, v: usize) -> Option<Range<usize>> {
        // autorewritten
        let b = self.text;
        match (self.mode, b[..self.start].last(), &b[v..]) {
            (Values::Whole | Values::QuotedOptions, None, _) => Some(v..b.len()),
            (Values::MountOptions | Values::QuotedOptions, ..) => {
                Some(v..mount_value_end(b, v, self.mode))
            }
            // A JSON string that starts with the item: to its end.
            (_, Some(b'"'), _) => Some(v..json_string_end(b, v)),
            (.., [b'\\', b'"', ..]) => Some(v + 2..escaped_string_end(b, v + 2)),
            // A JSON string's end ("password=" then `,` `}` `]` `:`).
            (.., [b'"'] | [b'"', b',' | b'}' | b']' | b':', ..]) => None,
            (.., [b'"', ..]) => Some(v + 1..end_at(b, v + 1, b"\"\n")),
            (.., [b'\'', ..]) => quoted(b, v),
            (_, before, _) => Some(v..text_value_end(b, v, before == Some(&b','))),
        }
    }

    /// `--KEY VALUE`'s: after blanks, or after `", "` (the next string of
    /// an argument list, JSON's or Rust's `{:?}`).  Not a value that starts
    /// with `-` (another option).
    fn option_value(&self) -> Option<Range<usize>> {
        // autorewritten
        if !self.follows(b"--") {
            return None;
        }
        let b = self.text;
        self.ends(KEYS).find_map(|end| {
            if let Some(comma) = past(b, end, b"\",") {
                let v = past(b, skip_blanks(b, comma), b"\"")?;
                return Some(v..json_string_end(b, v));
            }
            let v = skip_blanks(b, end);
            match *b.get(v).filter(|_| v > end)? {
                b'"' | b'\'' => quoted(b, v),
                c if c == b'-' || c.is_ascii_whitespace() => None,
                _ => Some(v..text_value_end(b, v, false)),
            }
        })
    }

    /// The password in a user name's value: the part after its `%`
    /// (mount.cifs) or `:` (curlftpfs), when it is in a list of options
    /// (`MountOptions`, `QuotedOptions`, or a `,` is before the key or after
    /// the value) and a user name is before it.
    fn user_password(&self) -> Option<Range<usize>> {
        let b = self.text;
        let v = self.ends(USER_KEYS).find_map(|end| past(b, end, b"="))?;
        let end = mount_value_end(b, v, self.mode);
        let list = matches!(self.mode, Values::MountOptions | Values::QuotedOptions)
            || self.follows(b",")
            || past(b, end, b",").is_some();
        let user = b[v..end].iter().position(|c| b"%:".contains(c))?;
        let password = v + user + 1..end;
        (list && user > 0 && !password.is_empty()).then_some(password)
    }

    /// A JSON member's string: `"KEY": "VALUE"`, or `\"KEY\": \"VALUE\"`
    /// inside a JSON string.
    fn member_value(&self) -> Option<Range<usize>> {
        // autorewritten
        let b = self.text;
        let escaped = self.follows(b"\\\"");
        let quote: &[u8] = if escaped { b"\\\"" } else { b"\"" };
        if !self.follows(quote) {
            return None;
        }
        self.ends(COLON_KEYS).find_map(|end| {
            let name_end = past(b, end, quote)?;
            let colon_end = past(b, skip_blanks(b, name_end), b":")?;
            let v = past(b, skip_blanks(b, colon_end), quote)?;
            let end = if escaped {
                escaped_string_end(b, v)
            } else {
                json_string_end(b, v)
            };
            Some(v..end)
        })
    }

    /// A line's `KEY: VALUE`, only blanks, `#` or `-` before the key: the
    /// rest of the line (`'VALUE'` or `"VALUE"`: inside the quotes).  A
    /// blank must follow the `:` (YAML's rule).
    fn line_value(&self) -> Option<Range<usize>> {
        // autorewritten
        let b = self.text;
        let before = b[..self.start].iter().rfind(|c| !b" \t#-".contains(c));
        if before.is_some_and(|&c| c != b'\n') {
            return None;
        }
        self.ends(COLON_KEYS).find_map(|end| {
            let colon_end = past(b, skip_blanks(b, end), b":")?;
            let v = skip_blanks(b, colon_end);
            if v == colon_end {
                return None;
            }
            if matches!(b.get(v)?, b'"' | b'\'') {
                return quoted(b, v);
            }
            let line = &b[v..end_at(b, v, b"\r\n")];
            let len = line.iter().rposition(|&c| !blank(c)).map_or(0, |n| n + 1);
            Some(v..v + len)
        })
    }
}

/// Whether C is a space or a tab, which may be around an item's `=` or `:`.
fn blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// Where the blanks at I in B end: I, when there are none.
fn skip_blanks(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|&c| blank(c)) {
        i += 1;
    }
    i
}

/// Where WHAT ends in B, when it is there at I.
fn past(b: &[u8], i: usize, what: &[u8]) -> Option<usize> {
    b.get(i..)?.starts_with(what).then_some(i + what.len())
}

/// Where the next of the bytes STOPS is in B, from I on, or B's end.
fn end_at(b: &[u8], i: usize, stops: &[u8]) -> usize {
    let len = b[i..].iter().position(|c| stops.contains(c));
    len.map_or(b.len(), |len| i + len)
}

/// Where the JSON string whose text is at I in B ends (its closing `"`, or
/// B's end).
fn json_string_end(b: &[u8], mut i: usize) -> usize {
    loop {
        match &b[i..] {
            [] | [b'"', ..] => return i,
            [b'\\', _, ..] => i += 2,
            _ => i += 1,
        }
    }
}

/// `json_string_end` of a string inside a JSON string: at its next `\"`.
fn escaped_string_end(b: &[u8], i: usize) -> usize {
    let len = b[i..].windows(2).position(|w| w == b"\\\"");
    len.map_or(b.len(), |len| i + len)
}

/// The span of the text in the quotes that open at I in B: to the next such
/// quote on its line.  None when there is none, or when a blank or the
/// line's end is right after the opening one (`'password='` then `' ...'`:
/// no value).
fn quoted(b: &[u8], i: usize) -> Option<Range<usize>> {
    let (&quote, text) = b.get(i..)?.split_first()?;
    if text.first()?.is_ascii_whitespace() {
        return None;
    }
    let len = text.iter().position(|&c| c == quote || c == b'\n')?;
    (text[len] == quote).then_some(i + 1..i + 1 + len)
}

/// Where a word's value at I in B ends, in free text: at white space; in a
/// list of options (LIST) at a `,` that isn't `,,`; at a run of quotes and
/// backslashes that ends the word (white space, the end, or one of
/// `,;:)]}>|&<` after it: `sh -c '... --password=x'`, a JSON string's `"`),
/// or at a backslash that begins a JSON string's `\n`, `\r` or `\t`.
/// A quote inside the word (`password=Ab'cd`, `pass=a\"b c` inside a JSON
/// string) is in the value.
fn text_value_end(b: &[u8], mut i: usize, list: bool) -> usize {
    // autorewritten
    loop {
        match &b[i..] {
            [] | [b'\\', b'n' | b'r' | b't', ..] => return i,
            [c, ..] if c.is_ascii_whitespace() => return i,
            [b',', b',', ..] if list => i += 2,
            [b',', ..] if list => return i,
            quotes @ [b'"' | b'\'' | b'\\', ..] => {
                let run = quotes.iter().take_while(|c| b"\"'\\".contains(c)).count();
                if quotes.get(run).is_none_or(ends_word) {
                    return i;
                }
                i += run;
            }
            _ => i += 1,
        }
    }
}

/// Whether C, after a run of quotes, ends the word (`text_value_end`).
fn ends_word(c: &u8) -> bool {
    c.is_ascii_whitespace() || b",;:)]}>|&<".contains(c)
}

/// Where a mount option's value at I in B ends: at a `,` that isn't `,,`
/// (mount.cifs's escaped comma), or white space (not in `QuotedOptions`).
fn mount_value_end(b: &[u8], mut i: usize, mode: Values) -> usize {
    loop {
        match &b[i..] {
            [b',', b',', ..] => i += 2,
            [] | [b',', ..] => return i,
            [c, ..] if c.is_ascii_whitespace() && mode != Values::QuotedOptions => return i,
            _ => i += 1,
        }
    }
}

/// The network filesystems whose mount options hold, or may hold, a
/// credential (CIFS's `password=`, Ceph's `secret=`, an sshfs `ssh_command`
/// or `IdentityFile`, curlftpfs's `user=USER:PASS`, ncpfs's `passwd=`):
/// nothing bko-holt shows or logs has their options (`scrub_mount_lines`;
/// audit r2bugreport-3, P-7).
const NETWORK_FS: [&str; 9] = [
    "cifs",
    "smb3",
    "smbfs",
    "ceph",
    "davfs",
    "sshfs",
    "curlftpfs",
    "ncpfs",
    "ncp",
];

/// What a line must hold for `mount_options` to find anything to hide in
/// it (a quick test): a key, a network filesystem's name, or `mount`.
const MOUNT_LINE_WORDS: &[&str] = &[
    "pass",
    "secret",
    "user",
    "cifs",
    "smb",
    "ceph",
    "davfs",
    "sshfs",
    "curlftpfs",
    "ncp",
    "mount",
];

/// Whether a mount of type FSTYPE from SOURCE is a `NETWORK_FS` one: the
/// type itself, a FUSE subtype of it (`fuse.sshfs`, `fuse.ceph-fuse`), or
/// a FUSE mount whose source names it (fstab's old `sshfs#user@host:/`).
pub(super) fn is_network_mount(fstype: &str, source: &str) -> bool {
    // autorewritten
    let is_fuse = |t: &str| t.eq_ignore_ascii_case("fuse") || t.eq_ignore_ascii_case("fuseblk");
    let name = match fstype.split_once('.') {
        Some((fuse, subtype)) if is_fuse(fuse) => subtype,
        _ if is_fuse(fstype) => source.split_once('#').map_or("", |(name, _)| name),
        _ => fstype,
    };
    let name = match name.as_bytes().split_last_chunk::<5>() {
        Some((name, end)) if end.eq_ignore_ascii_case(b"-fuse") => name,
        _ => name.as_bytes(),
    };
    NETWORK_FS
        .iter()
        .any(|fs| name.eq_ignore_ascii_case(fs.as_bytes()))
}

/// S with the options fields of every mount's line hidden: a network
/// mount's (`is_network_mount`) replaced by `MOUNT_OPTIONS_MARK` whole,
/// another's scrubbed as mount options (`Values::MountOptions`, or
/// `Values::QuotedOptions` for a command's in quotes).  A
/// mount's line (`mount_options`) is an fstab, /proc/mounts or
/// findmnt one (a commented-out one, one with a comment after it), a
/// mountinfo one (its mount options and its super options), mount(8)'s
/// `SRC on DIR type TYPE (OPTS)`, or a mount command's (`mount -t cifs -o
/// OPTS`, `mount.cifs ... -o OPTS`, `sshfs ... -o OPTS`), white space
/// inside its quotes and all, or as a list of strings (`string_lists`); on
/// a line that is a command's or none of these, and names a network
/// filesystem as a word of its own, any other word that is a list of options
/// (`a=b,c`).  The other fields, and the line's spacing, stay.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(super) fn scrub_mount_lines(s: &str) -> Cow<'_, str> {
    // autorewritten
    let mut out = Splice::new(s);
    let mut at = 0;
    for line in s.split_inclusive('\n') {
        // One with neither a `=` nor a `,` has nothing to hide (`defaults`).
        if line.contains(['=', ',']) && has_any(line.as_bytes(), MOUNT_LINE_WORDS) {
            for Options { field, network } in mount_options(line.trim_end_matches(['\r', '\n'])) {
                let hidden = if network {
                    Cow::Borrowed(MOUNT_OPTIONS_MARK)
                } else {
                    let quoted = field.quoted.then_some(Values::QuotedOptions);
                    scrub_keys(field.text, quoted.unwrap_or(Values::MountOptions))
                };
                if hidden != field.text {
                    let start = at + field.at;
                    out.replace(start..start + field.text.len(), &hidden);
                }
            }
        }
        at += line.len();
    }
    out.finish()
}

/// A word of a line, and where it is there.
#[derive(Clone, Copy)]
struct Word<'a> {
    at: usize,
    text: &'a str,
    /// Its quotes say where it ends (`in_quotes`, `string_lists`): white
    /// space, brackets and a `"` in TEXT are its own.
    quoted: bool,
}

/// A mount's options field, and whether it is a network mount's.
struct Options<'a> {
    field: Word<'a>,
    network: bool,
}

impl<'a> Word<'a> {
    /// The words of LINE; a commented-out one's are those after its `#`s.
    fn all(line: &'a str) -> Vec<Self> {
        // autorewritten
        let body = line.trim_ascii_start().trim_start_matches('#');
        let mut next = line.len() - body.len();
        body.as_bytes()
            .split(u8::is_ascii_whitespace)
            .map(|word| {
                let at = next;
                next += word.len() + 1;
                Self {
                    at,
                    text: &line[at..at + word.len()],
                    quoted: false,
                }
            })
            .filter(|word| !word.text.is_empty())
            .collect()
    }

    /// The word without the bytes of LEAD at its start and of TAIL at its
    /// end.
    fn trimmed(self, lead: &[u8], tail: &[u8]) -> Self {
        let b = self.text.as_bytes();
        let start = b.iter().take_while(|c| lead.contains(c)).count();
        let cut = b[start..].iter().rev().take_while(|c| tail.contains(c));
        let end = b.len() - cut.count();
        Self {
            at: self.at + start,
            text: &self.text[start..end],
            ..self
        }
    }

    /// Where it ends in the line.
    fn end(&self) -> usize {
        self.at + self.text.len()
    }

    /// A command's word without its quotes and brackets (an argument list's
    /// `"-o",`).
    fn argument(self) -> Self {
        if self.quoted {
            return self;
        }
        self.trimmed(b"'\"([", b"'\")],;")
    }

    /// The options field that starts with the word, one of LINE's, and where
    /// it ends there: the whole of what its quotes hold (`in_quotes`), or the
    /// `argument`.
    fn options_field(self, line: &'a str) -> (Self, usize) {
        let quoted = (!self.quoted)
            .then(|| self.trimmed(b"([", b""))
            .and_then(|word| in_quotes(line, word.at));
        quoted.unwrap_or_else(|| (self.argument(), self.end()))
    }

    /// What is after `-o` in the word, when it is that or ends other options
    /// without a value (`-ro`).
    fn after_o(self) -> Option<Self> {
        let letters = self.text.strip_prefix('-')?;
        let value = letters
            .trim_start_matches(|c| "acfFilnrsvw".contains(c))
            .strip_prefix('o')?;
        self.after(&self.text[..self.text.len() - value.len()])
    }

    /// `options_field` of a word that is `-oOPTS` or `--options=OPTS`, its
    /// quotes before the `-` or after that.
    fn attached_options(self, line: &'a str) -> Option<(Self, usize)> {
        let value = |word: Self| word.after("--options=").or_else(|| word.after_o());
        let bare = self.text.trim_start_matches(['\'', '"', '\\']);
        if !self.quoted
            && bare.len() < self.text.len()
            && bare.starts_with('-')
            && let Some((word, end)) = in_quotes(line, self.at)
            && let Some(field) = value(word.trimmed(b"'\"\\", b""))
        {
            return Some((field, end));
        }
        let field = value(self.argument())?;
        let quoted = (!self.quoted).then(|| in_quotes(line, field.at)).flatten();
        Some(quoted.unwrap_or((field, self.end())))
    }

    /// What is after PREFIX in the word, when it starts with it.
    fn after(self, prefix: &str) -> Option<Self> {
        let text = self.text.strip_prefix(prefix)?;
        Some(Self {
            at: self.at + prefix.len(),
            text,
            ..self
        })
    }

    fn is_number(&self) -> bool {
        !self.text.is_empty() && self.text.bytes().all(|c| c.is_ascii_digit())
    }
}

/// The word at AT in LINE as a shell reads it, white space inside its quotes
/// and all, and where it ends; without the quotes when they are around all of
/// it.  None when it has none.  It isn't `quoted` when a `"` inside it is the
/// first: the key rules know what that holds (`password="my secret"`), but not
/// every key before it (`MountCommand::options`).
///
/// `'\''` is the shell's `'` inside a `'...'`; elsewhere it is, as `\"`, a
/// quote inside the quotes that the whole command is in (`sh -c '...'`).  A
/// quote that isn't closed holds the rest of the line when the word or a value
/// starts with it, and is a letter of the word elsewhere (`Ab'cd`).
fn in_quotes(line: &str, at: usize) -> Option<(Word<'_>, usize)> {
    const QUOTES: [&[u8]; 4] = [b"'\\''", b"'", b"\\\"", b"\""];
    let b = line.trim_ascii_end().as_bytes();
    // The text of the quotes that the word starts with; where the last ones
    // close, before and after the closing quote.
    let mut text = None;
    let mut closed = None;
    // Whether the word is `quoted`, by its first quote.
    let mut by_first = None;
    let mut i = at;
    while b.get(i).is_some_and(|c| !c.is_ascii_whitespace()) {
        let Some(quote) = QUOTES.into_iter().find(|quote| b[i..].starts_with(quote)) else {
            // A blank after backslashes (`\\ ` in another string) is the word's.
            let run = b[i..].iter().take_while(|&&c| c == b'\\').count();
            if run > 0 && b.get(i + run).is_some_and(|&c| blank(c)) {
                i += run + 1;
                closed = Some((i - 1, i));
                by_first.get_or_insert(true);
            } else {
                i = b.len().min(i + 1 + usize::from(run > 0));
            }
            continue;
        };
        let inner = i + quote.len();
        // One at a word's end after an odd number of them closes the quotes
        // that the command is in.
        if let &[c] = quote
            && b.get(inner).is_none_or(ends_word)
            && b[..i].iter().filter(|&&x| x == c).count() % 2 == 1
        {
            if c == b'"' {
                closed = closed.or(Some((i, i)));
            }
            break;
        }
        let starts = i == at || b[i - 1] == b'=';
        let Some(end) = closing_quote(b, inner, quote).or(starts.then_some(b.len())) else {
            i = inner;
            continue;
        };
        by_first.get_or_insert(i == at || !quote.ends_with(b"\""));
        if i == at {
            text = Some(inner);
        }
        i = b.len().min(end + quote.len());
        closed = Some((end, i));
    }
    let (end, after) = closed?;
    // Punctuation after the quotes is no part of the word.
    let all = b[after..i].iter().all(|c| b"'\")],;".contains(c));
    let word = match text {
        Some(text) if all => text..end,
        _ => at..if all { after } else { i },
    };
    let rest = b[i..].iter().take_while(|c| !c.is_ascii_whitespace());
    Some((
        Word {
            at: word.start,
            text: &line[word],
            quoted: by_first == Some(true),
        },
        i + rest.count(),
    ))
}

/// Where the QUOTE that closes the one before I is in B: in a `'...'` not a
/// `'\''` (`'\\''` in another string), in a `"..."` not a `\"`, in a
/// `\"...\"` not a `\\\"`.
fn closing_quote(b: &[u8], mut i: usize, quote: &[u8]) -> Option<usize> {
    while i < b.len() {
        match &b[i..] {
            [b'\'', rest @ ..] if quote == b"'" => {
                let run = rest.iter().take_while(|&&c| c == b'\\').count();
                if run == 0 || !rest[run..].starts_with(b"''") {
                    return Some(i);
                }
                i += run + 3;
            }
            [b'\\', _, ..] if quote == b"\"" => i += 2,
            [b'\\', b'\\', b'\\', _, ..] if quote == b"\\\"" => i += 4,
            rest if rest.starts_with(quote) => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// The lists of strings in LINE, JSON's or Rust's `{:?}` (`["a", "b"]`), a
/// command's arguments: each string a word, white space in it or not.
fn string_lists(line: &str) -> Vec<Vec<Word<'_>>> {
    let b = line.as_bytes();
    let mut lists = Vec::new();
    let mut i = 0;
    while let Some(open) = b[i..].iter().position(|&c| c == b'[') {
        i += open + 1;
        let mut list = Vec::new();
        while let Some(at) = past(b, skip_blanks(b, i), b"\"") {
            let end = json_string_end(b, at);
            i = b.len().min(end + 1);
            let next = skip_blanks(b, i);
            if !matches!(b.get(next), None | Some(b',' | b']')) {
                break;
            }
            list.push(Word {
                at,
                text: &line[at..end],
                quoted: true,
            });
            let Some(next) = past(b, next, b",") else {
                break;
            };
            i = next;
        }
        lists.push(list);
    }
    lists
}

/// The options fields of the mount commands that are a list of strings in
/// LINE (`string_lists`) or in one of its strings (`["sh","-c","mount
/// ..."]`).
fn listed_commands(line: &str) -> Vec<Options<'_>> {
    let mut found = Vec::new();
    for list in string_lists(line) {
        found.extend(command_options(line, &list));
        for string in list {
            let mut words = Word::all(string.text);
            for word in &mut words {
                word.at += string.at;
            }
            let end = string.end();
            // What the key rules hide of another mount's goes further.
            let options = command_options(&line[..end], &words).into_iter();
            found.extend(options.filter(|x| x.network || x.field.quoted));
        }
    }
    found
}

/// LINE's options fields, in order; none when it is no mount's
/// (`scrub_mount_lines`): its `listed_commands`', and those its words give.
fn mount_options(line: &str) -> Vec<Options<'_>> {
    let mut found = listed_commands(line);
    found.extend(word_options(line));
    found.sort_by_key(|options| options.field.at);
    // A list's field, seen by its words too, or a command inside one.
    found.dedup_by(|next, last| {
        let same = next.field.at < last.field.end();
        if same {
            last.network |= next.network;
            last.field.text = &line[last.field.at..last.field.end().max(next.field.end())];
        }
        same
    });
    found
}

/// The options fields that LINE's words give, by the first form that fits.
fn word_options(line: &str) -> Vec<Options<'_>> {
    // autorewritten
    let words = Word::all(line);
    if let Some(options) = fstab_options(&words).or_else(|| mounted_options(&words)) {
        return vec![options];
    }
    if let Some(options) = mountinfo_options(&words) {
        return options.into();
    }
    // The lists that no command's field holds as well: where a field's quotes
    // were misread, its rest is often one.
    let mut options = command_options(line, &words);
    let mut lists = listed_options(&words);
    lists.retain(|Options { field: list, .. }| {
        let next = options.partition_point(|x| x.field.end() <= list.at);
        options.get(next).is_none_or(|x| list.end() <= x.field.at)
    });
    options.append(&mut lists);
    options
}

/// fstab's, /proc/mounts' and findmnt's (TARGET SOURCE FSTYPE OPTIONS):
/// `SPEC FILE TYPE OPTIONS [FREQ [PASSNO]] [# COMMENT]`; a path among the
/// first two, no option among the first four (not `mount -t cifs //n/s`, nor
/// `mount //n/s /mnt -oOPTS`).
fn fstab_options<'a>(words: &[Word<'a>]) -> Option<Options<'a>> {
    // autorewritten
    let [spec, file, fstype, field, more @ ..] = words else {
        return None;
    };
    let comment = more.iter().position(|word| word.text.starts_with('#'));
    let numbers = &more[..comment.unwrap_or(more.len())];
    let is_fstab = numbers.len() <= 2
        && numbers.iter().all(Word::is_number)
        && [spec, file, fstype, field]
            .iter()
            .all(|word| !word.argument().text.starts_with('-'))
        && (spec.text.starts_with('/')
            || file.text.starts_with('/')
            || matches!(file.text, "none" | "swap"));
    is_fstab.then(|| Options {
        field: *field,
        network: is_network_mount(fstype.text, spec.text),
    })
}

/// mount(8)'s: `SRC on DIR type TYPE (OPTS)`.
fn mounted_options<'a>(words: &[Word<'a>]) -> Option<Options<'a>> {
    let [source, on, _, kind, fstype, field] = words else {
        return None;
    };
    (on.text == "on" && kind.text == "type" && field.text.starts_with('(')).then(|| Options {
        field: *field,
        network: is_network_mount(fstype.text, source.text),
    })
}

/// mountinfo's two: `ID PARENT MAJ:MIN ROOT DIR OPTIONS [TAG...] - TYPE
/// SOURCE SUPER`.
fn mountinfo_options<'a>(words: &[Word<'a>]) -> Option<[Options<'a>; 2]> {
    // autorewritten
    let [id, parent, device, _, _, field, tags @ ..] = words else {
        return None;
    };
    if !(id.is_number() && parent.is_number() && device.text.contains(':')) {
        return None;
    }
    let dash = tags.iter().position(|word| word.text == "-")?;
    let [fstype, source, super_field, ..] = &tags[dash + 1..] else {
        return None;
    };
    let network = is_network_mount(fstype.text, source.text);
    Some([field, super_field].map(|&field| Options { field, network }))
}

/// The lists of options on a line that names a network filesystem as a
/// word (findmnt with more columns, a message), whole: words with a `=` and
/// a `,` that are no path, URL or JSON.
fn listed_options<'a>(words: &[Word<'a>]) -> Vec<Options<'a>> {
    // autorewritten
    let named = words.iter().any(|word| {
        let name = word.trimmed(b"'\"([,;:", b"'\")],;:");
        is_network_mount(name.text, "")
    });
    if !named {
        return Vec::new();
    }
    let is_list = |t: &str| {
        t.contains('=')
            && t.contains(',')
            && !t.starts_with('/')
            && !t.contains("://")
            && !t.contains(['"', '{', '}', '[', ']'])
    };
    words
        .iter()
        .map(|word| word.trimmed(b"'\"(", b"'\");"))
        .filter(|field| is_list(field.text))
        .map(|field| Options {
            field,
            network: true,
        })
        .collect()
}

/// The options fields of the mount commands among LINE's WORDS.
fn command_options<'a>(line: &'a str, words: &[Word<'a>]) -> Vec<Options<'a>> {
    // autorewritten
    let mut found = Vec::new();
    let mut rest = words;
    while let [word, args @ ..] = rest {
        rest = args;
        if let Some(mut command) = MountCommand::named(word.argument().text) {
            rest = command.take_arguments(line, args);
            found.extend(command.options());
        }
    }
    found
}

/// Those of WORDS that start at END or after it.
fn words_from<'w, 'a>(words: &'w [Word<'a>], end: usize) -> &'w [Word<'a>] {
    &words[words.partition_point(|word| word.at < end)..]
}

/// What a mount command says of its mount.
struct MountCommand<'a> {
    /// `-t TYPE` (`-tTYPE`, `--types[=]TYPE`), or the command's name.
    fstype: Option<&'a str>,
    /// The first word that is no option.
    source: Option<&'a str>,
    /// `-o OPTS` (`-oOPTS`, `--options[=]OPTS`).
    fields: Vec<Word<'a>>,
}

impl<'a> MountCommand<'a> {
    /// The command PATH, when it is one: `mount`, `mount.TYPE`, or a
    /// `NETWORK_FS` one (`sshfs`, `curlftpfs`, `ceph-fuse`).
    fn named(path: &'a str) -> Option<Self> {
        // autorewritten
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        let fstype = if name == "mount" {
            None
        } else if let Some(fstype) = name.strip_prefix("mount.") {
            Some(fstype)
        } else if is_network_mount(name, "") {
            Some(name)
        } else {
            return None;
        };
        Some(Self {
            fstype,
            source: None,
            fields: Vec::new(),
        })
    }

    /// Takes the command's arguments from ARGS, words of LINE, up to a `;`,
    /// `&&`, `||` or `|`, or a `;` at a word's end (but not at the end of what
    /// `-o` or `-t` takes: `-o a=b; mount ...` goes on); gives the words after
    /// them.
    fn take_arguments<'w>(&mut self, line: &'a str, mut args: &'w [Word<'a>]) -> &'w [Word<'a>] {
        // autorewritten
        while let [arg, rest @ ..] = args {
            if matches!(arg.text, ";" | "&&" | "||" | "|") {
                break;
            }
            args = rest;
            let word = arg.argument();
            let mut end = arg.end();
            match word.text {
                "-t" | "--types" => {
                    let next = rest.first().map(|word| word.argument().text);
                    self.fstype = next.or(self.fstype);
                    args = rest.get(1..).unwrap_or(rest);
                }
                _ if word.text == "--options"
                    || word.after_o().is_some_and(|value| value.text.is_empty()) =>
                {
                    if let Some(next) = rest.first() {
                        let (field, end) = next.options_field(line);
                        self.fields.push(field);
                        args = words_from(rest, end);
                    }
                }
                _ => {
                    if let Some((field, after)) = arg.attached_options(line) {
                        self.fields.push(field);
                        end = after;
                        args = words_from(rest, end);
                    } else {
                        self.take_word(word);
                    }
                }
            }
            if !arg.quoted && line[..end].ends_with(';') {
                break;
            }
        }
        args
    }

    /// Takes WORD, a type's option with its value in it or the source.
    fn take_word(&mut self, word: Word<'a>) {
        if let Some(fstype) = word.after("--types=").or_else(|| word.after("-t")) {
            self.fstype = Some(fstype.text);
        } else if !word.text.starts_with('-') {
            self.source.get_or_insert(word.text);
        }
    }

    /// Its options fields, a network mount's (`is_network_mount`) or not.
    /// Without a type, a source `//HOST/SHARE` is CIFS's, also one that a
    /// field's quotes took in (`password=Ab'cd //nas/s /mnt'`).  Another
    /// mount's field with a `"` in it is left to the key rules, unless its
    /// quotes say where it ends.
    fn options(self) -> impl Iterator<Item = Options<'a>> {
        // autorewritten
        let source = self.source.unwrap_or("");
        let network = match self.fstype {
            Some(fstype) => is_network_mount(fstype, source),
            None => source.starts_with("//") || self.fields.iter().any(|x| x.text.contains(" //")),
        };
        self.fields
            .into_iter()
            .filter(move |field| {
                !field.text.is_empty() && (network || field.quoted || !field.text.contains('"'))
            })
            .map(move |field| Options { field, network })
    }
}
