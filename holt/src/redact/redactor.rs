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
