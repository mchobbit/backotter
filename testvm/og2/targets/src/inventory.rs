//! testvm/og2/inventory.tsv and its check (docs/design/ottergrind2.md
//! §4.1, "Inventory"): one row per parser of untrusted bytes or text in
//! holt/src and rescue/src, saying what grinds it: a target's name, `d9`
//! (D9's sweep in holt's own tests), or `waiver` (an FFI-bound reader, a
//! command line's argument, a reader whose bytes a row's parser takes).
//!
//! Columns, tab-separated (`#` lines are comments): FILE (from the repo
//! root), FN (the function's name; one row covers every fn of that name in
//! the file), MAP (target, `d9` or `waiver`), NOTE (for a waiver: why).
//!
//! The check greps `fn (parse|decode|unpack|read_|from_json|scan_|scrub_)`
//! over both trees, less test code (`#[cfg(test)]` modules, and files
//! only a `#[cfg(test)]` declaration brings in), and fails on a function
//! the table lacks, a row the grep doesn't find, a MAP that is no target,
//! and a waiver without a note.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const PREFIXES: &[&str] = &["parse", "decode", "unpack", "read_", "from_json", "scan_", "scrub_"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub file: String,
    pub func: String,
    pub map: String,
    pub note: String,
}

/// Reads inventory.tsv's text.
///
/// # Errors
///
/// A row without four columns.
pub fn parse(text: &str) -> Result<Vec<Row>, String> {
    let mut out = Vec::new();
    for (n, l) in text.lines().enumerate() {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() != 4 {
            return Err(format!("inventory.tsv:{}: {} columns, not 4", n + 1, f.len()));
        }
        out.push(Row { file: f[0].into(), func: f[1].into(), map: f[2].into(), note: f[3].into() });
    }
    Ok(out)
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut es: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    es.sort();
    for p in es {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// The child module files a file brings in only under `#[cfg(test)]`
/// (`#[cfg(test)] mod d9;`), as paths.
fn test_only_children(path: &Path, text: &str) -> Vec<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = if stem == "mod" || stem == "lib" || stem == "main" { dir.to_path_buf() } else { dir.join(&stem) };
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if *l != "#[cfg(test)]" {
            continue;
        }
        let mut j = i + 1;
        let mut path_attr = None;
        while j < lines.len() && lines[j].starts_with("#[") {
            if let Some(p) = lines[j].strip_prefix("#[path = \"").and_then(|p| p.strip_suffix("\"]")) {
                path_attr = Some(p.to_string());
            }
            j += 1;
        }
        let Some(decl) = lines.get(j) else { continue };
        let decl = decl.trim_start_matches("pub(crate) ").trim_start_matches("pub ");
        if let Some(name) = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) {
            match path_attr {
                Some(p) => out.push(dir.join(p)),
                None => {
                    out.push(base.join(format!("{name}.rs")));
                    out.push(base.join(name).join("mod.rs"));
                }
            }
        }
    }
    out
}

/// A file's functions that the grep finds, less those in `#[cfg(test)]`
/// modules (rustfmt's layout: the module ends at a `}` at its own indent).
pub fn grep_file(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        if t == "#[cfg(test)]" {
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim_start().starts_with("#[") {
                j += 1;
            }
            if let Some(m) = lines.get(j) {
                let mt = m.trim_start();
                let indent = &m[..m.len() - mt.len()];
                let mt = mt.trim_start_matches("pub(crate) ").trim_start_matches("pub(super) ").trim_start_matches("pub ");
                if mt.starts_with("mod ") && mt.ends_with('{') {
                    let end = format!("{indent}}}");
                    let mut k = j + 1;
                    while k < lines.len() && lines[k] != end {
                        k += 1;
                    }
                    i = k + 1;
                    continue;
                }
                if mt.starts_with("fn ") {
                    // One test-only function: to its closing `}`.
                    let end = format!("{indent}}}");
                    let mut k = j + 1;
                    while k < lines.len() && lines[k] != end {
                        k += 1;
                    }
                    i = k + 1;
                    continue;
                }
            }
        }
        let mut s = t;
        while let Some(p) = s.find("fn ") {
            let before_ok = p == 0 || !s.as_bytes()[p - 1].is_ascii_alphanumeric() && s.as_bytes()[p - 1] != b'_';
            let rest = &s[p + 3..];
            let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if before_ok && !t.starts_with("//") && PREFIXES.iter().any(|x| name.starts_with(x)) {
                out.insert(name);
            }
            s = &s[p + 3..];
        }
        i += 1;
    }
    out
}

/// The grep over ROOT's holt/src and rescue/src: (file from ROOT, fn).
pub fn grep(root: &Path) -> BTreeSet<(String, String)> {
    let mut files = Vec::new();
    for d in ["holt/src", "rescue/src"] {
        rs_files(&root.join(d), &mut files);
    }
    let texts: Vec<(PathBuf, String)> = files.iter().filter_map(|p| std::fs::read_to_string(p).ok().map(|t| (p.clone(), t))).collect();
    let mut test_only: BTreeSet<PathBuf> = BTreeSet::new();
    for (p, t) in &texts {
        test_only.extend(test_only_children(p, t));
    }
    // A file under a test-only module's directory is test-only too.
    let is_test = |p: &Path| test_only.iter().any(|t| p == t || t.file_name().is_some_and(|n| n == "mod.rs") && p.starts_with(t.parent().unwrap_or(t)) || p.starts_with(t.with_extension("")));
    let mut out = BTreeSet::new();
    for (p, t) in &texts {
        if is_test(p) || p.file_name().is_some_and(|n| n == "fuzz_api.rs") {
            continue;
        }
        let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
        for f in grep_file(t) {
            out.insert((rel.clone(), f));
        }
    }
    out
}

/// What the check found wrong (empty: the inventory holds).
pub fn check(root: &Path, rows: &[Row], targets: &[&str]) -> Vec<String> {
    let mut bad = Vec::new();
    let mut by: BTreeMap<(String, String), &Row> = BTreeMap::new();
    for r in rows {
        if by.insert((r.file.clone(), r.func.clone()), r).is_some() {
            bad.push(format!("{} {}: two rows", r.file, r.func));
        }
        if !(r.map == "d9" || r.map == "waiver" || targets.contains(&r.map.as_str())) {
            bad.push(format!("{} {}: {:?} is no target, d9 or waiver", r.file, r.func, r.map));
        }
        if r.map == "waiver" && r.note.trim().is_empty() {
            bad.push(format!("{} {}: a waiver needs its reason", r.file, r.func));
        }
    }
    let found = grep(root);
    for (f, func) in &found {
        if !by.contains_key(&(f.clone(), func.clone())) {
            bad.push(format!("{f} {func}: a parser inventory.tsv lacks"));
        }
    }
    for k in by.keys() {
        if !found.contains(k) {
            bad.push(format!("{} {}: in inventory.tsv, not in the tree (gone or renamed?)", k.0, k.1));
        }
    }
    bad
}

/// Where inventory.tsv is: `$OG2_INVENTORY`, or testvm/og2/inventory.tsv.
pub fn path() -> PathBuf {
    std::env::var_os("OG2_INVENTORY").map_or_else(|| crate::repo_root().join("testvm/og2/inventory.tsv"), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grep_skips_test_modules() {
        let t = "pub fn parse_a() {}\nfn helper() {}\n#[cfg(test)]\nmod tests {\n    fn parse_in_test() {}\n}\nfn decode_b() {}\n    fn read_c(&self) {}\n// fn parse_comment\n";
        let g = grep_file(t);
        assert_eq!(g.into_iter().collect::<Vec<_>>(), ["decode_b", "parse_a", "read_c"]);
    }

    #[test]
    fn the_inventory_holds() {
        let root = crate::repo_root();
        let rows = parse(&std::fs::read_to_string(path()).unwrap()).unwrap();
        let names: Vec<&str> = crate::registry::TARGETS.iter().map(|t| t.name).collect();
        let bad = check(&root, &rows, &names);
        assert!(bad.is_empty(), "inventory.tsv:\n  {}", bad.join("\n  "));
    }
}
