//! A JSON-aware mutator for `layout` (docs/design/ottergrind2.md §4.1): a
//! corpus dump edited the way a damaged or odd one would be: boundary
//! numbers, keys dropped or doubled, list entries swapped, dropped or
//! doubled, values of another type, deeper nesting, a subtree copied from
//! elsewhere, strings that a shell, a path or a terminal takes badly.  The
//! fuzz wrapper calls it from `fuzz_mutator!`; input that isn't JSON goes
//! to libFuzzer's own mutator.

use crate::util::Rng;
use bko_holt::json::{self, Value};

/// Numbers a mutated field takes: the edges of each width, sector and
/// alignment edges, zero and one.
pub const BOUNDARY: &[i128] = &[
    0, 1, -1, 2, 7, 8, 511, 512, 513, 4095, 4096, 4097, 65535, 65536, 1 << 20, (1 << 20) + 1,
    (1 << 31) - 1, 1 << 31, (1 << 32) - 1, 1 << 32, 1 << 40, (1 << 53) + 1, i64::MAX as i128,
    i64::MIN as i128, u64::MAX as i128, (u64::MAX as i128) - 511,
];

/// Strings a mutated field takes: quotes, a shell's specials, a path's
/// specials, control and non-UTF-8-looking characters, long and empty.
pub const STRINGS: &[&str] = &[
    "", " ", "'", "x'", "it's", "\"", "a\"b", "$(id)", "`id`", "a b", "a\nb", "a\tb", "\\", "/", "..",
    "../..", "/mnt/x'", "-n", "--", "\u{1b}[31m", "\u{ff}", "\u{fffd}", "\u{202e}", "\0", "*", "~",
    "%s%n", "UUID=", "LABEL=x'", "/dev/sda1", "none", "ext4", "vfat", "zfs", "swap",
];

/// Every node's path from the root: object keys and array indices.
#[derive(Clone, Debug)]
enum Step {
    Key(usize),
    Idx(usize),
}

fn paths(v: &Value, at: &mut Vec<Step>, out: &mut Vec<Vec<Step>>) {
    out.push(at.clone());
    match v {
        Value::Obj(kv) => {
            for (i, (_, x)) in kv.iter().enumerate() {
                at.push(Step::Key(i));
                paths(x, at, out);
                at.pop();
            }
        }
        Value::Arr(a) => {
            for (i, x) in a.iter().enumerate() {
                at.push(Step::Idx(i));
                paths(x, at, out);
                at.pop();
            }
        }
        _ => {}
    }
}

fn node<'a>(v: &'a mut Value, p: &[Step]) -> Option<&'a mut Value> {
    let mut cur = v;
    for s in p {
        cur = match (cur, s) {
            (Value::Obj(kv), Step::Key(i)) => &mut kv.get_mut(*i)?.1,
            (Value::Arr(a), Step::Idx(i)) => a.get_mut(*i)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn number(r: &mut Rng, old: Option<i128>) -> Value {
    let n = match (r.below(4), old) {
        // A float past i128 comes as its MAX or MIN.
        (0, Some(o)) => o.saturating_add(1),
        (1, Some(o)) => o.saturating_sub(1),
        (2, Some(o)) => o.saturating_mul(2).saturating_add(i128::from(r.below(2) as u8)),
        _ => *r.pick(BOUNDARY),
    };
    if let Ok(u) = u64::try_from(n) {
        Value::UInt(u)
    } else if let Ok(i) = i64::try_from(n) {
        Value::Int(i)
    } else {
        Value::Float(n as f64)
    }
}

fn string(r: &mut Rng, old: &str) -> String {
    // A number kept as text, as LUKS2's offsets and sizes are.
    if let (Ok(n), 0) = (old.parse::<u64>(), r.below(2)) {
        return number(r, Some(i128::from(n))).compact();
    }
    match r.below(5) {
        0 => format!("{old}{}", r.pick(STRINGS)),
        1 => format!("{}{old}", r.pick(STRINGS)),
        2 => old.repeat(2 + r.below(40)),
        _ => (*r.pick(STRINGS)).to_string(),
    }
}

/// One edit of V at a random node.
fn edit(v: &mut Value, r: &mut Rng) {
    let mut all = Vec::new();
    paths(v, &mut Vec::new(), &mut all);
    let p = r.pick(&all).clone();
    // A subtree from elsewhere, for a splice.
    let other = {
        let q = r.pick(&all).clone();
        node(v, &q).map(|x| x.clone())
    };
    let Some(n) = node(v, &p) else { return };
    match r.below(10) {
        0 | 1 => {
            *n = match &*n {
                Value::Int(i) => number(r, Some(i128::from(*i))),
                Value::UInt(u) => number(r, Some(i128::from(*u))),
                Value::Float(f) => number(r, Some(*f as i128)),
                Value::Str(s) => Value::Str(string(r, s)),
                Value::Bool(b) => Value::Bool(!b),
                _ => number(r, None),
            }
        }
        2 => match n {
            Value::Obj(kv) if !kv.is_empty() => {
                let i = r.below(kv.len());
                kv.remove(i);
            }
            Value::Arr(a) if !a.is_empty() => {
                let i = r.below(a.len());
                a.remove(i);
            }
            _ => *n = Value::Null,
        },
        3 => match n {
            Value::Obj(kv) if !kv.is_empty() => {
                let i = r.below(kv.len());
                let dup = kv[i].clone();
                kv.insert(r.below(kv.len() + 1), dup);
            }
            Value::Arr(a) if !a.is_empty() => {
                let i = r.below(a.len());
                let dup = a[i].clone();
                a.insert(r.below(a.len() + 1), dup);
            }
            _ => {}
        },
        4 => match n {
            Value::Arr(a) if a.len() > 1 => {
                let (i, j) = (r.below(a.len()), r.below(a.len()));
                a.swap(i, j);
            }
            Value::Obj(kv) if kv.len() > 1 => {
                let (i, j) = (r.below(kv.len()), r.below(kv.len()));
                let t = kv[i].1.clone();
                kv[i].1 = kv[j].1.clone();
                kv[j].1 = t;
            }
            _ => {}
        },
        5 => {
            // Another type.
            *n = match r.below(6) {
                0 => Value::Null,
                1 => Value::Bool(r.below(2) == 0),
                2 => Value::Str(n.compact()),
                3 => number(r, None),
                4 => Value::Arr(vec![n.clone()]),
                _ => Value::Obj(Vec::new()),
            }
        }
        6 => {
            // Deeper.
            let inner = n.clone();
            *n = if r.below(2) == 0 { Value::Arr(vec![inner]) } else { Value::Obj(vec![("x".into(), inner)]) };
        }
        7 => {
            if let Some(o) = other {
                *n = o;
            }
        }
        8 => {
            if let Value::Obj(kv) = n {
                if !kv.is_empty() {
                    let i = r.below(kv.len());
                    kv[i].0 = string(r, &kv[i].0.clone());
                }
            }
        }
        _ => {
            if let Value::Str(s) = n {
                // A name a shell or a path reads badly, at its end.
                let end: &&str = r.pick(&["'", "\"", " ", "\n", "$(x)", "/..", "\\"]);
                s.push_str(end);
            } else {
                *n = number(r, None);
            }
        }
    }
}

/// DATA mutated as JSON (1 to 4 edits, from SEED), printed as dumps are;
/// None when DATA isn't JSON or the result is over MAX bytes.
pub fn mutate(data: &[u8], max: usize, seed: u32) -> Option<Vec<u8>> {
    let t = std::str::from_utf8(data).ok()?;
    let mut v = json::parse(t).ok()?;
    let mut r = Rng::new(u64::from(seed) | (data.len() as u64) << 32);
    for _ in 0..=r.below(4) {
        edit(&mut v, &mut r);
    }
    let out = if r.below(4) == 0 { v.compact() } else { v.pretty() }.into_bytes();
    (out.len() <= max).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutates_and_stays_json() {
        let src = br#"{"storage":{"disks":[{"name":"vda","size_bytes":1024,"partitions":[{"n":1},{"n":2}]}]},"os":{"id":"debian"}}"#;
        let mut changed = 0;
        for s in 0..500 {
            if let Some(m) = mutate(src, 1 << 20, s) {
                assert!(json::parse(std::str::from_utf8(&m).unwrap()).is_ok());
                if json::parse(std::str::from_utf8(&m).unwrap()).unwrap() != json::parse(std::str::from_utf8(src).unwrap()).unwrap() {
                    changed += 1;
                }
            }
        }
        assert!(changed > 300, "{changed} of 500 changed");
        assert!(mutate(b"not json", 100, 1).is_none());
        assert!(mutate(src, 10, 1).is_none());
    }

    #[test]
    fn a_number_kept_as_text_takes_numbers() {
        let mut r = Rng::new(3);
        let have: std::collections::BTreeSet<String> = (0..2000).map(|_| string(&mut r, "4096")).collect();
        for v in ["4095", "4097", "8192", "0", "-1", "18446744073709551615", "x'"] {
            assert!(have.contains(v), "{v}");
        }
    }

    #[test]
    fn numbers_past_i128_dont_overflow() {
        // A float past i128 reads as its MAX or MIN, and `+ 1`, `- 1` or
        // `* 2` of that panicked, which `layout` would have called a crash.
        for src in ["[1e300,1e300,1e300]", "[-1e300,-1e300]", "[5,1e39]", "[1e38,-1e38]"] {
            for s in 0..500 {
                let m = mutate(src.as_bytes(), 1 << 20, s).unwrap();
                assert!(json::parse(std::str::from_utf8(&m).unwrap()).is_ok(), "{src}, seed {s}");
            }
        }
    }
}
