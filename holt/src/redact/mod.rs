//! Redaction for bug reports (`bko-holt report-bug`).  GitHub issues are
//! public, and a dump names the machine: its hostname, machine-id, every
//! UUID and GUID, disk serials and WWIDs, labels, user names (in /home
//! paths), key-file paths and MAC addresses.  Each of those gets a
//! pseudonym, the same one everywhere it appears, in every form it takes
//! (upper and lower case, with and without dashes, md's colon form, the
//! device-mapper escaping, GPT's mixed-endian bytes in an EFI load option),
//! so a reference from fstab to a partition, or from a dm name to its LUKS
//! header, still resolves.  Sizes, offsets, feature flags, partition and
//! filesystem types, kernel device names and the topology stay as they are,
//! and so do names that identify no one (an installer's default hostname,
//! labels such as EFI or swap0).  A recovery key and a `password=` item's
//! value (LILO's) are never in a report, `--no-redact` or not.
//!
//! A `Collector` learns the identifiers from one or more dumps (and any
//! extra values, such as a repository URL), then `seal` gives the
//! `Redactor` that rewrites JSON and text with them.  `unredact` maps the
//! pseudonyms back, which is how the tests prove that `load`'s plan of a
//! redacted dump is the plan of the original.

use crate::json::Value;
use std::collections::{BTreeMap, HashMap};

mod collect;
mod scrub;
mod seal;
mod seal_ids;
mod seal_names;
mod spans;
mod tables;

pub use collect::Collector;
pub use scrub::{PASSWORD_MARK, RECOVERY_KEY_MARK, scrub_passwords, scrub_recovery_keys};
pub use tables::{STRIP_MIN, is_b64_key, is_blob_key};

use scrub::scrub_passwords_as;
use spans::{hex_bytes, is_alnum, is_hex};
use tables::{HOST_KEYS, LABEL_KEYS, SERIAL_KEYS, is_hex_blob_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Hostname,
    MachineId,
    Uuid,
    Serial,
    Label,
    User,
    KeyFile,
    Mac,
    /// ZFS GUIDs, hostids, MBR disk signatures, FAT and NTFS serials, DUIDs.
    Id,
    /// A repository, a password file: given on load's command line.
    Secret,
}

impl Kind {
    /// Every kind, in the summary's order (report-bug's `--no-redact` line
    /// names them all from here, so it can't drift).
    pub const ALL: [Self; 10] = [
        Self::Hostname,
        Self::MachineId,
        Self::Uuid,
        Self::Serial,
        Self::Label,
        Self::User,
        Self::KeyFile,
        Self::Mac,
        Self::Id,
        Self::Secret,
    ];

    pub fn plural(self) -> &'static str {
        match self {
            Self::Hostname => "hostnames",
            Self::MachineId => "machine-ids",
            Self::Uuid => "UUIDs and GUIDs",
            Self::Serial => "serial numbers and WWIDs",
            Self::Label => "labels",
            Self::User => "user names",
            Self::KeyFile => "key-file paths",
            Self::Mac => "MAC addresses",
            Self::Id => {
                "other identifiers (ZFS GUIDs, hostids, disk signatures, FAT/NTFS serials, DUIDs)"
            }
            Self::Secret => "repositories and password-file paths",
        }
    }

    /// Whether the summary may print the originals (on the terminal only).
    pub fn shown(self) -> bool {
        matches!(
            self,
            Self::Hostname | Self::Label | Self::User | Self::KeyFile | Self::Serial | Self::Secret
        )
    }
}

/// One identifier: what it was, and what the bundle calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub original: String,
    pub pseudonym: String,
}

/// Where a substitution may match.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    /// Anywhere (long, random-looking forms).
    Any,
    /// Not inside a longer run of letters and digits.
    Word,
    /// Not inside a longer run of hex digits ("0x02290173" and
    /// "02290173-01" hold the signature 02290173; "1102290173" doesn't).
    Hex,
    /// Not followed by a letter or digit ("/system.key" at the end of any
    /// path, not in "/system.keys").
    Right,
    /// Not preceded by one (a serial in FreeBSD's DISK-SERIALp2).
    Left,
}

impl Edge {
    fn fits(self, b: &[u8], i: usize, len: usize) -> bool {
        let edge = |c: u8| match self {
            Self::Any => false,
            Self::Word | Self::Right | Self::Left => is_alnum(c),
            Self::Hex => is_hex(c),
        };
        (self == Self::Right || i == 0 || !edge(b[i - 1]))
            && (self == Self::Left || b.get(i + len).is_none_or(|&c| !edge(c)))
    }
}

#[derive(Clone, Debug)]
struct Sub {
    from: String,
    to: String,
    edge: Edge,
    /// Whether it applies in JSON object keys too.  A string to strip
    /// doesn't: one that is a word bko-holt's documents use as a key
    /// ("disks", "boot") would leave the report's JSON no layout.
    in_keys: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Ident {
    /// 16 bytes in the order the canonical text form prints them.
    Uuid([u8; 16], Kind),
    /// LVM's 32 letters and digits (printed 6-4-4-4-4-4-6).
    Lvm(String),
    /// Hex digits, lower case, without separators; the form first seen.
    Hex(String, String, Kind),
    /// A decimal number and the width of its hex form (16 for ZFS GUIDs as
    /// GRUB prints them, 8 for a hostid).
    Dec(u64, usize),
    Name(Kind, String),
    Path(Kind, String),
    /// A string given to be stripped (report-bug's `--strip-file`): replaced
    /// wherever it appears, as an other identifier.
    Strip(String),
}

/// Rewrites JSON and text with the pseudonyms a `Collector` chose.
#[derive(Default, Debug)]
pub struct Redactor {
    subs: Vec<Sub>,
    /// (from, to, short): byte patterns for decoded boot code and EFI load
    /// options; short ones (8 bytes or fewer) only in EFI load options.
    bin: Vec<(Vec<u8>, Vec<u8>, bool)>,
    nums: Vec<(u64, u64)>,
    pub entries: Vec<Entry>,
    /// (kind, value, why it was kept)
    pub kept: Vec<(Kind, String, String)>,
    whole_subs: Vec<(Kind, String, String)>,
    by_first: HashMap<u8, Vec<usize>>,
    bin_first: HashMap<u8, Vec<usize>>,
    whole: HashMap<String, Vec<(Kind, String)>>,
    back: Vec<(String, String)>,
    back_first: HashMap<u8, Vec<usize>>,
    /// The pseudonyms of report-bug's stripped strings (`Kind::Id` entries
    /// the summary counts on their own line).
    stripped: Vec<String>,
}

impl Redactor {
    fn index(&mut self) {
        self.by_first.clear();
        self.whole.clear();
        for (i, s) in self.subs.iter().enumerate() {
            self.by_first
                .entry(s.from.as_bytes()[0])
                .or_default()
                .push(i);
        }
        self.bin_first.clear();
        for (i, (f, _, _)) in self.bin.iter().enumerate() {
            self.bin_first.entry(f[0]).or_default().push(i);
        }
        for (k, f, t) in &self.whole_subs {
            self.whole
                .entry(f.clone())
                .or_default()
                .push((*k, t.clone()));
        }
        let mut back: BTreeMap<String, String> = BTreeMap::new();
        for s in &self.subs {
            back.entry(s.to.clone()).or_insert_with(|| s.from.clone());
        }
        for (_, f, t) in &self.whole_subs {
            back.entry(t.clone()).or_insert_with(|| f.clone());
        }
        self.back = back.into_iter().collect();
        self.back
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        self.back_first.clear();
        for (i, (to, _)) in self.back.iter().enumerate() {
            self.back_first.entry(to.as_bytes()[0]).or_default().push(i);
        }
    }

    /// Whether there was anything to redact.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `s` with every identifier replaced.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn text(&self, s: &str) -> String {
        self.text_with(s, true, false)
    }

    /// An object key (the topology's are text; EFI variables' hold GUIDs).
    /// Names that are words the dump uses as keys ("data") have no word
    /// substitution, so "`data_offset`" stays.
    /// A string to strip is left out of keys (`Sub::in_keys`).
    fn key(&self, s: &str) -> String {
        self.text_with(s, true, true)
    }

    fn text_with(&self, s: &str, words: bool, key: bool) -> String {
        let s = &scrub_recovery_keys(s);
        // Nor a password, --no-redact or not (RustAudit1 HD1-01).
        let s = &scrub_passwords(s);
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
        String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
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

    /// A redacted copy of a dump (or any JSON).  A dump's `os` section
    /// (os-release) stays as it is: it identifies no one, and `load` checks
    /// it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn value(&self, v: &Value) -> Value {
        match v {
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        (
                            self.key(k),
                            if k == "os" { x.clone() } else { self.val(x, k) },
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
                                x.clone()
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

    fn unbytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        'outer: while i < out.len() {
            for (f, t, s) in &self.bin {
                if (!*s || short) && out[i..].starts_with(t) {
                    out[i..i + t.len()].copy_from_slice(f);
                    i += t.len();
                    continue 'outer;
                }
            }
            i += 1;
        }
        if !short {
            self.fat_serials(&mut out, false);
        }
        out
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
            Value::Str(s) => match self
                .whole
                .get(s)
                .and_then(|ts| ts.iter().find(|(k, _)| kind_key(*k, key)))
            {
                Some((_, t)) => Value::Str(t.clone()),
                None => Value::Str(self.text(&scrub_passwords_as(s, true))),
            },
            Value::UInt(n) => Value::UInt(self.num(*n)),
            Value::Int(n) if *n > 0 => Value::Int(self.num(*n as u64) as i64),
            Value::Arr(a) => Value::Arr(a.iter().map(|x| self.val(x, key)).collect()),
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| (self.key(k), self.val(x, k)))
                    .collect(),
            ),
            other => other.clone(),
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

    /// Identifiers in binary: EFI load options (`short`: their 4-byte MBR
    /// signatures and 6-byte MACs too) and boot code.  Same lengths, so
    /// every offset stays.
    fn bytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        'outer: while i < out.len() {
            for &k in self.bin_first.get(&out[i]).map_or(&[][..], Vec::as_slice) {
                let (f, t, s) = &self.bin[k];
                if (!*s || short) && out[i..].starts_with(f) {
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
                    let list: Vec<String> = es
                        .iter()
                        .take(8)
                        .map(|e| format!("{} -> {}", e.original, e.pseudonym))
                        .collect();
                    s += &format!(
                        ": {}{}",
                        list.join(", "),
                        if es.len() > 8 { ", ..." } else { "" }
                    );
                }
                s.push('\n');
            }
        }
        s += "Kept as they are: sizes, offsets, sector sizes, feature flags, partition and\n";
        s += "  filesystem types, device names (sda1, nvme0n1p2), the device topology, disk\n";
        s += "  models, pool, VG and LV names, mount points, package versions";
        let mut kept: BTreeMap<Kind, Vec<String>> = BTreeMap::new();
        for (k, w, why) in &self.kept {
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

/// Whether a whole-value pseudonym of `kind` applies under `key`.
fn kind_key(kind: Kind, key: &str) -> bool {
    match kind {
        Kind::Hostname => HOST_KEYS.contains(&key),
        Kind::Serial => SERIAL_KEYS.contains(&key),
        Kind::Label => LABEL_KEYS.contains(&key),
        _ => false,
    }
}

/// Redacts one dump on its own.
#[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
pub fn redact(v: &Value) -> (Value, Redactor) {
    let mut c = Collector::new();
    c.learn(v);
    let r = c.seal();
    (r.value(v), r)
}

#[cfg(test)]
mod tests;
