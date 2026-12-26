//! S2's property targets on the tree as it is, and their plants' local
//! proofs (docs/design/ottergrind2.md §10's S2 rows): each test runs its
//! property over a small budget of seeded inputs and passes on the tree as
//! it is; with its plant (testvm/og2/plants/s2-*.diff, through
//! plants/check-local.sh) the property finds it within that budget.  The
//! farm's proof (a fuzz or prop job finding it within budget_slot_min) is
//! og2 prove's (OG2-13).  prop_names and prop_time reach their private
//! halves only with `--features overlay` (an overlaid copy).

use og2_targets::prop::{self, search, tables};

/// The budget: seeded inputs per property.
const BUDGET: usize = 4000;

fn clean(target: &str, seed: u64) {
    if let Some((data, f)) = search(target, seed, BUDGET, 1024) {
        panic!("{f}\n(input {})", prop::hex(&data));
    }
}

/// s2-p1-json-del: the printer writes U+007F raw and the parser refuses it.
#[test]
fn s2_p1_json_del() {
    clean("prop_json", 1);
}

/// s2-p2-unbase64-pad: unbase64 drops the last byte when padded.
#[test]
fn s2_p2_unbase64_pad() {
    clean("prop_bytes", 2);
}

/// s2-p3-shell-quote: a quote that ends the name left unescaped (S1's
/// layout plant, seen by P3's sh word reader; the host check runs dash and
/// bash on the same strings).
#[test]
fn s2_p3_shell_quote() {
    clean("prop_quote", 3);
}

/// s2-p4-udev-space: udev_encode leaves a space unescaped (overlay).
#[test]
fn s2_p4_udev_space() {
    clean("prop_names", 4);
}

/// s2-p5-tz-lastweek: holt's last-week (M.m.5.d) change one week early,
/// against bko-rescue's rule (overlay; the host check: glibc).
#[test]
fn s2_p5_tz_lastweek() {
    clean("prop_time", 5);
}

/// s2-p6-gpt-crc127: writetable's entry CRC over 127 entries; read_table
/// finds the primary entries bad (the host check: sgdisk -v).
#[test]
fn s2_p6_gpt_crc127() {
    clean("prop_tables", 6);
}

/// An ext4 superblock at 1024 of a 64 KiB image, labelled LABEL.
fn ext_image(label: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; 65536];
    let s = &mut img[1024..2048];
    s[0..4].copy_from_slice(&8192u32.to_le_bytes());
    s[4..8].copy_from_slice(&16u32.to_le_bytes());
    s[24..28].copy_from_slice(&2u32.to_le_bytes());
    s[32..36].copy_from_slice(&32768u32.to_le_bytes());
    s[40..44].copy_from_slice(&8192u32.to_le_bytes());
    s[56..58].copy_from_slice(&0xef53u16.to_le_bytes());
    s[58..60].copy_from_slice(&1u16.to_le_bytes());
    s[60..62].copy_from_slice(&1u16.to_le_bytes());
    s[76..80].copy_from_slice(&1u32.to_le_bytes());
    s[88..90].copy_from_slice(&256u16.to_le_bytes());
    s[96..100].copy_from_slice(&0x2c2u32.to_le_bytes());
    for (i, b) in s[104..120].iter_mut().enumerate() {
        *b = 0x10 + i as u8;
    }
    s[120..120 + label.len()].copy_from_slice(label);
    img
}

/// s2-p7-ext-label: the ext probe reads the label one byte short.  The
/// stand-in for blkid here is the superblock's own 16 label bytes (the
/// host check compares blkid -p and dumpe2fs).
#[test]
fn s2_p7_ext_label() {
    let dir = og2_targets::holt::docs::scratch_dir();
    for label in [&b"sixteen-chars-ok"[..], b"x", b"fifteen-chars-o"] {
        let f = dir.join("ext.img");
        std::fs::write(&f, ext_image(label)).unwrap();
        let j = prop::probe_json(&f).unwrap();
        let want = format!("\"label\":\"{}\"", String::from_utf8_lossy(label));
        assert!(j.contains(&want), "OG2-FINDING oracle=mkfs path=ext.label class=max-length module=probe::ext: probe says {j}, the superblock {want}");
    }
}

/// s2-p7-lvm-extent: probe::lvm reports a VG's extent size in sectors.  Its
/// farm harness is P7's md/LVM half in the fault guest (vgs); the stand-in
/// for vgs here is the metadata text's own extent_size (512-byte sectors),
/// parsed and summarised as the probe does for a PV's metadata area.
#[test]
fn s2_p7_lvm_extent() {
    use bko_holt::probe::lvm;
    for sectors in [8u64, 8192, 65536] {
        let text = format!("vg0 {{\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\nseqno = 3\nextent_size = {sectors}\n}}\n");
        let cfg = lvm::parse_config(&text).unwrap();
        let vg = lvm::vg_summary(&cfg).expect("a VG");
        let got = vg.get("extent_size_bytes").and_then(bko_holt::json::Value::as_u64);
        assert_eq!(
            got,
            Some(sectors * 512),
            "OG2-FINDING oracle=vgs path=lvm.extent_size class=units module=probe::lvm: probe says {got:?}, vgs {} bytes",
            sectors * 512
        );
    }
}

#[test]
fn host_cases_are_json_lines() {
    let d = og2_targets::holt::docs::scratch_dir().join("tables");
    std::fs::create_dir_all(&d).unwrap();
    for name in ["bytes", "quote", "time", "tables"] {
        let v = prop::cases(name, 9, 20, Some(&d)).unwrap();
        assert_eq!(v.len(), 20);
        for l in &v {
            let j = bko_holt::json::parse(l).unwrap_or_else(|e| panic!("{name}: {e:?} in {l}"));
            assert!(j.get("seed").is_some());
        }
    }
    assert_eq!(prop::cases("quote", 4, 3, None).unwrap(), prop::cases("quote", 4, 3, None).unwrap());
    let t = prop::cases("tables", 9, 5, Some(&d)).unwrap();
    for l in t {
        let j = bko_holt::json::parse(&l).unwrap();
        assert!(j.get("inproc").is_some_and(bko_holt::json::Value::is_null), "{l}");
    }
    let _ = tables::gen_disk;
}
