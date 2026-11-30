use super::*;

#[test]
fn hostid_hex_maps_back_in_its_case() {
    // ZFSBootMenu's 0x00bab10c: an 8-digit hostid, whose first
    // pseudonyms' hex forms have no letters.
    for (cmd, other) in [
        ("spl.spl_hostid=0x00bab10c", "00BAB10C"),
        ("spl.spl_hostid=0x00BAB10C", "00bab10c"),
    ] {
        let d = parse(&format!(r#"{{"storage": {{"zfs": {{"pools": [{{"hostid": 12235020}}]}}}}, "boot": {{"cmdline": "{cmd}", "x": "{other}"}}}}"#)).unwrap();
        let (r, red) = redact(&d);
        let s = r.pretty();
        assert!(
            !s.to_ascii_lowercase().contains("bab10c") && !s.contains("12235020"),
            "{s}"
        );
        assert_eq!(red.unredact_value(&r).pretty(), d.pretty());
    }
}

#[test]
fn boot_code_keeps_its_length() {
    let guid = [
        0x8fu8, 0x97, 0xae, 0x56, 0x70, 0x0d, 0xeb, 0x49, 0x9d, 0xd1, 0x19, 0xb1, 0x74, 0xf4, 0x8d,
        0x8b,
    ];
    let mut img = vec![0xeb, 0x63, 0x90];
    img.extend_from_slice(&guid);
    img.extend_from_slice(b"search --fs-uuid 56ae978f-0d70-49eb-9dd1-19b174f48d8b");
    let d = parse(&format!(
        r#"{{"os": {{"id": "debian"}}, "p": {{"uuid": "56ae978f-0d70-49eb-9dd1-19b174f48d8b", "boot_code": {{"image_b64": "{}"}}}}}}"#,
        crate::bytes::base64(&img)
    ))
    .unwrap();
    let (r, _) = redact(&d);
    let out = crate::bytes::unbase64(
        r.at(&["p", "boot_code", "image_b64"])
            .and_then(Value::as_str)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(out.len(), img.len());
    assert_eq!(&out[..3], &img[..3]);
    assert!(!crate::bytes::contains(&out, &guid));
    assert!(!crate::bytes::contains(&out, b"56ae978f"));
    assert!(
        crate::bytes::contains(
            &out,
            b"search --fs-uuid bc000000-0000-4000-8000-000000000001"
        ),
        "{:?}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn fat_serial_in_an_esp_image() {
    // A FAT32 boot sector and its backup, serial 122A-10FD (little-endian
    // on disk), and a sector that isn't one holding the same 4 bytes.
    let mut bs = vec![0u8; 512];
    bs[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
    bs[67..71].copy_from_slice(&[0xfd, 0x10, 0x2a, 0x12]);
    bs[82..90].copy_from_slice(b"FAT32   ");
    bs[510..].copy_from_slice(&[0x55, 0xaa]);
    let mut other = vec![1u8; 512];
    other[67..71].copy_from_slice(&[0xfd, 0x10, 0x2a, 0x12]);
    let img = [bs.clone(), bs.clone(), other.clone()].concat();
    let d = parse(&format!(
        r#"{{"os": {{"id": "netbsd"}}, "p": {{"uuid": "122A-10FD", "type": "vfat", "esp_image": [{{"offset": 0, "b64": "{}"}}]}}}}"#,
        crate::bytes::base64(&img)
    ))
    .unwrap();
    let (r, red) = redact(&d);
    assert_ne!(
        r.at(&["p", "uuid"]).and_then(Value::as_str),
        Some("122A-10FD")
    );
    let out = crate::bytes::unbase64(
        r.at(&["p", "esp_image", "0", "b64"])
            .and_then(Value::as_str)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(out.len(), img.len());
    for i in [0, 512] {
        assert_ne!(
            &out[i + 67..i + 71],
            &[0xfd, 0x10, 0x2a, 0x12],
            "boot sector at {i}"
        );
        assert_eq!(&out[i..i + 67], &bs[..67]);
        assert_eq!(&out[i + 71..i + 512], &bs[71..]);
    }
    assert_eq!(
        &out[1024..],
        &other[..],
        "a 4-byte run elsewhere is left alone"
    );
    // And back: check_plan's proof that the redacted dump maps to the original.
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

#[test]
fn md_name_with_a_host_and_a_name_keeps_its_parts() {
    // A default host and a name that isn't a number: load splits it at
    // the colon into --homehost and --name, so a pseudonym must too.
    let d = parse(
        r#"{"os": {"id": "fedora"}, "storage": {"md_arrays": [
                {"label": "localhost.localdomain:boot"},
                {"label": "localhost.localdomain:pv00"},
                {"label": "oldbox:media"},
                {"label": "localhost:abc"}]},
              "p": ["/dev/md/pv00", "/dev/disk/by-id/md-name-localhost.localdomain:pv00"]}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    let s = |i: &str| {
        r.at(&["storage", "md_arrays", i, "label"])
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    };
    assert_eq!(
        s("0"),
        "localhost.localdomain:boot",
        "{}",
        red.summary(true)
    );
    assert!(
        s("1").starts_with("localhost.localdomain:label") && !s("1").contains("pv00"),
        "{}",
        s("1")
    );
    assert!(
        s("2").starts_with("host")
            && s("2").contains(":label")
            && !s("2").contains("oldbox")
            && !s("2").contains("media"),
        "{}",
        s("2")
    );
    assert!(
        s("3").starts_with("localhost:label") && !s("3").contains("abc"),
        "{}",
        s("3")
    );
    assert!(!r.compact().contains("pv00"), "{}", r.compact());
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}

#[test]
fn a_colon_outside_md_is_part_of_the_label() {
    let d = parse(
        r#"{"os": {"id": "debian"}, "storage": {"disks": [{"name": "vda", "partitions": [
                  {"name": "vda1", "links": ["/dev/disk/by-label/home:media"], "content": {"type": "ext4", "label": "home:media"}},
                  {"name": "vda2", "partlabel": "ab:xy", "content": {"type": "ext4", "label": "photos:old"}},
                  {"name": "vda3", "content": {"type": "linux_raid_member", "label": "oldbox:media"}}]}],
                "fstab": [{"spec": "LABEL=home:media", "file": "/home"}, {"spec": "PARTLABEL=ab:xy", "file": "/srv/x"}, {"spec": "LABEL=photos:old", "file": "/mnt/p"}]}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    let home = s(&[
        "storage",
        "disks",
        "0",
        "partitions",
        "0",
        "content",
        "label",
    ]);
    assert!(home.starts_with("label") && !home.contains(':'), "{home}");
    assert_eq!(
        s(&["storage", "fstab", "0", "spec"]),
        format!("LABEL={home}")
    );
    assert_eq!(s(&["storage", "fstab", "0", "file"]), "/home");
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "links", "0"]),
        format!("/dev/disk/by-label/{home}")
    );
    assert_eq!(
        s(&["storage", "fstab", "1", "spec"]),
        format!(
            "PARTLABEL={}",
            s(&["storage", "disks", "0", "partitions", "1", "partlabel"])
        )
    );
    assert_eq!(
        s(&["storage", "fstab", "2", "spec"]),
        format!(
            "LABEL={}",
            s(&[
                "storage",
                "disks",
                "0",
                "partitions",
                "1",
                "content",
                "label"
            ])
        )
    );
    let md = s(&[
        "storage",
        "disks",
        "0",
        "partitions",
        "2",
        "content",
        "label",
    ]);
    assert!(md.starts_with("host") && md.contains(":label"), "{md}");
    assert!(
        !r.compact().contains("ab:xy") && !r.compact().contains("photos:old"),
        "{}",
        r.compact()
    );
    assert!(
        red.entries
            .iter()
            .all(|e| e.kind != Kind::Hostname || e.original == "oldbox"),
        "{}",
        red.summary(true)
    );
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
}
