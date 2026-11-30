use super::*;

#[test]
fn unredact_inverts_text() {
    let d = dump();
    let (r, red) = redact(&d);
    assert_eq!(red.unredact_value(&r).pretty(), d.pretty());
    let line = "mkfs.ext4 -L Photos -U 6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a /dev/mapper/alice--laptop--vg-root  # alice-laptop";
    assert_eq!(red.unredact(&red.text(line)), line);
    assert!(!red.text(line).contains("alice"));
}

#[test]
fn stable_and_consistent() {
    let a = redact(&dump()).0.pretty();
    let b = redact(&dump()).0.pretty();
    assert_eq!(a, b);
    // Several dumps through one Collector share the pseudonyms.
    let mut c = Collector::new();
    c.learn(&dump());
    let other = parse(r#"{"host": {"hostname": "bob-desktop"}, "os": {"id": "debian"}, "x": "alice-laptop and bob-desktop"}"#).unwrap();
    c.learn(&other);
    let r = c.seal();
    assert_eq!(
        r.value(&other).get("x").and_then(Value::as_str),
        Some("host-1 and host-2")
    );
    assert_eq!(
        r.value(&dump())
            .at(&["host", "hostname"])
            .and_then(Value::as_str),
        Some("host-1")
    );
}

/// An LVM pseudonym is never one the dump already has in its dashed
/// form only (a PV's UUID in a redacted dump, redacted again by
/// `check_plan`: vanilla3's corpus dump, V8), and a redacted dump
/// redacted again leaves nothing.
#[test]
fn lvm_pseudonym_not_taken_dashed() {
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {"lvm": {"volume_groups": [{"name": "vg0", "uuid": "Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u"}, {"name": "vg1", "physical_volumes": [{"id": "bkoLVM-0000-0000-0000-0000-0000-000001"}]}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    assert!(red.leaks(&t).is_empty(), "{:?}\n{t}", red.leaks(&t));
    let vg = r
        .at(&["storage", "lvm", "volume_groups", "0", "uuid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    assert_ne!(vg, "bkoLVM-0000-0000-0000-0000-0000-000001");
    let (r2, red2) = redact(&r);
    let t2 = r2.pretty();
    assert!(red2.leaks(&t2).is_empty(), "{:?}\n{t2}", red2.leaks(&t2));
}

/// microos's shape (M3, docs/design/aeon.md): a GPT disk whose
/// protective MBR has a disk signature, then an ESP with a FAT volume
/// ID.  Redacted once, the signature is gone, maps back and is what
/// load reads; redacted again (`check_plan` on a corpus dump), nothing is
/// left: the signature's second pseudonym isn't the volume ID's
/// first one, BC00-0002, without its dash.
#[test]
fn protective_mbr_signature_redacted_twice() {
    let d = parse(r#"{"os": {"id": "opensuse-microos"}, "storage": {"disks": [{"name": "vda",
            "partition_table": {"type": "gpt", "disk_guid": "50882134-bc7c-4191-bae4-a7f9a6207c3d",
              "protective_mbr": {"present": true, "entries": [{"number": 1, "type": "0xee", "uuid": "922b9cd8-01"}]}},
            "partitions": [{"name": "vda2", "uuid": "56ae978f-0d70-49eb-9dd1-19b174f48d8b", "content": {"type": "vfat", "uuid": "3051-B739"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    assert!(!t.contains("922b9cd8") && !t.contains("922B9CD8"), "{t}");
    assert!(red.leaks(&t).is_empty(), "{:?}\n{t}", red.leaks(&t));
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
    let disk = |v: &Value| v.at(&["storage", "disks", "0"]).cloned();
    let raw_sig = crate::load::commands::pmbr_signature(disk(&d).as_ref());
    let red_sig = crate::load::commands::pmbr_signature(disk(&r).as_ref());
    assert_eq!(raw_sig, Some(0x922b_9cd8));
    let u = r
        .at(&[
            "storage",
            "disks",
            "0",
            "partition_table",
            "protective_mbr",
            "entries",
            "0",
            "uuid",
        ])
        .and_then(Value::as_str)
        .unwrap();
    assert!(is_mbr_partuuid(u) && u.ends_with("-01"), "{u}");
    assert_eq!(red_sig, Some(u32::from_str_radix(&u[..8], 16).unwrap()));
    assert_ne!(red_sig, raw_sig);
    // load's plan line for it: the octal bytes map both ways, and leaks sees them.
    let oct = |n: u32| {
        n.to_le_bytes()
            .iter()
            .map(|b| format!("\\{b:03o}"))
            .collect::<String>()
    };
    let line = |n: u32| {
        format!(
            "sh -c 'printf '\\''{}'\\'' | dd of=/dev/sdq bs=1 seek=440 count=4 conv=notrunc status=none'",
            oct(n)
        )
    };
    let (raw_line, red_line) = (line(raw_sig.unwrap()), line(red_sig.unwrap()));
    assert_eq!(red.text(&raw_line), red_line);
    assert_eq!(red.unredact(&red_line), raw_line);
    assert!(!red.leaks(&raw_line).is_empty());
    let (r2, red2) = redact(&r);
    let t2 = r2.pretty();
    assert!(red2.leaks(&t2).is_empty(), "{:?}\n{t2}", red2.leaks(&t2));
    assert_eq!(red2.unredact_value(&r2).compact(), r.compact());
}
