use crate::json::Value;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use super::scrub::{
    MOUNT_OPTION_KEYS, MOUNT_OPTIONS_MARK, PASSWORD_MARK, Values, contains_word, is_secret_key,
    mount_entry, scrub_recovery_keys, scrub_secrets_as,
};
use super::spans::{hex_bytes, is_hex};
use super::tables::{is_b64_key, is_hex_blob_key};
use super::{Edge, Entry, Kind, Sub, kind_key};
use crate::bytes::{base64, hex, unbase64};
use crate::load::plan::text_repo_redacted;

/// Rewrites JSON and text with the pseudonyms that a `Sealer` chose for what a
/// `Collector` learned.
///
/// The `Sealer` fills the lists, `subs` and `bin` with the longest first, and
/// then calls `index`. Where two items of a list fit at the same place, the
/// first one wins; on the way back, the one with the longest pseudonym.
#[derive(Default, Debug)]
pub struct Redactor {
    /// The replacements in text.
    pub(super) subs: Vec<Sub>,
    /// (from, to, short): the replacements in blobs, `to` as long as `from`.
    /// The short ones (8 bytes or fewer) are only for blobs in hex, such as an
    /// EFI load option, and for a FAT boot sector's serial.
    pub(super) bin: Vec<(Vec<u8>, Vec<u8>, bool)>,
    /// (a name's form, its stand-in in blobs), from `Sealer::name_bin`. load
    /// writes a load option's data into its plan as text, so `unredact` maps
    /// these back too.
    pub(super) bin_text: Vec<(String, String)>,
    /// A `bin` pattern to (edge, wide), if it matches only where the edge fits,
    /// as its text sub does: a name's short forms (4 to 7 bytes), and forms
    /// that text has only after a prefix ("LABEL=abc",
    /// `Sealer::name_bin_after`). `wide`: the pattern is UTF-16LE, so its
    /// neighbours are UTF-16 code units.
    pub(super) bin_edges: HashMap<Vec<u8>, (Edge, bool)>,
    /// (number, pseudonym): the replacements of JSON numbers.
    pub(super) nums: Vec<(u64, u64)>,
    pub entries: Vec<Entry>,
    /// (kind, value, why it was kept)
    pub kept: Vec<(Kind, String, String)>,
    /// (kind, name, pseudonym): replaced as the whole value of one of the
    /// kind's keys (`kind_key`), and by `text_beside`.
    pub(super) whole_subs: Vec<(Kind, String, String)>,

    // The next five are what `index` makes of the lists above.
    /// First byte of `from` to the indices in `subs`.
    by_first: HashMap<u8, Vec<usize>>,
    /// First byte of `from` to the indices in `bin`.
    bin_first: HashMap<u8, Vec<usize>>,
    /// `whole_subs` by name.
    whole: HashMap<String, Vec<(Kind, String)>>,
    /// (pseudonym, original) for `unredact`, the longest pseudonym first.
    back: Vec<(String, String)>,
    /// First byte of the pseudonym to the indices in `back`.
    back_first: HashMap<u8, Vec<usize>>,

    /// The pseudonyms of report-bug's stripped strings (`Kind::Id` entries
    /// the summary counts on their own line).
    pub(super) stripped: Vec<String>,
}

impl Redactor {
    /// Makes the lookup tables, once the lists are full. No pattern may be
    /// empty, and no pseudonym that maps back: that panics.
    pub(super) fn index(&mut self) {
        // autorewritten
        self.by_first = by_first_byte(self.subs.iter().map(|sub| &sub.from));
        self.bin_first = by_first_byte(self.bin.iter().map(|(from, _, _)| from));

        self.whole.clear();
        for (kind, name, to) in &self.whole_subs {
            let known = self.whole.entry(name.clone()).or_default();
            known.push((*kind, to.clone()));
        }

        // A pseudonym that stands for several forms goes back to the first.
        let subs = self.subs.iter().filter(|sub| sub.maps_back);
        let subs = subs.map(|sub| (&sub.to, &sub.from));
        let wholes = self.whole_subs.iter().map(|(_, name, to)| (to, name));
        let stand_ins = self.bin_text.iter().map(|(form, to)| (to, form));
        let mut back = BTreeMap::new();
        for (to, from) in subs.chain(wholes).chain(stand_ins) {
            back.entry(to.clone()).or_insert_with(|| from.clone());
        }
        self.back = back.into_iter().collect();
        // host12 before host1.
        self.back.sort_by_key(|(to, _)| Reverse(to.len()));
        self.back_first = by_first_byte(self.back.iter().map(|(to, _)| to));
    }

    /// Whether there was nothing to redact.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The indices of `patterns` by first byte, in their order.
fn by_first_byte(patterns: impl Iterator<Item = impl AsRef<[u8]>>) -> HashMap<u8, Vec<usize>> {
    let mut indices: HashMap<u8, Vec<usize>> = HashMap::new();
    for (i, pattern) in patterns.enumerate() {
        indices.entry(pattern.as_ref()[0]).or_default().push(i);
    }
    indices
}

impl Redactor {
    /// `s` with every identifier replaced.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn text(&self, s: &str) -> String {
        self.text_as(s, false, Values::Text)
    }

    /// `text` of `s`, which load made of the original dump; `redacted` is what
    /// it made of the redacted copy.
    ///
    /// `text` replaces some names (short ones, and words the dump uses for
    /// itself) only where a key or a prefix says what they are. Here they are
    /// replaced as words too. But if `redacted` has the word, load says it of
    /// itself, and only what load writes before a serial and a hostname tells
    /// the name from it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn text_beside(&self, s: &str, redacted: &str) -> String {
        // autorewritten
        let mut out = self.text(s);
        let mut names: Vec<_> = self.whole_subs.iter().collect();
        // The longest first: another name may be a part of it.
        names.sort_by_key(|(_, name, _)| Reverse(name.len()));
        for (kind, name, to) in names {
            let before = match kind {
                _ if !contains_word(redacted, name) => "",
                Kind::Serial => "serial ",
                Kind::Hostname => "# Source: ",
                _ => continue,
            };
            out = replace_words(&out, &format!("{before}{name}"), &format!("{before}{to}"));
        }
        out
    }

    /// An object's key redacted: the topology's are text, and EFI variables'
    /// hold GUIDs. A name that is a word the dump uses as a key ("data") has no
    /// word sub, so "`data_offset`" stays; a string to strip can be such a word
    /// too, and `Sub::in_keys` keeps it out of here.
    fn key(&self, s: &str) -> String {
        self.text_as(s, true, Values::Text)
    }

    /// `s` with every secret hidden and every identifier replaced. `key`: `s`
    /// is an object's key. `mode` says where a password's value ends.
    fn text_as(&self, s: &str, key: bool, mode: Values) -> String {
        // autorewritten
        // Secrets are hidden by load's rules, --no-redact or not: recovery
        // keys, a network mount's options, passwords (pass=, secret= and the
        // like) and a URL's password (RustAudit1 HD1-01, audit r2bugreport-3,
        // P-7).
        let s = scrub_recovery_keys(s);
        let s = scrub_secrets_as(&s, mode);
        let b = s.as_bytes();
        let out = replace_hits(&s, |i| {
            let candidates = self.by_first.get(&b[i])?;
            let sub = candidates.iter().map(|&n| &self.subs[n]).find(|sub| {
                b[i..].starts_with(sub.from.as_bytes())
                    && (sub.in_keys || !key)
                    && sub.edge.fits(b, i, sub.from.len())
            })?;
            Some((&sub.from, &sub.to))
        });
        // A repository URL's password once more (ext-audit 006): what the
        // replacements put in can make one.
        text_repo_redacted(&out).into_owned()
    }

    /// Pseudonyms back to the originals: for checking, never for the bundle.
    pub fn unredact(&self, s: &str) -> String {
        let b = s.as_bytes();
        replace_hits(s, |i| {
            let candidates = self.back_first.get(&b[i])?;
            let mut known = candidates.iter().map(|&n| &self.back[n]);
            let (to, from) = known.find(|(to, _)| b[i..].starts_with(to.as_bytes()))?;
            Some((to, from))
        })
    }
}

/// `s` with every hit replaced, from left to right. `hit` gets a byte's index,
/// and gives the text it found there and what takes its place. What came in is
/// not looked at again.
fn replace_hits<'a>(s: &str, hit: impl Fn(usize) -> Option<(&'a str, &'a str)>) -> String {
    // autorewritten
    let mut out = String::with_capacity(s.len());
    let mut copied = 0;
    let mut i = 0;
    while i < s.len() {
        if let Some((from, to)) = hit(i) {
            out += &s[copied..i];
            out += to;
            i += from.len();
            copied = i;
        } else {
            i += 1;
        }
    }
    out + &s[copied..]
}

/// `s` with `to` for each `from` that is a word of its own.
fn replace_words(s: &str, from: &str, to: &str) -> String {
    // autorewritten
    let mut out = String::with_capacity(s.len());
    let mut copied = 0;
    for (i, _) in s.match_indices(from) {
        if Edge::Word.fits(s.as_bytes(), i, from.len()) {
            out += &s[copied..i];
            out += to;
            copied = i + from.len();
        }
    }
    out + &s[copied..]
}

impl Redactor {
    /// A redacted copy of a dump (or any JSON). A dump's `os` section
    /// (os-release) stays as it is, but for the kernel's strings (`os`): it
    /// identifies no one, and `load` checks it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn value(&self, v: &Value) -> Value {
        // autorewritten
        let Value::Obj(sections) = v else {
            return self.val(v, "");
        };
        let section = |k: &str, x: &Value| {
            if k == "os" {
                os(x, |s| self.text(s))
            } else {
                self.val(x, k)
            }
        };
        object(sections, |k| self.key(k), section)
    }

    /// `value` undone: for checking that nothing but identifiers changed.
    pub fn unredact_value(&self, v: &Value) -> Value {
        // autorewritten
        let Value::Obj(sections) = v else {
            return self.unval(v, "");
        };
        let section = |k: &str, x: &Value| {
            if k == "os" {
                os(x, |s| self.unredact(s))
            } else {
                self.unval(x, k)
            }
        };
        object(sections, |k| self.unredact(k), section)
    }

    /// `v`, which stands under `key`, redacted; an array's items stand under
    /// the array's key.
    fn val(&self, v: &Value, key: &str) -> Value {
        // autorewritten
        match v {
            // `Whole`: where a string is a password= item (boot.lilo's
            // options), its value is the rest of it, spaces and all.
            Value::Str(s) => Value::Str(
                map_blob(s, key, |b, short| self.bytes(b, short))
                    .unwrap_or_else(|| self.str_val(s, key, Values::Whole)),
            ),
            Value::UInt(n) => Value::UInt(self.num(*n)),
            Value::Int(n) if *n > 0 => Value::Int(self.num(n.cast_unsigned()).cast_signed()),
            Value::Arr(items) => Value::Arr(items.iter().map(|x| self.val(x, key)).collect()),
            Value::Obj(members) => {
                let network_mount = mount_entry(members);
                let member = |k: &str, x: &Value| self.member(x, k, network_mount);
                object(members, |k| self.key(k), member)
            }
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => v.clone(),
        }
    }

    /// `val` undone. What was hidden, a password or a mount's options, stays
    /// hidden.
    fn unval(&self, v: &Value, key: &str) -> Value {
        // autorewritten
        match v {
            Value::Str(s) => Value::Str(
                map_blob(s, key, |b, short| self.unbytes(b, short))
                    .unwrap_or_else(|| self.unredact(s)),
            ),
            Value::UInt(n) => Value::UInt(self.unnum(*n)),
            Value::Int(n) if *n > 0 => Value::Int(self.unnum(n.cast_unsigned()).cast_signed()),
            Value::Arr(items) => Value::Arr(items.iter().map(|x| self.unval(x, key)).collect()),
            Value::Obj(members) => object(members, |k| self.unredact(k), |k, x| self.unval(x, k)),
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => v.clone(),
        }
    }

    /// `val` of an object's member. In a mount (fstab's line, mountinfo's;
    /// `network_mount` is the object's `mount_entry`) a network one's options
    /// are left out whole, another's are scrubbed as mount options (audit
    /// r2bugreport-3).
    fn member(&self, v: &Value, key: &str, network_mount: Option<bool>) -> Value {
        // autorewritten
        let Value::Str(s) = v else {
            return self.val(v, key);
        };
        match network_mount {
            Some(network) if MOUNT_OPTION_KEYS.contains(&key) => Value::Str(if network {
                MOUNT_OPTIONS_MARK.to_string()
            } else {
                self.str_val(s, key, Values::MountOptions)
            }),
            // A secret that its key names: "password": "...".
            _ if is_secret_key(key) && !s.is_empty() => Value::Str(PASSWORD_MARK.to_string()),
            _ => self.val(v, key),
        }
    }

    /// The string `s` under `key`: its pseudonym as a whole value if it has one
    /// there, else its text redacted, a password's value ended as `mode` says.
    fn str_val(&self, s: &str, key: &str, mode: Values) -> String {
        let mut names = self.whole.get(s).into_iter().flatten();
        match names.find(|(kind, _)| kind_key(*kind, key)) {
            Some((_, to)) => to.clone(),
            None => self.text_as(s, false, mode),
        }
    }

    /// The pseudonym of the number `n`, or `n` if it has none. One that fits an
    /// `Int` never gets a pseudonym that doesn't.
    fn num(&self, n: u64) -> u64 {
        let fits_int = |n: u64| i64::try_from(n).is_ok();
        match self.nums.iter().find(|(from, _)| *from == n) {
            Some((_, to)) if fits_int(*to) || !fits_int(n) => *to,
            _ => n,
        }
    }

    /// `num` undone.
    fn unnum(&self, n: u64) -> u64 {
        let known = self.nums.iter().find(|(_, to)| *to == n);
        known.map_or(n, |(from, _)| *from)
    }
}

/// An object made of `members`: each key as `key` changes it, each value as
/// `value` does, which also gets the key as it was.
fn object(
    members: &[(String, Value)],
    key: impl Fn(&str) -> String,
    value: impl Fn(&str, &Value) -> Value,
) -> Value {
    let changed = members.iter().map(|(k, x)| (key(k), value(k, x)));
    Value::Obj(changed.collect())
}

/// `section`, a dump's `os`, with `change` made to its kernel's release and
/// version: a kernel built by hand names the machine and the user that built it
/// (`root@myhost:/usr/obj/...`).
fn os(section: &Value, change: impl Fn(&str) -> String) -> Value {
    let Value::Obj(members) = section else {
        return section.clone();
    };
    object(members, str::to_string, |k, x| match x {
        Value::Str(s) if k == "kernel_version" || k == "kernel_release" => Value::Str(change(s)),
        _ => x.clone(),
    })
}

/// The string `s` under `key` with `change` made to the bytes it stands for.
/// `change` is also told whether the short patterns count: in hex (EFI load
/// options), not in base64. None if `s` is to be taken as text: `key` isn't a
/// blob's, or `s` isn't hex though the key says so.
fn map_blob(s: &str, key: &str, change: impl Fn(&[u8], bool) -> Vec<u8>) -> Option<String> {
    // autorewritten
    if is_hex_blob_key(key) && s.len() % 2 == 0 && s.bytes().all(is_hex) {
        let digits = hex(&change(&hex_bytes(s), true));
        // (One capital letter makes them all so.)
        let upper = s.bytes().any(|c| c.is_ascii_uppercase());
        return Some(if upper {
            digits.to_ascii_uppercase()
        } else {
            digits
        });
    }
    if is_b64_key(key) {
        // One that `base64` wouldn't write so (wrapped, damaged) stays as it
        // is: changed, it wouldn't map back to the same text.
        let bytes = unbase64(s).filter(|b| base64(b) == s);
        return Some(bytes.map_or_else(|| s.to_string(), |b| base64(&change(&b, false))));
    }
    None
}

impl Redactor {
    /// A plan's line with the stand-ins in a load option's optional data
    /// back to the names (`unbytes`, as in the load option), where load
    /// writes that data as other than text (`load::commands`, the UEFI
    /// entries): as printf's octal escapes (`\162\157...`), or as
    /// efibootmgr's --unicode text from even-length bytes that aren't
    /// UTF-16 text (ASCII by pairs: characters past U+00FF, and at or
    /// below it where a pair's high byte is 0, a NUL after a name).  For
    /// checking (`bugreport::check_plan`), as `unredact`; the rest of the
    /// line stays.
    pub fn unredact_optional_data(&self, line: &str) -> String {
        // Octal escapes, each run as one blob.
        let b = line.as_bytes();
        let esc = |i: usize| -> Option<u8> {
            let d = b.get(i + 1..i + 4)?;
            if b[i] != b'\\' || !d.iter().all(|c| (b'0'..=b'7').contains(c)) {
                return None;
            }
            u8::try_from(d.iter().fold(0u32, |n, c| n * 8 + u32::from(c - b'0'))).ok()
        };
        let mut out = String::with_capacity(line.len());
        let mut i = 0;
        while i < b.len() {
            let start = i;
            let mut run = Vec::new();
            while let Some(c) = esc(i) {
                run.push(c);
                i += 4;
            }
            if run.is_empty() {
                let ch = line[i..].chars().next().unwrap_or_default();
                out.push(ch);
                i += ch.len_utf8().max(1);
                continue;
            }
            let back = self.unbytes(&run, true);
            if back == run {
                out.push_str(&line[start..i]);
            } else {
                out.extend(back.iter().map(|c| format!("\\{c:03o}")));
            }
        }
        // Each --unicode argument whole, as its UTF-16LE bytes: ASCII by
        // pairs is characters past U+00FF and at or below it alike (a
        // name's last byte and a NUL after it).
        let mut res = String::with_capacity(out.len());
        let mut rest = out.as_str();
        const FLAG: &str = " --unicode ";
        while let Some(at) = rest.find(FLAG) {
            let (head, tail) = rest.split_at(at + FLAG.len());
            res.push_str(head);
            let (word, len) = crate::load::shell_word(tail);
            let bytes: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let back = self.unbytes(&bytes, true);
            let units: Vec<u16> = back
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            match String::from_utf16(&units) {
                Ok(t) if back != bytes => res.push_str(&crate::load::shell_quote(&t)),
                _ => res.push_str(&tail[..len]),
            }
            rest = &tail[len..];
        }
        res.push_str(rest);
        res
    }

    /// `bytes` undone.  The longest stand-in where several fit (`xx12`,
    /// not `xx1` and a 2; `/home/xx1`, not `/home/x` and x1), as
    /// `unredact` takes the longest pseudonym.
    fn unbytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        while i < out.len() {
            // `rev`: of two as long, the first (max_by_key takes the last).
            let hit = self
                .bin
                .iter()
                .rev()
                .filter(|(_, t, s)| (!*s || short) && out[i..].starts_with(t))
                .max_by_key(|(_, t, _)| t.len());
            match hit {
                Some((f, t, _)) => {
                    out[i..i + t.len()].copy_from_slice(f);
                    i += t.len();
                }
                None => i += 1,
            }
        }
        if !short {
            self.fat_serials(&mut out, false);
        }
        out
    }

    /// Identifiers in binary: EFI load options (`short`: their 4-byte MBR
    /// signatures and 6-byte MACs too, and a name's 4- to 7-byte forms),
    /// boot code, every other blob.  Same lengths, so every offset stays:
    /// a name's stand-in is as long as the name (`Sealer::name_bin`).  A
    /// pattern in `bin_edges` only where its edge fits in B.
    fn bytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        'outer: while i < out.len() {
            for &k in self.bin_first.get(&out[i]).map_or(&[][..], Vec::as_slice) {
                let (f, t, s) = &self.bin[k];
                if (!*s || short)
                    && out[i..].starts_with(f)
                    && self
                        .bin_edges
                        .get(f)
                        .is_none_or(|&(edge, wide)| bin_fits(edge, wide, b, i, f.len()))
                {
                    out[i..i + f.len()].copy_from_slice(t);
                    i += f.len();
                    continue 'outer;
                }
            }
            i += 1;
        }
        if !short {
            self.fat_serials(&mut out, true);
        }
        out
    }

    /// A FAT boot sector's 4-byte volume serial (an EFI system partition's
    /// "UUID", 122A-10FD), in its place only: at 39 (FAT12, FAT16) or 67
    /// (FAT32) of a sector that is one, which an image of an ESP's sectors
    /// holds twice (the boot sector and its backup).  Elsewhere a 4-byte
    /// run matches by chance, as `bytes` says.  `redacting`: original to
    /// pseudonym, else back (`unbytes`, for the proof in `check_plan`).
    fn fat_serials(&self, out: &mut [u8], redacting: bool) {
        for i in (0..out.len().saturating_sub(511)).step_by(512) {
            let s = &out[i..i + 512];
            if s[510..] != [0x55, 0xAA] || !matches!(s[0], 0xEB | 0xE9) {
                continue;
            }
            let at = if &s[82..87] == b"FAT32" {
                67
            } else if &s[54..57] == b"FAT" {
                39
            } else {
                continue;
            };
            let id = out[i + at..i + at + 4].to_vec();
            let found = self
                .bin
                .iter()
                .find(|(f, t, short)| *short && if redacting { *f == id } else { *t == id });
            if let Some((f, t, _)) = found {
                out[i + at..i + at + 4].copy_from_slice(if redacting { t } else { f });
            }
        }
    }
}

/// Whether EDGE fits a match of LEN bytes at I in B (the blob as it was,
/// before any replacement): `Edge::fits` on the characters around it,
/// which are UTF-16LE code units where WIDE (a character that isn't ASCII
/// is no letter or digit to an edge).
fn bin_fits(edge: Edge, wide: bool, b: &[u8], i: usize, len: usize) -> bool {
    if !wide {
        return edge.fits(b, i, len);
    }
    // A neighbour that isn't there, or isn't an ASCII character, as NUL.
    let unit = |at: Option<usize>| match at.map(|a| (b.get(a), b.get(a + 1))) {
        Some((Some(&c), Some(0))) => c,
        _ => 0,
    };
    edge.fits(&[unit(i.checked_sub(2)), b'x', unit(Some(i + len))], 1, 1)
}

impl Redactor {
    /// Originals still in `text` (a check on the redaction itself).
    pub fn leaks(&self, text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for s in &self.subs {
            if s.from.len() < 6 {
                continue;
            }
            let b = text.as_bytes();
            let found = text
                .match_indices(s.from.as_str())
                .any(|(i, _)| s.edge.fits(b, i, s.from.len()));
            if found && !out.contains(&s.from) {
                out.push(s.from.clone());
            }
        }
        out
    }

    /// What was redacted, for the terminal: originals only for the kinds
    /// a person would recognise (never UUIDs: there are too many).
    pub fn summary(&self, originals: bool) -> String {
        let mut by: BTreeMap<Kind, Vec<&Entry>> = BTreeMap::new();
        for e in &self.entries {
            by.entry(e.kind).or_default().push(e);
        }
        // What holds a string to strip is never shown.
        let hidden = |x: &str| {
            self.entries
                .iter()
                .any(|e| self.stripped.contains(&e.pseudonym) && x.contains(&e.original))
        };
        let mut s = String::new();
        if by.is_empty() {
            s += "Redacted: nothing (no identifiers found)\n";
        } else {
            s += "Redacted (each replaced by the same pseudonym everywhere in the file):\n";
            for (k, es) in &by {
                // Stripped strings are other identifiers, but none of those
                // the plural names: a line of their own, never shown.
                let (es, stripped): (Vec<&Entry>, Vec<&Entry>) = es
                    .iter()
                    .copied()
                    .partition(|e| *k != Kind::Id || !self.stripped.contains(&e.pseudonym));
                if !stripped.is_empty() {
                    s += &format!(
                        "  {} strings given to strip (--strip-file)\n",
                        stripped.len()
                    );
                }
                if es.is_empty() {
                    continue;
                }
                s += &format!("  {} {}", es.len(), k.plural());
                if originals && k.shown() {
                    let mut list: Vec<String> = es
                        .iter()
                        .take(8)
                        .filter(|e| !hidden(&e.original))
                        .map(|e| {
                            let orig = crate::load::plan::repo_redacted(&e.original);
                            format!("{orig} -> {}", e.pseudonym)
                        })
                        .collect();
                    if es.len() > list.len() {
                        list.push("...".to_string());
                    }
                    s += &format!(": {}", list.join(", "));
                }
                s.push('\n');
            }
        }
        s += "Kept as they are: sizes, offsets, sector sizes, feature flags, partition and\n";
        s += "  filesystem types, device names (sda1, nvme0n1p2), the device topology, disk\n";
        s += "  models, pool, VG and LV names, mount points, package versions";
        let mut kept: BTreeMap<Kind, Vec<String>> = BTreeMap::new();
        for (k, w, why) in self.kept.iter().filter(|(_, w, _)| !hidden(w)) {
            kept.entry(*k).or_default().push(format!("{w:?} ({why})"));
        }
        for (k, ws) in &kept {
            s += &format!(";\n  {}: {}", k.plural(), ws.join(", "));
        }
        s += ";\n  boot code (GRUB's core.img and the like) apart from identifiers found in it\n";
        s += "  as plain bytes: compressed parts of it may still hold a filesystem UUID\n";
        s
    }
}
