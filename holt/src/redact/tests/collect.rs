use super::*;

/// A string to strip that something else names too (a login name, a server,
/// an address), learned before it or after: replaced inside words as well.
#[test]
fn stripped_strings_that_are_names() {
    let t = "locked by PID 1 on h1 by zelda (UID 1000, GID 1000) in /srv/zeldaphotos/x\n\
             mail amy@example.org, xamy@example.orgy, oldbox.example.net and http://h1/\n";
    for strip_first in [false, true] {
        let mut c = Collector::new();
        let strip = |c: &mut Collector| {
            for x in ["zelda", "amy@example.org", "oldbox"] {
                assert!(c.learn_strip(x));
            }
        };
        if strip_first {
            strip(&mut c);
        }
        c.learn_text(t);
        c.learn_login(None, Some("oldbox.example.net"));
        if !strip_first {
            strip(&mut c);
        }
        let r = c.seal();
        let out = r.text(t);
        for gone in ["zelda", "amy@", "example.org", "oldbox"] {
            assert!(!out.contains(gone), "{gone} in:\n{out}");
        }
        assert!(out.contains("photos/x"), "{out}");
        assert_eq!(r.unredact(&out), t);
    }
}

/// The terminal shows no original that holds a string to strip, nor does the
/// list of what is kept, which the file has too.
#[test]
fn stripped_names_are_not_shown() {
    let mut c = Collector::new();
    c.learn_text("locked by PID 1 on h1 by zelda (UID 1000, GID 1000), amy@example.org");
    c.learn_login(None, Some("oldbox.example.net"));
    for x in ["zelda", "amy@example.org", "oldbox"] {
        assert!(c.learn_strip(x));
    }
    let shown = c.seal().summary(true);
    for gone in ["zelda", "amy@", "oldbox"] {
        assert!(!shown.contains(gone), "{gone} in:\n{shown}");
    }
    assert!(shown.contains("h1 -> host"), "{shown}");
    assert!(
        shown.contains("  3 strings given to strip (--strip-file)\n"),
        "{shown}"
    );
    let mut c = Collector::new();
    c.learn_login(None, Some("localhost"));
    let kept = |c: Collector| c.seal().summary(false).contains("\"localhost\"");
    assert!(kept(c));
    let mut c = Collector::new();
    c.learn_login(None, Some("localhost"));
    assert!(c.learn_strip("localhost"));
    assert!(!kept(c));
}

/// A string to strip in a key file's folder, whose own name is still
/// replaced.
#[test]
fn stripped_strings_in_a_key_files_folder() {
    let mut c = Collector::new();
    c.learn_key_file("/srv/zelda/my.key");
    assert!(c.learn_strip("zelda"));
    let r = c.seal();
    let out = r.text("--key-file x=/srv/zelda/my.key");
    assert_eq!(out, "--key-file x=/srv/stripped1/keyfile1.key");
    assert_eq!(r.unredact(&out), "--key-file x=/srv/zelda/my.key");
}

/// The names in a key file's folder are replaced, but not a folder that is
/// called as the file is.
#[test]
fn names_in_a_key_files_path() {
    // autorewritten
    for (path, want) in [
        ("/home/zelda/k", "/home/user1/keyfile1"),
        ("/home/zelda/key`,", "/home/user1/keyfile1"),
        ("/home/zo/.ssh/id_epona", "/home/user1/.ssh/keyfile1"),
        ("/home/zo/my.zo", "/home/user1/keyfile1"),
        ("/var/home/zelda/my.key", "/var/home/user1/keyfile1.key"),
        ("/media/zelda/a/my.key", "/media/user1/a/keyfile1.key"),
        ("/home/zelda/luks/luks", "/home/user1/luks/keyfile1"),
        ("/etc/luks/luks", "/etc/luks/keyfile1"),
    ] {
        let mut c = Collector::new();
        c.learn_key_file(path);
        c.learn_text(path);
        let r = c.seal();
        let out = r.text(&format!("'{path}'"));
        assert_eq!(out, format!("'{want}'"));
        assert_eq!(r.unredact(&out), format!("'{path}'"));
        assert!(r.summary(true).contains(&format!("{path} -> {want}")));
    }
}

/// A key file's ending goes when it is a name learned anywhere, in any case,
/// or holds a string to strip.
#[test]
fn a_name_as_a_key_files_ending() {
    // autorewritten
    for (path, want) in [
        ("/root/key.ada", "/root/keyfile1"),
        ("/root/key.ADA", "/root/keyfile1"),
        ("/root/luks.oak", "/root/keyfile1"),
        ("/root/key.xabc", "/root/keyfile1"),
        ("/root/ada.key", "/root/keyfile1.key"),
        ("/root/ada.bin", "/root/keyfile1.bin"),
        ("/root/ada.pem", "/root/keyfile1.pem"),
    ] {
        let mut c = Collector::new();
        c.learn_key_file(path);
        c.learn_text("/home/ada/x");
        c.learn_login(None, Some("oak"));
        assert!(c.learn_strip("abc"));
        assert_eq!(c.seal().text(path), want, "{path}");
    }
}

/// The home that ZFS's `file://` key is in, which nothing else names.
#[test]
fn a_dumps_keylocation_in_a_home() {
    // autorewritten
    for (path, want) in [
        ("/home/zelda/a.key", "/home/user1/keyfile1.key"),
        ("/media/zelda/a/a.key", "/media/user1/a/keyfile1.key"),
    ] {
        for form in [
            r#"{"keylocation": "file://PATH"}"#,
            r#"{"keylocation": {"value": "file://PATH"}}"#,
        ] {
            let dump = |path| parse(&form.replace("PATH", path)).unwrap();
            assert_eq!(redact(&dump(path)).0, dump(want));
        }
    }
}

/// In a blob a key file has its own pseudonym too: beside one whose name
/// differs in case alone, and one that is a password file as well.
#[test]
fn key_files_in_blobs() {
    // autorewritten
    let mut c = Collector::new();
    c.learn_secret("/home/zelda/password");
    for file in ["long-name", "LONG-NAME", "password"] {
        c.learn_key_file(&format!("/home/zelda/{file}"));
    }
    c.learn_text("/home/zelda/");
    let r = c.seal();
    for (file, text, blob) in [
        ("long-name", "/home/user1/keyfile1", "/home/user1/keyfile1x"),
        ("LONG-NAME", "/home/user1/keyfile2", "/home/user1/keyfile2x"),
        ("password", "REDACTED1", "redacted1xxxxxxxxxxx"),
    ] {
        let path = format!("/home/zelda/{file}");
        let dump = |s: &str| {
            let hex = crate::bytes::hex(s.as_bytes());
            parse(&format!(r#"{{"x_hex": "{hex}"}}"#)).unwrap()
        };
        assert_eq!(r.text(&path), text);
        assert_eq!(r.value(&dump(&path)), dump(blob));
    }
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
    let t = r.text("hint: Mittens the cat; in the atticroom; Grandma's attic; host alice-laptop\n");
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
            | Kind::Address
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
        link_serials("/dev/disk/by-id/nvme-Samsung_SSD_970_EVO_Plus_1TB_S4EWNX0N123456_1-part2"),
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

/// Load's text of the original dump, with the names that `text` leaves as
/// words (a short label, a serial and a hostname that the dump uses as words)
/// replaced where the redacted dump's text hasn't the word, or where load says
/// what it is.
#[test]
fn text_beside_the_redacted_dumps() {
    let v = parse(
        r#"{"host": {"hostname": "size"}, "storage": {"disks": [{"name": "sda", "serial": "disks", "size": 1,
            "content": {"type": "ext4", "label": "abc"}}]}}"#,
    )
    .unwrap();
    let (_, r) = redact(&v);
    let made = |host: &str, serial: &str, label: &str| {
        format!("# Source: {host}, debian\n2 disks of one size: sda (1 GiB, serial {serial}), {label}, {label}d\n")
    };
    let name = |k: Kind| r.entries.iter().find(|e| e.kind == k).unwrap().pseudonym.clone();
    let (h, s, l) = (name(Kind::Hostname), name(Kind::Serial), name(Kind::Label));
    let said = made("size", "disks", "abc");
    assert!(r.text(&said).contains("abc"), "{}", r.text(&said));
    assert_eq!(
        r.text_beside(&said, &made(&h, &s, &l)),
        made(&h, &s, &l).replace(&format!("{l}d"), "abcd")
    );
}
