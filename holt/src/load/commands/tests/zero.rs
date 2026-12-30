//! Tests of commands/zero.rs.

use crate::load::commands::zero::{KEPT_HEAD, lv_ends, zero_at, zero_segment};

/// `zero_segment`'s script, run on an image file (a `blockdev` of the
/// test's gives its sectors): the segment's two ends, nothing outside it,
/// a small segment whole, and nothing at all where it doesn't fit.
#[cfg(target_os = "linux")]
#[test]
fn zero_segment_stays_in_the_segment() {
    let t = crate::testutil::Tree::new("zero-segment");
    t.file(
        "/bin/blockdev",
        "#!/bin/sh\n[ \"$1\" = --getsz ] && echo $(($(stat -c %s \"$2\") / 512))\n",
    );
    crate::testutil::executable(t.p("/bin/blockdev"));
    let img = t.p("/it's an image");
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    const M: u64 = 1 << 20;
    // (file bytes, offset, size, what is zero after, or None for a refusal)
    type Case = (u64, u64, Option<u64>, Option<Vec<(u64, u64)>>);
    let cases: [Case; 8] = [
        (
            40 * M,
            16 * M,
            None,
            Some(vec![(16 * M, 24 * M), (39 * M, 40 * M)]),
        ),
        // Fixed: what follows the segment isn't the container's.
        (
            40 * M,
            16 * M,
            Some(20 * M),
            Some(vec![(16 * M, 24 * M), (35 * M, 36 * M)]),
        ),
        // The ends meet, and smaller than one.
        (
            16 * M + 8 * M + 4096,
            16 * M,
            None,
            Some(vec![(16 * M, 24 * M + 4096)]),
        ),
        (
            16 * M + 3 * 512,
            16 * M,
            None,
            Some(vec![(16 * M, 16 * M + 3 * 512)]),
        ),
        (
            20 * M,
            16 * M,
            Some(512),
            Some(vec![(16 * M, 16 * M + 512)]),
        ),
        // Not in the partition: refused, nothing written.
        (16 * M, 16 * M, None, None),
        (10 * M, 16 * M, None, None),
        (20 * M, 16 * M, Some(5 * M), None),
    ];
    for (bytes, offset, size, want) in cases {
        std::fs::write(&img, vec![0xa5u8; bytes as usize]).unwrap();
        let c = zero_segment(&img.to_string_lossy(), offset, size);
        let o = std::process::Command::new(&c.argv[0])
            .args(&c.argv[1..])
            .env("PATH", &path)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stderr).into_owned();
        assert_eq!(
            o.status.success(),
            want.is_some(),
            "{bytes} {offset}: {said}"
        );
        let got = std::fs::read(&img).unwrap();
        assert_eq!(got.len() as u64, bytes);
        let want = want.unwrap_or_default();
        let wrong = got.iter().enumerate().find(|(i, b)| {
            let zero = want.iter().any(|(a, e)| (*a..*e).contains(&(*i as u64)));
            **b != if zero { 0 } else { 0xa5 }
        });
        assert_eq!(wrong, None, "{bytes} {offset} {size:?}");
    }
}

/// An LV's ends on one of its group's PVs: by segment and stripe, the
/// other PV's left out, a small one whole, damaged numbers passed over.
#[test]
fn lv_ends_by_segment_and_stripe() {
    const M: u64 = 1 << 20;
    let vg = crate::json::parse(
        r#"{"name": "vg", "extent_size_bytes": 4194304, "logical_volumes": [
          {"name": "two", "segments": [
            {"extent_count": 10, "stripes": ["pv0", 0]},
            {"extent_count": 5, "stripes": ["pv0", 20]}]},
          {"name": "striped", "segments": [{"extent_count": 8, "stripes": ["pv0", 30, "pv1", 0]}]},
          {"name": "small", "segments": [{"extent_count": 1, "stripes": ["pv0", 40]}]},
          {"name": "grown", "segments": [
            {"extent_count": 1, "stripes": ["pv0", 41]},
            {"extent_count": 9, "stripes": ["pv0", 50]}]},
          {"name": "elsewhere", "segments": [{"extent_count": 8, "stripes": ["pv1", 9]}]},
          {"name": "damaged", "segments": [
            {"extent_count": 8, "stripes": ["pv0", 18446744073709551615]},
            {"extent_count": 8, "stripes": []}, {}]},
          {"name": "none"}]}"#,
    )
    .unwrap();
    let pv = crate::json::parse(r#"{"name": "pv0", "pe_start_bytes": 1048576}"#).unwrap();
    let e = |n: &str, o: u64, l: u64| (n.to_string(), o * M, l * M);
    assert_eq!(
        lv_ends(&vg, &pv, KEPT_HEAD),
        [
            e("two", 1, 8),
            e("two", 1 + 25 * 4 - 1, 1),
            e("striped", 1 + 30 * 4, 8),
            e("striped", 1 + 34 * 4 - 1, 1),
            e("small", 1 + 40 * 4, 4),
            e("grown", 1 + 41 * 4, 4),
            e("grown", 1 + 50 * 4, 4),
            e("grown", 1 + 59 * 4 - 1, 1),
        ]
    );
    let no_start = crate::json::parse(r#"{"name": "pv0"}"#).unwrap();
    assert!(lv_ends(&vg, &no_start, KEPT_HEAD).is_empty());
    let dd = |o, l| zero_at("/dev/x", o, l).argv[3..6].join(" ");
    assert_eq!(dd(17 * M, 8 * M), "bs=1048576 seek=17 count=8");
    assert_eq!(dd(M + 4096, M), "bs=4096 seek=257 count=256");
    assert_eq!(dd(M + 512, M), "bs=512 seek=2049 count=2048");
}
