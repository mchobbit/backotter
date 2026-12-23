//! og2-targets: OtterGrind2's S1 fuzz targets (docs/design/ottergrind2.md
//! §4.1) as plain functions, `fn(&[u8]) -> Verdict`, with their oracles,
//! and what the fuzz jobs around them share:
//!
//! - `registry`: the 20 holt and 5 rescue targets, by name, and S2's
//!   property targets (`prop`: P1-P6, docs/design/ottergrind2.md §4.2);
//! - `known`: `known.tsv`, and the panic hook stacked over libFuzzer's that
//!   lets a known panic unwind (counted in `JOB/known-hits.tsv`) and aborts
//!   on any other;
//! - `sites`: the bugs this fuzz job has recorded already, survived the
//!   same way when it starts its fuzzer again;
//! - `finding`: an oracle's finding (a differential, an invariant, a
//!   planted secret that survived), raised as a panic under libFuzzer;
//! - `sig`: a crash's or a finding's signature (§5.2) from its log;
//! - `device`: a fuzz input as a disk (raw bytes, or D9's sparse form);
//! - `jsonmut`, `devmut`: the structure-aware mutators (`mutate`), for
//!   dumps, and for partition tables and LUKS2 headers;
//! - `seeds`: each target's seeds from D9's samples, the corpus and the
//!   fixtures;
//! - `inventory`: `inventory.tsv` and its check against holt/src and
//!   rescue/src.
//!
//! No dependencies; stable Rust.  The fuzz workspace (`../fuzz`) is a
//! three-line `fuzz_target!` per target over `fuzz`.  Tests run with
//! `cargo test --offline` (with `--features overlay` in an overlaid copy).

#![allow(clippy::too_many_lines)]

pub mod device;
pub mod devmut;
pub mod finding;
pub mod holt;
pub mod inventory;
pub mod jsonmut;
pub mod known;
pub mod prop;
pub mod registry;
pub mod rescue;
pub mod seeds;
pub mod sig;
pub mod sites;
pub mod util;

pub use finding::{Finding, Verdict};

use std::path::PathBuf;

/// Whether this build reaches the private parsers (the overlay's
/// `fuzz_api`, feature `overlay`).
pub const OVERLAY: bool = cfg!(feature = "overlay");

/// The repository (or copy) this crate was built in: `OG2_REPO`, or three
/// levels above this crate (testvm/og2/targets).
pub fn repo_root() -> PathBuf {
    if let Some(r) = std::env::var_os("OG2_REPO") {
        return PathBuf::from(r);
    }
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = here.join("../../..");
    root.canonicalize().unwrap_or(root)
}

/// Runs target NAME's body on DATA: the hook installed, a known panic
/// caught and counted (the input then passes), any other panic passed on.
///
/// # Panics
///
/// An unknown target name; whatever the body panics with that is not in
/// `known.tsv`.
pub fn run(name: &str, data: &[u8]) -> Verdict {
    let t = registry::find(name).unwrap_or_else(|| panic!("og2-targets: no target {name:?}"));
    known::install();
    known::set_input(t.name, data);
    match known::catch(|| (t.body)(data)) {
        Ok(v) => v,
        Err(_hit) => Ok(()),
    }
}

/// DATA mutated by target NAME's own mutator, for its `fuzz_mutator!`:
/// None when the input is libFuzzer's to mutate this time, or can't be
/// edited (not the target's format, over MAX bytes).
pub fn mutate(name: &str, data: &[u8], max: usize, seed: u32) -> Option<Vec<u8>> {
    registry::find(name)?.mutator?(data, max, seed)
}

/// `run` for a `fuzz_target!`: a finding becomes a panic (which
/// libFuzzer's hook turns into a crash with the finding's text, the
/// signature's input), but one this job has recorded already (`sites`),
/// after which the input passes.
///
/// # Panics
///
/// On a finding, and as `run`.
pub fn fuzz(name: &str, data: &[u8]) {
    if let Err(f) = run(name, data) {
        let _ = known::catch::<()>(|| panic!("{f}"));
    }
}
