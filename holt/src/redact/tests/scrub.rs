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
            format!("//nas/s /mnt cifs {MOUNT_OPTIONS_MARK} 0 0"),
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

/// The keys (audit r2bugreport-3, P-7): password, password2, passphrase,
/// passwd, pass, pass2 and secret, by today's word-start rule; in a
/// mount's options field a value runs to its `,` (not `,,`) or white
/// space, quotes and backslashes and all.  load's scrubber is the report's.
#[test]
fn report_passwords_are_scrubbed() {
    use crate::redact::scrub::{Values, scrub_keys as scrub_report_passwords};
    let m = PASSWORD_MARK;
    for (from, to) in [
        ("pass=x1 y", format!("pass={m} y")),
        ("PASS2 = x1", format!("PASS2 = {m}")),
        ("password2=x1\n", format!("password2={m}\n")),
        ("ceph secret=AQB== ok", format!("ceph secret={m} ok")),
        ("--pass=x1", format!("--pass={m}")),
        ("client_secret=x1", format!("client_secret={m}")),
        ("password=\"my pass\"", format!("password=\"{m}\"")),
        ("passwd=x", format!("passwd={m}")),
        ("passphrase_passwd=x", format!("passphrase_passwd={m}")),
    ] {
        assert_eq!(scrub_report_passwords(from, Values::Text), to, "{from}");
        assert_eq!(scrub_report_passwords(&to, Values::Text), to, "{to}: again");
    }
    for same in [
        "bypass=1",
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
    // load's output and log: the same keys now (audit P-7).
    for key in ["pass", "secret", "password2", "passwd"] {
        assert_eq!(scrub_passwords(&format!("{key}=x1")), format!("{key}={m}"));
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
        ("fuse.curlftpfs", "curlftpfs#ftp://h/", true),
        ("fuse", "curlftpfs#ftp://h/", true),
        ("ncpfs", "srv/u", true),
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
    // A redacted one names the servers by pseudonyms.
    for (r, nas, mon) in [
        (redact(&d).1, "//host1/s", "host2:/"),
        (Collector::new().seal(), "//nas/s", "mon1:/"),
    ] {
        let c = r.value(&d).compact();
        for want in [
            format!(r#""fstype":"cifs","options":"{o}","super_options":"{o}""#),
            format!(r#""super_options":"rw,secret={p},errors=remount-ro""#),
            format!(r#""type":"ceph","options":"{o}""#),
            format!(r#""options":"pass={p},noatime""#),
            r#""options":"luks,discard""#.to_string(),
            format!(r#""options":["password={p}"]"#),
            format!(r#""spec":"{mon}","file":"/mnt/c""#),
            format!(r#""source":"{nas}""#),
        ] {
            assert!(c.contains(&want), "{want}\n{c}");
        }
        for gone in ["AQB", "a'b", "a\\\\b", "pass phrase", "password=x"] {
            assert!(!c.contains(gone), "{gone}\n{c}");
        }
    }
}

/// Audit P-7: a mount command's `-o`, an fstab line with a comment after
/// it, findmnt with more columns, curlftpfs's source; a command or a line
/// that only looks like an fstab one stays.
#[test]
fn more_mount_lines_are_scrubbed() {
    use crate::redact::scrub::scrub_mount_lines;
    let o = MOUNT_OPTIONS_MARK;
    for (from, to) in [
        (
            "mount -t cifs -o password=x //nas/s /mnt\n".to_string(),
            format!("mount -t cifs -o {o} //nas/s /mnt\n"),
        ),
        (
            "//nas/s /mnt/a cifs username=u,pass=x 0 0 # the NAS\n".into(),
            format!("//nas/s /mnt/a cifs {o} 0 0 # the NAS\n"),
        ),
        (
            "/mnt/a //nas/s cifs rw,relatime,username=u,password=x shared:5\n".into(),
            format!("/mnt/a //nas/s cifs {o} shared:5\n"),
        ),
        (
            "curlftpfs#ftp://h/ /mnt/f fuse user=bob:pw1,allow_other 0 0\n".into(),
            format!("curlftpfs#ftp://h/ /mnt/f fuse {o} 0 0\n"),
        ),
    ] {
        assert_eq!(scrub_mount_lines(&from), to, "{from}");
        assert_eq!(scrub_mount_lines(&to), to, "{to}: again");
    }
    for same in [
        "mount -t cifs //nas/s\n",
        "mkfs.ext4 -E stride=1,stripe=2 /dev/sdq2\n",
    ] {
        assert!(
            matches!(scrub_mount_lines(same), std::borrow::Cow::Borrowed(_)),
            "{same}"
        );
    }
}

/// Audit P-7: a secret in every form it takes in a log or a report, by
/// the one scrubber load and report-bug share (`scrub_passwords`, and an
/// empty Redactor's text, which is what `--no-redact` leaves): `KEY=VALUE`
/// (a quote inside the value, a list of options), quoted, `KEY: VALUE`, a
/// URL's user info.
#[test]
fn secrets_in_every_form_are_scrubbed() {
    let m = PASSWORD_MARK;
    for (from, to) in [
        // KEY=VALUE
        ("pass=hunter2 ok".to_string(), format!("pass={m} ok")),
        ("Secret = AQB== ok".into(), format!("Secret = {m} ok")),
        ("passwd=x1".into(), format!("passwd={m}")),
        (
            "ecryptfs_passphrase_passwd=x1".into(),
            format!("ecryptfs_passphrase_passwd={m}"),
        ),
        ("--passphrase=x1 y".into(), format!("--passphrase={m} y")),
        ("password=Ab'cd ef".into(), format!("password={m} ef")),
        (
            "uid=1000,password=Ab'cd,gid=5".into(),
            format!("uid=1000,password={m},gid=5"),
        ),
        (
            "Options=username=x,password=y,uid=1000".into(),
            format!("Options=username=x,password={m},uid=1000"),
        ),
        // quoted
        ("password='my pass' x".into(), format!("password='{m}' x")),
        (
            "password=\"my pass\" x".into(),
            format!("password=\"{m}\" x"),
        ),
        (
            r#"{"a":"--password=x\"y z","b":1}"#.into(),
            format!(r#"{{"a":"--password={m} z","b":1}}"#),
        ),
        // a shell's quotes in its quotes, and those in a JSON string
        (
            r"x 'nas,pass='\''my, pass'\'':a' y".into(),
            format!(r"x 'nas,pass='\''{m}'\'':a' y"),
        ),
        (
            r#"{"t":"x 'pass='\\''my \"pass\" '\\'':a' y"}"#.into(),
            format!(r#"{{"t":"x 'pass='\\''{m}'\\'':a' y"}}"#),
        ),
        // KEY: VALUE
        ("password: hunter2\n".into(), format!("password: {m}\n")),
        (
            "  - secret: 'a b'\nnext: 1\n".into(),
            format!("  - secret: '{m}'\nnext: 1\n"),
        ),
        (
            "Passphrase: two words  \r\n".into(),
            format!("Passphrase: {m}  \r\n"),
        ),
        (
            r#"{"user":"u","password":"p w","n":1}"#.into(),
            format!(r#"{{"user":"u","password":"{m}","n":1}}"#),
        ),
        (
            r#"{"t":"{\"secret\": \"s1\"}"}"#.into(),
            format!(r#"{{"t":"{{\"secret\": \"{m}\"}}"}}"#),
        ),
        // a URL's user info
        (
            "davfs https://alice:pw1@dav.example/d /mnt".into(),
            "davfs https://alice:REDACTED@dav.example/d /mnt".into(),
        ),
        (
            "smb://bob:s3@nas/share".into(),
            "smb://bob:REDACTED@nas/share".into(),
        ),
    ] {
        hidden_alike(&from, &to);
    }
}

/// FROM is TO by load's scrubber, by an empty Redactor's (report-bug's
/// with nothing to redact), and again.
fn hidden_alike(from: &str, to: &str) {
    assert_eq!(scrub_passwords(from), to, "{from}");
    assert_eq!(scrub_passwords(to), to, "{to}: again");
    assert_eq!(
        Collector::new().seal().text(from),
        to,
        "{from}: the report's"
    );
}

/// Audit P-7: a command line's secrets: `--KEY VALUE` (an argument list's
/// too), `mount -o` and its kin, a user name's password in a list of
/// options.
#[test]
fn command_line_secrets_are_scrubbed() {
    let m = PASSWORD_MARK;
    let o = MOUNT_OPTIONS_MARK;
    for (from, to) in [
        (
            "gpg --passphrase hunter2 --batch".to_string(),
            format!("gpg --passphrase {m} --batch"),
        ),
        (
            "x --password 'a b' y".into(),
            format!("x --password '{m}' y"),
        ),
        (
            r#"["tool", "--secret", "s1"]"#.into(),
            format!(r#"["tool", "--secret", "{m}"]"#),
        ),
        (
            r#"["tool","--password","s1"]"#.into(),
            format!(r#"["tool","--password","{m}"]"#),
        ),
        (
            "mount -t cifs -o username=u,password=Ab'cd //nas/s /mnt".into(),
            format!("mount -t cifs -o {o} //nas/s /mnt"),
        ),
        (
            "mount.cifs //nas/s /mnt -o user=u%pw,uid=1".into(),
            format!("mount.cifs //nas/s /mnt -o {o}"),
        ),
        (
            "mount //nas/s /mnt -o pass=x".into(),
            format!("mount //nas/s /mnt -o {o}"),
        ),
        (
            "mount -o pass=x,ro /dev/vda1 /mnt".into(),
            format!("mount -o pass={m},ro /dev/vda1 /mnt"),
        ),
        (
            "sh -c 'mount -t ext4 -o secret=a'\\''b,noatime /dev/x /m'".into(),
            format!("sh -c 'mount -t ext4 -o secret={m},noatime /dev/x /m'"),
        ),
        (
            "sshfs u@h:/ /mnt -o password_stdin,IdentityFile=/k".into(),
            format!("sshfs u@h:/ /mnt -o {o}"),
        ),
        // a user name's password, in a list of options
        (
            "-o username=bob%pw1,uid=1".into(),
            format!("-o username=bob%{m},uid=1"),
        ),
        (
            "user=bob:pw1,allow_other".into(),
            format!("user=bob:{m},allow_other"),
        ),
    ] {
        hidden_alike(&from, &to);
    }
}

/// What isn't a secret stays, byte for byte: words and paths that hold a
/// key, a prompt, a long option that takes a file, a user name alone, a
/// mount command's options without one, URLs without a password.
#[test]
fn useful_text_is_not_hidden() {
    for same in [
        "bypass=1",
        "secrets=x",
        "--wipe-secret=/k",
        "/etc/pass=x",
        "/etc/passwd: no such file",
        "[WARN] restore etc/passwd: chmod failed.",
        "passwd: password updated successfully",
        "passno 2",
        "the password is wrong; enter it again",
        "printf 'Passphrase: ' >/dev/tty",
        "GELI passphrase for the new vtbd0p3: ",
        "cryptsetup open --test-passphrase --key-file=/k /dev/sdq2",
        "--password-file /run/k/1",
        r#"["--password-file","/run/k/1"]"#,
        "\"password_needed\": true",
        "username=alice,uid=1000",
        "User=%i",
        "user=root:root",
        "mount -o subvol=@,compress=zstd /dev/sdq2 /mnt/bko-target",
        "mount -t cifs //nas/s",
        "UUID=1 / ext4 defaults,user_xattr 0 1",
        "36 25 0:32 / / rw,relatime shared:1 - ext4 /dev/vda1 rw,errors=remount-ro",
        "https://plain.example/x and ftp://u@h/",
        "fstab's /mnt/a (cifs) isn't on the layout's disks; not mounted",
    ] {
        assert!(
            matches!(scrub_passwords(same), std::borrow::Cow::Borrowed(_)),
            "{same}: {}",
            scrub_passwords(same)
        );
    }
}

/// load's --json documents (`scrub_value`): a heredoc's network mount line
/// inside a string, a mount object's options, a member named by a key, an
/// argument's URL; the rest, and the document's shape, stay.
#[test]
fn json_documents_are_scrubbed() {
    use crate::redact::scrub_value;
    let o = MOUNT_OPTIONS_MARK;
    let m = PASSWORD_MARK;
    let v = parse(r#"{"stages":[{"text":"cat > /mnt/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs username=u,password=pw1,uid=1 0 0\nUUID=1 / ext4 defaults 0 1\nEOF\n"}],
        "fstab":[{"spec":"//nas/s","file":"/mnt/a","type":"cifs","options":"username=u,pass=pw2"}],
        "mounts":[{"source":"/dev/x","fstype":"ext4","options":"rw,secret=pw3,noatime"}],
        "auth":{"password":"pw4","secret":""},
        "args":["--key-file","root=/k/0","--repo","rest:https://me:pw5@nas/r","pass=pw6 x"]}"#).unwrap();
    let s = scrub_value(&v);
    let c = s.compact();
    for want in [
        format!(r"//nas/s /mnt/a cifs {o} 0 0\nUUID=1 / ext4 defaults 0 1\nEOF\n"),
        format!(r#""type":"cifs","options":"{o}""#),
        format!(r#""options":"rw,secret={m},noatime""#),
        format!(r#""password":"{m}","secret":"""#),
        r#""root=/k/0""#.to_string(),
        "rest:https://me:REDACTED@nas/r".to_string(),
        format!(r#""pass={m}""#),
    ] {
        assert!(c.contains(&want), "{want}\n{c}");
    }
    for gone in ["pw1", "pw2", "pw3", "pw4", "pw5", "pw6"] {
        assert!(!c.contains(gone), "{gone}\n{c}");
    }
    assert_eq!(scrub_value(&s), s);
    // A document with nothing to hide is the same document.
    let d = dump();
    assert_eq!(scrub_value(&d), d);
}

/// A network root's password on a kernel command line and curlftpfs's in
/// fstab, --no-redact or not.
#[test]
fn passwords_that_are_no_urls() {
    for (s, want) in [
        (
            "ro rd.iscsi.username=u rd.iscsi.password=s3cret rd.iscsi.in.password=s3cret2 quiet",
            "ro rd.iscsi.username=u rd.iscsi.password=<password> rd.iscsi.in.password=<password> quiet",
        ),
        (
            "netroot=iscsi:u:s3:cret@203.0.113.5::3260::iqn.x quiet",
            "netroot=iscsi:u:<password>@203.0.113.5::3260::iqn.x quiet",
        ),
        (
            "netroot=\"iscsi:u:s3cret@203.0.113.5::3260::iqn.x\" quiet",
            "netroot=\"iscsi:u:<password>@203.0.113.5::3260::iqn.x\" quiet",
        ),
        (
            "root=cifs://nas/s cifsuser=u cifspass=s3cret xcifspass=1",
            "root=cifs://nas/s cifsuser=u cifspass=<password> xcifspass=1",
        ),
        (
            "curlftpfs#u:s3c@ret@ftp.example.org /mnt/f fuse rw,user 0 0",
            "curlftpfs#u:<password>@ftp.example.org /mnt/f fuse <mount-options> 0 0",
        ),
        (
            "curlftpfs#u:it's3cret@nas/pub /mnt/f",
            "curlftpfs#u:<password>@nas/pub /mnt/f",
        ),
        (
            "root='iscsi:u:s3://cret@203.0.113.5::3260::iqn.x' quiet",
            "root='iscsi:u:<password>@203.0.113.5::3260::iqn.x' quiet",
        ),
        (
            "curlftpfs#ftp.example.org:2121/pub/amy@home /mnt/f",
            "curlftpfs#ftp.example.org:2121/pub/amy@home /mnt/f",
        ),
        (
            "sshfs#u@nas:photos@2024 and curlftpfs#nas:/x",
            "sshfs#u@nas:photos@2024 and curlftpfs#nas:/x",
        ),
        (
            "root=iscsi:203.0.113.5::3260::iqn.x module.pass=1",
            "root=iscsi:203.0.113.5::3260::iqn.x module.pass=1",
        ),
    ] {
        let once = scrub_passwords(s);
        assert_eq!(once, want);
        assert_eq!(scrub_passwords(&once), want, "a second pass");
        assert_eq!(Collector::new().seal().text(s), want);
    }
}
