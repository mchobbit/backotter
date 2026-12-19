#![no_main]
// OG2: built after OG2-1 (nightly, vendored libfuzzer-sys); the body is og2-targets' "prop_tables" (S2, §4.2).
libfuzzer_sys::fuzz_target!(|data: &[u8]| og2_targets::fuzz("prop_tables", data));
