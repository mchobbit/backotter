//! testvm/og2/sig-golden.tsv: the one SIG definition (docs/design/ottergrind2.md
//! §5.2), shared with og2lib's sig.py, whose tests check the same rows.
//! `kind` rows are og2lib's other kinds and `ck` rows its cause keys (sig.py
//! only): counted, not checked.

use std::collections::BTreeMap;
use std::path::PathBuf;

use og2_targets::finding::indices_out;
use og2_targets::sig;

fn unesc(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' && i + 1 < c.len() {
            match c[i + 1] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                'u' => {
                    let h: String = c[i + 2..i + 6].iter().collect();
                    out.push(char::from_u32(u32::from_str_radix(&h, 16).unwrap()).unwrap());
                    i += 6;
                    continue;
                }
                x => panic!("bad escape \\{x}"),
            }
            i += 2;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

#[test]
fn golden_vectors() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sig-golden.tsv");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let r: Vec<&str> = line.split('\t').collect();
        let at = format!("sig-golden.tsv:{}", n + 1);
        *seen.entry(r[0].to_string()).or_default() += 1;
        match r[0] {
            "norm" => assert_eq!(sig::normalize(&unesc(r[1])), unesc(r[2]), "{at}"),
            "path" => assert_eq!(indices_out(&unesc(r[1])), unesc(r[2]), "{at}"),
            "frame" => {
                let file = (r[2] != "-").then(|| unesc(r[2]));
                let fr = sig::frame_of(&unesc(r[1]), file.as_deref());
                assert_eq!(fr.as_deref().unwrap_or("-"), r[3], "{at}");
            }
            "crash" => {
                let frames: Vec<String> = if r[3] == "-" { vec![] } else { r[3].split(" | ").map(String::from).collect() };
                let c = sig::crash_canonical(r[1], &unesc(r[2]), &frames);
                assert_eq!(sig::sig_of(&c), r[4], "{at}");
            }
            "oracle" => {
                let c = sig::oracle_canonical(r[1], &unesc(r[2]), r[3], r[4]);
                assert_eq!(sig::sig_of(&c), r[5], "{at}");
            }
            "log" => match sig::parse(&unesc(r[1])) {
                None => assert_eq!((r[2], r[3]), ("-", "-"), "{at}: no parse"),
                Some(p) => {
                    assert_eq!(p.canonical(), unesc(r[2]), "{at}");
                    assert_eq!(p.sig(), r[3], "{at}");
                }
            },
            "kind" | "ck" => {}
            t => panic!("{at}: unknown row type {t}"),
        }
    }
    for t in ["norm", "path", "frame", "crash", "oracle", "log"] {
        assert!(seen.get(t).copied().unwrap_or(0) > 0, "no {t} rows");
    }
}
