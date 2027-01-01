use super::*;
use crate::redact::scrub::{
    Values, contains_word, is_network_mount, scrub_keys, scrub_mount_lines, scrub_secrets_as,
};
use std::borrow::Cow;

/// How a row of these tables marks what is hidden in it, and what is there
/// afterwards: `pass=«x1» y` is `pass=x1 y`, and `pass=<password> y`
/// scrubbed.  A row without a mark stays as it is.
const HIDDEN: [(char, char, &str); 3] = [
    ('«', '»', "<password>"),
    ('‹', '›', "<mount-options>"),
    ('⟦', '⟧', "REDACTED"),
];

/// ROW's text, and that text scrubbed.
fn from_to(row: &str) -> (String, String) {
    // autorewritten
    let (mut from, mut to) = (row.to_string(), row.to_string());
    for (open, close, mark) in HIDDEN {
        from = from.replace([open, close], "");
        while let Some((before, rest)) = to.split_once(open) {
            let (_, after) = rest.split_once(close).unwrap();
            to = format!("{before}{mark}{after}");
        }
    }
    (from, to)
}

/// RULE hides what each of ROWS marks and no more, borrows a text it leaves
/// alone, and changes nothing in a second pass.
fn hides(rule: impl Fn(&str) -> Cow<'_, str>, rows: &[&str]) {
    for row in rows {
        let (from, to) = from_to(row);
        let got = rule(&from);
        assert_eq!(got, to, "{row}");
        assert_eq!(matches!(got, Cow::Borrowed(_)), from == to, "{row}: a copy");
        assert_eq!(rule(&to), to, "{row}: again");
    }
}

/// `hides` for free text: load's scrubber, and the report's with nothing to
/// redact (an empty Redactor, which is what `--no-redact` leaves).
fn text_hides(rows: &[&str]) {
    // autorewritten
    hides(scrub_passwords, rows);
    let report = Collector::new().seal();
    hides(
        |s| {
            let text = report.text(s);
            if text == s { s.into() } else { text.into() }
        },
        rows,
    );
}

/// `hides` for the rule for mounts' lines alone.
fn mount_lines_hide(rows: &[&str]) {
    hides(scrub_mount_lines, rows);
}

const CORE_KEY: &str = "12345-00001-65535-00256-54321-00000-11111-22222";
const MODHEX_KEY: &str = "fjbkuilc-vutjlrhk-ndgfkdin-ehetvvvb-jlhnbgkl-gbdrjnvd-eiucgjif-rkijrdbt";

#[test]
fn marks() {
    assert_eq!(RECOVERY_KEY_MARK, "<recovery-key>");
    assert_eq!(PASSWORD_MARK, HIDDEN[0].2);
    assert_eq!(MOUNT_OPTIONS_MARK, HIDDEN[1].2);
}

/// Ubuntu Core's keys and systemd's (as systemd-cryptenroll --recovery-key
/// prints them), wherever they are; one with any byte wrong is none.
#[test]
fn recovery_keys() {
    // autorewritten
    for key in [CORE_KEY, MODHEX_KEY] {
        for text in ["KEY\n", "a KEYb KEY", "éKEYKEYé", "-KEY-22222"] {
            let scrubbed = text.replace("KEY", RECOVERY_KEY_MARK);
            assert_eq!(scrub_recovery_keys(&text.replace("KEY", key)), scrubbed);
            assert_eq!(scrub_recovery_keys(&scrubbed), scrubbed);
        }
        let seven_groups = key.rsplit_once('-').unwrap().0.to_string();
        let mut not = vec![seven_groups, key.replace('-', " ")];
        for i in 0..key.len() {
            for wrong in ["a", "-", "é", ""] {
                let damaged = format!("{}{wrong}{}", &key[..i], &key[i + 1..]);
                if damaged != key {
                    not.push(damaged);
                }
            }
        }
        for s in not {
            let got = scrub_recovery_keys(&s);
            assert!(matches!(got, Cow::Borrowed(b) if b == s), "{s}: {got}");
        }
    }
    // Every digit, and every letter of modhex, no other.
    for c in ' '..='~' {
        for (key, group, of_the_key) in [
            (CORE_KEY, "12345", c.is_ascii_digit()),
            (MODHEX_KEY, "fjbkuilc", "cbdefghijklnrtuv".contains(c)),
        ] {
            let text = key.replacen(group, &c.to_string().repeat(group.len()), 1);
            assert_eq!(scrub_recovery_keys(&text) != text, of_the_key, "{text}");
        }
    }
}

/// Ubuntu Core's labels and GNOME OS's slots' versioned GPT names are kept;
/// a recovery key never gets through, whatever else is redacted
/// (docs/design/ubuntu-core.md, docs/design/gnome-os.md).
#[test]
fn slot_labels_stay_beside_recovery_keys() {
    // autorewritten
    let gnome = "gnomeos_usr_v_51.1-66 gnomeos_usr_51.1-66 gnomeos_usr_v_empty gnomeos_usr_empty _empty root";
    let core = "ubuntu-seed ubuntu-data ubuntu-data-enc";
    for (os, key, labels) in [
        ("ubuntu-core", CORE_KEY, core),
        ("org.gnome.os", MODHEX_KEY, gnome),
    ] {
        let partition =
            |l| format!(r#"{{"name":"vda1","partlabel":"{l}","content":{{"label":"{l}"}}}}"#);
        let partitions: Vec<String> = labels.split(' ').map(partition).collect();
        let dump = |note: &str| {
            let partitions = partitions.join(",");
            let disks = format!(r#"[{{"name":"vda","partitions":[{partitions}]}}]"#);
            parse(&format!(r#"{{"os":{{"id":"{os}"}},"storage":{{"disks":{disks}}},"note":"typed {note} at the prompt"}}"#)).unwrap()
        };
        let (redacted, _) = redact(&dump(key));
        assert_eq!(redacted.compact(), dump(RECOVERY_KEY_MARK).compact());
    }
}

#[test]
fn words() {
    // autorewritten
    for hay in ["a", "ab ba a", "-a-", "éa_"] {
        assert!(contains_word(hay, "a"), "{hay}");
    }
    for hay in ["", "ab", "ba", "1a a1", "A"] {
        assert!(!contains_word(hay, "a"), "{hay}");
    }
    // One match over another; no word, or a longer one.
    assert!(contains_word("a---", "--") && !contains_word("a--b", "--"));
    assert!(!contains_word("a", "") && !contains_word("", "") && !contains_word("a", "ab"));
}

/// `KEY=VALUE` in free text, by every key (audits r2bugreport-3, P-7;
/// `RustAudit1` HD1-01), and where a value ends.
#[test]
fn key_equals_value() {
    // autorewritten
    for key in "password2 password passphrase passwd pass2 pass secret".split(' ') {
        text_hides(&[
            &format!("{key}=«x1» y"),
            &format!("--{}=«x1»\ny", key.to_uppercase()),
            &format!("{key}s=x {key}3=x {key}-file=/k {key}"),
        ]);
    }
    text_hides(&[
        "  password = «s3cret» # x\n",
        "Secret\t \t=\t «AQB==»\tok",
        "RESTIC_PASSWORD=«hunter2» restic",
        "ecryptfs_passphrase_passwd=«x1»",
        "pass=«a» secret=«b»\npassword=«c»\r\npasswd=«é»",
        // White space is ASCII's.
        "password=«a\u{a0}b\u{b}c»\u{c}d",
        // In a list of options, to its `,`.
        "password=«a,b» c",
        "uid=1000,password=«Ab'cd»,pass=«x»,",
        "uid=1000,password=«a,,b,,»,gid=5",
        "Options=username=x,password=«y»,uid=1000",
        // Hidden already, or only like it.
        "pass=<password>pass=«x»",
        "password=«<passwor»",
        // No value.
        "password=",
        "password= \t\npassword=\nx,password=,y password\u{b}=x",
    ]);
}

/// Quotes around a value, in it and after it: lilo.conf's (and load's copy
/// of it), a shell's, a JSON string's.
#[test]
fn quoted_values() {
    // autorewritten
    text_hides(&[
        "password=\"«my secret=x phrase»\"\nimage=/v\n",
        "password=\"« x\ry»\" y",
        "password=\"«not closed»\nimage=/v",
        "password=\"«not closed»",
        "password='«my \"pass»' x",
        // No value: the quote closes a JSON string or a shell's word.
        "password=\"\"\n",
        "password='' x",
        r#"x password=\"\" y"#,
        "/etc/lilo.conf has password=\"\", whose passwords",
        r#"["x --password ="]"#,
        r#"["x password=","y z"]"#,
        r#"{"x password=":"y z"}"#,
        r#"{"a":{"b":"x password="}}"#,
        "\"x password=\"",
        "x 'password='\ty 'z",
        "'password='\n'z'",
        "password='x\ny'",
        // Inside a JSON string.
        r#"{"text":"EOF'\npassword=\"«my "pass»\"\nimage=\"/v\"\n"}"#,
        r#"x password=\"«not closed\»"#,
        // A JSON string that is the item: its value is all the rest of it.
        r#"{"options":["password=«my pass phrase»","boot=/dev/vda"]}"#,
        r#"{"options":["password=«a\"b c»","x"]}"#,
        r#"{"options":["password=«a b\\»","x"]}"#,
        "[\"password=«a,\nb\\»",
        r#""password=«a b»","\"pass=«a b\" c»""#,
        r#"{"a":"password=","b":"c"}"#,
        // In a word, and after it.
        "password=«Ab'cd`» ef",
        r#"password=«a"'\b".c» d"#,
        r"password=«C\d\u0041»",
        "sh -c 'x --password=«hunter2»'",
        "x password=«a»\" y",
        "x password=«a»\\\"' y",
        r#"{"problems":["/etc/lilo.conf's password=«pa$$» has a quote"]}"#,
        r#"{"a":"--password=«x\"y» z","b":1}"#,
        r#"{"a":"x --password=«y»","b":1}"#,
        r"x\tpassword=«a»\nb pass=«a»\rb secret=«a»\tb",
    ]);
    for end in ",;:)]}>|&<".chars() {
        text_hides(&[
            &format!("x password=«a»'{end}b"),
            &format!("x pass=«a{end}b»"),
        ]);
    }
}

/// A key is a word of its own, or after `_`, `--`, a JSON string's `\n` and
/// the like, and dracut's and cifsroot's prefixes.
#[test]
fn where_a_key_starts() {
    // autorewritten
    let after = r"_ x_ -- x-- --- ( = é \n \t \r \\n cifs _cifs (cifs rd.iscsi. rd.iscsi.in.";
    for before in after.split(' ').chain(["", " ", "\n", "x cifs"]) {
        let row = format!("{before}password=«x» a{before}\n{before}secret=«x»");
        text_hides(&[&row]);
    }
    let inside = r"x X 0 - x- / /etc/ . a. n t r /n \x s ifs xcifs 0cifs CIFS iscsi. rd.iscsi.out. in. d.iscsi. d.iscsi.in.";
    for before in inside.split(' ') {
        text_hides(&[&format!("{before}password=x {before}secret=x")]);
    }
}

/// `--KEY VALUE`, an argument list's too.
#[test]
fn option_and_its_value() {
    // autorewritten
    text_hides(&[
        "gpg --passphrase «hunter2» --batch",
        "--PASS \t «x,y»\ty",
        "x --password '«a b»' y",
        "x --password \"«a 'b»\" y",
        "sh -c 'x --secret «y»'",
        r#"["tool", "--secret", "«s1»"]"#,
        r#"["tool","--password","«a\"b c»","x"]"#,
        // No value, another option, another word.
        "--password",
        "--password ",
        "--password \nx --password \rx --password \u{c}x",
        "--password -x --secret --y",
        "--password ' x' y",
        "--password 'x",
        "password x -password x",
        "cryptsetup open --test-passphrase --key-file=/k /dev/sdq2",
        "--password-file /run/k/1 --username bob",
        r#"["--password-file","/run/k/1"]"#,
        r#"["--password"],["x"]"#,
        r#"["--password",5,"x"]"#,
        r#"["password","x"]"#,
    ]);
}

/// `KEY: VALUE`: a line's (YAML's, a header's), a JSON member's.
#[test]
fn key_colon_value() {
    // autorewritten
    text_hides(&[
        "password: «hunter2»\n",
        "x: 1\ny:\n  - secret: '«a b»' c\nnext: 1\n",
        "#\tPassphrase \t:\t «two \"words» \t \r\nx",
        "password2: «x»\n--password: «x y»",
        "password: \"«a b»\"",
        r#"{"user":"u","password":"«p w»","n":1}"#,
        r#"{"password":"<password> pass=«x»"}"#,
        r#"{"password2" :	"«a\"b»","n":1}"#,
        r#"{"Passphrase":"«not closed»"#,
        r#"{"t":"{\"secret\": \"«s\n"1»\"}"}"#,
        r#"\"secret\":\"«not closed»"#,
        // No value, no key, or not `pass` and `passwd`.
        "password: ",
        "password: \nsecret:x\npassword; x\npassword:",
        "password: 'x",
        "my password: x",
        "x, secret: y\n> secret: y\rsecret: z",
        "pass: x\npasswd: password updated successfully",
        r#""password: x""#,
        r#"{"password":""}"#,
        r#"{"password":5,"a":["password","x"]}"#,
        r#"{"password :"x"}"#,
        r#"{\"password":"x"}"#,
        r#"{"password\":\"x"}"#,
        r#"{"pass":"x","password_needed": true}"#,
    ]);
}

/// A user name's password, mount.cifs's and curlftpfs's, in a list of
/// options only.
#[test]
fn user_and_password() {
    // autorewritten
    text_hides(&[
        "-o username=bob%«pw1»,uid=1",
        "USER=bob:«p%w:1,,2'»,allow_other",
        "uid=1,user=bob%«pw1» x",
        // No secret: no password, no list of options, no user name.
        "username=alice,uid=1000",
        "user=root:root",
        "user=root:root x,y",
        "User=%i,x",
        "user=:x,y",
        "user=bob:,x",
        "user =bob:x,y",
        "users=a:b,c superuser=a:b,c",
    ]);
}

/// The other ends of a value: a mount's options field, to its `,` or white
/// space, quotes and backslashes and all; a string that is one item, whole.
#[test]
fn values_by_mode() {
    // autorewritten
    hides(
        |s| scrub_keys(s, Values::MountOptions),
        &[
            "username=u,password=«Ab'cd»,uid=1",
            r"pass=«Cd\nef»,uid=1",
            "secret=«a,,b»,noatime",
            "secret=«a,,»,b,,",
            "pass=«\"\"»",
            "password2=«\"x» y\",uid=1",
            "pass2=«'»\nx",
            "user=root:«root»",
            "ro,username=u%«p,,q»\tx",
            "password=,uid=1",
            "noauto,user,passno=2",
        ],
    );
    hides(
        |s| scrub_keys(s, Values::Text),
        &["pass=«a» b", "user=root:root", "bypass=1"],
    );
    hides(
        |s| scrub_secrets_as(s, Values::Whole),
        &[
            "password=«my pass phrase»",
            "PASSWORD = «\"x\ny\" z»",
            " password=«my» pass phrase",
            "https://u:⟦p⟧@h secret=«a» b",
            "//nas/s /mnt cifs ‹pass=x› 0 0",
            "password=",
            "user=root:root",
        ],
    );
}

/// The logins that are no URL's: a network root's on a kernel command line,
/// curlftpfs's in fstab.
#[test]
fn logins() {
    // autorewritten
    text_hides(&[
        "ro rd.iscsi.username=u rd.iscsi.password=«s3cret» rd.iscsi.in.password=«s3cret2» quiet",
        "netroot=iscsi:u:«s3:c/ret»@203.0.113.5::3260::iqn.x quiet",
        "netroot=\"iscsi:u:«s3c/ret»@203.0.113.5::3260::iqn.x\" quiet@x",
        r#"{"cmdline":"root=\"iscsi:u:«s3c/ret»@203.0.113.5::3260::iqn.x\" quiet@x"}"#,
        "root='iscsi:u:«s3://c@ret»@203.0.113.5::3260::iqn.x' quiet",
        "root=cifs://nas/s cifsuser=u cifspass=«s3cret» xcifspass=1",
        "curlftpfs#u:«s3c@ret»@ftp.example.org /mnt/f fuse ‹rw,user› 0 0",
        "curlftpfs#u:«it's3cret»@nas/pub@x /mnt/f",
        "curlftpfs#a:«b»@h root=iscsi:c:«d»@h curlftpfs#:«f»@h \n",
        // One in the other's password.
        "root=iscsi:u:«curlftpfs#a:b»@h curlftpfs#c:«d»@h",
        // No password: a folder's `@`, another word's, a user alone.
        "curlftpfs#ftp.example.org:2121/pub/amy@home /mnt/f",
        "sshfs#u@nas:photos@2024 and curlftpfs#nas:/x",
        "root=iscsi:203.0.113.5::3260::iqn.x module.pass=1",
        "root=iscsi:u:x\u{a0}y@h root=iscsi:u:x\"y@h curlftpfs#u:x y@h",
        "root=iscsi:u@h:1 root=iscsi:u:@h curlftpfs#u:@h",
        "iscsi:u:x@h boot=iscsi:u:x@h urlftpfs#u:x@h curlftpfs:u:x@h",
        r#"boot="iscsi:u:x@h" boot='iscsi:u:x@h' boot=\"iscsi:u:x@h\""#,
    ]);
}

/// A URL's password, before the rules for logins and keys see it.
#[test]
fn urls() {
    text_hides(&[
        "davfs https://alice:⟦pw1⟧@dav.example/d /mnt",
        "smb://bob:⟦s3⟧@nas/share pass=«x»",
        "https://u:⟦pass=x@h/r⟧ y",
        "curlftpfs#ftp://u:⟦p⟧@h/x",
        "https://plain.example/x and ftp://u@h/",
    ]);
}

#[test]
fn network_mounts() {
    // autorewritten
    let is_one = |row: &str| {
        let (fstype, source) = row.split_once(' ').unwrap();
        is_network_mount(fstype, source)
    };
    for fs in "cifs smb3 smbfs ceph davfs sshfs curlftpfs ncpfs ncp SMB3".split(' ') {
        let mounts = "FS x|Fuse.FS x|fuseblk.FS-FUSE x|FS-fuse x|fuse FS#u@h:/|FUSEBLK FS#u#v";
        for row in mounts.split('|') {
            assert!(is_one(&row.replace("FS", fs)), "{fs}: {row}");
        }
        let others = "fuse FS|ext4 FS#u@h:/|fuse.rclone FS#u@h:/|x.FS x|FSx x|FS-fusd x";
        for row in others.split('|') {
            assert!(!is_one(&row.replace("FS", fs)), "{fs}: {row}");
        }
        for row in ["x:/ /mnt FS ‹ro,a› 0 0", "FS x:/ /mnt -o ‹ro,a›"] {
            mount_lines_hide(&[&row.replace("FS", fs)]);
        }
    }
    for row in ["nfs4 h:/e", "fuse /dev/fuse", "-fuse x", " "] {
        assert!(!is_one(row), "{row}");
    }
}

/// fstab's, /proc/mounts' and findmnt's lines: a network mount's options
/// whole, another's by their keys (the ext4 rows also tell which lines are
/// taken for one).
#[test]
fn fstab_lines() {
    // autorewritten
    mount_lines_hide(&[
        "//nas/s /mnt/a cifs ‹username=u,password=x,uid=1› 0 0\n",
        "//nas/s\t/mnt/a\rsmb3 \t‹credentials=/etc/c›\r\n",
        "# //nas/s /mnt/a cifs ‹pass=x› 0 0\n",
        " ##//nas/s nas cifs ‹pass=x› 0 0\n",
        "u@h:/ /mnt/s fuse.sshfs ‹IdentityFile=/k,allow_other› 0 0",
        "sshfs#u@h:/ /mnt/s fuse ‹IdentityFile=/k› 0 0",
        "curlftpfs#ftp://h/ /mnt/f fuse ‹user=bob:pw1,allow_other› 0 0\n",
        "mon1:/ /mnt/c ceph ‹name=a,secretfile=/etc/ceph/k› 0 2",
        "//nas/s /mnt/a cifs ‹username=u,pass=x› 0 0 # the NAS\n",
        "/mnt/a nas cifs ‹é=x› #the NAS, x=y",
        "//nas/s /a cifs ‹a=b›\n\n/dev/x /b ext4 user=u%«p»\n//nas/t /c cifs ‹c,d›\n",
        "/dev/vda1 / ext4 rw,pass=«Ab'c»,secret=«x»,errors=remount-ro 0 1\nnext pass=x'y\n",
        "/a b ext4 #secret=«x»",
        "a-b /b-c ext4 pass=«x» 12",
        "a none ext4 pass=«x» 1 2 #\na swap ext4 pass=«x»",
        // No such lines: no path among the first two fields,
        "a b ext4 pass=x\na/x b/y ext4 pass=x",
        // no numbers after the options, or three,
        "a /b ext4 pass=x 0 x\na /b ext4 pass=x 0a\na /b ext4 pass=x 0 0#c",
        "a /b ext4 pass=x 0 0 0",
        // an option before them, or no type.
        "-a /b ext4 pass=x\n/a -b ext4 pass=x\na /b -c pass=x\n/a /b pass=x",
        // Nothing to hide.
        "UUID=1 / ext4 defaults,user_xattr 0 1\n",
        "//nas/s /mnt/a cifs defaults 0 0\n",
        "/dev/vda2 /home nfs4 rw,sec=krb5 0 0\n",
    ]);
}

/// mount(8)'s lines and mountinfo's.
#[test]
fn mounted_lines() {
    // autorewritten
    mount_lines_hide(&[
        "//nas/s on /mnt/a type cifs ‹(rw,username=u,password=x)›",
        "sshfs#u@h:/ on /mnt/a type fuse ‹(rw,x)›",
        "/dev/x on /a type ext4 (rw,pass=«x»,y)",
        // Not quite mount(8)'s: another word for `on` or `type`,
        "/dev/x at /a type ext4 (rw,pass=x,y)\n/dev/x on /a kind ext4 (rw,pass=x,y)",
        // the `(` not first, a word after the `)`.
        "/dev/x on /a type ext4 rw(pass=x,y)\n/dev/x on /a type ext4 (rw,pass=x,y) z",
        "36 1 0:40 / /mnt/c ‹rw,relatime› shared:5 - ceph mon1:/ ‹rw,name=a,secret=<hidden>›\n",
        "36 1 0:40 / /a ‹rw,x› - fuse sshfs#u@h:/ ‹rw› - ext4 /dev/x rw",
        "36 1 0:40 / /a pass=«x» shared:5 master:1 - ext4 /dev/x rw,secret=«y»",
        "36 25 0:32 / / rw,relatime shared:1 - ext4 /dev/vda1 rw,user=remount-ro",
        // Not quite mountinfo's: an ID or a parent that is no number,
        "x 1 0:40 / /a pass=x - ext4 /dev/x secret=y\n36 x 0:40 / /a pass=x - ext4 /dev/x secret=y",
        // a device without a `:`, no super options, no `-`.
        "36 1 40 / /a pass=x - ext4 /dev/x secret=y\n36 1 0:40 / /a pass=x - ext4 /dev/x",
        "36 1 0:40 / /a pass=x -- ext4 /dev/x secret=y",
    ]);
}

/// A mount command's `-o` (audit P-7).
#[test]
fn mount_commands() {
    // autorewritten
    text_hides(&[
        "mount -t cifs -o ‹username=u,password=Ab'cd› //nas/s /mnt\n",
        "mount.cifs //nas/s /mnt -o ‹user=u%pw,uid=1›",
        "mount -o ‹pass=x› //nas/s /mnt -o ‹a=b›",
        "/sbin/mount.ceph m:/ /mnt -o ‹name=a›",
        "sshfs u@h:/ /mnt -o ‹password_stdin,IdentityFile=/k›",
        "/usr/bin/ceph-fuse /mnt -o ‹a=b›",
        "mount -tcifs -o‹a,b› x /mnt",
        "mount //nas/s /mnt -o‹password=x,a=b›",
        "mount //nas/s '-o‹password=x,a=b›' /mnt",
        "mount --types cifs --options ‹a=b› x /mnt",
        "mount --types=cifs '--options=‹a=b›' x /mnt",
        "mount -t ext4 -t (cifs) -o ‹a=b› x /mnt",
        "mount -v -t fuse sshfs#u@h:/ /mnt -o ‹a=b›",
        "sh -c 'mount -t cifs x /mnt -o ‹a=b›'",
        r#"["mount", "-t", "cifs", "-o", "‹a=b›", "//nas/s"]"#,
        "[mount (//nas-1/s) /mnt -o '‹a=b›'];",
        "mount -t ext4 -o pass=«a» /d /m && mount -t cifs -o ‹a=b› /m",
        // Another mount's.
        "mount -o pass=«x»,ro /dev/vda1 /mnt",
        "sh -c 'mount -t ext4 -o secret=«a'\\''b»,noatime /dev/x /m'",
        "mount -t ext4 //nas/s /mnt -o a=b,pass=«x»",
        "mount /dev/x //nas/s -o a=b\nmount x//nas /mnt -o a=b",
        "mount -o subvol=@,compress=zstd /dev/sdq2 /mnt/bko-target",
        // No mount command, or no options.
        "mkfs.ext4 -E stride=1,stripe=2 /dev/sdq2\n",
        "umount //nas/s -o a=b",
        "mount -t cifs //nas/s",
        "mount -t cifs -o ro //nas/s",
        "mount //nas/s a=b --options= -o ( --options",
        "mount //nas/s a=b -t",
        "mount -t cifs --fake=-o -a=b -O c=d //nas/s",
        "mount -T cifs -o a=b x /mnt",
    ]);
    // Another mount's options word with a `"` in it is left to the key rules.
    mount_lines_hide(&[
        "mount -t cifs -o ‹pass=x\"y› //nas/s /mnt",
        "mount -t ext4 -o pass=x\"y /dev/x /mnt",
    ]);
    // Up to the next command.
    for next in [" ;", " &&", " ||", " |", ";"] {
        let row = format!("mount /dev/x /mnt{next} mount //nas/s /mnt -o ‹a=b›");
        text_hides(&[&row]);
    }
}

/// A mount command's options with white space inside their quotes: a shell's,
/// or those of a list of strings (an argv).
#[test]
fn mount_options_with_spaces() {
    text_hides(&[
        // Quotes around the options, the password last and first.
        "mount -t cifs //nas/s /mnt -o \"‹username=bob,password=my secretword›\"",
        "mount -t cifs //nas/s /mnt -o \"‹password=my secretword,username=bob›\"",
        "mount -t cifs -o '‹username=bob,password=my secret word›' //nas/s /mnt\n",
        "mount -o '‹password=my secretword,username=bob›' //nas/s /mnt; ls 'a b'",
        "mount -t cifs -o \"‹username=bob,password=a\\\"b c)›\" //nas/s /mnt",
        "mount -t cifs -o '‹username=bob,password=a\"b c;›'; x",
        "mount -t cifs --options=\"‹username=bob,password=my pw›\" //nas/s /mnt",
        "mount -t cifs '--options=‹username=bob,password=my pw›' //nas/s /mnt",
        "mount -t cifs -o'‹username=bob,password=my pw›' //nas/s /mnt",
        // Quotes inside them.
        "mount -t cifs //nas/s /mnt -o ‹username=bob,password='my secretword'›",
        "mount -t cifs -o ‹password='my secretword',username=bob› //nas/s /mnt",
        "mount -t cifs -o ‹username=bob,password=my' secretword'›; x",
        "mount -t cifs -o ‹username=bob,password=my\\ secretword› //nas/s /mnt",
        "mount -t cifs //nas/s /mnt -o ‹username=bob,password=\"my secretword\"›",
        "mount -t cifs -o ‹password=\"my secretword\",username=bob› //nas/s /mnt",
        "mount -t cifs -o‹password=\"my pw\",username=bob› //nas/s /mnt",
        "mount -t cifs -o‹password=\"mypw\",username=bob› //nas/s /mnt",
        "mount -t cifs -o ‹user=\"bob%my pw\",uid=1› //nas/s /mnt",
        "mount -t cifs -o ‹uid=1,user=\"bob%my pw\"› //nas/s /mnt",
        "mount -t cifs -o ‹username=bob,password=\"a\\\"b c\"› //nas/s /mnt",
        "mount -t cifs -o‹password=a\\\"b,uid=1› //nas/s /mnt",
        "sh -c \"mount -t cifs '-o‹uid=1,password=my pw'\\\\''s x›' //nas/s /mnt\"",
        r#"["sh","-c","mount -t cifs -o '‹password=it'\\''s my pw,uid=1›' //nas/s /mnt"]"#,
        // A backslash before a space, and that in another string.
        "sh -c \"mount -t cifs -o ‹password=my\\\\ pw,uid=1› //nas/s /mnt\"",
        r#"{"cmd":"mount -t cifs -o ‹password=my\\ pw› //nas/s /mnt"}"#,
        // `-o` after other letters.
        "mount -t cifs //nas/s /mnt -ro \"‹username=bob,password=my pw›\"",
        "mount -t cifs //nas/s /mnt -vo ‹password='my pw',username=bob›",
        "mount -t cifs //nas/s /mnt -rwo‹password=\"my pw\",username=bob›",
        // The quote that ends a JSON string ends the options.
        r#"{"cmd":"mount -t cifs //nas/s /mnt -o ‹uid=1,user=bob%pw›","x":"password=«y z»"}"#,
        // The shell's quote inside quotes, and Python's.
        "mount -t cifs -o '‹username=bob,password=it'\\''s my pw›' //nas/s /mnt",
        "mount -t cifs -o ‹username=bob,password='it'\\''s my pw'› //nas/s /mnt",
        "mount -t cifs -o '‹username=bob,password=it'\"'\"'s my pw›' //nas/s /mnt",
        "sh -c 'mount -t cifs -o '\\''‹username=bob,password=my pw›'\\'' //nas/s /mnt'",
        "sh -c 'mount -t cifs -o ‹username=bob,password='\\''my pw'\\''› //nas/s /mnt'",
        "sh -c \"mount -t cifs -o \\\"‹username=bob,password=my pw›\\\" //nas/s /mnt\"",
        "sh -c 'mount '\\''-o‹username=bob,password=my pw›'\\'' //nas/s /mnt'",
        r#"sh -c "mount -t cifs -o \"‹username=bob,password=a\\\"b c›\" //nas/s /mnt""#,
        // One inside `"..."`, in a command in `'...'`: the rest is a list.
        r#"sh -c 'mount -t cifs -o ‹"uid=1,password=a'"'"'b› ‹c,username=bob›" //nas/s /mnt'"#,
        "mount -t ext4 -o a=b,c /dev/x /mnt && mount -t cifs -o‹a=b,c› //nas/s /mnt",
        // A quote that isn't closed: to the line's end.
        "mount -t cifs -o \"‹username=bob,password=my secretword›\nnext a=b",
        "mount -t cifs -o ‹username=bob,password='my secretword›\nnext a=b",
        // One that closes the command's own quotes opens none.
        "sh -c 'mount -t cifs x /mnt -o ‹a=b›' && echo 'x y'",
        "sh -c \"mount -t cifs x /mnt -o ‹a=b›\" && echo \"x y\"",
        "sh -c \"mount -t cifs x /mnt -o '‹a=b c›'\" && echo \"x y\"",
        // The server inside quotes that are none.
        "'mount -o ‹username=u,password=Ab'cd //nas/s /mnt'› failed",
        // A list of strings, compact and spaced, alone or in other text.
        r#"["mount","-t","cifs","//nas/s","/mnt","-o","‹username=bob,password=my secretword›"]"#,
        r#"["mount","-t","cifs","-o","‹password=my secretword,username=bob›","//nas/s"]"#,
        r#"["mount", "-t", "cifs", "//nas/s", "/mnt", "-o", "‹username=bob,password=my secretword›"]"#,
        r#"["mount", "-t", "cifs", "-o", "‹password=my secretword,username=bob›", "//nas/s"]"#,
        r#"{"n":1,"argv":["mount","-o","‹username=bob,password=a\"b /c d›","//nas/s"],"why":"x y"}"#,
        r#"ran ["mount.cifs","//nas/s","/mnt;","-o‹user=bob,password=my pw›"]: exit 1"#,
        r#"["sh","-c","mount -t cifs -o '‹username=bob,password=my pw›' //nas/s /mnt"]"#,
        r#"["mount","-t","cifs","-o","‹username=bob,password=my secretword›"#,
        "[\"mount.cifs\",\"-o\",\"‹pass=my secretword›\n[x",
        r#"["mount.cifs","-o","‹a=b; mount -o pass=x y›","//nas/s"]; mount //nas/s -o ‹a=b›"#,
        r#"cifs ‹username=bob,uid=1› ["mount","-o","ro,x=y","/dev/x"]"#,
        "['mount', '-t', 'cifs', '-o', '‹username=bob,password=my pw›', '//nas/s']",
        // Another mount's: by its keys.
        "mount -t ext4 -o \"ro,password=«my secretword»,noatime\" /dev/x /mnt",
        "mount -t ext4 -o \"password=«my secretword,noatime»\" /dev/x /mnt",
        "mount -t ext4 -o ro,password=«'my secretword'»,noatime /dev/x /mnt",
        // A `"` inside them is the key rules'.
        "mount -t ext4 -o ro,password=\"«my, secretword»\",noatime /dev/x /mnt",
        "mount -o \"ro,username=bob%«my pw»,noatime\" /dev/x /mnt",
        r#"["mount","-o","ro,password=«my secretword»,noatime","/dev/x","/mnt"]"#,
        r#"["mount","-o","password=«a,b»","/dev/x","/mnt"]"#,
        "mount -o \"subvol=my vol,ro\" /dev/x '/mnt/a b'",
        r#"["mount","-o","subvol=my vol,ro","/dev/x","/mnt"]"#,
    ]);
}

/// On any other line that names a network filesystem, its lists of options.
#[test]
fn lists_of_options() {
    // autorewritten
    mount_lines_hide(&[
        "/mnt/a //nas/s cifs ‹rw,relatime,username=u,password=x› shared:5\n",
        "cifs: '‹a=b,c›'; (\"‹d=/e//f,g:/,›\") a=b c,d /x=y,z u://a=b,c {a=b,c} [a=b,c] a=\"b\",c",
        "fstab's /mnt/a (cifs) isn't on the layout's disks; not mounted\n",
        "cifsd says: user a=b,c",
        "‹a=b,c› cifs",
    ]);
    for name in "(cifs) [cifs] 'cifs' \"cifs\" ,cifs, ;cifs; :cifs:".split(' ') {
        mount_lines_hide(&[&format!("a {name} b ‹a=b,c› d")]);
    }
}

/// What the rules miss today, or hide too much of: here so that a change is
/// seen, not because it is right.
#[test]
fn known_gaps() {
    // autorewritten
    text_hides(&[
        // An escaped quote ends a quoted value; a `'` alone begins none.
        r#"password="«a\»"b c""#,
        "password='my pass",
        // A `;` at the end of an options word, or a `&`, doesn't end a mount
        // command: the next one's type, or the first one's source, is both's.
        "mount -t cifs -o pass=«x»,a=b; mount -t ext4 -o c=d /dev/x /m",
        "mount /dev/x /mnt & mount //nas/s /mnt -o a=b",
        // A URL's password with a key in it, in a mount's options.
        "/dev/x /a ext4 o=ftp://u:a,pass=«b@h»",
    ]);
    // A URL in the options member of a mount that is no network one.
    let mount = parse(r#"{"fstype":"ext4","options":"o=ftp://u:pw@h/"}"#).unwrap();
    assert_eq!(scrub_value(&mount).compact(), mount.compact());
}

/// What isn't a secret stays, byte for byte: words and paths that hold a
/// key, a prompt.
#[test]
fn useful_text_stays() {
    // autorewritten
    text_hides(&[
        "/etc/passwd: no such file",
        "[WARN] restore etc/passwd: chmod failed.",
        "the password is wrong; enter it again",
        "printf 'Passphrase: ' >/dev/tty",
        "GELI passphrase for the new vtbd0p3: ",
        "--wipe-secret=/k passno 2",
        "",
    ]);
}

/// A JSON document, load's (`scrub_value`) and the report's: a heredoc's
/// network mount line inside a string, a mount's options fields, a member
/// named by a key, an argument's URL; its shape and the rest stay.
#[test]
fn json_documents() {
    // autorewritten
    let report = Collector::new().seal();
    for row in [
        r#"{"stages":[{"text":"cat > /mnt/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs ‹username=u,password=pw1,uid=1› 0 0\nUUID=1 / ext4 defaults 0 1\nEOF\n"}]}"#,
        r#"["--key-file","root=/k/0","--repo","rest:https://me:⟦pw5⟧@nas/r","pass=«pw6 x»",5,null]"#,
        r#"{"options":["label=Linux","password = «x y»"],"n":1}"#,
        // A member named by a key.
        r#"{"password":"«pw4»","SECRET":"«<x>»","pass2":"«x»","secret":"","passwords":"x","n":1}"#,
        r#"{"password":["x","pass=«a b»"],"secret":{"password":"«x»"}}"#,
        // A network mount's options, whole.
        r#"{"spec":"//nas/s","file":"/mnt/a","type":"cifs","options":"‹username=u,pass=pw2›"}"#,
        r#"{"type":"ceph","spec":"m:/","options":"‹›","super_options":"‹ro›","Options":"ro"}"#,
        r#"{"type":"cifs","file":"/mnt/a","options":"‹ro›"}"#,
        r#"{"target":"/a","fstype":"cifs","super_options":"‹ro›","password":"«x»"}"#,
        r#"{"fstype":"fuse","source":"sshfs#u@h:/","spec":"x","options":"‹ro›"}"#,
        r#"{"type":"fuse","spec":"sshfs#u@h:/","options":"‹ro›"}"#,
        r#"{"fstype":5,"fstype":"ext4","type":"cifs","spec":5,"options":"‹ro›"}"#,
        r#"{"fstype":"cifs","options":["ro","pass=«a b»"]}"#,
        // Another mount's, by its keys.
        r#"{"source":"/dev/x","fstype":"ext4","options":"rw,secret=«p'w»,noatime","super_options":"pass=«a» b"}"#,
        r#"{"spec":"/dev/x","file":"/srv","type":"ext4","options":"pass=«a\\b»,noatime"}"#,
        r#"{"fstype":"ext4","type":"cifs","spec":"//nas/s","options":"ro"}"#,
        // No mount's.
        r#"{"name":"c","type":"cifs","options":"luks,discard"}"#,
        r#"{"options":"pass=«a b»"}"#,
    ] {
        // In a list: the report takes a document's own members for a dump's
        // sections.
        let (from, to) = from_to(&format!("[{row}]"));
        let (from, to) = (parse(&from).unwrap(), parse(&to).unwrap());
        for v in [&from, &to] {
            assert_eq!(scrub_value(v).compact(), to.compact(), "{row}");
            assert_eq!(report.value(v).compact(), to.compact(), "{row}: report");
        }
    }
    // load's object keys stay.
    let keys = parse(r#"{"password=x":{"--pass y":1}}"#).unwrap();
    assert_eq!(scrub_value(&keys).compact(), keys.compact());
    // A document with nothing to hide is the same document.
    let d = dump();
    assert_eq!(scrub_value(&d).compact(), d.compact());
}

/// A redacted dump's mounts: what the options hide, and the servers by
/// pseudonyms.
#[test]
fn redacted_mounts() {
    // autorewritten
    let (from, to) = from_to(
        r#"{"os":{"id":"debian"},"storage":{"mounts":[{"target":"/mnt/a","source":"//SRV1/s","fstype":"cifs","options":"‹rw›","super_options":"‹rw,password=x›"},{"target":"/","source":"/dev/vda1","fstype":"ext4","options":"rw","super_options":"rw,secret=«a'b»,errors=remount-ro"}],"fstab":[{"spec":"SRV2:/","file":"/mnt/c","type":"ceph","options":"‹name=a,secret=AQB==›"}],"crypttab":{"entries":[{"name":"c","type":"target","options":"luks,discard"}]}},"boot":{"lilo":{"options":["password=«my pass phrase»"]}}}"#,
    );
    let from = from.replace("SRV1", "nas").replace("SRV2", "mon1");
    let to = to.replace("SRV1", "host1").replace("SRV2", "host2");
    let (redacted, redactor) = redact(&parse(&from).unwrap());
    assert_eq!(redacted.compact(), to);
    // The dump's Redactor hides a text's passwords too.
    assert_eq!(redactor.text("secret='a b' c"), "secret='<password>' c");
}
