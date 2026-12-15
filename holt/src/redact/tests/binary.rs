use super::*;
use crate::load::commands::{OptionalData, efi_optional_data};

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A load option: attributes, its device path (an NVMe node and the end
/// node), the UTF-16 description, the optional data.
fn load_option(desc: &str, optional: &[u8]) -> (Vec<u8>, usize) {
    let mut path = vec![0x03, 0x17, 0x10, 0x00, 1, 0, 0, 0];
    path.extend_from_slice(&[0u8; 8]);
    path.extend_from_slice(&[0x7f, 0xff, 0x04, 0x00]);
    let mut lo = vec![1u8, 0, 0, 0];
    lo.extend_from_slice(&(path.len() as u16).to_le_bytes());
    lo.extend_from_slice(&utf16(desc));
    lo.extend_from_slice(&[0, 0]);
    let path_at = lo.len();
    lo.extend_from_slice(&path);
    lo.extend_from_slice(optional);
    (lo, path_at)
}

fn blob(v: &Value, at: &[&str]) -> Vec<u8> {
    let s = v.at(at).and_then(Value::as_str).unwrap();
    if at.last().is_some_and(|k| k.ends_with("_hex")) {
        spans::hex_bytes(&s.to_ascii_lowercase())
    } else {
        crate::bytes::unbase64(s).unwrap()
    }
}

/// OVMF's NVMe boot entry names the disk's serial in its UTF-16
/// description (deepin25's HoltTest2 dump, whose leak scan found it in
/// `load_option_hex`): the serial is longer than its pseudonym, so the
/// load option holds a stand-in of the serial's length, as it holds a
/// label shorter than its pseudonym, and every offset in it stays.
#[test]
fn serial_in_a_load_option_description() {
    let serial = "S4EWNX0N123456";
    let desc = format!("UEFI QEMU NVMe Ctrl {serial} 1");
    let opt = "root=LABEL=Fotos nvme=s4ewnx0n123456";
    let (lo, path_at) = load_option(&desc, &utf16(opt));
    let d = parse(&format!(
        r#"{{"os": {{"id": "deepin"}}, "storage": {{"disks": [{{"name": "nvme0n1", "serial": "{serial}", "partitions": [{{"name": "nvme0n1p1", "content": {{"type": "ext4", "label": "Fotos"}}}}]}}]}},
            "boot": {{"efi": {{"entries": [{{"description": "{desc}", "load_option_hex": "{}", "optional_data_bytes": {}}}]}}}}}}"#,
        crate::bytes::hex(&lo),
        utf16(opt).len()
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let e = |v: &Value| v.at(&["boot", "efi", "entries", "0"]).cloned().unwrap();
    let out = blob(&r, &["boot", "efi", "entries", "0", "load_option_hex"]);
    assert_eq!(out.len(), lo.len());
    assert_eq!(
        &out[..6],
        &lo[..6],
        "attributes and the device path's length"
    );
    let desc_end = path_at - 2;
    assert_eq!(
        &out[desc_end..lo.len() - utf16(opt).len()],
        &lo[desc_end..lo.len() - utf16(opt).len()],
        "the device path"
    );
    for s in [serial, "s4ewnx0n123456"] {
        assert!(!crate::bytes::contains(&out, &utf16(s)), "{s} in UTF-16");
        assert!(!crate::bytes::contains(&out, s.as_bytes()), "{s}");
    }
    assert!(!crate::bytes::contains(&out, &utf16("Fotos")));
    // Each stand-in has its form's length and case.
    let back_desc = String::from_utf16(
        &out[6..desc_end]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<u16>>(),
    )
    .unwrap();
    assert_eq!(back_desc, "UEFI QEMU NVMe Ctrl SERIAL1XXXXXXX 1");
    let rd = r
        .at(&["boot", "efi", "entries", "0", "description"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(!rd.contains(serial), "{rd}");
    // The optional data load writes into its plan maps back as text.
    let Some(OptionalData::Text(t)) = efi_optional_data(&e(&r)) else {
        panic!("no optional data text");
    };
    assert_eq!(t.len(), opt.len());
    assert!(!t.contains("Fotos") && !t.contains("s4ewnx0n123456"), "{t}");
    assert_eq!(red.unredact(&t), opt);
    // check_plan's proof: the redacted dump maps back to the original.
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
    let text = r.pretty();
    assert!(red.leaks(&text).is_empty(), "{:?}", red.leaks(&text));
}

/// A stand-in another blob already holds isn't taken: it would map back
/// to the name.
#[test]
fn name_standin_not_one_a_blob_has() {
    let serial = "abcdefgh12345";
    let (lo, _) = load_option(&format!("UEFI Misc Device {serial}"), &[]);
    let mut other = utf16("serial1xxxxxx");
    other.extend_from_slice(b" serial1xxxxxx");
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "sda", "serial": "{serial}"}}]}},
            "boot": {{"efi": {{"entries": [{{"load_option_hex": "{}"}}]}}, "x": {{"code_b64": "{}"}}}}}}"#,
        crate::bytes::hex(&lo),
        crate::bytes::base64(&other)
    ))
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(
        r.at(&["storage", "disks", "0", "serial"])
            .and_then(Value::as_str),
        Some("serial1")
    );
    let out = blob(&r, &["boot", "efi", "entries", "0", "load_option_hex"]);
    assert_eq!(out.len(), lo.len());
    assert!(!crate::bytes::contains(&out, &utf16(serial)));
    assert!(!crate::bytes::contains(&out, &utf16("serial1xxxxxx")));
    assert_eq!(blob(&r, &["boot", "x", "code_b64"]), other);
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

/// Boot code's embedded config names a label (GRUB's search.fs_label)
/// and a hostid in decimal: both go, at their lengths.
#[test]
fn label_and_decimal_id_in_boot_code() {
    let mut img = vec![0xeb, 0x63, 0x90];
    img.extend_from_slice(b"search.fs_label Photos2026 root\0spl_hostid=12235020\0");
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"zfs": {{"pools": [{{"hostid": 12235020}}]}}, "disks": [{{"name": "vda", "partitions": [{{"name": "vda1", "content": {{"type": "ext4", "label": "Photos2026"}}, "boot_code": {{"image_b64": "{}"}}}}]}}]}}}}"#,
        crate::bytes::base64(&img)
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let out = blob(
        &r,
        &[
            "storage",
            "disks",
            "0",
            "partitions",
            "0",
            "boot_code",
            "image_b64",
        ],
    );
    assert_eq!(out.len(), img.len());
    assert_eq!(&out[..3], &img[..3]);
    assert!(
        !crate::bytes::contains(&out, b"Photos2026"),
        "{:?}",
        String::from_utf8_lossy(&out)
    );
    assert!(!crate::bytes::contains(&out, b"12235020"));
    assert!(
        crate::bytes::contains(&out, b"search.fs_label Label1xxxx root"),
        "{:?}",
        String::from_utf8_lossy(&out)
    );
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}
