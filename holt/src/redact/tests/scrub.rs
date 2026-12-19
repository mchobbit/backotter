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

/// A bug report's scrubber (audit r2bugreport-3): the keys password,
/// password2, pass, pass2 and secret, by today's word-start rule; in a
/// mount's options field a value runs to its `,` (not `,,`) or white
/// space, quotes and backslashes and all.  load's own scrubber keeps its
/// one key.
#[test]
fn report_passwords_are_scrubbed() {
    use crate::redact::scrub::{Values, scrub_report_passwords};
    let m = PASSWORD_MARK;
    for (from, to) in [
        ("pass=x1 y", format!("pass={m} y")),
        ("PASS2 = x1", format!("PASS2 = {m}")),
        ("password2=x1\n", format!("password2={m}\n")),
        ("ceph secret=AQB== ok", format!("ceph secret={m} ok")),
        ("--pass=x1", format!("--pass={m}")),
        ("client_secret=x1", format!("client_secret={m}")),
        ("password=\"my pass\"", format!("password=\"{m}\"")),
    ] {
        assert_eq!(scrub_report_passwords(from, Values::Text), to, "{from}");
        assert_eq!(scrub_report_passwords(&to, Values::Text), to, "{to}: again");
    }
    for same in [
        "bypass=1",
        "passwd=x",
        "secrets=x",
        "--wipe-secret=/k",
        "/etc/pass=x",
        "a.secret=x",
        "passno 2",
        "pass",
    ] {
        assert!(
            matches!(
                scrub_report_passwords(same, Values::Text),
                std::borrow::Cow::Borrowed(_)
            ),
            "{same}"
        );
    }
    for (from, to) in [
        (
            "username=u,password=Ab'cd,uid=1",
            format!("username=u,password={m},uid=1"),
        ),
        (r"pass=Cd\ef,uid=1", format!("pass={m},uid=1")),
        ("secret=a,,b,noatime", format!("secret={m},noatime")),
        (
            "password2=\"x y\",uid=1",
            format!("password2={m} y\",uid=1"),
        ),
        ("pass2=x", format!("pass2={m}")),
    ] {
        assert_eq!(
            scrub_report_passwords(from, Values::MountOptions),
            to,
            "{from}"
        );
        assert_eq!(
            scrub_report_passwords(&to, Values::MountOptions),
            to,
            "{to}: again"
        );
    }
    // load's output and log: password= alone, as before.
    for same in ["pass=x1", "secret=x1", "password2=x1"] {
        assert_eq!(scrub_passwords(same), same);
    }
}

/// A mount's line in a bug report's text: a network mount's options
/// fields (fstab's, /proc/mounts', mountinfo's two, mount(8)'s) become
/// `<mount-options>`, its type, source and mount point kept; another
/// mount's are scrubbed as mount options; other lines stay.
#[test]
fn mount_lines_are_scrubbed() {
    use crate::redact::scrub::{is_network_mount, scrub_mount_lines};
    let o = MOUNT_OPTIONS_MARK;
    let p = PASSWORD_MARK;
    for (from, to) in [
        (
            "//nas/s /mnt/a cifs username=u,password=x,uid=1 0 0\n".to_string(),
            format!("//nas/s /mnt/a cifs {o} 0 0\n"),
        ),
        (
            "//nas/s\t/mnt/a  smb3\tcredentials=/etc/c\n".into(),
            format!("//nas/s\t/mnt/a  smb3\t{o}\n"),
        ),
        (
            "# //nas/s /mnt/a cifs pass=x 0 0\n".into(),
            format!("# //nas/s /mnt/a cifs {o} 0 0\n"),
        ),
        (
            "u@h:/ /mnt/s fuse.sshfs IdentityFile=/k,allow_other 0 0".into(),
            format!("u@h:/ /mnt/s fuse.sshfs {o} 0 0"),
        ),
        (
            "sshfs#u@h:/ /mnt/s fuse IdentityFile=/k 0 0".into(),
            format!("sshfs#u@h:/ /mnt/s fuse {o} 0 0"),
        ),
        (
            "mon1:/ /mnt/c ceph name=a,secretfile=/etc/ceph/k 0 2".into(),
            format!("mon1:/ /mnt/c ceph {o} 0 2"),
        ),
        (
            "36 1 0:40 / /mnt/c rw,relatime shared:5 - ceph mon1:/ rw,name=a,secret=<hidden>\n"
                .into(),
            format!("36 1 0:40 / /mnt/c {o} shared:5 - ceph mon1:/ {o}\n"),
        ),
        (
            "//nas/s on /mnt/a type cifs (rw,username=u,password=x)".into(),
            format!("//nas/s on /mnt/a type cifs {o}"),
        ),
        (
            "/dev/vda1 / ext4 rw,pass=Ab'c,errors=remount-ro 0 1\nnext pass=x'y\n".into(),
            format!("/dev/vda1 / ext4 rw,pass={p},errors=remount-ro 0 1\nnext pass=x'y\n"),
        ),
    ] {
        assert_eq!(scrub_mount_lines(&from), to, "{from}");
        assert_eq!(scrub_mount_lines(&to), to, "{to}: again");
    }
    for same in [
        "UUID=1 / ext4 defaults 0 1\n",
        "//nas/s /mnt/a cifs defaults 0 0 extra\n",
        "mount -t cifs -o password=x //nas/s /mnt\n",
        "fstab's /mnt/a (cifs) isn't on the layout's disks; not mounted\n",
        "/dev/vda2 /home nfs4 rw,sec=krb5 0 0\n",
    ] {
        assert!(
            matches!(scrub_mount_lines(same), std::borrow::Cow::Borrowed(_)),
            "{same}"
        );
    }
    for (t, src, net) in [
        ("cifs", "//n/s", true),
        ("SMB3", "//n/s", true),
        ("smbfs", "//n/s", true),
        ("ceph", "m:/", true),
        ("fuse.ceph-fuse", "ceph-fuse", true),
        ("davfs", "https://h/d", true),
        ("fuse.sshfs", "u@h:/", true),
        ("fuse", "sshfs#u@h:/", true),
        ("fuse", "/dev/fuse", false),
        ("nfs4", "h:/e", false),
        ("ext4", "/dev/vda1", false),
        ("fuse.rclone", "r:", false),
    ] {
        assert_eq!(is_network_mount(t, src), net, "{t} {src}");
    }
    // A dump's mounts: a network one's options fields are left out whole,
    // another's scrubbed as mount options (to its `,`), anything else as
    // before; --no-redact or not.
    let d = parse(r#"{"os": {"id": "debian"}, "storage": {
        "mounts": [{"target": "/mnt/a", "source": "//nas/s", "fstype": "cifs", "options": "rw", "super_options": "rw,password=x"},
                   {"target": "/", "source": "/dev/vda1", "fstype": "ext4", "options": "rw", "super_options": "rw,secret=a'b,errors=remount-ro"}],
        "fstab": [{"spec": "mon1:/", "file": "/mnt/c", "type": "ceph", "options": "name=a,secret=AQB==", "freq": 0, "passno": 0},
                  {"spec": "/dev/vda2", "file": "/srv", "type": "ext4", "options": "pass=a\\b,noatime", "freq": 0, "passno": 2}],
        "crypttab": {"entries": [{"name": "c", "type": "target", "options": "luks,discard"}]}},
        "boot": {"lilo": {"options": ["password=my pass phrase"]}}}"#).unwrap();
    for r in [redact(&d).1, Collector::new().seal()] {
        let c = r.value(&d).compact();
        for want in [
            format!(r#""fstype":"cifs","options":"{o}","super_options":"{o}""#),
            format!(r#""super_options":"rw,secret={p},errors=remount-ro""#),
            format!(r#""type":"ceph","options":"{o}""#),
            format!(r#""options":"pass={p},noatime""#),
            r#""options":"luks,discard""#.to_string(),
            format!(r#""options":["password={p}"]"#),
            r#""spec":"mon1:/","file":"/mnt/c""#.to_string(),
        ] {
            assert!(c.contains(&want), "{want}\n{c}");
        }
        for gone in ["AQB", "a'b", "a\\\\b", "pass phrase", "password=x"] {
            assert!(!c.contains(gone), "{gone}\n{c}");
        }
    }
}
