//! OtterGrind2's regression tests (docs/design/ottergrind2.md §5.4): one
//! `#[test]` per finding SIG, written by `og2 regress SIG`, reading its
//! input from tests/fixtures/og2/TARGET/SIG.bin.  Each failed on the head it
//! was written on; its fix makes it pass.  `og2 replay` runs them.

#[allow(dead_code, unused_imports)]
mod common;

fn og2_fixture(target: &str, sig: &str) -> Vec<u8> {
    let p = format!(
        "{}/tests/fixtures/og2/{target}/{sig}.bin",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// og2 346ac003824e5f46: round-trip json.compact differs: a number past f64 read as an infinity, printed as null (target json, arm -)
#[test]
fn og2_346ac003824e5f46() {
    let data = og2_fixture("json", "346ac003824e5f46");
    let rest: &[u8] = data.get(1..).unwrap_or(&[]);
    let t = String::from_utf8_lossy(rest).into_owned();
    let s = String::from_utf8_lossy(&data).into_owned();
    let _ = (&rest, &t, &s);
    if let Ok(v) = bko_holt::json::parse(&s) {
        for out in [v.compact(), v.pretty()] {
            assert_eq!(
                bko_holt::json::parse(&out).as_ref(),
                Ok(&v),
                "printed {out:?}"
            );
        }
    }
}

/// og2 f50c4ccfbeb3a855: panic at holt/src/parttable.rs `header_json`: attempt to add with overflow, a GPT header whose backup LBA is `u64::MAX` (target parttable)
#[test]
fn og2_f50c4ccfbeb3a855() {
    use bko_holt::bytes::{MemSource, crc32, le32, le64};
    // The disk as the target reads it: a mode byte, D9's magic, the size,
    // one piece (its offset, 0, and length) and its bytes; mode 1 makes the
    // GPT's checksums right.
    let data = og2_fixture("parttable", "f50c4ccfbeb3a855");
    assert_eq!(&data[..9], b"\x01BKOD9v1\n");
    let mut img = vec![0u8; le64(&data, 9) as usize];
    let piece = &data[33..];
    img[..piece.len()].copy_from_slice(piece);
    let at = le64(&img, 512 + 72) as usize * 512;
    let len = le32(&img, 512 + 80) as usize * le32(&img, 512 + 84) as usize;
    let crc = crc32(&img[at..at + len]);
    img[512 + 88..512 + 92].copy_from_slice(&crc.to_le_bytes());
    img[512 + 16..512 + 20].fill(0);
    let crc = crc32(&img[512..512 + le32(&img, 512 + 12) as usize]);
    img[512 + 16..512 + 20].copy_from_slice(&crc.to_le_bytes());

    let total = img.len() as u64 / 512;
    let t = bko_holt::parttable::read_table(&MemSource(img), 512).unwrap();
    let h = t.header_json(512, total);
    assert_eq!(h.get_u64("backup_lba"), Some(u64::MAX));
    assert_eq!(h.get_str("backup_header"), Some("unreadable"));
    assert_eq!(h.get_bool("backup_at_end"), Some(false));
}

/// og2 e937b47e2e69e474: panic at holt/src/probe/md.rs `mdadm_uuid`: end byte index 8 is out of bounds, an md 1.1 superblock cut short after 29 bytes (target probe)
#[test]
fn og2_e937b47e2e69e474() {
    // The target's mode byte, then the device's bytes as they are.  Its UUID
    // isn't there to read, so it's no member, whatever its magic says.
    let dev = og2_fixture("probe", "e937b47e2e69e474").split_off(1);
    assert_eq!((dev.len(), &dev[..5]), (29, &b"\xfcN+\xa9\x01"[..]));
    let found = bko_holt::probe::probe_all(&bko_holt::bytes::MemSource(dev));
    assert!(found.is_empty(), "{found:?}");
}

/// og2 322f48a8244e45ed: panic at holt/src/probe/lvm.rs `vg_summary`: attempt to multiply with overflow, an extent size of 8190000000000000002 sectors (target lvmtext)
#[test]
fn og2_322f48a8244e45ed() {
    use bko_holt::json::Value;
    use bko_holt::probe::lvm::{parse_config, vg_summary};
    let data = og2_fixture("lvmtext", "322f48a8244e45ed");
    let vg = vg_summary(&parse_config(&String::from_utf8_lossy(&data)).unwrap()).unwrap();
    // No such size in bytes: unknown, never a wrapped number.
    assert_eq!(vg.get("extent_size_bytes"), Some(&Value::Null));
}

/// Load's plan of SIG's dump onto blank targets of its disks' own sizes, as
/// the layout target makes it: its text, or None where load refuses the dump.
fn og2_plan(sig: &str) -> Option<String> {
    let dump = String::from_utf8(og2_fixture("layout", sig)).unwrap();
    let p = common::plan_onto(&dump, &|_, size| size, &[]).unwrap();
    assert!(matches!(p.code, 0 | 3 | 4), "exit {}: {}", p.code, p.out);
    (p.code == 0).then_some(p.out)
}

/// og2 c24ec14ded045932: panic at holt/src/load/commands.rs `mkfs_xfs`: attempt to multiply with overflow, an XFS of `i64::MAX` blocks of 4096 bytes (target layout)
#[test]
fn og2_c24ec14ded045932() {
    if let Some(plan) = og2_plan("c24ec14ded045932") {
        // (2^63 - 1) * 4096 modulo 2^64: what a build without the checks
        // tells mkfs.xfs.
        assert!(!plan.contains("size=18446744073709547520"), "{plan}");
    }
}

/// og2 cc86b89ed51d83a7: panic at holt/src/load/commands.rs `zero_parts`: attempt to add with overflow, a partition of 2^64 - 512 sectors at sector 4096 (target layout)
#[test]
fn og2_cc86b89ed51d83a7() {
    if let Some(plan) = og2_plan("cc86b89ed51d83a7") {
        // Its end wrapped is sector 3584, inside the 4 MiB zeroed at the
        // disk's start: a build without the checks leaves the partition out.
        assert!(
            plan.contains("vda2: its first 4 MiB and its last 1 MiB"),
            "{plan}"
        );
    }
}

#[test]
fn zz_show_refusals() {
    for sig in ["c24ec14ded045932", "cc86b89ed51d83a7", "2c5b84305ce2573f"] {
        let dump = String::from_utf8(og2_fixture("layout", sig)).unwrap();
        let p = common::plan_onto(&dump, &|_, size| size, &[]).unwrap();
        let t = p.out.clone() + &p.err;
        let l: Vec<&str> = t.lines().filter(|l| l.contains("layout gives") || l.contains("2^64") || l.contains("refus")).take(3).collect();
        eprintln!("ZZ {sig} exit {} {:?}", p.code, l);
    }
}
