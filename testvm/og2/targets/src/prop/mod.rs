//! S2's property targets (docs/design/ottergrind2.md §4.2): each a plain
//! `fn(&[u8]) -> Verdict` like S1's, its input the bytes a generator draws
//! from (`Gen`: every choice one or more bytes, 0 when the input is used
//! up, so libFuzzer's mutations and its minimizer work on the structure,
//! and a shorter input is a plainer case), and the cases the host checks
//! compare with outside oracles (`cases`, `og2-replay prop`).
//!
//!   prop_json    P1: `json` round trip, `parse(print(v)) == v` for the
//!                compact and the pretty printer; `print(parse(s))` a
//!                fixed point
//!   prop_bytes   P2: `unbase64(base64(b)) == b`, `utf16le` of UTF-16LE,
//!                crc32 and sha256 against og2's own (util.rs); the host
//!                check adds Python's base64, zlib and hashlib
//!   prop_quote   P3: `shell_quote` read back by an independent POSIX sh
//!                word reader; the host check runs `sh -c "printf %s Q"`
//!                under dash and bash
//!   prop_names   P4: `udev_decode(udev_encode(s)) == s` and udev_encode's
//!                output alphabet (libblkid's; `udev_encode` through the
//!                overlay); `safe_name` never passes `/`, `.`, `..`, NUL
//!   prop_time    P5: holt's `tz::Rule` (overlay) against bko-rescue's
//!                `time::Rule` on generated POSIX rules and instants; the
//!                host check compares glibc (`TZ=RULE`, `time.tzset()`)
//!   prop_tables  P6: `writetable::plan` then `parttable::read_table`
//!                gives back the geometry; the host check reads the same
//!                image with `sfdisk --json` and `sgdisk`
//!
//! P7's probe (`og2-replay prop probe FILE`) prints `probe_all`'s answer
//! for the host's mkfs grinder to compare with blkid and the fs tools.
//! A property's finding is an oracle finding (oracle, path, class,
//! module); its regression test is the S1 fixture (`og2 replay`).

pub mod draw;
pub mod props;
pub mod tables;

pub use draw::Gen;

use crate::registry::Target;

const fn p(name: &'static str, body: fn(&[u8]) -> crate::Verdict, overlay: bool) -> Target {
    Target { name, krate: "holt", body, max_len: None, overlay, mutator: false }
}

/// The property targets (holt's fuzz crate: `fuzz/holt/fuzz_targets/NAME.rs`).
pub const PROPS: &[Target] = &[
    p("prop_json", props::json, false),
    p("prop_bytes", props::bytes, false),
    p("prop_quote", props::quote, false),
    p("prop_names", props::names, true),
    p("prop_time", props::time, true),
    p("prop_tables", tables::tables, false),
];

/// The host checks' cases of property NAME (`bytes`, `quote`, `time`,
/// `tables`), seeded: one JSON object a line.  `tables` writes its images
/// into DIR.
///
/// # Errors
///
/// An unknown NAME, or `tables` without a DIR it can write.
pub fn cases(name: &str, seed: u64, count: usize, dir: Option<&std::path::Path>) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let s = seed.wrapping_mul(1_000_003).wrapping_add(i as u64);
        let mut g = Gen::seeded(s, 512);
        let line = match name {
            "bytes" => props::bytes_case(&mut g),
            "quote" => props::quote_case(&mut g),
            "time" => props::time_case(&mut g),
            "tables" => {
                let d = dir.ok_or("prop tables: an image dir")?;
                tables::case(&mut g, &d.join(format!("{s}.img")))?
            }
            _ => return Err(format!("no property {name:?} with host cases (bytes, quote, time, tables)")),
        };
        out.push(format!("{{\"seed\":{s},{}", &line[1..]));
    }
    Ok(out)
}

/// `probe_all` over FILE, as JSON (P7: the mkfs grinder's other side).
///
/// # Errors
///
/// FILE can't be opened.
pub fn probe_json(file: &std::path::Path) -> Result<String, String> {
    let src = bko_holt::bytes::FileSource::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let v: Vec<bko_holt::json::Value> = bko_holt::probe::probe_all(&src).iter().map(|c| c.to_json()).collect();
    Ok(bko_holt::json::Value::Arr(v).compact())
}

/// S as a JSON string (og2's own escaper: a case line must not depend on
/// the printer P1 grinds).
pub fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Runs property NAME over COUNT seeded inputs of LEN bytes: the first
/// finding, with its input (the plants' local proofs and the unit tests:
/// "found within a small budget").
pub fn search(name: &str, seed: u64, count: usize, len: usize) -> Option<(Vec<u8>, crate::Finding)> {
    for i in 0..count {
        let data = Gen::seeded(seed.wrapping_add(i as u64), len).into_bytes();
        if let Err(f) = crate::run(name, &data) {
            return Some((data, f));
        }
    }
    None
}
