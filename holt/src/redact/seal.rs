use std::collections::HashMap;

use super::collect::Collector;
use super::redactor::Redactor;
use super::tables::GENERIC_HOSTS;
use super::{Edge, Entry, Ident, Kind, Sub};

pub(super) struct Sealer {
    pub(super) c: Collector,
    corpus_lc: String,
    /// `corpus_lc` without '-' and ':': the digits of hex identifiers
    /// whatever their separators.
    corpus_hex: String,
    pub(super) r: Redactor,
    counters: HashMap<&'static str, u64>,
    /// A label's FreeBSD GEOM node subs (from, to, the label), added by
    /// `run` after every label: one whose node is another label's plain
    /// gpt/, label/ or ufs/ name, or an earlier label's node (GEOM trims
    /// white space and drops byte-order marks, so ` data` is gpt/data),
    /// is left out, so the other label's subs keep its node.
    pub(super) nodes: Vec<(String, String, String)>,
}

impl Sealer {
    pub(super) fn new(c: Collector) -> Self {
        let corpus_lc = c.corpus.to_ascii_lowercase();
        let corpus_hex = corpus_lc.replace(['-', ':'], "");
        Self {
            c,
            corpus_lc,
            corpus_hex,
            r: Redactor::default(),
            counters: HashMap::new(),
            nodes: Vec::new(),
        }
    }

    /// The next free number for pseudonyms made by `f`: one that appears
    /// nowhere in the input, so `unredact` can't mistake input for a
    /// pseudonym.  A hex pseudonym's digits mustn't appear with separators
    /// either: they would be another hex identifier's digits (a redacted
    /// dump redacted again, `check_plan` on a corpus dump: microos's FAT
    /// volume ID BC00-0002 and its protective MBR's bc000001-01, which took
    /// bc000002 and so came out as the volume ID's original; M3,
    /// docs/design/aeon.md).
    pub(super) fn next(
        &mut self,
        tag: &'static str,
        f: impl Fn(u64) -> Vec<String>,
    ) -> Vec<String> {
        loop {
            let n = self.counters.entry(tag).or_insert(0);
            *n += 1;
            let forms = f(*n);
            let taken = |x: &String| {
                let l = x.to_ascii_lowercase();
                self.corpus_lc.contains(&l) || (tag == "hex" && self.corpus_hex.contains(&l))
            };
            if forms.iter().all(|x| x.len() < 3 || !taken(x)) {
                return forms;
            }
        }
    }

    pub(super) fn sub(&mut self, from: impl Into<String>, to: impl Into<String>, edge: Edge) {
        let (from, to) = (from.into(), to.into());
        if from.is_empty()
            || from == to
            || self
                .r
                .subs
                .iter()
                .any(|s| s.from == from && s.to == to && s.edge == edge)
        {
            return;
        }
        self.r.subs.push(Sub {
            from,
            to,
            edge,
            in_keys: true,
            maps_back: true,
        });
    }

    /// `sub`, for another form of a name only text holds: one that
    /// `unredact` never gives back.
    pub(super) fn text_form(&mut self, from: impl Into<String>, to: impl Into<String>, edge: Edge) {
        let (from, to) = (from.into(), to.into());
        if from.is_empty() || from == to || self.r.subs.iter().any(|s| s.from == from) {
            return;
        }
        self.r.subs.push(Sub {
            from,
            to,
            edge,
            in_keys: true,
            maps_back: false,
        });
    }

    /// Only as the whole value of one of `kind`'s keys (a short label, a
    /// hostname that is also a word the dump uses).
    pub(super) fn whole(&mut self, kind: Kind, from: &str, to: &str) {
        if !from.is_empty()
            && from != to
            && !self
                .r
                .whole_subs
                .iter()
                .any(|(k, f, _)| *k == kind && f == from)
        {
            self.r
                .whole_subs
                .push((kind, from.to_string(), to.to_string()));
        }
    }

    pub(super) fn word_sub(&self, from: &str) -> bool {
        self.r
            .subs
            .iter()
            .any(|s| s.from == from && s.edge == Edge::Word)
    }

    pub(super) fn bin(&mut self, from: Vec<u8>, to: Vec<u8>, short: bool) {
        if from != to && !self.r.bin.iter().any(|(f, _, _)| *f == from) {
            self.r.bin.push((from, to, short));
        }
    }

    pub(super) fn ascii_bin(&mut self, from: &str, to: &str) {
        if from.len() == to.len() && from.len() >= 8 {
            self.bin(from.as_bytes().to_vec(), to.as_bytes().to_vec(), false);
            let u16 = |s: &str| s.bytes().flat_map(|c| [c, 0]).collect::<Vec<u8>>();
            self.bin(u16(from), u16(to), false);
        }
    }

    pub(super) fn entry(
        &mut self,
        kind: Kind,
        original: impl Into<String>,
        pseudonym: impl Into<String>,
    ) {
        self.r.entries.push(Entry {
            kind,
            original: original.into(),
            pseudonym: pseudonym.into(),
        });
    }

    pub(super) fn kept(&mut self, kind: Kind, what: &str, why: &str) {
        if !self.r.kept.iter().any(|(k, w, _)| *k == kind && w == what) {
            self.r.kept.push((kind, what.to_string(), why.to_string()));
        }
    }

    pub(super) fn run(mut self) -> Redactor {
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
        // pseudonym, and the path's own replacement is still made.
        let (keyed, idents): (Vec<Ident>, Vec<Ident>) =
            idents.into_iter().partition(|i| matches!(i, Ident::Keyed(..)));
        for id in idents.into_iter().chain(keyed) {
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
