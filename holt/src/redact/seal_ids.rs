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
    /// A hex id (a disk signature, a FAT or NTFS serial, a WWID, a MAC): its
    /// DIGITS, lower case, without separators, and the FORM first seen.  Not
    /// one that has a pseudonym already, whatever its separators, nor one
    /// that is a decimal id's hex form (`dec`).
    pub(super) fn hex(&mut self, digits: &str, form: &str, kind: Kind) {
        // autorewritten
        let is_same = |known: &str| known.to_ascii_lowercase().replace([':', '-'], "") == digits;
        if self.r.entries.iter().any(|e| is_same(&e.original))
            || self.r.subs.iter().any(|s| s.from == digits)
        {
            return;
        }
        let pseudo = &self.next("hex", |n| {
            let end = format!("{n:x}");
            let zeros = digits.len().saturating_sub("bc".len() + end.len());
            vec![format!("bc{}{end}", "0".repeat(zeros))]
        })[0];
        let both = [digits, pseudo.as_str()];

        let mut forms = vec![both.map(str::to_string)];
        let as_seen = both.map(|digits| in_form(digits, form));
        let [original, pseudonym] = if form.bytes().any(|c| c.is_ascii_uppercase()) {
            as_seen.each_ref().map(|s| s.to_ascii_uppercase())
        } else {
            as_seen.clone()
        };
        self.entry(kind, original, pseudonym);
        if as_seen[0] != digits {
            forms.push(as_seen);
        }
        if kind == Kind::Mac {
            for separator in [":", "-"] {
                forms.push(both.map(|digits| in_pairs(digits, separator)));
            }
        }
        for lower in forms {
            let upper = lower.each_ref().map(|s| s.to_ascii_uppercase());
            for [from, to] in [lower, upper] {
                self.ascii_bin(&from, &to);
                self.sub(from, to, Edge::Hex);
            }
        }
        // A 4-byte ID as printf's octal escapes, little-endian: how load's
        // plan writes a protective MBR's disk signature (`printf '\330...'
        // | dd ... seek=440`, load::commands), which neither the hex subs
        // nor unredact would map (microos, M3, docs/design/aeon.md).
        if digits.len() == 8 && kind == Kind::Id {
            let [from, to] = both.map(octal_little_endian);
            self.sub(from, to, Edge::Any);
        }
        self.hex_in_blobs(both.map(hex_bytes));
    }

    /// The bytes of a hex id and of its pseudonym, and of 4 or 8 bytes the
    /// little-endian ones too.
    fn hex_in_blobs(&mut self, [from, to]: [Vec<u8>; 2]) {
        // Up to 8 bytes only in EFI load options: in boot code, a run of
        // zeros and one byte matches by chance.
        let short = from.len() <= 8;
        self.bin(from.clone(), to.clone(), short);
        if matches!(from.len(), 4 | 8) {
            let [from, to] = [from, to].map(|bytes| bytes.into_iter().rev().collect());
            self.bin(from, to, short);
        }
    }

    /// A decimal id (a ZFS GUID, a hostid) and its hex form of at least W
    /// digits (8 for a hostid, 16 for a ZFS GUID).
    pub(super) fn dec(&mut self, n: u64, w: usize) {
        // autorewritten
        if self.r.nums.iter().any(|(known, _)| *known == n) {
            return;
        }
        let pseudo = self.dec_pseudonym(n, w);
        // Two digits can be the pseudonym itself (11): `next` looks for no
        // text that short in the dump.
        if pseudo == n {
            return;
        }
        self.r.nums.push((n, pseudo));
        let [from, to] = [n, pseudo].map(|n| n.to_string());
        self.entry(Kind::Id, &from, &to);
        // As decimal text in a blob too (a pool GUID on a kernel command
        // line in a load option's optional data), if it's long enough.
        self.ascii_bin(&from, &to);
        // A shorter number in a text may be any other: only as a value.
        if from.len() >= 6 {
            self.sub(from, to, Edge::Word);
        }
        let hex = [n, pseudo].map(|n| zero_padded_hex(n, w));
        if hex[0].len() >= 8 {
            let upper = hex.each_ref().map(|s| s.to_ascii_uppercase());
            self.ascii_bin(&hex[0], &hex[1]);
            for [from, to] in [hex, upper] {
                self.sub(from, to, Edge::Hex);
            }
        }
        let [from, to] = [n, pseudo].map(|n| n.to_le_bytes().to_vec());
        self.bin(from, to, true);
    }

    /// 10...0 plus a number that counts up over all decimal ids: as many
    /// digits as N has, unless that number needs more.  A one-digit N is its
    /// own pseudonym, so it is left as it is.
    fn dec_pseudonym(&mut self, n: u64, w: usize) -> u64 {
        // autorewritten
        if n < 10 {
            return n;
        }
        let smallest = 10u64.pow(n.ilog10());
        // A hex form without letters (10000001 is 00989681) would be both
        // case forms' pseudonym, and unredact couldn't tell which the
        // original was (void-zbm's 0x00bab10c): skip those.
        let has_letters = |hex: &str| hex.bytes().any(|c| c.is_ascii_alphabetic());
        let hex = zero_padded_hex(n, w);
        let needs_letters = hex.len() >= 8 && has_letters(&hex);
        loop {
            let forms = self.next("dec", |k| {
                vec![(smallest + k).to_string(), zero_padded_hex(smallest + k, w)]
            });
            if !needs_letters || has_letters(&forms[1]) {
                return forms[0].parse().unwrap_or(n);
            }
        }
    }
}

/// DIGITS with FORM's separators where FORM has them.
fn in_form(digits: &str, form: &str) -> String {
    // autorewritten
    let mut digits = digits.chars();
    form.chars()
        .map(|c| {
            if c.is_ascii_hexdigit() {
                digits.next().unwrap_or('0')
            } else {
                c
            }
        })
        .collect()
}

/// DIGITS two by two, as a MAC is written.
fn in_pairs(digits: &str, separator: &str) -> String {
    let pairs = digits.as_bytes().chunks(2).map(String::from_utf8_lossy);
    pairs.collect::<Vec<_>>().join(separator)
}

/// The bytes that DIGITS spell, last one first, as printf's octal escapes.
fn octal_little_endian(digits: &str) -> String {
    let bytes = hex_bytes(digits).into_iter().rev();
    let escapes: Vec<String> = bytes.map(|b| format!("\\{b:03o}")).collect();
    escapes.concat()
}

/// N in hex, with zeros before it up to W digits.
fn zero_padded_hex(n: u64, w: usize) -> String {
    let hex = format!("{n:x}");
    "0".repeat(w.saturating_sub(hex.len())) + &hex
}
