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

/// OVMF's own boot entry for an NVMe disk, byte for byte as it writes it
/// (deepin25's, with a made-up serial): attributes, the device path's
/// length, "UEFI QEMU NVMe Ctrl SERIAL 1" in UTF-16, PciRoot(0x0)/
/// Pci(0x3,0x0)/NVMe(0x1,...), the end node, and OVMF's 16 bytes of
/// optional data.  The serial goes from the description's bytes at its
/// length; the device path, the optional data and every length stay, so
/// the load option parses as before.
#[test]
fn ovmf_nvme_entry_keeps_its_structure() {
    let serial = "ZX9QK2M7T4PL";
    let desc = format!("UEFI QEMU NVMe Ctrl {serial} 1");
    let path = spans::hex_bytes(
        "02010c00d041030a00000000010106000003031710000100000000000000000000007fff0400",
    );
    let optional = spans::hex_bytes("4eac0881119f594d850ee21a522c59b2");
    let mut lo = vec![1u8, 0, 0, 0];
    lo.extend_from_slice(&(path.len() as u16).to_le_bytes());
    lo.extend_from_slice(&utf16(&desc));
    lo.extend_from_slice(&[0, 0]);
    let path_at = lo.len();
    lo.extend_from_slice(&path);
    lo.extend_from_slice(&optional);
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "nvme0n1", "model": "QEMU NVMe Ctrl", "serial": "{serial}",
              "links": ["/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_{serial}"]}}]}},
            "boot": {{"efi": {{"entries": [{{"number": "0001", "description": "{desc}", "load_option_hex": "{}", "optional_data_bytes": 16}}]}}}}}}"#,
        crate::bytes::hex(&lo).to_ascii_uppercase()
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let hex = r
        .at(&["boot", "efi", "entries", "0", "load_option_hex"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(
        !hex.bytes().any(|c| c.is_ascii_lowercase()),
        "keeps its case"
    );
    let out = blob(&r, &["boot", "efi", "entries", "0", "load_option_hex"]);
    assert_eq!(out.len(), lo.len());
    assert_eq!(&out[..6], &lo[..6]);
    assert_eq!(
        &out[path_at - 2..],
        &lo[path_at - 2..],
        "path, optional data"
    );
    let (a, b) = (
        crate::efi::parse_load_option(&lo).unwrap(),
        crate::efi::parse_load_option(&out).unwrap(),
    );
    assert_eq!(
        (a.attributes, &a.paths, a.optional_data),
        (b.attributes, &b.paths, b.optional_data)
    );
    assert_eq!(b.description, "UEFI QEMU NVMe Ctrl SERIAL1XXXXX 1");
    for s in [serial, &serial.to_ascii_lowercase()] {
        assert!(!crate::bytes::contains(&out, &utf16(s)), "{s} in UTF-16");
        assert!(!crate::bytes::contains(&out, s.as_bytes()), "{s}");
    }
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
    let text = r.pretty();
    assert!(!text.contains(serial));
    assert!(red.leaks(&text).is_empty(), "{:?}", red.leaks(&text));
}

/// A loader's optional data in ASCII (a kernel command line): every name
/// text replaces goes there too, at its length, the short ones (a 5-letter
/// label) only as words, the ones text has only after LABEL= or /home/
/// (a 3-letter label, a 3-letter user) only there, and a dm name's
/// doubled dashes.  Nothing else in it moves: not a longer word that holds
/// a short name, not /home/bobby, not a short name in boot code, where
/// 4 to 7 bytes match by chance.
#[test]
fn names_in_ascii_optional_data() {
    let serial = "ZX9QK2M7T4PL";
    let opt = format!(
        "root=/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_{serial}-part2 data=LABEL=Fotos \
         swap=LABEL=\"Pix\" rd=/dev/mapper/kitchen--pc--vg-root home=/home/bob \
         keep=Fotoshop,/home/bobby,PixLABEL=Pixel"
    );
    let (lo, path_at) = load_option("debian", opt.as_bytes());
    let mut code = vec![0xeb, 0x63, 0x90];
    code.extend_from_slice(b"\0Fotos\0");
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "host": {{"hostname": "kitchen-pc"}},
            "storage": {{"disks": [{{"name": "nvme0n1", "serial": "{serial}", "partitions": [
              {{"name": "nvme0n1p1", "content": {{"type": "ext4", "label": "Fotos"}}, "boot_code": {{"code_b64": "{}"}}}},
              {{"name": "nvme0n1p2", "content": {{"type": "swap", "label": "Pix"}}}}]}}],
              "lvm": {{"volume_groups": [{{"name": "kitchen-pc-vg"}}]}}}},
            "fstab": [{{"spec": "LABEL=Fotos", "file": "/home/bob"}}],
            "boot": {{"efi": {{"entries": [{{"description": "debian", "load_option_hex": "{}", "optional_data_bytes": {}}}]}}}}}}"#,
        crate::bytes::base64(&code),
        crate::bytes::hex(&lo),
        opt.len()
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let out = blob(&r, &["boot", "efi", "entries", "0", "load_option_hex"]);
    assert_eq!(out.len(), lo.len());
    assert_eq!(&out[..path_at + 20], &lo[..path_at + 20]);
    let got = String::from_utf8(out[path_at + 20..].to_vec()).unwrap();
    let fields: Vec<&str> = got.split(' ').collect();
    assert_eq!(fields.len(), 6, "{got}");
    for (f, gone) in fields
        .iter()
        .zip([serial, "Fotos", "\"Pix\"", "kitchen--pc", "/home/bob"])
    {
        assert!(!f.contains(gone), "{gone} in {f} ({got})");
    }
    assert!(fields[0].starts_with("root=/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_"));
    assert!(fields[0].ends_with("-part2"), "{got}");
    assert!(fields[1].starts_with("data=LABEL="), "{got}");
    assert!(fields[2].starts_with("swap=LABEL=\""), "{got}");
    assert!(fields[3].starts_with("rd=/dev/mapper/") && fields[3].ends_with("--vg-root"));
    assert!(fields[4].starts_with("home=/home/"), "{got}");
    assert_eq!(fields[5], "keep=Fotoshop,/home/bobby,PixLABEL=Pixel");
    assert_eq!(
        blob(
            &r,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "0",
                "boot_code",
                "code_b64"
            ]
        ),
        code
    );
    let e = r.at(&["boot", "efi", "entries", "0"]).cloned().unwrap();
    let Some(OptionalData::Bytes(b)) = efi_optional_data(&e) else {
        panic!("ASCII optional data is bytes to load");
    };
    assert_eq!(b, out[path_at + 20..]);
    assert_eq!(red.unredact(&got), opt);
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

/// A name that is a whole blob, with nothing on either side (the edges
/// of a short form fit at a blob's ends), in ASCII and in UTF-16; a
/// firmware's description of a SATA disk with the serial's runs of
/// spaces as one (EDK2's) and the trimmed serial; and a value that is no
/// identifier, which stays.
#[test]
fn names_with_nothing_around_them() {
    let serial = "WD-WX12  AB34CD";
    let firmware = "UEFI WDC WD40EFRX WD-WX12 AB34CD";
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "sda", "serial": "{serial}",
              "partitions": [{{"name": "sda1", "content": {{"type": "ext4", "label": "Fotos"}}}}]}}]}},
            "x": {{"a_hex": "{}", "b_hex": "{}", "c_hex": "{}", "d_hex": "{}", "e_hex": "{}"}}}}"#,
        crate::bytes::hex(b"Fotos"),
        crate::bytes::hex(&utf16("Fotos")),
        crate::bytes::hex(serial.as_bytes()),
        crate::bytes::hex(&utf16(firmware)),
        crate::bytes::hex(b"QM00001 Photos 2026"),
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let b = |k: &str| blob(&r, &["x", k]);
    assert_eq!(b("a_hex").len(), 5);
    assert_ne!(b("a_hex"), b"Fotos");
    assert_ne!(b("b_hex"), utf16("Fotos"));
    assert_eq!(b("b_hex").len(), 10);
    assert_eq!(b("c_hex").len(), serial.len());
    assert!(!crate::bytes::contains(&b("c_hex"), b"WX12"));
    let fw = b("d_hex");
    assert_eq!(fw.len(), utf16(firmware).len());
    assert!(!crate::bytes::contains(&fw, &utf16("WX12")), "{fw:?}");
    assert!(crate::bytes::contains(&fw, &utf16("UEFI WDC WD40EFRX ")));
    assert_eq!(b("e_hex"), b"QM00001 Photos 2026");
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

/// report-bug's proof (`bugreport::check_plan`) on a load option whose
/// ASCII optional data names a label: load writes that data into the
/// plan as printf's octal escapes (an odd length) or as efibootmgr's
/// --unicode text (an even one: ASCII by pairs, as characters past
/// U+00FF), where the label's stand-in maps back too.  A label too short
/// to be a word (3 and 5 letters, given a stand-in only after LABEL=)
/// and a long one, in debian13-arm64's corpus dump; and the label is
/// gone from the redacted load option.
#[test]
fn names_in_optional_data_pass_report_bugs_proof() {
    let src = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-arm64/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for (label, opt) in [
        ("Fotos", "root=LABEL=Fotos ro"),
        ("Fotos", "root=LABEL=Fotos rw "),
        ("Pix", "root=LABEL=Pix ro"),
        ("Pix", "root=LABEL=Pix rw "),
        ("Holidays2026", "root=LABEL=Holidays2026 r"),
        ("Holidays2026", "root=LABEL=Holidays2026 ro"),
    ] {
        let mut d = parse(&src).unwrap();
        d.at_mut(&["storage", "disks", "0", "partitions", "1", "content"])
            .unwrap()
            .put("label", label);
        let e = d.at_mut(&["boot", "efi", "entries", "3"]).unwrap();
        assert_eq!(e.get("number").and_then(Value::as_str), Some("0003"));
        let mut lo = spans::hex_bytes(e.get("load_option_hex").and_then(Value::as_str).unwrap());
        lo.extend_from_slice(opt.as_bytes());
        e.put("load_option_hex", crate::bytes::hex(&lo));
        e.put("optional_data_bytes", opt.len() as u64);
        let text_form = matches!(efi_optional_data(e), Some(OptionalData::Text(_)));
        assert_eq!(text_form, opt.len() % 2 == 0, "{opt:?}");
        let r = crate::bugreport::check_plan(&d.pretty());
        assert!(r.is_ok(), "{opt:?}: {:?}", r.err().map(|e| e.to_string()));
        let (red, _) = redact(&d);
        let out = blob(&red, &["boot", "efi", "entries", "3", "load_option_hex"]);
        assert_eq!(out.len(), lo.len());
        assert!(
            !crate::bytes::contains(&out, format!("LABEL={label} ").as_bytes()),
            "{opt:?}: {}",
            String::from_utf8_lossy(&out[lo.len() - opt.len()..])
        );
    }
}

/// Many names too short to be words, each in every form a load option
/// can hold after a prefix, in ASCII and in UTF-16: each still gets a
/// stand-in.  A name's stand-in after one prefix, in one case or
/// encoding, is the one it has after the others (one core a name), so
/// the stand-ins of one length (99 of 3 characters a pad letter, 9 of
/// 2) aren't used up by the first name; past them, other pad letters.
#[test]
fn many_short_names_in_a_load_option() {
    let three = [
        "Abc", "Def", "Ghi", "Jkl", "Mno", "Pqr", "Stu", "Vwx", "Yza", "Bcd", "Efg", "Pix",
    ];
    let two = [
        "A1", "B2", "C3", "D4", "E5", "F6", "G7", "H8", "I9", "J1", "Pi",
    ];
    // A 1-letter label too: a pad letter alone, its stand-in after LABEL=
    // (LABEL=X) the start of another's (LABEL=Xx1); each maps back as
    // itself (`Redactor::unbytes` takes the longest).
    let labels: Vec<&str> = ["P"].iter().chain(&three).chain(&two).copied().collect();
    let forms = |l: &str| {
        format!(
            "a=LABEL={l} b=PARTLABEL={l} c=label={l} d=/dev/disk/by-partlabel/{l} \
             e=LABEL=\"{l}\" f=/dev/disk/by-label/{l} g=LABEL={} h=label={} ",
            l.to_ascii_uppercase(),
            l.to_ascii_lowercase()
        )
    };
    let opt: String = labels.iter().map(|l| forms(l)).collect();
    let parts: Vec<String> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            format!(
                r#"{{"name": "sda{}", "content": {{"type": "ext4", "label": "{l}"}}}}"#,
                i + 1
            )
        })
        .collect();
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "sda", "partitions": [{}]}}]}},
            "x": {{"o_hex": "{}", "w_hex": "{}"}}}}"#,
        parts.join(", "),
        crate::bytes::hex(opt.as_bytes()),
        crate::bytes::hex(&utf16(&opt)),
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let ascii = blob(&r, &["x", "o_hex"]);
    assert_eq!(ascii.len(), opt.len());
    let wide: Vec<u16> = blob(&r, &["x", "w_hex"])
        .chunks(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    for got in [
        String::from_utf8(ascii).unwrap(),
        String::from_utf16(&wide).unwrap(),
    ] {
        for l in &labels {
            for f in [
                l.to_string(),
                l.to_ascii_uppercase(),
                l.to_ascii_lowercase(),
                format!("\"{l}\""),
            ] {
                for pre in ["=", "/"] {
                    let s = format!("{pre}{f} ");
                    assert!(!got.contains(&s), "{s:?} left in {got}");
                }
            }
        }
    }
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

/// A serial with a run of spaces in udev's by-id link, which has each run
/// as one _ (`udev_replace_whitespace`): gone from a load option's kernel
/// command line and from the text.
#[test]
fn serial_with_spaces_in_a_by_id_link() {
    let serial = "WD-WX12  AB34CD";
    let link = "/dev/disk/by-id/ata-WDC_WD40EFRX_WD-WX12_AB34CD-part2";
    let opt = format!("root={link} ro");
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "sda", "serial": "{serial}", "partitions": []}}]}},
            "fstab": [{{"spec": "{link}", "file": "/"}}],
            "x": {{"o_hex": "{}", "w_hex": "{}"}}}}"#,
        crate::bytes::hex(opt.as_bytes()),
        crate::bytes::hex(&utf16(&opt)),
    ))
    .unwrap();
    let (r, _) = redact(&d);
    let o = blob(&r, &["x", "o_hex"]);
    assert_eq!(o.len(), opt.len());
    assert!(
        !crate::bytes::contains(&o, b"WX12"),
        "{}",
        String::from_utf8_lossy(&o)
    );
    assert!(crate::bytes::contains(
        &o,
        b"root=/dev/disk/by-id/ata-WDC_WD40EFRX_"
    ));
    assert!(o.ends_with(b"-part2 ro"));
    let w = blob(&r, &["x", "w_hex"]);
    assert!(!crate::bytes::contains(&w, &utf16("WX12")));
    let spec = r
        .at(&["fstab", "0", "spec"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(!spec.contains("WX12"), "{spec}");
}

/// report-bug's proof (`bugreport::check_plan`) on a dump whose disk's
/// serial has a space (one, and two in a row) and whose by-id link of it
/// (each run of spaces as one _) is in the disk's and a partition's
/// links, in fstab and in a load option's kernel command line: the
/// link's form of the serial has a stand-in of its own (of its length,
/// as in the load option), which maps back to that form, not to the
/// serial with its spaces.  debian13-arm64's corpus dump.
#[test]
fn serial_with_spaces_by_id_link_passes_report_bugs_proof() {
    let src = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-arm64/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for serial in ["WD-WX12 AB34CD", "WD-WX12  AB34CD"] {
        let link = "/dev/disk/by-id/virtio-WD-WX12_AB34CD";
        let mut d = parse(&src).unwrap();
        let disk = d.at_mut(&["storage", "disks", "0"]).unwrap();
        disk.put("serial", serial);
        let mut links = disk.get("links").and_then(Value::as_array).unwrap().clone();
        links.push(Value::from(link));
        disk.put("links", links);
        let part = d
            .at_mut(&["storage", "disks", "0", "partitions", "3"])
            .unwrap();
        let mut links = part.get("links").and_then(Value::as_array).unwrap().clone();
        links.push(Value::from(format!("{link}-part4")));
        part.put("links", links);
        d.at_mut(&["storage", "fstab", "0"])
            .unwrap()
            .put("spec", format!("{link}-part4"));
        for opt in [
            format!("root={link}-part4 ro"),
            format!("root={link}-part4 rw "),
        ] {
            let mut d = d.clone();
            let e = d.at_mut(&["boot", "efi", "entries", "3"]).unwrap();
            let mut lo =
                spans::hex_bytes(e.get("load_option_hex").and_then(Value::as_str).unwrap());
            lo.extend_from_slice(opt.as_bytes());
            e.put("load_option_hex", crate::bytes::hex(&lo));
            e.put("optional_data_bytes", opt.len() as u64);
            let r = crate::bugreport::check_plan(&d.pretty());
            assert!(
                r.is_ok(),
                "{serial:?} {opt:?}: {:?}",
                r.err().map(|e| e.to_string())
            );
            let (red, _) = redact(&d);
            let text = red.pretty();
            for s in ["WX12", "AB34CD"] {
                assert!(!text.contains(s), "{serial:?}: {s} left in the dump");
            }
            // The link's stand-in: of the link's form's length.
            let spec = red
                .at(&["storage", "fstab", "0", "spec"])
                .and_then(Value::as_str)
                .unwrap();
            assert_eq!(spec.len(), link.len() + "-part4".len(), "{spec}");
            let out = blob(&red, &["boot", "efi", "entries", "3", "load_option_hex"]);
            assert_eq!(out.len(), lo.len());
            assert!(!crate::bytes::contains(&out, b"WX12"), "{serial:?} {opt:?}");
        }
    }
}

/// `Redactor::unredact_optional_data`: a stand-in in printf's octal
/// escapes and in --unicode text made of ASCII pairs maps back; other
/// escapes and text stay as they are.
#[test]
fn optional_data_in_a_plan_line_maps_back() {
    let opt = "root=LABEL=Fotos ro";
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "storage": {{"disks": [{{"name": "sda", "partitions": [
              {{"name": "sda1", "content": {{"type": "ext4", "label": "Fotos"}}}}]}}]}},
            "x": {{"o_hex": "{}"}}}}"#,
        crate::bytes::hex(opt.as_bytes()),
    ))
    .unwrap();
    let (r, red) = redact(&d);
    let got = blob(&r, &["x", "o_hex"]);
    assert_ne!(got, opt.as_bytes());
    let octal = |b: &[u8]| {
        let mut s = String::new();
        s.extend(b.iter().map(|c| format!("\\{c:03o}")));
        s
    };
    let line = |b: &[u8]| format!("sh -c 'printf '\\''{}'\\'' > /run/x' \\101", octal(b));
    assert_eq!(
        red.unredact_optional_data(&line(&got)),
        line(opt.as_bytes())
    );
    let pairs = |b: &[u8]| {
        let units: Vec<u16> = b
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    };
    let even = |b: &[u8]| format!("efibootmgr --unicode '{}' x", pairs(&b[..b.len() - 1]));
    assert_eq!(
        red.unredact_optional_data(&even(&got)),
        even(opt.as_bytes())
    );
    for keep in [
        "printf '\\200' | dd",
        "efibootmgr --unicode 'quiet ró 中文'",
        "",
    ] {
        assert_eq!(red.unredact_optional_data(keep), keep);
    }
}

/// debian13-arm64's corpus dump, as JSON.
fn debian13_arm64() -> Value {
    parse(
        &std::fs::read_to_string(format!(
            "{}/tests/corpus/debian13-arm64/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
    .unwrap()
}

/// Entry I's load option with OPT as its optional data.
fn with_optional_data(d: &mut Value, i: usize, opt: &[u8]) {
    let e = d
        .at_mut(&["boot", "efi", "entries", &i.to_string()])
        .unwrap();
    let mut lo = spans::hex_bytes(e.get("load_option_hex").and_then(Value::as_str).unwrap());
    let n = e
        .get("optional_data_bytes")
        .and_then(Value::as_u64)
        .unwrap() as usize;
    lo.truncate(lo.len() - n);
    lo.extend_from_slice(opt);
    e.put("load_option_hex", crate::bytes::hex(&lo));
    e.put("optional_data_bytes", opt.len() as u64);
}

/// A serial with a run of spaces in a disk's own boot entry, whose
/// description the firmware builds with each run as one space (EDK2's
/// BmEliminateExtraSpaces): gone from the description's text as from its
/// UTF-16 in the load option, and report-bug's proof holds.
#[test]
fn serial_with_a_run_of_spaces_in_a_boot_entrys_description() {
    let serial = "WD-WX12  AB34CD";
    let desc = "UEFI QEMU HARDDISK WD-WX12 AB34CD";
    let mut d = debian13_arm64();
    d.at_mut(&["storage", "disks", "0"])
        .unwrap()
        .put("serial", serial);
    let e = d.at_mut(&["boot", "efi", "entries", "1"]).unwrap();
    let lo = spans::hex_bytes(e.get("load_option_hex").and_then(Value::as_str).unwrap());
    // Attributes and the path's length, the description up to its NUL, the rest.
    let end = (6..lo.len())
        .step_by(2)
        .find(|&i| lo[i] == 0 && lo[i + 1] == 0)
        .unwrap();
    let mut new = lo[..6].to_vec();
    new.extend_from_slice(&utf16(desc));
    new.extend_from_slice(&lo[end..]);
    e.put("load_option_hex", crate::bytes::hex(&new));
    e.put("description", desc);
    let r = crate::bugreport::check_plan(&d.pretty());
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let (red, r) = redact(&d);
    let got = red
        .at(&["boot", "efi", "entries", "1", "description"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(!got.contains("WX12"), "{got}");
    assert_eq!(got.len(), desc.len(), "{got}");
    assert!(!red.pretty().contains("WX12"));
    let out = blob(&red, &["boot", "efi", "entries", "1", "load_option_hex"]);
    assert!(!crate::bytes::contains(&out, &utf16("WX12")));
    // The stand-in in the text and in the load option is one.
    assert!(crate::bytes::contains(&out, &utf16(got)));
    assert_eq!(r.unredact_value(&red).compact(), d.compact());
}

/// report-bug's proof on a load option whose optional data is ASCII of
/// even length, which load writes as --unicode text (ASCII by pairs), and
/// which ends in a NUL right after a label: the pair of the label's last
/// byte and the NUL is a character at or below U+00FF.
#[test]
fn optional_data_ending_in_a_nul_after_a_name_passes_report_bugs_proof() {
    for (label, opt) in [
        ("Holidays2026", "root=LABEL=Holidays2026\0"),
        ("Fotos", "ro root=LABEL=Fotos\0"),
    ] {
        let mut d = debian13_arm64();
        d.at_mut(&["storage", "disks", "0", "partitions", "3", "content"])
            .unwrap()
            .put("label", label);
        with_optional_data(&mut d, 3, opt.as_bytes());
        let e = d.at(&["boot", "efi", "entries", "3"]).unwrap();
        assert!(matches!(efi_optional_data(e), Some(OptionalData::Text(_))));
        let r = crate::bugreport::check_plan(&d.pretty());
        assert!(r.is_ok(), "{label}: {:?}", r.err().map(|e| e.to_string()));
        let (red, _) = redact(&d);
        let out = blob(&red, &["boot", "efi", "entries", "3", "load_option_hex"]);
        assert!(!crate::bytes::contains(&out, label.as_bytes()), "{label}");
    }
}

/// report-bug's proof where the stand-in of a name that isn't ASCII
/// changes how load writes a load option's optional data: Arabic's UTF-8
/// puts 0xD8 in a pair's high byte, a lone surrogate, so the original's
/// data is bytes (printf), the redacted dump's ASCII stand-in makes it
/// --unicode text.  The data, mapped back, is the same, so the proof holds.
#[test]
fn optional_data_whose_encoding_a_stand_in_changes_passes_report_bugs_proof() {
    let name = "بيانات";
    for (hostname, label) in [(name, "data"), ("host1", name)] {
        let opt = format!("hostname={name} ro");
        assert_eq!(opt.len() % 2, 0);
        let mut d = debian13_arm64();
        d.at_mut(&["host"]).unwrap().put("hostname", hostname);
        if label != "data" {
            d.at_mut(&["storage", "disks", "0", "partitions", "3", "content"])
                .unwrap()
                .put("label", label);
        }
        with_optional_data(&mut d, 3, opt.as_bytes());
        let e = d.at(&["boot", "efi", "entries", "3"]).unwrap();
        assert!(matches!(efi_optional_data(e), Some(OptionalData::Bytes(_))));
        let (red, _) = redact(&d);
        let out = blob(&red, &["boot", "efi", "entries", "3", "load_option_hex"]);
        assert!(!crate::bytes::contains(&out, name.as_bytes()));
        let r = crate::bugreport::check_plan(&d.pretty());
        assert!(
            r.is_ok(),
            "{hostname} {label}: {:?}",
            r.err().map(|e| e.to_string())
        );
    }
}
