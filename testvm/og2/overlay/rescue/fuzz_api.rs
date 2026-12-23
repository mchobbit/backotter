//! OG2-OVERLAY: OtterGrind2's shims over rescue's private parsers
//! (docs/design/ottergrind2.md §4.1).  Never committed under rescue/:
//! og2's `overlay/apply.sh` copies this file into a throwaway copy's src/,
//! appends `#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY` to its lib.rs
//! and the line `overlay/APPEND` names to app/restore.rs (a private fn is
//! reachable only from its own module or one inside it).

#![allow(missing_docs)]

/// `app::restore::scan_tail`: load's pid and whether its `end` came, from
/// the tail of an events file (`whole`: the tail is the whole file).
pub fn scan_tail(b: &[u8], whole: bool) -> (Option<u64>, bool) {
    crate::app::restore::og2_scan_tail(b, whole)
}
