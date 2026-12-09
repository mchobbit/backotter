use super::*;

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

/// GNOME OS: its slots' versioned GPT names are kept, and a systemd
/// recovery key (eight groups of eight modhex letters, as
/// systemd-cryptenroll --recovery-key prints it) never gets through.
#[test]
fn gnome_os_slot_labels_and_modhex_keys() {
    let key = "fjbkuilc-vutjlrhk-ndgfkdin-ehetvvvb-jlhnbgkl-gbdrjnvd-eiucgjif-rkijrdbt";
    let d = parse(&format!(
        r#"{{"os": {{"id": "org.gnome.os"}}, "storage": {{"disks": [{{"name": "vda", "partitions": [{{"name": "vda2", "partlabel": "gnomeos_usr_v_51.1-66"}}, {{"name": "vda3", "partlabel": "gnomeos_usr_51.1-66"}}, {{"name": "vda4", "partlabel": "gnomeos_usr_v_empty"}}, {{"name": "vda5", "partlabel": "gnomeos_usr_empty"}}, {{"name": "vda6", "partlabel": "_empty"}}, {{"name": "vda7", "partlabel": "root"}}]}}]}}, "note": "typed {key} at the prompt"}}"#
    ))
    .unwrap();
    let (r, _) = redact(&d);
    let c = r.compact();
    for l in [
        "gnomeos_usr_v_51.1-66",
        "gnomeos_usr_51.1-66",
        "gnomeos_usr_v_empty",
        "gnomeos_usr_empty",
        "\"_empty\"",
    ] {
        assert!(c.contains(l), "{l}: {c}");
    }
    assert!(
        !c.contains(key) && c.contains("typed <recovery-key> at the prompt"),
        "{c}"
    );
    assert_eq!(scrub_recovery_keys(&format!("{key}\n")), "<recovery-key>\n");
    // Not a key: a letter outside modhex, seven groups, a group of seven.
    for not in [
        "fjbkuilc-vutjlrhk-ndgfkdin-ehetvvvb-jlhnbgkl-gbdrjnvd-eiucgjif-rkijrdba",
        "fjbkuilc-vutjlrhk-ndgfkdin-ehetvvvb-jlhnbgkl-gbdrjnvd-eiucgjif",
        "fjbkuil-vutjlrhk-ndgfkdin-ehetvvvb-jlhnbgkl-gbdrjnvd-eiucgjif-rkijrdbt",
    ] {
        assert_eq!(scrub_recovery_keys(not), not);
    }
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
