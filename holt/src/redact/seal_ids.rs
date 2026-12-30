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

#[cfg(test)]
mod tests {
    use super::super::seal::{Sealer, utf16le};
    use super::super::{Collector, Entry, Kind};

    const UUID: [u8; 16] = 0x0a1b_2c3d_4e5f_6071_8293_a4b5_c6d7_e8f9_u128.to_be_bytes();

    /// A `Sealer` for a dump whose text is TEXT.
    fn sealer(text: &str) -> Sealer {
        let mut c = Collector::new();
        c.see_text(text);
        Sealer::new(c)
    }

    /// Each id S replaces, and by what.
    fn ids(s: &Sealer) -> Vec<String> {
        let shown = |e: &Entry| format!("{:?} {} = {}", e.kind, e.original, e.pseudonym);
        s.r.entries.iter().map(shown).collect()
    }

    /// `ids`, then the forms S replaces in text, by their edge ("*": in blobs
    /// too, in ASCII and UTF-16; "+": and all that in capitals), then the
    /// other bytes in blobs ("option": in a load option only).
    fn forms(s: &Sealer) -> Vec<String> {
        let (mut out, mut all, mut bins) = (ids(s), Vec::new(), s.r.bin.clone());
        for x in &s.r.subs {
            assert!(x.maps_back && x.in_keys);
            let ascii = (x.from.clone().into(), x.to.clone().into(), false);
            let utf16 = (utf16le(&x.from), utf16le(&x.to), false);
            let before = bins.len();
            bins.retain(|bin| *bin != ascii && *bin != utf16);
            let in_blobs = ["", " ASCII or UTF-16", "*"][before - bins.len()];
            let how = format!("{:?}{in_blobs}", x.edge);
            all.push((how, x.from.clone(), x.to.clone()));
        }
        for (from, to, short) in bins {
            let how = if short { "option" } else { "bytes" }.to_string();
            all.push((how, crate::bytes::hex(&from), crate::bytes::hex(&to)));
        }
        let mut all = all.into_iter().peekable();
        while let Some((how, from, to)) = all.next() {
            let capitals = (how.clone(), from.to_uppercase(), to.to_uppercase());
            let plus = all.next_if_eq(&capitals).map_or("", |_| "+");
            out.push(format!("{how}{plus} {from} > {to}"));
        }
        out
    }

    /// WANT: each on a line, or with " | " between them.
    #[track_caller]
    fn check(got: &[String], want: &str) {
        let want: Vec<&str> = want.lines().map(str::trim_start).collect();
        assert_eq!(got.join("\n"), want.join("\n").replace(" | ", "\n"));
    }

    #[test]
    fn a_uuid_in_every_form() {
        let mut s = sealer("");
        s.uuid(UUID, Kind::Uuid);
        s.uuid(UUID, Kind::MachineId);
        let want =
            "Uuid 0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9 = bc000000-0000-4000-8000-000000000001
            Any*+ 0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9 > bc000000-0000-4000-8000-000000000001
            Any*+ 0a1b2c3d4e5f60718293a4b5c6d7e8f9 > bc000000000040008000000000000001
            Any*+ 0a1b2c3d:4e5f6071:8293a4b5:c6d7e8f9 > bc000000:00004000:80000000:00000001
            bytes 0a1b2c3d4e5f60718293a4b5c6d7e8f9 > bc000000000040008000000000000001
            bytes 3d2c1b0a5f4e71608293a4b5c6d7e8f9 > 000000bc000000408000000000000001";
        check(&forms(&s), want);
        let mut s = sealer("");
        s.uuid(UUID, Kind::MachineId);
        s.uuid(UUID, Kind::Uuid);
        let want = "MachineId 0a1b2c3d4e5f60718293a4b5c6d7e8f9 = bd000000000040008000000000000001";
        check(&ids(&s), want);
    }

    #[test]
    fn uuids_of_every_machine_and_pseudonyms_in_the_input() {
        let text = "BD000000-0000-4000-8000-000000000001 bd000000000040008000000000000003";
        let mut s = sealer(text);
        s.c.types.insert(crate::bytes::uuid(&UUID));
        s.uuid(UUID, Kind::Uuid);
        s.uuid([0; 16], Kind::Uuid);
        s.uuid([0xff; 16], Kind::MachineId);
        assert!(forms(&s).is_empty());
        s.uuid([1; 16], Kind::MachineId);
        s.uuid([2; 16], Kind::MachineId);
        let want = "MachineId 01010101010101010101010101010101 = bd000000000040008000000000000002
            MachineId 02020202020202020202020202020202 = bd000000000040008000000000000004";
        check(&ids(&s), want);
    }

    #[test]
    fn an_lvm_id() {
        // The first two pseudonyms are in the input, each in one form.
        let text = "bkoLVM-0000-0000-0000-0000-0000-000001 BKOlvm00000000000000000000000002";
        let mut s = sealer(text);
        s.lvm("Abc123DEFg4h5IJ6kl7MN8op9QR0st1u");
        s.lvm("Abc123DEFg4h5IJ6kl7MN8op9QR0st1u");
        let want =
            "Uuid Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u = bkoLVM-0000-0000-0000-0000-0000-000003
            Any* Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u > bkoLVM-0000-0000-0000-0000-0000-000003
            Any* Abc123DEFg4h5IJ6kl7MN8op9QR0st1u > bkoLVM00000000000000000000000003";
        check(&forms(&s), want);
    }

    #[test]
    fn hex_ids() {
        let hex = |form: &str, kind| {
            let mut s = sealer("");
            s.hex(&form.replace('-', "").to_lowercase(), form, kind);
            forms(&s)
        };
        // A 4-byte id is in octal in load's plan too.
        let want = r"Id 0A1B-C2D3 = BC00-0001
            Hex*+ 0a1bc2d3 > bc000001 | Hex*+ 0a1b-c2d3 > bc00-0001
            Any \323\302\033\012 > \001\000\000\274
            option 0a1bc2d3 > bc000001 | option d3c21b0a > 010000bc";
        check(&hex("0A1B-C2D3", Kind::Id), want);
        let want = "Serial 0A1BC2D3E4F56071 = BC00000000000001
            Hex*+ 0a1bc2d3e4f56071 > bc00000000000001
            option 0a1bc2d3e4f56071 > bc00000000000001 | option 7160f5e4d3c21b0a > 01000000000000bc";
        check(&hex("0a1bc2d3E4f56071", Kind::Serial), want);
        let want = "bytes 0a1bc2d3e4f5607182 > bc0000000000000001";
        check(&hex("0a1bc2d3e4f5607182", Kind::Id)[2..], want);
        let want = "Mac 0a1b2c3d4e5f = bc0000000001 | Hex*+ 0a1b2c3d4e5f > bc0000000001
            Hex*+ 0a:1b:2c:3d:4e:5f > bc:00:00:00:00:01
            Hex*+ 0a-1b-2c-3d-4e-5f > bc-00-00-00-00-01
            option 0a1b2c3d4e5f > bc0000000001";
        check(&hex("0a1b2c3d4e5f", Kind::Mac), want);
        let want = "option 0a1bc2d3 > bc000001 | option d3c21b0a > 010000bc";
        check(&hex("0a1b-c2d3", Kind::Serial)[3..], want);
        // Fewer digits than the form has, and other separators.
        let mut s = sealer("");
        s.hex("a", "a:2_3:4", Kind::Mac);
        check(&ids(&s), "Mac a:0_0:0 = b:c_1:0");
    }

    #[test]
    fn hex_ids_known_already() {
        let mut s = sealer("BC00-0001 0xbc000003");
        // Its hex form is no other id; nor is one id in two forms.
        s.dec(0x0123_abcd, 8);
        s.hex("0123abcd", "0123-ABCD", Kind::Id);
        s.hex("0a1bc2d3", "0A1B-C2D3", Kind::Id);
        s.hex("0a1bc2d3", "0a1bc2d3", Kind::Serial);
        s.hex("0a1bc2d4", "0a1bc2d4", Kind::Serial);
        s.entry(Kind::Serial, "0A:1B-C2D5", "serial1");
        s.hex("0a1bc2d5", "0a1bc2d5", Kind::Id);
        let want = "Id 19114957 = 10000010 | Id 0A1B-C2D3 = BC00-0002
            Serial 0a1bc2d4 = bc000004 | Serial 0A:1B-C2D5 = serial1";
        check(&ids(&s), want);
    }

    #[test]
    fn decimal_ids() {
        let dec = |n, width| {
            let mut s = sealer("");
            s.dec(n, width);
            forms(&s)
        };
        // 10000001 to 10000009 have no letter in their hex form.
        let want = "Id 12237068 = 10000010 | Word* 12237068 > 10000010
            Hex* 00bab90c > 0098968a | Hex 00BAB90C > 0098968A
            option 0cb9ba0000000000 > 8a96980000000000";
        check(&dec(12_237_068, 8), want);
        let want = "Id 123456 = 100001 | Word 123456 > 100001
            Hex* 0001e240 > 000186a1 | Hex 0001E240 > 000186A1
            option 40e2010000000000 > a186010000000000";
        check(&dec(123_456, 8), want);
        let want = "Id 54321 = 10001 | option 31d4000000000000 > 1127000000000000";
        check(&dec(54_321, 7), want);
    }

    #[test]
    fn a_decimal_ids_pseudonym() {
        for (n, width, pseudonym) in [
            // The dump has 101, and 102 in hex.
            (100, 8, 103),
            // 00989681 has no letter: only for one without in its own hex form.
            (10_000_000, 8, 10_000_001),
            (12_235_020, 8, 10_000_010),
            (12_235_020, 4, 10_000_001),
        ] {
            let mut s = sealer("101 00000066");
            s.dec(n, width);
            assert_eq!(s.r.nums, [(n, pseudonym)]);
        }
    }

    #[test]
    fn decimal_ids_one_after_the_other() {
        // One digit is left as it is, and so is 11: its own pseudonym.
        let mut s = sealer("1000004");
        for n in [0, 9, 11, 10, 99, 99, 1_234_567, u64::MAX] {
            s.dec(n, 8);
        }
        let last = (u64::MAX, 10_000_000_000_000_000_006);
        assert_eq!(s.r.nums, [(10, 12), (99, 13), (1_234_567, 1_000_005), last]);
    }
}
