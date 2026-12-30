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
        self.text_with(s, true, false)
    }

    /// `text` of S, which load made of the original dump; REDACTED is what it
    /// made of the redacted copy.  A name that `text` replaces only where a
    /// key or a prefix says what it is (a short one, or a word the dump uses
    /// for itself) is replaced in S as a word too.  Where REDACTED has the
    /// word, load says it of itself, and only what load writes before a serial
    /// and a hostname tells the name from it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn text_beside(&self, s: &str, redacted: &str) -> String {
        let mut out = self.text(s);
        let mut names: Vec<_> = self.whole_subs.iter().collect();
        names.sort_by_key(|(_, from, _)| std::cmp::Reverse(from.len()));
        for (kind, from, to) in names {
            let before = match kind {
                _ if !contains_word(redacted, from) => "",
                Kind::Serial => "serial ",
                Kind::Hostname => "# Source: ",
                _ => continue,
            };
            let (from, to) = (format!("{before}{from}"), format!("{before}{to}"));
            let mut done = String::with_capacity(out.len());
            let mut at = 0;
            for (i, _) in out.match_indices(from.as_str()) {
                if i >= at && Edge::Word.fits(out.as_bytes(), i, from.len()) {
                    done += &out[at..i];
                    done += &to;
                    at = i + from.len();
                }
            }
            out = done + &out[at..];
        }
        out
    }

    /// An object key (the topology's are text; EFI variables' hold GUIDs).
    /// Names that are words the dump uses as keys ("data") have no word
    /// substitution, so "`data_offset`" stays.
    /// A string to strip is left out of keys (`Sub::in_keys`).
    fn key(&self, s: &str) -> String {
        self.text_with(s, true, true)
    }

    fn text_with(&self, s: &str, words: bool, key: bool) -> String {
        self.text_as(s, words, key, Values::Text)
    }

    /// `text_with`, a password's value ended as MODE says.
    fn text_as(&self, s: &str, words: bool, key: bool, mode: Values) -> String {
        let s = &scrub_recovery_keys(s);
        // Nor a network mount's options, nor a password (pass=, secret=
        // and the like), nor a URL's password, --no-redact or not
        // (RustAudit1 HD1-01, audit r2bugreport-3, P-7): load's rule.
        let s = &scrub_secrets_as(s, mode);
        let b = s.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(b.len());
        let mut i = 0;
        'outer: while i < b.len() {
            if let Some(cands) = self.by_first.get(&b[i]) {
                for &k in cands {
                    let sub = &self.subs[k];
                    let f = sub.from.as_bytes();
                    if b[i..].starts_with(f)
                        && (words || sub.edge != Edge::Word)
                        && (sub.in_keys || !key)
                        && sub.edge.fits(b, i, f.len())
                    {
                        out.extend_from_slice(sub.to.as_bytes());
                        i += f.len();
                        continue 'outer;
                    }
                }
            }
            out.push(b[i]);
            i += 1;
        }
        let out = String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        // Nor a repository URL's password, --no-redact or not (ext-audit
        // 006): after the substitutions, so a repository learned whole as
        // a secret still gets its pseudonym.
        match crate::load::plan::text_repo_redacted(&out) {
            std::borrow::Cow::Borrowed(_) => out,
            std::borrow::Cow::Owned(r) => r,
        }
    }

    /// Pseudonyms back to the originals: for checking, never for the bundle.
    pub fn unredact(&self, s: &str) -> String {
        let b = s.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(b.len());
        let mut i = 0;
        'outer: while i < b.len() {
            if let Some(cands) = self.back_first.get(&b[i]) {
                for &k in cands {
                    let (to, from) = &self.back[k];
                    if b[i..].starts_with(to.as_bytes()) {
                        out.extend_from_slice(from.as_bytes());
                        i += to.len();
                        continue 'outer;
                    }
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

impl Redactor {
    /// A redacted copy of a dump (or any JSON).  A dump's `os` section
    /// (os-release) stays as it is, but for the kernel's (`os`): it
    /// identifies no one, and `load` checks it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn value(&self, v: &Value) -> Value {
        match v {
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        (
                            self.key(k),
                            if k == "os" {
                                os(x, |s| self.text(s))
                            } else {
                                self.val(x, k)
                            },
                        )
                    })
                    .collect(),
            ),
            _ => self.val(v, ""),
        }
    }

    /// `value` undone: for checking that nothing but identifiers changed.
    pub fn unredact_value(&self, v: &Value) -> Value {
        match v {
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        (
                            self.unredact(k),
                            if k == "os" {
                                os(x, |s| self.unredact(s))
                            } else {
                                self.unval(x, k)
                            },
                        )
                    })
                    .collect(),
            ),
            _ => self.unval(v, ""),
        }
    }

    fn unval(&self, v: &Value, key: &str) -> Value {
        match v {
            Value::Str(s) if is_hex_blob_key(key) && s.len() % 2 == 0 && s.bytes().all(is_hex) => {
                let upper = s.bytes().any(|c| c.is_ascii_uppercase());
                let out =
                    crate::bytes::hex(&self.unbytes(&hex_bytes(&s.to_ascii_lowercase()), true));
                Value::Str(if upper { out.to_ascii_uppercase() } else { out })
            }
            Value::Str(s) if is_b64_key(key) => match crate::bytes::unbase64(s) {
                Some(b) if crate::bytes::base64(&b) == *s => {
                    Value::Str(crate::bytes::base64(&self.unbytes(&b, false)))
                }
                _ => Value::Str(s.clone()),
            },
            Value::Str(s) => Value::Str(self.unredact(s)),
            Value::UInt(n) => Value::UInt(
                self.nums
                    .iter()
                    .find(|(_, p)| p == n)
                    .map_or(*n, |(o, _)| *o),
            ),
            Value::Int(n) if *n > 0 => Value::Int(
                self.nums
                    .iter()
                    .find(|(_, p)| *p == *n as u64)
                    .map_or(*n, |(o, _)| *o as i64),
            ),
            Value::Arr(a) => Value::Arr(a.iter().map(|x| self.unval(x, key)).collect()),
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| (self.unredact(k), self.unval(x, k)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn val(&self, v: &Value, key: &str) -> Value {
        match v {
            Value::Str(s) if is_hex_blob_key(key) && s.len() % 2 == 0 && s.bytes().all(is_hex) => {
                let upper = s.bytes().any(|c| c.is_ascii_uppercase());
                let out = crate::bytes::hex(&self.bytes(&hex_bytes(&s.to_ascii_lowercase()), true));
                Value::Str(if upper { out.to_ascii_uppercase() } else { out })
            }
            Value::Str(s) if is_b64_key(key) => match crate::bytes::unbase64(s) {
                Some(b) if crate::bytes::base64(&b) == *s => {
                    Value::Str(crate::bytes::base64(&self.bytes(&b, false)))
                }
                _ => Value::Str(s.clone()),
            },
            // A string that is a password= item (boot.lilo's options): its
            // value is the rest of it, spaces and all.
            Value::Str(s) => self.str_val(s, key, Values::Whole),
            Value::UInt(n) => Value::UInt(self.num(*n)),
            Value::Int(n) if *n > 0 => Value::Int(self.num(*n as u64) as i64),
            Value::Arr(a) => Value::Arr(a.iter().map(|x| self.val(x, key)).collect()),
            Value::Obj(kv) => {
                // A mount (fstab's line, mountinfo's): a network one's
                // options are left out whole, another's are scrubbed as
                // mount options (audit r2bugreport-3).
                let mount = mount_entry(kv);
                Value::Obj(
                    kv.iter()
                        .map(|(k, x)| {
                            let v = match (mount, x) {
                                (Some(net), Value::Str(s))
                                    if MOUNT_OPTION_KEYS.contains(&k.as_str()) =>
                                {
                                    if net {
                                        Value::Str(MOUNT_OPTIONS_MARK.to_string())
                                    } else {
                                        self.str_val(s, k, Values::MountOptions)
                                    }
                                }
                                // A member named by a key: "password": "...".
                                (_, Value::Str(s)) if is_secret_key(k) && !s.is_empty() => {
                                    Value::Str(PASSWORD_MARK.to_string())
                                }
                                _ => self.val(x, k),
                            };
                            (self.key(k), v)
                        })
                        .collect(),
                )
            }
            other => other.clone(),
        }
    }

    /// A string under KEY: its whole-value pseudonym, else the text
    /// redacted, a password's value ended as MODE says.
    fn str_val(&self, s: &str, key: &str, mode: Values) -> Value {
        match self
            .whole
            .get(s)
            .and_then(|ts| ts.iter().find(|(k, _)| kind_key(*k, key)))
        {
            Some((_, t)) => Value::Str(t.clone()),
            None => Value::Str(self.text_as(s, true, false, mode)),
        }
    }

    fn num(&self, n: u64) -> u64 {
        self.nums
            .iter()
            .find(|(a, _)| *a == n)
            .map(|(_, p)| *p)
            .filter(|p| *p <= i64::MAX as u64 || n > i64::MAX as u64)
            .unwrap_or(n)
    }
}

/// V, a dump's `os` section, with F of its kernel's release and version:
/// one built by hand names the machine and the user that built it
/// (`root@myhost:/usr/obj/...`).
fn os(v: &Value, f: impl Fn(&str) -> String) -> Value {
    let Value::Obj(kv) = v else { return v.clone() };
    Value::Obj(
        kv.iter()
            .map(|(k, x)| match x {
                Value::Str(s) if k == "kernel_version" || k == "kernel_release" => {
                    (k.clone(), Value::Str(f(s)))
                }
                _ => (k.clone(), x.clone()),
            })
            .collect(),
    )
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
