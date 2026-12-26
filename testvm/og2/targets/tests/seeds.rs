//! Every target passes its own seeds (D9's samples, the corpus, the
//! fixtures): no finding, no panic outside `known.tsv`.  A seed that
//! fails here would make the first fuzz job report it at once.

use bko_holt::json;
use og2_targets::{registry, repo_root, run, seeds};

#[test]
fn every_target_passes_its_seeds() {
    let root = repo_root();
    let mut bad = Vec::new();
    let mut total = 0;
    for t in registry::TARGETS {
        let s = seeds::seeds(t.name, &root);
        // §4.1: these four start empty.
        let empty = ["squashfs", "grubenv", "softraid", "atimes"].contains(&t.name);
        assert_eq!(s.is_empty(), empty, "{}: {} seeds", t.name, s.len());
        for (name, data) in &s {
            total += 1;
            if let Some(m) = t.max_len {
                assert!(data.len() <= m, "{}: seed {name} is {} bytes, over max_len {m}", t.name, data.len());
            }
            if let Err(f) = run(t.name, data) {
                bad.push(format!("{} {name}: {f}", t.name));
            }
        }
    }
    assert!(bad.is_empty(), "{} of {total} seeds failed:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn known_seeds_hit_the_known_rows() {
    let root = repo_root();
    let s = seeds::known_seeds(&root);
    assert_eq!(s.len(), 2, "ext4's and xfs's known seeds");
    for (name, data) in &s {
        assert!(run("probe", data).is_ok(), "{name}");
    }
    let hits = og2_targets::known::hits();
    assert!(hits.len() >= 2, "both KNOWN overflows caught and counted: {hits:?}");
}

/// `layout`'s seeds with a hidden mount still have one: a corpus dump that
/// went away or changed would leave load's `covered_by` reader unreached,
/// and nothing else would say so.
#[test]
fn covered_seeds_have_a_hidden_mount() {
    let root = repo_root();
    let made = seeds::covered_seeds(&root);
    let names: Vec<&str> = made.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["corpus-debian13-4kn-esp-under-tmpfs", "corpus-garuda-home-under-bind"], "a corpus dump is gone or has other mounts");
    let layout = seeds::seeds("layout", &root);
    for (seed, want) in made.iter().zip([("/boot/efi", "tmpfs", None), ("/home", "/dev/vda2", Some("part"))]) {
        let (name, data) = seed;
        assert!(layout.contains(seed), "{name} isn't one of layout's seeds");
        let d = json::parse(std::str::from_utf8(data).unwrap()).unwrap();
        let hidden: Vec<_> = d
            .arr_at(&["storage", "mounts"])
            .iter()
            .filter_map(|m| Some((m.get_str("target")?, m.get("covered_by").filter(|c| !c.is_null())?)))
            .map(|(at, c)| (at, c.get_str("source").unwrap_or("-"), c.get_str("seen")))
            .collect();
        assert_eq!(hidden, [want], "{name}");
    }
}
