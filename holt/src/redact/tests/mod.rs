use super::*;
use crate::json::parse;

use super::spans::{
    link_serials, load_option_macs, lvm_spans, mac_spans, md_spans, user_like, uuid_spans,
};
use super::tables::{generic_qube, is_mbr_partuuid, release_label};

fn dump() -> Value {
    parse(
        r#"{
  "format": "bko-holt", "schema": 1,
  "host": {"hostname": "alice-laptop", "machine_id": "0427e0213c4d4e42a9c7f7cd7d18d98e"},
  "os": {"id": "debian", "version_id": "13", "name": "Debian GNU/Linux"},
  "storage": {
    "disks": [{"name": "sda", "size_bytes": 512110190592, "model": "Samsung SSD 870 EVO 500GB", "serial": "S62ANJ0R123456X",
      "wwid": "naa.5002538e40a1b2c3",
      "links": ["/dev/disk/by-id/ata-Samsung_SSD_870_EVO_500GB_S62ANJ0R123456X", "/dev/disk/by-id/wwn-0x5002538e40a1b2c3", "/dev/diskid/DISK-S62ANJ0R123456Xp1"],
      "partition_table": {"type": "gpt", "disk_guid": "DAAF2A80-57D1-4C56-92D5-90B0634A0471"},
      "partitions": [
        {"name": "sda1", "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "56ae978f-0d70-49eb-9dd1-19b174f48d8b", "partlabel": "EFI System Partition",
         "content": {"type": "vfat", "uuid": "3051-B739", "label": "EFI"},
         "links": ["/dev/disk/by-uuid/3051-B739", "/dev/disk/by-partuuid/56ae978f-0d70-49eb-9dd1-19b174f48d8b"]},
        {"name": "sda2", "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "aaaaaaaa-0000-0000-0000-000000000002", "partlabel": "photos",
         "content": {"type": "crypto_LUKS", "uuid": "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "label": "Photos"}}
      ]}],
    "dm_devices": [{"name": "dm-0", "dm_name": "luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "dm_uuid": "CRYPT-LUKS2-6c3e5f0e6b0a4d6c9a2e8f7e1d2c3b4a-luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a"},
                   {"name": "dm-1", "dm_name": "alice--laptop--vg-root", "dm_uuid": "LVM-Abc123DEFg4h5IJ6kl7MN8op9QR0st1uVw2XYz3abC4dE5fG6hI7jK8lM9nO0pQ1r"}],
    "lvm": {"volume_groups": [{"name": "alice-laptop-vg", "uuid": "Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u", "creation_host": "alice-laptop"}]},
    "md_arrays": [{"name": "md0", "uuid": "75f651e9:d640a5a9:c9fdc179:785e99b1", "label": "alice-laptop:0"}],
    "zfs": {"pools": [{"name": "tank", "pool_guid": 15105800815207446011, "hostid": 545037285, "hostname": "alice-laptop",
                       "datasets": [{"name": "tank/USERDATA/alice_k3j4l2", "mountpoint": "/home/alice"}]}]},
    "fstab": [{"spec": "UUID=3051-B739", "file": "/boot/efi"}, {"spec": "LABEL=Photos", "file": "/home/alice/Photos"},
              {"spec": "/dev/mapper/alice--laptop--vg-root", "file": "/"}],
    "crypttab": [{"name": "luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "device": "UUID=6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "key_file": "/etc/keys/alice.key:LABEL=KEYS"}]
  },
  "boot": {"grub": {"search_uuids": ["d1a2b3c4d5e6f708"]},
           "efi": {"entries": [{"description": "UEFI PXEv4 (MAC:525400123456)", "load_option_hex": "01000000aabb8f97ae56700deb499dd119b174f48d8b5254001234560000"}]},
           "cmdline": "BOOT_IMAGE=/vmlinuz root=/dev/mapper/alice--laptop--vg-root ro quiet"}
}"#,
    )
    .unwrap()
}

fn text(v: &Value) -> String {
    v.pretty()
}

/// report-bug's --strip-file (RT10i): each string replaced wherever it
/// is, inside words too, as an other identifier whose original the
/// terminal's summary never shows; a short one is refused.
#[test]
fn stripped_strings() {
    let mut c = Collector::new();
    c.learn(&dump());
    assert!(c.learn_strip("  Mittens the cat "));
    assert!(c.learn_strip("attic"));
    assert!(!c.learn_strip("ab") && !c.learn_strip("   "));
    let r = c.seal();
    let t =
        r.text("hint: Mittens the cat; in the atticroom; Grandma's attic; host alice-laptop\n");
    assert_eq!(
        t,
        format!(
            "hint: stripped1; in the stripped2room; Grandma's stripped2; host {}\n",
            r.text("alice-laptop")
        )
    );
    assert_eq!(
        r.unredact(&t),
        "hint: Mittens the cat; in the atticroom; Grandma's attic; host alice-laptop\n"
    );
    let ids: Vec<&Entry> = r
        .entries
        .iter()
        .filter(|e| e.pseudonym.starts_with("stripped"))
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|e| e.kind == Kind::Id));
    let shown = r.summary(true);
    assert!(
        !shown.contains("Mittens") && !shown.contains("attic"),
        "{shown}"
    );
    // Counted on a line of their own, not as GUIDs or hostids.
    assert!(
        shown.contains("  2 strings given to strip (--strip-file)\n"),
        "{shown}"
    );
    let ids = r
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Id && !e.pseudonym.starts_with("stripped"))
        .count();
    assert_eq!(
        shown.contains(&format!("  {ids} other identifiers (")),
        ids > 0,
        "{shown}"
    );
    assert_eq!(shown.contains("other identifiers"), ids > 0, "{shown}");
    // A string that is one of bko-holt's keys: values and text lose
    // it, keys keep it, so the report's JSON is still a layout.
    let mut c = Collector::new();
    assert!(c.learn_strip("disk") && c.learn_strip("boot"));
    let r = c.seal();
    let v = parse(r#"{"storage":{"disks":[{"name":"vda","boot":true,"mounts":["/boot"],"note":"disk of mine"}]},"boot":{"disk":"vda"}}"#).unwrap();
    assert_eq!(
        r.value(&v).compact(),
        r#"{"storage":{"disks":[{"name":"vda","boot":true,"mounts":["/stripped2"],"note":"stripped1 of mine"}]},"boot":{"disk":"vda"}}"#
    );
    assert_eq!(r.unredact_value(&r.value(&v)).compact(), v.compact());
    assert_eq!(
        r.summary(false).lines().nth(1),
        Some("  2 strings given to strip (--strip-file)")
    );
    // Every kind, once each, in ALL.
    for k in Kind::ALL {
        assert_eq!(Kind::ALL.iter().filter(|x| **x == k).count(), 1);
        match k {
            Kind::Hostname
            | Kind::MachineId
            | Kind::Uuid
            | Kind::Serial
            | Kind::Label
            | Kind::User
            | Kind::KeyFile
            | Kind::Mac
            | Kind::Id
            | Kind::Secret => {}
        }
    }
}

#[test]
fn identifiers_go_everywhere_they_appear() {
    let d = dump();
    let (r, red) = redact(&d);
    let t = text(&r);
    for gone in [
        "alice",
        "0427e0213c4d4e42a9c7f7cd7d18d98e",
        "S62ANJ0R123456X",
        "5002538e40a1b2c3",
        "daaf2a80",
        "DAAF2A80",
        "56ae978f",
        "3051-B739",
        "6c3e5f0e",
        "Abc123",
        "75f651e9",
        "15105800815207446011",
        "545037285",
        "Photos",
        "photos",
        "525400123456",
        "MAC:5254",
    ] {
        assert!(!t.contains(gone), "{gone} is still in:\n{t}");
    }
    assert!(red.leaks(&t).is_empty(), "{:?}", red.leaks(&t));
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    // The same pseudonym in every form.
    let host = s(&["host", "hostname"]);
    assert_eq!(host, "host-1");
    assert_eq!(
        s(&["storage", "lvm", "volume_groups", "0", "name"]),
        "host-1-vg"
    );
    assert_eq!(
        s(&["storage", "dm_devices", "1", "dm_name"]),
        "host--1--vg-root"
    );
    assert_eq!(
        s(&["storage", "fstab", "2", "spec"]),
        "/dev/mapper/host--1--vg-root"
    );
    assert_eq!(s(&["storage", "md_arrays", "0", "label"]), "host-1:0");
    assert_eq!(
        s(&["storage", "lvm", "volume_groups", "0", "creation_host"]),
        host
    );
    let fat = s(&[
        "storage",
        "disks",
        "0",
        "partitions",
        "0",
        "content",
        "uuid",
    ]);
    assert!(fat.starts_with("BC00-000"), "{fat}");
    assert_eq!(s(&["storage", "fstab", "0", "spec"]), format!("UUID={fat}"));
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "links", "0"]),
        format!("/dev/disk/by-uuid/{fat}")
    );
    let luks = s(&[
        "storage",
        "disks",
        "0",
        "partitions",
        "1",
        "content",
        "uuid",
    ]);
    assert!(luks.starts_with("bc000000-0000-4000-8000-"), "{luks}");
    assert_eq!(
        s(&["storage", "crypttab", "0", "name"]),
        format!("luks-{luks}")
    );
    assert_eq!(
        s(&["storage", "dm_devices", "0", "dm_uuid"]),
        format!("CRYPT-LUKS2-{}-luks-{luks}", luks.replace('-', ""))
    );
    let vg = s(&["storage", "lvm", "volume_groups", "0", "uuid"]);
    assert!(
        s(&["storage", "dm_devices", "1", "dm_uuid"])
            .starts_with(&format!("LVM-{}", vg.replace('-', "")))
    );
    // GPT's disk GUID keeps its case.
    assert!(
        s(&["storage", "disks", "0", "partition_table", "disk_guid"])
            .starts_with("BC000000-0000-4000-8000-")
    );
    // Labels: as values, in LABEL=, and in key-file specs; user names in
    // /home and in Ubuntu's USERDATA datasets.
    let photos = s(&[
        "storage",
        "disks",
        "0",
        "partitions",
        "1",
        "content",
        "label",
    ]);
    assert!(photos.starts_with("label"), "{photos}");
    assert_ne!(
        photos,
        s(&["storage", "disks", "0", "partitions", "1", "partlabel"])
    );
    assert_eq!(
        s(&["storage", "fstab", "1", "spec"]),
        format!("LABEL={photos}")
    );
    assert_eq!(
        s(&["storage", "fstab", "1", "file"]),
        format!("/home/user1/{photos}")
    );
    assert_eq!(
        s(&["storage", "zfs", "pools", "0", "datasets", "0", "name"]),
        "tank/USERDATA/user1_k3j4l2"
    );
    assert_eq!(
        s(&["storage", "crypttab", "0", "key_file"]),
        "/etc/keys/keyfile1.key:LABEL=KEYS"
    );
    // ZFS's GUID as a number, and as GRUB's hex.
    let g = r
        .at(&["storage", "zfs", "pools", "0", "pool_guid"])
        .and_then(Value::as_u64)
        .unwrap();
    assert_eq!(g.to_string().len(), "15105800815207446011".len());
    assert_ne!(g, 15_105_800_815_207_446_011);
    assert!(
        r.at(&["storage", "zfs", "pools", "0", "hostid"])
            .and_then(Value::as_u64)
            .unwrap()
            != 545_037_285
    );
    // MBR-style ids stay inside load options; the PXE entry's MAC goes.
    let lo = s(&["boot", "efi", "entries", "0", "load_option_hex"]);
    assert!(!lo.contains("8f97ae56700deb499dd119b174f48d8b"), "{lo}");
    assert!(!lo.contains("525400123456"), "{lo}");
    assert_eq!(lo.len(), 60);
    assert!(
        s(&["boot", "efi", "entries", "0", "description"]).contains("(MAC:bc0000000"),
        "{t}"
    );
    assert_eq!(
        s(&["boot", "cmdline"]),
        "BOOT_IMAGE=/vmlinuz root=/dev/mapper/host--1--vg-root ro quiet"
    );
    let ser = s(&["storage", "disks", "0", "serial"]);
    assert_eq!(
        s(&["storage", "disks", "0", "links", "2"]),
        format!("/dev/diskid/DISK-{ser}p1")
    );
    assert_eq!(
        s(&["storage", "disks", "0", "links", "0"]),
        format!("/dev/disk/by-id/ata-Samsung_SSD_870_EVO_500GB_{ser}")
    );
    // A PXE entry whose description names no MAC (as the Lenovo A100's,
    // with a made-up MAC): its device path's MAC() node is learned and
    // goes all the same.
    let lo = "0100000058005500450046004900200050005800450020004900500076003400000002010c00d041030a0000000001010600001c010106000000030b250002a1b2c3d4e5000000000000000000000000000000000000000000000000000000030c1b0000000000000000000000000000000000000000000000000000007fff0400";
    assert_eq!(load_option_macs(lo), ["02a1b2c3d4e5"]);
    assert!(
        load_option_macs("zz").is_empty()
            && load_option_macs("0100").is_empty()
            && load_option_macs("").is_empty()
    );
    let pxe = parse(&format!(r#"{{"os": {{"id": "slackware"}}, "boot": {{"efi": {{"entries": [{{"description": "UEFI: PXE IPv4 Realtek PCIe GBE Family Controller", "load_option_hex": "{lo}"}}]}}}}}}"#)).unwrap();
    let (r, red) = redact(&pxe);
    let t = text(&r);
    assert!(
        !t.contains("02a1b2c3d4e5") && !t.to_ascii_lowercase().contains("02a1b2c3d4e5"),
        "{t}"
    );
    assert!(red.leaks(&t).is_empty(), "{:?}", red.leaks(&t));
    assert_eq!(
        r.at(&["boot", "efi", "entries", "0", "load_option_hex"])
            .and_then(Value::as_str)
            .map(str::len),
        Some(lo.len())
    );
    // A CD drive's serial is only in its by-id link.
    let cd = parse(r#"{"os": {"id": "debian"}, "other_devices": [{"name": "sr0", "serial": null, "links": ["/dev/disk/by-id/ata-QEMU_DVD-ROM_QM00003"]}]}"#).unwrap();
    let (r, _) = redact(&cd);
    assert_eq!(
        r.at(&["other_devices", "0", "links", "0"])
            .and_then(Value::as_str),
        Some("/dev/disk/by-id/ata-QEMU_DVD-ROM_SERIAL1")
    );
}

#[test]
fn kept_what_identifies_no_one() {
    let (r, red) = redact(&dump());
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    // Types, sizes, models, device names, generic labels, pool names.
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "type"]),
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
    );
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "1", "type"]),
        "0fc63daf-8483-4772-8e79-3d69d8477de4"
    );
    assert_eq!(
        r.at(&["storage", "disks", "0", "size_bytes"])
            .and_then(Value::as_u64),
        Some(512_110_190_592)
    );
    assert_eq!(
        s(&["storage", "disks", "0", "model"]),
        "Samsung SSD 870 EVO 500GB"
    );
    assert_eq!(
        s(&["storage", "disks", "0", "partitions", "0", "partlabel"]),
        "EFI System Partition"
    );
    assert_eq!(
        s(&[
            "storage",
            "disks",
            "0",
            "partitions",
            "0",
            "content",
            "label"
        ]),
        "EFI"
    );
    assert_eq!(s(&["storage", "zfs", "pools", "0", "name"]), "tank");
    assert_eq!(s(&["os", "id"]), "debian");
    assert_eq!(s(&["storage", "fstab", "0", "file"]), "/boot/efi");
    // Same keys, same shape.
    assert_eq!(keys(&r), keys(&dump()));
    let sum = red.summary(true);
    assert!(!red.summary(false).contains("alice"));
    assert!(sum.contains("alice-laptop -> host-1"), "{sum}");
    assert!(sum.contains("\"EFI\" (a default name)"), "{sum}");
    assert!(!sum.contains("0427e0213c4d4e42"), "{sum}");
}

fn keys(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    fn go(v: &Value, p: &str, out: &mut Vec<String>) {
        match v {
            Value::Obj(kv) => kv.iter().for_each(|(k, x)| {
                let q = format!("{p}/{k}");
                out.push(q.clone());
                go(x, &q, out);
            }),
            Value::Arr(a) => a
                .iter()
                .enumerate()
                .for_each(|(i, x)| go(x, &format!("{p}/{i}"), out)),
            _ => {}
        }
    }
    go(v, "", &mut out);
    out
}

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

#[test]
fn defaults_and_words_are_left_alone() {
    let d = parse(
        r#"{"host": {"hostname": "debian"}, "os": {"id": "debian"},
                "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "swap0"}, {"partlabel": "gptboot0"}],
                            "content": {"type": "zfs_member", "label": "tank"}}],
                            "md_arrays": [{"label": "ubuntu-server:0"}],
                            "mounts": [{"target": "/home/root", "data_offset": 1}]},
                "boot": {"loader": "debian", "path": "/EFI/debian/shimx64.efi"}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(red.entries.is_empty(), "{:?}", red.entries);
    assert!(
        red.kept
            .iter()
            .any(|(k, w, _)| *k == Kind::Serial && w == "1")
    );
    // A hostname that is also a word the dump uses (a key part) is
    // replaced only where it's a hostname's whole value.
    let d = parse(r#"{"host": {"hostname": "data"}, "os": {"id": "debian"}, "x": {"data_offset": "data"}, "y": "/srv/data"}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(
        r.at(&["host", "hostname"]).and_then(Value::as_str),
        Some("host1")
    );
    assert_eq!(
        r.at(&["x", "data_offset"]).and_then(Value::as_str),
        Some("data")
    );
    assert_eq!(r.get("y").and_then(Value::as_str), Some("/srv/data"));
    assert_eq!(red.unredact("host1"), "data");
    // A disk signature of decimal digits stays out of longer numbers.
    let d = parse(r#"{"os": {"id": "debian"}, "t": {"disk_signature": "12345678"}, "p": "start=112345678901 0x12345678 12345678-01"}"#).unwrap();
    let (r, _) = redact(&d);
    assert_eq!(
        r.get("p").and_then(Value::as_str),
        Some("start=112345678901 0xbc000001 bc000001-01")
    );
}

#[test]
fn boot_code_keeps_its_length() {
    let guid = [
        0x8fu8, 0x97, 0xae, 0x56, 0x70, 0x0d, 0xeb, 0x49, 0x9d, 0xd1, 0x19, 0xb1, 0x74, 0xf4,
        0x8d, 0x8b,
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
fn spans() {
    assert_eq!(
        uuid_spans("UUID=56ae978f-0d70-49eb-9dd1-19b174f48d8b,x"),
        vec![(5, 41)]
    );
    assert!(uuid_spans("x56ae978f-0d70-49eb-9dd1-19b174f48d8b").is_empty());
    assert_eq!(
        md_spans("md-uuid-75f651e9:d640a5a9:c9fdc179:785e99b1").len(),
        1
    );
    assert_eq!(lvm_spans("Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u").len(), 1);
    assert!(lvm_spans("abcdef-abcd-abcd-abcd-abcd-abcd-abcdef").is_empty());
    assert_eq!(mac_spans("52:54:00:12:34:56").len(), 1);
    assert!(mac_spans("75f651e9:d640a5a9").is_empty());
    assert!(is_mbr_partuuid("02290173-01"));
    assert_eq!(
        link_serials("/dev/disk/by-id/ata-QEMU_DVD-ROM_QM00003"),
        vec!["QM00003"]
    );
    assert_eq!(
        link_serials(
            "/dev/disk/by-id/nvme-Samsung_SSD_970_EVO_Plus_1TB_S4EWNX0N123456_1-part2"
        ),
        vec!["S4EWNX0N123456"]
    );
    assert_eq!(
        link_serials(
            "/dev/disk/by-id/usb-Kingston_DataTraveler_3.0_E0D55EA5741C1661A9A1233D-0:0-part1"
        ),
        vec!["E0D55EA5741C1661A9A1233D"]
    );
    assert_eq!(
        link_serials("/dev/diskid/DISK-S5Y1NJ0R123456Xp2"),
        vec!["S5Y1NJ0R123456X"]
    );
    assert_eq!(link_serials("/dev/diskid/DISK-QM00001s1a"), vec!["QM00001"]);
    assert!(link_serials("/dev/disk/by-id/wwn-0x5002538e40a1b2c3 /dev/disk/by-id/dm-name-root /dev/disk/by-id/scsi-35002538e40a1b2c3").is_empty());
    assert!(user_like("alice") && !user_like("lost+found") && !user_like(""));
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

#[test]
fn image_labels_and_build_paths_are_kept() {
    let d = parse(
        r#"{"host": {"hostname": "backotter"}, "os": {"id": "dragonfly", "kernel_version": "DragonFly v6.4.2-RELEASE #11: root@www.shiningsilence.com:/usr/obj/home/justin/release/6_4/sys/X86_64_GENERIC"},
                "storage": {"disks": [{"name": "da0", "serial": "1", "partitions": [
                    {"partlabel": "EFISYS"}, {"partlabel": "Appended2"}, {"partlabel": "Gap1"}, {"partlabel": "HAIKU ESP"},
                    {"partlabel": "BackOtter root"}, {"partlabel": "BackOtter config"},
                    {"content": {"type": "iso9660", "label": "Ubuntu-Server 26.04.1 LTS amd64"}}, {"content": {"type": "iso9660", "label": "ISO9660"}}]}]}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    // A home directory is still a user's.
    let d =
        parse(r#"{"os": {"id": "debian"}, "x": "/home/alice/notes", "y": "HOME=/home/alice"}"#)
            .unwrap();
    let (r, _) = redact(&d);
    assert!(!r.pretty().contains("alice"), "{}", r.pretty());
}

/// `PikaOS`'s installers: the GTK one's GPT names, pikainstall's file
/// system labels (the 2.0.5 GTK installer's "`PikaOS`" on /boot too), and
/// its ISO's volume label, all kept.
#[test]
fn pikaos_labels_are_kept() {
    let d = parse(
        r#"{"os": {"id": "pika"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [
                {"partlabel": "linux-efi", "content": {"type": "vfat", "label": "EFI"}}, {"partlabel": "linux-boot", "content": {"type": "ext4", "label": "PikaBoot"}},
                {"partlabel": "linux-root", "content": {"type": "xfs", "label": "PikaRoot"}}, {"partlabel": "linux-home", "content": {"type": "xfs", "label": "PikaHome"}},
                {"partlabel": "linux-boot", "content": {"type": "ext4", "label": "PikaOS"}},
                {"content": {"type": "iso9660", "label": "PikaOS-4-amd64-v3"}}]}]}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("pikaos-nest-gnome-4.0-amd64-v3"));
}

/// Kali: its installer's default hostname kept on another system's dump
/// too (not only as Kali's own os word), and its ISO's names as release
/// labels.
#[test]
fn kali_host_and_release_are_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "host": {"hostname": "kali"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "Kali-2026.3-amd64"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("kali-linux-2026.3-installer-netinst-amd64"));
    assert!(!release_label("kali-desktop"));
}

/// Solus: the live system's and the solus49 guest's hostnames kept on
/// another system's dump too, the live ISO's volume label kept, and a
/// release label that names an architecture.
#[test]
fn solus_host_and_release_are_kept() {
    for h in ["solus", "solus49"] {
        let d = parse(&format!(r#"{{"os": {{"id": "debian"}}, "host": {{"hostname": "{h}"}}, "storage": {{"disks": [{{"name": "vda", "serial": "1", "partitions": [{{"content": {{"type": "iso9660", "label": "SolusLiveXfce"}}}}]}}]}}}}"#)).unwrap();
        let (r, red) = redact(&d);
        assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    }
    assert!(release_label("solus-4.9-xfce-x86_64"));
    assert!(!release_label("solus-desktop"));
}

/// Proxmox VE: its installer's default hostname kept (os-release says
/// Debian, so "proxmox" isn't an os word), and its ISO's names as
/// release labels.
#[test]
fn proxmox_host_and_release_are_kept() {
    let d = parse(r#"{"os": {"id": "debian", "product": "Proxmox VE 9.2"}, "host": {"hostname": "pve"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "iso9660", "label": "proxmox-ve_9.2-1-amd64"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("proxmox-ve_9.2-1-amd64"));
    assert!(!release_label("proxmox-backup"));
}

/// Guix System: "gnu" and "guix" kept as hostnames on another system's
/// dump too, and the installer's names as release labels.  Store paths
/// (base32 hashes) aren't identifiers.
#[test]
fn guix_hosts_and_release_are_kept() {
    for h in ["gnu", "guix"] {
        let d = parse(&format!(r#"{{"os": {{"id": "debian"}}, "host": {{"hostname": "{h}"}}, "boot": {{"store": {{"grub": "/gnu/store/0123456789abcdfghijklmnpqrsvwxyz-grub-2.12"}}}}, "storage": {{"disks": [{{"name": "vda", "serial": "1", "partitions": [{{"content": {{"type": "iso9660", "label": "guix-system-install-1.5.0.x86_64-linux"}}}}]}}]}}}}"#)).unwrap();
        let (r, red) = redact(&d);
        assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    }
    assert!(release_label("guix-system-install-1.5.0.x86_64-linux"));
    assert!(!release_label("guix-home"));
}

/// elementary OS: distinst's VG and LUKS mapping names kept on another
/// system's dump too, its own os words (ID, NAME, `VERSION_CODENAME`)
/// on its own, and its ISO's names as release labels.
#[test]
fn elementary_names_are_kept() {
    let d = parse(r#"{"os": {"id": "ubuntu"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "crypto_LUKS", "label": "cryptdata"}}, {"content": {"type": "iso9660", "label": "elementaryos-8.1-stable-amd64"}}]}], "lvm": {"volume_groups": [{"name": "data"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "elementary", "name": "elementary OS", "version_codename": "circe"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"content": {"type": "ext4", "label": "elementary"}}, {"content": {"type": "ext4", "label": "circe"}}]}]}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    assert!(release_label("elementaryos-8.1-stable-amd64.20260219"));
    assert!(release_label("elementary os 8.1 amd64"));
    assert!(!release_label("elementary-tweaks"));
}

/// Vanilla OS: `ABRoot`'s fixed labels, partition names and VG names,
/// and the installer's hostname, kept on another system's dump too.
#[test]
fn vanilla_labels_and_host_are_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "host": {"hostname": "vanilla"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "vos-boot", "content": {"type": "ext4", "label": "vos-boot"}}, {"partlabel": "vos-efi", "content": {"type": "vfat", "label": "vos-efi"}}, {"partlabel": "vos-root"}, {"partlabel": "vos-var"}]}], "dm_devices": [{"name": "dm-4", "content": {"type": "btrfs", "label": "vos-a"}}, {"name": "dm-5", "content": {"type": "btrfs", "label": "vos-b"}}, {"name": "dm-0", "content": {"type": "ext4", "label": "vos-init"}}, {"name": "dm-7", "content": {"type": "btrfs", "label": "vos-var"}}], "lvm": {"volume_groups": [{"name": "vos-root", "creation_host": "vanilla"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
}

/// KDE Linux: its installer's GPT names and the live image's are kept,
/// and so is its os name as a hostname; a `DEFAULT_HOSTNAME`-made name
/// (`$-????`: kde-linux and four characters of the machine-id) is the
/// machine's, redacted as a host.  UKI and image file names keep their
/// versions.
#[test]
fn kdelinux_labels_kept_default_host_redacted() {
    let d = parse(r#"{"os": {"id": "kde-linux", "name": "KDE Linux", "variant_id": "testing"}, "host": {"hostname": "kde-linux"}, "storage": {"disks": [{"name": "vda", "serial": "1", "partitions": [{"partlabel": "ESP", "content": {"type": "vfat", "label": ""}}, {"partlabel": "KDELinux", "content": {"type": "btrfs", "label": ""}}, {"partlabel": "KDELinuxLive"}, {"partlabel": "KDELinuxLiveExt"}]}]}, "boot": {"sysupdate": {"ukis": [{"path": "EFI/Linux/kde-linux_202611270255+3.efi"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "kde-linux", "name": "KDE Linux"}, "host": {"hostname": "kde-linux-a1b2"}, "x": "kde-linux-a1b2 boots kde-linux_202611270255.efi"}"#).unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    assert!(!t.contains("kde-linux-a1b2"), "{t}");
    assert!(t.contains("kde-linux_202611270255.efi"), "{t}");
    assert!(red.leaks(&t).is_empty(), "{:?}", red.leaks(&t));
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

/// An LVM UUID of letters only (vanilla3's `lvol0_pmspare`, V8) is
/// redacted as its key's value, and wherever else it appears.
#[test]
fn lvm_uuid_without_digits() {
    let id = "Abcdef-GHIJ-klmn-OPQR-stuv-WXYZ-abcdef";
    let d = parse(&format!(r#"{{"os": {{"id": "debian"}}, "storage": {{"lvm": {{"volume_groups": [{{"name": "vg0", "logical_volumes": [{{"name": "lvol0_pmspare", "id": "{id}"}}]}}]}}, "dm_devices": [{{"dm_uuid": "LVM-{}"}}]}}}}"#, id.replace('-', ""))).unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    assert!(!t.contains(id) && !t.contains(&id.replace('-', "")), "{t}");
    assert!(
        r.at(&[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            "0",
            "id"
        ])
        .and_then(Value::as_str)
        .unwrap()
        .starts_with("bkoLVM-")
    );
    assert!(red.leaks(&t).is_empty(), "{:?}", red.leaks(&t));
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

/// A protective MBR without a signature (sfdisk's, 00000000-01) has
/// nothing to redact.
#[test]
fn protective_mbr_zero_signature_kept() {
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {"disks": [{"name": "vda", "partition_table": {"type": "gpt",
            "protective_mbr": {"present": true, "entries": [{"number": 1, "type": "0xee", "uuid": "00000000-01"}]}}}]}}"#).unwrap();
    let (r, _) = redact(&d);
    assert_eq!(r.compact(), d.compact());
}

/// Ubuntu Core's labels are kept; a recovery-key-shaped string never
/// gets through, whatever else is redacted (docs/design/ubuntu-core.md).
#[test]
fn ubuntu_core_labels_and_recovery_keys() {
    let key = "12345-00001-65535-00256-54321-00000-11111-22222";
    let d = parse(&format!(
        r#"{{"os": {{"id": "ubuntu-core"}}, "storage": {{"disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "partlabel": "ubuntu-seed", "content": {{"type": "vfat", "label": "ubuntu-seed"}}}}, {{"name": "vda5", "partlabel": "ubuntu-data", "content": {{"type": "crypto_LUKS", "label": "ubuntu-data-enc"}}}}]}}]}}, "note": "typed {key} at the prompt"}}"#
    ))
    .unwrap();
    let (r, _) = redact(&d);
    let c = r.compact();
    for l in ["ubuntu-seed", "ubuntu-data-enc"] {
        assert!(c.contains(l), "{l}: {c}");
    }
    assert!(
        !c.contains(key) && c.contains("typed <recovery-key> at the prompt"),
        "{c}"
    );
    assert_eq!(
        scrub_recovery_keys(&format!("a{key}b {key}")),
        "a<recovery-key>b <recovery-key>"
    );
    // Not a key: seven groups, a group of four or six digits, ...
    for not in [
        "12345-00001-65535-00256-54321-00000-11111",
        "12345-0001-65535-00256-54321-00000-11111-22222",
        "12345 00001 65535 00256 54321 00000 11111 22222",
        "é",
    ] {
        assert_eq!(scrub_recovery_keys(not), not);
    }
}

/// Qubes OS: dom0's hostname, the VG and pool names and the stock
/// qubes are kept; a qube the user named is redacted as a hostname,
/// in the LV names made from it too.
#[test]
fn qubes_names() {
    let d = parse(r#"{"os": {"id": "qubes"}, "host": {"hostname": "dom0"}, "storage": {"lvm": {"volume_groups": [{"name": "qubes_dom0", "logical_volumes": [{"name": "vm-pool"}, {"name": "vm-work-private"}, {"name": "vm-fedora-44-xfce-root"}, {"name": "vm-whonix-gateway-18-private"}]}]}, "qubes": {"volumes": [{"qube": "work", "vid": "qubes_dom0/vm-work-private"}, {"qube": "fedora-44-xfce"}, {"qube": "whonix-gateway-18"}, {"qube": "sys-net"}]}}}"#).unwrap();
    let (r, red) = redact(&d);
    assert_eq!(r.pretty(), d.pretty(), "{}", red.summary(true));
    let d = parse(r#"{"os": {"id": "qubes"}, "storage": {"lvm": {"volume_groups": [{"name": "qubes_dom0", "logical_volumes": [{"name": "vm-alicebank-private"}]}]}, "qubes": {"volumes": [{"qube": "alicebank", "vid": "qubes_dom0/vm-alicebank-private"}]}}}"#).unwrap();
    let (r, _) = redact(&d);
    let c = r.compact();
    assert!(!c.contains("alicebank") && c.contains("qubes_dom0"), "{c}");
    assert!(
        generic_qube("debian-13-xfce")
            && generic_qube("fedora-45-minimal")
            && generic_qube("sys-net-dm")
            && !generic_qube("fedora-work")
    );
    assert!(release_label("qubes-r4-3-2-x86-64"));
}

/// A user name too short to be wordy is still redacted in a home
/// directory inside another path: `OpenZFS`'s rpool/home/USER dataset,
/// FreeBSD's zroot/home/USER and /usr/home/USER (`RustAudit1` H5-02).
/// Checked directly: `leaks()` only tests the forms the subs know.
#[test]
fn short_user_in_a_home_dataset() {
    let d = parse(
        r#"{"os": {"id": "debian"}, "storage": {"zfs": {"pools": [{"name": "rpool", "datasets": [{"name": "rpool/home/bob", "mountpoint": "/home/bob"}, {"name": "zroot/home/bob", "mountpoint": "/usr/home/bob"}]}]},
                "mounts": [{"source": "rpool/home/bob", "target": "/home/bob"}]},
                "plan": "zfs create rpool/home/bob; zfs create -o mountpoint=/home/bob/Photos rpool/home/bob/Photos"}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    let c = r.pretty();
    assert!(!c.contains("bob"), "{c}");
    assert_eq!(
        r.at(&["storage", "mounts", "0", "source"])
            .and_then(Value::as_str),
        Some("rpool/home/user1")
    );
    assert_eq!(
        r.at(&[
            "storage",
            "zfs",
            "pools",
            "0",
            "datasets",
            "1",
            "mountpoint"
        ])
        .and_then(Value::as_str),
        Some("/usr/home/user1")
    );
    assert_eq!(red.unredact_value(&r).compact(), d.compact());
    assert!(red.leaks(&c).is_empty());
    // Not inside a longer name: bobby is another user, not learned here.
    let d = parse(r#"{"os": {"id": "debian"}, "a": "/home/bob", "b": "rpool/home/bobby", "c": "rpool/home/bob2"}"#).unwrap();
    let (r, _) = redact(&d);
    assert_eq!(r.get("b").and_then(Value::as_str), Some("rpool/home/bobby"));
    assert_eq!(r.get("c").and_then(Value::as_str), Some("rpool/home/bob2"));
}

/// password= items' values, in the forms they take: lilo.conf's (and
/// load's copy of it), a JSON string of boot.lilo's options, one inside
/// a JSON string, a command line's; what isn't one stays (`RustAudit1`
/// HD1-01).
#[test]
fn passwords_are_scrubbed() {
    let m = PASSWORD_MARK;
    for (from, to) in [
        ("password=s3cret\n", format!("password={m}\n")),
        (
            "  password = s3cret # x\n",
            format!("  password = {m} # x\n"),
        ),
        (
            "password=\"my pass phrase\"\nimage=/v\n",
            format!("password=\"{m}\"\nimage=/v\n"),
        ),
        ("PASSWORD=x1", format!("PASSWORD={m}")),
        (
            r#"{"options":["password=my pass phrase","boot=/dev/vda"]}"#,
            format!(r#"{{"options":["password={m}","boot=/dev/vda"]}}"#),
        ),
        (
            r#"{"options":["password=a\"b c","x"]}"#,
            format!(r#"{{"options":["password={m}","x"]}}"#),
        ),
        (
            r#"{"text":"EOF'\npassword=\"my pass\"\nimage=\"/v\"\n"}"#,
            format!(r#"{{"text":"EOF'\npassword=\"{m}\"\nimage=\"/v\"\n"}}"#),
        ),
        (
            r#"{"problems":["/etc/lilo.conf's password=pa$$ has a quote"]}"#,
            format!(r#"{{"problems":["/etc/lilo.conf's password={m} has a quote"]}}"#),
        ),
        (
            "sh -c 'x --password=hunter2'",
            format!("sh -c 'x --password={m}'"),
        ),
        (
            "RESTIC_PASSWORD=hunter2 restic",
            format!("RESTIC_PASSWORD={m} restic"),
        ),
        (
            "//nas/s /mnt cifs username=u,password=pw,uid=1 0 0",
            format!("//nas/s /mnt cifs username=u,password={m} 0 0"),
        ),
    ] {
        assert_eq!(scrub_passwords(from), to, "{from}");
        assert_eq!(scrub_passwords(&to), to, "{to}: again");
    }
    for same in [
        "password=\"\"\n",
        "/etc/lilo.conf has password=\"\", whose passwords",
        r#"{"a":"password=","b":"c"}"#,
        "--password-file /k/pw",
        "--password-file=/k/pw",
        "\"password_needed\": true",
        "mypassword=x",
        "/srv/password=x",
        "password",
        "password=",
    ] {
        assert!(
            matches!(scrub_passwords(same), std::borrow::Cow::Borrowed(_)),
            "{same}"
        );
    }
    // A JSON string that is an item: its value is all the rest of it.
    let d = parse(r#"{"os": {"id": "slackware"}, "boot": {"lilo": {"options": ["password=my pass phrase", "boot=/dev/vda"], "images": [{"options": ["label=Linux", "password = x y"]}]}}}"#).unwrap();
    for r in [redact(&d).1, Collector::new().seal()] {
        let c = r.value(&d).compact();
        assert!(!c.contains("pass phrase") && !c.contains("x y"), "{c}");
        assert!(
            c.contains(&format!(r#"["password={m}","boot=/dev/vda"]"#))
                && c.contains(&format!(r#""password = {m}""#)),
            "{c}"
        );
        assert_eq!(
            r.text("password=\"my pass phrase\"\n"),
            format!("password=\"{m}\"\n")
        );
    }
}

/// A user's home on a system whose /home is a link: ostree's
/// /var/home/USER (Silverblue, Kinoite, Bazzite) and FreeBSD 13's
/// /usr/home/USER, learned from free text where the name is nowhere
/// else; `DragonFly`'s build path /usr/obj/home/USER is still no home
/// (`RustAudit1` HD4-01).
#[test]
fn homes_under_var_and_usr_are_learned() {
    let users = |text: &str| {
        let mut c = Collector::new();
        c.learn_text(text);
        let r = c.seal();
        r.entries
            .iter()
            .filter(|e| e.kind == Kind::User)
            .map(|e| e.original.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        users("error: lstat /var/home/bob/.cache/x: permission denied\n"),
        ["bob"]
    );
    assert_eq!(users("cwd \"/usr/home/carol/y\""), ["carol"]);
    assert_eq!(users("/var/home/dave"), ["dave"]);
    for not in [
        "root@h:/usr/obj/home/builder/sys/X86_64_GENERIC",
        "/sysroot/var/home/erin/x",
        "/srv/usr/home/fred",
        "/opt/myvar/home/gina",
    ] {
        assert_eq!(users(not), Vec::<String>::new(), "{not}");
    }
    let mut c = Collector::new();
    let text = "lstat /var/home/bob/.cache/x\n/usr/home/carol/y\n";
    c.learn_text(text);
    let r = c.seal();
    assert_eq!(
        r.text(text),
        "lstat /var/home/user1/.cache/x\n/usr/home/user2/y\n"
    );
}
