//! The files around the bodies agree with the registry: one fuzz wrapper
//! and `[[bin]]` per target (and none else), the mutators, the
//! overlay's marker on every appended line, each plant's marker, JSON and
//! local test.

use std::path::PathBuf;

use og2_targets::registry::all;

fn og2() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(p: &PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn one_wrapper_per_target() {
    for krate in ["holt", "rescue"] {
        let dir = og2().join("fuzz").join(krate);
        let manifest = read(&dir.join("Cargo.toml"));
        let mut want: Vec<&str> = all().filter(|t| t.krate == krate).map(|t| t.name).collect();
        want.sort_unstable();
        let mut have: Vec<String> = std::fs::read_dir(dir.join("fuzz_targets"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().trim_end_matches(".rs").to_string())
            .collect();
        have.sort();
        assert_eq!(have, want, "{krate}'s fuzz_targets");
        let bins = manifest.matches("[[bin]]").count();
        assert_eq!(bins, want.len(), "{krate}/Cargo.toml's [[bin]]s");
        assert!(manifest.contains("cargo-fuzz = true") && manifest.contains("features = [\"overlay\"]"), "{krate}/Cargo.toml");
        for t in all().filter(|t| t.krate == krate) {
            let w = read(&dir.join("fuzz_targets").join(format!("{}.rs", t.name)));
            assert!(w.starts_with("#![no_main]"), "{}", t.name);
            assert!(w.contains(&format!("og2_targets::fuzz(\"{}\", data)", t.name)), "{}", t.name);
            assert!(manifest.contains(&format!("name = \"{0}\"\npath = \"fuzz_targets/{0}.rs\"", t.name)), "{}'s [[bin]]", t.name);
            assert_eq!(w.contains("fuzz_mutator!"), t.mutator.is_some(), "{}'s mutator", t.name);
            assert_eq!(w.contains(&format!("og2_targets::mutate(\"{}\", ", t.name)), t.mutator.is_some(), "{}'s mutator", t.name);
        }
    }
}

#[test]
fn overlay_lines_are_marked() {
    let append = read(&og2().join("overlay/APPEND"));
    let rows: Vec<&str> = append.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    assert!(rows.len() >= 2);
    for r in rows {
        let (file, line) = r.split_once('\t').unwrap_or_else(|| panic!("APPEND row {r:?}"));
        assert!(file.starts_with("holt/src/") || file.starts_with("rescue/src/"), "{file}");
        assert!(line.contains("OG2-OVERLAY"), "{r}");
        assert!(og2().join("../..").join(file).is_file(), "{file}");
    }
    for k in ["holt", "rescue"] {
        assert!(read(&og2().join("overlay").join(k).join("fuzz_api.rs")).contains("OG2-OVERLAY"), "{k}'s fuzz_api.rs");
    }
}

#[test]
fn plants_are_marked_and_described() {
    let dir = og2().join("plants");
    let (mut n, mut s1) = (0, 0);
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "diff") {
            continue;
        }
        n += 1;
        let d = read(&p);
        assert!(d.lines().any(|l| l.starts_with('+') && l.contains("OG2-PLANT")), "{}: no added OG2-PLANT line", p.display());
        for l in d.lines().filter(|l| l.starts_with("+++ ") || l.starts_with("--- ")) {
            let f = &l[4..];
            assert!(f.starts_with("a/holt/src/") || f.starts_with("b/holt/src/") || f.starts_with("a/rescue/src/") || f.starts_with("b/rescue/src/"), "{}: {l}", p.display());
        }
        let j = read(&p.with_extension("json"));
        let v = bko_holt::json::parse(&j).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
        for k in ["kind", "harness", "target"] {
            assert!(v.get_str(k).is_some_and(|s| !s.is_empty()), "{}: {k}", p.display());
        }
        assert!(v.get_u64("budget_slot_min").is_some_and(|m| m > 0), "{}", p.display());
        assert!(v.get("expect").is_some(), "{}", p.display());
        let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
        let target = v.get_str("target").unwrap();
        if let Some((krate, name)) = target.split_once('/') {
            assert!(all().any(|t| t.krate == krate && t.name == name), "{}: target {target}", p.display());
        } else {
            // A host job's unit (S2's prop.P3-quoting, ...): og2lib's plants.py checks it against the catalog.
            assert!(!stem.starts_with("s1-"), "{}: target {target}", p.display());
        }
        if stem.starts_with("s1-") || stem.starts_with("s2-") {
            s1 += usize::from(stem.starts_with("s1-"));
            for k in ["local_test", "local_expect"] {
                assert!(v.get_str(k).is_some_and(|s| !s.is_empty()), "{}: {k}", p.display());
            }
        }
        if let Some(lt) = v.get_str("local_test") {
            let (file, test) = lt.split_once("::").unwrap();
            let src = read(&og2().join("targets/tests").join(format!("{file}.rs")));
            assert!(src.contains(&format!("fn {test}()")), "{}: no test {lt}", p.display());
        }
    }
    assert!(n >= 10);
    assert_eq!(s1, 10, "S1's ten plants");
}

/// A build without the overlay is a build of the committed tree (or a
/// plain copy): no marker may be in it.  (An overlaid copy has them.)
#[test]
#[cfg(not(feature = "overlay"))]
fn the_tree_carries_no_overlay_or_plant() {
    let root = og2().join("../..");
    for k in ["holt", "rescue"] {
        let o = std::process::Command::new("grep")
            .args(["-rlE", "OG2-(OVERLAY|PLANT)"])
            .arg(root.join(k))
            .output()
            .expect("grep");
        let hits = String::from_utf8_lossy(&o.stdout);
        assert!(hits.is_empty(), "{k}/ holds an overlay or a plant: {hits}");
    }
}
