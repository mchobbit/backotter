#![no_main]
// OG2: built after OG2-1 (nightly, vendored libfuzzer-sys); the body is og2-targets' "softraid".
libfuzzer_sys::fuzz_target!(|data: &[u8]| og2_targets::fuzz("softraid", data));
