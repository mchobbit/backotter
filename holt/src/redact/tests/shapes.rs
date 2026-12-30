use super::super::shapes::{
    Login, SAID_BEFORE, ip_param_host, ip_spans, iqn_spans, json_names, leftovers, mail_spans,
    media_users, mount_logins, opened, path_logins, private_host, raw_logins, text_logins,
    word_logins,
};
use super::*;

/// `finder` finds exactly what stands between « and » in each of `rows`.
fn check_spans(finder: impl Fn(&str) -> Vec<(usize, usize)>, rows: &[&str]) {
    // autorewritten
    for row in rows {
        let mut text = row.replace(['«', '»'], "");
        let mut spans = finder(&text);
        spans.sort_unstable();
        for (start, end) in spans.into_iter().rev() {
            text.insert(end, '»');
            text.insert(start, '«');
        }
        assert_eq!(text, *row);
    }
}

/// What `finder` finds in `text`, in its order.
fn found(finder: impl Fn(&str) -> Vec<(usize, usize)>, text: &str) -> Vec<&str> {
    let spans = finder(text).into_iter();
    spans.map(|(start, end)| &text[start..end]).collect()
}

/// USER@HOST for each login: `zelda@` has no server, `@` neither.  A name
/// that is there but empty is `""`.
fn shown(logins: &[Login]) -> String {
    // autorewritten
    let one = |login: &Login| {
        let [user, host] = [&login.user, &login.host].map(|name| match name.as_deref() {
            Some("") => "\"\"",
            name => name.unwrap_or(""),
        });
        let said = if login.said { " (said)" } else { "" };
        let list = if login.list { " (list)" } else { "" };
        format!("{user}@{host}{said}{list}")
    };
    logins.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// `finder` finds in each row's text its logins, as `shown`, in that order.
fn check_logins(finder: impl Fn(&str) -> Vec<Login>, rows: &[(&str, &str)]) {
    for (text, want) in rows {
        assert_eq!(shown(&finder(text)), *want, "{text}");
    }
}

#[test]
fn e_mail_addresses() {
    // autorewritten
    check_spans(
        mail_spans,
        &[
            "«zelda@example.org»",
            "To: <«zelda.fitz+raid_1-b@mail.example.co.uk»>.",
            "«ZELDA@EXAMPLE.ORG»",
            // What ends a sentence, or a word.
            "ask «zelda@example.org».",
            "ask «zelda@example.org»... or «amy@example.org»-",
            "«a@b.example»;«c@d.example»,«a@b.example»",
            // Letters that aren't ASCII, in it and beside it.
            "«zoë@exämple.örg»",
            "«zelda@example.org»’s mail",
            "→«zelda@example.org»←",
            // The top-level domain: two letters or more, or an encoded one.
            "«zelda@example.me»",
            "«zelda@example.xn--p1ai» «zelda@example.XN--P1AI»",
            "zelda@example.o zelda@example.org2 zelda@example.x-y zelda@10.0.0.5",
            // Its lower case has a dot of its own.
            "zelda@example.\u{130}x",
            // Every part of the domain holds something, and there are two.
            "zelda@tower zelda@.org zelda@example..org zelda@ @",
            "@example.org",
            // One address doesn't start in the one before.
            "«a@b.org»@c.org «a%40b.org»@c.org «a@b.org»%40c.org",
            // In a path, a URL or a build's name.
            "«root@build.example.org»:/usr/obj/sys",
            "/home/«zelda@corp.example.com»/Photos",
            "https://«zelda@example.org»/dav",
            "https://«zelda%40example.org»:REDACTED@nas:8000/",
            "https://cloud.example.net/dav/files/«zelda%40example.org»/",
            "«amy%zelda@example.org»",
            "zelda%41example.org zelda%4 used 100%40.example %",
            // The password that is hidden already.
            "https://zelda:REDACTED@nas.example.org/x",
            "«redacted@example.org» «xREDACTED@example.org»",
            // Btrfs, devices, a kernel's date.
            "<FS_TREE>/@/.snapshots/1/snapshot",
            "/pci@0,0/pci1af4,2@4/blkdev@0,0:b",
            "#1 SMP PREEMPT @1795256159",
        ],
    );
}

#[test]
fn units_and_files_are_no_addresses() {
    // autorewritten
    let endings = "service socket device mount automount swap target path timer slice scope \
        efi extra raw verity img iso xz gz zst erofs squashfs png jpg svg icns bmp conf cfg txt \
        log json bak old orig snap backup update upgrade";
    for ending in endings.split_whitespace() {
        let upper = ending.to_uppercase();
        check_spans(
            mail_spans,
            &[
                &format!("getty@tty1.{ending}"),
                &format!("getty@tty1.{upper}"),
                &format!("«getty@{ending}.example»"),
            ],
        );
    }
    // GRUB's locale files; .mo is a country's domain too.
    for script in "quot boldquot piglatin arabic cyrillic greek hebrew latin euro".split(' ') {
        check_spans(
            mail_spans,
            &[
                &format!("boot/grub/locale/en@{script}.mo"),
                &format!("en@{script}.MO"),
                &format!("«en@{script}.example»"),
                &format!("«en@x.{script}.mo»"),
            ],
        );
    }
    check_spans(mail_spans, &["«zelda@umac.mo»"]);
}

#[test]
fn sysupdate_patterns_are_no_addresses() {
    // autorewritten
    for letter in "vufagrtmsdlh".chars() {
        for separator in ['_', '-', '.'] {
            let pattern = format!("kde-linux{separator}@{letter}.erofs.caibx");
            check_spans(mail_spans, &[&pattern]);
        }
    }
    check_spans(
        mail_spans,
        &[
            "gnomeos_@v.efi nvidia-modules-%a_@v.raw.zst v_@u.verity",
            // Another letter, two, or no separator before it.
            "«linux_@x.example» «linux_@vv.example» «linux_@ü.example»",
            "«zelda@v.example» «zelda_@example.org»",
        ],
    );
}

#[test]
fn snapshots_are_no_addresses() {
    // autorewritten
    check_spans(
        mail_spans,
        &[
            "rpool/ROOT/debian@before.trip",
            "send 'rpool/home@my.trip', origin=rpool/x@my.trip",
            "srv/home/zelda@my.trip",
            "rpool/zoë@my.trip",
            // Without a folder it could be anyone's.
            "«rpool@before.trip»",
            // A home directory's name goes on, or its path starts at / or home/.
            "rpool/«zelda@corp.example.com»/x",
            "/export/home/«zelda@corp.example.com»: gone",
            "tar: home/«zelda@corp.example.com»/.ssh: Cannot open",
            "tar: home/«zelda@corp.example.com»: Cannot stat",
            "subvol=@home/«zelda@corp.example.com»",
        ],
    );
    // Its word starts after any of these, not with the path before it.
    for apart in " \t\"'`=:,;|<>()[]{}".chars() {
        check_spans(mail_spans, &[&format!("/x{apart}rpool/debian@my.trip")]);
    }
    check_spans(mail_spans, &["/x+rpool/«zelda@my.trip» /é/«zelda@my.trip»"]);
}

#[test]
fn a_projects_machines_and_lists_are_no_addresses() {
    // autorewritten
    check_spans(
        mail_spans,
        &[
            "root@releng1.nyi.freebsd.org:/usr/obj",
            "mkrepro@mkrepro.NetBSD.org:/usr/src/sys",
            "deraadt@amd64.openbsd.org:/usr/src/sys",
            "root@www.dragonflybsd.org:/usr/obj",
            "root@www.shiningsilence.com:/usr/obj",
            // Someone's address there.
            "«zelda@freebsd.org» «zelda@shiningsilence.com»",
            "Linux version 6.12.38 (debian-kernel@lists.debian.org)",
            "ask linux-xfs@vger.kernel.org",
            "«zelda@lists.corp.example» «zelda@vger.corp.example»",
            "«zelda@listsx.debian.org» «zelda@bugs.debian.org»",
        ],
    );
}

/// What says that four numbers are an address, where they could be a version.
#[test]
fn ipv4_addresses() {
    // autorewritten
    let in_dump = |s: &str| ip_spans(s, false);
    check_spans(
        in_dump,
        &[
            // Nothing does.
            "2.8.6.2 203.0.113.5 (203.0.113.5) x:203.0.113.5 203.0.113.5:x 203.0.113.5:",
            // Before it.
            "addr=«203.0.113.5» rw=@«203.0.113.5» [«203.0.113.5»] //«203.0.113.5»/share",
            "/dev/disk/by-path/ip-«203.0.113.5»:3260-iscsi-x ip-«203.0.113.5»",
            "zip-203.0.113.5 /203.0.113.5",
            // After it: a path, a port, a mask.
            "«203.0.113.5»:/export «203.0.113.5»:7 «203.0.113.5»:22 «203.0.113.0»/24 «203.0.113.0»/8",
            "203.0.113.0/123 203.0.113.0/x 203.0.113.0/ /usr/lib/1.2.3.4/64",
            "«203.0.113.5»:6789,«203.0.113.6»:6789:/",
            // A field of the same word.
            "ro ip=«203.0.113.10»::«203.0.113.1»:255.255.255.192:zelda:eth0:off quiet",
            "rd.route=«203.0.113.0»/24:«203.0.113.1»:eth0",
            "a=b 1:2.8.6.2 a=\"1:2.8.6.2\" a='1:2.8.6.2' 1:2.8.6.2=x",
            "netroot=iscsi:«203.0.113.5»::3260::x",
            // Private ranges, to their ends.
            "«10.0.0.1» «172.16.0.1» «172.31.255.254» 172.15.0.1 172.32.0.1",
            "«192.168.1.5» 192.169.1.5 «169.254.1.1» 169.253.1.1",
            "«100.64.0.1» «100.127.255.254» 100.63.0.1 100.128.0.1 101.64.0.1",
            // What every machine has.
            "=0.0.0.0 =0.1.2.3 =127.0.0.1 =127.1.2.3 =255.255.255.0 =255.1.2.3",
            "=«223.0.0.1» =224.0.0.251 =239.255.255.250 =«240.0.0.1»",
            "127.0.0.1:8000 0.0.0.0:0",
        ],
    );
}

#[test]
fn ipv4_addresses_are_words() {
    // autorewritten
    let in_dump = |s: &str| ip_spans(s, false);
    check_spans(
        in_dump,
        &[
            "tried «10.0.0.5». Then «10.0.0.6»... →«10.0.0.7»←",
            // Part of a name or a version.
            "v10.0.0.5 é10.0.0.5 _10.0.0.5 +10.0.0.5 ~10.0.0.5 -10.0.0.5 .10.0.0.5",
            "10.0.0.5v 10.0.0.5é 10.0.0.5_ 10.0.0.5+b1 10.0.0.5~rc1 10.0.0.5-1 10.0.0.5.6",
            "10.0.0 10.0.0.256 10.0.0.05 10..0.0.5 25.01.01.40",
            // A range, and what isn't one.
            "«192.168.1.5»-«192.168.1.9»",
            "from «192.168.1.5»-«192.168.1.9». «192.168.1.5».-«192.168.1.9»",
            "192.168.1.5-1.9 1.5-192.168.1.9 192.168.1.5-9",
            // mount.cifs leaves out the space.
            "could not connect to «192.168.1.5»Unable to find suitable address.",
            "192.168.1.5Unable to go",
        ],
    );
}

/// In free text a number larger than a version's says it.
#[test]
fn ipv4_addresses_in_free_text() {
    // autorewritten
    check_spans(
        |s| ip_spans(s, true),
        &[
            "dial «203.0.113.9»: no route; tried «198.51.100.7».",
            "«32.1.1.1» «1.32.1.1» «1.1.32.1» «1.1.1.32» 31.31.31.31",
            "cryptsetup 2.8.6.2, tini 0.21.8.2",
            "v203.0.113.9 203.0.113.9-1 255.255.255.192 127.0.0.53 224.0.0.251",
        ],
    );
}

#[test]
fn ipv6_addresses() {
    // autorewritten
    let in_dump = |s: &str| ip_spans(s, false);
    check_spans(
        in_dump,
        &[
            "[«2001:db8::5»]:/export «2001:DB8::A5»,«2001:db8:0:0:0:0:0:9»/64",
            // The text's colons and full stop.
            "addr:«2001:db8::7»: refused; tried «2001:db8::5». →«2001:db8::5»←",
            "«2001:db8::» x «::5:1»",
            "x:::5:1 2001:db8::: 2001:db8::5::: ::: :",
            // The word before it may end in hex digits.
            "via:«fe80::1»%eth0 interface:«fe80::1» é:«fe80::1»",
            "«2001:db8::5»-«2001:db8::9»",
            // Part of a name.
            "2001:db8::5g 2001:db8::5é 2001:db8::5_ 2001:db8::5+ 2001:db8::5~",
            "2001:db8::5.example 2001:db8::5.7 .2001:db8::5 x::5:1 _::5:1 +::5:1 ~::5:1",
            // A prefix, and passwd's numbers.
            "«2001:db8::»/32 amy:x:1000:1000::/home/amy:/bin/bash 2001:db8::/",
            "«2001:db8::5»/x",
            // Too short, or without a digit.
            "5:: ::5 «1::2» add::dec load::de1::a «add::dec1»",
            // What every machine has.
            "::1 0::1 :: 0::0 ff02::1 ff02::fb",
            "IPv4(0.0.0.0,0,DHCP)/IPv6([::]:<->[::]:,0,0)",
            // MACs, PCI addresses, times, md's UUIDs.
            "52:54:00:12:34:56 0000:00:03.0 12:30:45 75f651e9:d640a5a9:c9fdc179:785e99b1",
        ],
    );
}

#[test]
fn ip_addresses_come_by_kind_and_as_often_as_they_stand() {
    // autorewritten
    let text = "2001:db8::5 10.0.0.6 10.0.0.5 2001:db8::4 10.0.0.6 10.0.0.7";
    let want = [
        "10.0.0.6",
        "10.0.0.5",
        "10.0.0.6",
        "10.0.0.7",
        "2001:db8::5",
        "2001:db8::4",
    ];
    assert_eq!(found(|s| ip_spans(s, false), text), want);
}

#[test]
fn iscsi_names() {
    // autorewritten
    check_spans(
        iqn_spans,
        &[
            "/dev/disk/by-path/ip-203.0.113.5:3260-iscsi-«iqn.2003-01.org.linux-iscsi.tower.x8664:sn.1234abcdef»-lun-0-part1",
            "rd.iscsi.initiator=«iqn.1994-05.com.example:abc» quiet",
            // What ends one.
            "'«iqn.2003-01.org:a»' \"«iqn.2003-01.org:b»\" («iqn.2003-01.org:c»)«iqn.2003-01.org:d»(",
            "«iqn.2003-01.org:a»,«iqn.2003-01.org:b»/x «iqn.2003-01.org:c»\\n(",
            "«iqn.2003-01.org:a»: gone; «iqn.2003-01.org»... «iqn.2003-01.org:é»",
            // Not a word of its own, or no date after it.
            "uniqn.2003-01.org éiqn.2003-01.org 1iqn.2003-01.org",
            "open-iscsi iqn. iqn.x iqn.٣ IQN.2003-01.org iqn",
        ],
    );
    // One in another's name is one too.
    assert_eq!(
        found(iqn_spans, "iqn.2003-01.org:iqn.2004-01.org"),
        ["iqn.2003-01.org:iqn.2004-01.org", "iqn.2004-01.org"]
    );
}

#[test]
fn public_sites_and_build_machines_are_no_ones() {
    // autorewritten
    let sites = "almalinux.org alpinelinux.org archlinux.org centos.org debian.org devuan.org \
        docker.io fedoraproject.org freebsd.org freedesktop.org gentoo.org getsol.us ghcr.io \
        github.com gitlab.com gnome.org gnu.org illumos.org kali.org kde.org kernel.org \
        launchpad.net linuxmint.com mageia.org netbsd.org nixos.org openbsd.org opensuse.org \
        openzfs.github.io openzfs.org proxmox.com quay.io redhat.com redhat.io rockylinux.org \
        systemd.io ubuntu.com vanillaos.org voidlinux.org restic.net restic.readthedocs.io \
        rustic.cli.rs";
    for site in sites.split_whitespace() {
        assert!(!private_host(site), "{site}");
        assert!(!private_host(&site.to_uppercase()), "{site}");
        assert!(!private_host(&format!("deb.x.{site}")), "{site}");
        assert!(private_host(&format!("not{site}")), "{site}");
        assert!(private_host(&format!("{site}.lan")), "{site}");
    }
    for no_ones in ["", "C", "pkgbox.dragonflybsd.org", "WWW.shiningsilence.com"] {
        assert!(!private_host(no_ones), "{no_ones}");
    }
    for own in ["pc", "tower", "nas.example.org", "203.0.113.5", "github.io"] {
        assert!(private_host(own), "{own}");
    }
    for own in ["shiningsilence.com", "dragonflybsd.org", "readthedocs.io"] {
        assert!(private_host(own), "{own}");
    }
}

#[test]
fn servers_of_mounts() {
    // autorewritten
    let rows = [
        // NFS, sshfs
        ("nas:/export", "@nas"),
        ("zelda@nas:/home/zelda", "zelda@nas"),
        ("[2001:db8::5]:/export", "@2001:db8::5"),
        ("2001:db8::5:/export", "@2001:db8::5"),
        ("zelda@[2001:db8::5]:/export", "zelda@2001:db8::5"),
        ("my_nas:/zoë", "@my_nas"),
        // FUSE's kind before it
        ("sshfs#zelda@nas:/", "zelda@nas"),
        ("#nas:/export", "@nas"),
        ("ssh-fs#nas:/export", ""),
        // Ceph's monitors
        ("10.0.0.5:6789,mon2:/", "@10.0.0.5 (list), @mon2 (list)"),
        ("[2001:db8::5]:3300,a:/", "@2001:db8::5 (list), @a (list)"),
        ("tower,:/", "@tower (list)"),
        // CIFS
        ("//nas/photos", "@nas"),
        ("//zelda@nas", "zelda@nas"),
        ("//fe80::1/photos", "@fe80::1"),
        // URLs
        (
            "https://zelda@cloud.example.org/dav",
            "zelda@cloud.example.org",
        ),
        ("davfs#https://nas:8443/dav:/x", "@nas"),
        ("https://zelda:p@w@nas/dav", "zelda@nas"),
        ("https://REDACTED@nas/dav", "@nas"),
        ("https://zelda:REDACTED@nas/dav", "zelda@nas"),
        (
            "curlftpfs#zelda:<password>@ftp.example.org/pub:/x",
            "zelda@ftp.example.org",
        ),
        ("curlftpfs#ftp://nas/pub", "@nas"),
        // No server's name, and no login name
        ("//n$s/photos", ""),
        ("//z$lda@nas/photos", "@nas"),
        ("//:80/photos", ""),
        // Devices, datasets, words
        ("/dev/sda:/dev/sdb", ""),
        ("/data:/data", ""),
        ("a=b:/x", ""),
        ("my nas:/x", ""),
        ("/data,b:/x", ""),
        ("a=b,c:/x", ""),
        ("my nas,c:/x", ""),
        ("UUID=3051-B739", ""),
        ("tank/home", ""),
        ("tmpfs", ""),
        ("", ""),
    ];
    check_logins(|s| mount_logins(s, false), &rows);
    check_logins(|s| mount_logins(s, true), &rows);
}

/// Forms that are something else where the mount isn't a network one.
#[test]
fn servers_of_network_mounts() {
    // autorewritten
    let rows = [
        // sshfs's folder under the home directory
        ("zelda@nas:photos", "zelda@nas"),
        ("sshfs#zelda@nas:", "zelda@nas"),
        ("zelda@[2001:db8::5]:photos", "zelda@2001:db8::5"),
        ("zelda@nas", ""),
        ("nas:photos", ""),
        ("x/zelda@nas:photos", ""),
        ("x=zelda@nas:photos", ""),
        ("my zelda@nas:photos", ""),
        ("x,zelda@nas:photos", ""),
        // Ceph's login name
        ("zelda@.cephfs=/", "zelda@"),
        ("zelda@0123-ab.cephfs=/volumes/x:/y", "zelda@"),
        (".cephfs=/", ""),
    ];
    check_logins(|s| mount_logins(s, true), &rows);
    for (source, _) in rows {
        assert_eq!(mount_logins(source, false), [], "{source}");
    }
}

#[test]
fn logins_before_a_path() {
    // autorewritten
    check_logins(
        path_logins,
        &[
            ("GENERIC #0: root@oldbox:/usr/obj/sys", "root@oldbox"),
            ("https://zelda@nas:/x", "zelda@nas"),
            ("zoë@tower:/x→", "zoë@tower"),
            (
                "zelda@tower:/a amy@nas:/b zelda@tower:/c",
                "zelda@tower, amy@nas, zelda@tower",
            ),
            ("sftp:zelda@nas:bko", "zelda@nas"),
            ("ftp:zelda@nas:bko x@y:z", ""),
            // A name of neither kind.
            ("@nas:/x /@gnu/store id1,kdev@Abkodisk-0/b", ""),
            ("zelda@:/x REDACTED@nas:/x", "zelda@, @nas"),
            ("zelda@nas zelda@nas/x zelda@nas :/x", ""),
            // A build's machine that is a BSD project's.
            ("deraadt@amd64.openbsd.org:/usr/src", ""),
        ],
    );
}

#[test]
fn logins_before_a_dataset() {
    // autorewritten
    check_logins(
        path_logins,
        &[
            ("zelda@tower:tank/b", "zelda@tower"),
            ("zelda@192.168.1.5:tank/b", "zelda@192.168.1.5"),
            ("zelda@2001-x:tank/b zelda@192.168.1:tank/b", ""),
            // What may stand before one.
            (
                "a@h:t/b \"b@h:t/b\" 'c@h:t/b' x=d@h:t/b,e@h:t/b",
                "a@h, b@h, c@h, d@h, e@h",
            ),
            ("(a@h:t/b [b@h:t/b <c@h:t/b", "a@h, b@h, c@h"),
            ("/a@h:t/b :b@h:t/b ;c@h:t/b", ""),
            // The '/' is in the same word.
            ("a@h:tank b@h:tank /x \"c@h:tank\"/x 'd@h:tank'/x", ""),
            // Snapshots, a URL's password and port, a device.
            ("rpool@zfs-auto-snap:daily-2026-12-22", ""),
            ("rpool/ROOT/oi@2026-12-22-10:00:00", ""),
            ("https://zelda:s3cret@nas:8000/zelda zelda@nas:8000/x", ""),
            ("/pci@0,0/pci1022,1@4/disk@0,0:a/b", ""),
        ],
    );
}

#[test]
fn logins_of_a_kernel_command_line() {
    // autorewritten
    check_logins(
        word_logins,
        &[
            ("nfsroot=castle:/export,ro", "@castle"),
            ("root=nfs:castle:/x", "@castle"),
            ("root=nfs4:zelda@castle:/x", "zelda@castle"),
            ("netroot=nfs:castle:/x", "@castle"),
            ("netroot=nfs4:castle:/x", "@castle"),
            ("nfsroot=/srv/x", ""),
            ("xnfsroot=castle:/x", ""),
            // Not a network mount's own forms.
            ("nfsroot=zelda@castle:x", ""),
            // CIFS
            ("cifsroot=//castle/share", "@castle"),
            (
                "cifsroot=//castle/share,username=zelda,vers=3,user=amy",
                "@castle, zelda@, amy@",
            ),
            ("cifsuser=zelda", "zelda@"),
            ("user=1000", ""),
            // iSCSI and NBD
            ("netroot=iscsi:castle::3260::iqn.x", "@castle"),
            ("root=iscsi:zelda:<password>@castle::3260", "zelda@castle"),
            ("iscsi:zelda:p@w@castle:6:3260:1:iqn.x", "zelda@castle"),
            ("iscsi:zelda@[2001:db8::5]::3260", "zelda@2001:db8::5"),
            ("netroot=nbd:castle:10809", "@castle"),
            ("root=nbd:[2001:db8::5]:10809", "@2001:db8::5"),
            ("nbd:castle", "@castle"),
            ("nbd:", "@"),
            ("rd.iscsi.username=zelda", "zelda@"),
            ("rd.iscsi.in.username=zelda", "zelda@"),
            ("rd.iscsi.username=zelda:x@y", "zelda@"),
            ("rd.iscsi.initiator=zelda", ""),
            // URLs
            ("root=cifs://castle/share", "@castle"),
            (
                "inst.repo=http://zelda@boot.example.org/x",
                "zelda@boot.example.org",
            ),
            ("inst.repo=https://deb.debian.org/x", ""),
            (
                "https://zelda@cloud.example.org/x",
                "zelda@cloud.example.org",
            ),
            ("https://mirror.example.org/x?a=b", ""),
            (
                "cifsroot=cifs://zelda@castle/share,user=amy",
                "zelda@castle, zelda@castle, amy@",
            ),
            ("root=live:CDLABEL=X", ""),
            ("root=ZFS=rpool/ROOT/debian", ""),
        ],
    );
}

#[test]
fn logins_of_a_lock() {
    // autorewritten
    check_logins(
        raw_logins,
        &[
            (
                "already locked by PID 4711 on oldbox by zelda (UID 1000, GID 1000)",
                "zelda@oldbox (said)",
            ),
            (
                "PID 1 on tower by zelda@corp.example.com (UID 1, GID 1)",
                "zelda@tower (said)",
            ),
            (
                r"PID 1 on tower by NT AUTHORITY\SYSTEM (UID 0, GID 0)",
                r"NT AUTHORITY\SYSTEM@tower (said)",
            ),
            ("PID 1 in tower by zelda (UID 1, GID 1)", "zelda@ (said)"),
            ("locked by zelda (UID 1, GID 1)", "zelda@ (said)"),
            ("on t$wer by zelda (UID 1, GID 1)", "zelda@ (said)"),
            // All on one line.
            ("on tower by zelda\n (UID 1, GID 1)", ""),
            ("on tower\nby zelda (UID 1, GID 1)", ""),
            ("zelda (UID 1, GID 1)", ""),
            (
                "on h1 by amy (UID 1, GID 1)\non h2 by zoë (UID 2, GID 2)",
                "amy@h1 (said), zoë@h2 (said)",
            ),
            // In a JSON string a domain's backslash is doubled.
            (
                r#"{"text":"locked on tower by CORP\\zelda (UID 1, GID 1)"}"#,
                r"CORP\\zelda@tower (said)",
            ),
            (
                r#"{"text":"locked on tower by peer\nzelda (UID 1, GID 1)"}"#,
                "",
            ),
            (
                r#""x" on tower by CORP\zelda (UID 1, GID 1)"#,
                r"CORP\zelda@tower (said)",
            ),
            (
                "\"\non tower by CORP\\zelda (UID 1, GID 1)",
                r"CORP\zelda@tower (said)",
            ),
            ("on tower by  (UID 1, GID 1)", "\"\"@tower (said)"),
        ],
    );
}

#[test]
fn logins_with_a_domain_and_silent_servers() {
    // autorewritten
    check_logins(
        raw_logins,
        &[
            (
                r"at 2026-12-22 by CORP\nancy@tower to /x",
                r"CORP\nancy@tower",
            ),
            (
                r"by x by NT AUTHORITY\SYSTEM@tower",
                r"NT AUTHORITY\SYSTEM@tower",
            ),
            (
                r"at 1 by TOWER\Zelda Smith@tower.",
                r"TOWER\Zelda Smith@tower.",
            ),
            (r"at 1 by CORP\zelda@", r"CORP\zelda@"),
            (r"at 1 by CORP\zelda, x@tower", ""),
            (r"at 1 by CORP zelda@tower", ""),
            (r"at 1 by MY CORP\zelda@tower", ""),
            // `text_logins` has this one.
            ("at 1 by zelda@tower", ""),
            (r#""at 1 by CORP\\zelda@tower""#, r"CORP\\zelda@tower"),
            (r#""reset by peer\nzelda@tower""#, ""),
            (r"reset by peer\nzelda@tower", r"peer\nzelda@tower"),
            // The kernel's
            (
                r"CIFS: VFS: \\tower has not responded in 180 seconds",
                "@tower",
            ),
            (r"\\zoë.lan has not responded", "@zoë.lan"),
            (r"\tower has not responded", ""),
            ("tower has not responded", ""),
            (r"\\my tower has not responded", ""),
            // One kind after the other.
            (
                "\\\\nas has not responded by C\\amy@h2 on h1 by zelda (UID 1, GID 1)",
                r"zelda@h1 (said), C\amy@h2, @nas",
            ),
        ],
    );
}

#[test]
fn logins_of_urls() {
    // autorewritten
    for end in "/\"'`<>()|\\ \t\n".chars() {
        check_logins(text_logins, &[(&format!("x://nas{end}zelda"), "@nas")]);
    }
    check_logins(
        text_logins,
        &[
            (
                "Head \"https://zelda:s3cret@nas.example.org:8000/config\": 401",
                "zelda@nas.example.org",
            ),
            ("http://zoë.example", "@zoë.example"),
            ("rest:http://[2001:db8::5]:8000", "@2001:db8::5"),
            (
                "http://nas:1 http://tower http://nas:2",
                "@nas, @tower, @nas",
            ),
            // A public site's, only with a login name.
            (
                "https://github.com/x and https://notdebian.org/x",
                "@notdebian.org",
            ),
            ("https://zelda:REDACTED@github.com/x", "zelda@github.com"),
            ("https://REDACTED@github.com/x", ""),
            ("file:///etc/fstab C://x ://", ""),
            (
                "ostree-image-signed:docker://ghcr.io/ublue-os/bazzite:stable",
                "",
            ),
        ],
    );
}

#[test]
fn logins_of_restics_snapshots() {
    // autorewritten
    for end in "\"'(),;\\] \n".chars() {
        let text = format!("at 2026-12-22 by zelda@oldbox{end}x");
        check_logins(text_logins, &[(&text, "zelda@oldbox")]);
    }
    check_logins(
        text_logins,
        &[
            ("by zelda@oldbox", ""),
            ("at 1 by zelda@oldbox: x", "zelda@oldbox"),
            ("at 1 by zelda@corp@oldbox", "@oldbox"),
            ("replaced by another one, by hand", ""),
            ("made by @oldbox, by zelda@ now", ""),
            ("stopped by getty@tty1.service now", ""),
            // restic's sftp address
            ("location?\nsftp:tower:/srv/restic", "@tower"),
            ("sftp:tower:restic sftp:nas.lan:x", "@tower, @nas.lan"),
            ("sftp:tower sftp: command not found", ""),
            ("sftp:a/b:c sftp:zelda@tower:x", ""),
        ],
    );
}

/// A server's name after each of `SAID_BEFORE`'s texts.
#[test]
fn servers_after_a_messages_words() {
    // autorewritten
    for before in SAID_BEFORE {
        // `Host key for [` is found as `Host key for ` too.
        let times = SAID_BEFORE.iter().filter(|b| before.contains(**b)).count();
        let want = vec!["@tower"; times].join(", ");
        for after in [
            "", ": x", "\" x", "' x", "(x", ") x", ", x", "; x", "\\x", "]:22", " x",
        ] {
            let mut logins = text_logins(&format!("é{before}tower{after}"));
            // Those of `servers_of_a_certificate`.
            logins.retain(|login| !login.list);
            assert_eq!(shown(&logins), want, "{before}tower{after}");
        }
    }
    check_logins(
        text_logins,
        &[
            (
                "ssh: Could not resolve hostname tower: Name or service not known",
                "@tower",
            ),
            ("connect to host 2001:db8::5 port 22", "@2001:db8::5"),
            ("connect to host TOWER port 22", "@TOWER"),
            ("connect to host host port 22", "@host"),
            // In the table's order, not the text's.
            ("lockd: server nas, nfs: server tower", "@tower, @nas"),
            // A help text, dockerd's.
            ("--host HOST --host host --host= --host \"nas\"", ""),
            ("--host=unix:///run/docker.sock, --host=fd://", ""),
            (
                "--host=HOST1 --host Host --host hosts",
                "@Host, @hosts, @HOST1",
            ),
        ],
    );
}

#[test]
fn servers_of_a_certificate() {
    // autorewritten
    for (line, want) in [
        ("tower", "@tower"),
        ("a, b, not c", "@a, @b, @c"),
        ("a.lan, *.b.lan, not *.c.lan", "@a.lan, @b.lan, @c.lan"),
        ("2001:db8::5, zoë", "@2001:db8::5, @zoë"),
        ("*.*.a", "@a"),
        // The name it isn't valid for is the last, whatever follows it.
        ("a, not b: retrying, c", "@a, @b"),
        ("a, not b, c, d", "@a, @b"),
        // The text goes on.
        ("101 names, but none matched tower", ""),
        ("a, b c, d", "@a, @d"),
        ("a,b", ""),
        ("a\nb, c", "@a"),
        ("a\r\nb, c", "@a"),
    ] {
        let mut logins = text_logins(&format!("x509: certificate is valid for {line}"));
        // The first name comes once more, as one of `SAID_BEFORE`'s.
        logins.retain(|login| login.list);
        assert_eq!(shown(&logins).replace(" (list)", ""), want, "{line}");
    }
}

#[test]
fn logins_in_sshs_messages() {
    // autorewritten
    check_logins(
        text_logins,
        &[
            ("zelda@tower: Permission denied (publickey).", "zelda@tower"),
            ("zelda@tower's password: ", "zelda@tower"),
            ("zelda@tower:~$ restic backup", "zelda@tower"),
            ("zelda@tower: denied zelda@tower's zelda@tower:/", ""),
            ("+ ssh zelda@tower zfs receive", "zelda@tower"),
            (
                "ssh zelda@nas.example.org. ssh amy@h",
                "zelda@nas.example.org, amy@h",
            ),
            ("ssh  zelda@tower ssh -p 22 amy@tower", ""),
            ("ssh zoë@tower’s", "zoë@tower"),
            ("ssh zelda@", "zelda@"),
            // mdadm.conf's; with a dot it is an address.
            ("MAILADDR zelda@tower", "zelda@tower"),
            ("MAILADDR zelda@example.org MAILADDR zelda@tower.", ""),
            ("MAILFROM zelda@tower", ""),
            // Files, units, a project's machine.
            ("/mnt/@home: Permission denied", ""),
            ("/etc/x@y: Permission denied", ""),
            ("x.wants/getty@tty1.service: Permission denied", ""),
            ("systemd-cryptsetup@luks.service: Permission denied", ""),
            ("ssh zelda@ref.openbsd.org", ""),
            // ssh's other message
            ("Connection to tower closed by remote host.", "@tower"),
            ("Connection to tower port 22 timed out", "@tower"),
            ("Connection to tower: closed", "@tower"),
            ("Connection to the server was lost", ""),
            ("Connection to tower, closed", ""),
        ],
    );
}

#[test]
fn logins_in_a_prompt() {
    // autorewritten
    check_logins(
        text_logins,
        &[
            ("[zelda@tower backup]$ ls", "zelda@tower"),
            ("[root@tower ~]# ls", "root@tower"),
            ("x\n[zelda@tower a b]$", "zelda@tower"),
            ("zelda@tower backup]$ ls", ""),
            ("[zelda@tower]$ ls", ""),
            ("[zelda@tower backup]: ls", ""),
            ("[zelda@tower backup] $ ls", ""),
            ("[zelda@tower backup\n]$ ls", ""),
            ("[a@b c, retrying", ""),
        ],
    );
}

#[test]
fn logins_in_a_kernels_version() {
    // autorewritten
    check_logins(
        text_logins,
        &[
            (
                "Linux version 6.12.0 (zelda@tower) (gcc 14.2.0)",
                "zelda@tower",
            ),
            (
                "Linux version 6.12.0 (zelda@tower.) (gcc 14.2.0)",
                "zelda@tower",
            ),
            ("Linux version 6.12.0 (zelda@tower (gcc 14.2.0)", ""),
            ("Linux version 6.12.0 zelda@tower) (gcc 14.2.0)", ""),
            ("Linux version 6.12.0 x (zelda@tower) (gcc 14.2.0)", ""),
            ("Linux 6.12.0 (zelda@tower) (gcc 14.2.0)", ""),
            ("Linux version 6.12.0 (zelda@lists.debian.org) (gcc)", ""),
            (
                "Linux version 6.12.0 (linuxer@tower) (gcc)",
                "linuxer@tower",
            ),
            (
                "Linux version 6.7.0-zen3-1-zen (linux-zen@archlinux) (gcc)",
                "",
            ),
        ],
    );
    let builders = "build buildd builder buildozer debian-kernel devel geeko linux mockbuild \
        nixbld portage";
    for user in builders.split_whitespace() {
        let own = format!("Linux version 6.8.0 ({user}s@lcy02-amd64-047) (gcc 13)");
        assert_eq!(text_logins(&own).len(), 1, "{own}");
        let systems = format!("Linux version 6.8.0 ({user}@lcy02-amd64-047) (gcc 13)");
        assert_eq!(text_logins(&systems), [], "{systems}");
    }
}

#[test]
fn a_texts_logins_come_by_kind() {
    let text = "ssh e@h5 sftp:h4:x Connection to h3 closed by d@h2 https://h1 nfs: server h6";
    let want = "@h1, d@h2, @h6, @h3, @h4, e@h5";
    check_logins(text_logins, &[(text, want)]);
}

#[test]
fn names_in_a_programs_json() {
    // autorewritten
    check_logins(
        json_names,
        &[
            (
                r#"[{"hostname":"tower","username": "zelda","uid":1000}]"#,
                "@tower, zelda@",
            ),
            (
                r#"{"username" : "zoë", "hostname" :"zoë.lan"}"#,
                "@zoë.lan, zoë@",
            ),
            ("\"hostname\"\n:\n\"tower\"", "@tower"),
            // A domain's backslash, an escape's.
            (r#"{"username":"CORP\\zelda"}"#, r"CORP\\zelda@"),
            (
                r#"{"hostname":"tower\\x","username":"zelda\"x"}"#,
                "@tower, zelda@",
            ),
            // A member of no name counts as neither.
            (r#"{"hostname":null,"hostname":1,"username":""}"#, "@, @, @"),
            (r#""hostname" "username" "tower""#, "@, @"),
            (r#"{"username":"\"}"#, "@"),
            // Cut short.
            (r#"{"hostname":"tow"#, "@tow"),
            (
                "{\"hostname\":\"tow\ner\",\"username\":\"zel\nda\"",
                "@tow, zel@",
            ),
            (
                "{\"hostname\":\"to\twer\",\"username\":\"zel\tda\"",
                "@to\twer, zel@",
            ),
            (r#"{"hostname":"#, "@"),
            (
                r#"{"Hostname":"tower","host":"tower",hostname:"tower"}"#,
                "",
            ),
        ],
    );
}

#[test]
fn users_of_udisks_folders() {
    // autorewritten
    for (text, want) in [
        ("/run/media/zelda/Backup", vec![("zelda", true)]),
        ("/mnt/run/media/amy/My Disk", vec![("amy", true)]),
        ("/media/zelda/Backup", vec![("zelda", false)]),
        ("on '/media/zelda/é'", vec![("zelda", false)]),
        (
            "/media/zelda/a:/run/media/amy/b /media/zelda/c",
            vec![("zelda", false), ("amy", true), ("zelda", false)],
        ),
        // No volume in it.
        ("/media/zelda", vec![]),
        ("/media/zelda/", vec![]),
        ("/media/zelda/ x", vec![]),
        ("/media/zelda/\"", vec![]),
        ("/media/zelda/'", vec![]),
        // Another folder's.
        ("/usr/share/media/zelda/x", vec![]),
        ("é/media/zelda/x //media/zelda/x", vec![]),
        ("_/media/zelda/x -/media/zelda/x ./media/zelda/x", vec![]),
        // No login name.
        (
            "/media/zoë/x /media/1x/x /media/my disk/x /media//x",
            vec![],
        ),
        ("/media/abcdefghijklmnopqrstuvwxyz1234567/x", vec![]),
    ] {
        assert_eq!(media_users(text), want, "{text}");
    }
    let systems = "cdrom cdrom0 dvd1 floppy0 usb usb1 sd sd1 sdcard1 sr0 loop3 dm-0 mmcblk0p1 \
        nvme0n1p1 sda sda1 hdb2 vdc3 xvda1 root-ro root-rw system root root1 backup";
    for folder in systems.split_whitespace() {
        let text = format!("/media/{folder}/x /run/media/{folder}/x");
        assert_eq!(media_users(&text), [], "{text}");
    }
    for user in [
        "cdroms",
        "sdab1",
        "hd",
        "xvd1",
        "sys-mmcblk0",
        "root-rx",
        "a1",
    ] {
        let text = format!("/media/{user}/x");
        assert_eq!(media_users(&text), [(user, false)]);
    }
}

#[test]
fn the_host_name_of_ip() {
    // autorewritten
    for (word, want) in [
        (
            "ip=203.0.113.10::203.0.113.1:255.255.255.192:castle:eth0:off",
            Some("castle"),
        ),
        ("ip=::::castle", Some("castle")),
        ("ip=::::zoë:", Some("zoë")),
        ("ip=::::[castle]:eth0", Some("[castle]")),
        // An IPv6 address's colons, in brackets.
        ("ip=[2001:db8::a]::[fe80::1]:64:castle", Some("castle")),
        ("ip=[[a:b]:c]:::x:castle:", Some("castle")),
        ("ip=]:::x:castle:", Some("castle")),
        ("ip=[2001:db8::a::::castle", None),
        // No name, or too few fields.
        (
            "ip=203.0.113.10::203.0.113.1:255.255.255.192::eth0:off",
            None,
        ),
        ("ip=::::", None),
        ("ip=:::castle", None),
        ("ip=eth0:dhcp", None),
        ("ip=", None),
        ("xip=::::castle", None),
        ("::::castle", None),
    ] {
        assert_eq!(ip_param_host(word), want, "{word}");
    }
}

#[test]
fn json_escapes_are_opened() {
    // autorewritten
    for (text, want) in [
        (r"x\nzelda\ramy\tnas", "x\nzelda\namy\tnas"),
        (r#"\"é\""#, "\"é\""),
        (r"\u003cnas\u003e\u0026\u003c", "<nas>&<"),
        // It knows no doubled backslash (`raw_logins`).
        (r"CORP\\nancy", "CORP\\\nancy"),
        (r"\u003C \x \b \N \", r"\u003C \x \b \N \"),
        ("", ""),
    ] {
        assert_eq!(opened(text), want, "{text}");
    }
}

/// `leftovers` doesn't depend on what was learned.
#[test]
fn leftovers_are_found_unlearned() {
    // autorewritten
    for (text, want) in [
        (
            "{\n  \"type\": \"zelda@example.org\",\n  \"x\": \"getty@tty1.service 2.8.6.2 203.0.113.9:22\",\n  \"y\": \"zelda@example.org\"\n}",
            &["zelda@example.org", "203.0.113.9"][..],
        ),
        // Line by line, on each the e-mail addresses first.
        (
            "2001:db8::5 10.0.0.5 a@b.org\n10.0.0.5 c@d.org",
            &["a@b.org", "10.0.0.5", "2001:db8::5", "c@d.org"],
        ),
        (
            r#""x\n203.0.113.9:22 \nzelda@example.org""#,
            &["203.0.113.9", "zelda@example.org"],
        ),
        // No version's, as in free text.
        ("203.0.113.9", &[]),
        ("address1 host2:/x bc0000000001 127.0.0.1:8000", &[]),
    ] {
        assert_eq!(leftovers(text), want, "{text}");
    }
}

/// Text cut anywhere, or with a letter that isn't ASCII anywhere in it: no
/// finder panics, and what it finds is in the text.
#[test]
fn damaged_text() {
    // autorewritten
    let texts = [
        "zelda@example.org a%40b.org 192.168.1.5-192.168.1.9 10.0.0.5Unable to find [2001:db8::5].",
        "ip=[2001:db8::a]:::64:castle iqn.2003-01.org:a-lun-0 /run/media/zelda/x /media/amy/x",
        r"on nas by CORP\amy (UID 1) by NT AUTHORITY\SYSTEM@nas \\nas has not responded",
        "certificate is valid for a, not b Connection to c closed sftp:d:e [f@g h]$ ssh i@j",
        r#""hostname" : "nas\\","username":"zelda\"" https://zelda:x@nas:80/ version 6 (a@b)"#,
        "zelda@[2001:db8::5]:x cifsroot=//nas/x,username=amy iscsi:a:b@c:d a@b=/ a#b://c",
    ];
    let all_finders = |text: &str| {
        for spans in [mail_spans(text), iqn_spans(text), ip_spans(text, true)] {
            assert!(
                spans
                    .iter()
                    .all(|&(start, end)| !text[start..end].is_empty())
            );
        }
        for word in std::iter::once(text).chain(text.split(' ')) {
            mount_logins(word, false);
            mount_logins(word, true);
            word_logins(word);
            ip_param_host(word);
        }
        path_logins(text);
        raw_logins(text);
        text_logins(text);
        json_names(text);
        media_users(text);
        leftovers(text);
    };
    for text in texts {
        for (i, _) in text.char_indices() {
            all_finders(&text[..i]);
            all_finders(&text[i..]);
            all_finders(&format!("{}é{}", &text[..i], &text[i..]));
        }
    }
}

/// What TEXT itself says is learned.
fn learned(text: &str) -> Redactor {
    let mut collector = Collector::new();
    collector.learn_text(text);
    collector.seal()
}

/// `text` without the names it says itself: nothing in `gone` is left, and
/// `unredact` brings all back.
fn hidden(text: &str, gone: &[&str]) -> String {
    let redactor = learned(text);
    let out = redactor.text(text);
    for name in gone {
        assert!(!out.contains(name), "{name} is still in:\n{out}");
    }
    assert!(redactor.leaks(&out).is_empty(), "{out}");
    assert_eq!(redactor.unredact(&out), text);
    out
}

/// The string at `path` in `v`.
fn string_at<'a>(v: &'a Value, path: &str) -> &'a str {
    let path: Vec<&str> = path.split('/').collect();
    v.at(&path).and_then(Value::as_str).unwrap()
}

/// Every place a dump holds an address or a server in: one pseudonym each
/// everywhere, back to the original with `unredact`, and what names no one
/// (root, a version, a stock kernel's build machine) as it was.
#[test]
fn a_dumps_addresses_and_servers() {
    // autorewritten
    let dump = parse(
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
    let (redacted, redactor) = redact(&dump);
    let text = redacted.pretty();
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
        assert!(!text.contains(gone), "{gone} is still in:\n{text}");
    }
    let at = |path: &str| string_at(&redacted, path);
    let mail = at("storage/mdadm_conf/settings/mailaddr");
    assert!(mail.starts_with("address"), "{mail}");
    let note = at("storage/zfs/properties/org.example:note");
    assert_eq!(note, format!("ask {mail}"));
    let nas = at("storage/fstab/0/spec");
    assert!(
        nas.starts_with("host") && nas.contains(":/export/user"),
        "{nas}"
    );
    assert_eq!(at("storage/mounts/0/source"), nas);
    // A bare server name is a word elsewhere: the mount point stays.
    assert_eq!(at("storage/fstab/2/file"), "/mnt/nas");
    let options = at("storage/mounts/0/super_options");
    let ip = options.strip_prefix("rw,addr=").unwrap();
    let sent_to = at("storage/zfs/properties/org.znapzend:dst_a");
    assert_eq!(sent_to, format!("root@{ip}:tank/b"));
    assert_eq!(at("storage/mdadm_conf/settings/mailfrom"), "root");
    assert_eq!(at("boot/packages/cryptsetup"), "2.8.6.2");
    assert_eq!(at("os/id"), "freebsd");
    // But for the CIFS mount's options.
    let back = redactor.unredact_value(&redacted);
    assert_eq!(back.compact(), scrub_value(&dump).compact());
    assert!(
        redactor.leaks(&text).is_empty() && leftovers(&text).is_empty(),
        "{text}"
    );
    let summary = redactor.summary(true);
    for want in ["e-mail and IP addresses: ", "zelda@example.org -> "] {
        assert!(summary.contains(want), "{summary}");
    }
}

/// A dump whose one entry is a fstab line.
fn fstab(spec: &str, kind: &str) -> String {
    format!(
        r#"{{"storage": {{"fstab": [{{"spec": "{spec}", "file": "/mnt/x", "type": "{kind}", "options": "ro"}}]}}}}"#
    )
}

/// One of a kernel command line.
fn cmdline(raw: &str) -> String {
    format!(r#"{{"boot": {{"cmdline": {{"raw": "{raw}"}}}}}}"#)
}

/// One of a dataset's property.
fn zfs(key: &str, value: &str) -> String {
    format!(
        r#"{{"storage": {{"zfs": {{"datasets": [{{"properties": {{"{key}": {{"value": "{value}", "source": "local"}}}}}}]}}}}}}"#
    )
}

/// One of a setting in mdadm.conf.
fn mdadm(key: &str, value: &str) -> String {
    format!(r#"{{"storage": {{"mdadm_conf": {{"settings": {{"{key}": "{value}"}}}}}}}}"#)
}

/// One of a mount point.
fn mount(target: &str) -> String {
    format!(
        r#"{{"storage": {{"mounts": [{{"source": "/dev/sdb1", "target": "{target}", "fstype": "ext4", "options": "rw"}}]}}}}"#
    )
}

/// Each `(dump, kept)`: no one's name is in the dump any more, what stood
/// around it is, and `unredact` brings the name back.
fn check_single_fields(rows: &[(String, &str)]) {
    // autorewritten
    for (dump, kept) in rows {
        let value = parse(dump).unwrap();
        let (redacted, redactor) = redact(&value);
        let text = redacted.compact();
        for gone in [
            "zelda",
            "Zelda",
            "tower",
            "amy",
            "203.0.113",
            "10.0.0.5",
            "example.org",
            "52:54",
            "525400abcdef",
            "linux-iscsi.",
        ] {
            assert!(!text.contains(gone), "{gone} of {dump} in:\n{text}");
        }
        assert!(text.contains(kept), "{kept} of {dump} not in:\n{text}");
        let back = redactor.unredact_value(&redacted).compact();
        assert_eq!(back, scrub_value(&value).compact(), "{dump}");
        assert!(redactor.leaks(&text).is_empty(), "{text}");
    }
}

/// Each of a dump's other fields that names a server, a login name or a
/// network card, on its own: another field would teach the name.
#[test]
fn single_fields_that_name_someone() {
    // autorewritten
    check_single_fields(&[
        (fstab("zelda@tower:photos", "fuse.sshfs"), ":photos"),
        (fstab("//amy@tower/photos", "nfs"), "/photos"),
        (fstab("amy@tower:", "fuse.sshfs"), "@"),
        (fstab("10.0.0.5:6789,tower:6789:/", "ceph"), ":6789:/"),
        (fstab("tower,amy-mon,10.0.0.5:/", "ceph"), ":/"),
        (fstab("amy@.cephfs=/", "ceph"), "@.cephfs=/"),
        (fstab("curlftpfs#amy:PLACEHOLDER@tower/pub", "fuse"), "@host"),
        (
            fstab("https://tower/dav/zelda%40example.org/", "davfs"),
            "/dav/address",
        ),
        (
            zfs("sharenfs", "-maproot=root tower laptop.example.org 203.0.113.5"),
            "-maproot=root host",
        ),
        (zfs("sharenfs", "rw=*.example.org"), "rw=*.host"),
        (
            zfs(
                "sharenfs",
                "rw=tower:amy.example.org:203.0.113.6,root=@203.0.113.0/24,no_subtree_check",
            ),
            "/24,no_subtree_check",
        ),
        (zfs("org.znapzend:dst_a", "zelda@tower:tank/b"), ":tank/b"),
        (zfs("org.example:src", "https://zelda@tower/x"), "https://"),
        (
            zfs("keylocation", "https://tower.example.org/tank.key"),
            "/tank.key",
        ),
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
    ]);
}

#[test]
fn command_lines_that_name_someone() {
    // autorewritten
    check_single_fields(&[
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
            cmdline("netroot=iscsi:amy:PLACEHOLDER@tower::3260::iqn.2009-06.org.example:t"),
            "::3260::",
        ),
        (
            cmdline("netroot=iscsi:tower::3260::iqn.2009-06.org.example:t"),
            "netroot=iscsi:",
        ),
        (
            cmdline("rd.iscsi.username=amy rd.iscsi.in.username=zelda"),
            "rd.iscsi.in.username=",
        ),
        (
            cmdline("root=/dev/nfs nfsroot=tower:/srv/root,ro"),
            ":/srv/root,ro",
        ),
        (cmdline("root=nfs:tower:/srv/root"), "root=nfs:"),
        (
            cmdline("ds=nocloud-net;s=http://tower.example.org/ inst.repo=https://tower/x"),
            "inst.repo=https://",
        ),
        (
            cmdline("ifname=boot:52:54:00:ab:cd:ef ip=boot:dhcp"),
            "ifname=boot:",
        ),
        (
            cmdline("ip=eth0:dhcp:1500:52:54:00:ab:cd:ef net.ifnames=1"),
            "ip=eth0:dhcp:1500:",
        ),
        (cmdline("ip=wlx525400abcdef:dhcp"), "ip=wlx"),
    ]);
}

#[test]
fn single_fields_that_name_no_one() {
    // autorewritten
    for dump in [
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
        let value = parse(&dump).unwrap();
        assert_eq!(redact(&value).0.compact(), value.compact(), "{dump}");
    }
}

/// The names in the archiver's messages and in lines about mounts; a login
/// name that is an account's purpose, and a word that is a server's name
/// too, stay as words.
#[test]
fn names_in_free_text() {
    // autorewritten
    let text = "unable to create lock: already locked by PID 4711 on oldbox by amy (UID 1000, GID 1000)\n\
                Fatal: Head \"https://backup:x@backup.example.org:8000/config\": dial 203.0.113.9: refused\n\
                snapshot 79766175 of [/home] at 2026-12-22 by zelda@tower\n\
                mount.nfs: access denied by server while mounting data:/export\n\
                backup of data failed; amyloid\n";
    let redactor = learned(text);
    let out = redactor.text(text);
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
    let without_password = text.replace("backup:x@", "backup:REDACTED@");
    assert_eq!(redactor.unredact(&out), without_password);
}

/// A server or a login name that is a word too is replaced only where it is
/// a name: a subvolume, a bind mount, a folder and a command keep theirs.
#[test]
fn names_that_are_words() {
    // autorewritten
    let dump = parse(
        r#"{"storage": {
              "fstab": [{"spec": "home:/export", "file": "/srv/a", "type": "nfs", "options": "ro"},
                        {"spec": "data:/export", "file": "/srv/b", "type": "nfs", "options": "ro"},
                        {"spec": "media@home:/x", "file": "/srv/c", "type": "fuse.sshfs", "options": "ro"},
                        {"spec": "UUID=6d1b0e3e-3a52-4d0c-9b0c-0c6f6a0d7c11", "file": "/home", "type": "btrfs", "options": "subvol=@home"}],
              "mounts": [{"source": "/data:/data", "target": "/media/cdrom", "fstype": "ext4", "options": "lowerdir=/home:/usr,subvol=/@home"}]}}"#,
    )
    .unwrap();
    let mut collector = Collector::new();
    collector.learn(&dump);
    collector.learn_text("rustic: restore@home:/x by restore@data, @home:/home");
    let redactor = collector.seal();
    let redacted = redactor.value(&dump);
    let at = |path: &str| string_at(&redacted, path);
    assert_eq!(at("storage/fstab/3/options"), "subvol=@home");
    assert_eq!(at("storage/mounts/0/source"), "/data:/data");
    assert_eq!(at("storage/mounts/0/target"), "/media/cdrom");
    let options = at("storage/mounts/0/options");
    assert_eq!(options, "lowerdir=/home:/usr,subvol=/@home");
    let home = at("storage/fstab/0/spec").strip_suffix(":/export").unwrap();
    assert!(home.starts_with("host"), "{home}");
    assert_eq!(at("storage/fstab/2/spec"), format!("media@{home}:/x"));
    assert_eq!(
        redactor.text("ssh root@home; mounting home:/export; restore of data, @home:/home"),
        format!("ssh root@{home}; mounting {home}:/export; restore of data, @home:/home")
    );
}

/// A label that is an address has one pseudonym, so that LABEL= still finds
/// it.
#[test]
fn a_label_that_is_an_address() {
    // autorewritten
    let dump = parse(
        r#"{"storage": {"fstab": [{"spec": "LABEL=zelda@example.org", "file": "/a", "type": "ext4", "options": "ro"}],
              "disks": [{"name": "sda", "partitions": [{"label": "zelda@example.org"}]}],
              "mdadm_conf": {"settings": {"mailaddr": "amy@example.org"}}}}"#,
    )
    .unwrap();
    let (redacted, redactor) = redact(&dump);
    let label = string_at(&redacted, "storage/disks/0/partitions/0/label");
    assert!(label.starts_with("label"), "{label}");
    let spec = string_at(&redacted, "storage/fstab/0/spec");
    assert_eq!(spec, format!("LABEL={label}"));
    let mail = string_at(&redacted, "storage/mdadm_conf/settings/mailaddr");
    assert!(mail.starts_with("address"), "{mail}");
    let same = |entry: &&Entry| entry.original == "zelda@example.org";
    assert_eq!(redactor.entries.iter().filter(same).count(), 1);
    assert_eq!(redactor.unredact_value(&redacted).compact(), dump.compact());
}

/// More than ten users: user1 isn't the start of user10, and a short name
/// has its own.
#[test]
fn more_than_ten_users() {
    // autorewritten
    let users = [
        "amy", "impa", "link", "ganon", "epona", "tingle", "saria", "darunia", "nabooru", "malon",
        "talon",
    ];
    let text = users
        .map(|user| format!("locked by PID 1 on nas{user} by {user} (UID 1000, GID 1000)\n"))
        .concat();
    let out = hidden(&text, &users);
    assert!(!out.contains("nas"), "{out}");
    for pseudonym in [" by user1 ", " by user10 "] {
        assert!(out.contains(pseudonym), "{out}");
    }
}

/// Text that is JSON: what follows an escape is found and replaced, and it
/// stays JSON.
#[test]
fn names_in_json_text() {
    // autorewritten
    let text = r#"{"stderr": "x\nzelda@example.org said\nlocked by zelda@oldbox\nnext\n203.0.113.9 down\tnas \u003clink@example.net\u003e amy@tower:a/b\namy@tower: Permission denied"}
[{"hostname":"castle","username":"ada","paths":["/"]}]
"#;
    let gone = [
        "zelda",
        "oldbox",
        "203.0.113.9",
        "link@",
        "example",
        "amy",
        "tower",
        "castle",
        "ada",
    ];
    let out = hidden(text, &gone);
    for line in out.lines() {
        parse(line).unwrap_or_else(|e| panic!("{}: {line}", e.message));
    }
    assert!(out.contains("next") && out.contains(" down"), "{out}");
    let redactor = learned(text);
    let mut names = redactor.entries.iter().map(|entry| &entry.original);
    assert!(!names.any(|name| name.starts_with("nzelda")));
    // No JSON: `\n` in a path.
    let loader = r"\EFI\neon\grubx64.efi";
    assert_eq!(redactor.text(loader), loader);
}

/// A name beside a longer one that starts with it, and a login name beside
/// a server of the same name: each its own.
#[test]
fn names_within_names() {
    // autorewritten
    let text = "get http://nas:8000/x: refused\n\
                dial tcp: lookup nas.example.org on 203.0.113.53:53: no such host\n\
                see http://nas.example.org/x, https://pi@pi/x and pi@pi:/srv\n\
                locked by PID 1 on h1 by amy (UID 1, GID 1)\n\
                locked by PID 2 on h1 by amy.fitz (UID 2, GID 2)\n";
    let gone = ["nas", "example.org", "amy", "fitz", "pi@", "@pi", " h1 "];
    let out = hidden(text, &gone);
    let redactor = learned(text);
    let pseudonym = |name: &str| {
        let mut entries = redactor.entries.iter();
        let entry = entries.find(|entry| entry.original == name);
        entry.map(|entry| entry.pseudonym.clone()).unwrap()
    };
    let long = pseudonym("nas.example.org");
    assert_ne!(pseudonym("nas"), long);
    assert!(out.contains(&format!("see http://{long}/x")), "{out}");
}

/// What ssh, the kernel, mount(8)'s helpers and restic say, each message on
/// its own.
#[test]
fn messages_that_name_a_server() {
    // autorewritten
    let gone = [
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
    ];
    for message in [
        "The authenticity of host 'tower (192.168.1.5)' can't be established.",
        "The authenticity of host '[tower]:2222 ([192.168.1.5]:2222)' can't be established.",
        "Warning: Permanently added 'tower' (ED25519) to the list of known hosts.",
        "Warning: Permanently added '[tower]:2222' (ED25519) to the list of known hosts.",
        "Host key for tower has changed and you have requested strict checking.",
        "Host key for [tower]:2222 has changed and you have requested strict checking.",
        "No RSA host key is known for [tower]:2222 and you have requested strict checking.",
        "No ED25519 host key is known for tower and you have requested strict checking.",
        "Connection to tower closed by remote host.",
        "zelda@tower's password: ",
        "+ ssh amy@tower zfs receive tank/b",
        "amy@tower:~$ restic backup",
        "[zelda@tower ~]$ restic backup",
        "[root@tower backup]# ls",
        "nfs: server TOWER not responding, timed out",
        "NFS: server tower error: fileid changed",
        "lockd: server tower not responding, timed out",
        "CIFS: VFS: \\\\tower has not responded in 180 seconds. Reconnecting...",
        "mount error(113): could not connect to 192.168.1.5Unable to find suitable address.",
        "mount error: could not resolve address for tower: Unknown error",
        "mount.nfs: Failed to resolve server tower: Name or service not known",
        "curl: (6) Could not resolve host: tower",
        "dial tcp: lookup tower: no such host",
        "x509: certificate is valid for amy-nas, tower, not zelda-nas",
        "x509: certificate is valid for tower.corp, *.corp.example.org, not tower",
        "x509: certificate is valid for fd12:3456:789a::5, not tower, 192.168.1.5",
        "x509: certificate is valid for 101 names, but none matched tower",
        "locked by PID 1 on tower by zelda@corp.example.com (UID 1000, GID 1000)",
        "locked by PID 1 on tower by CORP\\zelda (UID 1000, GID 1000)",
        "locked by PID 1 on tower by CORP\\amy (UID 1000, GID 1000)",
        "locked by PID 1 on TOWER by TOWER\\amy (UID 0, GID 0)",
        "locked by PID 1 on tower by NT AUTHORITY\\SYSTEM (UID 0, GID 0)",
        "snapshot 79766175 of [/srv] at 2026-12-22 by NT AUTHORITY\\SYSTEM@tower",
        "snapshot 79766175 of [/srv] at 2026-12-22 by TOWER\\zelda corp@tower",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\zelda@tower",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\amy@tower",
        "{\"username\":\"CORP\\\\zelda\"}\nworkgroup CORP",
        r#"[{"hostname":"tower","username":"CORP\\zelda"},{"username": "CORP\\amy"}]"#,
        "Is there a repository at the following location?\nsftp:tower:/srv/restic",
        "snapshots for (host [tower], paths [/srv]):",
        "no snapshot matched given filter (Paths:[] Tags:[] Hosts:[tower])",
        "restic forget --host tower --prune",
        "restic forget --host=tower --prune",
        "MAILADDR amy@tower",
        "MAILADDR zelda@lists.corp.example",
        "Linux version 6.12.0 (amy@tower) (gcc 14.2.0)",
        "MAC=52:54:00:12:34:56:00:11:22:33:44:55:08:00 SRC=203.0.113.9 DST=192.168.1.5",
        "authenticated 52:54:00:12:34:56: ok",
        "(addr:52:54:00:12:34:56, vlan:0), mac:52:54:00:12:34:56",
        "client-id 01:52:54:00:12:34:56",
    ] {
        hidden(message, &gone);
    }
}

#[test]
fn messages_that_name_no_one() {
    // autorewritten
    for message in [
        "Error: /mnt/etc/systemd/system/x.wants/getty@tty1.service: Permission denied (os error 13)",
        "systemd-cryptsetup@luks.service: Permission denied",
        "/mnt/@home: Permission denied",
        "stopped by getty@tty1.service now",
        "dockerd --host=unix:///run/docker.sock, unix:///run/x --host=fd://",
        "valid for: see x, retrying, [a@b c, stopped by NT AUTHORITY now",
        "see: https://openzfs.github.io/openzfs-docs/msg/ZFS-8000-9P",
        "ostree-image-signed:docker://ghcr.io/ublue-os/bazzite:stable",
        "http://download.proxmox.com/debian/pve and docker://registry.redhat.io/x",
        "  -H, --host HOST  only this machine's",
        "  -H, --host host  only this machine's",
        "Linux version 6.12.57 (debian-kernel@lists.debian.org) (gcc 14)",
        "Linux version 6.7.0-zen3-1-zen (linux-zen@archlinux) (gcc 13), vmlinuz-linux-zen",
        "Linux version 6.8.4-2-pve (build@proxmox) (gcc 12), /lib/modules/x/build",
        "Linux version 6.8.0 (buildd@lcy02-amd64-047) (gcc 13)",
        "Connection to the server was lost",
        "sftp: command not found",
        "cp /media/xvda1/apks",
        "MD5:aa:bb:cc:dd:ee:ff:00:11:22:33:44:55:66:77:88:99 at 12:34:56",
    ] {
        assert_eq!(learned(message).text(message), message);
    }
}

/// A machine called "home" in restic's JSON takes no /home with it.
#[test]
fn a_machine_called_home() {
    // autorewritten
    let json = r#"[{"hostname":"home","username":"backup"}]"#;
    let redactor = learned(json);
    assert_eq!(redactor.text("/home on /mnt/home"), "/home on /mnt/home");
    let out = redactor.text(json);
    assert!(!out.contains("home") && out.contains("backup"), "{out}");
    let text = r#"[{"hostname":"home.lan","username":"backup"}] /home on /mnt/home"#;
    let out = hidden(text, &["home.lan"]);
    assert!(out.ends_with(" /home on /mnt/home"), "{out}");
}

/// A login name too short to be a word is replaced in a plan's env and in
/// udisks' folders, one named after it among them.
#[test]
fn a_short_login_name() {
    // autorewritten
    let text = "/media/amy/usb on /media/amy-nas";
    let want = "/media/user1/usb on /media/user1-nas";
    assert_eq!(learned(text).text(text), want);
    let mut collector = Collector::new();
    collector.learn_login(Some("amy"), Some("nas"));
    let redactor = collector.seal();
    let env = r#"OPENDAL_USER=amy ["OPENDAL_USER","amy"] ["OPENDAL_USER", "amy"]"#;
    let out = redactor.text(env);
    assert!(!out.contains("amy"), "{out}");
    assert_eq!(redactor.text("amyloid"), "amyloid");
}

/// A line's end in a JSON string is no domain's backslash, nor is what
/// follows a certificate's names one of them.
#[test]
fn an_escape_is_no_domains_backslash() {
    // autorewritten
    let text = r#"{"text":"reset by peer\nzelda@tower: Permission denied\nzelda@tower: Permission denied"}"#;
    let out = hidden(text, &["zelda", "tower"]);
    for want in [r"reset by peer\nuser1@host1: ", r"denied\nuser1@host1: "] {
        assert!(out.contains(want), "{out}");
    }
    parse(&out).unwrap();
    let redactor = learned("certificate is valid for tower, not amy-nas, retrying, giving up");
    let out = redactor.text("not retrying, amy-nas, tower");
    assert_eq!(out, "not retrying, host2, tower");
}

/// A domain's backslash is no JSON escape: `CORP\\nancy` is nancy, on a line
/// of its own as in JSON.
#[test]
fn a_domains_backslash() {
    // autorewritten
    for text in [
        "locked by PID 1 on nas by CORP\\nancy (UID 1000, GID 1000)",
        "snapshot 79766175 of [/srv] at 2026-12-22 by CORP\\nancy@nas",
        r#"{"username":"CORP\\nancy","hostname":"nas"}"#,
        "CIFS: VFS: \\\\nas has not responded in 180 seconds. Reconnecting...",
        r#"{"stderr":"locked by PID 1 on nas by CORP\\nancy (UID 1, GID 1)\nnext"}"#,
    ] {
        let out = hidden(text, &["nas", "ancy", "CORP"]);
        if text.starts_with('{') {
            parse(&out).unwrap();
        }
    }
}
