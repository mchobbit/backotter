//! The bundle (docs/design/bko-backup.md, decision 4 and Run step 1):
//! `bko-backup`, `bko-holt` and `rustic-bko` of one image round, installed
//! together under `/usr/local/lib/backotter/` with one `SHA256SUMS`.  Each
//! run checks every file the sums name still has its sum, and that the
//! two it runs are named.  The sums' form is the `backup-bin` set's
//! (`HASH  linux-<arch>/NAME`, BB13), or the installed one (`HASH  NAME`):
//! the `linux-<arch>/` before a name is taken off.

use crate::exit::{Exit, Stop};
use std::path::Path;

pub const SUMS: &str = "SHA256SUMS";
pub const RUSTIC: &str = "rustic-bko";
pub const HOLT: &str = "bko-holt";

/// The files SUMS' text names, each with its sum.
///
/// # Errors
///
/// A line that isn't `HASH  NAME` (64 lower-case hex digits, a plain
/// name), or a name twice.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if l.trim().is_empty() {
            continue;
        }
        let bad = || format!("{SUMS} line {}: {l:?} isn't `HASH  NAME`", i + 1);
        let (hash, name) = l
            .split_once("  ")
            .or_else(|| l.split_once(" *"))
            .ok_or_else(bad)?;
        let name = name.trim_end();
        let name = match name.split_once('/') {
            Some((dir, rest)) if dir.starts_with("linux-") => rest,
            _ => name,
        };
        if !crate::rustic::parse::is_id(hash)
            || name.is_empty()
            || name.contains('/')
            || name.starts_with('.')
        {
            return Err(bad());
        }
        if out.iter().any(|(n, _)| n == name) {
            return Err(format!("{SUMS}: {name} is named twice"));
        }
        out.push((name.to_string(), hash.to_string()));
    }
    Ok(out)
}

/// Run step 1's check of the bundle in DIR.
///
/// # Errors
///
/// Exit 1: no sums (the bundle isn't installed: setup, BB7), the sums
/// don't name rustic-bko and bko-holt, or a file isn't there or has
/// another sum.
pub fn verify(dir: &Path) -> Result<(), Stop> {
    let fail = |t: String| Stop::new(Exit::Failed, "bundle", t);
    let sums = dir.join(SUMS);
    let text = std::fs::read_to_string(&sums).map_err(|e| {
        fail(format!(
            "the bundle's {}: {e}: install the bundle (`bko-backup setup`)",
            sums.display()
        ))
    })?;
    let list = parse(&text).map_err(|e| fail(format!("{}: {e}", sums.display())))?;
    for need in [RUSTIC, HOLT] {
        if !list.iter().any(|(n, _)| n == need) {
            return Err(fail(format!("{} doesn't name {need}", sums.display())));
        }
    }
    for (name, want) in &list {
        let p = dir.join(name);
        let bytes =
            std::fs::read(&p).map_err(|e| fail(format!("the bundle's {}: {e}", p.display())))?;
        let got = bko_holt::bytes::sha256_hex(&bytes);
        if got != *want {
            return Err(fail(format!(
                "the bundle's {} isn't the one installed (SHA-256 {got}, {SUMS} says {want}): install the bundle again",
                p.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";

    #[test]
    fn sums_read() {
        let l = parse(&format!("{H}  linux-amd64/bko-holt\n{H}  rustic-bko\n\n")).unwrap();
        assert_eq!(l[0].0, "bko-holt");
        assert_eq!(l[1].0, "rustic-bko");
        for bad in [
            format!("{H} bko-holt"),
            format!("{H}  ../x"),
            format!("{H}  a/b"),
            format!("{}  x", &H[1..]),
            format!("{H}  x\n{H}  x"),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bundle_checked() {
        let t = bko_holt::testutil::TempDir::new("bkob-bundle");
        let d = t.path();
        assert!(verify(d).unwrap_err().text.contains("install the bundle"));
        std::fs::write(d.join(RUSTIC), b"r").unwrap();
        std::fs::write(d.join(HOLT), b"h").unwrap();
        let sum = |b: &[u8]| bko_holt::bytes::sha256_hex(b);
        std::fs::write(d.join(SUMS), format!("{}  rustic-bko\n", sum(b"r"))).unwrap();
        assert!(
            verify(d)
                .unwrap_err()
                .text
                .contains("doesn't name bko-holt")
        );
        std::fs::write(
            d.join(SUMS),
            format!(
                "{}  rustic-bko\n{}  linux-arm64/bko-holt\n",
                sum(b"r"),
                sum(b"h")
            ),
        )
        .unwrap();
        verify(d).unwrap();
        std::fs::write(d.join(HOLT), b"changed").unwrap();
        assert!(
            verify(d)
                .unwrap_err()
                .text
                .contains("isn't the one installed")
        );
    }
}
