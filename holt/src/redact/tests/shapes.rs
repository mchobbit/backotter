use super::super::shapes::{
    Login, ip_param_host, ip_spans, iqn_spans, json_names, leftovers, mail_spans, media_users,
    mount_logins, path_logins, raw_logins, text_logins, word_logins,
};
use super::*;

fn cut(s: &str, spans: &[(usize, usize)]) -> Vec<String> {
    spans.iter().map(|&(a, b)| s[a..b].to_string()).collect()
}

#[test]
fn e_mail_addresses() {
    for (s, want) in [
        ("zelda@example.org", &["zelda@example.org"][..]),
        (
            "To: <zelda.fitz+raid@mail.example.co.uk>.",
            &["zelda.fitz+raid@mail.example.co.uk"],
        ),
        ("ask zelda@example.org.", &["zelda@example.org"]),
        ("zelda@example.org\u{2019}s mail", &["zelda@example.org"]),
        (
            "zo\u{eb}@example.org, a@b.example;c@d.example",
            &["zo\u{eb}@example.org", "a@b.example", "c@d.example"],
        ),
        (
            "root@build.example.org:/usr/obj/sys",
            &["root@build.example.org"],
        ),
        (
            "/home/zelda@corp.example.com/Photos",
            &["zelda@corp.example.com"],
        ),
        ("https://zelda@example.org/dav", &["zelda@example.org"]),
        ("zelda@example.xn--p1ai", &["zelda@example.xn--p1ai"]),
        ("zelda@umac.mo", &["zelda@umac.mo"]),
        // Units, files, sysupdate's patterns, GRUB's locales.
        ("getty@tty1.service", &[]),
        ("gnomeos_@v.efi", &[]),
        ("nvidia-modules-%a_@v.raw.zst", &[]),
        ("v_@u.verity", &[]),
        ("kde-linux_@v.erofs.caibx", &[]),
        ("gnomeos_@v.usr", &[]),
        ("zelda_@example.org", &["zelda_@example.org"]),
        ("zelda@v.example", &["zelda@v.example"]),
        ("https://zelda:REDACTED@nas.example.org/x", &[]),
        (
            "https://zelda%40example.org:REDACTED@nas:8000/",
            &["zelda%40example.org"],
        ),
        (
            "https://cloud.example.net/dav/files/zelda%40example.org/",
            &["zelda%40example.org"],
        ),
        (
            "Linux version 6.12.38 (debian-kernel@lists.debian.org)",
            &[],
        ),
        ("used 100%40.example", &[]),
        ("ask linux-xfs@vger.kernel.org", &[]),
        ("zelda@lists.corp.example", &["zelda@lists.corp.example"]),
        ("boot/grub/locale/en@quot.mo", &[]),
        ("EFI/refind/icons/os_linux@2x.png", &[]),
        // ZFS snapshots, btrfs subvolumes, device paths, pseudonyms.
        ("rpool/ROOT/debian@before.upgrade", &[]),
        ("rpool@before.upgrade", &[]),
        (
            "tar: home/zelda@corp.example.com/.ssh: Cannot open",
            &["zelda@corp.example.com"],
        ),
        (
            "tar: home/zelda@corp.example.com: Cannot stat",
            &["zelda@corp.example.com"],
        ),
        (
            "subvol=@home/zelda@corp.example.com",
            &["zelda@corp.example.com"],
        ),
        ("zroot/ROOT/void@pre-mainline", &[]),
        ("rootflags=subvol=@home.old", &[]),
        ("<FS_TREE>/@/.snapshots/1/snapshot", &[]),
        ("/pci@0,0/pci1af4,2@4/blkdev@0,0:b", &[]),
        ("#1 SMP PREEMPT @1795256159", &[]),
        ("root@host1:/usr/obj/sys", &[]),
        // The BSD projects' build machines, in every install's kernel.
        (
            "NetBSD 11.1 (GENERIC) mkrepro@mkrepro.NetBSD.org:/usr/src/sys",
            &[],
        ),
        ("deraadt@amd64.openbsd.org:/usr/src/sys", &[]),
        ("root@releng1.nyi.freebsd.org:/usr/obj", &[]),
        // But someone's address there.
        ("zelda@freebsd.org", &["zelda@freebsd.org"]),
    ] {
        assert_eq!(cut(s, &mail_spans(s)), want, "{s}");
    }
}

#[test]
fn ip_addresses() {
    for (s, want) in [
        ("192.168.1.5", &["192.168.1.5"][..]),
        ("203.0.113.5:/export", &["203.0.113.5"]),
        ("//203.0.113.5/share", &["203.0.113.5"]),
        (
            "203.0.113.5:6789,203.0.113.6:6789:/",
            &["203.0.113.5", "203.0.113.6"],
        ),
        (
            "ro ip=203.0.113.10::203.0.113.1:255.255.255.192:zelda:eth0:off quiet",
            &["203.0.113.10", "203.0.113.1"],
        ),
        (
            "rw,vers=4.2,addr=203.0.113.5,clientaddr=10.0.0.9",
            &["203.0.113.5", "10.0.0.9"],
        ),
        ("rw=@203.0.113.0/24", &["203.0.113.0"]),
        (
            "/dev/disk/by-path/ip-203.0.113.5:3260-iscsi-x-lun-0",
            &["203.0.113.5"],
        ),
        ("[2001:db8::5]:/export", &["2001:db8::5"]),
        ("addr:2001:db8::7: refused", &["2001:db8::7"]),
        ("via:fe80::1%eth0", &["fe80::1"]),
        ("2001:db8:0:0:0:0:0:9/64", &["2001:db8:0:0:0:0:0:9"]),
        ("tried 2001:db8::5.", &["2001:db8::5"]),
        (
            "could not connect to 192.168.1.5Unable to find suitable address.",
            &["192.168.1.5"],
        ),
        ("2001:db8::5-2001:db8::9", &["2001:db8::5", "2001:db8::9"]),
        ("2001:db8::/32", &["2001:db8::"]),
        ("192.168.1.5-192.168.1.9", &["192.168.1.5", "192.168.1.9"]),
        ("netroot=iscsi:203.0.113.5::3260::x", &["203.0.113.5"]),
        (
            "rd.route=203.0.113.0/24:203.0.113.1:eth0",
            &["203.0.113.0", "203.0.113.1"],
        ),
        // Versions, and what every machine has.
        ("1:2.8.6.2", &[]),
        ("192.168.1.5Unable to go", &[]),
        ("amy:x:1000:1000::/home/amy:/bin/bash", &[]),
        ("2.8.6.2", &[]),
        ("25.01.01.40", &[]),
        ("/usr/lib/1.2.3.4/64", &[]),
        ("unzip-6.0.0.1", &[]),
        ("10.0.2.6-1", &[]),
        ("v10.0.2.6", &[]),
        ("127.0.0.1:8000 0.0.0.0:0 255.255.255.0 ::1", &[]),
        ("IPv4(0.0.0.0,0,DHCP)/IPv6([::]:<->[::]:,0,0)", &[]),
        // Other runs of hex digits and colons.
        ("52:54:00:12:34:56 0000:00:03.0 12:30:45", &[]),
        ("75f651e9:d640a5a9:c9fdc179:785e99b1", &[]),
        ("add::dec load::de1::a", &[]),
    ] {
        assert_eq!(cut(s, &ip_spans(s, false)), want, "{s}");
    }
    // Free text: nothing else needs to say so.
    let s = "dial 203.0.113.9: no route; tried 198.51.100.7.";
    assert_eq!(cut(s, &ip_spans(s, true)), ["203.0.113.9", "198.51.100.7"]);
    assert!(ip_spans(s, false).is_empty());
    assert!(ip_spans("cryptsetup 2.8.6.2, tini 0.21.8.2", true).is_empty());
}

#[test]
fn servers_and_login_names() {
    let l = |user: &str, host: &str| Login {
        user: Some(user.to_string()).filter(|u| !u.is_empty()),
        host: Some(host.to_string()).filter(|h| !h.is_empty()),
        ..Login::default()
    };
    let listed = |user: &str, host: &str| Login {
        list: true,
        ..l(user, host)
    };
    for (s, want) in [
        ("nas:/export", vec![l("", "nas")]),
        ("//nas/photos", vec![l("", "nas")]),
        ("zelda@nas:/home/zelda", vec![l("zelda", "nas")]),
        ("sshfs#zelda@nas:/", vec![l("zelda", "nas")]),
        (
            "https://zelda@cloud.example.org/dav",
            vec![l("zelda", "cloud.example.org")],
        ),
        (
            "10.0.0.5:6789,mon2:6789:/",
            vec![listed("", "10.0.0.5"), listed("", "mon2")],
        ),
        ("[2001:db8::5]:/export", vec![l("", "2001:db8::5")]),
        (
            "curlftpfs#zelda:<password>@ftp.example.org/pub",
            vec![l("zelda", "ftp.example.org")],
        ),
        ("/dev/sda:/dev/sdb", vec![]),
        ("UUID=3051-B739", vec![]),
        ("tank/home", vec![]),
        ("tmpfs", vec![]),
    ] {
        assert_eq!(mount_logins(s, false), want, "{s}");
    }
    assert_eq!(
        path_logins("GENERIC #0: root@oldbox:/usr/obj/sys"),
        [l("root", "oldbox")]
    );
    assert_eq!(path_logins("sftp:zelda@nas:bko"), [l("zelda", "nas")]);
    assert_eq!(path_logins("zelda@tower:tank/b"), [l("zelda", "tower")]);
    assert_eq!(
        path_logins("zelda@192.168.1.5:tank/b"),
        [l("zelda", "192.168.1.5")]
    );
    for s in [
        "rpool@zfs-auto-snap:daily-2026-12-22",
        "rpool/ROOT/oi@2026-12-22-10:00:00",
        "https://zelda:s3cret@nas:8000/zelda",
        "/pci@0,0/pci1022,1@4/disk@0,0:a",
    ] {
        assert!(path_logins(s).is_empty(), "{s}");
    }
    for (s, want) in [
        ("zelda@nas:photos", l("zelda", "nas")),
        ("sshfs#zelda@nas:", l("zelda", "nas")),
        ("zelda@[2001:db8::5]:photos", l("zelda", "2001:db8::5")),
        ("zelda@.cephfs=/", l("zelda", "")),
    ] {
        assert_eq!(mount_logins(s, true), [want], "{s}");
        assert!(mount_logins(s, false).is_empty(), "{s}");
    }
    assert!(path_logins("deraadt@amd64.openbsd.org:/usr/src").is_empty());
    assert!(path_logins("/@gnu/store id1,kdev@Abkodisk-0/b x@y:z").is_empty());
    assert_eq!(
        text_logins("Head \"https://zelda:s3cret@nas.example.org:8000/config\": 401"),
        [l("zelda", "nas.example.org")]
    );
    assert!(text_logins("see https://github.com/x/y and file:///etc/fstab").is_empty());
    let said = |user: &str, host: &str| Login {
        said: true,
        ..l(user, host)
    };
    assert_eq!(
        raw_logins("already locked by PID 4711 on oldbox by zelda (UID 1000, GID 1000)"),
        [said("zelda", "oldbox")]
    );
    assert_eq!(
        text_logins("restoring snapshot 79766175 of [/home] at 2026-12-22 by zelda@oldbox to /mnt"),
        [l("zelda", "oldbox")]
    );
    assert!(text_logins("replaced by another one, by hand").is_empty());
    for (s, want) in [
        (
            "ssh: Could not resolve hostname tower: Name or service not known",
            l("", "tower"),
        ),
        (
            "ssh: connect to host tower port 22: Connection refused",
            l("", "tower"),
        ),
        (
            "nfs: server tower not responding, still trying",
            l("", "tower"),
        ),
        (
            "zelda@tower: Permission denied (publickey).",
            l("zelda", "tower"),
        ),
        (
            "see https://zelda:REDACTED@github.com/x",
            l("zelda", "github.com"),
        ),
        ("see https://notdebian.org/x", l("", "notdebian.org")),
    ] {
        assert_eq!(text_logins(s), [want], "{s}");
    }
    assert!(
        text_logins("/etc/shadow: Permission denied, https://deb.debian.org/debian").is_empty()
    );
    for (s, want) in [
        ("nfsroot=castle:/export,ro", vec![l("", "castle")]),
        ("root=nfs:castle:/x", vec![l("", "castle")]),
        (
            "netroot=iscsi:zelda:<password>@castle::3260::iqn.x",
            vec![l("zelda", "castle")],
        ),
        ("netroot=iscsi:castle::3260::iqn.x", vec![l("", "castle")]),
        (
            "iscsi:zelda:<password>@castle::3260",
            vec![l("zelda", "castle")],
        ),
        ("rd.iscsi.username=zelda", vec![l("zelda", "")]),
        ("cifsuser=zelda", vec![l("zelda", "")]),
        ("root=cifs://castle/share", vec![l("", "castle")]),
        (
            "cifsroot=//castle/share,username=zelda,vers=3",
            vec![l("", "castle"), l("zelda", "")],
        ),
        ("root=nbd:castle:10809", vec![l("", "castle")]),
        ("user=1000", vec![]),
        (
            "inst.repo=http://boot.example.org/x",
            vec![l("", "boot.example.org")],
        ),
        (
            "https://zelda@cloud.example.org/x",
            vec![l("zelda", "cloud.example.org")],
        ),
        ("https://mirror.example.org/x", vec![]),
        ("nfsroot=/srv/x", vec![]),
        ("root=live:CDLABEL=X", vec![]),
        ("root=ZFS=rpool/ROOT/debian", vec![]),
    ] {
        assert_eq!(word_logins(s), want, "{s}");
    }
    assert_eq!(
        json_names(
            r#"[{"hostname":"tower","username": "zelda","uid":1000},{"hostname":null,"username":""#
        ),
        [l("", "tower"), l("", ""), l("zelda", ""), l("", "")]
    );
    assert_eq!(
        ip_param_host("ip=203.0.113.10::203.0.113.1:255.255.255.192:castle:eth0:off"),
        Some("castle")
    );
    assert_eq!(
        ip_param_host("ip=[2001:db8::a]::[fe80::1]:64:castle"),
        Some("castle")
    );
    assert_eq!(
        ip_param_host("ip=203.0.113.10::203.0.113.1:255.255.255.192::eth0:off"),
        None
    );
    assert_eq!(ip_param_host("ip=eth0:dhcp"), None);
}

#[test]
fn iscsi_names_and_udisks_folders() {
    for (s, want) in [
        (
            "/dev/disk/by-path/ip-203.0.113.5:3260-iscsi-iqn.2003-01.org.linux-iscsi.tower.x8664:sn.1234abcdef-lun-0-part1",
            &["iqn.2003-01.org.linux-iscsi.tower.x8664:sn.1234abcdef"][..],
        ),
        (
            "rd.iscsi.initiator=iqn.1994-05.com.example:abc quiet",
            &["iqn.1994-05.com.example:abc"],
        ),
        ("open-iscsi uniqn.2 iqn.", &[]),
    ] {
        assert_eq!(cut(s, &iqn_spans(s)), want, "{s}");
    }
    for (s, want) in [
        ("/run/media/zelda/Backup", vec![("zelda", true)]),
        ("/run/media/amy/My Disk", vec![("amy", true)]),
        ("/media/zelda/Backup", vec![("zelda", false)]),
        ("/media/zelda", vec![]),
        ("/media/zelda/", vec![]),
        ("/media/cdrom0/EFI", vec![]),
        ("/media/root-ro/mnt", vec![]),
        ("/media/usb1/x", vec![]),
        ("/run/media/mmcblk0p1/steamapps", vec![]),
        ("/run/media/system/Games", vec![]),
        ("/run/media/sda1/x", vec![]),
        ("/media/xvda1/apks", vec![]),
        ("/media/hda1/apks", vec![]),
        ("/media/sr0/apks", vec![]),
        ("/media/dm-0/x", vec![]),
        ("/usr/share/media/zelda/x", vec![]),
    ] {
        assert_eq!(media_users(s), want, "{s}");
    }
}

/// Every place a dump holds an address or a server in: one pseudonym each
/// everywhere, back to the original with `unredact`, and what names no one
/// (root, a version, a stock kernel's build machine) as it was.
#[test]
fn a_dumps_addresses_and_servers() {
    let d = parse(
        r#"{"os": {"id": "freebsd", "kernel_release": "15.1-CASTLE", "kernel_version": "FreeBSD 15.1 CASTLE: Mon Nov 2 2026 zelda@castle:/usr/obj/usr/src/amd64.amd64/sys/CASTLE"},
            "host": {"hostname": "castle"},
            "boot": {"cmdline": {"raw": "ro ip=203.0.113.10::203.0.113.1:255.255.255.192:castle.example.net:eth0:off BOOTIF=01-52-54-00-12-34-56 ifname=enx0050b6123456"},
                     "packages": {"cryptsetup": "2.8.6.2"}},
            "storage": {"mdadm_conf": {"arrays": [], "settings": {"mailaddr": "zelda@example.org", "mailfrom": "root"}},
              "fstab": [{"spec": "nas:/export/zelda", "file": "/mnt/a", "type": "nfs", "options": "ro"},
                        {"spec": "//files.example.net/zelda", "file": "/mnt/b", "type": "cifs", "options": "ro"},
                        {"spec": "203.0.113.77:/x", "file": "/mnt/nas", "type": "nfs4", "options": "ro"}],
              "mounts": [{"source": "nas:/export/zelda", "target": "/mnt/a", "fstype": "nfs", "options": "rw", "super_options": "rw,addr=192.168.1.5"}],
              "zfs": {"properties": {"org.znapzend:dst_a": "root@192.168.1.5:tank/b", "org.example:note": "ask zelda@example.org"}}}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    let t = r.pretty();
    for gone in [
        "zelda",
        "203.0.113",
        "192.168.1.5",
        "example.net",
        "example.org",
        "nas:/",
        "castle",
        "52-54-00-12-34-56",
        "0050b6123456",
    ] {
        assert!(!t.contains(gone), "{gone} is still in:\n{t}");
    }
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    let mail = s(&["storage", "mdadm_conf", "settings", "mailaddr"]);
    assert!(mail.starts_with("address"), "{mail}");
    assert_eq!(
        s(&["storage", "zfs", "properties", "org.example:note"]),
        format!("ask {mail}")
    );
    let nas = s(&["storage", "fstab", "0", "spec"]);
    assert!(
        nas.starts_with("host") && nas.contains(":/export/user"),
        "{nas}"
    );
    assert_eq!(s(&["storage", "mounts", "0", "source"]), nas);
    // A bare server name is a word elsewhere: the mount point stays.
    assert_eq!(s(&["storage", "fstab", "2", "file"]), "/mnt/nas");
    let ip = s(&["storage", "mounts", "0", "super_options"]).replace("rw,addr=", "");
    assert_eq!(
        s(&["storage", "zfs", "properties", "org.znapzend:dst_a"]),
        format!("root@{ip}:tank/b")
    );
    assert_eq!(
        s(&["storage", "mdadm_conf", "settings", "mailfrom"]),
        "root"
    );
    assert_eq!(s(&["boot", "packages", "cryptsetup"]), "2.8.6.2");
    assert_eq!(s(&["os", "id"]), "freebsd");
    // But for the CIFS mount's options.
    assert_eq!(red.unredact_value(&r).compact(), scrub_value(&d).compact());
    assert!(red.leaks(&t).is_empty() && leftovers(&t).is_empty(), "{t}");
    let shown = red.summary(true);
    assert!(
        shown.contains("e-mail and IP addresses: ") && shown.contains("zelda@example.org -> "),
        "{shown}"
    );
}

/// The names in the archiver's messages and in lines about mounts; a login
/// name that is an account's purpose, and a word that is a server's name
/// too, stay as words.
#[test]
fn names_in_free_text() {
    let mut c = Collector::new();
    let t = "unable to create lock: already locked by PID 4711 on oldbox by amy (UID 1000, GID 1000)\n\
             Fatal: Head \"https://backup:x@backup.example.org:8000/config\": dial 203.0.113.9: refused\n\
             snapshot 79766175 of [/home] at 2026-12-22 by zelda@tower\n\
             mount.nfs: access denied by server while mounting data:/export\n\
             backup of data failed; amyloid\n";
    c.learn_text(t);
    let r = c.seal();
    let out = r.text(t);
    for gone in [
        "oldbox",
        "by amy ",
        "backup.example.org",
        "203.0.113.9",
        "zelda",
        "tower",
        "data:/",
    ] {
        assert!(!out.contains(gone), "{gone} is still in:\n{out}");
    }
    assert!(out.contains("backup of data failed; amyloid\n"), "{out}");
    assert_eq!(r.unredact(&out), t.replace("backup:x@", "backup:REDACTED@"));
}

/// `leftovers` doesn't depend on what was learned.
#[test]
fn leftovers_are_found_unlearned() {
    let t = "{\n  \"type\": \"zelda@example.org\",\n  \"x\": \"getty@tty1.service 2.8.6.2 203.0.113.9:22\",\n  \"y\": \"zelda@example.org\"\n}";
    assert_eq!(leftovers(t), ["zelda@example.org", "203.0.113.9"]);
    assert!(leftovers("address1 host2:/x bc0000000001 127.0.0.1:8000").is_empty());
}

/// Each of a dump's other fields that names a server, a login name or a
/// network card, on its own (another field would teach the name): gone, and
/// back again with `unredact`.
#[test]
fn single_fields_that_name_someone() {
    let fstab = |spec: &str, ty: &str| {
        format!(
            r#"{{"storage": {{"fstab": [{{"spec": "{spec}", "file": "/mnt/x", "type": "{ty}", "options": "ro"}}]}}}}"#
        )
    };
    let cmdline = |raw: &str| format!(r#"{{"boot": {{"cmdline": {{"raw": "{raw}"}}}}}}"#);
    let zfs = |key: &str, value: &str| {
        format!(
            r#"{{"storage": {{"zfs": {{"datasets": [{{"properties": {{"{key}": {{"value": "{value}", "source": "local"}}}}}}]}}}}}}"#
        )
    };
    let mdadm = |key: &str, value: &str| {
        format!(r#"{{"storage": {{"mdadm_conf": {{"settings": {{"{key}": "{value}"}}}}}}}}"#)
    };
    let mount = |target: &str| {
        format!(
            r#"{{"storage": {{"mounts": [{{"source": "/dev/sdb1", "target": "{target}", "fstype": "ext4", "options": "rw"}}]}}}}"#
        )
    };
    for (d, kept) in [
        (fstab("zelda@tower:photos", "fuse.sshfs"), ":photos"),
        (fstab("//amy@tower/photos", "nfs"), "/photos"),
        (fstab("amy@tower:", "fuse.sshfs"), "@"),
        (fstab("10.0.0.5:6789,tower:6789:/", "ceph"), ":6789:/"),
        (fstab("tower,amy-mon,10.0.0.5:/", "ceph"), ":/"),
        (fstab("amy@.cephfs=/", "ceph"), "@.cephfs=/"),
        (
            fstab("curlftpfs#amy:PLACEHOLDER@tower/pub", "fuse"),
            "@host",
        ),
        (
            fstab("https://tower/dav/zelda%40example.org/", "davfs"),
            "/dav/address",
        ),
        (
            cmdline("root=cifs://tower/share cifsuser=amy cifspass=PLACEHOLDER"),
            "/share cifsuser=user",
        ),
        (
            cmdline("cifsroot=//tower/share,username=amy ip=dhcp"),
            "/share,username=user",
        ),
        (cmdline("root=nbd:tower:10809"), ":10809"),
        (
            cmdline(r#"netroot=\"iscsi:amy:PLACEHOLDER@tower::3260::iqn.2009-06.org.example:t\""#),
            "::3260::",
        ),
        (
            zfs("sharenfs", "-maproot=root tower laptop.example.org 203.0.113.5"),
            "-maproot=root host",
        ),
        (zfs("sharenfs", "rw=*.example.org"), "rw=*.host"),
        (cmdline("root=/dev/nfs nfsroot=tower:/srv/root,ro"), ":/srv/root,ro"),
        (cmdline("root=nfs:tower:/srv/root"), "root=nfs:"),
        (cmdline("netroot=iscsi:amy:PLACEHOLDER@tower::3260::iqn.2009-06.org.example:t"), "::3260::"),
        (cmdline("netroot=iscsi:tower::3260::iqn.2009-06.org.example:t"), "netroot=iscsi:"),
        (cmdline("rd.iscsi.username=amy rd.iscsi.in.username=zelda"), "rd.iscsi.in.username="),
        (cmdline("ds=nocloud-net;s=http://tower.example.org/ inst.repo=https://tower/x"), "inst.repo=https://"),
        (cmdline("ifname=boot:52:54:00:ab:cd:ef ip=boot:dhcp"), "ifname=boot:"),
        (cmdline("ip=eth0:dhcp:1500:52:54:00:ab:cd:ef net.ifnames=1"), "ip=eth0:dhcp:1500:"),
        (cmdline("ip=wlx525400abcdef:dhcp"), "ip=wlx"),
        (zfs("org.znapzend:dst_a", "zelda@tower:tank/b"), ":tank/b"),
        (zfs("org.example:src", "https://zelda@tower/x"), "https://"),
        (zfs("keylocation", "https://tower.example.org/tank.key"), "/tank.key"),
        (zfs("sharenfs", "rw=tower:amy.example.org:203.0.113.6,root=@203.0.113.0/24,no_subtree_check"), "/24,no_subtree_check"),
        (mdadm("mailaddr", "zelda"), "mailaddr"),
        (mdadm("mailaddr", "amy"), "mailaddr"),
        (mdadm("mailaddr", "amy@tower"), "@"),
        (mdadm("mailfrom", "Zelda <zelda@tower>"), "<"),
        (mount("/run/media/zelda/Backup"), "/Backup"),
        (mount("/run/media/amy/Backup"), "/run/media/"),
        (mount("/media/zelda/Backup"), "/media/"),
        (mount("/export/home/zelda"), "/export/home/"),
        (mount("/mnt/tank/home/amy"), "/mnt/tank/home/"),
        (
            r#"{"storage": {"btrfs": [{"subvolumes": [{"path": "<FS_TREE>/@home/amy/.cache"}, {"path": "@system/home/zelda/.snapshots"}]}]}}"#.to_string(),
            "/.cache",
        ),
        (
            r#"{"boot": {"efi": {"entries": [{"device_path": "PciRoot(0x0)/MAC()/IPv4()/Uri(http://tower.example.org/boot.efi)"}]}}}"#.to_string(),
            "/boot.efi)",
        ),
        (
            r#"{"storage": {"disks": [{"links": ["/dev/disk/by-path/ip-203.0.113.5:3260-iscsi-iqn.2003-01.org.linux-iscsi.tower.x8664:sn.12ab-lun-0"]}]}}"#.to_string(),
            "-lun-0",
        ),
    ] {
        let v = parse(&d).unwrap();
        let (r, red) = redact(&v);
        let t = r.compact();
        for gone in ["zelda", "Zelda", "tower", "amy", "203.0.113", "10.0.0.5", "example.org", "52:54", "525400abcdef", "linux-iscsi."] {
            assert!(!t.contains(gone), "{gone} of {d} in:\n{t}");
        }
        assert!(t.contains(kept), "{kept} of {d} not in:\n{t}");
        assert_eq!(red.unredact_value(&r).compact(), scrub_value(&v).compact(), "{d}");
        assert!(red.leaks(&t).is_empty(), "{:?} in:\n{t}", red.leaks(&t));
    }
    // What names no one, or a word: as it is.
    for d in [
        mdadm("mailaddr", "root"),
        mdadm("mailaddr", "root@localhost"),
        zfs("sharenfs", "rw,no_root_squash"),
        zfs("sharenfs", "-network 127.0.0.0 -mask 255.0.0.0"),
        zfs("sharenfs", "-network 127/8 -mask 0xff000000"),
        zfs("sharenfs", "rw=*.lan"),
        zfs("keylocation", "prompt"),
        zfs("origin", "rpool@zfs-auto-snap:daily-2026-12-22"),
        mount("/media/cdrom0"),
        mount("/usr/obj/home/zelda/src"),
        mount("/boot/home/config"),
        cmdline("root=live:CDLABEL=X ip=eth0:dhcp module.pass=1"),
        r#"{"boot": {"sysupdate": {"transfers": [{"source": {"path": "https://mirror.example.net/x/"}, "target": {"match_pattern": ["kde-linux_@v.erofs.caibx"]}}]}}}"#.to_string(),
    ] {
        let v = parse(&d).unwrap();
        assert_eq!(redact(&v).0.compact(), v.compact(), "{d}");
    }
}

/// A server or a login name that is a word too is replaced only where it is
/// a name: a subvolume, a bind mount, a folder and a command keep theirs.
#[test]
fn names_that_are_words() {
    let d = parse(
        r#"{"storage": {
              "fstab": [{"spec": "home:/export", "file": "/srv/a", "type": "nfs", "options": "ro"},
                        {"spec": "data:/export", "file": "/srv/b", "type": "nfs", "options": "ro"},
                        {"spec": "media@home:/x", "file": "/srv/c", "type": "fuse.sshfs", "options": "ro"},
                        {"spec": "UUID=6d1b0e3e-3a52-4d0c-9b0c-0c6f6a0d7c11", "file": "/home", "type": "btrfs", "options": "subvol=@home"}],
              "mounts": [{"source": "/data:/data", "target": "/media/cdrom", "fstype": "ext4", "options": "lowerdir=/home:/usr,subvol=/@home"}]}}"#,
    )
    .unwrap();
    let mut c = Collector::new();
    c.learn(&d);
    c.learn_text("rustic: restore@home:/x by restore@data, @home:/home");
    let r = c.seal();
    let t = r.value(&d);
    let s = |p: &[&str]| t.at(p).and_then(Value::as_str).unwrap().to_string();
    assert_eq!(s(&["storage", "fstab", "3", "options"]), "subvol=@home");
    assert_eq!(s(&["storage", "mounts", "0", "source"]), "/data:/data");
    assert_eq!(s(&["storage", "mounts", "0", "target"]), "/media/cdrom");
    assert_eq!(
        s(&["storage", "mounts", "0", "options"]),
        "lowerdir=/home:/usr,subvol=/@home"
    );
    let home = s(&["storage", "fstab", "0", "spec"]).replace(":/export", "");
    assert!(home.starts_with("host"), "{home}");
    assert_eq!(
        s(&["storage", "fstab", "2", "spec"]),
        format!("media@{home}:/x")
    );
    assert_eq!(
        r.text("ssh root@home; mounting home:/export; restore of data, @home:/home"),
        format!("ssh root@{home}; mounting {home}:/export; restore of data, @home:/home")
    );
}

/// A label that is an address has one pseudonym, so that LABEL= still finds
/// it; ten users' pseudonyms map back, a short name's among them.
#[test]
fn one_pseudonym_each_and_back() {
    let d = parse(
        r#"{"storage": {"fstab": [{"spec": "LABEL=zelda@example.org", "file": "/a", "type": "ext4", "options": "ro"}],
              "disks": [{"name": "sda", "partitions": [{"label": "zelda@example.org"}]}],
              "mdadm_conf": {"settings": {"mailaddr": "amy@example.org"}}}}"#,
    )
    .unwrap();
    let (r, red) = redact(&d);
    let s = |p: &[&str]| r.at(p).and_then(Value::as_str).unwrap().to_string();
    let label = s(&["storage", "disks", "0", "partitions", "0", "label"]);
    assert!(label.starts_with("label"), "{label}");
    assert_eq!(
        s(&["storage", "fstab", "0", "spec"]),
        format!("LABEL={label}")
    );
    assert!(s(&["storage", "mdadm_conf", "settings", "mailaddr"]).starts_with("address"));
    assert_eq!(
        red.entries
            .iter()
            .filter(|e| e.original == "zelda@example.org")
            .count(),
        1
    );
    assert_eq!(red.unredact_value(&r).compact(), d.compact());

    let mut t = String::from("locked by PID 1 on h1 by amy (UID 1000, GID 1000)\n");
    for u in [
        "impa", "link", "ganon", "epona", "tingle", "saria", "darunia", "nabooru", "malon", "talon",
    ] {
        t += &format!("locked by PID 1 on nas{u} by {u} (UID 1000, GID 1000)\n");
    }
    let mut c = Collector::new();
    c.learn_text(&t);
    let r = c.seal();
    let out = r.text(&t);
    assert!(
        out.contains(" by user1 ") && out.contains(" by user10 "),
        "{out}"
    );
    assert!(
        !out.contains("amy") && !out.contains("nas") && !out.contains("h1 "),
        "{out}"
    );
    assert_eq!(r.unredact(&out), t);
}

/// Text that is JSON: what follows an escape is found and replaced, and it
/// stays JSON.
#[test]
fn names_in_json_text() {
    let t = r#"{"stderr": "x\nzelda@example.org said\nlocked by zelda@oldbox\nnext\n203.0.113.9 down\tnas \u003clink@example.net\u003e amy@tower:a/b\namy@tower: Permission denied"}
[{"hostname":"castle","username":"ada","paths":["/"]}]
"#;
    let mut c = Collector::new();
    c.learn_text(t);
    let r = c.seal();
    let out = r.text(t);
    for gone in [
        "zelda",
        "oldbox",
        "203.0.113.9",
        "link@",
        "example",
        "amy",
        "tower",
        "castle",
        "ada",
    ] {
        assert!(!out.contains(gone), "{gone} in:\n{out}");
    }
    for l in out.lines() {
        parse(l).unwrap_or_else(|e| panic!("{}: {l}", e.message));
    }
    assert!(out.contains("next") && out.contains(" down"), "{out}");
    assert_eq!(r.unredact(&out), t);
    assert!(!r.entries.iter().any(|e| e.original.starts_with("nzelda")));
    assert_eq!(
        leftovers(r#""x\n203.0.113.9:22 \nzelda@example.org""#),
        ["203.0.113.9", "zelda@example.org"]
    );
    assert_eq!(r.text(r"\EFI\neon\grubx64.efi"), r"\EFI\neon\grubx64.efi");
}

/// A name beside a longer one that starts with it, and a login name beside
/// a server of the same name: each its own.
#[test]
fn names_within_names() {
    let t = "get http://nas:8000/x: refused\n\
             dial tcp: lookup nas.example.org on 203.0.113.53:53: no such host\n\
             see http://nas.example.org/x, https://pi@pi/x and pi@pi:/srv\n\
             locked by PID 1 on h1 by amy (UID 1, GID 1)\n\
             locked by PID 2 on h1 by amy.fitz (UID 2, GID 2)\n";
    let mut c = Collector::new();
    c.learn_text(t);
    let r = c.seal();
    let out = r.text(t);
    for gone in ["nas", "example.org", "amy", "fitz", "pi@", "@pi", " h1 "] {
        assert!(!out.contains(gone), "{gone} in:\n{out}");
    }
    let of = |name: &str| {
        let e = r.entries.iter().find(|e| e.original == name);
        e.map(|e| e.pseudonym.clone()).unwrap()
    };
    assert_ne!(of("nas"), of("nas.example.org"));
    assert!(
        out.contains(&format!("see http://{}/x", of("nas.example.org"))),
        "{out}"
    );
    assert_eq!(r.unredact(&out), t);
}

/// What ssh, the kernel, mount(8)'s helpers and restic say, each message on
/// its own.
#[test]
fn messages_that_name_a_server() {
    let mut left = Vec::new();
    for t in [
        "The authenticity of host 'tower (192.168.1.5)' can't be established.",
        "Warning: Permanently added 'tower' (ED25519) to the list of known hosts.",
        "Warning: Permanently added '[tower]:2222' (ED25519) to the list of known hosts.",
        "Host key for tower has changed and you have requested strict checking.",
        "Host key for [tower]:2222 has changed and you have requested strict checking.",
        "No RSA host key is known for [tower]:2222 and you have requested strict checking.",
        "nfs: server TOWER not responding, timed out",
        "NFS: server tower error: fileid changed",
        "CIFS: VFS: \\\\tower has not responded in 180 seconds. Reconnecting...",
        "restic forget --host=tower --prune",
        "curl: (6) Could not resolve host: tower",
        "[zelda@tower ~]$ restic backup",
        "[root@tower backup]# ls",
        "x509: certificate is valid for amy-nas, tower, not zelda-nas",
        "x509: certificate is valid for tower.corp, *.corp.example.org, not tower",
        "locked by PID 1 on tower by zelda@corp.example.com (UID 1000, GID 1000)",
        "locked by PID 1 on tower by CORP\\zelda (UID 1000, GID 1000)",
        "locked by PID 1 on tower by CORP\\amy (UID 1000, GID 1000)",
        "locked by PID 1 on TOWER by TOWER\\amy (UID 0, GID 0)",
        "locked by PID 1 on tower by NT AUTHORITY\\SYSTEM (UID 0, GID 0)",
        "snapshot 79766175 of [/srv] at 2026-12-22 by NT AUTHORITY\\SYSTEM@tower",
        "snapshot 79766175 of [/srv] at 2026-12-22 by TOWER\\zelda corp@tower",
        "x509: certificate is valid for fd12:3456:789a::5, not tower, 192.168.1.5",
        "x509: certificate is valid for 101 names, but none matched tower",
        "{\"username\":\"CORP\\\\zelda\"}\nworkgroup CORP",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\zelda@tower",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\amy@tower",
        r#"[{"hostname":"tower","username":"CORP\\zelda"},{"username": "CORP\\amy"}]"#,
        "MAILADDR zelda@lists.corp.example",
        "No ED25519 host key is known for tower and you have requested strict checking.",
        "Connection to tower closed by remote host.",
        "zelda@tower's password: ",
        "+ ssh amy@tower zfs receive tank/b",
        "amy@tower:~$ restic backup",
        "MAILADDR amy@tower",
        "Linux version 6.12.0 (amy@tower) (gcc 14.2.0)",
        "mount error(113): could not connect to 192.168.1.5Unable to find suitable address.",
        "mount error: could not resolve address for tower: Unknown error",
        "mount.nfs: Failed to resolve server tower: Name or service not known",
        "lockd: server tower not responding, timed out",
        "dial tcp: lookup tower: no such host",
        "Is there a repository at the following location?\nsftp:tower:/srv/restic",
        "snapshots for (host [tower], paths [/srv]):",
        "no snapshot matched given filter (Paths:[] Tags:[] Hosts:[tower])",
        "restic forget --host tower --prune",
        "MAC=52:54:00:12:34:56:00:11:22:33:44:55:08:00 SRC=203.0.113.9 DST=192.168.1.5",
        "authenticated 52:54:00:12:34:56: ok",
        "(addr:52:54:00:12:34:56, vlan:0), mac:52:54:00:12:34:56",
        "client-id 01:52:54:00:12:34:56",
    ] {
        let mut c = Collector::new();
        c.learn_text(t);
        let r = c.seal();
        let out = r.text(t);
        for gone in [
            "tower",
            "TOWER",
            "corp",
            "CORP",
            "zelda",
            "amy",
            "192.168",
            "fd12",
            "789a",
            "203.0",
            "52:54:00:12",
            "11:22:33",
        ] {
            if out.contains(gone) {
                left.push(format!("{gone} in: {out}"));
            }
        }
        assert_eq!(r.unredact(&out), t);
        assert!(r.leaks(&out).is_empty(), "{out}");
    }
    assert!(left.is_empty(), "{}", left.join("\n"));
    // What names no one.
    for t in [
        "Error: /mnt/etc/systemd/system/x.wants/getty@tty1.service: Permission denied (os error 13)",
        "systemd-cryptsetup@luks.service: Permission denied",
        "/mnt/@home: Permission denied",
        "stopped by getty@tty1.service now",
        "dockerd --host=unix:///run/docker.sock, unix:///run/x --host=fd://",
        "valid for: see x, retrying, [a@b c, stopped by NT AUTHORITY now",
        "see: https://openzfs.github.io/openzfs-docs/msg/ZFS-8000-9P",
        "ostree-image-signed:docker://ghcr.io/ublue-os/bazzite:stable",
        "  -H, --host HOST  only this machine's",
        "  -H, --host host  only this machine's",
        "http://download.proxmox.com/debian/pve and docker://registry.redhat.io/x",
        "Linux version 6.12.57 (debian-kernel@lists.debian.org) (gcc 14)",
        "Linux version 6.7.0-zen3-1-zen (linux-zen@archlinux) (gcc 13), vmlinuz-linux-zen",
        "Linux version 6.8.4-2-pve (build@proxmox) (gcc 12), /lib/modules/x/build",
        "Connection to the server was lost",
        "sftp: command not found",
        "Linux version 6.8.0 (buildd@lcy02-amd64-047) (gcc 13)",
        "cp /media/xvda1/apks",
        "MD5:aa:bb:cc:dd:ee:ff:00:11:22:33:44:55:66:77:88:99 at 12:34:56",
    ] {
        let mut c = Collector::new();
        c.learn_text(t);
        assert_eq!(c.seal().text(t), t);
    }
}

/// A machine called "home" in restic's JSON takes no /home with it, and a
/// login name too short to be a word is replaced in a plan's env.
#[test]
fn short_and_common_names() {
    let t = r#"[{"hostname":"home","username":"backup"}]"#;
    let mut c = Collector::new();
    c.learn_text(t);
    c.learn_login(Some("amy"), Some("nas"));
    let r = c.seal();
    assert_eq!(r.text("/home on /mnt/home"), "/home on /mnt/home");
    let out = r.text(t);
    assert!(!out.contains("home") && out.contains("backup"), "{out}");
    let t = r#"[{"hostname":"home.lan","username":"backup"}] /home on /mnt/home"#;
    let mut lan = Collector::new();
    lan.learn_text(t);
    let out = lan.seal().text(t);
    assert!(
        !out.contains("home.lan") && out.ends_with(" /home on /mnt/home"),
        "{out}"
    );
    // A folder named after the user of another.
    let t = "/media/amy/usb on /media/amy-nas";
    let mut media = Collector::new();
    media.learn_text(t);
    assert_eq!(media.seal().text(t), "/media/user1/usb on /media/user1-nas");
    let env = r#"OPENDAL_USER=amy ["OPENDAL_USER","amy"] ["OPENDAL_USER", "amy"]"#;
    assert!(!r.text(env).contains("amy"), "{}", r.text(env));
    assert_eq!(r.text("amyloid"), "amyloid");
}

/// A line's end in a JSON string is no domain's backslash, nor is what
/// follows a certificate's names one of them.
#[test]
fn an_escape_is_no_domains_backslash() {
    let t = r#"{"text":"reset by peer\nzelda@tower: Permission denied\nzelda@tower: Permission denied"}"#;
    let mut c = Collector::new();
    c.learn_text(t);
    let r = c.seal();
    let out = r.text(t);
    assert!(out.contains(r"reset by peer\nuser1@host1: "), "{out}");
    assert!(out.contains(r"denied\nuser1@host1: "), "{out}");
    parse(&out).unwrap();
    assert_eq!(r.unredact(&out), t);
    let mut c = Collector::new();
    c.learn_text("certificate is valid for tower, not amy-nas, retrying, giving up");
    let out = c.seal().text("not retrying, amy-nas, tower");
    assert_eq!(out, "not retrying, host2, tower");
}

/// A domain's backslash is no JSON escape: `CORP\\nancy` is nancy, on a line
/// of its own as in JSON.
#[test]
fn a_domains_backslash() {
    let mut left = Vec::new();
    for t in [
        "locked by PID 1 on nas by CORP\\nancy (UID 1000, GID 1000)",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\nancy@nas",
        r#"{"username":"CORP\\nancy","hostname":"nas"}"#,
        "CIFS: VFS: \\\\nas has not responded in 180 seconds. Reconnecting...",
        r#"{"stderr":"locked by PID 1 on nas by CORP\\nancy (UID 1, GID 1)\nnext"}"#,
    ] {
        let mut c = Collector::new();
        c.learn_text(t);
        let r = c.seal();
        let out = r.text(t);
        for gone in ["nas", "ancy", "CORP"] {
            if out.contains(gone) {
                left.push(format!("{gone} in: {out}"));
            }
        }
        assert_eq!(r.unredact(&out), t);
        if t.starts_with('{') {
            parse(&out).unwrap();
        }
    }
    assert!(left.is_empty(), "{}", left.join("\n"));
}
