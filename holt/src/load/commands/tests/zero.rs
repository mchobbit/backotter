//! Tests of commands/zero.rs.

use super::{err_of, json};
use crate::load::commands::zero::{KEPT_HEAD, lv_ends, zero_at, zero_segment};
use crate::testutil::{Tree, executable};
use std::process::Command;

const M: u64 = 1 << 20;

/// `zero_segment`'s script, run on an image file (a `blockdev` of the
/// test's gives its sectors): the segment's two ends, nothing outside it,
/// a small segment whole, and nothing at all where it doesn't fit.
#[cfg(target_os = "linux")]
#[test]
fn zero_segment_stays_in_the_segment() {
    // autorewritten
    let t = Tree::new("zero-segment");
    t.file(
        "/bin/blockdev",
        "#!/bin/sh\n[ \"$1\" = --getsz ] && echo $(($(stat -c %s \"$2\") / 512))\n",
    );
    executable(t.p("/bin/blockdev"));
    let image = t.p("/it's an image");
    let path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{path}", t.p("/bin").display());
    let index = |n: u64| usize::try_from(n).unwrap();

    // An image of so many bytes, the segment's offset and size (None: to the
    // end), and the ranges zeroed, or None where it is refused.
    for (bytes, offset, size, zeroed) in [
        (
            40 * M,
            16 * M,
            None,
            Some(vec![16 * M..24 * M, 39 * M..40 * M]),
        ),
        // Fixed: what follows the segment isn't the container's.
        (
            40 * M,
            16 * M,
            Some(20 * M),
            Some(vec![16 * M..24 * M, 35 * M..36 * M]),
        ),
        // The ends meet, and smaller than one.
        (
            24 * M + 4096,
            16 * M,
            None,
            Some(vec![16 * M..24 * M + 4096]),
        ),
        (
            16 * M + 1536,
            16 * M,
            None,
            Some(vec![16 * M..16 * M + 1536]),
        ),
        (20 * M, 16 * M, Some(512), Some(vec![16 * M..16 * M + 512])),
        // Not in the partition: refused, nothing written.
        (16 * M, 16 * M, None, None),
        (10 * M, 16 * M, None, None),
        (20 * M, 16 * M, Some(5 * M), None),
    ] {
        let case = format!("{bytes} {offset} {size:?}");
        std::fs::write(&image, vec![0xa5; index(bytes)]).unwrap();
        let step = zero_segment(&image.to_string_lossy(), offset, size);
        let mut command = Command::new(&step.argv[0]);
        let o = command.args(&step.argv[1..]).env("PATH", &path).output();
        let o = o.unwrap();
        assert_eq!(
            o.status.success(),
            zeroed.is_some(),
            "{case}: {}",
            err_of(&o)
        );

        let mut want = vec![0xa5; index(bytes)];
        for range in zeroed.into_iter().flatten() {
            want[index(range.start)..index(range.end)].fill(0);
        }
        let is = std::fs::read(&image).unwrap();
        assert_eq!(is.len(), want.len(), "{case}");
        let wrong = is.iter().zip(&want).position(|(is, want)| is != want);
        assert_eq!(wrong, None, "{case}: the first wrong byte");
    }
}

/// An LV's ends on one of its group's PVs: by segment and stripe, the
/// other PV's left out, a small one whole, damaged numbers passed over.
#[test]
fn lv_ends_by_segment_and_stripe() {
    // autorewritten
    let vg = json(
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
    );
    let pv = json(r#"{"name": "pv0", "pe_start_bytes": 1048576}"#);
    // An extent is 4 MiB, the first one at 1 MiB.
    let extent = |n: u64| 1 + 4 * n;
    let ends: Vec<_> = lv_ends(&vg, &pv, KEPT_HEAD)
        .into_iter()
        .map(|(name, offset, size)| (name, offset / M, size / M, (offset | size) % M))
        .collect();
    let mib = |name: &str, offset, size| (name.to_string(), offset, size, 0);
    assert_eq!(
        ends,
        [
            mib("two", extent(0), 8),
            mib("two", extent(25) - 1, 1),
            mib("striped", extent(30), 8),
            mib("striped", extent(34) - 1, 1),
            mib("small", extent(40), 4),
            mib("grown", extent(41), 4),
            mib("grown", extent(50), 4),
            mib("grown", extent(59) - 1, 1),
        ]
    );
    let no_start = json(r#"{"name": "pv0"}"#);
    assert_empty!(lv_ends(&vg, &no_start, KEPT_HEAD));
}

/// The largest that is a whole part of both.
#[test]
fn zero_at_picks_dds_block_size() {
    for (offset, size, dd) in [
        (17 * M, 8 * M, "bs=1048576 seek=17 count=8"),
        (M + 4096, M, "bs=4096 seek=257 count=256"),
        (M + 512, M, "bs=512 seek=2049 count=2048"),
    ] {
        assert_eq!(zero_at("/dev/x", offset, size).argv[3..6].join(" "), dd);
    }
}
