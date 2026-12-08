use super::spans::is_alnum;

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
pub fn scrub_recovery_keys(s: &str) -> std::borrow::Cow<'_, str> {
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
        return std::borrow::Cow::Borrowed(s);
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
    std::borrow::Cow::Owned(out)
}

/// What a `password=` item's value is replaced by.
pub const PASSWORD_MARK: &str = "<password>";

/// S with the value of every `password=VALUE` item replaced by
/// `PASSWORD_MARK`: lilo.conf's (global, or an image's), which the dump keeps
/// in boot.lilo's options for load to write the copy of lilo.conf lilo runs
/// on, and any other text's (`--password=`, `RESTIC_PASSWORD=`, a CIFS
/// mount's options).  It never reaches load's output, its log, a plan
/// document or a bug report (`RustAudit1` HD1-01); the dump keeps it, and
/// load writes it, as they are.  `password` in any case, as a word of its
/// own (or after `_` or `--`), spaces or tabs around the `=`; the value is
/// `"VALUE"`, `\"VALUE\"` (inside a JSON string), the rest of a JSON
/// string that starts with the item, or a word (to a space, a quote or a
/// backslash).  An empty value (lilo's `password=""`) is no password.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_passwords(s: &str) -> std::borrow::Cow<'_, str> {
    scrub_passwords_as(s, false)
}

/// `scrub_passwords`, with WHOLE: S is one item (a JSON string of boot.lilo's
/// options, `password=my pass phrase`), whose value at its start runs to
/// its end.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(super) fn scrub_passwords_as(s: &str, whole: bool) -> std::borrow::Cow<'_, str> {
    const KEY: &[u8] = b"password";
    let b = s.as_bytes();
    if b.len() <= KEY.len() || !b.windows(KEY.len()).any(|w| w.eq_ignore_ascii_case(KEY)) {
        return std::borrow::Cow::Borrowed(s);
    }
    // Where a key may start: not inside a word or a path; `\n` and `\t`
    // are a JSON string's escapes.
    let starts = |i: usize| {
        let Some(&p) = i.checked_sub(1).and_then(|j| b.get(j)) else {
            return true;
        };
        let at = |j: usize| i.checked_sub(j).and_then(|k| b.get(k)).copied();
        match p {
            b'_' => true,
            b'-' => at(2) == Some(b'-'),
            b'n' | b't' | b'r' => at(2) == Some(b'\\'),
            c => !(c.is_ascii_alphanumeric() || c == b'.' || c == b'/'),
        }
    };
    let blank = |c: u8| c == b' ' || c == b'\t';
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i + KEY.len() < b.len() {
        if !(b[i..i + KEY.len()].eq_ignore_ascii_case(KEY) && starts(i)) {
            i += 1;
            continue;
        }
        let mut j = i + KEY.len();
        while b.get(j).copied().is_some_and(blank) {
            j += 1;
        }
        if b.get(j) != Some(&b'=') {
            i += 1;
            continue;
        }
        j += 1;
        while b.get(j).copied().is_some_and(blank) {
            j += 1;
        }
        let rest = &b[j..];
        let find = |from: usize, end: &dyn Fn(&[u8]) -> bool| {
            (from..=rest.len())
                .find(|&k| k == rest.len() || end(&rest[k..]))
                .unwrap_or(rest.len())
        };
        let span = if whole && i == 0 {
            Some((0, rest.len()))
        } else if i > 0 && b[i - 1] == b'"' {
            // A JSON string that starts with the item: to its end.
            let mut k = 0;
            while k < rest.len() && rest[k] != b'"' {
                k += if rest[k] == b'\\' { 2 } else { 1 };
            }
            Some((0, k.min(rest.len())))
        } else if rest.starts_with(b"\\\"") {
            let e = find(2, &|r| r.starts_with(b"\\\""));
            Some((2, e))
        } else if rest.first() == Some(&b'"') {
            // Not a JSON string's end ("password=" then `,` `}` `]` `:`).
            if rest.get(1).is_none_or(|c| b",}]:".contains(c)) {
                None
            } else {
                Some((1, find(1, &|r| r[0] == b'"' || r[0] == b'\n')))
            }
        } else {
            Some((
                0,
                find(0, &|r| {
                    r[0].is_ascii_whitespace() || b"\"'\\".contains(&r[0])
                }),
            ))
        };
        match span.map(|(a, e)| (j + a, j + e)) {
            Some((a, e)) if e > a && &s[a..e] != PASSWORD_MARK => {
                out.push_str(&s[copied..a]);
                out.push_str(PASSWORD_MARK);
                copied = e;
                i = e;
            }
            _ => i = j.max(i + 1),
        }
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    std::borrow::Cow::Owned(out)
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
