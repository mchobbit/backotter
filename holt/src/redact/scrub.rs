use super::spans::is_alnum;
use crate::json::Value;
use std::borrow::Cow;

/// What a recovery key is replaced by.
pub const RECOVERY_KEY_MARK: &str = "<recovery-key>";

/// S with every recovery-key-shaped string replaced by
/// `RECOVERY_KEY_MARK`: Ubuntu Core's (eight groups of five digits joined
/// by '-', `crate::snapcore`) and systemd's, which GNOME OS's installer
/// enrolls (eight groups of eight modhex letters, `cbdefghijklnrtuv`,
/// joined by '-': systemd-cryptenroll --recovery-key;
/// docs/design/gnome-os.md).  It never reaches a plan, a dump or a bug
/// report.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_recovery_keys(s: &str) -> Cow<'_, str> {
    // (group length, whether a byte belongs in a group)
    const SHAPES: [(usize, fn(u8) -> bool); 2] = [
        (5, |c| c.is_ascii_digit()),
        (8, |c| b"cbdefghijklnrtuv".contains(&c)),
    ];
    let b = s.as_bytes();
    let key_at = |i: usize| -> Option<usize> {
        SHAPES.iter().find_map(|&(g, ok)| {
            let len = 8 * g + 7;
            let w = b.get(i..i.checked_add(len)?)?;
            w.iter()
                .enumerate()
                .all(|(k, &c)| if k % (g + 1) == g { c == b'-' } else { ok(c) })
                .then_some(len)
        })
    };
    if !(0..b.len()).any(|i| key_at(i).is_some()) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if let Some(len) = key_at(i) {
            out.push_str(RECOVERY_KEY_MARK);
            i += len;
        } else {
            let c = s[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    Cow::Owned(out)
}

/// What a secret's value is replaced by (a `password=` item's and the
/// like: `scrub_passwords`).
pub const PASSWORD_MARK: &str = "<password>";

/// What a network mount's whole options field is replaced by
/// (`scrub_mount_lines`, `scrub_value`, `Redactor::value`).
pub const MOUNT_OPTIONS_MARK: &str = "<mount-options>";

/// The keys whose values are hidden, as `KEY=VALUE` and as a long
/// option's `--KEY VALUE`: lilo.conf's `password=`, CIFS's `pass=`,
/// `password2=` and `pass2=`, Ceph's `secret=` (audit r2bugreport-3),
/// ncpfs's `passwd=`, ecryptfs's `passphrase_passwd=` (`passwd` after
/// `_`), and any `--passphrase=`.  The longer of two that start alike
/// first.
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

/// Where a secret's value ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Values {
    /// Free text: `"VALUE"`, `'VALUE'`, `\"VALUE\"`, `'\''VALUE'\''`, the
    /// rest of a JSON string that starts with the item, or a word: to white
    /// space, or to a quote or backslash that ends it (`text_value_end`); in
    /// a list of options (the key after a `,`) to its `,` too.
    Text,
    /// As `Text`, and S is one item (a JSON string of boot.lilo's options,
    /// `password=my pass phrase`), whose value at its start runs to its end.
    Whole,
    /// S is a mount's options field (fstab's fourth, mountinfo's): a value
    /// runs to a `,` or white space, quotes and backslashes and all; `,,`
    /// (mount.cifs's escaped comma) is in it.
    MountOptions,
}

/// S with every secret hidden, for anything bko-holt shows or logs: load's
/// standard output and error, its text plan, every `--json` document and
/// event, load.log (which the restored system keeps as /var/log/bko-holt),
/// and every text of a bug report (`Redactor`).  One rule for all of them:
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
    let m = scrub_mount_lines(s);
    let u = crate::load::plan::text_repo_redacted(&m);
    let logins = scrub_logins(&u);
    let k = scrub_keys(&logins, mode);
    if matches!(
        (&m, &u, &logins, &k),
        (
            Cow::Borrowed(_),
            Cow::Borrowed(_),
            Cow::Borrowed(_),
            Cow::Borrowed(_)
        )
    ) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(k.into_owned())
}

/// S with the password as `PASSWORD_MARK` in the two logins that are no
/// URL's: an iSCSI root's on a kernel command line,
/// `netroot=iscsi:USER:PASS[:USER:PASS]@SERVER:...`, in quotes or not, and
/// fstab's `curlftpfs#USER:PASS@HOST`.
fn scrub_logins(s: &str) -> Cow<'_, str> {
    const BEFORE: [&str; 5] = [
        "root=iscsi:",
        "root=\"iscsi:",
        "root='iscsi:",
        "root=\\\"iscsi:",
        "curlftpfs#",
    ];
    let mut starts: Vec<usize> = BEFORE
        .iter()
        .flat_map(|pre| s.match_indices(pre).map(|(i, _)| i + pre.len()))
        .collect();
    starts.sort_unstable();
    let mut out = String::new();
    let mut copied = 0;
    for st in starts {
        // curlftpfs's as a URL's: to the folder (`curlftpfs#ftp://...` is
        // one, hidden already).
        let share = s[..st].ends_with('#');
        let word = s[st..]
            .split(|c: char| c.is_whitespace() || c == '"' || share && c == '/')
            .next()
            .unwrap_or("");
        let Some((login, _)) = word.rsplit_once('@') else {
            continue;
        };
        if let (true, Some((user, pass))) = (st >= copied, login.split_once(':')) {
            if !pass.is_empty() {
                out.push_str(&s[copied..=st + user.len()]);
                out.push_str(PASSWORD_MARK);
                copied = st + login.len();
            }
        }
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    Cow::Owned(out)
}

/// V with every secret hidden, for a JSON document load prints or logs
/// (`load::jsonout::line`): each string as `scrub_passwords` hides it (a
/// string that is one item, `password=my pass phrase`, to its end); a
/// mount's options fields (`mount_entry`) as `scrub_mount_lines` hides a
/// line's; a member named by a key (`"password": "..."`) as
/// `PASSWORD_MARK`.  Object keys stay.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_value(v: &Value) -> Value {
    match v {
        Value::Str(s) => Value::Str(scrub_secrets_as(s, Values::Whole).into_owned()),
        Value::Arr(a) => Value::Arr(a.iter().map(scrub_value).collect()),
        Value::Obj(kv) => {
            let mount = mount_entry(kv);
            Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        let x = match (mount, x) {
                            (Some(net), Value::Str(s))
                                if MOUNT_OPTION_KEYS.contains(&k.as_str()) =>
                            {
                                Value::Str(if net {
                                    MOUNT_OPTIONS_MARK.to_string()
                                } else {
                                    scrub_keys(s, Values::MountOptions).into_owned()
                                })
                            }
                            (_, Value::Str(s)) if is_secret_key(k) && !s.is_empty() => {
                                Value::Str(PASSWORD_MARK.to_string())
                            }
                            _ => scrub_value(x),
                        };
                        (k.clone(), x)
                    })
                    .collect(),
            )
        }
        other => other.clone(),
    }
}

/// Whether K, a JSON member's name, is a secret's (`KEYS`, any case).
pub(super) fn is_secret_key(k: &str) -> bool {
    KEYS.iter().any(|x| k.eq_ignore_ascii_case(x))
}

/// The keys of a mount's options fields: fstab's and mountinfo's
/// `options`, mountinfo's `super_options`.
pub(super) const MOUNT_OPTION_KEYS: [&str; 2] = ["options", "super_options"];

/// Whether the object KV is a mount, and then whether a network one
/// (`is_network_mount`): an fstab line (`type` with `spec` or `file`) or a
/// mountinfo one (`fstype`).
pub(super) fn mount_entry(kv: &[(String, Value)]) -> Option<bool> {
    let get = |k: &str| {
        kv.iter()
            .find(|(x, _)| x == k)
            .and_then(|(_, v)| v.as_str())
    };
    let has = |k: &str| kv.iter().any(|(x, _)| x == k);
    let fstype = get("fstype").or_else(|| get("type").filter(|_| has("spec") || has("file")))?;
    let source = get("source").or_else(|| get("spec")).unwrap_or("");
    Some(is_network_mount(fstype, source))
}

/// The length of the shortest key (`pass`, `user`).
const SHORTEST: usize = 4;

/// S with the value of every item `scrub_passwords` names (`KEYS`,
/// `COLON_KEYS`, `USER_KEYS`) replaced by `PASSWORD_MARK`, values ended as
/// MODE says.  Not mount lines nor URLs (`scrub_secrets_as`).
pub(super) fn scrub_keys(s: &str, mode: Values) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    for (_, a, e) in items(s, mode) {
        out.push_str(&s[copied..a]);
        out.push_str(PASSWORD_MARK);
        copied = e;
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    Cow::Owned(out)
}

/// Where in TEXT those items are: each one's key, and its value's start and
/// end.
fn items(text: &str, mode: Values) -> Vec<(usize, usize, usize)> {
    let b = text.as_bytes();
    let mut all = Vec::new();
    if b.len() <= SHORTEST || !has_key(b) {
        return all;
    }
    let mut i = 0;
    while i + SHORTEST < b.len() {
        // Every key starts with p, s or u (a quick test).
        let first = matches!(b[i].to_ascii_lowercase(), b'p' | b's' | b'u');
        let Some((a, e)) = (first && key_starts(b, i))
            .then(|| item_at(b, i, mode))
            .flatten()
        else {
            i += 1;
            continue;
        };
        if b[a..].starts_with(PASSWORD_MARK.as_bytes()) {
            // Hidden already (a mount's options field, before the text it
            // is in: `scrub_mount_lines`; a second pass).
            i = a + PASSWORD_MARK.len();
        } else if e > a {
            all.push((i, a, e));
            i = e;
        } else {
            i = a.max(i + 1);
        }
    }
    all
}

/// SPANS of S, each what may be a repository's password: one with an item's
/// key in it goes on to the end of that one's value, of which `scrub_keys`
/// finds nothing without its key (`https://h:80x/?pass=a@b` would show the
/// `b`).  Not for a key that is a part of the password (`zelda:a&pass=b@h`):
/// no `/`, `?` or `,` is before it, nor, in a TEXT, a space, by which a span
/// may be more than a password.  Nor for one in the spans HIDDEN, which an
/// archiver reads as a password whatever is in them.
pub(crate) fn with_items(
    s: &str,
    hidden: &[(usize, usize)],
    spans: &mut [(usize, usize)],
    text: bool,
) {
    if spans.is_empty() || !has_key(s.as_bytes()) {
        return;
    }
    let mut left = s.to_string();
    for &(from, to) in hidden {
        left.replace_range(from..to, &"x".repeat(to - from));
    }
    let apart = |c: char| c == '/' || c == '?' || text && c.is_whitespace();
    for (key, _, end) in items(&left, Values::Text) {
        for (from, to) in spans.iter_mut() {
            if (*from..*to).contains(&key)
                && (s[*from..key].contains(apart) || s[..key].ends_with(','))
            {
                *to = end.max(*to);
            }
        }
    }
}

/// Whether a key may start at I in B: not inside a word or a path; after
/// `_`, after `--` (not `-` alone), after a JSON string's `\n`, `\t` and
/// `\r`, and after dracut's `rd.iscsi.`, `rd.iscsi.in.` and `cifs` it may.
fn key_starts(b: &[u8], i: usize) -> bool {
    let Some(&p) = i.checked_sub(1).and_then(|j| b.get(j)) else {
        return true;
    };
    let at = |j: usize| i.checked_sub(j).and_then(|k| b.get(k)).copied();
    match p {
        b'_' => true,
        b'-' => at(2) == Some(b'-'),
        b'n' | b't' | b'r' => at(2) == Some(b'\\'),
        b'.' => b[..i].ends_with(b"rd.iscsi.") || b[..i].ends_with(b"rd.iscsi.in."),
        b's' => b[..i].ends_with(b"cifs") && at(5).is_none_or(|c| !c.is_ascii_alphanumeric()),
        c => !(c.is_ascii_alphanumeric() || c == b'.' || c == b'/'),
    }
}

fn blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn skip_blanks(b: &[u8], mut j: usize) -> usize {
    while b.get(j).copied().is_some_and(blank) {
        j += 1;
    }
    j
}

/// The key of KEYS at I in B (any case): where it ends, for each one that
/// is there (`password` and `pass` both are at `password=`).
fn keys_at<'k>(b: &'k [u8], i: usize, keys: &'k [&str]) -> impl Iterator<Item = usize> + 'k {
    keys.iter().filter_map(move |k| {
        let e = i + k.len();
        b.get(i..e)?.eq_ignore_ascii_case(k.as_bytes()).then_some(e)
    })
}

/// The span of the value to hide of the item whose key starts at I, when
/// there is one there: (start, end); the start of `PASSWORD_MARK` when it
/// is hidden already.
fn item_at(b: &[u8], i: usize, mode: Values) -> Option<(usize, usize)> {
    // KEY=VALUE
    for k in keys_at(b, i, KEYS) {
        let j = skip_blanks(b, k);
        if b.get(j) == Some(&b'=') {
            return eq_value(b, i, skip_blanks(b, j + 1), mode);
        }
    }
    // --KEY VALUE
    if i >= 2 && &b[i - 2..i] == b"--" {
        if let Some(v) = keys_at(b, i, KEYS).find_map(|k| option_value(b, k)) {
            return Some(v);
        }
    }
    // USER%PASS, USER:PASS in a list of options.
    if let Some(v) = keys_at(b, i, USER_KEYS)
        .find(|&k| b.get(k) == Some(&b'='))
        .and_then(|k| user_value(b, i, k + 1, mode))
    {
        return Some(v);
    }
    // KEY: VALUE
    keys_at(b, i, COLON_KEYS).find_map(|k| colon_value(b, i, k))
}

/// How long the `'` in a shell's `'...'` is that S begins with
/// (`load::shell_quote`'s `'\''`, in a JSON string with its `\` twice).
fn quote_in_quotes(s: &[u8]) -> Option<usize> {
    let slashes = s
        .strip_prefix(b"'")?
        .iter()
        .take_while(|&&c| c == b'\\')
        .count();
    (slashes > 0 && s[slashes + 1..].starts_with(b"''")).then_some(slashes + 3)
}

/// The span of a `KEY=VALUE` item's value, which starts at V (its key at
/// I), as MODE ends it.
fn eq_value(b: &[u8], i: usize, v: usize, mode: Values) -> Option<(usize, usize)> {
    let rest = &b[v..];
    if rest.starts_with(PASSWORD_MARK.as_bytes()) {
        return Some((v, v + PASSWORD_MARK.len()));
    }
    let find = |from: usize, end: &dyn Fn(&[u8]) -> bool| {
        (from..=rest.len())
            .find(|&k| k == rest.len() || end(&rest[k..]))
            .unwrap_or(rest.len())
    };
    let (a, e) = if mode == Values::MountOptions {
        (0, mount_value_end(rest))
    } else if mode == Values::Whole && i == 0 {
        (0, rest.len())
    } else if i > 0 && b[i - 1] == b'"' {
        // A JSON string that starts with the item: to its end.
        (0, json_string_end(rest))
    } else if rest.starts_with(b"\\\"") {
        (2, find(2, &|r| r.starts_with(b"\\\"")))
    } else if rest.first() == Some(&b'"') {
        // Not a JSON string's end ("password=" then `,` `}` `]` `:`).
        if rest.get(1).is_none_or(|c| b",}]:".contains(c)) {
            return None;
        }
        (1, find(1, &|r| r[0] == b'"' || r[0] == b'\n'))
    } else if let Some(n) = quote_in_quotes(rest) {
        (
            n,
            find(n, &|r| r[0] == b'\n' || quote_in_quotes(r).is_some()),
        )
    } else if rest.first() == Some(&b'\'') {
        (1, quoted_end(rest, b'\'')?)
    } else {
        let list = i > 0 && b[i - 1] == b',';
        (0, text_value_end(rest, list))
    };
    Some((v + a, v + e))
}

/// The span of a `--KEY VALUE` option's value, its key ending at K: after
/// blanks, or after `", "` (the next string of an argument list, JSON's or
/// Rust's `{:?}`).  Not a value that starts with `-` (another option).
fn option_value(b: &[u8], k: usize) -> Option<(usize, usize)> {
    if b.get(k).copied().is_some_and(blank) {
        let v = skip_blanks(b, k);
        let rest = &b[v..];
        let c = *rest.first()?;
        if c == b'-' || c.is_ascii_whitespace() {
            return None;
        }
        if rest.starts_with(PASSWORD_MARK.as_bytes()) {
            return Some((v, v + PASSWORD_MARK.len()));
        }
        if c == b'"' || c == b'\'' {
            return Some((v + 1, v + quoted_end(rest, c)?));
        }
        return Some((v, v + text_value_end(rest, false)));
    }
    if b.get(k..)?.starts_with(b"\",") {
        let q = skip_blanks(b, k + 2);
        if b.get(q) != Some(&b'"') {
            return None;
        }
        let v = q + 1;
        return Some((v, v + json_string_end(&b[v..])));
    }
    None
}

/// The span of the password in a user name's value, which starts at V (its
/// key at I): the part after its `%` (mount.cifs) or `:` (curlftpfs), when
/// it is in a list of options (MODE is `MountOptions`, or a `,` is before
/// the key or after the value) and a user name is before it.
fn user_value(b: &[u8], i: usize, v: usize, mode: Values) -> Option<(usize, usize)> {
    let e = v + mount_value_end(&b[v..]);
    let list =
        mode == Values::MountOptions || (i > 0 && b[i - 1] == b',') || b.get(e) == Some(&b',');
    if !list {
        return None;
    }
    let p = v + b[v..e].iter().position(|&c| c == b'%' || c == b':')?;
    (p > v && p + 1 < e).then_some((p + 1, e))
}

/// The span of a `KEY: VALUE` item's value, its key at I ending at K: a
/// JSON member's string (`"KEY": "VALUE"`, or `\"KEY\": \"VALUE\"` inside
/// a JSON string), or, when only blanks, `#` or `-` are before the key on
/// its line, the rest of the line (`'VALUE'` or `"VALUE"`: inside the
/// quotes).  A blank must follow the `:` there (YAML's rule).
fn colon_value(b: &[u8], i: usize, k: usize) -> Option<(usize, usize)> {
    if i >= 1 && b[i - 1] == b'"' {
        let close: &[u8] = if i >= 2 && b[i - 2] == b'\\' {
            b"\\\""
        } else {
            b"\""
        };
        if !b.get(k..)?.starts_with(close) {
            return None;
        }
        let j = skip_blanks(b, k + close.len());
        if b.get(j) != Some(&b':') {
            return None;
        }
        let j = skip_blanks(b, j + 1);
        if !b.get(j..)?.starts_with(close) {
            return None;
        }
        let v = j + close.len();
        let rest = &b[v..];
        let e = if close.len() == 2 {
            (0..=rest.len())
                .find(|&x| x == rest.len() || rest[x..].starts_with(b"\\\""))
                .unwrap_or(rest.len())
        } else {
            json_string_end(rest)
        };
        return Some((v, v + e));
    }
    let line = b[..i]
        .iter()
        .rposition(|&c| c == b'\n')
        .map_or(0, |p| p + 1);
    if !b[line..i]
        .iter()
        .all(|&c| matches!(c, b' ' | b'\t' | b'#' | b'-'))
    {
        return None;
    }
    let j = skip_blanks(b, k);
    if b.get(j) != Some(&b':') || !b.get(j + 1).copied().is_some_and(blank) {
        return None;
    }
    let v = skip_blanks(b, j + 1);
    let rest = &b[v..];
    let c = *rest.first()?;
    if c == b'"' || c == b'\'' {
        return Some((v + 1, v + quoted_end(rest, c)?));
    }
    let mut e = rest
        .iter()
        .position(|&c| c == b'\n' || c == b'\r')
        .unwrap_or(rest.len());
    while e > 0 && blank(rest[e - 1]) {
        e -= 1;
    }
    Some((v, v + e))
}

/// Where the JSON string whose text starts REST ends (its closing `"`, or
/// REST's end).
fn json_string_end(rest: &[u8]) -> usize {
    let mut k = 0;
    while k < rest.len() && rest[k] != b'"' {
        k += if rest[k] == b'\\' { 2 } else { 1 };
    }
    k.min(rest.len())
}

/// Where the quoted text that REST starts with (its first byte, Q) ends:
/// at the next Q on its line.  None when there is none, or when a blank or
/// the line's end is right after the opening Q (`'password='` then
/// `' ...'`: no value).
fn quoted_end(rest: &[u8], q: u8) -> Option<usize> {
    if rest.get(1).is_none_or(u8::is_ascii_whitespace) {
        return None;
    }
    let e = 1 + rest[1..].iter().position(|&c| c == q || c == b'\n')?;
    (rest[e] == q).then_some(e)
}

/// Where a word's value at the start of REST ends, in free text: at white
/// space; in a list of options (LIST) at a `,` that isn't `,,`; at a run of
/// quotes and backslashes that ends the word (white space, the end, or one
/// of `,;:)]}>|&<` after it: `sh -c '... --password=x'`, a JSON string's
/// `"`), or at a backslash that begins a JSON string's `\n`, `\r` or `\t`.
/// A quote inside the word (`password=Ab'cd`, `pass=a\"b c` inside a JSON
/// string) is in the value.
fn text_value_end(rest: &[u8], list: bool) -> usize {
    let quote = |c: u8| matches!(c, b'"' | b'\'' | b'\\');
    let mut k = 0;
    while k < rest.len() {
        let c = rest[k];
        if c.is_ascii_whitespace() {
            break;
        }
        if list && c == b',' {
            if rest.get(k + 1) != Some(&b',') {
                break;
            }
            k += 2;
            continue;
        }
        if quote(c) {
            if c == b'\\' && rest.get(k + 1).is_some_and(|n| b"nrt".contains(n)) {
                break;
            }
            let mut r = k;
            while r < rest.len() && quote(rest[r]) {
                r += 1;
            }
            if r == rest.len() || rest[r].is_ascii_whitespace() || b",;:)]}>|&<".contains(&rest[r])
            {
                break;
            }
            k = r;
            continue;
        }
        k += 1;
    }
    k
}

/// Whether B holds one of the keys, in any case (a quick test).
fn has_key(b: &[u8]) -> bool {
    has_any(b, KEYS) || has_any(b, USER_KEYS)
}

/// Whether B holds one of WORDS (lower case), in any case.
fn has_any(b: &[u8], words: &[&str]) -> bool {
    b.iter().enumerate().any(|(i, c)| {
        let c = c.to_ascii_lowercase();
        words.iter().any(|w| {
            w.as_bytes()[0] == c
                && b.get(i..i + w.len())
                    .is_some_and(|x| x.eq_ignore_ascii_case(w.as_bytes()))
        })
    })
}

/// What a line must hold for `mount_option_fields` to find anything in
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

/// Where a mount option's value at the start of REST ends: at a `,` that
/// isn't `,,` (mount.cifs's escaped comma), or white space.
fn mount_value_end(rest: &[u8]) -> usize {
    let mut k = 0;
    while k < rest.len() && !rest[k].is_ascii_whitespace() {
        if rest[k] == b',' {
            if rest.get(k + 1) != Some(&b',') {
                break;
            }
            k += 1;
        }
        k += 1;
    }
    k.min(rest.len())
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

/// Whether a mount of type FSTYPE from SOURCE is a `NETWORK_FS` one: the
/// type itself, a FUSE subtype of it (`fuse.sshfs`, `fuse.ceph-fuse`), or
/// a FUSE mount whose source names it (fstab's old `sshfs#user@host:/`).
pub(super) fn is_network_mount(fstype: &str, source: &str) -> bool {
    let net = |t: &str| {
        let b = t.as_bytes();
        let b = match b.len().checked_sub(5) {
            Some(n) if b[n..].eq_ignore_ascii_case(b"-fuse") => &b[..n],
            _ => b,
        };
        NETWORK_FS
            .iter()
            .any(|f| b.eq_ignore_ascii_case(f.as_bytes()))
    };
    let fuse = |t: &str| t.eq_ignore_ascii_case("fuse") || t.eq_ignore_ascii_case("fuseblk");
    match fstype.split_once('.') {
        Some((f, sub)) if fuse(f) => net(sub),
        _ if fuse(fstype) => source.split_once('#').is_some_and(|(p, _)| net(p)),
        _ => net(fstype),
    }
}

/// S with the options fields of every mount's line hidden: a network
/// mount's (`is_network_mount`) replaced by `MOUNT_OPTIONS_MARK` whole,
/// another's scrubbed as mount options (`Values::MountOptions`).  A
/// mount's line (`mount_option_fields`) is an fstab, /proc/mounts or
/// findmnt one (a commented-out one, one with a comment after it), a
/// mountinfo one (its mount options and its super options), mount(8)'s
/// `SRC on DIR type TYPE (OPTS)`, or a mount command's (`mount -t cifs -o
/// OPTS`, `mount.cifs ... -o OPTS`, `sshfs ... -o OPTS`); on a line that
/// names a network filesystem as a word of its own, any word that is a
/// list of options (`a=b,c`).  The other fields, and the line's spacing,
/// stay.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(crate) fn scrub_mount_lines(s: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    for line in s.split_inclusive('\n') {
        if !has_any(line.as_bytes(), MOUNT_LINE_WORDS) {
            at += line.len();
            continue;
        }
        for (a, e, net) in mount_option_fields(line) {
            let field = &line[a..e];
            let to = if net {
                Cow::Borrowed(MOUNT_OPTIONS_MARK)
            } else {
                scrub_keys(field, Values::MountOptions)
            };
            if to != field {
                out.push_str(&s[copied..at + a]);
                out.push_str(&to);
                copied = at + e;
            }
        }
        at += line.len();
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    Cow::Owned(out)
}

/// The byte spans of LINE's options fields, in order, each with whether it
/// is a network mount's, when LINE is a mount's (`scrub_mount_lines`).
fn mount_option_fields(line: &str) -> Vec<(usize, usize, bool)> {
    let b = line.as_bytes();
    if !b.contains(&b'=') && !b.contains(&b',') {
        return Vec::new();
    }
    let mut f: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let a = i;
        while i < b.len() && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        f.push((a, i));
    }
    // A commented-out line: its fields after the `#`s.
    if let Some(&(a, e)) = f.first() {
        let hashes = line[a..e].bytes().take_while(|&c| c == b'#').count();
        if hashes == e - a {
            f.remove(0);
        } else {
            f[0].0 += hashes;
        }
    }
    let w = |f: &[(usize, usize)], k: usize| f.get(k).map_or("", |&(a, e)| &line[a..e]);
    let num = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    // fstab, /proc/mounts, findmnt's TARGET SOURCE FSTYPE OPTIONS: SPEC
    // FILE TYPE OPTIONS [FREQ [PASSNO]] [# COMMENT]; a path among the first
    // two, no option among the first three (not `mount -t cifs //n/s`).
    let mut g = f.clone();
    if let Some(c) = (4..g.len()).find(|&k| w(&g, k).starts_with('#')) {
        g.truncate(c);
    }
    let wg = |k: usize| w(&g, k);
    if (4..=6).contains(&g.len())
        && (4..g.len()).all(|k| num(wg(k)))
        && (0..3).all(|k| !wg(k).starts_with('-'))
        && (wg(0).starts_with('/') || wg(1).starts_with('/') || matches!(wg(1), "none" | "swap"))
    {
        return vec![(g[3].0, g[3].1, is_network_mount(wg(2), wg(0)))];
    }
    let wf = |k: usize| w(&f, k);
    // mount(8): SRC on DIR type TYPE (OPTS).
    if f.len() == 6 && wf(1) == "on" && wf(3) == "type" && wf(5).starts_with('(') {
        return vec![(f[5].0, f[5].1, is_network_mount(wf(4), wf(0)))];
    }
    // mountinfo: ID PARENT MAJ:MIN ROOT DIR OPTIONS [TAG...] - TYPE SOURCE SUPER.
    if num(wf(0)) && num(wf(1)) && wf(2).contains(':') {
        if let Some(d) = (6..f.len()).find(|&k| wf(k) == "-") {
            if d + 3 < f.len() {
                let net = is_network_mount(wf(d + 1), wf(d + 2));
                return vec![(f[5].0, f[5].1, net), (f[d + 3].0, f[d + 3].1, net)];
            }
        }
    }
    let cmd = mount_command_fields(line, &f);
    if !cmd.is_empty() {
        return cmd;
    }
    // A line that names a network filesystem as a word (findmnt with more
    // columns, a message): its lists of options, whole.
    let word = |(a, e): (usize, usize), lead: &[u8], tail: &[u8]| trim_span(b, a, e, lead, tail);
    let named = f.iter().any(|&s| {
        let (a, e) = word(s, b"'\"([,;:", b"'\")],;:");
        is_network_mount(&line[a..e], "")
    });
    if !named {
        return Vec::new();
    }
    f.iter()
        .map(|&s| word(s, b"'\"(", b"'\");"))
        .filter(|&(a, e)| {
            let t = &line[a..e];
            t.contains('=')
                && t.contains(',')
                && !t.starts_with('/')
                && !t.contains("://")
                && !t.bytes().any(|c| b"\"{}[]".contains(&c))
        })
        .map(|(a, e)| (a, e, true))
        .collect()
}

/// (A, E) without the bytes of LEAD at its start and of TAIL at its end.
fn trim_span(b: &[u8], mut a: usize, mut e: usize, lead: &[u8], tail: &[u8]) -> (usize, usize) {
    while a < e && lead.contains(&b[a]) {
        a += 1;
    }
    while e > a && tail.contains(&b[e - 1]) {
        e -= 1;
    }
    (a, e)
}

/// The options fields of the mount commands in LINE (its fields F), each
/// with whether it is a network mount's: `mount`, `mount.TYPE`, or a
/// `NETWORK_FS` command (`sshfs`, `curlftpfs`, `ceph-fuse`), then up to a
/// `;`, `&&`, `||` or `|`: `-t TYPE` (`-tTYPE`, `--types[=]TYPE`), `-o OPTS`
/// (`-oOPTS`, `--options[=]OPTS`), and the first other word, the source.
/// Without a type, a source `//HOST/SHARE` is CIFS's.  A word's quotes
/// and brackets (an argument list's `"-o",`) aren't in it; an options word
/// with a `"` in it is left to the key rules.
fn mount_command_fields(line: &str, f: &[(usize, usize)]) -> Vec<(usize, usize, bool)> {
    let b = line.as_bytes();
    let span = |k: usize| trim_span(b, f[k].0, f[k].1, b"'\"([", b"'\")],;");
    let word = |k: usize| {
        let (a, e) = span(k);
        &line[a..e]
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < f.len() {
        let name = word(k).rsplit('/').next().unwrap_or("");
        let mut fstype = if name == "mount" {
            None
        } else if let Some(t) = name.strip_prefix("mount.") {
            Some(t.to_string())
        } else if is_network_mount(name, "") {
            Some(name.to_string())
        } else {
            k += 1;
            continue;
        };
        let mut opts: Vec<(usize, usize)> = Vec::new();
        let mut source: Option<&str> = None;
        let mut j = k + 1;
        while j < f.len() {
            let raw = &line[f[j].0..f[j].1];
            if matches!(raw, ";" | "&&" | "||" | "|") {
                break;
            }
            let w = word(j);
            let (a, e) = span(j);
            let next = (j + 1 < f.len()).then(|| span(j + 1));
            let mut step = 1;
            if matches!(w, "-t" | "--types") {
                if let Some((x, y)) = next {
                    fstype = Some(line[x..y].to_string());
                    step = 2;
                }
            } else if let Some(t) = w.strip_prefix("--types=").or_else(|| {
                w.strip_prefix("-t")
                    .filter(|t| !t.is_empty() && !w.starts_with("--"))
            }) {
                fstype = Some(t.to_string());
            } else if matches!(w, "-o" | "--options") {
                if let Some(n) = next {
                    opts.push(n);
                    step = 2;
                }
            } else if let Some(o) = w.strip_prefix("--options=") {
                opts.push((e - o.len(), e));
            } else if w.starts_with("-o") && !w.starts_with("--") {
                opts.push((a + 2, e));
            } else if !w.starts_with('-') && source.is_none() {
                source = Some(w);
            }
            j += step;
            if raw.ends_with(';') {
                break;
            }
        }
        let net = match &fstype {
            Some(t) => is_network_mount(t, source.unwrap_or("")),
            None => source.is_some_and(|s| s.starts_with("//")),
        };
        out.extend(
            opts.into_iter()
                .filter(|&(a, e)| a < e && !line[a..e].contains('"'))
                .map(|(a, e)| (a, e, net)),
        );
        k = j.max(k + 1);
    }
    out
}

pub(super) fn contains_word(hay: &str, w: &str) -> bool {
    let (h, n) = (hay.as_bytes(), w.as_bytes());
    if n.is_empty() || n.len() > h.len() {
        return false;
    }
    (0..=h.len() - n.len()).any(|i| {
        &h[i..i + n.len()] == n
            && (i == 0 || !is_alnum(h[i - 1]))
            && h.get(i + n.len()).is_none_or(|&c| !is_alnum(c))
    })
}
