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
use crate::json::Value;
use crate::load::plan::{repo_redacted, text_repo_redacted};
use crate::load::{shell_quote, shell_word};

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
    /// Identifiers in a blob replaced: an EFI load option, boot code, any
    /// other. `short`: also by the short patterns (such as 4-byte MBR
    /// signatures, 6-byte MACs, a name's 4- to 7-byte forms), which match by
    /// chance elsewhere. A stand-in is as long as the name
    /// (`Sealer::name_bin`), so every offset stays.
    fn bytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        // autorewritten
        let mut out = overwrite_hits(b, |i| {
            let candidates = self.bin_first.get(&b[i])?;
            let mut patterns = candidates.iter().map(|&n| &self.bin[n]);
            let (from, to, _) = patterns.find(|(from, _, only_short)| {
                (short || !only_short) && b[i..].starts_with(from) && self.edge_fits(from, b, i)
            })?;
            Some((from, to))
        });
        if !short {
            self.fat_serials(&mut out, true);
        }
        out
    }

    /// `bytes` undone. The longest stand-in where several fit (`xx12`, not
    /// `xx1` and a 2; `/home/xx1`, not `/home/x` and x1), as `unredact` takes
    /// the longest pseudonym; of two as long, the first.
    fn unbytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        // autorewritten
        let mut out = overwrite_hits(b, |i| {
            let fitting = self
                .bin
                .iter()
                .filter(|(_, to, only_short)| (short || !only_short) && b[i..].starts_with(to));
            // (`max_by_key` would take the last.)
            let (from, to, _) = fitting.min_by_key(|(_, to, _)| Reverse(to.len()))?;
            Some((to, from))
        });
        if !short {
            self.fat_serials(&mut out, false);
        }
        out
    }

    /// Whether the pattern `from`, found at `i` in the blob `b`, may be
    /// replaced there: if it has an edge in `bin_edges`, that must fit the
    /// characters around it.
    fn edge_fits(&self, from: &[u8], b: &[u8], i: usize) -> bool {
        // autorewritten
        match self.bin_edges.get(from) {
            None => true,
            Some((edge, false)) => edge.fits(b, i, from.len()),
            Some((edge, true)) => {
                // The UTF-16LE neighbours as a byte each, for `Edge::fits`. One
                // that is missing or past U+00FF counts as a NUL.
                let neighbour = |at: usize| match b.get(at..at + 2) {
                    Some(&[c, 0]) => c,
                    _ => 0,
                };
                let before = i.checked_sub(2).map_or(0, neighbour);
                edge.fits(&[before, b'x', neighbour(i + from.len())], 1, 1)
            }
        }
    }

    /// Replaces the 4-byte volume serial of each FAT boot sector in `image` (an
    /// EFI system partition's "UUID", 122A-10FD), in its own place only:
    /// elsewhere 4 bytes match by chance. An image of an ESP's sectors can hold
    /// it twice, in the boot sector and its backup. `redacting`: original to
    /// pseudonym, else back (for the proof in `check_plan`).
    fn fat_serials(&self, image: &mut [u8], redacting: bool) {
        // autorewritten
        for sector in image.chunks_exact_mut(512) {
            let Some(at) = fat_serial_at(sector) else {
                continue;
            };
            let serial = &mut sector[at..at + 4];
            let new = self.bin.iter().find_map(|(from, to, only_short)| {
                let (old, new) = if redacting { (from, to) } else { (to, from) };
                (*only_short && *old == *serial).then_some(new)
            });
            if let Some(new) = new {
                serial.copy_from_slice(new);
            }
        }
    }

    /// A plan's line with the stand-ins in a load option's optional data back
    /// to the names, where load writes that data as other than text
    /// (`load::commands`, the UEFI entries): as printf's octal escapes, or as
    /// efibootmgr's --unicode argument. The rest of the line stays. For
    /// checking (`bugreport::check_plan`), as `unredact`.
    pub fn unredact_optional_data(&self, line: &str) -> String {
        self.unredact_unicode(&self.unredact_octal(line))
    }

    /// `line` with the names back in its octal escapes (`\162\157...`), each
    /// run of them as one blob.
    fn unredact_octal(&self, line: &str) -> String {
        // autorewritten
        let mut out = String::with_capacity(line.len());
        let mut rest = line;
        while let Some(at) = rest.find('\\') {
            let (before, escapes) = rest.split_at(at);
            out += before;
            let run = escapes.as_bytes().chunks(4).map_while(octal_escape);
            let bytes: Vec<u8> = run.collect();
            // At least the backslash, which may be no escape's.
            let (escapes, after) = escapes.split_at((4 * bytes.len()).max(1));
            let back = self.unbytes(&bytes, true);
            if back == bytes {
                out += escapes;
            } else {
                out.extend(back.iter().map(|byte| format!("\\{byte:03o}")));
            }
            rest = after;
        }
        out + rest
    }

    /// `line` with the names back in its --unicode arguments. load writes ASCII
    /// of even length so too: two bytes make a character past U+00FF, or one at
    /// or below it where the second is a NUL (after a name's last byte). So
    /// each argument is taken whole, as its UTF-16LE bytes.
    fn unredact_unicode(&self, line: &str) -> String {
        // autorewritten
        const FLAG: &str = " --unicode ";
        let mut out = String::with_capacity(line.len());
        let mut rest = line;
        while let Some(at) = rest.find(FLAG) {
            let (before, argument) = rest.split_at(at + FLAG.len());
            let (word, len) = shell_word(argument);
            let (written, after) = argument.split_at(len);
            let bytes: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let back = self.unbytes(&bytes, true);
            let units: Vec<u16> = back
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            out += before;
            match String::from_utf16(&units) {
                Ok(name) if back != bytes => out += &shell_quote(&name),
                _ => out += written,
            }
            rest = after;
        }
        out + rest
    }
}

/// `b` with every hit overwritten, from left to right. `hit` gets an index, and
/// gives the bytes it found there and as many that take their place. What came
/// in is not looked at again.
fn overwrite_hits<'a>(b: &[u8], hit: impl Fn(usize) -> Option<(&'a [u8], &'a [u8])>) -> Vec<u8> {
    // autorewritten
    let mut out = b.to_vec();
    let mut i = 0;
    while i < b.len() {
        if let Some((from, to)) = hit(i) {
            out[i..i + from.len()].copy_from_slice(to);
            i += from.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Where the volume serial is in a 512-byte `sector`, if that is a FAT boot
/// sector.
fn fat_serial_at(sector: &[u8]) -> Option<usize> {
    // autorewritten
    if !matches!(sector[0], 0xEB | 0xE9) || sector[510..] != [0x55, 0xAA] {
        None
    } else if sector[82..].starts_with(b"FAT32") {
        Some(67)
    } else if sector[54..].starts_with(b"FAT") {
        // FAT12 and FAT16.
        Some(39)
    } else {
        None
    }
}

/// The byte that `escape` is, printf's `\162`: a backslash and three octal
/// digits, of 377 at most.
fn octal_escape(escape: &[u8]) -> Option<u8> {
    let &[b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7'] = escape else {
        return None;
    };
    Some((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'))
}

/// What is never redacted, by design; the names that were kept follow.
const KEPT_BY_DESIGN: &str = "\
Kept as they are: sizes, offsets, sector sizes, feature flags, partition and
  filesystem types, device names (sda1, nvme0n1p2), the device topology, disk
  models, pool, VG and LV names, mount points, package versions";

/// What the redaction can't look into: the end of the summary.
const KEPT_BOOT_CODE: &str = ";
  boot code (GRUB's core.img and the like) apart from identifiers found in it
  as plain bytes: compressed parts of it may still hold a filesystem UUID
";

impl Redactor {
    /// Originals still in `text` (a check on the redaction itself), each once.
    /// Only those of `subs`, and not the ones under 6 bytes.
    pub fn leaks(&self, text: &str) -> Vec<String> {
        let mut leaks = Vec::new();
        for Sub { from, edge, .. } in &self.subs {
            let is_left = |(i, _)| edge.fits(text.as_bytes(), i, from.len());
            if from.len() >= 6 && !leaks.contains(from) && text.match_indices(from).any(is_left) {
                leaks.push(from.clone());
            }
        }
        leaks
    }

    /// What was redacted and what was kept, for people. `originals`: with the
    /// originals, for the terminal only, and only of the kinds a person would
    /// recognise (never UUIDs: there are too many).
    pub fn summary(&self, originals: bool) -> String {
        let redacted = self.redacted_lines(originals);
        let kept = self.kept_lines();
        format!("{redacted}{KEPT_BY_DESIGN}{kept}{KEPT_BOOT_CODE}")
    }

    /// The summary's lines on what was redacted, one a kind.
    fn redacted_lines(&self, originals: bool) -> String {
        // autorewritten
        if self.is_empty() {
            return "Redacted: nothing (no identifiers found)\n".to_string();
        }
        let mut lines =
            "Redacted (each replaced by the same pseudonym everywhere in the file):\n".to_string();
        for kind in Kind::ALL {
            // Stripped strings are other identifiers, but none of those the
            // plural names: a line of their own, and never shown.
            let of_kind = self.entries.iter().filter(|e| e.kind == kind);
            let (stripped, entries): (Vec<&Entry>, Vec<&Entry>) =
                of_kind.partition(|e| kind == Kind::Id && self.is_stripped(e));
            if !stripped.is_empty() {
                let count = stripped.len();
                lines += &format!("  {count} strings given to strip (--strip-file)\n");
            }
            if entries.is_empty() {
                continue;
            }
            lines += &format!("  {} {}", entries.len(), kind.plural());
            if originals && kind.shown() {
                lines += &format!(": {}", self.examples(&entries));
            }
            lines.push('\n');
        }
        lines
    }

    /// The first 8 of `entries` as "original -> pseudonym", and dots where
    /// there are more or some can't be shown.
    fn examples(&self, entries: &[&Entry]) -> String {
        // autorewritten
        let first = entries.iter().take(8);
        let mut examples: Vec<String> = first
            .filter(|e| !self.holds_stripped(&e.original))
            .map(|e| format!("{} -> {}", repo_redacted(&e.original), e.pseudonym))
            .collect();
        if examples.len() < entries.len() {
            examples.push("...".to_string());
        }
        examples.join(", ")
    }

    /// The summary's lines on the values that were kept, one a kind. Each
    /// starts with the `;` and the newline that end the line before it.
    fn kept_lines(&self) -> String {
        // autorewritten
        let mut lines = String::new();
        for kind in Kind::ALL {
            let of_kind = self.kept.iter().filter(|(k, _, _)| *k == kind);
            let values: Vec<String> = of_kind
                .filter(|(_, value, _)| !self.holds_stripped(value))
                .map(|(_, value, why)| format!("{value:?} ({why})"))
                .collect();
            if !values.is_empty() {
                lines += &format!(";\n  {}: {}", kind.plural(), values.join(", "));
            }
        }
        lines
    }

    fn is_stripped(&self, entry: &Entry) -> bool {
        self.stripped.contains(&entry.pseudonym)
    }

    /// Whether `text` holds a string to strip: then it's never shown.
    fn holds_stripped(&self, text: &str) -> bool {
        let mut stripped = self.entries.iter().filter(|e| self.is_stripped(e));
        stripped.any(|e| text.contains(&e.original))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Collector, redact};
    use super::*;
    use crate::bytes::{base64, hex};
    use crate::json::parse;

    /// A `Redactor` as the Sealer leaves it, with the lists that `fill` fills.
    fn redactor(fill: impl FnOnce(&mut Redactor)) -> Redactor {
        let mut r = Redactor::default();
        fill(&mut r);
        r.index();
        r
    }

    fn sub(from: &str, to: &str, edge: Edge) -> Sub {
        Sub {
            from: from.to_string(),
            to: to.to_string(),
            edge,
            in_keys: true,
            maps_back: true,
        }
    }

    fn of_kind(kind: Kind, from: &str, to: &str) -> (Kind, String, String) {
        (kind, from.to_string(), to.to_string())
    }

    fn pattern(from: &[u8], to: &[u8], short: bool) -> (Vec<u8>, Vec<u8>, bool) {
        (from.to_vec(), to.to_vec(), short)
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// Checks what `r` makes of dumps, a row each: "DUMP => REDACTED", or
    /// "DUMP <=> REDACTED" where that maps back to the dump.
    fn check_values(r: &Redactor, rows: &[&str]) {
        // autorewritten
        for row in rows {
            let (dump, want) = row.split_once("=>").unwrap();
            let and_back = dump.strip_suffix('<');
            let [dump, want] = [and_back.unwrap_or(dump), want].map(|v| parse(v).unwrap());
            let there = r.value(&dump);
            assert_eq!(there.compact(), want.compact(), "{row}");
            let back = r.unredact_value(&there);
            assert!(and_back.is_none() || back == dump, "{row}, back: {back:?}");
        }
    }

    #[test]
    fn secrets_go_with_nothing_to_redact_too() {
        // autorewritten
        let r = redactor(|_| ());
        let key = "12345-".repeat(7) + "12345";
        for (s, want) in [
            ("", ""),
            ("é\0\u{10000} nas", "é\0\u{10000} nas"),
            (&format!("key {key}."), "key <recovery-key>."),
            // In text a quote ends the value (`mounts_and_secret_members` has
            // the other two ends).
            ("password=a\" b,c", "password=<password>\" b,c"),
            ("rest:https://u:pw@h/r", "rest:https://u:REDACTED@h/r"),
            ("//h/x / cifs rw,x=y", "//h/x / cifs <mount-options>"),
        ] {
            assert_eq!(r.text(s), want, "text of {s}");
            assert_eq!(r.key(s), want, "key {s}");
            assert_eq!(r.text_beside(s, ""), want, "text_beside of {s}");
            assert_eq!(r.unredact(want), want, "unredact of {want}");
        }
    }

    #[test]
    fn the_first_that_fits_is_taken() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![
                sub("nas.lan", "host-1", Edge::Word),
                sub("nas", "login", Edge::Login),
                sub("nas", "host-2", Edge::Word),
                sub("nas", "never", Edge::Any),
                sub("ß1", "nas", Edge::Any),
                sub("0", "00", Edge::Any),
                sub("LINK", "https://u:pw@h/", Edge::Any),
            ];
        });
        for (s, want) in [
            ("nas.lan nas@x nas", "host-1 login@x host-2"),
            // Each one's edges are its own.
            ("nas.lan2 xnas", "host-2.lan2 xnever"),
            // What came in is not looked at again.
            ("ß1ß1 00", "nasnas 0000"),
            ("éß1é\0nas\u{10000}", "énasé\0host-2\u{10000}"),
            ("ß na 1 nAS", "ß na 1 nAS"),
            // A URL's password that only a replacement made.
            ("LINK", "https://u:REDACTED@h/"),
        ] {
            assert_eq!(r.text(s), want, "{s}");
        }
    }

    #[test]
    fn a_string_to_strip_stays_in_keys() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![
                sub("disks", "stripped1", Edge::Any),
                sub("disks", "label1", Edge::Word),
            ];
            r.subs[0].in_keys = false;
        });
        assert_eq!(r.text("xdisks disks"), "xstripped1 stripped1");
        assert_eq!(r.key("xdisks disks"), "xdisks label1");
        // The same with the lists as a Sealer fills them, at the top and below.
        let mut c = Collector::new();
        assert!(c.learn_strip("disks"));
        let row = r#"{"disks":{"disks":"xdisks"}} <=> {"disks":{"disks":"xstripped1"}}"#;
        check_values(&c.seal(), &[row]);
    }

    #[test]
    fn a_pseudonym_goes_back_to_its_first_original() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![
                sub("'nas'", "host-1", Edge::Any),
                sub("nas", "host-1", Edge::Word),
                sub("NAS", "host-1", Edge::Word),
                sub("tower", "host-12", Edge::Word),
                sub("é", "9", Edge::Any),
            ];
            r.subs[0].maps_back = false;
            r.whole_subs = vec![
                of_kind(Kind::Label, "never", "host-1"),
                of_kind(Kind::Label, "data", "label1"),
                of_kind(Kind::Label, "home", "label1"),
            ];
            r.bin_text = vec![
                ("never".into(), "label1".into()),
                ("Photos".into(), "Label2".into()),
                ("never".into(), "Label2".into()),
            ];
        });
        for (s, want) in [
            // The longest first, whatever is around it.
            ("host-1 host-12 host-123", "nas tower tower3"),
            ("xlabel1x Label2", "xdatax Photos"),
            ("99\0host-ß9", "éé\0host-ßé"),
        ] {
            assert_eq!(r.unredact(s), want, "{s}");
        }
    }

    #[test]
    fn a_second_index_forgets_the_first() {
        // autorewritten
        let mut r = redactor(|r| {
            r.subs = vec![sub("aa", "11", Edge::Any), sub("bb", "22", Edge::Any)];
            r.whole_subs = vec![of_kind(Kind::Label, "data", "label1")];
            r.bin = vec![pattern(b"aa", b"xx", false), pattern(b"bb", b"yy", false)];
        });
        r.subs.pop();
        r.whole_subs[0].2 = "label2".to_string();
        r.bin.pop();
        r.index();
        assert_eq!(r.text("aa bb"), "11 bb");
        assert_eq!(r.unredact("11 22 label1 label2"), "aa 22 label1 data");
        assert_eq!(r.bytes(b"aabb", false), b"xxbb");
        check_values(&r, &[r#"{"label":"data"} <=> {"label":"label2"}"#]);
    }

    /// An empty one would fit everywhere: `index` panics.
    #[test]
    fn no_pattern_or_pseudonym_is_empty() {
        // autorewritten
        let fills: [fn(&mut Redactor); 5] = [
            |r| r.subs = vec![sub("", "x", Edge::Any)],
            |r| r.subs = vec![sub("x", "", Edge::Any)],
            |r| r.bin = vec![pattern(b"", b"", true)],
            |r| r.bin_text = vec![("x".into(), String::new())],
            |r| r.whole_subs = vec![of_kind(Kind::Label, "x", "")],
        ];
        for (i, fill) in fills.into_iter().enumerate() {
            assert!(std::panic::catch_unwind(|| redactor(fill)).is_err(), "{i}");
        }
    }

    #[test]
    fn text_beside_replaces_what_load_does_not_say_itself() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![sub("tower", "host-9", Edge::Word)];
            r.whole_subs = vec![
                of_kind(Kind::Label, "data", "label1"),
                of_kind(Kind::Serial, "vg0", "serial1"),
                of_kind(Kind::Hostname, "nas", "host-1"),
                of_kind(Kind::Label, "data-old", "label2"),
            ];
        });
        for (s, redacted, want) in [
            // The longest name first; words only.
            ("tower vg0 nas", "", "host-9 serial1 host-1"),
            ("data data-old data", "", "label1 label2 label1"),
            ("vg01 xnas data_ _data", "", "vg01 xnas label1_ _label1"),
            // load has the word: only what it writes before the name tells.
            ("vg0 serial vg0", "a vg0", "vg0 serial serial1"),
            ("serial vg01", "vg0", "serial vg01"),
            ("xserial vg0", "vg0", "xserial vg0"),
            ("# Source: nas\nnas", "nas", "# Source: host-1\nnas"),
            ("serial nas", "nas", "serial nas"),
            ("# Source: data nas", "-data-", "# Source: data host-1"),
            // A longer word is not the name.
            ("vg0 nas data", "vg01 nas2 xdata", "serial1 host-1 label1"),
        ] {
            assert_eq!(r.text_beside(s, redacted), want, "{s} beside {redacted}");
        }
    }

    #[test]
    fn whole_values_go_by_their_keys_kind() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![sub("nas", "text", Edge::Word)];
            r.whole_subs = vec![
                of_kind(Kind::Label, "nas", "label1"),
                of_kind(Kind::Hostname, "nas", "host-1"),
                of_kind(Kind::Serial, "nas", "serial1"),
                of_kind(Kind::Serial, "nas", "never"),
                of_kind(Kind::User, "nas", "user1"),
                of_kind(Kind::Label, "disk", "label2"),
            ];
        });
        let rows = [
            r#"{"label":"nas","hostname":"nas"} <=> {"label":"label1","hostname":"host-1"}"#,
            r#"{"wwid":["nas",["nas"]]} <=> {"wwid":["serial1",["serial1"]]}"#,
            r#"{"mailaddr":"nas"} <=> {"mailaddr":"user1"}"#,
            // Another key, or more than the name: text.
            r#"{"name":"nas","label":"nas 2"} <=> {"name":"text","label":"text 2"}"#,
            r#"{"serial":"disk","nas":1} <=> {"serial":"disk","text":1}"#,
            // The key is the nearest one, and a name there is text.
            r#"{"label":{"nas":"nas","fs_label":"disk"}}
                <=> {"label":{"text":"text","fs_label":"label2"}}"#,
            r#"["nas"] <=> ["text"]"#,
            r#""nas" <=> "text""#,
        ];
        check_values(&r, &rows);
    }

    #[test]
    fn numbers_at_the_limits() {
        // autorewritten
        const TOP: u64 = i64::MAX.cast_unsigned();
        let r = redactor(|r| {
            r.nums = vec![(5, 6), (5, 7), (8, 6), (0, 1), (3, 0)];
            r.nums.extend([(TOP, TOP + 1), (TOP - 1, TOP)]);
            r.nums.extend([(TOP + 2, 9), (TOP + 3, u64::MAX)]);
        });
        // Debug, as an `Int` and a `UInt` of one value are equal.
        let same = |a: &Value, b: &Value| assert_eq!(format!("{a:?}"), format!("{b:?}"));
        for (n, there, back) in [
            (5, 6, 5),
            (6, 6, 5),
            (7, 7, 5),
            (8, 6, 8),
            (0, 1, 3),
            (1, 1, 0),
            (3, 0, 3),
            (TOP - 1, TOP, TOP - 1),
            // Its pseudonym wouldn't fit an `Int`.
            (TOP, TOP, TOP - 1),
            (TOP + 1, TOP + 1, TOP),
            (TOP + 2, 9, TOP + 2),
            (TOP + 3, u64::MAX, TOP + 3),
            (u64::MAX, u64::MAX, TOP + 3),
        ] {
            same(&r.value(&Value::UInt(n)), &Value::UInt(there));
            same(&r.unredact_value(&Value::UInt(n)), &Value::UInt(back));
            // An `Int` alike, but for 0.
            if let Ok(n @ 1..) = i64::try_from(n) {
                let [there, back] = [there, back].map(|n| Value::Int(n.cast_signed()));
                same(&r.value(&Value::Int(n)), &there);
                same(&r.unredact_value(&Value::Int(n)), &back);
            }
        }
        // An original that no `Int` holds comes back from one as a negative.
        same(&r.unredact_value(&Value::Int(9)), &Value::Int(i64::MIN + 1));
        let others = [Value::Float(5.0), Value::Bool(true), Value::Null];
        let ints = [0, -5, -6, i64::MIN].map(Value::Int);
        for v in ints.iter().chain(&others) {
            same(&r.value(v), v);
            same(&r.unredact_value(v), v);
        }
        check_values(&r, &[r#"{"5":[5,"5"]} <=> {"5":[6,"5"]}"#]);
    }

    #[test]
    fn blobs_by_their_key_and_form() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![sub("6162", "text", Edge::Any)];
            r.bin = vec![
                pattern(b"longname", b"xxxxxx12", false),
                pattern(b"abcd", b"wxyz", true),
            ];
        });
        // Short patterns are not for base64, on the way back either.
        let long = base64(b"a longname, abcd wxyz");
        let long_there = base64(b"a xxxxxx12, abcd wxyz");
        for (key, s, want) in [
            ("a_hex", "61626364ff", "7778797aff"),
            ("a_hex", "61626364FF", "7778797AFF"),
            ("a_hex", "", ""),
            // No bytes, or no blob's key: text.
            ("a_hex", "616263640", "text63640"),
            ("a_hex", "6162zz", "textzz"),
            ("hex", "61626364", "text6364"),
            ("hex", "7778797a", "7778797a"),
            ("a_hex", "7778797a0", "7778797a0"),
            ("b64", &long, &long_there),
            ("a_b64", &long, &long_there),
            // Not as `base64` has it (bits left over, a letter too few, no
            // padding, damaged): it stays, and is no text either.
            ("a_b64", "6162YR==", "6162YR=="),
            ("a_b64", "6162Y", "6162Y"),
            ("b64", "6162YQ", "6162YQ"),
            ("b64", "text!", "text!"),
        ] {
            let row = format!(r#"{{"{key}":["{s}"]}} <=> {{"{key}":["{want}"]}}"#);
            check_values(&r, &[&row]);
        }
        let rows = [
            // One capital letter makes them all so.
            r#"{"a_hex":"61626364fFaa"} => {"a_hex":"7778797AFFAA"}"#,
            // The key is the nearest one.
            r#"{"a_hex":{"x":"7778797a"}} <=> {"a_hex":{"x":"7778797a"}}"#,
        ];
        check_values(&r, &rows);
    }

    #[test]
    fn mounts_and_secret_members() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![
                sub("amy", "user1", Edge::Word),
                sub("secret", "user2", Edge::Word),
            ];
            r.whole_subs = vec![of_kind(Kind::Label, "s3cret", "label1")];
        });
        let rows = [
            // A network mount, fstab's and mountinfo's: nothing of its options.
            r#"[{"type":"cifs","file":"/amy","options":"rw","super_options":""}]
                => [{"type":"cifs","file":"/user1","options":"<mount-options>",
                     "super_options":"<mount-options>"}]"#,
            r#"[{"fstype":"fuse","source":"sshfs#amy@h:","options":"amy","x":"rw"}]
                => [{"fstype":"fuse","source":"sshfs#user1@h:","options":"<mount-options>","x":"rw"}]"#,
            r#"[{"fstype":"cifs","options":["amy"]}] => [{"fstype":"cifs","options":["user1"]}]"#,
            // Another: a secret among them ends where mount options say.
            r#"[{"type":"ext4","spec":"x","options":"password=a\" b,c","password":"x"}]
                => [{"type":"ext4","spec":"x","options":"password=<password> b,c","password":"<password>"}]"#,
            r#"[{"fstype":"ext4","super_options":"uid=amy,pass=a,,b,c"}]
                => [{"fstype":"ext4","super_options":"uid=user1,pass=<password>,c"}]"#,
            // No mount: a value that starts its string runs to the string's end.
            r#"[{"type":"cifs","options":"password=a\" b,c","o":["pass=a b","x pass=a b"]}]
                => [{"type":"cifs","options":"password=<password>",
                     "o":["pass=<password>","x pass=<password> b"]}]"#,
            // Secrets by their key, in any case; only strings with something
            // in them. A key is redacted after it was looked at.
            r#"[{"secret":"s3cret","PassWD":"x","password":"","pass":7,"secrets":"amy"}]
                => [{"user2":"<password>","PassWD":"<password>","password":"","pass":7,"secrets":"user1"}]"#,
            r#"[{"password":["s3cret",{"label":"s3cret"}]}]
                => [{"password":["s3cret",{"label":"label1"}]}]"#,
        ];
        check_values(&r, &rows);
    }

    #[test]
    fn the_os_section_keeps_all_but_its_kernel() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![sub("amy", "user1", Edge::Word), sub("os", "x", Edge::Word)];
            r.nums = vec![(5, 6)];
            r.whole_subs = vec![of_kind(Kind::Hostname, "amy", "host-1")];
        });
        let rows = [
            r#"{"os":{"kernel":"amy","amy":5,"kernel_version":"amy@h","kernel_release":"6-amy"},"n":5}
                => {"x":{"kernel":"amy","amy":5,"kernel_version":"user1@h","kernel_release":"6-user1"},"n":6}"#,
            // Not a string, or not at the top.
            r#"{"os":{"kernel_version":["amy"],"x":{"kernel_release":"amy"}}}
                => {"x":{"kernel_version":["amy"],"x":{"kernel_release":"amy"}}}"#,
            r#"{"os":"amy"} => {"x":"amy"}"#,
            r#"{"host":{"os":{"id":"amy"}}} => {"host":{"x":{"id":"user1"}}}"#,
        ];
        check_values(&r, &rows);
        // Back: the section is known by the key it has.
        let there = r#"{"os":{"id":"user1","kernel_version":"user1"},"n":{"os":{"id":"user1"}}}"#;
        let back = r#"{"os":{"id":"user1","kernel_version":"amy"},"n":{"os":{"id":"amy"}}}"#;
        assert_eq!(r.unredact_value(&parse(there).unwrap()).compact(), back);
    }

    #[test]
    fn patterns_in_blobs() {
        // autorewritten
        let r = redactor(|r| {
            r.bin = vec![
                pattern(b"aabb", b"0000", false),
                pattern(b"aa", b"--", true),
                pattern(b"aa", b"11", false),
                pattern(b"cccc", b"2222", false),
                pattern(b"cc", b"33", false),
                pattern(b"\0\xff", b"aa", false),
            ];
            r.bin_edges.insert(b"cccc".to_vec(), (Edge::Word, false));
        });
        for (b, short, want) in [
            (&b"aabbaaxaab"[..], true, &b"0000--x--b"[..]),
            (b"aabbaaxaab", false, b"000011x11b"),
            (b"a\0\xffaa\0", false, b"aaa11\0"),
            // The edge fits, or the next pattern is tried.
            (b"cccc.ccccc", false, b"2222.3333c"),
            // The neighbours are those of the blob as it was.
            (b"aacccc", true, b"--3333"),
            (b"\0\xffcccc", true, b"aa2222"),
        ] {
            assert_eq!(r.bytes(b, short), want, "{b:?}");
        }
    }

    #[test]
    fn wide_patterns_have_wide_neighbours() {
        // autorewritten
        let (name, to) = (utf16("nas"), utf16("xx1"));
        let with_edge = |edge, wide| {
            redactor(|r| {
                r.bin = vec![pattern(&name, &to, true)];
                r.bin_edges.insert(name.clone(), (edge, wide));
            })
        };
        let r = with_edge(Edge::Word, true);
        for (before, after, fits) in [
            (&b""[..], &b""[..], true),
            (b" \0", b".\0", true),
            (b"1\0", b"", false),
            (b"", b"z\0", false),
            // U+6161 and U+00E9 are no letters to an edge; a lone byte is no
            // character.
            (b"aa", b"aa", true),
            (b"\xe9\0", b"\xe9\0", true),
            (b"a", b"a", true),
            // The character next to it, not one farther on.
            (b"a\0 \0", b" \0a\0", true),
        ] {
            let blob = [before, &name, after].concat();
            let there = [before, if fits { &to } else { &name }, after].concat();
            assert_eq!(r.bytes(&blob, true), there, "{before:?} {after:?}");
            assert_eq!(r.unbytes(&there, true), blob, "{before:?} {after:?}");
        }
        let made = |edge, wide, s| with_edge(edge, wide).bytes(&utf16(s), true);
        assert_eq!(made(Edge::Right, true, "1nas nas1"), utf16("1xx1 nas1"));
        // A narrow one of the same bytes has the NUL of the `1` beside it.
        assert_eq!(made(Edge::Word, false, "1nas"), utf16("1xx1"));
    }

    #[test]
    fn the_longest_stand_in_goes_back() {
        // autorewritten
        let r = redactor(|r| {
            r.bin = vec![
                pattern(b"nas", b"xx1", false),
                pattern(b"NAS", b"xx1", false),
                pattern(b"disk", b"xx12", false),
                pattern(b"DISK", b"xx12", false),
                pattern(b"photo", b"xx123", true),
                pattern(b"0xx1", b"1234", false),
            ];
            r.bin_edges.insert(b"nas".to_vec(), (Edge::Word, false));
        });
        for (b, short, want) in [
            (&b"xx1 xx12 xx123"[..], true, &b"nas disk photo"[..]),
            (b"xx1 xx12 xx123", false, b"nas disk disk3"),
            // Edges are for the way there only.
            (b"axx1axx", false, b"anasaxx"),
            // What came in is not looked at again.
            (b"1234", false, b"0xx1"),
        ] {
            assert_eq!(r.unbytes(b, short), want, "{b:?}");
        }
    }

    /// A 512-byte boot sector with `parts` at their offsets and the serial at
    /// both of its places.
    fn sector(parts: &[(usize, &[u8])], serial: [u8; 4]) -> Vec<u8> {
        let mut s = vec![0; 512];
        s[0] = 0xEB;
        s[510..].copy_from_slice(&[0x55, 0xAA]);
        let serials = [(39, &serial[..]), (67, &serial)];
        for (at, bytes) in serials.iter().chain(parts) {
            s[*at..at + bytes.len()].copy_from_slice(bytes);
        }
        s
    }

    #[test]
    fn fat_serials_in_their_place_only() {
        // autorewritten
        type Part = (usize, &'static [u8]);
        let old = b"\x01\x02\x03\x04";
        let r = redactor(|r| {
            r.bin = vec![
                pattern(b"\x01\x02\x03\x04\xff", b"never", true),
                // No short one, so no serial's; and its edge doesn't fit here.
                pattern(old, b"long", false),
                pattern(old, b"new1", true),
                pattern(old, b"new2", true),
                pattern(b"\x05\x02\x03\x04", b"new1", true),
                pattern(b"new1", b"new3", true),
                pattern(b"new3", b"new4", true),
            ];
            r.bin_edges.insert(old.to_vec(), (Edge::Login, false));
        });
        let (fat16, fat32): (Part, Part) = ((54, b"FAT12"), (82, b"FAT32"));
        for (parts, at) in [
            (vec![fat16], Some(39)),
            (vec![fat32], Some(67)),
            (vec![fat16, fat32], Some(67)),
            (vec![fat32, (0, b"\xe9")], Some(67)),
            (vec![(82, b"FAT16")], None),
            (vec![(54, b"FA")], None),
            (vec![fat32, (0, b"\xe8")], None),
            (vec![fat32, (510, b"\x55\x55")], None),
            (vec![fat32, (510, b"\xaa\xaa")], None),
        ] {
            let image = sector(&parts, *old);
            let mut want = image.clone();
            if let Some(at) = at {
                want[at..at + 4].copy_from_slice(b"new1");
            }
            assert!(r.bytes(&image, false) == want, "{parts:?}");
            assert!(r.unbytes(&want, false) == image, "{parts:?}, back");
        }

        // Every whole sector of an image, each by its own serial, but no part
        // of one, and none that starts elsewhere.
        let [one, new1, new3, new4] =
            [old, b"new1", b"new3", b"new4"].map(|serial| sector(&[fat32], *serial));
        let image = [&one[..], &[0; 512], &one, &new1, &one[..511]].concat();
        let mut want = image.clone();
        for (n, new) in [(0, b"new1"), (2, b"new1"), (3, b"new3")] {
            want[n * 512 + 67..][..4].copy_from_slice(new);
        }
        assert!(r.bytes(&image, false) == want && r.unbytes(&want, false) == image);
        let shifted = [&[0; 16][..], &one].concat();
        assert!(r.bytes(&shifted, false) == shifted);
        // In a load option they go wherever they are, and only once.
        assert!(r.bytes(&new1, true) == new3 && r.unbytes(&new4, true) == new3);
    }

    #[test]
    fn a_load_options_data_in_octal() {
        // autorewritten
        let r = redactor(|r| {
            r.bin = vec![
                pattern(b"\x07nas", b"xx12", true),
                pattern(b"n", b"x", true),
                pattern(b"\xff", b"\x01", false),
                pattern(b"s", b"\xfe", true),
            ];
        });
        for (line, want) in [
            (r"\170\170\061\062\000 xx12", r"\007\156\141\163\000 xx12"),
            // Two runs are two blobs, and é is no escape.
            (r"\170\170éé\061\062", r"\156\156éé\061\062"),
            (r"\001\170\376", r"\377\156\163"),
            // No octal byte: past 377, a digit too few, an 8, an escaped
            // backslash (what is behind it is one).
            (r"\570\400\17 \168\1", r"\570\400\17 \168\1"),
            (r"\\170\", r"\\156\"),
            (r"\n\170\n", r"\n\156\n"),
            // Nothing in it that is a stand-in.
            (r"\101\102 170", r"\101\102 170"),
        ] {
            assert_eq!(r.unredact_optional_data(line), want);
        }
    }

    #[test]
    fn a_load_options_data_as_unicode() {
        // autorewritten
        // ASCII as load has it from its bytes, two to a character.
        let quoted = |s: &str| {
            let units = s.as_bytes().chunks(2);
            let units = units.map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]));
            let text = String::from_utf16(&units.collect::<Vec<_>>()).unwrap();
            format!("'{text}'")
        };
        let r = redactor(|r| {
            r.bin = vec![
                pattern(b"Photos1", b"xxxxxx1", true),
                pattern(&utf16("my nas"), &utf16("xxxx12"), true),
                pattern(&utf16(r"\172\172"), &utf16("xxxxxx34"), true),
                pattern(b"\0\xd8", b"zz", true),
            ];
        });
        let line = |a: &str| format!("efibootmgr -u xxxx12 --unicode {a} --unicode {a}\nxxxx12");
        for (arg, want) in [
            (quoted("LABEL=xxxxxx1 "), quoted("LABEL=Photos1 ")),
            // The last character is one of U+0000 to U+00FF.
            (quoted("LABEL=xxxxxx1"), quoted("LABEL=Photos1")),
            // Quoted where that is needed now.
            ("xxxx12".into(), "'my nas'".into()),
            ("'a xxxx12'".into(), "'a my nas'".into()),
            // What came in is not looked at again.
            ("xxxxxx34".into(), r"'\172\172'".into()),
            // As it was written: nothing in it, or no text any more.
            ("'abc'".into(), "'abc'".into()),
            (quoted("zz"), quoted("zz")),
            (String::new(), String::new()),
        ] {
            assert_eq!(r.unredact_optional_data(&line(&arg)), line(&want));
        }
        let no_flag = "--unicode xxxx12 x--unicode xxxx12 --unicode=xxxx12";
        assert_eq!(r.unredact_optional_data(no_flag), no_flag);
        // The octal runs of the same line go too.
        let both = r.unredact_optional_data(r"\172\172 --unicode xxxx12");
        assert_eq!(both, r"\000\330 --unicode 'my nas'");
    }

    #[test]
    fn leaks_are_originals_where_they_would_go() {
        // autorewritten
        let r = redactor(|r| {
            r.subs = vec![
                sub("tower", "host-4", Edge::Any),
                sub("zelda-pc", "host-1", Edge::Right),
                sub("tower1", "host-2", Edge::Word),
                sub("tower1", "host-3", Edge::Any),
                sub("photos", "label1", Edge::Word),
            ];
            r.whole_subs = vec![of_kind(Kind::Label, "whole-name", "label2")];
        });
        for (text, want) in [
            ("tower whole-name host-1", &[][..]),
            ("xphotosx photosy zelda-pcs", &[]),
            // Behind one in a longer word; once each; in the order of `subs`.
            ("xphotos photos, photos", &["photos"]),
            ("tower1 xzelda-pc xtower1", &["zelda-pc", "tower1"]),
        ] {
            assert_eq!(r.leaks(text), want, "{text}");
        }
    }

    #[test]
    fn the_summary_part_by_part() {
        // autorewritten
        let mut r = redactor(|r| {
            let mut add = |kind, original: &str, pseudonym: &str| {
                r.entries.push(Entry {
                    kind,
                    original: original.into(),
                    pseudonym: pseudonym.into(),
                });
            };
            add(Kind::Secret, "rest:https://u:pw@h/r", "REDACTED1");
            add(Kind::Id, "Mittens", "stripped1");
            add(Kind::Id, "12345678", "10000001");
            add(Kind::Id, "Felix", "stripped2");
            add(Kind::Label, "Mittens' disk", "label1");
            add(Kind::Label, "Photos", "label2");
            // Not an Id: still a user name.
            add(Kind::User, "SirFelix", "stripped1");
            add(Kind::Uuid, "1-2-3", "bc-1");
            // Only the first 8 are looked at, though one of them isn't shown.
            for key in ["/1", "/2", "/Felix", "/4", "/5", "/6", "/7", "/8", "/9"] {
                add(Kind::KeyFile, key, "/k");
            }
            r.stripped = vec!["stripped1".into(), "stripped2".into()];
            r.kept = vec![
                of_kind(Kind::Label, "EFI", "common"),
                of_kind(Kind::Label, "Mittens2", "hidden"),
                of_kind(Kind::User, "Felix", "hidden"),
                of_kind(Kind::Hostname, "localhost", "not Felix"),
                of_kind(Kind::Label, "a\"b", "short"),
            ];
        });
        assert!(!r.is_empty());
        let shown = "\
Redacted (each replaced by the same pseudonym everywhere in the file):
  1 UUIDs and GUIDs
  2 labels: Photos -> label2, ...
  1 user names: ...
  9 key-file paths: /1 -> /k, /2 -> /k, /4 -> /k, /5 -> /k, /6 -> /k, /7 -> /k, /8 -> /k, ...
  2 strings given to strip (--strip-file)
  1 other identifiers (ZFS GUIDs, hostids, disk signatures, FAT/NTFS serials, DUIDs)
  1 repositories and password-file paths: rest:https://u:REDACTED@h/r -> REDACTED1
Kept as they are: sizes, offsets, sector sizes, feature flags, partition and
  filesystem types, device names (sda1, nvme0n1p2), the device topology, disk
  models, pool, VG and LV names, mount points, package versions;
  hostnames: \"localhost\" (not Felix);
  labels: \"EFI\" (common), \"a\\\"b\" (short);
  boot code (GRUB's core.img and the like) apart from identifiers found in it
  as plain bytes: compressed parts of it may still hold a filesystem UUID
";
        assert_eq!(r.summary(true), shown);
        // Without the originals: the same lines, none with a list.
        let counts = shown.lines().map(|line| match line.split_once(": ") {
            Some((count, list)) if list.contains("->") || list == "..." => count,
            _ => line,
        });
        let counts: Vec<&str> = counts.collect();
        assert_eq!(r.summary(false), counts.join("\n") + "\n");

        // Only a stripped string: no line of other identifiers.
        r.entries.retain(|e| e.original == "Felix");
        let stripped = "file):\n  1 strings given to strip (--strip-file)\nKept";
        assert!(r.summary(true).contains(stripped), "{}", r.summary(true));
        // Nothing, but names that were kept; and not even those.
        r.entries.clear();
        assert!(r.is_empty());
        let nothing = "Redacted: nothing (no identifiers found)\nKept";
        assert!(r.summary(true).starts_with(nothing));
        r.kept.clear();
        assert!(r.summary(true).contains("package versions;\n  boot code"));
    }

    /// The lists as a Sealer fills them: a disk's serial in text, whole, in a
    /// load option and in boot code, and all of it back.
    #[test]
    fn a_sealed_dump_there_and_back() {
        // autorewritten
        let serial = "WX12D34567890";
        let option = hex(&utf16(&format!("{serial}\0")));
        let code = base64(format!("root {serial} ").as_bytes());
        let guid = "15105800815207446011";
        let dump = format!(
            r#"{{"os":{{"id":"debian"}},"disks":[{{"serial":"{serial}","path":"/dev/disk/by-id/ata-X_{serial}"}}],"load_option_hex":"{option}","code_b64":"{code}","pool_guid":{guid}}}"#
        );
        let dump = parse(&dump).unwrap();
        let (redacted, r) = redact(&dump);
        let text = redacted.compact();
        for gone in [serial, &option, &code, guid] {
            assert!(!text.contains(gone), "{gone} in {text}");
        }
        assert!(!r.is_empty() && r.leaks(&text).is_empty());
        assert_eq!(r.leaks(&dump.compact()), [guid, serial]);
        assert_eq!(r.unredact_value(&redacted), dump);
    }
}
