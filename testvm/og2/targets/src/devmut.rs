//! Structure-aware mutators for disk targets (docs/design/
//! ottergrind2.md §4.1), beside `jsonmut`: libFuzzer's own edits break a
//! sparse device's framing (`device`) or a checksum long before they give
//! one field a value a parser's check turns on.
//!
//! `table`: a disk's partition table, edited a field at a time: a GPT
//! header's (primary, backup, or both alike, at sector sizes 512 and
//! 4096), an entry's, an MBR's or EBR's, the disk's size, a header copied
//! or lost.  Every field has a row that says what its parser holds it
//! against (`HEADER` and the like), and takes values at and next to those limits, the
//! device's own LBAs, its old value and its width's ends (`edge`).  The
//! checksums are then made right (`Device::fix_gpt_crcs`), or, one time in
//! 16, left wrong.
//!
//! `luks`: a LUKS2 header's JSON, by `jsonmut`.
//!
//! Each returns None for a share of the seeds, and for what it can't read:
//! that input goes to libFuzzer's own mutator, whose compares and
//! crossovers find what no table here names.  `probe`, `fatfs` and `nvlist`
//! have no mutator: with no checksum in the way, edge values in their
//! aligned words reached no more than libFuzzer's own edits did.

use crate::device::Device;
use crate::util::{le, Rng};

/// What a field is held against.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// A number, with the values its parser compares it to.
    Num(&'static [u64]),
    /// As `Num`, and the sector size is one more.
    Size(&'static [u64]),
    /// A sector number or count.
    Lba,
    /// Bytes: a GUID, a name.
    Bytes,
}

struct Field {
    at: usize,
    len: usize,
    kind: Kind,
}

const fn f(at: usize, len: usize, kind: Kind) -> Field {
    Field { at, len, kind }
}

/// A GPT header's fields, less its two checksums (`fix_gpt_crcs`'s).
const HEADER: &[Field] = &[
    f(0, 8, Kind::Bytes),
    f(8, 4, Kind::Num(&[0x1_0000])),
    f(12, 4, Kind::Size(&[92])),
    f(24, 8, Kind::Lba),
    f(32, 8, Kind::Lba),
    f(40, 8, Kind::Lba),
    f(48, 8, Kind::Lba),
    f(56, 16, Kind::Bytes),
    f(72, 8, Kind::Lba),
    f(80, 4, Kind::Num(&[128, 4096])),
    f(84, 4, Kind::Num(&[128, 4096])),
];

/// A GPT entry's.
const ENTRY: &[Field] = &[
    f(0, 16, Kind::Bytes),
    f(16, 16, Kind::Bytes),
    f(32, 8, Kind::Lba),
    f(40, 8, Kind::Lba),
    f(48, 8, Kind::Num(&[1, 4, 1 << 60, 1 << 63])),
    f(56, 72, Kind::Bytes),
];

/// An MBR's (or EBR's) entry's, from the entry's start.
const MBR_ENTRY: &[Field] = &[
    f(0, 1, Kind::Num(&[0, 0x80])),
    f(1, 3, Kind::Bytes),
    // Empty, extended (three ways), a GPT's protective one, an ESP, Linux.
    f(4, 1, Kind::Num(&[0, 0x05, 0x0f, 0x85, 0xee, 0xef, 0x83])),
    f(5, 3, Kind::Bytes),
    f(8, 4, Kind::Lba),
    f(12, 4, Kind::Lba),
];

/// The largest number LEN bytes hold.
fn top(len: usize) -> u64 {
    u64::MAX >> (64 - 8 * len.clamp(1, 8))
}

/// A value for a field of LEN bytes that held OLD: at or beside a limit it
/// is held against, beside OLD (or a multiple of it), at or beside a power
/// of two, or at its width's ends.
fn edge(r: &mut Rng, old: u64, len: usize, limits: &[u64]) -> u64 {
    let near = |r: &mut Rng, v: u64| match r.below(5) {
        0 | 1 => v,
        2 => v.wrapping_sub(1),
        3 => v.wrapping_add(1),
        _ => {
            // The next step of an alignment.
            let step = *r.pick(&[4, 8, 16, 512]);
            if r.below(2) == 0 { v.wrapping_add(step) } else { v.wrapping_sub(step) }
        }
    };
    let v = match r.below(8) {
        0..=3 if !limits.is_empty() => {
            let l = *r.pick(limits);
            near(r, l)
        }
        0..=4 => near(r, old),
        5 => match r.below(3) {
            0 => old.wrapping_mul(2),
            1 => old / 2,
            _ => old ^ 1 << r.below(8 * len.clamp(1, 8)),
        },
        6 => {
            let p = 1 << r.below(8 * len.clamp(1, 8));
            near(r, p)
        }
        _ => *r.pick(&[0, 1, top(len), top(len) - 1, top(len) / 2, top(len) / 2 + 1]),
    };
    v & top(len)
}

/// Bytes for a field of LEN that held OLD: none, all ones, one changed, a
/// run copied within it, or UTF-16's odd units (half a pair, a NUL first).
fn blob(r: &mut Rng, old: &[u8]) -> Vec<u8> {
    let mut v = old.to_vec();
    if v.is_empty() {
        return v;
    }
    match r.below(6) {
        0 => v.fill(0),
        1 => v.fill(0xff),
        2 | 3 => {
            let i = r.below(v.len());
            v[i] = r.next_u64() as u8;
        }
        4 => {
            let (a, b) = (r.below(v.len()), r.below(v.len()));
            v[a] = old[b];
        }
        _ => {
            let u: u16 = *r.pick(&[0, 1, 0x1b, 0x27, 0x2f, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xfeff, 0xffff]);
            let i = r.below(v.len()) & !1;
            for (x, b) in v[i..].iter_mut().zip(u.to_le_bytes()) {
                *x = b;
            }
        }
    }
    v
}

/// The device's sector numbers a field may name, at sector size SS: the
/// first, the last and one past it, where the sector's byte offset
/// overflows, and what the table's own headers name.
fn lbas(d: &Device, ss: u64) -> Vec<u64> {
    let total = d.size / ss;
    let mut v = vec![0, 1, 2, total, total.saturating_sub(1), u64::MAX / ss, u64::from(u32::MAX)];
    for lba in headers(d, ss) {
        let h = d.read(lba * ss, 92);
        v.extend([24, 32, 40, 48, 72].map(|at| le(&h, at, 8)));
    }
    v
}

/// Sets FIELD of the structure at BASE (little-endian).
fn set(d: &mut Device, r: &mut Rng, base: u64, field: &Field, ss: u64) {
    let at = base.saturating_add(field.at as u64);
    let old = d.read(at, field.len);
    let new = match field.kind {
        Kind::Bytes => blob(r, &old),
        kind => {
            let limits = match kind {
                Kind::Num(l) => l.to_vec(),
                Kind::Size(l) => [l, &[ss]].concat(),
                _ => lbas(d, ss),
            };
            edge(r, le(&old, 0, field.len), field.len, &limits).to_le_bytes()[..field.len].to_vec()
        }
    };
    d.write(at, &new);
}

/// Where D has GPT headers at sector size SS, as `fix_gpt_crcs` and the
/// parser look: LBA 1, the one it names as its other, the last.
fn headers(d: &Device, ss: u64) -> Vec<u64> {
    let total = d.size / ss;
    if total < 3 {
        return Vec::new();
    }
    let first = d.read(ss, 92);
    let other = if first.starts_with(b"EFI PART") { le(&first, 32, 8) } else { 0 };
    let mut v = vec![1, other, total - 1];
    v.sort_unstable();
    v.dedup();
    v.retain(|&l| l > 0 && l < total && d.read(l * ss, 8) == b"EFI PART");
    v
}

/// Byte offsets of D's MBR and of the EBRs its extended partitions lead
/// to (at most 8, at sector size SS), each with the sector its links count
/// from.
fn mbrs(d: &Device, ss: u64) -> Vec<(u64, u64)> {
    let signed = |at: u64| d.read(at.saturating_add(510), 2) == [0x55, 0xaa];
    if !signed(0) {
        return Vec::new();
    }
    let mut v = vec![(0, 0)];
    let mut i = 0;
    while i < v.len() && v.len() < 8 {
        let (at, base) = v[i];
        for e in 0..4 {
            let b = d.read(at + 446 + 16 * e, 16);
            if matches!(b.get(4), Some(0x05 | 0x0f | 0x85)) {
                let lba = base + le(&b, 8, 4);
                let to = (lba * ss, if base == 0 { lba } else { base });
                if signed(to.0) && !v.contains(&to) {
                    v.push(to);
                }
            }
        }
        i += 1;
    }
    v
}

/// One edit of D's GPT at sector size SS, whose headers are at HS.
fn edit_gpt(d: &mut Device, r: &mut Rng, ss: u64, hs: &[u64]) {
    let h = *r.pick(hs) * ss;
    match r.below(8) {
        0..=3 => {
            let field = r.pick(HEADER);
            set(d, r, h, field, ss);
            if r.below(3) == 0 {
                // The other header says the same.
                let b = d.read(h + field.at as u64, field.len);
                for o in hs {
                    d.write(o * ss + field.at as u64, &b);
                }
            }
        }
        4..=6 => {
            let b = d.read(h, 92);
            let (lba, count, size) = (le(&b, 72, 8), le(&b, 80, 4), le(&b, 84, 4));
            // Mostly one of the first, where a table's partitions are.
            let i = if r.below(4) == 0 { r.below(count as usize) } else { r.below(count.min(8) as usize) };
            if let Some(at) = lba.checked_mul(ss).and_then(|a| a.checked_add(i as u64 * size)) {
                let field = r.pick(ENTRY);
                set(d, r, at, field, ss);
            }
        }
        _ => {
            // A header (its fields as they are) where another should be,
            // at this sector size or the other.
            let b = d.read(h, 92);
            let to = *r.pick(&[1, d.size / ss - 1]) * if r.below(3) == 0 { *r.pick(&[512, 4096]) } else { ss };
            d.write(to, &b);
        }
    }
}

/// One edit of the MBR or an EBR (`mbrs`) of D.
fn edit_mbr(d: &mut Device, r: &mut Rng, ss: u64, ms: &[(u64, u64)]) {
    let (at, base) = *r.pick(ms);
    let entry = at + 446 + 16 * r.below(4) as u64;
    match r.below(8) {
        0..=4 => {
            let field = r.pick(MBR_ENTRY);
            set(d, r, entry, field, ss);
        }
        5 | 6 => {
            // A link to an EBR there is, or to a sector made one.
            let (_, known) = *r.pick(ms);
            let total = d.size / ss;
            let lba = if r.below(2) == 0 { known } else { r.below(total.min(1 << 20) as usize) as u64 };
            let mut e = [0u8; 16];
            e[4] = *r.pick(&[0x05, 0x0f, 0x85]);
            e[8..12].copy_from_slice(&(lba.saturating_sub(base) as u32).to_le_bytes());
            e[12..16].copy_from_slice(&(total.min(u64::from(u32::MAX)) as u32).to_le_bytes());
            d.write(entry, &e);
            if lba > 0 {
                d.write(lba * ss + 510, &[0x55, 0xaa]);
            }
        }
        _ => {
            let sig: [u8; 2] = *r.pick(&[[0, 0], [0x55, 0xaa], [0xaa, 0x55]]);
            d.write(at + 510, &sig);
        }
    }
}

/// D cut or grown: to a sector it names, one byte or sector about it.
fn edit_size(d: &mut Device, r: &mut Rng, ss: u64) {
    let lba = *r.pick(&lbas(d, ss));
    let at = lba.saturating_mul(ss);
    let size = edge(r, d.size, 8, &[at, at.saturating_add(ss), at.saturating_sub(ss)]);
    if size > 0 {
        d.resize(size);
    }
}

/// A device target's input: its mode byte and disk.
fn split(data: &[u8]) -> Option<(u8, Device)> {
    let (&mode, rest) = data.split_first()?;
    Some((mode, Device::decode(rest)))
}

fn join(mode: u8, d: &Device, max: usize) -> Option<Vec<u8>> {
    let mut v = vec![mode];
    v.extend(d.encode());
    (v.len() <= max).then_some(v)
}

/// DATA (a mode byte and a disk) with 1 to 4 edits of its partition
/// table, from SEED.  None (libFuzzer's turn) for a quarter of the seeds,
/// a disk with no table, a result over MAX bytes.
pub fn table(data: &[u8], max: usize, seed: u32) -> Option<Vec<u8>> {
    let mut r = Rng::new(u64::from(seed) | (data.len() as u64) << 32);
    if r.below(4) == 0 {
        return None;
    }
    let (mut mode, mut d) = split(data)?;
    for n in 0..=r.below(4) {
        let mut at: Vec<(u64, Vec<u64>)> = [512, 4096].map(|ss| (ss, headers(&d, ss))).into();
        at.retain(|(_, hs)| !hs.is_empty());
        let ss = if at.is_empty() { *r.pick(&[512, 4096]) } else { r.pick(&at).0 };
        let ms = mbrs(&d, ss);
        if n == 0 && at.is_empty() && ms.is_empty() {
            return None;
        }
        match r.below(8) {
            0 => edit_size(&mut d, &mut r, ss),
            1 | 2 if !ms.is_empty() => edit_mbr(&mut d, &mut r, ss, &ms),
            _ if !at.is_empty() => {
                let (_, hs) = at.iter().find(|a| a.0 == ss).unwrap_or(&at[0]);
                edit_gpt(&mut d, &mut r, ss, hs);
            }
            _ if !ms.is_empty() => edit_mbr(&mut d, &mut r, ss, &ms),
            _ => {}
        }
    }
    if r.below(16) == 0 {
        mode &= !1; // as edited: the target mustn't mend them either
    } else {
        d.fix_gpt_crcs();
    }
    join(mode, &d, max)
}

/// DATA (a mode byte and a disk) with the JSON of its LUKS2 header edited
/// (`jsonmut`), in its area, which keeps its length: a byte changed at
/// random mostly leaves text that isn't JSON.  None for half the seeds, a
/// disk without such a header, a result over MAX bytes.
pub fn luks(data: &[u8], max: usize, seed: u32) -> Option<Vec<u8>> {
    if seed & 1 == 0 {
        return None;
    }
    let (mode, mut d) = split(data)?;
    let head = d.read(0, 16);
    if head.len() < 16 || !head.starts_with(b"LUKS\xba\xbe\0\x02") {
        return None;
    }
    let size = head[8..16].iter().fold(0, |v, &x| v << 8 | u64::from(x));
    // LUKS2's largest header, less the binary part before the JSON.
    let len = size.min(d.size).min(4 << 20).checked_sub(4096)? as usize;
    let area = d.read(4096, len);
    let text = area.split(|&b| b == 0).next()?;
    let mut new = crate::jsonmut::mutate(text, len, seed >> 1)?;
    new.resize(new.len().max(text.len()), 0);
    d.write(4096, &new);
    join(mode, &d, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seeds::d9_samples;
    use crate::util::crc32;
    use std::collections::BTreeSet;

    fn sample(name: &str) -> Device {
        let (_, _, p) = d9_samples(&crate::repo_root()).into_iter().find(|s| s.0 == name).unwrap();
        Device::decode(&std::fs::read(p).unwrap())
    }

    /// The header at LBA says its own checksum, and its entries'.
    fn sound(d: &Device, ss: u64, lba: u64) -> (bool, bool) {
        let mut h = d.read(lba * ss, ss as usize);
        if h.len() < 92 {
            return (false, false);
        }
        let (n, crc) = (le(&h, 12, 4) as usize, le(&h, 16, 4));
        h[16..20].fill(0);
        let head = (92..=ss as usize).contains(&n) && u64::from(crc32(&h[..n])) == crc;
        let len = (le(&h, 80, 4) * le(&h, 84, 4)) as usize;
        let at = le(&h, 72, 8).checked_mul(ss).filter(|a| len <= 1 << 20 && a.saturating_add(len as u64) <= d.size);
        (head, at.is_some_and(|a| u64::from(crc32(&d.read(a, len))) == le(&h, 88, 4)))
    }

    /// Every header field takes the values at and beside each of its
    /// limits, on a disk of either sector size.
    #[test]
    fn a_gpt_header_field_takes_its_edges() {
        for (name, ss) in [("gpt512", 512u64), ("gpt4096", 4096)] {
            let d = sample(name);
            let total = d.size / ss;
            assert_eq!(headers(&d, ss), [1, total - 1], "{name}");
            let mut r = Rng::new(1);
            for x in HEADER {
                let mut limits = match x.kind {
                    Kind::Bytes => continue,
                    Kind::Num(l) => l.to_vec(),
                    Kind::Size(l) => [l, &[ss]].concat(),
                    Kind::Lba => vec![1, 2, total],
                };
                limits.push(1);
                let mut have = BTreeSet::new();
                for _ in 0..6000 {
                    let mut e = d.clone();
                    set(&mut e, &mut r, ss, x, ss);
                    have.insert(le(&e.read(ss + x.at as u64, x.len), 0, x.len));
                }
                for v in limits.iter().flat_map(|l| [l - 1, *l, l + 1]).chain([top(x.len) - 1, top(x.len)]) {
                    assert!(have.contains(&v), "{name}: the field at {} is never {v}", x.at);
                }
            }
        }
    }

    /// Both headers of both sector sizes change, most under a checksum
    /// that is right (a header size out of its range has none).
    #[test]
    fn a_changed_header_stays_sound() {
        for (name, ss) in [("gpt512", 512u64), ("gpt4096", 4096)] {
            let d = sample(name);
            let data = join(0, &d, usize::MAX).unwrap();
            for lba in [1, d.size / ss - 1] {
                let (mut changed, mut good) = (0, 0);
                for seed in 0..1500 {
                    let Some(m) = table(&data, 1 << 20, seed) else { continue };
                    let (_, e) = split(&m).unwrap();
                    let (a, b) = (d.read(lba * ss, 92), e.read(lba * ss, 92));
                    if e.size == d.size && a[..8] == b[..8] && (a[8..16] != b[8..16] || a[20..88] != b[20..88]) {
                        changed += 1;
                        good += usize::from(sound(&e, ss, lba).0);
                    }
                }
                assert!(changed > 200 && good * 10 > changed * 7, "{name}, {lba}: {good} of {changed} changed headers are sound");
            }
        }
    }

    #[test]
    fn entries_and_the_mbr_change_under_sound_checksums() {
        let d = sample("gpt512");
        let data = join(1, &d, usize::MAX).unwrap();
        let (mut entries, mut mbr, mut left) = (0, 0, 0);
        for seed in 0..4000 {
            let Some(m) = table(&data, 1 << 20, seed) else { continue };
            let (mode, e) = split(&m).unwrap();
            left += usize::from(mode == 0);
            assert!(mode == 0 || headers(&e, 512).iter().all(|&l| {
                let n = le(&e.read(l * 512, 92), 12, 4);
                !(92..=512).contains(&n) || sound(&e, 512, l).0
            }), "seed {seed}");
            entries += usize::from(d.read(1024, 1024) != e.read(1024, 1024) && sound(&e, 512, 1) == (true, true));
            mbr += usize::from(d.read(446, 66) != e.read(446, 66));
        }
        assert!(entries > 300 && mbr > 300 && left > 50, "{entries} {mbr} {left}");
    }

    #[test]
    fn an_mbr_grows_a_chain() {
        let d = sample("mbr512");
        let data = join(0, &d, usize::MAX).unwrap();
        let most = (0..4000).filter_map(|s| table(&data, 1 << 20, s)).map(|m| mbrs(&split(&m).unwrap().1, 512).len()).max();
        assert!(most > Some(mbrs(&d, 512).len()), "{most:?}");
    }

    #[test]
    fn a_luks2_headers_json_changes_and_is_still_read() {
        let d = sample("luks2");
        let data = join(0, &d, usize::MAX).unwrap();
        let json = |d: &Device| {
            let a = d.read(4096, 12288);
            bko_holt::json::parse(std::str::from_utf8(a.split(|&b| b == 0).next().unwrap()).unwrap())
        };
        let was = json(&d).unwrap();
        let (mut n, mut changed) = (0, 0);
        for seed in (1..1000).step_by(2) {
            let Some(m) = luks(&data, 1 << 20, seed) else { continue };
            let (_, e) = split(&m).unwrap();
            n += 1;
            changed += usize::from(json(&e).unwrap() != was);
            assert_eq!((e.size, e.read(0, 4096)), (d.size, d.read(0, 4096)));
        }
        assert!(n > 400 && changed > n * 6 / 10, "{changed} of {n}");
        // A LUKS1 header and a cut one are libFuzzer's.
        let one = join(0, &sample("luks1"), usize::MAX).unwrap();
        assert!((0..100).all(|s| luks(&one, 1 << 20, s).is_none() && luks(b"\0LUKS\xba\xbe\0\x02", 1 << 20, s).is_none()));
    }

    /// What is no disk, no table, or too long goes to libFuzzer; nothing
    /// panics on a mutated mutant, or on noise.
    #[test]
    fn odd_inputs() {
        let ext = join(0, &sample("ext4"), usize::MAX).unwrap();
        let gpt = join(0, &sample("gpt512"), usize::MAX).unwrap();
        for seed in 0..200 {
            assert!(table(&[], 100, seed).is_none() && luks(&[], 100, seed).is_none());
            assert!(table(&ext, 1 << 20, seed).is_none(), "ext4 has no table");
            assert!(table(&gpt, 40, seed).is_none_or(|m| m.len() <= 40), "cut to nothing, or left");
        }
        let mut r = Rng::new(7);
        for name in ["gpt512", "gpt4096", "gpt-hybrid", "mbr512", "mbr4096", "dragonfly6-disk"] {
            for mode in [0, 1] {
                let first = join(mode, &sample(name), usize::MAX).unwrap();
                let mut cur = first.clone();
                for _ in 0..1500 {
                    let s = r.next_u64() as u32;
                    if let Some(m) = table(&cur, 1 << 16, s) {
                        cur = m;
                    } else {
                        // libFuzzer's turn: any byte, or the start over.
                        let i = r.below(cur.len());
                        cur[i] = r.next_u64() as u8;
                    }
                    if r.below(40) == 0 {
                        cur = first.clone();
                    }
                }
            }
        }
    }
}
