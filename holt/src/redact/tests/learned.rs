//! What a `Collector` learns, seen in its own fields: each kind of
//! identifier under every key and in every form that names one, and beside
//! each what is left alone.

use super::super::shapes::SAID_BEFORE;
use super::*;

/// An identifier as the tables have it: `User zelda`; `User? zelda` for one
/// replaced only in its forms, which follow unless they are the long lists
/// that `the_forms_of_logins_and_servers` has.
fn shown(id: &Ident) -> String {
    // autorewritten
    match id {
        Ident::Uuid(b, kind) => format!("{kind:?} {}", crate::bytes::hex(b)),
        Ident::Lvm(s) => format!("Lvm {s}"),
        Ident::Hex(digits, form, kind) => format!("{kind:?} {digits} as {form}"),
        Ident::Dec(n, width) => format!("Dec {n}/{width}"),
        Ident::Name(kind, s) | Ident::Path(kind, s) => format!("{kind:?} {s}"),
        Ident::Keyed(kind, s, forms) if forms.len() > 3 => format!("{kind:?}? {s}"),
        Ident::Keyed(kind, s, forms) => {
            let forms: Vec<String> = forms.iter().map(|f| f.concat()).collect();
            format!("{kind:?}? {s} in {}", forms.join("|"))
        }
        Ident::Strip(s) => format!("Strip {s}"),
    }
}

fn collected(learn: impl FnOnce(&mut Collector)) -> Collector {
    let mut c = Collector::new();
    learn(&mut c);
    c
}

/// The identifiers in the order learned, `-` for none.
fn idents(learn: impl FnOnce(&mut Collector)) -> String {
    let ids: Vec<String> = collected(learn).idents.iter().map(shown).collect();
    if ids.is_empty() {
        "-".into()
    } else {
        ids.join(" & ")
    }
}

/// A text; a dump, in which KEY stands for `key`; or a dump's value of `key`.
fn learn(c: &mut Collector, key: &str, input: &str) {
    if key.is_empty() {
        c.learn_text(input);
    } else if input.starts_with('{') {
        c.learn(&parse(&input.replace("KEY", key)).unwrap());
    } else {
        let value = Value::Str(input.into());
        c.learn(&Value::Obj(vec![(key.into(), value)]));
    }
}

/// Checks a table's lines, `INPUT => IDENTIFIERS` (`INPUT || INPUT => ...`),
/// but for its `// ` comments.  An input is a text, or below a line `[KEYS]`
/// what `learn` makes of it for each of them; INPUT stands for it.  Spaces at
/// an input's ends are its own.
fn check(table: &str) {
    // autorewritten
    let mut keys = "";
    for line in table.lines().filter(|l| !l.starts_with("// ")) {
        let Some((inputs, want)) = line.split_once(" => ") else {
            keys = line.trim_matches(['[', ']']);
            continue;
        };
        for input in inputs.split(" || ") {
            for key in keys.split(' ') {
                let learned = idents(|c| learn(c, key, input));
                assert_eq!(learned, want.replace("INPUT", input), "{key}: {input:?}");
            }
        }
    }
}

#[test]
fn a_dumps_words_types_and_blobs() {
    // autorewritten
    let dump = r#"{"os": {"id": "open-Suse_x", "id_like": "a b", "name": "É-1", "version_codename": "Trixie",
              "variant_id": "kde", "version_id": "13"},
            "a_b-c.d:e/f": [{"type": "zfs_member", "label": "Tank"}, {"type": "zfs_member"}],
            "vda2 (part)": {"type": "linux_raid_member", "label": "nas:a"}, "say\"x": {"type": "ext4", "label": "Pix"},
            "md_arrays": [{"label": "nas:b", "x": {"label": "no"}}],
            "type": "C12A7328-F81F-11D2-BA4B-00A0C93EC93B 0fc63daf-8483-4772-8e79-3d69d8477de4",
            "x_hex": "0aFf", "first_bytes": "01", "b64": "AQI=", "x_b64": ["Aw=="],
            "hex": "0a", "a_hex": "", "b_hex": "abc", "c_hex": "0g", "d_b64": "", "e_b64": "A"}"#;
    let v = parse(dump).unwrap();
    let c = collected(|c| c.learn(&v));
    let words = |set: &std::collections::BTreeSet<String>| Vec::from_iter(set.clone()).join(" ");
    assert_eq!(c.corpus, format!("{}\n", v.compact()));
    assert_eq!(
        words(&c.os_words),
        " -1 1 a b kde open open-suse suse trixie x"
    );
    assert_eq!(
        words(&c.vocab),
        "a a_b-c.d:e/f a_hex arrays b b64 b_hex bytes c c_hex codename d d_b64 e e_b64 f first \
         first_bytes hex id id_like label like md md_arrays name os type variant variant_id \
         version version_codename version_id x x_b64 x_hex"
    );
    assert_eq!(words(&c.pool_labels), "Tank");
    assert_eq!(words(&c.md_labels), "nas:a nas:b");
    let types = "0fc63daf-8483-4772-8e79-3d69d8477de4 c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    assert_eq!(words(&c.types), types);
    assert_eq!(c.blobs, [&[10, 255][..], &[1], &[1, 2], &[3]]);
    // Only the os's words, and none for what isn't said.
    let v = parse(r#"{"os": {"id": null}, "id": "debian"}"#).unwrap();
    assert!(collected(|c| c.learn(&v)).os_words.is_empty());
}

/// Each once, however often it's seen: by the keys in all of the dump, then
/// by the shapes.
#[test]
fn the_order_of_a_dumps_names() {
    let dump = r#"{"hostname": "oak.example.org", "mail": "zelda@example.org",
        "fs": {"spec": "//nas/x", "/home/ada": "2001:db8::5", "source": "zelda@elm:x", "type": "cifs"},
        "label": "Pix", "again": ["/home/zelda", "/home/zelda"], "nodename": "oak"}"#;
    let want = "Hostname oak.example.org & Hostname oak & User ada & Label Pix & User zelda & Address zelda@example.org & \
                Hostname? nas & Address 2001:db8::5 & User? zelda & Hostname? elm";
    assert_eq!(idents(|c| learn(c, "x", dump)), want);
    let twice = |c: &mut Collector| [dump; 2].iter().for_each(|dump| learn(c, "x", dump));
    assert_eq!(idents(twice), want);
}

#[test]
fn names_by_their_key() {
    // autorewritten
    check(
        r#"
[hostname creation_host homehost nodename]
 oak  || {"KEY": ["oak"], "host": "elm"} => Hostname oak
 oak.example.org  => Hostname oak.example.org & Hostname oak
  || {"KEY": {"value": "oak"}} => -
[serial label]
{"KEY": {"value": "oak"}} => -
[qube]
 oak  => Hostname oak
a.b => Hostname a.b
 sys-net  ||   || {"raw_volume": {"KEY": "oak"}} => -
[label partlabel boot_sector_label volume_label fs_label]
 Pix || nas: || :1 || nas:a1 || my nas:1 || my/nas:1 => Label INPUT
 nas:0 => Hostname nas & Label INPUT
a:b:12 => Hostname a:b & Label INPUT
  => -
[key_file keyfile key keyfiles key_file_resolved]
 /etc/my.key  || /etc/my.key:LABEL=K => KeyFile /etc/my.key
/devices/k => KeyFile /devices/k
/dev/sdb1 || / || /etc/keys/ || none => -
[other_lines]
key=/etc/my.key || key="/etc/my.key:gpg" # a || {"KEY": ["key='/etc/my.key'"]} => KeyFile /etc/my.key
source=/etc/my.key || key=/dev/sdb1 || key=$(x) || key= => -
[keylocation]
 file:///etc/my.key  || {"KEY": {"value": "file:///etc/my.key", "source": "file:///no"}} => KeyFile /etc/my.key
file:///home/ada/k => User ada & KeyFile /home/ada/k
https://nas/k || {"KEY": {"value": "https://nas/k"}} => Hostname? nas
/etc/my.key => -
// No text is searched there.
[type type_guid parttype partition_type vendor_guid x_hex first_bytes b64 x_b64]
/home/ada ada@example.org ada@nas:/x => -"#,
    );
}

#[test]
fn ids_by_their_key() {
    // autorewritten
    check(
        r#"
[serial wwid serial_number wwn]
 S3R 1AL  => Serial S3R 1AL
naa.5002538E40a1b2c3 => Serial INPUT & Id 5002538e40a1b2c3 as 5002538E40a1b2c3
 eui.0025385a  => Serial eui.0025385a & Id 0025385a as 0025385a
eui.0025385 || a.1.0025385a || naa.5002538e-40a1b2c3 || 5002538e40a1b2c3 => Serial INPUT
  => -
[machine_id]
 0427E0213c4d4e42a9c7f7cd7d18d98e  => MachineId 0427e0213c4d4e42a9c7f7cd7d18d98e
0427e0213c4d4e42a9c7f7cd7d18d98 || 0427e0213c4d4e42a9c7f7cd7d18d98e0 || 0427e0213c4d4e42a9c7f7cd7d18d98g => -
[guid pool_guid top_guid vdev_guid load_guid vdev_root_guid]
 10000000  || {"KEY": {"value": ["x", "10000000"]}} => Dec 10000000/16
{"KEY": 10000000} || {"KEY": {"value": 10000000, "x": 10000001}} => Dec 10000000/16
9999999 || x || 3051-B739 || {"KEY": 9999999} => -
[hostid]
{"KEY": 1, "value": 10000000} || {"KEY": {"value": 1}} => Dec 1/8
{"KEY": 0} || {"KEY": -1} => -
[disk_signature duid hostid ufsid volume_id]
0x02290173 || {"KEY": {"value": "02290173"}, "x": {"value": "02290174"}} => Id 02290173 as 02290173
 AABB-ccdd  => Id aabbccdd as AABB-ccdd
022-9017 || 00000000 || 02290173g => -
// Once; the form with a dash stands for the same digits without, a MAC's as first seen.
{"KEY": "3051b739", "uuid": "3051-B739"} || {"uuid": "3051-B739", "KEY": "30-51b739"} => Id 3051b739 as 3051-B739
{"KEY": ["3051b739", "3051B739"]} => Id 3051b739 as 3051b739
{"x": "MAC:525400123456", "KEY": "5254-0012-3456"} => Mac 525400123456 as 525400123456
{"KEY": "525400123456", "x": "BOOTIF=01-52-54-00-12-34-56"} => Id 525400123456 as 525400123456
[uuid part_uuid disk_guid]
3051-B739 => Id 3051b739 as INPUT
01D9A5B2C3E4F506 => Id 01d9a5b2c3e4f506 as INPUT
 12345678  => Dec 12345678/16
02290173-011 => Id 02290173011 as INPUT
56ae978f-0d70-49eb-9dd1-19B174F48D8B => Uuid 56ae978f0d7049eb9dd119b174f48d8b
1234567 || 99999999999999999999 || 3051-B73 || 3051-B739g || 02290173-01 => -
{"KEY": {"value": "3051-B739"}, "uuids": "3051-B740", "uid": "12345678"} => -
// A protective MBR's signature is in its first entry.
[protective_mbr]
{"KEY": {"entries": [{"uuid": " 02290173-01 "}, {"uuid": "02290174-01"}]}} => Id 02290173 as 02290173
{"KEY": {"entries": [{"uuid": "3051b739012"}]}} => Id 3051b739012 as 3051b739012
{"mbr": {"entries": [{"uuid": "02290173-01"}]}} => -
// LVM's, of letters only.
[id uuid pv_uuid]
 Abcdef-GHIJ-klmn-OPQR-stuv-WXYZ-abcdef  => Lvm AbcdefGHIJklmnOPQRstuvWXYZabcdef
Abcdef-GHIJ-klmn-OPQR-stuv-WXYZ-abcdef-x => -
[disk_guid name]
Abcdef-GHIJ-klmn-OPQR-stuv-WXYZ-abcdef => -"#,
    );
    // The second: one that is known from the description already.
    let table = r#"
[load_option_hex]
OPTION => Mac 5254001234ab as 5254001234ab & Mac 020000000001 as 020000000001
{"x": "MAC:020000000001", "KEY": "OPTION"} => Mac 020000000001 as 020000000001 & Mac 5254001234ab as 5254001234ab
[other_hex]
OPTION => -"#;
    let option = "01000000140041000000030b0a005254001234Ab030b0a00020000000001";
    check(&table.replace("OPTION", option));
    let blobs = collected(|c| learn(c, "load_option_hex", option)).blobs;
    assert_eq!(blobs.len(), 1);
    // A number that a program made, not the reader.
    let v = Value::Obj(vec![("hostid".into(), Value::Int(7))]);
    assert_eq!(idents(|c| c.learn(&v)), "Dec 7/8");
}

/// What any string of a dump, any key and any text is searched for.
#[test]
fn identifiers_in_any_text() {
    // autorewritten
    let table = "
x=56ae978f-0d70-49eb-9dd1-19B174F48D8B => Uuid 56ae978f0d7049eb9dd119b174f48d8b
75f651e9:d640a5a9:c9fdc179:785E99B1 => Uuid 75f651e9d640a5a9c9fdc179785e99b1
x Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u 2bc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u => Lvm Abc123DEFg4h5IJ6kl7MN8op9QR0st1u & Lvm 2bc123DEFg4h5IJ6kl7MN8op9QR0st1u
52:54:00:12:34:aB, 02:00:00:00:00:01 up => Mac 5254001234ab as 52:54:00:12:34:aB & Mac 020000000001 as 02:00:00:00:00:01
52:54:00:12:34:56 BOOTIF=01-52-54-00-12-34-56 => Mac 525400123456 as 52:54:00:12:34:56
00:00:00:00:00:00 ff:ff:ff:ff:ff:FF => -
by-id/ata-DVD-ROM_QM00003 by-id/usb-A_S3RIAL => Serial QM00003 & Serial S3RIAL
/media/zelda/Pix /run/media/ada/Pix => User? zelda in /media/zelda & User ada
ordinary words => -
// By kind, not by place.
/home/ada /media/bob/x by-id/ata-A_S3RIAL 02:00:00:00:00:01 Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u \
75f651e9:d640a5a9:c9fdc179:785e99b1 56ae978f-0d70-49eb-9dd1-19b174f48d8b => \
Uuid 56ae978f0d7049eb9dd119b174f48d8b & Uuid 75f651e9d640a5a9c9fdc179785e99b1 & Lvm Abc123DEFg4h5IJ6kl7MN8op9QR0st1u & \
Mac 020000000001 as 02:00:00:00:00:01 & Serial S3RIAL & User? bob in /media/bob & User ada";
    check(table);
    check(&table.replacen('\n', "[note]\n", 1));
    for (text, want) in table.lines().filter_map(|l| l.split_once(" => ")) {
        let v = Value::Obj(vec![(text.into(), Value::Null)]);
        assert_eq!(idents(|c| c.learn(&v)), want, "key: {text}");
        assert_eq!(idents(|c| c.learn_cut(text)), want, "cut: {text}");
    }
}

#[test]
fn homes() {
    // autorewritten
    // Where the path starts, or below one of these; not by what is before it.
    let homes = "|x |=|é:|/var|/usr|/export|/mnt|/mnt/tank|/mnt/|/a/@|@sys|/a/@sys|x@";
    let others =
        "/usr/obj|rpool|@x rpool|/mnt/x rpool|/srv/var|/mnt/tank/x|/a|/a1|é|_|-|.|/@sys/x|/var/";
    for (list, want) in [(homes, "User ada"), (others, "-")] {
        for above in list.split('|') {
            check(&format!("{above}/home/ada/x => {want}"));
        }
    }
    for folder in ["/home/", "tank/USERDATA/", "=@home/"] {
        for end in "/\"' \t\n:,;)]}".chars() {
            let text = format!("{folder}ada{end}");
            assert_eq!(idents(|c| c.learn_text(&text)), "User ada", "{text:?}");
        }
    }
    check(
        "
/home/ada_b || @home/ada_b => User ada_b
USERDATA/ada_k3j4l2 || xUSERDATA/ada/x => User ada
x@home/ada é@home/ada /@home/bob _@home/cleo => User bob & User cleo
/home/ada|x || /home/9a /home/ /home//ada /home/home/ada || /home/root /home/lost+found USERDATA/root_x1 USERDATA/home_x1 => -
/home/admin => User admin
@home/dan USERDATA/cleo /home/bob /home/ada => User bob & User ada & User cleo & User dan",
    );
}

/// The two long lists, each form as BEFORE~AFTER.
#[test]
fn the_forms_of_logins_and_servers() {
    // autorewritten
    let forms = |text: &str, kind: Kind| {
        let c = collected(|c| c.learn_text(text));
        let of_kind = |id: &Ident| match id {
            Ident::Keyed(k, name, forms) if *k == kind => {
                assert!(forms.iter().all(|f| f[1] == *name));
                Some(forms.iter().map(|f| format!("{}~{}", f[0], f[2])).collect())
            }
            _ => None,
        };
        let found: Vec<String> = c.idents.iter().find_map(of_kind).unwrap();
        found.join("|")
    };
    let user =
        r#"~@|//~:| by ~|iscsi:~:|curlftpfs#~:|username=~|user=~|"username":"~"|"username": "~""#;
    let server = r#"//~|\\~|@~|~:/|~:6789|~:3300|iscsi:~:|nbd:~:|sftp:~:|Connection to ~|, not ~|"hostname":"~"|"hostname": "~""#;
    let server = format!("{server}|{}~", SAID_BEFORE.join("~|"));
    assert_eq!(forms("zelda@nas:/x", Kind::User), user);
    assert_eq!(forms("zelda@nas:/x", Kind::Hostname), server);
    let lock = "lock on nas by zelda (UID 1, GID 1)";
    assert_eq!(forms(lock, Kind::Hostname), format!("{server}| on ~"));
    assert_eq!(
        forms("ceph nas,oak:/x", Kind::Hostname),
        format!("{server}|~,")
    );
}

/// Names that are not learned and so stay in the report: a MAC address in a
/// string that is nothing but a network card's name (`scan` ends early
/// without a '-', ':' or '/'), and a login name that isn't ASCII
/// (`user_like`).
#[test]
fn known_gaps() {
    check(
        "enx525400123456 || /home/zoé/x => -
[x]
enx525400123456 || /home/zoé/x => -",
    );
}

#[test]
fn logins_in_text() {
    // autorewritten
    check(
        r#"
zelda@nas:/x ada@oak:/x => User zelda & User? zelda & Hostname? nas & User ada & User? ada & Hostname? oak
root@nas:/x || 9a@nas:/x => Hostname? nas
ada@oak.example.org:/x => Address ada@oak.example.org & User ada & User? ada & Hostname oak.example.org
ada@10.0.0.5:/x => Address 10.0.0.5 & User ada & User? ada
ada@www.debian.org:/x => Address ada@www.debian.org & User ada & User? ada
ada@12:/x => User ada & User? ada
// A domain's; a kernel command line's; e-mail before IP addresses.
x by CORP\zelda@nas => User CORP\zelda & User CORP & User zelda & User? zelda & Hostname? nas
x by CORP\\zelda@nas => User CORP\\zelda & User CORP & User zelda & User? zelda & Hostname? nas
x by BACKUP\root@nas => User BACKUP\root & Hostname? nas
x by A+B\zelda@nas => User A+B\zelda & User zelda & User? zelda & Hostname? nas
// Neither a number nor one letter is a server.
https://zelda@1.2/a https://root@x/ => User zelda & User? zelda
ro "nfsroot=nas:/x" 'netroot=nbd:oak:1' cifsroot=//elm/x,user=ada => Hostname? nas & Hostname? oak & Hostname? elm & User ada & User? ada
ip=10.0.0.5::10.0.0.1:255.0.0.0:oak:eth0 => Address 10.0.0.5 & Address 10.0.0.1 & Hostname oak
10.0.0.5 iqn.2003-01.org.example:x iqn.2003-01.org.example:y ada@example.org => Address ada@example.org & Address 10.0.0.5 & Id iqn.2003-01.org.example:x & Id iqn.2003-01.org.example:y
// restic's JSON.  A host whose first label is a word: only where it's said to be a server.
{"hostname":"oak.lan"} {"hostname":"elm.lan"} => Hostname oak.lan & Hostname oak & Hostname elm.lan & Hostname elm
{"hostname":"oak"} => Hostname oak & Hostname? oak
{"hostname":"home"} => Hostname? home
{"hostname":"backup.lan"} => Hostname backup.lan
{"username":"root"} => -
{\"username\":\"al\"} => User al & User? al in OPENDAL_USER=al|"OPENDAL_USER","al"|"OPENDAL_USER", "al" & User? al
// Mounts' lines.
nas:/x /mnt nfs ro || #nas:/x /mnt nfs4 || mount.nfs4: stale while mounting 'nas:/x'; (y) => Hostname? nas
ada@nas: /mnt fuse.sshfs ro => User ada & User? ada & Hostname? nas
mount.cifs: x, "nas:/x" || nas:/x #nfs || nas:/x "nfs" || nas:/x 'nfs' || nas:/x nfs, || nas:/x nfs; || nas:/x (nfs) => Hostname? nas
mount.nfs: trying nas:/x, elm:/x\noak:/x /mnt nfs4 => Hostname? nas & Hostname? elm & Hostname? oak
nas:/x /mnt ext4 ro || nas:/x umount.nfs => -
// A password is no name, but a home in it is one.
password=ada@example.org user@oak:/x => Hostname? oak
password=zelda@nas:/x => -
password=/home/zelda/a => User zelda"#,
    );
    // No line's end, but a domain's backslash, doubled in JSON.
    let nancy = idents(|c| c.learn_text(r#""username": "CORP\\nancy""#));
    assert!(nancy.contains(" & User nancy & "), "{nancy}");
    // Line by line; a JSON string's escapes aren't the names'.
    assert_eq!(idents(|c| c.learn_text("nas:/x /mnt ext4\ntype nfs")), "-");
    check(r"x\n/home/ada\tb@example.org => Address b@example.org & User ada");
}

#[test]
fn logins_in_dumps() {
    // autorewritten
    check(
        r#"
// In values, arrays and keys.  A public IP address alone may be a version.
[x]
ada@nas:/x || {"KEY": ["x", "ada@nas:/x"]} || {"ada@nas:/x": 1} => User ada & User? ada & Hostname? nas
b@example.org 203.0.113.77 || {"b@example.org 203.0.113.77": 1} => Address b@example.org
{"KEY": "ro\u00a0nfsroot=nas:/x"} => Hostname? nas
[vfstab]
nas:/x - /mnt nfs - yes ro => Hostname? nas
[spec source]
{"KEY": "nas,oak:/x", "file": "/a", "type": "nfs"} => Hostname? nas & Hostname? oak
{"KEY": "ada@nas:", "fstype": "fuse.sshfs"} => User ada & User? ada & Hostname? nas
{"KEY": "ada@nas:", "fstype": "zfs", "x": "nas:/x"} || {"KEY": "nas:/x"} || {"password": "ada@example.org", "KEY": "password=ada@example.org"} => -
[device_path]
Uri(http://nas/x),Uri(http://oak.example.org/x) => Hostname nas & Hostname oak.example.org
Uri(http://10.0.0.5/x) => Address 10.0.0.5
Uri(http://[fd00::a]/x) => Address fd00::a
Uri(http://ada@www.debian.org/x) => Address ada@www.debian.org & User ada & User? ada
[url fstab key_files]
http://nas/x || nas:/x - /mnt nfs - yes ro || /etc/my.key => -
[mailaddr mailfrom]
ada || "ada" || {"KEY": ["root", "ada"]} || {"KEY": {"value": ["ada"]}} => User ada & User? ada
{"KEY": "Al\u00a0Queen,<ada@oak>"} => User Al & User? Al & User Queen & User? Queen & User ada & User? ada & Hostname? oak
root => -
ada@example.org,zelda@oak => Address ada@example.org & User zelda & User? zelda & Hostname? oak
// FreeBSD's.
[sharenfs]
-maproot=ada oak elm => Hostname? oak in  oak & Hostname? oak & Hostname? elm in  elm & Hostname? elm
-ro oak.example.org/24 01.example.org => Hostname oak.example.org & Hostname 01.example.org
-mask 0xffffff00 -network 10.0.0.0/8 -network 10/8 => Address 10.0.0.0
-ro nas fd00::a => Address fd00::a & Hostname? nas
// illumos's.
rw=oak || sec=sys,root=@oak || access=-oak/8 => Hostname? oak in =oak|:oak & Hostname? oak
ro=elm.example.org:nas,rw=oak => Hostname elm.example.org & Hostname? nas in =nas|:nas & Hostname? nas & Hostname? oak in =oak|:oak & Hostname? oak
rw=*.example.org:.elm.example.org => Hostname example.org & Hostname elm.example.org
rw=*.lan:a*b:oak*:*:1234,rw || anon=oak,oak => -
{"KEY": {"value": "rw=nas", "source": "ro=oak"}} => Hostname? nas in =nas|:nas & Hostname? nas"#,
    );
}

/// What is learned, and after `; ` the lines in which no pseudonym may be.
#[test]
fn values_given_one_by_one() {
    // autorewritten
    fn given(learn: impl Fn(&mut Collector), want: &str) {
        let corpus = collected(&learn).corpus.replace('\n', "|");
        assert_eq!(format!("{}; {corpus}", idents(learn)), want);
    }
    given(|c| c.see_text("oak"), "-; oak|");
    given(|c| c.learn_secret("/x"), "-; ");
    given(|c| c.learn_secret("é/"), "Secret é/; é/|");
    given(|c| assert!(!c.learn_strip(" éé ")), "-; ");
    given(|c| assert!(c.learn_strip(" ééé ")), "Strip ééé; ééé|");
    given(|c| c.learn_key_file("/my.key:x"), "KeyFile /my.key; ");
    let forms = [["a", "/x", "b"], ["", "x", ";"]].map(|form| form.map(str::to_string));
    let keyed = |value, n| {
        let forms = forms[..n].to_vec();
        move |c: &mut Collector| c.learn_keyed(value, forms.clone())
    };
    given(keyed("/x", 2), "Secret? /x in a/xb|x;; a/xb|x;|");
    given(keyed("", 2), "-; ");
    given(keyed("/x", 0), "-; ");
    let login = |user, host| move |c: &mut Collector| c.learn_login(user, host);
    // Hex digits and dots, but no address.
    let cafe = "Hostname cafe.a.de & Hostname cafe; cafe.a.de|";
    given(login(None, Some(" cafe.a.de ")), cafe);
    given(login(None, Some("10.0.0.5")), "Address 10.0.0.5; 10.0.0.5|");
    given(login(None, Some("8.8.4.4")), "Address 8.8.4.4; 8.8.4.4|");
    given(login(None, Some("fd00::a")), "Address fd00::a; fd00::a|");
    given(login(Some("root"), Some(" ")), "-; ");
    given(login(Some(" "), None), "-; ");
    let al = r#"Hostname home & User al & User? al in OPENDAL_USER=al|"OPENDAL_USER","al"|"OPENDAL_USER", "al"; home|al|"#;
    given(login(Some(" al "), Some("home")), al);
    // The start of a long log: its names, and no addresses but a server's.
    let log = "a@example.org 203.0.113.77 in /home/ada, http://8.8.4.4/ and ssh ada@oak";
    let names = "User ada & Address 8.8.4.4 & User? ada & Hostname? oak; ";
    given(|c| c.learn_cut(log), names);
    let addresses = "Address a@example.org & Address 203.0.113.77 & Address 8.8.4.4";
    let all = format!("{addresses} & User ada & User? ada & Hostname? oak; {log}|");
    given(|c| c.learn_text(log), &all);
}

/// Where source open has an ESP that nothing mounts, in a log without the
/// dump: the volume ID or PARTUUID it goes by is learned from the path, and
/// replaced everywhere.  A kernel name is kept.
#[test]
fn an_esp_copys_place_names_it() {
    for (name, is_id) in [
        ("1A34-ABCD", true),
        ("0b0b0b0b-0000-4000-8000-000000000001", true),
        ("1a2b3c4d-01", true),
        ("vdb1", false),
        ("nvme0n1p1", false),
    ] {
        for dir in ["/run/bko-esp", "/run/bko-holt/source/esp"] {
            let log = format!(
                "umount: {dir}/{name}: target is busy\nmounted at {dir}/{name}/EFI, \"{name}\"\n"
            );
            let mut c = Collector::new();
            c.learn_text(&log);
            let r = c.seal();
            let out = r.text(&log);
            let id = name.trim_end_matches("-01");
            assert_eq!(out.contains(id), !is_id, "{out}");
            assert_eq!(r.unredact(&out), log);
        }
    }
}
