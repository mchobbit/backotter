//! Chooses the pseudonyms.  `Sealer::run` takes what a `Collector` learned,
//! gives each identifier a pseudonym that the input doesn't have, unless it
//! stays as it is (`kept`), and fills the `Redactor` with what replaces what:
//! in text (`subs`, `whole_subs`), in JSON numbers (`nums`) and in blobs
//! (`bin`).  This file has the numbering, the ways to add a replacement, a
//! name's stand-ins in blobs and the order of it all; which forms an
//! identifier has is in `seal_ids` (UUIDs, LVM, hex and decimal ids) and
//! `seal_names` (names, paths, values known by what is around them, strings
//! to strip).

use std::collections::{HashMap, HashSet};

use super::collect::Collector;
use super::redactor::Redactor;
use super::tables::GENERIC_HOSTS;
use super::{Edge, Entry, Ident, Kind, Sub};

pub(super) struct Sealer {
    pub(super) c: Collector,
    /// The input's text, in lower case.
    corpus_lc: String,
    /// `corpus_lc` without '-' and ':': the digits of hex identifiers
    /// whatever their separators.
    corpus_hex: String,
    pub(super) r: Redactor,
    /// The last number `next` tried for each tag.
    counters: HashMap<&'static str, u64>,
    /// (pseudonym, form, length) -> the core of a name's form's stand-in
    /// in blobs (`standin`), lower case, which every prefix, case and
    /// encoding of that form shares.  The key is lower case too, but for a
    /// form that had to have a core for its own case.
    bin_cores: HashMap<(String, String, usize), String>,
    /// The (pad, number) of every core taken so far.  One is used at one
    /// length only: no core may be another's tail (`xx1` and `xxx1`).
    bin_used: HashSet<(char, u64)>,
    /// A label's FreeBSD GEOM node subs (from, to, the label), added by
    /// `run` after every label: one whose node is another label's plain
    /// gpt/, label/ or ufs/ name, or an earlier label's node (GEOM trims
    /// white space and drops byte-order marks, so ` data` is gpt/data),
    /// is left out, so the other label's subs keep its node.
    pub(super) nodes: Vec<(String, String, String)>,
    /// Replaces every name but the key files', whose folders it is for
    /// (`path`): it has them all before the first key file's pseudonym is
    /// made.  A file's own name may be its folder's too (/etc/luks/luks).
    pub(super) names: Redactor,
}

impl Sealer {
    pub(super) fn new(c: Collector) -> Self {
        // autoreviewed: original kept
        let corpus_lc = c.corpus.to_ascii_lowercase();
        let corpus_hex = corpus_lc.replace(['-', ':'], "");
        Self {
            c,
            corpus_lc,
            corpus_hex,
            r: Redactor::default(),
            counters: HashMap::new(),
            bin_cores: HashMap::new(),
            bin_used: HashSet::new(),
            nodes: Vec::new(),
            names: Redactor::default(),
        }
    }

    /// What FORMS makes of TAG's next free number: one whose forms are
    /// nowhere in the input, in any case, so `unredact` can't mistake input
    /// for a pseudonym.  A form of 1 or 2 bytes isn't looked for: it would
    /// be found by chance.
    ///
    /// A hex pseudonym's digits mustn't be there with separators either:
    /// they would be another hex identifier's.  (A redacted dump redacted
    /// again, `check_plan` on a corpus dump: microos's FAT volume ID
    /// BC00-0002 and its protective MBR's bc000001-01, which took bc000002
    /// and so came out as the volume ID's original; M3,
    /// docs/design/aeon.md.)
    pub(super) fn next(
        &mut self,
        tag: &'static str,
        forms: impl Fn(u64) -> Vec<String>,
    ) -> Vec<String> {
        // autorewritten
        let number = self.counters.entry(tag).or_insert(0);
        let in_input = |form: &String| {
            let form = form.to_ascii_lowercase();
            self.corpus_lc.contains(&form) || (tag == "hex" && self.corpus_hex.contains(&form))
        };
        loop {
            *number += 1;
            let made = forms(*number);
            if !made.iter().any(|form| form.len() >= 3 && in_input(form)) {
                return made;
            }
        }
    }

    /// Replaces FROM with TO where EDGE fits, in text, values and object
    /// keys; `unredact` takes TO back to FROM (to the longest, where several
    /// become TO).  Nothing where FROM is empty or is TO, or the same sub is
    /// there.
    pub(super) fn sub(&mut self, from: impl Into<String>, to: impl Into<String>, edge: Edge) {
        let (from, to) = (from.into(), to.into());
        let same = |s: &Sub| s.from == from && s.to == to && s.edge == edge;
        if !self.r.subs.iter().any(same) {
            self.push_sub(from, to, edge, true);
        }
    }

    /// `sub`, for another form of a name only text holds: one that
    /// `unredact` never gives back.  Left out where FROM has any sub.
    pub(super) fn text_form(&mut self, from: impl Into<String>, to: impl Into<String>, edge: Edge) {
        let from = from.into();
        if !self.r.subs.iter().any(|s| s.from == from) {
            self.push_sub(from, to.into(), edge, false);
        }
    }

    /// Adds a sub, unless it would change nothing.
    fn push_sub(&mut self, from: String, to: String, edge: Edge, maps_back: bool) {
        // autorewritten
        if !from.is_empty() && from != to {
            self.r.subs.push(Sub {
                from,
                to,
                edge,
                in_keys: true,
                maps_back,
            });
        }
    }

    /// Replaces FROM only as the whole value of one of KIND's keys (a short
    /// label, a hostname that is also a word the dump uses).  The first TO
    /// stands; `unredact` takes it back.
    pub(super) fn whole(&mut self, kind: Kind, from: &str, to: &str) {
        let subs = &mut self.r.whole_subs;
        let known = subs.iter().any(|(k, f, _)| *k == kind && f == from);
        if !known && !from.is_empty() && from != to {
            subs.push((kind, from.to_string(), to.to_string()));
        }
    }

    /// Whether FROM is replaced wherever it is a word.
    pub(super) fn word_sub(&self, from: &str) -> bool {
        self.r
            .subs
            .iter()
            .any(|s| s.from == from && s.edge == Edge::Word)
    }

    /// Lists an identifier with its pseudonym: for the summary, and to see
    /// whether one has a pseudonym already.
    pub(super) fn entry(
        &mut self,
        kind: Kind,
        original: impl Into<String>,
        pseudonym: impl Into<String>,
    ) {
        // autoreviewed: original kept
        self.r.entries.push(Entry {
            kind,
            original: original.into(),
            pseudonym: pseudonym.into(),
        });
    }

    /// Lists a value that stays as it is, with the first reason given.
    pub(super) fn kept(&mut self, kind: Kind, what: &str, why: &str) {
        if !self.r.kept.iter().any(|(k, w, _)| *k == kind && w == what) {
            self.r.kept.push((kind, what.to_string(), why.to_string()));
        }
    }

    pub(super) fn bin(&mut self, from: Vec<u8>, to: Vec<u8>, short: bool) -> bool {
        if from != to && !self.r.bin.iter().any(|(f, _, _)| *f == from) {
            self.r.bin.push((from, to, short));
            return true;
        }
        false
    }

    /// A name's bytes in a blob: an EFI load option's UTF-16 description
    /// (OVMF's "UEFI QEMU NVMe Ctrl SERIAL 1", a firmware's USB or SATA
    /// entry with its disk's serial), its optional data, an overlay path's
    /// bytes, boot code's embedded config (GRUB's search.fs_label).  A blob
    /// keeps its length and every offset in it, so the name's stand-in has
    /// the name's length (`standin`), which the pseudonym seldom has
    /// (serial1 for a 13-character serial: deepin25's HoltTest2 dump).
    /// The name as it is, in lower and in upper case, each as UTF-8 and as
    /// UTF-16LE.  Where that is 8 bytes or more (as `ascii_bin`), anywhere
    /// in any blob; 4 to 7 bytes (a 5-letter label in a load option's
    /// ASCII optional data, a 3-letter hostname in UTF-16), only in EFI
    /// load options and only as a word (`Redactor::bin_edges`), as text
    /// has it.  Each stand-in maps back in text too: load writes a load
    /// option's optional data into its plan as text.
    pub(super) fn name_bin(&mut self, orig: &str, pseudo: &str) {
        self.name_bin_after("", orig, pseudo, None);
    }

    /// `name_bin` of ORIG after PRE ("LABEL=", "/home/"), where text has
    /// the name only there (one too short to be a word): PRE stays, the
    /// name gets a stand-in of its length, and the form matches only
    /// where EDGE fits, as its text sub does.  EDGE None: anywhere, or as
    /// a word where the form is shorter than 8 bytes.
    pub(super) fn name_bin_after(
        &mut self,
        pre: &str,
        orig: &str,
        pseudo: &str,
        edge: Option<Edge>,
    ) {
        let mut forms: Vec<String> = vec![orig.to_string()];
        for f in [orig.to_ascii_lowercase(), orig.to_ascii_uppercase()] {
            if !forms.contains(&f) {
                forms.push(f);
            }
        }
        for f in forms {
            let full = format!("{pre}{f}");
            for wide in [false, true] {
                let enc = |s: &str| {
                    if wide {
                        utf16le(s)
                    } else {
                        s.as_bytes().to_vec()
                    }
                };
                let from = enc(&full);
                if from.len() < 4 || self.r.bin.iter().any(|(x, _, _)| *x == from) {
                    continue;
                }
                let short = from.len() < 8;
                let edge = edge.or(short.then_some(Edge::Word));
                let n = if wide {
                    f.encode_utf16().count()
                } else {
                    f.len()
                };
                let Some(t) = self.standin(pre, &f, pseudo, n, wide) else {
                    continue;
                };
                let t = format!("{pre}{t}");
                if self.bin(from.clone(), enc(&t), short) {
                    if let Some(e) = edge {
                        self.r.bin_edges.insert(from, (e, wide));
                    }
                    if !self.r.bin_text.iter().any(|(_, x)| *x == t) {
                        self.r.bin_text.push((full.clone(), t));
                    }
                }
            }
        }
    }

    /// N ASCII characters to stand for FORM (one of a name's forms, whose
    /// pseudonym is PSEUDO) after PRE in a blob: the pseudonym padded with
    /// x's (`serial1xxxxxx`), or where it is longer than N (or not ASCII),
    /// x's and a number (`xxx1`, `bin_core`), the same for all of the
    /// name's forms of that length (`bin_cores`); in FORM's case (lower,
    /// upper, or the first letter upper for mixed case), so a name's
    /// forms have stand-ins of their own.  Not one (after PRE) a blob,
    /// the text, or another name's stand-in has already: `unbytes` and
    /// `unredact` take it back to FORM only.  `wide`: the stand-in goes in
    /// as UTF-16LE.
    fn standin(
        &mut self,
        pre: &str,
        form: &str,
        pseudo: &str,
        n: usize,
        wide: bool,
    ) -> Option<String> {
        let up = form.bytes().any(|c| c.is_ascii_uppercase());
        let low = form.bytes().any(|c| c.is_ascii_lowercase());
        let shape = |s: &str| -> String {
            let l = s.to_ascii_lowercase();
            if up && !low {
                l.to_ascii_uppercase()
            } else if up {
                l[..1].to_ascii_uppercase() + &l[1..]
            } else {
                l
            }
        };
        let pad = if up && !low { "X" } else { "x" };
        let full_form = format!("{pre}{form}");
        let taken = |s: &Self, t: &str| {
            let t = format!("{pre}{t}");
            let b = if wide {
                utf16le(&t)
            } else {
                t.as_bytes().to_vec()
            };
            s.r.bin.iter().any(|(f, x, _)| *f == b || *x == b)
                || s.r.bin_text.iter().any(|(f, x)| *x == t && *f != full_form)
                || s.c.blobs.iter().any(|h| crate::bytes::contains(h, &b))
                || s.corpus_lc.contains(&t.to_ascii_lowercase())
        };
        if pseudo.is_ascii() && !pseudo.is_empty() && pseudo.len() <= n {
            let t = shape(&format!("{pseudo}{}", pad.repeat(n - pseudo.len())));
            if !taken(self, &t) {
                return Some(t);
            }
        }
        // The name's own core, after another prefix or in another case
        // or encoding: one number for all of a name's forms of N
        // characters, not one each (one 3-letter label had some 70).  A
        // form whose case can't show in it (`x10` is X10 for Bcd and for
        // BCD) has one of its own, kept under the form as it is.
        let keys = [
            (pseudo.to_ascii_lowercase(), form.to_ascii_lowercase(), n),
            (pseudo.to_ascii_lowercase(), form.to_string(), n),
        ];
        for key in &keys {
            if let Some(c) = self.bin_cores.get(key) {
                let t = shape(c);
                if !taken(self, &t) {
                    return Some(t);
                }
            }
        }
        // Else the first core of N characters whose pad and number no
        // other core has.
        let mut k = 0;
        loop {
            let (c, id) = bin_core(n, k)?;
            k += 1;
            if self.bin_used.contains(&id) {
                continue;
            }
            let t = shape(&c);
            if !taken(self, &t) {
                self.bin_used.insert(id);
                let [lc, exact] = keys;
                let key = if self.bin_cores.contains_key(&lc) {
                    exact
                } else {
                    lc
                };
                self.bin_cores.insert(key, c);
                return Some(t);
            }
        }
    }

    pub(super) fn ascii_bin(&mut self, from: &str, to: &str) {
        if from.len() == to.len() && from.len() >= 8 {
            self.bin(from.as_bytes().to_vec(), to.as_bytes().to_vec(), false);
            self.bin(utf16le(from), utf16le(to), false);
        }
    }

    pub(super) fn run(mut self) -> Redactor {
        let key_file = |i: &Ident| matches!(i, Ident::Path(Kind::KeyFile, _));
        if self.c.idents.iter().any(key_file) {
            let mut others = self.c.clone();
            others.idents.retain(|i| !key_file(i));
            self.names = Self::new(others).run();
        }
        let idents = std::mem::take(&mut self.c.idents);
        // Hostnames first: a label or VG name that holds one (md's
        // "host:0", Rocky's "rl_host") is redacted through it.
        let mut hosts: Vec<String> = Vec::new();
        for id in &idents {
            if let Ident::Name(Kind::Hostname, h) = id {
                if self.generic_host(h) {
                    self.kept(Kind::Hostname, h, "an installer's or the system's default");
                } else if !hosts.contains(h) {
                    hosts.push(h.clone());
                }
            }
        }
        // Longest first, so "deb13.lan" is named before "deb13".
        hosts.sort_by_key(|h| std::cmp::Reverse(h.len()));
        for h in &hosts {
            self.name(Kind::Hostname, h, "host");
        }
        // Decimal GUIDs and hostids before hex ids: a hostid's hex form is
        // the same identifier.
        for id in &idents {
            if let Ident::Dec(n, w) = id {
                self.dec(*n, *w);
            }
        }
        // A keyed value last: one also learned whole (a path) keeps that
        // pseudonym, and the path's own replacement is still made.  An
        // address before them: one that is a label too keeps the label's
        // (LABEL=zelda@example.org).  A string to strip after all: one that
        // is a name too has the name's pseudonym where it is a word.
        let mut idents = idents;
        idents.sort_by_key(|i| match i {
            Ident::Strip(_) => 3,
            Ident::Keyed(..) => 2,
            Ident::Name(Kind::Address, _) => 1,
            _ => 0,
        });
        for id in idents {
            match id {
                Ident::Name(Kind::Hostname, _) | Ident::Dec(..) => {}
                Ident::Uuid(b, kind) => self.uuid(b, kind),
                Ident::Lvm(s) => self.lvm(&s),
                Ident::Hex(d, form, kind) => self.hex(&d, &form, kind),
                Ident::Name(Kind::Label, l) => self.label(&l, &hosts),
                Ident::Name(Kind::User, u) => {
                    if self.c.os_words.contains(&u.to_ascii_lowercase()) {
                        self.kept(Kind::User, &u, "the system's own name");
                    } else {
                        self.name(Kind::User, &u, "user");
                    }
                }
                Ident::Name(Kind::Serial, s) => self.name(Kind::Serial, &s, "serial"),
                Ident::Name(Kind::Address, a) => {
                    if !self.word_sub(&a) {
                        self.name(Kind::Address, &a, "address");
                        self.unspaced(&a);
                    }
                }
                Ident::Name(k, s) => self.name(k, &s, "name"),
                Ident::Path(k, p) => self.path(k, &p),
                Ident::Keyed(k, v, forms) => self.keyed(k, &v, &forms),
                Ident::Strip(t) => self.strip(&t),
            }
        }
        let labels: Vec<String> = self
            .r
            .entries
            .iter()
            .filter(|e| e.kind == Kind::Label)
            .map(|e| e.original.clone())
            .collect();
        let mut taken: Vec<String> = Vec::new();
        for (f, t, orig) in std::mem::take(&mut self.nodes) {
            let plain = labels.iter().any(|l| {
                *l != orig
                    && ["gpt/", "label/", "ufs/"]
                        .iter()
                        .any(|p| f == format!("{p}{l}"))
            });
            if !plain && !taken.contains(&f) {
                taken.push(f.clone());
                self.sub(f, t, Edge::Word);
            }
        }
        // Longest first; ties in a stable order.
        self.r.subs.sort_by(|a, b| {
            b.from
                .len()
                .cmp(&a.from.len())
                .then_with(|| a.from.cmp(&b.from))
        });
        self.r.bin.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        self.r.index();
        self.r
    }

    pub(super) fn generic_host(&self, h: &str) -> bool {
        let l = h.to_ascii_lowercase();
        GENERIC_HOSTS.contains(&l.as_str())
            || self.c.os_words.contains(&l)
            || l.starts_with("localhost")
    }
}

/// S as UTF-16LE: how EFI load options hold text.
pub(super) fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The Kth lower-case core of N characters for a name's stand-in in a
/// blob, with its (pad, number): a pad letter and a number (`xx1` ..
/// `x99`, then `qq1` .. and six more pads), or for one character, a pad
/// letter alone (number 0).  None past the last: 8 cores of one
/// character, 72 of two, 792 of three.
fn bin_core(n: usize, k: u64) -> Option<(String, (char, u64))> {
    const PADS: &[u8] = b"xqzjkvwy";
    if n == 0 {
        return None;
    }
    if n == 1 {
        let p = *PADS.get(usize::try_from(k).ok()?)? as char;
        return Some((p.to_string(), (p, 0)));
    }
    // Numbers of up to N-1 digits: 10^(N-1) - 1 of them for each pad.
    let per = u32::try_from(n - 1)
        .ok()
        .and_then(|d| 10u64.checked_pow(d))
        .map_or(u64::MAX, |p| p - 1);
    let pad = *PADS.get(usize::try_from(k / per).ok()?)? as char;
    let num = k % per + 1;
    let digits = num.to_string();
    Some((
        format!("{}{digits}", pad.to_string().repeat(n - digits.len())),
        (pad, num),
    ))
}
