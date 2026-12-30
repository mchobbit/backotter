//! Chooses the pseudonyms.  `Sealer::run` takes what a `Collector` learned,
//! gives each identifier a pseudonym that the input doesn't have, unless it
//! stays as it is (`kept`), and fills the `Redactor` with what replaces what:
//! in text (`subs`, `whole_subs`), in JSON numbers (`nums`) and in blobs
//! (`bin`).  This file has the numbering, the ways to add a replacement, a
//! name's stand-ins in blobs and the order of it all; which forms an
//! identifier has is in `seal_ids` (UUIDs, LVM, hex and decimal ids) and
//! `seal_names` (names, paths, values known by what is around them, strings
//! to strip).

use std::cmp::Reverse;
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
    /// (from, to, the label): the labels' FreeBSD GEOM nodes, which `run`
    /// makes subs of once it has every label (`node_subs`).
    pub(super) nodes: Vec<(String, String, String)>,
    /// Replaces every name but the key files', whose folders it is for
    /// (`path`).  `run` makes it first (`all_but_key_files`); empty where
    /// there is no key file.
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
}

impl Sealer {
    /// Replaces the bytes FROM with TO in blobs.  SHORT: only in those given
    /// in hex (EFI load options) and as a FAT boot sector's serial
    /// (`Redactor::fat_serials`), as so few bytes match by chance elsewhere.
    /// False where nothing was added: FROM has a replacement, or is TO.
    pub(super) fn bin(&mut self, from: Vec<u8>, to: Vec<u8>, short: bool) -> bool {
        let new = from != to && !self.r.bin.iter().any(|(f, _, _)| *f == from);
        if new {
            self.r.bin.push((from, to, short));
        }
        new
    }

    /// A name's bytes in a blob: an EFI load option's UTF-16 description
    /// (OVMF's `UEFI QEMU NVMe Ctrl SERIAL 1`, a firmware's USB or SATA
    /// entry with its disk's serial), its optional data, an overlay path's
    /// bytes, boot code's embedded config (GRUB's `search.fs_label`).  A blob
    /// keeps its length and every offset in it, so the name's stand-in has
    /// the name's length (`standin`), which the pseudonym seldom has
    /// (serial1 for a 13-character serial: deepin25's `HoltTest2` dump).
    ///
    /// The name as it is, in lower and in upper case, each as UTF-8 and as
    /// UTF-16LE.  Where that is 8 bytes or more (as `ascii_bin`), anywhere
    /// in any blob; 4 to 7 bytes (a 5-letter label in a load option's
    /// ASCII optional data, a 3-letter hostname in UTF-16), only as `bin`'s
    /// SHORT and only as a word (`Redactor::bin_edges`), as text has it;
    /// fewer, nowhere.  Each stand-in maps back in text too: load writes a
    /// load option's optional data into its plan as text.
    pub(super) fn name_bin(&mut self, orig: &str, pseudo: &str) {
        self.name_bin_after("", orig, pseudo, None);
    }

    /// `name_bin` of ORIG after PRE ("LABEL=", "/home/"), where text has
    /// the name only there (one too short to be a word, or a word the dump
    /// or the system uses): PRE stays and counts in the 4 and 8 bytes, the
    /// name gets a stand-in of its length, and the form matches only where
    /// EDGE fits, as its text sub does.  EDGE None: as `name_bin` says.
    pub(super) fn name_bin_after(
        &mut self,
        pre: &str,
        orig: &str,
        pseudo: &str,
        edge: Option<Edge>,
    ) {
        // autorewritten
        let mut forms = vec![orig.to_string()];
        for form in [orig.to_ascii_lowercase(), orig.to_ascii_uppercase()] {
            if !forms.contains(&form) {
                forms.push(form);
            }
        }
        for form in forms {
            let full = format!("{pre}{form}");
            for wide in [false, true] {
                let from = encoded(&full, wide);
                // Known already: no stand-in is used up for it.
                if from.len() < 4 || self.r.bin.iter().any(|(f, _, _)| *f == from) {
                    continue;
                }
                let Some(to) = self.standin(pre, &form, pseudo, wide) else {
                    continue;
                };
                let short = from.len() < 8;
                if !self.bin(from.clone(), encoded(&to, wide), short) {
                    continue;
                }
                if let Some(edge) = edge.or(short.then_some(Edge::Word)) {
                    self.r.bin_edges.insert(from, (edge, wide));
                }
                if !self.r.bin_text.iter().any(|(_, t)| *t == to) {
                    self.r.bin_text.push((full.clone(), to));
                }
            }
        }
    }

    /// PRE and the stand-in for FORM, one of the forms of the name whose
    /// pseudonym is PSEUDO.  The stand-in is ASCII, as long as FORM in a
    /// blob (WIDE: as UTF-16LE) and in FORM's case, so a name's forms have
    /// stand-ins of their own.  It is the first of these that isn't taken
    /// (`standin_taken`):
    ///
    /// 1. the pseudonym padded with x's (`serial1xxxxxx`), unless it is
    ///    longer than FORM, empty or not ASCII;
    /// 2. the core FORM got before (`bin_cores`), after another prefix or
    ///    in another case or encoding: one for all of these, not one each
    ///    (one 3-letter label had some 70);
    /// 3. the next core (`cores`: `xxx1`) whose pad and number no other core
    ///    has, FORM's own from then on.
    ///
    /// None when the cores run out: FORM stays as it is in blobs.
    fn standin(&mut self, pre: &str, form: &str, pseudo: &str, wide: bool) -> Option<String> {
        // autorewritten
        let len = if wide {
            form.encode_utf16().count()
        } else {
            form.len()
        };
        let full = format!("{pre}{form}");
        let in_place = |s: &str| format!("{pre}{}", in_case_of(form, s));
        let free = |to: &String| !self.standin_taken(to, &full, wide);

        // 1.  Not by a width in `format!`: one over 65,535 panics.
        let fits = pseudo.is_ascii() && (1..=len).contains(&pseudo.len());
        let padded = fits.then(|| format!("{pseudo}{}", "x".repeat(len - pseudo.len())));
        // 2.  Two forms may look alike in a core (`x10` is X10 for Bcd and
        // for BCD): the second needs another, kept for its own case.
        let name = pseudo.to_ascii_lowercase();
        let any_case = (name.clone(), form.to_ascii_lowercase(), len);
        let own_case = (name, form.to_string(), len);
        let had = [&any_case, &own_case]
            .into_iter()
            .filter_map(|key| self.bin_cores.get(key));
        let known = padded.iter().chain(had).map(|s| in_place(s)).find(free);
        if known.is_some() {
            return known;
        }

        // 3.
        let (core, id) =
            cores(len).find(|(core, id)| !self.bin_used.contains(id) && free(&in_place(core)))?;
        let to = in_place(&core);
        let key = if self.bin_cores.contains_key(&any_case) {
            own_case
        } else {
            any_case
        };
        self.bin_cores.insert(key, core);
        self.bin_used.insert(id);
        Some(to)
    }

    /// Whether TO can't stand for FULL (a form with its prefix): a blob or
    /// the text (in any case) has it, or it is another form or another's
    /// stand-in.  `unbytes` and `unredact` must take it back to FULL only.
    fn standin_taken(&self, to: &str, full: &str, wide: bool) -> bool {
        let bytes = encoded(to, wide);
        let in_blob = |blob: &Vec<u8>| crate::bytes::contains(blob, &bytes);
        let r = &self.r;
        r.bin.iter().any(|(f, t, _)| *f == bytes || *t == bytes)
            || r.bin_text.iter().any(|(f, t)| t == to && f != full)
            || self.c.blobs.iter().any(in_blob)
            || self.corpus_lc.contains(&to.to_ascii_lowercase())
    }

    /// An identifier's text in blobs, as UTF-8 and as UTF-16LE, where its
    /// pseudonym is as long; under 8 bytes it would match by chance.
    pub(super) fn ascii_bin(&mut self, from: &str, to: &str) {
        if from.len() == to.len() && from.len() >= 8 {
            for wide in [false, true] {
                self.bin(encoded(from, wide), encoded(to, wide), false);
            }
        }
    }
}

/// S as UTF-16LE: how EFI load options hold text.
pub(super) fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// S as a blob holds it: UTF-16LE where WIDE, else UTF-8.
fn encoded(s: &str, wide: bool) -> Vec<u8> {
    if wide {
        utf16le(s)
    } else {
        s.as_bytes().to_vec()
    }
}

/// S, a core or a padded pseudonym, in FORM's case: upper, lower (also where
/// FORM has no ASCII letter), or for mixed case, lower with the first
/// character upper (a key file's path starts with '/': there it can't show).
fn in_case_of(form: &str, s: &str) -> String {
    // autorewritten
    let upper = form.bytes().any(|c| c.is_ascii_uppercase());
    let lower = form.bytes().any(|c| c.is_ascii_lowercase());
    if upper && !lower {
        return s.to_ascii_uppercase();
    }
    let mut out = s.to_ascii_lowercase();
    if upper {
        out[..1].make_ascii_uppercase();
    }
    out
}

/// The lower-case cores of LEN characters, each with its (pad, number): a
/// pad letter, repeated, and a number (`xx1` .. `x99`, then `qq1` .. and
/// six more pads); of one character, the pad letter alone (number 0).  So
/// there are 8 of one character, 72 of two, 792 of three.
fn cores(len: usize) -> impl Iterator<Item = (String, (char, u64))> {
    // autorewritten
    let pads = if len == 0 { "" } else { "xqzjkvwy" };
    let numbers = if len <= 1 {
        0..=0
    } else {
        // At least one pad letter stays.
        let digits = u32::try_from(len - 1).unwrap_or(u32::MAX);
        1..=10u64.saturating_pow(digits) - 1
    };
    let core = move |pad: char, number: u64| {
        let digits = match number {
            0 => String::new(),
            _ => number.to_string(),
        };
        let padding = pad.to_string().repeat(len - digits.len());
        (padding + &digits, (pad, number))
    };
    pads.chars()
        .flat_map(move |pad| numbers.clone().map(move |number| core(pad, number)))
}

impl Sealer {
    /// The `Redactor` for everything the `Collector` learned.  The order
    /// counts, as an identifier can be, or hold, another: hostnames first,
    /// then the rest by `turn`, the labels' FreeBSD nodes last.
    pub(super) fn run(mut self) -> Redactor {
        // autorewritten
        self.names = self.all_but_key_files();
        let mut idents = std::mem::take(&mut self.c.idents);
        // A label or VG name that holds a hostname (md's "host:0", Rocky's
        // "rl_host") is redacted through it.
        let mut hosts: Vec<String> = Vec::new();
        for ident in &idents {
            if let Ident::Name(Kind::Hostname, host) = ident {
                if self.generic_host(host) {
                    let why = "an installer's or the system's default";
                    self.kept(Kind::Hostname, host, why);
                } else {
                    hosts.push(host.clone());
                }
            }
        }
        // Longest first, so "deb13.lan" is named before "deb13".
        hosts.sort_by_key(|host| Reverse(host.len()));
        for host in &hosts {
            self.name(Kind::Hostname, host, "host");
        }
        idents.sort_by_key(turn);
        for ident in &idents {
            self.assign(ident, &hosts);
        }
        self.node_subs();

        // Longest first: the redactor takes the first that matches.  Ties in
        // a stable order.
        self.r.subs.sort_by(|a, b| {
            let longer = b.from.len().cmp(&a.from.len());
            longer.then_with(|| a.from.cmp(&b.from))
        });
        self.r.bin.sort_by_key(|(from, _, _)| Reverse(from.len()));
        self.r.index();
        self.r
    }

    /// What `run` makes of everything but the key files, for `names`: a key
    /// file's folder may hold any of the names, also those that come after
    /// it.  Without the key files' own names, as a file's may be its
    /// folder's too (/etc/luks/luks), which stays.
    fn all_but_key_files(&self) -> Redactor {
        let key_file = |ident: &Ident| matches!(ident, Ident::Path(Kind::KeyFile, _));
        if !self.c.idents.iter().any(key_file) {
            // The rest costs a second run.
            return Redactor::default();
        }
        let mut others = self.c.clone();
        others.idents.retain(|ident| !key_file(ident));
        Self::new(others).run()
    }

    /// Gives one identifier its pseudonym, or keeps it.  HOSTS: the
    /// hostnames that have theirs.
    fn assign(&mut self, ident: &Ident, hosts: &[String]) {
        // autorewritten
        match ident {
            Ident::Name(Kind::Hostname, _) => {} // `run` has done them all.
            Ident::Name(Kind::Label, label) => self.label(label, hosts),
            Ident::Name(Kind::User, user) => {
                if self.c.os_words.contains(&user.to_ascii_lowercase()) {
                    self.kept(Kind::User, user, "the system's own name");
                } else {
                    self.name(Kind::User, user, "user");
                }
            }
            Ident::Name(Kind::Serial, serial) => self.name(Kind::Serial, serial, "serial"),
            Ident::Name(Kind::Address, address) => {
                if !self.word_sub(address) {
                    self.name(Kind::Address, address, "address");
                    self.unspaced(address);
                }
            }
            Ident::Name(kind, name) => self.name(*kind, name, "name"),
            Ident::Dec(number, width) => self.dec(*number, *width),
            Ident::Uuid(bytes, kind) => self.uuid(*bytes, *kind),
            Ident::Lvm(id) => self.lvm(id),
            Ident::Hex(digits, form, kind) => self.hex(digits, form, *kind),
            Ident::Path(kind, path) => self.path(*kind, path),
            Ident::Keyed(kind, value, forms) => self.keyed(*kind, value, forms),
            Ident::Strip(string) => self.strip(string),
        }
    }

    /// Adds the subs of the labels' GEOM nodes (`nodes`).  GEOM trims white
    /// space and drops byte-order marks, so the label ` data` is gpt/data
    /// too: a node that is another label's plain gpt/, label/ or ufs/ name,
    /// or an earlier label's node, is left out and stays that label's.
    fn node_subs(&mut self) {
        // autorewritten
        let mut done: HashSet<String> = HashSet::new();
        for (node, to, label) in std::mem::take(&mut self.nodes) {
            let plain = ["gpt/", "label/", "ufs/"]
                .iter()
                .find_map(|dir| node.strip_prefix(dir));
            let is_other_label = |e: &Entry| {
                e.kind == Kind::Label && e.original != label && Some(e.original.as_str()) == plain
            };
            if !self.r.entries.iter().any(is_other_label) && done.insert(node.clone()) {
                self.sub(node, to, Edge::Word);
            }
        }
    }

    /// Whether H names no one, and so stays: an installer's default, a word
    /// the system calls itself, or anything that starts with localhost.
    pub(super) fn generic_host(&self, h: &str) -> bool {
        let h = h.to_ascii_lowercase();
        GENERIC_HOSTS.contains(&h.as_str())
            || self.c.os_words.contains(&h)
            || h.starts_with("localhost")
    }
}

/// When `run` comes to an identifier, after the hostnames: the lowest first,
/// those of one turn in the order they were learned.
fn turn(ident: &Ident) -> u8 {
    // autorewritten
    match ident {
        // Decimal GUIDs and hostids before hex ids: a hostid's hex form is
        // the same identifier.
        Ident::Dec(..) => 0,
        // After the labels: one that is a label too keeps the label's
        // pseudonym (LABEL=zelda@example.org).
        Ident::Name(Kind::Address, _) => 2,
        // After the names and paths: one also learned whole keeps that
        // pseudonym (a path's own replacement is still made), and a name
        // replaced as a word needs no forms.
        Ident::Keyed(..) => 3,
        // After all: one that is a name too has the name's pseudonym where
        // it is a word.
        Ident::Strip(_) => 4,
        // Labels and all the rest.
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Edge, Entry, Ident, Kind, collect::Collector, redactor::Redactor};
    use super::{Sealer, utf16le};

    /// A `Sealer` for an input with TEXT, and with BLOB in a blob.
    fn sealer(text: &str, blob: &[u8]) -> Sealer {
        let mut c = Collector::new();
        c.see_text(text);
        c.blobs.push(blob.to_vec());
        Sealer::new(c)
    }

    /// The text subs as "FROM>TO EDGE", and "text only" where TO never maps
    /// back.
    fn subs(r: &Redactor) -> Vec<String> {
        let subs = r.subs.iter().inspect(|s| assert!(s.in_keys));
        subs.map(|s| {
            let only = if s.maps_back { "" } else { " text only" };
            format!("{}>{} {:?}{only}", s.from, s.to, s.edge)
        })
        .collect()
    }

    /// The blob subs as "FROM>TO", then "wide" for UTF-16LE, "short" for
    /// `bin`'s SHORT, and the edge.  "&" stands for the pair before, in its
    /// other encoding.
    fn bins(r: &Redactor) -> String {
        let (mut out, mut last) = (String::new(), String::new());
        for (from, to, short) in &r.bin {
            let wide = to.contains(&0);
            let text = |b: &[u8]| -> String {
                if wide {
                    b.chunks(2).map(|c| char::from(c[0])).collect()
                } else {
                    String::from_utf8(b.to_vec()).unwrap()
                }
            };
            let pair = format!("{}>{}", text(from), text(to));
            if pair == last {
                out += " &";
            } else {
                out += if last.is_empty() { "" } else { ", " };
                out += &pair;
            }
            out += if wide { " wide" } else { "" };
            out += if *short { " short" } else { "" };
            if let Some((edge, edge_wide)) = r.bin_edges.get(from) {
                assert_eq!(*edge_wide, wide, "{pair}");
                out = format!("{out} {edge:?}");
            }
            last = pair;
        }
        out
    }

    #[test]
    fn next_skips_the_numbers_the_input_has() {
        for (tag, input, want) in [
            ("label", "", "0001"),
            ("label", "a 0001", "0002"),
            ("label", "x0001y 0002 0004", "0003"),
            ("label", "00-01 00:02", "0001"),
            ("hex", "00-01 00:02 0-0-0:3", "0004"),
            ("hex", "0001", "0002"),
        ] {
            let got = sealer(input, b"").next(tag, |n| vec![format!("{n:04}")]);
            assert_eq!(got, [want], "{tag} in {input:?}");
        }
        // Any form counts, in any case, but for one of 1 or 2 characters.
        let forms = |n| vec![format!("v{n}"), format!("Ab{n}"), format!("cd-{n}")];
        let mut s = sealer("v1 v3 aB1 CD-2", b"");
        assert_eq!(s.next("a", forms), ["v3", "Ab3", "cd-3"]);
        // Each tag counts on its own, and on from its last number.
        assert_eq!(s.next("a", forms), ["v4", "Ab4", "cd-4"]);
        assert_eq!(s.next("b", |n| vec![n.to_string()]), ["1"]);
        assert_eq!(s.next("a", |n| vec![n.to_string()]), ["5"]);
    }

    #[test]
    fn a_replacement_is_added_once() {
        let mut s = sealer("", b"");
        s.sub("l", "b", Edge::Left);
        for pair in ["=x", "same=same", "a=b", "a=b", "a=c", "w=v"] {
            let (from, to) = pair.split_once('=').unwrap();
            s.sub(from, to, Edge::Word);
            s.whole(Kind::Label, from, to);
            s.kept(Kind::Label, from, to);
        }
        s.sub("a", "b", Edge::Left);
        s.sub("l", "b", Edge::Left);
        // A text form only where the name has no sub of any kind.
        for (from, to) in [("l", "z"), ("", "z"), ("t", "t"), ("t", "u"), ("t", "z")] {
            s.text_form(from, to, Edge::Right);
        }
        let want = "l>b Left, a>b Word, a>c Word, w>v Word, a>b Left, t>u Right text only";
        assert_eq!(subs(&s.r).join(", "), want);
        assert_eq!(["w", "l", "v"].map(|w| s.word_sub(w)), [true, false, false]);

        // Another kind has its own.
        s.whole(Kind::Serial, "a", "c");
        s.kept(Kind::Serial, "a", "c");
        let show = |list: &[(Kind, String, String)]| {
            let lines = list.iter().map(|(k, f, t)| format!("{k:?} {f}={t}"));
            lines.collect::<Vec<_>>().join(", ")
        };
        let once = "Label a=b, Label w=v, Serial a=c";
        assert_eq!(show(&s.r.whole_subs), once);
        let kept = format!("Label =x, Label same=same, {once}");
        assert_eq!(show(&s.r.kept), kept);

        let mut add = |from: &str, to: &str, short| s.bin(from.into(), to.into(), short);
        assert!(!add("ab", "ab", true) && add("ab", "cd", true) && !add("ab", "ef", false));
        assert_eq!(bins(&s.r), "ab>cd short");
    }

    #[test]
    fn an_ids_text_in_blobs_has_8_bytes_and_its_pseudonyms_length() {
        let mut s = sealer("", b"");
        s.ascii_bin("1234567", "1000001");
        s.ascii_bin("12345678", "100000001");
        assert!(s.r.bin.is_empty());
        s.ascii_bin("12345678", "10000001");
        assert_eq!(bins(&s.r), "12345678>10000001 & wide");
        assert_eq!(utf16le("é\u{1f600}"), [0xe9, 0, 0x3d, 0xd8, 0, 0xde]);
    }

    /// Gives stand-ins to NAMES one after another, each written as
    /// "PREFIX|NAME|PSEUDONYM|EDGE", and compares the blob subs with WANT.
    /// A name of digits has one form, not three.
    fn stand_ins(mut s: Sealer, names: &str, want: &str) {
        for name in names.split(' ') {
            let mut parts = name.split('|');
            let [pre, name, pseudo, edge] = [(); 4].map(|()| parts.next().unwrap());
            let mut edges = [Edge::Word, Edge::Right].into_iter();
            let edge = edges.find(|e| format!("{e:?}") == edge);
            s.name_bin_after(pre, name, pseudo, edge);
        }
        assert_eq!(bins(&s.r), want, "{names}");
        // Text takes each back too, listed once for both encodings.
        let back = s.r.bin_text.iter().map(|(f, t)| format!("{f}>{t}"));
        let pairs = want.split([' ', ',']).filter(|w| w.contains('>'));
        assert_eq!(back.collect::<Vec<_>>(), pairs.collect::<Vec<_>>());
    }

    #[test]
    fn stand_ins_by_the_name_and_its_pseudonym() {
        for (names, want) in [
            // The pseudonym padded, in each form's case.
            (
                "|S4EWNX0N|SERIAL1|",
                "S4EWNX0N>SERIAL1X & wide, s4ewnx0n>serial1x & wide",
            ),
            // As long as the pseudonym; under 8 bytes only as a word.
            (
                "|Abcdef|label1|",
                "Abcdef>Label1 short Word & wide, abcdef>label1 short Word & wide, \
                 ABCDEF>LABEL1 short Word & wide",
            ),
            // 8 bytes of UTF-8 are 7 units of UTF-16; M alone is upper case.
            (
                "|Mü34567|label1|",
                "Mü34567>LABEL1XX, Mü34567>LABEL1X wide, mü34567>label1xx, mü34567>label1x wide",
            ),
            // One core for all forms; none for under 4 bytes or no name.
            (
                "|Abc|label1| LABEL=||label1|",
                "Abc>Xx1 wide short Word, abc>xx1 wide short Word, ABC>XX1 wide short Word",
            ),
            // The same after another prefix, but another for another name of
            // the same letters.  What has a stand-in keeps it, and its edge,
            // and uses up no core.
            (
                "a/|12|host1|Right b/c/|12|host1|Word /d/|12|user1| a/|12|user2|Word e/|12|user3|",
                "a/12>a/x1 short Right & wide Right, b/c/12>b/c/x1 short Word & wide Word, \
                 /d/12>/d/x2 short Word & wide, e/12>e/x3 short Word & wide",
            ),
            // No core is another's tail: a number is used at one length.
            (
                "|1234|serial1| |12345|serial2|",
                "1234>xxx1 short Word & wide, 12345>xxxx2 short Word & wide",
            ),
            // No pseudonym to pad: one that isn't ASCII, an empty one.
            (
                "|12345678|user1é| |87654321||",
                "12345678>xxxxxxx1 & wide, 87654321>xxxxxxx2 & wide",
            ),
            // The first core is the name itself, which stays: as it is, not
            // as it should be.
            ("|xxx1|label1|", ""),
        ] {
            stand_ins(sealer("", b""), names, want);
        }
    }

    #[test]
    fn stand_ins_that_are_taken() {
        // By another name, or its stand-in.
        let want = "serial9x>user1xxx & wide, SERIAL9X>USER1XXX & wide, \
                    12345678>xxxxxxx1 & wide, 87654321>xxxxxxx2 & wide";
        let names = "|serial9x|user1| |12345678|serial9| |87654321|user1|";
        stand_ins(sealer("", b""), names, want);
        // By the text, in any case; by a blob in UTF-8.
        let s = sealer("SERIAL1X, XXXXXXX1", b"");
        stand_ins(s, "|12345678|serial1|", "12345678>xxxxxxx2 & wide");
        let want = "12345678>xxxxxxx1, 12345678>serial1x wide";
        stand_ins(sealer("", b"-serial1x"), "|12345678|serial1|", want);
        // By a blob in UTF-16LE.
        let want = "12345678>xxxxxxx1, 12345678>xxxxxxx2 wide";
        let blob = utf16le("-xxxxxxx1");
        stand_ins(sealer("", &blob), "|12345678|serial100|", want);
        // By another name's stand-in in the other encoding (`name`, `namex`).
        let want = "123é>namex short Word, 123é>name wide, 12é>xxx1 short Word, \
                    12é>xx2 wide short Word, 12345>xxxx3 short Word & wide";
        stand_ins(sealer("", b""), "|123é|name| |12é|name| |12345|name|", want);
        // The text has the core, but not after the prefix.
        let s = sealer("xx1 LABEL=xx2", b"");
        stand_ins(s, "LABEL=|123|label1|", "LABEL=123>LABEL=xx1 & wide");
        // Z's next core is itself, so it stays, also when z then gets j: as
        // it is, not as it should be.
        let s = sealer("LABEL=x LABEL=q", b"");
        let want = "/by/Z>/by/X short Word & wide, /by/z>/by/x short Word & wide, \
                    LABEL=z>LABEL=j short Word & wide";
        stand_ins(s, "/by/|Z|label1| LABEL=|Z|label1|", want);
        // x10 is X10 for Bcd and for BCD, which has a core of its own for
        // where x10 is taken.  The pseudonym's case makes no other name.
        let s = sealer("xx1 xx2 xx3 xx4 xx5 xx6 xx7 xx8 xx9", b"");
        let want = "Bcd>X10 wide short Word, bcd>x10 wide short Word, BCD>X11 wide short Word, \
                    LABEL=Bcd>LABEL=X10 & wide, LABEL=bcd>LABEL=x10 & wide, \
                    LABEL=BCD>LABEL=X11 & wide, by/BCD>by/X10 short Word & wide, \
                    by/bcd>by/x10 short Word & wide";
        stand_ins(s, "|Bcd|label1| LABEL=|Bcd|LABEL1| by/|BCD|label1|", want);
    }

    /// Longer than a width in `format!` may be.  Not written out where it
    /// fails.
    #[test]
    fn a_name_of_70_000_characters() {
        let (name, to) = ("7".repeat(70_000), "x".repeat(69_994));
        let to = format!("label1{to}");
        let mut s = sealer("", b"");
        s.name_bin(&name, "label1");
        let wide = (utf16le(&name), utf16le(&to), false);
        assert!(s.r.bin == [(name.clone().into(), to.clone().into(), false), wide]);
        assert!(s.r.bin_text == [(name, to)]);
    }

    /// The Nth name of a length gets the Nth core, until there is none; the
    /// names after that stay, and nothing says so: as it is, not as it should
    /// be.
    #[test]
    fn cores_run_out() {
        for (len, last, nths, cores) in [
            (1, 8, &[1, 2, 3, 4, 5, 6, 7, 8][..], "x q z j k v w y"),
            (2, 72, &[1, 9, 10, 72], "x1 x9 q1 y9"),
            (3, 792, &[1, 10, 99, 100, 792], "xx1 x10 x99 qq1 y99"),
        ] {
            let mut s = sealer("", b"");
            for n in 1..=last + 1 {
                s.name_bin_after("LABEL=", &format!("{n:0len$}"), &format!("label{n}"), None);
            }
            assert_eq!(s.r.bin_text.len(), last);
            for (n, core) in nths.iter().zip(cores.split(' ')) {
                let pair = (format!("LABEL={n:0len$}"), format!("LABEL={core}"));
                assert_eq!(s.r.bin_text[n - 1], pair);
            }
            // The first name's is still its own, after another prefix.
            s.name_bin_after("/home/", &format!("{:0len$}", 1), "label1", None);
            assert_eq!(s.r.bin_text[last].1[6..], cores[..len]);
        }
    }

    #[test]
    fn run_names_one_kind_before_another() {
        let name = |kind, s: &str| Ident::Name(kind, s.into());
        let mut c = Collector::new();
        c.os_words.insert("frobos".into());
        let form = ["x=", "/zelda", ""].map(String::from);
        c.idents = vec![
            Ident::Strip("s3same".into()),
            Ident::Keyed(Kind::Secret, "/zelda".into(), vec![form]),
            Ident::Keyed(Kind::Hostname, "nas".into(), vec![]),
            name(Kind::Address, "zelda@example.org"),
            name(Kind::Address, "amy@example.org"),
            name(Kind::Address, "203.0.113.9"),
            Ident::Hex("00bab10c".into(), "00bab10c".into(), Kind::Id),
            Ident::Dec(12_235_020, 8), // 00bab10c is its hex form
            name(Kind::Label, "deb13.lan:0"),
            name(Kind::Label, "zelda@example.org"),
            Ident::Path(Kind::Secret, "/zelda".into()),
            name(Kind::User, "Frobos"),
            name(Kind::User, "wilma"),
            name(Kind::Serial, "s3same"),
            name(Kind::Id, "plainid"),
            Ident::Uuid([0x11; 16], Kind::MachineId),
            Ident::Lvm("Q".repeat(32)),
        ];
        let hosts = ["debian", "deb13", "localhost.lan", "deb14", "deb13.lan"];
        c.idents.extend(hosts.map(|h| name(Kind::Hostname, h)));
        let r = Sealer::new(c).run();
        let show = |e: &Entry| format!("{:?} {}>{}", e.kind, e.original, e.pseudonym);
        assert_eq!(
            r.entries.iter().map(show).collect::<Vec<_>>().join("\n"),
            "Hostname deb13.lan>host1\nHostname deb13>host2\nHostname deb14>host3\n\
             Id 12235020>10000010\nLabel zelda@example.org>label1\nSecret /zelda>REDACTED1\n\
             User wilma>user1\nSerial s3same>serial1\nId plainid>name1\n\
             MachineId 11111111111111111111111111111111>bd000000000040008000000000000001\n\
             Uuid QQQQQQ-QQQQ-QQQQ-QQQQ-QQQQ-QQQQ-QQQQQQ>bkoLVM-0000-0000-0000-0000-0000-000001\n\
             Address amy@example.org>address1\nAddress 203.0.113.9>address2\n\
             Hostname nas>host4\nId s3same>stripped1"
        );
        let kept = r.kept.iter().map(|(k, w, why)| format!("{k:?} {w}: {why}"));
        assert_eq!(
            kept.collect::<Vec<_>>().join("\n"),
            "Hostname debian: an installer's or the system's default\n\
             Hostname localhost.lan: an installer's or the system's default\n\
             User Frobos: the system's own name"
        );
        let got = r.text("x=/zelda s3same as3same deb13.lan 203.0.113.9Unable to find");
        let want = "x=REDACTED1 serial1 astripped1 host1 address2Unable to find";
        assert_eq!(got, want);
    }

    /// The folders of key files, learned first, lose the names in them, but
    /// not a word that is only a key file's name.  Before `run` there are none.
    #[test]
    fn run_has_the_names_before_the_key_files() {
        let mut s = sealer("", b"");
        s.path(Kind::KeyFile, "/home/wilma/luks");
        assert_eq!(s.r.entries[0].pseudonym, "/home/wilma/keyfile1");

        let mut s = sealer("", b"");
        let files = ["/home/wilma/luks", "/etc/luks/luks", "/srv/plum/a.key"];
        s.c.idents = files.map(|f| Ident::Path(Kind::KeyFile, f.into())).into();
        let user = Ident::Name(Kind::User, "wilma".into());
        s.c.idents.extend([user, Ident::Strip("plum".into())]);
        let made: Vec<_> = s.run().entries.into_iter().map(|e| e.pseudonym).collect();
        let paths = "/home/user1/keyfile1 /etc/luks/keyfile2 /srv/stripped1/keyfile3.key";
        assert_eq!(made.join(" "), format!("{paths} user1 stripped1"));
    }

    #[test]
    fn run_adds_the_nodes_and_sorts() {
        let mut s = sealer("", b"");
        s.entry(Kind::Label, "data", "label1");
        s.entry(Kind::Label, "music", "label2");
        s.entry(Kind::Serial, "photos", "serial1");
        for (from, edge) in [("bb", Edge::Any), ("aa", Edge::Word), ("aa", Edge::Left)] {
            s.sub(from, "1", edge);
        }
        for from in ["ab", "cdef", "gh"] {
            s.bin(from.into(), "x".repeat(from.len()).into(), false);
        }
        s.nodes = [
            ["gpt/data", "another label's", " data"],
            ["label/data", "another label's", " data"],
            ["ufs/music", "another label's", "music "],
            ["label/music", "n1", "music"], // its own
            ["gpt/photos", "n2", " photos"],
            ["gpt/photos", "an earlier label's", "photos "],
            // As it is, not as it should be: gpt/data is another label's.
            ["gpt_data", "n3", " data"],
            ["gpt/gpt/data", "n4", "gpt/data "],
        ]
        .map(|node| node.map(String::from).into())
        .to_vec();
        let r = s.run();
        let want = "gpt/gpt/data>n4 Word, label/music>n1 Word, gpt/photos>n2 Word, \
                    gpt_data>n3 Word, aa>1 Word, aa>1 Left, bb>1 Any";
        assert_eq!(subs(&r).join(", "), want);
        assert_eq!(bins(&r), "cdef>xxxx, ab>xx, gh>xx");
        assert_eq!(r.unredact(&r.text("gpt/photos")), "gpt/photos");
    }

    #[test]
    fn default_hostnames() {
        let mut s = sealer("", b"");
        s.c.os_words.insert("frobos".into());
        for h in ["", "(none)", "Localhost4", "Debian", "FrobOS"] {
            assert!(s.generic_host(h), "{h}");
        }
        let own = ["mylocalhost", "debian2", "frobos.lan", "alice"];
        assert_eq!(own.map(|h| s.generic_host(h)), [false; 4]);
    }
}
