#![no_main]
// OG2: built after OG2-1 (nightly, vendored libfuzzer-sys); the body is og2-targets' "luks".
libfuzzer_sys::fuzz_target!(|data: &[u8]| og2_targets::fuzz("luks", data));

// Structure-aware (og2_targets::devmut::luks); libFuzzer's own mutation for the
// rest: half the seeds, a disk with no LUKS2 header.
libfuzzer_sys::fuzz_mutator!(|data: &mut [u8], size: usize, max_size: usize, seed: u32| {
    match og2_targets::mutate("luks", &data[..size], max_size.min(data.len()), seed) {
        Some(m) => {
            data[..m.len()].copy_from_slice(&m);
            m.len()
        }
        None => libfuzzer_sys::fuzzer_mutate(data, size, max_size),
    }
});
