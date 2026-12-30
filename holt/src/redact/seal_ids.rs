//! The pseudonyms of ids, and the forms each id is replaced in: UUIDs, LVM's
//! ids, hex and decimal numbers.  (`seal_names.rs` has those of names.)
//! `Sealer::run` calls these for each id the `Collector` found.
//!
//! A pseudonym is as long as its original (unless N needs more digits), has
//! its separators, and ends in a number N that counts up; `Sealer::next` passes
//! over one that the input holds already:
//! - `uuid`: bc000000-0000-4000-8000-00000000000N, N in hex; a machine-id's
//!   starts with bd
//! - `lvm`: bkoLVM and N, 32 characters
//! - `hex`: bc, zeros and N in hex
//! - `dec`: 1, zeros and N
//!
//! A form is replaced in text (`sub`), in a blob that holds it as text
//! (`ascii_bin`), and as the id's own bytes in a blob (`bin`).

use super::seal::Sealer;
use super::spans::hex_bytes;
use super::tables::WELL_KNOWN;
use super::{Edge, Kind};

impl Sealer {
    /// A UUID or a machine-id, its bytes in the order of its text.  Left
    /// alone where it is the same on every machine (a type, an EFI vendor).
    pub(super) fn uuid(&mut self, b: [u8; 16], kind: Kind) {
        // autorewritten
        use crate::bytes::{hex, uuid};
        let (dashed, plain) = (uuid(&b), hex(&b));
        if WELL_KNOWN.contains(&dashed.as_str()) || self.c.types.contains(&dashed) {
            return;
        }
        let mut entries = self.r.entries.iter();
        if entries.any(|e| e.original == dashed || e.original == plain) {
            return;
        }
        let is_machine_id = kind == Kind::MachineId;
        let (tag, first) = if is_machine_id {
            ("mid", 0xbd)
        } else {
            ("uuid", 0xbc)
        };
        // A version 4 UUID, as a random one is, with N in its last 4 bytes.
        let forms = self.next(tag, |n| {
            let mut p = [0; 16];
            p[0] = first;
            p[6] = 0x40;
            p[8] = 0x80;
            p[12..].copy_from_slice(&n.to_be_bytes()[4..]);
            vec![hex(&p), uuid(&p)]
        });
        let pseudo = hex_bytes(&forms[0]);
        let both = [&b[..], &pseudo[..]];

        // /etc/machine-id has no dashes.
        let [original, pseudonym] = both.map(if is_machine_id { hex } else { uuid });
        self.entry(kind, original, pseudonym);
        for written in [uuid, hex, md_uuid] {
            let lower = both.map(written);
            let upper = lower.each_ref().map(|s| s.to_ascii_uppercase());
            for [from, to] in [lower, upper] {
                self.ascii_bin(&from, &to);
                self.sub(from, to, Edge::Any);
            }
        }
        // Raw: in on-disk order, and as EFI and GPT store GUIDs.
        for stored in [<[u8]>::to_vec, efi_guid] {
            let [from, to] = both.map(stored);
            self.bin(from, to, false);
        }
    }

    /// The LVM id S, 32 letters and digits: with its dashes (6-4-4-4-4-4-6, as
    /// LVM prints it) and without (a dm UUID).
    pub(super) fn lvm(&mut self, s: &str) {
        // autorewritten
        let mut entries = self.r.entries.iter();
        if entries.any(|e| e.original.replace('-', "") == s) {
            return;
        }
        // Both forms checked against the dump: a redacted dump redacted
        // again (check_plan on a corpus dump) has pseudonyms that appear only
        // dashed (a PV's UUID), which a new one mustn't take.
        let pseudo = self.next("lvm", |n| {
            let plain = format!("bkoLVM{n:026}");
            vec![dashed_lvm(&plain), plain]
        });
        let original = [dashed_lvm(s), s.to_string()];
        self.entry(Kind::Uuid, &original[0], &pseudo[0]);
        for (from, to) in original.iter().zip(&pseudo) {
            self.sub(from, to, Edge::Any);
            self.ascii_bin(from, to);
        }
    }
}

/// A UUID as mdadm writes it: four times 8 digits, with ':'.
fn md_uuid(b: &[u8]) -> String {
    let words: Vec<String> = b.chunks(4).map(crate::bytes::hex).collect();
    words.join(":")
}

/// A UUID's bytes as EFI and GPT store them: its first three fields
/// little-endian.
fn efi_guid(b: &[u8]) -> Vec<u8> {
    let mut stored = b.to_vec();
    stored[0..4].reverse();
    stored[4..6].reverse();
    stored[6..8].reverse();
    stored
}

/// An LVM id as LVM prints it.
fn dashed_lvm(id: &str) -> String {
    [0..6, 6..10, 10..14, 14..18, 18..22, 22..26, 26..32]
        .map(|group| &id[group])
        .join("-")
}

impl Sealer {
    pub(super) fn hex(&mut self, digits: &str, form: &str, kind: Kind) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original.to_ascii_lowercase().replace([':', '-'], "") == digits)
            || self.r.subs.iter().any(|s| s.from == digits)
        {
            return;
        }
        let l = digits.len();
        let pd = self.next("hex", |n| {
            let tail = format!("{n:x}");
            vec![format!(
                "bc{}{tail}",
                "0".repeat(l.saturating_sub(2 + tail.len()))
            )]
        })[0]
            .clone();
        // The separators where the first form had them.
        let shape = |d: &str| -> String {
            let mut out = String::new();
            let mut it = d.chars();
            for c in form.chars() {
                if c.is_ascii_hexdigit() {
                    out.push(it.next().unwrap_or('0'));
                } else {
                    out.push(c);
                }
            }
            out
        };
        let (of, pf) = (shape(digits), shape(&pd));
        let upper_first = form.bytes().any(|c| c.is_ascii_uppercase());
        self.entry(
            kind,
            if upper_first {
                of.to_ascii_uppercase()
            } else {
                of.clone()
            },
            if upper_first {
                pf.to_ascii_uppercase()
            } else {
                pf.clone()
            },
        );
        let mut pairs = vec![(digits.to_string(), pd.clone())];
        if of != digits {
            pairs.push((of.clone(), pf.clone()));
        }
        if kind == Kind::Mac {
            let sep = |d: &str, s: char| {
                d.as_bytes()
                    .chunks(2)
                    .map(|c| String::from_utf8_lossy(c).into_owned())
                    .collect::<Vec<_>>()
                    .join(&s.to_string())
            };
            pairs.push((sep(digits, ':'), sep(&pd, ':')));
            pairs.push((sep(digits, '-'), sep(&pd, '-')));
        }
        for (f, t) in pairs {
            self.sub(&f, &t, Edge::Hex);
            self.sub(f.to_ascii_uppercase(), t.to_ascii_uppercase(), Edge::Hex);
            self.ascii_bin(&f, &t);
            self.ascii_bin(&f.to_ascii_uppercase(), &t.to_ascii_uppercase());
        }
        // A 4-byte ID as printf's octal escapes, little-endian: how load's
        // plan writes a protective MBR's disk signature (`printf '\330...'
        // | dd ... seek=440`, load::commands), which neither the hex subs
        // nor unredact would map (microos, M3, docs/design/aeon.md).
        if digits.len() == 8 && kind == Kind::Id {
            let oct = |d: &str| {
                hex_bytes(d)
                    .iter()
                    .rev()
                    .map(|b| format!("\\{b:03o}"))
                    .collect::<String>()
            };
            self.sub(oct(digits), oct(&pd), Edge::Any);
        }
        // Up to 8 bytes only in EFI load options: in boot code, a run of
        // zeros and one byte matches by chance.
        let (ob, pb) = (hex_bytes(digits), hex_bytes(&pd));
        let short = ob.len() <= 8;
        self.bin(ob.clone(), pb.clone(), short);
        if ob.len() == 4 || ob.len() == 8 {
            let rev = |x: &[u8]| x.iter().rev().copied().collect::<Vec<u8>>();
            self.bin(rev(&ob), rev(&pb), short);
        }
    }

    pub(super) fn dec(&mut self, n: u64, w: usize) {
        if self.r.nums.iter().any(|(a, _)| *a == n) {
            return;
        }
        let digits = n.to_string();
        let l = digits.len();
        let p = if l >= 2 {
            let base = 10u64.pow((l - 1) as u32);
            // A hex form without letters (10000001 is 00989681) would be
            // both case forms' pseudonym, and unredact couldn't tell which
            // the original was (void-zbm's 0x00bab10c): skip those.
            let letters = |s: &str| s.bytes().any(|c| c.is_ascii_alphabetic());
            let needs = {
                let oh = format!("{n:0w$x}");
                oh.len() >= 8 && letters(&oh)
            };
            let forms = loop {
                let f = self.next("dec", |k| {
                    vec![(base + k).to_string(), format!("{:0w$x}", base + k)]
                });
                if !needs || letters(&f[1]) {
                    break f;
                }
            };
            forms[0].parse::<u64>().unwrap_or(n)
        } else {
            n
        };
        if p == n {
            return;
        }
        self.r.nums.push((n, p));
        self.entry(Kind::Id, &digits, p.to_string());
        if l >= 6 {
            self.sub(&digits, p.to_string(), Edge::Word);
        }
        // As decimal text in a blob too (a pool GUID on a kernel command
        // line in a load option's optional data): the same number of digits.
        self.ascii_bin(&digits, &p.to_string());
        let (oh, ph) = (format!("{n:0w$x}"), format!("{p:0w$x}"));
        if oh.len() >= 8 {
            self.sub(&oh, &ph, Edge::Hex);
            self.sub(oh.to_ascii_uppercase(), ph.to_ascii_uppercase(), Edge::Hex);
            self.ascii_bin(&oh, &ph);
        }
        self.bin(n.to_le_bytes().to_vec(), p.to_le_bytes().to_vec(), true);
    }
}
