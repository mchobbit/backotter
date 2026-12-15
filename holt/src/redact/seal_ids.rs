use super::seal::Sealer;
use super::spans::hex_bytes;
use super::tables::WELL_KNOWN;
use super::{Edge, Kind};

impl Sealer {
    pub(super) fn uuid(&mut self, b: [u8; 16], kind: Kind) {
        let canon = crate::bytes::uuid(&b);
        if WELL_KNOWN.contains(&canon.as_str()) || self.c.types.contains(&canon) {
            return;
        }
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original == canon || e.original == crate::bytes::hex(&b))
        {
            return;
        }
        let tag = if kind == Kind::MachineId {
            "mid"
        } else {
            "uuid"
        };
        let first = if kind == Kind::MachineId { 0xbd } else { 0xbc };
        let forms = self.next(tag, |n| {
            let mut p = [0u8; 16];
            p[0] = first;
            p[6] = 0x40;
            p[8] = 0x80;
            p[12..].copy_from_slice(&(n as u32).to_be_bytes());
            vec![crate::bytes::hex(&p), crate::bytes::uuid(&p)]
        });
        let p: Vec<u8> = hex_bytes(&forms[0]);
        let pc = crate::bytes::uuid(&p);
        let (oh, ph) = (crate::bytes::hex(&b), crate::bytes::hex(&p));
        self.entry(
            kind,
            if kind == Kind::MachineId {
                oh.clone()
            } else {
                canon.clone()
            },
            if kind == Kind::MachineId {
                ph.clone()
            } else {
                pc.clone()
            },
        );
        let colon = |h: &str| format!("{}:{}:{}:{}", &h[0..8], &h[8..16], &h[16..24], &h[24..32]);
        for (f, t) in [
            (canon.clone(), pc.clone()),
            (oh.clone(), ph.clone()),
            (colon(&oh), colon(&ph)),
        ] {
            self.sub(&f, &t, Edge::Any);
            self.sub(f.to_ascii_uppercase(), t.to_ascii_uppercase(), Edge::Any);
            self.ascii_bin(&f, &t);
            self.ascii_bin(&f.to_ascii_uppercase(), &t.to_ascii_uppercase());
        }
        // Raw: in on-disk order, and as EFI and GPT store GUIDs.
        self.bin(b.to_vec(), p.clone(), false);
        let mixed = |x: &[u8]| -> Vec<u8> {
            let mut m = x.to_vec();
            m[0..4].reverse();
            m[4..6].reverse();
            m[6..8].reverse();
            m
        };
        self.bin(mixed(&b), mixed(&p), false);
    }

    pub(super) fn lvm(&mut self, s: &str) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original.replace('-', "") == s)
        {
            return;
        }
        let dashed = |x: &str| {
            format!(
                "{}-{}-{}-{}-{}-{}-{}",
                &x[0..6],
                &x[6..10],
                &x[10..14],
                &x[14..18],
                &x[18..22],
                &x[22..26],
                &x[26..32]
            )
        };
        // Both forms checked against the dump: a redacted dump redacted
        // again (check_plan on a corpus dump) has pseudonyms that appear only
        // dashed (a PV's UUID), which a new one mustn't take.
        let forms = self.next("lvm", |n| {
            let p = format!("bkoLVM{n:026}");
            vec![dashed(&p), p]
        });
        let p = forms[1].clone();
        self.entry(Kind::Uuid, dashed(s), dashed(&p));
        self.sub(dashed(s), dashed(&p), Edge::Any);
        self.sub(s, &p, Edge::Any);
        self.ascii_bin(&dashed(s), &dashed(&p));
        self.ascii_bin(s, &p);
    }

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
