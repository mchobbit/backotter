//! Every target passes its own seeds (D9's samples, the corpus, the
//! fixtures): no finding, no panic outside `known.tsv`.  A seed that
//! fails here would make the first fuzz job report it at once.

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
