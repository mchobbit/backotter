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

/// What a network mount's whole options field is replaced by in a bug
/// report (`scrub_mount_lines`, `Redactor::value`).
pub const MOUNT_OPTIONS_MARK: &str = "<mount-options>";

/// The keys whose values `scrub_passwords` hides: load's own output and
/// log (lilo.conf's `password=`).
const LOAD_KEYS: &[&str] = &["password"];

/// The keys whose values a bug report hides (`Redactor`): also CIFS's
/// `pass=`, `password2=` and `pass2=`, and Ceph's `secret=` (audit
/// r2bugreport-3).  The longer of two that start alike first.
const REPORT_KEYS: &[&str] = &["password2", "password", "pass2", "pass", "secret"];

/// Where `scrub_passwords_as` ends an item's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Values {
    /// Free text: `"VALUE"`, `\"VALUE\"`, the rest of a JSON string that
    /// starts with the item, or a word (to a space, a quote or a
    /// backslash).
    Text,
    /// As `Text`, and S is one item (a JSON string of boot.lilo's options,
    /// `password=my pass phrase`), whose value at its start runs to its end.
    Whole,
    /// S is a mount's options field (fstab's fourth, mountinfo's): a value
    /// runs to a `,` or white space, quotes and backslashes and all; `,,`
    /// (mount.cifs's escaped comma) is in it.
    MountOptions,
}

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
/// A bug report hides more keys, and more of a mount option's value
/// (`scrub_report_passwords`).
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_passwords(s: &str) -> std::borrow::Cow<'_, str> {
    scrub_passwords_as(s, Values::Text, LOAD_KEYS)
}

/// `scrub_passwords` for a bug report (`Redactor`): the keys `password`,
/// `password2`, `pass`, `pass2` and `secret`, values ended as MODE says.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(super) fn scrub_report_passwords(s: &str, mode: Values) -> std::borrow::Cow<'_, str> {
    scrub_passwords_as(s, mode, REPORT_KEYS)
}

fn scrub_passwords_as<'a>(s: &'a str, mode: Values, keys: &[&str]) -> std::borrow::Cow<'a, str> {
    let b = s.as_bytes();
    let shortest = keys.iter().map(|k| k.len()).min().unwrap_or(0);
    if shortest == 0 || b.len() <= shortest || !has_key(b, keys) {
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
    // The key at I, its blanks and `=`: where its value starts.
    let item = |i: usize| -> Option<usize> {
        if !starts(i) {
            return None;
        }
        keys.iter().find_map(|k| {
            let mut j = i + k.len();
            if !b.get(i..j)?.eq_ignore_ascii_case(k.as_bytes()) {
                return None;
            }
            while b.get(j).copied().is_some_and(blank) {
                j += 1;
            }
            (b.get(j) == Some(&b'=')).then_some(j + 1)
        })
    };
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i + shortest < b.len() {
        let Some(mut j) = item(i) else {
            i += 1;
            continue;
        };
        while b.get(j).copied().is_some_and(blank) {
            j += 1;
        }
        let rest = &b[j..];
        // A value scrubbed already (a mount's options field, before the
        // text it is in: `scrub_mount_lines`).
        if rest.starts_with(PASSWORD_MARK.as_bytes()) {
            i = j + PASSWORD_MARK.len();
            continue;
        }
        let find = |from: usize, end: &dyn Fn(&[u8]) -> bool| {
            (from..=rest.len())
                .find(|&k| k == rest.len() || end(&rest[k..]))
                .unwrap_or(rest.len())
        };
        let span = if mode == Values::MountOptions {
            Some((0, mount_value_end(rest)))
        } else if mode == Values::Whole && i == 0 {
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

/// Whether B holds one of KEYS, in any case.
fn has_key(b: &[u8], keys: &[&str]) -> bool {
    keys.iter().any(|k| {
        b.windows(k.len())
            .any(|w| w.eq_ignore_ascii_case(k.as_bytes()))
    })
}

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
/// or `IdentityFile`): a bug report has none of their options
/// (`scrub_mount_lines`; audit r2bugreport-3).
const NETWORK_FS: [&str; 6] = ["cifs", "smb3", "smbfs", "ceph", "davfs", "sshfs"];

/// Whether a mount of type FSTYPE from SOURCE is a `NETWORK_FS` one: the
/// type itself, a FUSE subtype of it (`fuse.sshfs`, `fuse.ceph-fuse`), or
/// a FUSE mount whose source names it (fstab's old `sshfs#user@host:/`).
pub(super) fn is_network_mount(fstype: &str, source: &str) -> bool {
    let net = |t: &str| {
        let t = t.to_ascii_lowercase();
        let t = t.strip_suffix("-fuse").unwrap_or(&t);
        NETWORK_FS.contains(&t)
    };
    let fuse = |t: &str| t.eq_ignore_ascii_case("fuse") || t.eq_ignore_ascii_case("fuseblk");
    match fstype.split_once('.') {
        Some((f, sub)) if fuse(f) => net(sub),
        _ if fuse(fstype) => source.split_once('#').is_some_and(|(p, _)| net(p)),
        _ => net(fstype),
    }
}

/// S with the options fields of every mount's line, for a bug report:
/// a network mount's (`is_network_mount`) replaced by
/// `MOUNT_OPTIONS_MARK` whole, another's scrubbed as mount options
/// (`Values::MountOptions`).  A mount's line is an fstab or /proc/mounts
/// one (four to six fields, the fifth and sixth numbers; a commented-out
/// one too), a mountinfo one (its mount options and its super options),
/// or mount(8)'s `SRC on DIR type TYPE (OPTS)`.  The other fields, and the
/// line's spacing, stay.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub(super) fn scrub_mount_lines(s: &str) -> std::borrow::Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    for line in s.split_inclusive('\n') {
        if let Some((fields, net)) = mount_option_fields(line) {
            for (a, e) in fields {
                let field = &line[a..e];
                let to = if net {
                    std::borrow::Cow::Borrowed(MOUNT_OPTIONS_MARK)
                } else {
                    scrub_report_passwords(field, Values::MountOptions)
                };
                if to != field {
                    out.push_str(&s[copied..at + a]);
                    out.push_str(&to);
                    copied = at + e;
                }
            }
        }
        at += line.len();
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    std::borrow::Cow::Owned(out)
}

/// The byte spans of LINE's options fields, in order, and whether it is a
/// network mount's, when LINE is a mount's (`scrub_mount_lines`).
fn mount_option_fields(line: &str) -> Option<(Vec<(usize, usize)>, bool)> {
    let b = line.as_bytes();
    if !b.contains(&b'=') && !b.contains(&b',') {
        return None;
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
    let w = |k: usize| f.get(k).map_or("", |&(a, e)| &line[a..e]);
    let num = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    // fstab, /proc/mounts: SPEC FILE TYPE OPTIONS [FREQ [PASSNO]].
    if (4..=6).contains(&f.len()) && (4..f.len()).all(|k| num(w(k))) {
        return Some((vec![f[3]], is_network_mount(w(2), w(0))));
    }
    // mount(8): SRC on DIR type TYPE (OPTS).
    if f.len() == 6 && w(1) == "on" && w(3) == "type" && w(5).starts_with('(') {
        return Some((vec![f[5]], is_network_mount(w(4), w(0))));
    }
    // mountinfo: ID PARENT MAJ:MIN ROOT DIR OPTIONS [TAG...] - TYPE SOURCE SUPER.
    if num(w(0)) && num(w(1)) && w(2).contains(':') {
        if let Some(d) = (6..f.len()).find(|&k| w(k) == "-") {
            if d + 3 < f.len() {
                return Some((vec![f[5], f[d + 3]], is_network_mount(w(d + 1), w(d + 2))));
            }
        }
    }
    None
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
