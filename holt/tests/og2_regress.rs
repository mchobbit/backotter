//! OtterGrind2's regression tests (docs/design/ottergrind2.md §5.4): one
//! `#[test]` per finding SIG, written by `og2 regress SIG`, reading its
//! input from tests/fixtures/og2/TARGET/SIG.bin.  Each failed on the head it
//! was written on; its fix makes it pass.  `og2 replay` runs them.

fn og2_fixture(target: &str, sig: &str) -> Vec<u8> {
    let p = format!(
        "{}/tests/fixtures/og2/{target}/{sig}.bin",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// og2 346ac003824e5f46: round-trip json.compact differs: a number past f64 read as an infinity, printed as null (target json, arm -)
#[test]
fn og2_346ac003824e5f46() {
    let data = og2_fixture("json", "346ac003824e5f46");
    let rest: &[u8] = data.get(1..).unwrap_or(&[]);
    let t = String::from_utf8_lossy(rest).into_owned();
    let s = String::from_utf8_lossy(&data).into_owned();
    let _ = (&rest, &t, &s);
    if let Ok(v) = bko_holt::json::parse(&s) {
        for out in [v.compact(), v.pretty()] {
            assert_eq!(
                bko_holt::json::parse(&out).as_ref(),
                Ok(&v),
                "printed {out:?}"
            );
        }
    }
}
