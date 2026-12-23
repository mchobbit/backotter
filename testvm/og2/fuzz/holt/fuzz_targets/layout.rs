#![no_main]
// OG2: built after OG2-1 (nightly, vendored libfuzzer-sys); the body is og2_targets::holt::layout.
libfuzzer_sys::fuzz_target!(|data: &[u8]| og2_targets::fuzz("layout", data));

// Structure-aware: a JSON edit of a dump (og2_targets::jsonmut), libFuzzer's
// own mutation when the input isn't a dump or the edit doesn't fit.
libfuzzer_sys::fuzz_mutator!(|data: &mut [u8], size: usize, max_size: usize, seed: u32| {
    match og2_targets::mutate("layout", &data[..size], max_size.min(data.len()), seed) {
        Some(m) => {
            data[..m.len()].copy_from_slice(&m);
            m.len()
        }
        None => libfuzzer_sys::fuzzer_mutate(data, size, max_size),
    }
});
