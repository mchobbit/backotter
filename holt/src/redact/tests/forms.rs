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

/// udev's encoding of a name in a /dev/disk/by-label or by-partlabel link
/// (`blkid_encode_string`): \xNN, lower case, for every byte but ASCII
/// letters, digits, "#+-.:=@_" and valid UTF-8.
fn udev_enc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c) || !c.is_ascii() {
            o.push(c);
        } else {
            o += &format!("\\x{:02x}", c as u32);
        }
    }
    o
}

/// OG4 C-NAMES: hostile GPT names and filesystem labels (a double quote,
/// ", ", a space, '$', a single quote, a leading or trailing quote,
/// non-ASCII) in a dump: each is sealed everywhere it appears, its udev
/// links (where it is \x-encoded) and fstab's PARTLABEL=/LABEL= specs
/// included, the redacted JSON reads back and maps back to the original,
/// and report-bug's free text (a plan or log naming one, as it is, in a
/// JSON string, shell-quoted, or as fstab and mountinfo escape it) keeps
/// none of them.
#[test]
fn hostile_labels_are_sealed_in_every_form() {
    let names = [
        "Zorblax \"home\", 1",
        "$Quuxly pics",
        "naïve Wümpel",
        "\"Fnordic",
        "Glimmer\"",
        "it's Blorpt",
    ];
    let label = "Snarfle \"d\", $1";
    let parts: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut o = crate::json::Obj::new();
            o.put("name", format!("vda{}", i + 1));
            o.put("partlabel", *n);
            o.put(
                "links",
                vec![format!("/dev/disk/by-partlabel/{}", udev_enc(n))],
            );
            o.build()
        })
        .chain(std::iter::once(
            parse(&format!(
                r#"{{"name": "vdb1", "links": ["/dev/disk/by-label/{}"], "content": {{"type": "ext4", "label": {}}}}}"#,
                udev_enc(label).replace('\\', "\\\\"),
                Value::from(label).compact()
            ))
            .unwrap(),
        ))
        .collect();
    let mut fstab: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut o = crate::json::Obj::new();
            o.put("spec", format!("PARTLABEL={n}"));
            o.put("file", format!("/m{i}"));
            o.build()
        })
        .collect();
    let mut o = crate::json::Obj::new();
    o.put("spec", format!("LABEL={label}"));
    o.put("file", "/data");
    fstab.push(o.build());
    let mut o = crate::json::Obj::new();
    o.put(
        "spec",
        format!("/dev/disk/by-partlabel/{}", udev_enc(names[0])),
    );
    o.put("file", "/z");
    fstab.push(o.build());
    let mut st = crate::json::Obj::new();
    st.put(
        "disks",
        Value::Arr(vec![{
            let mut d = crate::json::Obj::new();
            d.put("name", "vda");
            d.put("partitions", Value::Arr(parts));
            d.build()
        }]),
    );
    st.put("fstab", Value::Arr(fstab));
    let mut d = crate::json::Obj::new();
    d.put("os", parse(r#"{"id": "debian"}"#).unwrap());
    d.put("storage", st.build());
    let d = d.build();
    let (r, red) = redact(&d);
    let s = r.pretty();
    // Reads back, maps back.
    assert_eq!(parse(&s).unwrap().compact(), r.compact());
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
    let words = [
        "Zorblax", "Quuxly", "Wümpel", "Fnordic", "Glimmer", "Blorpt", "Snarfle",
    ];
    for w in words {
        assert!(!s.contains(w), "{w} in the redacted dump:\n{s}");
    }
    // Each partition's name and link got one pseudonym, the same in its
    // fstab spec.
    for i in 0..names.len() {
        let p = r
            .at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                &i.to_string(),
                "partlabel",
            ])
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert_eq!(
            r.at(&["storage", "fstab", &i.to_string(), "spec"])
                .and_then(Value::as_str),
            Some(format!("PARTLABEL={p}").as_str())
        );
        assert_eq!(
            r.at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                &i.to_string(),
                "links",
                "0"
            ])
            .and_then(Value::as_str),
            Some(format!("/dev/disk/by-partlabel/{}", udev_enc(&p)).as_str())
        );
    }
    // Free text: as it is, JSON-escaped, shell-quoted, octal-escaped.
    let sh = |n: &str| format!("'{}'", n.replace('\'', "'\\''"));
    let json = |n: &str| Value::from(n).compact();
    let oct = |n: &str| n.replace('\\', "\\134").replace(' ', "\\040");
    for n in names.iter().chain(std::iter::once(&label)) {
        for form in [n.to_string(), json(n), sh(n), oct(n), udev_enc(n)] {
            let t = red.text(&format!("mount PARTLABEL={form} at {form}; ok\n"));
            for w in words {
                assert!(!t.contains(w), "{w} left in {t:?} ({form:?})");
            }
        }
    }
}

/// OG4 cnames-3: freebsd15-geli-ufs's corpus dump with hostile GPT names
/// for its ESP and its GELI data partition, fstab's and mount's
/// /dev/gpt/ specs naming the ESP as GEOM mangles its name
/// (Zorblax%20%22esp%22%201): report-bug's proof holds (the plan, the
/// GELI note's gpt/ name included, is the original's) and neither name is
/// left in any form; the spec is the pseudonym's node.
#[test]
fn freebsd_glabel_mangled_partlabels_pass_report_bugs_proof() {
    let text = std::fs::read_to_string(format!(
        "{}/tests/corpus/freebsd15-geli-ufs/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let esp = "Zorblax \"esp\" 1";
    let data = "naïve Quuxly";
    let text = text
        .replace(
            "\"partlabel\": \"efiboot0\"",
            &format!("\"partlabel\": {}", Value::from(esp).compact()),
        )
        .replace("/dev/gpt/efiboot0", "/dev/gpt/Zorblax%20%22esp%22%201")
        .replace(
            "\"partlabel\": \"data0\"",
            &format!("\"partlabel\": {}", Value::from(data).compact()),
        );
    for w in ["Zorblax", "Quuxly", "/dev/gpt/Zorblax%20%22esp%22%201"] {
        assert!(text.contains(w), "{w} isn't in the test's dump");
    }
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let d = parse(&text).unwrap();
    let (red, map) = redact(&d);
    let s = red.pretty();
    for w in ["Zorblax", "Quuxly", "naïve", "na%C3%AFve"] {
        assert!(!s.contains(w), "{w} in the redacted dump");
    }
    let parts = red
        .at(&["storage", "disks", "0", "partitions"])
        .and_then(|p| match p {
            Value::Arr(a) => Some(a.clone()),
            _ => None,
        })
        .unwrap();
    let pseudo = parts
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("vtbd0p1"))
        .and_then(|p| p.get("partlabel"))
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    // The pseudonym keeps a double quote (OG4 H-1), so its node has %22.
    let node = crate::other::freebsd::gpt_node(&pseudo).unwrap();
    assert!(s.contains(&format!("\"/dev/{node}\"")), "{node}: {s}");
    assert_eq!(map.unredact_value(&red).compact(), d.compact());
    let t = map.text("mount -t msdosfs /dev/gpt/Zorblax%20%22esp%22%201 /boot/efi\n");
    assert!(!t.contains("Zorblax"), "{t}");
}

/// freebsd15-geli-ufs's corpus dump with each (partition's GPT name, its
/// new name) of `names`, and `/dev/gpt/efiboot0` (fstab's and mount's
/// spec of the ESP) as `spec`.
fn freebsd_with_partlabels(names: &[(&str, &str)], spec: &str) -> String {
    let mut text = std::fs::read_to_string(format!(
        "{}/tests/corpus/freebsd15-geli-ufs/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for (old, new) in names {
        let from = format!("\"partlabel\": \"{old}\"");
        assert!(text.contains(&from), "{old} isn't in the test's dump");
        text = text.replace(
            &from,
            &format!("\"partlabel\": {}", Value::from(*new).compact()),
        );
    }
    text.replace(
        "\"/dev/gpt/efiboot0\"",
        &Value::from(format!("/dev/gpt/{spec}").as_str()).compact(),
    )
}

/// OG4 cnames-3 review: GPT names with a backslash and nothing GEOM
/// escapes (`Zorblax\esp1` is gpt/Zorblax\esp1) take a pseudonym with a
/// double quote (OG4 H-1), whose node is gpt/labelN%22: the spec and the
/// GELI note's gpt/ name are the pseudonym's node, so report-bug's proof
/// holds.
#[test]
fn freebsd_backslash_partlabels_pass_report_bugs_proof() {
    let text = freebsd_with_partlabels(
        &[("efiboot0", "Zorblax\\esp1"), ("data0", "Quuxly\\data")],
        "Zorblax\\esp1",
    );
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let d = parse(&text).unwrap();
    let (red, map) = redact(&d);
    let s = red.pretty();
    for w in ["Zorblax", "Quuxly"] {
        assert!(!s.contains(w), "{w} in the redacted dump");
    }
    assert_eq!(map.unredact_value(&red).compact(), d.compact());
}

/// OG4 cnames-3 review: GEOM trims white space, so the ESP's `Zorblax`
/// and the root's ` Zorblax\t` are both gpt/Zorblax.  The ESP's spec
/// /dev/gpt/Zorblax stays the ESP's pseudonym's (its plain name), not the
/// root's node, and report-bug's proof holds.
#[test]
fn freebsd_partlabels_trimmed_alike_pass_report_bugs_proof() {
    let text = freebsd_with_partlabels(
        &[("efiboot0", "Zorblax"), ("rootfs0", " Zorblax\t")],
        "Zorblax",
    );
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let d = parse(&text).unwrap();
    let (red, _) = redact(&d);
    assert!(!red.pretty().contains("Zorblax"));
    let label = |part: &str| {
        let Some(Value::Arr(parts)) = red.at(&["storage", "disks", "0", "partitions"]) else {
            panic!("no partitions");
        };
        parts
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(part))
            .and_then(|p| p.get("partlabel"))
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    };
    let Some(Value::Arr(fstab)) = red.at(&["storage", "fstab"]) else {
        panic!("no fstab");
    };
    let spec = fstab
        .iter()
        .find(|e| e.get("file").and_then(Value::as_str) == Some("/boot/efi"))
        .and_then(|e| e.get("spec"))
        .and_then(Value::as_str);
    assert_eq!(
        spec,
        Some(format!("/dev/gpt/{}", label("vtbd0p1")).as_str())
    );
    assert_ne!(label("vtbd0p1"), label("vtbd0p3"));
}

/// OG4 C-NAMES: debian13-stack's corpus dump (the same three GPT names on
/// both disks) with hostile names for them, links and all: report-bug's
/// proof holds (the redacted dump maps back, leaks nothing, and load plans
/// it as the original), and no name is left in it.
#[test]
fn hostile_duplicate_partlabels_pass_report_bugs_proof() {
    let text = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-stack/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let swap = [
        ("EFI system partition", "Zorblax \"esp\", 1"),
        ("boot", "$Quuxly 'boot'"),
        ("system", "\"Glimmer naïve\""),
    ];
    let mut text = text;
    for (old, new) in swap {
        text = text
            .replace(
                &format!("\"partlabel\": \"{old}\""),
                &format!("\"partlabel\": {}", Value::from(new).compact()),
            )
            .replace(
                &format!("by-partlabel/{}\"", udev_enc(old).replace('\\', "\\\\")),
                &format!("by-partlabel/{}\"", udev_enc(new).replace('\\', "\\\\")),
            );
    }
    let d = parse(&text).unwrap();
    for w in ["Zorblax", "Quuxly", "Glimmer"] {
        assert!(text.contains(w), "{w} isn't in the test's dump");
    }
    assert!(text.contains("by-partlabel/\\\\x24Quuxly\\\\x20\\\\x27boot\\\\x27"));
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let (red, _) = redact(&d);
    let s = red.pretty();
    for w in ["Zorblax", "Quuxly", "Glimmer", "naïve"] {
        assert!(!s.contains(w), "{w} in the redacted dump");
    }
}

/// OG4 H-1: a GPT name with a double quote or a backslash is set by
/// `sfdisk --part-label` (argv, shell-quoted in the plan), not in the
/// sfdisk script, so its pseudonym keeps a double quote and report-bug's
/// proof still holds, for one with a single quote too.
#[test]
fn partlabels_set_from_argv_pass_report_bugs_proof() {
    let mut text = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-stack/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let swap = [
        ("EFI system partition", "Zorblax's \"esp\""),
        ("boot", "C:\\Quuxly\\boot"),
        ("system", "Glimmer 'sys'"),
    ];
    for (old, new) in swap {
        text = text
            .replace(
                &format!("\"partlabel\": \"{old}\""),
                &format!("\"partlabel\": {}", Value::from(new).compact()),
            )
            .replace(
                &format!("by-partlabel/{}\"", udev_enc(old).replace('\\', "\\\\")),
                &format!("by-partlabel/{}\"", udev_enc(new).replace('\\', "\\\\")),
            );
    }
    let d = parse(&text).unwrap();
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let (red, _) = redact(&d);
    let s = red.pretty();
    for w in ["Zorblax", "Quuxly", "Glimmer"] {
        assert!(text.contains(w), "{w} isn't in the test's dump");
        assert!(!s.contains(w), "{w} in the redacted dump");
    }
    // The two the script can't hold have pseudonyms it can't either.
    let names: Vec<String> = ["0", "1"]
        .iter()
        .flat_map(|disk| {
            ["0", "1", "2"].map(|p| {
                red.at(&["storage", "disks", disk, "partitions", p, "partlabel"])
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string()
            })
        })
        .collect();
    let q: Vec<bool> = names.iter().map(|n| n.contains('"')).collect();
    assert_eq!(q, [true, true, false, true, true, false], "{names:?}");
}

/// OG4 cnames-2: a dump whose fstab names one of two hostile, duplicate
/// GPT names (debian13-stack's ESPs, renamed `Zorblax "esp", 1`) carries
/// `ambiguous` with udev's encoded link, and its plan a `duplicate_name`
/// Note quoting the spec and the link.  report-bug's proof holds (the
/// redacted plan maps back to the original's, Note too), nothing of the
/// name is left in the redacted dump, and the Note is a plan line of its
/// own.
#[test]
fn duplicate_name_note_passes_report_bugs_proof() {
    let text = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-stack/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let (old, new) = ("EFI system partition", "Zorblax \"esp\", 1");
    let text = text
        .replace(
            &format!("\"partlabel\": \"{old}\""),
            &format!("\"partlabel\": {}", Value::from(new).compact()),
        )
        .replace(
            &format!("by-partlabel/{}\"", udev_enc(old).replace('\\', "\\\\")),
            &format!("by-partlabel/{}\"", udev_enc(new).replace('\\', "\\\\")),
        );
    let entry = "\"spec\": \"UUID=BC00-0001\",\n        \"file\": \"/boot/efi\"";
    assert_eq!(text.matches(entry).count(), 1);
    let spec = Value::from(format!("PARTLABEL={new}")).compact();
    let link = Value::from(format!("/dev/disk/by-partlabel/{}", udev_enc(new))).compact();
    let renamed = text.replace(entry, &format!("\"spec\": {spec}, \"file\": \"/boot/efi\""));
    let at = "\"passno\": 1,\n        \"resolves_to\": \"vda1\"";
    assert_eq!(renamed.matches(at).count(), 1);
    let noted = renamed.replace(
        at,
        &format!("\"passno\": 1, \"resolves_to\": \"vda1\", \"ambiguous\": {{\"devices\": [\"vda1\", \"vdb1\"], \"picked_by\": \"udev_link\", \"link\": {link}}}"),
    );
    assert_eq!(noted.matches("\"ambiguous\"").count(), 1);
    let lines = |t: &str| {
        let r = crate::bugreport::check_plan(t);
        assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
        r.unwrap().1
    };
    // Its plan has no other Note: "#", "# Notes:" and the Note.
    assert_eq!(lines(&noted), lines(&renamed) + 3);
    let (red, _) = redact(&parse(&noted).unwrap());
    let s = red.pretty();
    for w in ["Zorblax", "esp\\\\x22"] {
        assert!(!s.contains(w), "{w} in the redacted dump");
    }
    assert!(s.contains("\"picked_by\": \"udev_link\""));
}

/// Batch 4 (load/misread.rs): load refuses a FAT label that isn't ASCII,
/// and a label read with U+FFFD that fstab names, so their pseudonyms keep
/// that oddness: the redacted dump's plan is the same refusal as the
/// original's, and report-bug's proof holds.  debian13-stack's ESP on vda1
/// gets `DONNÉES`; its /boot ext4 on md0 `Donn\u{fffd}es`, by `LABEL=`.
#[test]
fn labels_load_refuses_keep_their_oddness_in_the_pseudonym() {
    let mut text = std::fs::read_to_string(format!(
        "{}/tests/corpus/debian13-stack/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let uuid = "bc000000-0000-4000-8000-00000000000f";
    let ext_at = format!("\"uuid\": \"{uuid}\"");
    for (at, label) in [
        ("\"uuid\": \"BC00-0001\"", "DONN\u{c9}ES"),
        (ext_at.as_str(), "Donn\u{fffd}es"),
    ] {
        let a = text.find(at).expect("the filesystem");
        let l = text[a..].find("\"label\": null").expect("its label") + a;
        text.replace_range(
            l..l + "\"label\": null".len(),
            &format!("\"label\": {}", Value::from(label).compact()),
        );
    }
    let spec = format!("\"spec\": \"UUID={uuid}\"");
    assert!(text.contains(&spec));
    text = text.replace(&spec, &format!("\"spec\": {}", Value::from("LABEL=Donn\u{fffd}es").compact()));
    let r = crate::bugreport::check_plan(&text);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
    let (red, _) = redact(&parse(&text).unwrap());
    let fat = red
        .at(&["storage", "disks", "0", "partitions", "0", "content", "label"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(!fat.is_ascii() && !fat.contains("DONN"), "{fat}");
    let ext = red
        .at(&["storage", "md_arrays", "0", "content", "label"])
        .and_then(Value::as_str)
        .unwrap();
    assert!(ext.contains('\u{fffd}') && !ext.contains("Donn"), "{ext}");
}
