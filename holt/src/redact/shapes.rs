//! Values known by their shape alone, whatever key or text holds them:
//! e-mail addresses, IP addresses, iSCSI names, and the servers and login
//! names in a URL, a network mount's source, a kernel's build signature or
//! command line, and restic's and ssh's own messages.  `Collector` learns
//! what these find; `leftovers` looks for the addresses again in the
//! finished text, whatever was learned, so that one the Collector never saw
//! doesn't go unnoticed.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::spans::user_like;
use super::tables::generic_login;

/// What a URL's password is replaced with (`load::plan::text_repo_redacted`):
/// no login name, nor an address's.
const HIDDEN: &str = "REDACTED";
/// What follows the last dot of a name with an '@' in it that is a file, a
/// unit or a snapshot, not an address.  None is a top-level domain.
const NOT_DOMAINS: [&str; 39] = [
    // systemd's unit types (`getty@tty1.service`).
    "service",
    "socket",
    "device",
    "mount",
    "automount",
    "swap",
    "target",
    "path",
    "timer",
    "slice",
    "scope",
    // The files of a sysupdate match pattern (`gnomeos_@v.efi`).
    "efi",
    "extra",
    "raw",
    "verity",
    "img",
    "iso",
    "xz",
    "gz",
    "zst",
    "erofs",
    "squashfs",
    // Those of an ESP or a theme (`icon@2x.png`).
    "png",
    "jpg",
    "svg",
    "icns",
    "bmp",
    "conf",
    "cfg",
    "txt",
    "log",
    "json",
    // What people end a snapshot's name with (`rpool@before.upgrade`).
    "bak",
    "old",
    "orig",
    "snap",
    "backup",
    "update",
    "upgrade",
];
/// GRUB's locale files that name a script or a quoting (`en@quot.mo`): .mo
/// is a country's domain too.
const LOCALES: [&str; 9] = [
    "quot", "boldquot", "piglatin", "arabic", "cyrillic", "greek", "hebrew", "latin", "euro",
];
/// The machines the BSD projects build their releases on (`DragonFly`'s
/// 6.4.2 on the last): in the kernel's version text of every install, so
/// they identify no one.
const BUILDERS: [&str; 5] = [
    ".freebsd.org",
    ".netbsd.org",
    ".openbsd.org",
    ".dragonflybsd.org",
    "www.shiningsilence.com",
];
/// The sites our own and the systems' programs send people to, and those
/// that system images come from.
const PUBLIC_SITES: [&str; 42] = [
    "almalinux.org",
    "alpinelinux.org",
    "archlinux.org",
    "centos.org",
    "debian.org",
    "devuan.org",
    "docker.io",
    "fedoraproject.org",
    "freebsd.org",
    "freedesktop.org",
    "gentoo.org",
    "getsol.us",
    "ghcr.io",
    "github.com",
    "gitlab.com",
    "gnome.org",
    "gnu.org",
    "illumos.org",
    "kali.org",
    "kde.org",
    "kernel.org",
    "launchpad.net",
    "linuxmint.com",
    "mageia.org",
    "netbsd.org",
    "nixos.org",
    "openbsd.org",
    "opensuse.org",
    "openzfs.github.io",
    "openzfs.org",
    "proxmox.com",
    "quay.io",
    "redhat.com",
    "redhat.io",
    "rockylinux.org",
    "systemd.io",
    "ubuntu.com",
    "vanillaos.org",
    "voidlinux.org",
    "restic.net",
    "restic.readthedocs.io",
    "rustic.cli.rs",
];

/// What ssh, the kernel, mount(8)'s helpers, restic, curl and Go's resolver
/// and TLS say before a server's name.
pub(super) const SAID_BEFORE: [&str; 23] = [
    // ssh; [HOST]:PORT where the port isn't 22.
    "resolve hostname ",
    "connect to host ",
    "authenticity of host '",
    "authenticity of host '[",
    "Permanently added '",
    "Permanently added '[",
    "Host key for ",
    "Host key for [",
    "host key is known for ",
    "host key is known for [",
    // The kernel.
    "nfs: server ",
    "NFS: server ",
    "lockd: server ",
    // mount.nfs and mount.cifs.
    "resolve server ",
    "resolve address for ",
    // curl.
    "resolve host: ",
    // Go.
    "certificate is valid for ",
    "names, but none matched ",
    "dial tcp: lookup ",
    // restic, and a command line of it.
    "snapshots for (host [",
    "Hosts:[",
    "--host ",
    "--host=",
];
/// What mount.cifs prints right after an address: "could not connect to
/// 192.168.1.5Unable to find suitable address."
pub(super) const UNABLE: &str = "Unable to find";
/// The accounts that build the systems' kernels ("Linux version 6.8.0
/// (buildd@lcy02-amd64-047)"); Arch's are named after the package too
/// (linux-zen).
const KERNEL_BUILDERS: [&str; 11] = [
    "build",
    "buildd",
    "builder",
    "buildozer",
    "debian-kernel",
    "devel",
    "geeko",
    "linux",
    "mockbuild",
    "nixbld",
    "portage",
];

/// A host name's characters.
fn host_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '.'
}

/// Those of an address's part before the '@'.
fn local_char(c: char) -> bool {
    host_char(c) || "_%+".contains(c)
}

/// The text around a value that isn't part of its word.
fn apart(c: char) -> bool {
    c.is_whitespace() || "\"'`=:,;|<>()[]{}".contains(c)
}

/// Where the run of OK characters that ends at END starts.
fn run_back(s: &str, end: usize, ok: impl Fn(char) -> bool) -> usize {
    s[..end].trim_end_matches(ok).len()
}

/// Where the run of OK characters that starts at START ends.
fn run_on(s: &str, start: usize, ok: impl Fn(char) -> bool) -> usize {
    s[start..].find(|c| !ok(c)).map_or(s.len(), |i| start + i)
}

/// Whether HOST is one of a BSD project's build machines.
fn builder(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    BUILDERS.iter().any(|machines| host.ends_with(machines))
}

/// Whether HOST is a unit's or a file's name (`getty@tty1.service`).
fn file_name(host: &str) -> bool {
    host.rsplit_once('.')
        .is_some_and(|(_, last)| NOT_DOMAINS.contains(&last.to_lowercase().as_str()))
}

/// Whether HOST names a server of someone's own: not a project's build
/// machine, a public site or one letter (a drive, `C:/`).
pub(super) fn private_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    // The site itself or a name below it, not `notdebian.org`.
    let public = PUBLIC_SITES.iter().any(|site| {
        host.strip_suffix(site)
            .is_some_and(|below| below.is_empty() || below.ends_with('.'))
    });
    host.len() > 1 && !public && !builder(&host)
}

/// The e-mail addresses in S, as byte ranges: LOCAL@DOMAIN, the domain with
/// a dot in it and ending as a top-level domain does; in a URL the '@' may
/// be `%40`.  Not a public mailing list's (a kernel's build signature).
pub(super) fn mail_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, _) in s.match_indices(['@', '%']) {
        let after = match &s[at..] {
            t if t.starts_with('@') => at + 1,
            t if t.starts_with("%40") => at + 3,
            _ => continue,
        };
        // Not back into the address before it ("a@b.org@c.org").
        let st = run_back(s, at, local_char).max(out.last().map_or(0, |x| x.1));
        // Without a sentence's full stop.
        let domain = s[after..run_on(s, after, host_char)].trim_end_matches(['.', '-']);
        let labels: Vec<&str> = domain.split('.').collect();
        let last = labels.last().map(|l| l.to_lowercase()).unwrap_or_default();
        let is_domain = labels.len() > 1
            && labels.iter().all(|l| !l.is_empty())
            && last.chars().count() > 1
            && (last.starts_with("xn--") || last.chars().all(char::is_alphabetic));
        let is_file =
            file_name(domain) || last == "mo" && labels.len() == 2 && LOCALES.contains(&labels[0]);
        let list = ["lists", "vger"].contains(&labels[0]) && !private_host(domain);
        // A sysupdate pattern's @v, @u...: one letter, after a separator
        // (kde-linux_@v.erofs.caibx).
        let specifier = s[..at].ends_with(['_', '-', '.'])
            && labels[0].len() == 1
            && "vufagrtmsdlh".contains(labels[0]);
        // A ZFS snapshot (rpool/ROOT/debian@before.upgrade): a name after a
        // '/' in a word that doesn't start with one, as a path does
        // (/home/alice@corp.example, a domain's home directory; tar writes
        // home/...), and the word's end; a subvolume's (@home/...) has an
        // '@' before it.
        let word = run_back(s, st, |c| !apart(c));
        let snapshot = s[..st].ends_with('/')
            && !s[word..].starts_with('/')
            && !s[word..].starts_with("home/")
            && !s[word..st].contains('@')
            && !s[after + domain.len()..].starts_with('/');
        if st < at
            && is_domain
            && !(is_file || list || specifier || snapshot || builder(domain))
            && &s[st..at] != HIDDEN
        {
            out.push((st, after + domain.len()));
        }
    }
    out
}

/// The IP addresses in S, as byte ranges: none that every machine has (a
/// loopback or multicast address, 0.0.0.0, a netmask).  Four numbers can be
/// a version too (cryptsetup 2.8.6.2): they are an address in a private
/// range, or where something beside them says so (a port, a mask, `=`,
/// `//`, `@`, a field of the kernel's `ip=`), or in FREE text, such as a
/// log, where one of them is larger than a version's are.
pub(super) fn ip_spans(s: &str, free: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let glued = |c: char| c.is_alphanumeric() || "_+~-".contains(c);
    let digits = |t: &str| t.bytes().take_while(u8::is_ascii_digit).count();
    let num = |c: char| c.is_ascii_digit() || c == '.';
    let v4 = |t: &str| t.trim_end_matches('.').parse::<Ipv4Addr>().is_ok();
    let mut i = 0;
    while let Some(d) = s[i..].find(num) {
        let st = i + d;
        i = run_on(s, st, num);
        // Without a sentence's full stop.
        let ip = s[st..i].trim_end_matches('.');
        let (head, tail) = (&s[..st], &s[st + ip.len()..]);
        let Ok(a) = ip.parse::<Ipv4Addr>() else {
            continue;
        };
        let o = a.octets();
        if o[0] == 0 || o[0] == 255 || a.is_loopback() || a.is_multicast() {
            continue;
        }
        // udev's /dev/disk/by-path/ip-ADDRESS:3260-iscsi-..., and a range's
        // two ends (192.168.1.5-192.168.1.9).
        let by_path = head
            .strip_suffix("ip-")
            .is_some_and(|h| !h.ends_with(char::is_alphanumeric));
        let from = head
            .strip_suffix('-')
            .is_some_and(|h| v4(&h[run_back(h, h.len(), num)..]));
        let to = tail
            .strip_prefix('-')
            .is_some_and(|t| v4(&t[..run_on(t, 0, num)]));
        // mount.cifs prints no space there.
        let to = to || tail.starts_with(UNABLE);
        if !by_path && !from && head.ends_with(glued) || !to && tail.starts_with(glued) {
            continue;
        }
        let word = run_back(s, st, |c| !c.is_whitespace() && !"\"'".contains(c));
        let says = by_path
            || head.ends_with(['=', '@', '['])
            || head.ends_with("//")
            || head.ends_with(':') && s[word..st].contains('=')
            || tail
                .strip_prefix(':')
                .is_some_and(|t| t.starts_with('/') || digits(t) > 0)
            || tail
                .strip_prefix('/')
                .is_some_and(|t| (1..=2).contains(&digits(t)) && !head.ends_with('/'));
        // 100.64.0.0/10: a provider's own.
        let private = a.is_private() || a.is_link_local() || o[0] == 100 && o[1] & 0xc0 == 64;
        if says || private || free && o.iter().any(|&n| n > 31) {
            out.push((st, st + ip.len()));
        }
    }
    // IPv6: hex digits and colons, a digit among them ("add::dec" is none).
    let six = |c: char| c.is_ascii_hexdigit() || c == ':';
    let glued = |c: char| c.is_alphanumeric() || "_+~".contains(c);
    let mut i = 0;
    while let Some(d) = s[i..].find(six) {
        let mut st = i + d;
        i = run_on(s, st, six);
        // What belongs to the word before it ("via:fe80::1").
        if s[..st].ends_with(glued) {
            st += s[st..i].find(':').unwrap_or(i - st);
        }
        // One colon at either end is the text's ("addr:fe80::1: refused").
        let mut ip = &s[st..i];
        if ip.starts_with(':') && !ip.starts_with("::") {
            st += 1;
            ip = &ip[1..];
        }
        if ip.ends_with(':') && !ip.ends_with("::") {
            ip = &ip[..ip.len() - 1];
        }
        let Ok(a) = ip.parse::<Ipv6Addr>() else {
            continue;
        };
        let (head, tail) = (&s[..st], &s[st + ip.len()..]);
        // A sentence's full stop may follow it, not the rest of a name.
        let more = tail.starts_with(glued)
            || tail
                .strip_prefix('.')
                .is_some_and(|t| t.starts_with(char::is_alphanumeric));
        // passwd's `1000:1000::/home/amy`; 2001:db8::/32 is a prefix.
        let ids = ip.ends_with("::")
            && tail
                .strip_prefix('/')
                .is_some_and(|t| !t.starts_with(|c: char| c.is_ascii_digit()));
        if ip.len() >= 4
            && ip.contains(|c: char| c.is_ascii_digit())
            && !(a.is_loopback() || a.is_unspecified() || a.is_multicast())
            && !head.ends_with(glued)
            && !head.ends_with('.')
            && !(more || ids)
        {
            out.push((st, st + ip.len()));
        }
    }
    out
}

/// The iSCSI names in S, as byte ranges (`iqn.2003-01.org.example.nas:sn.1`):
/// they hold a server's name, a domain or a serial number.
pub(super) fn iqn_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (i, pre) in s.match_indices("iqn.") {
        let word = !s[..i].ends_with(char::is_alphanumeric);
        if word && s[i + pre.len()..].starts_with(|c: char| c.is_ascii_digit()) {
            let end = run_on(s, i, |c| !c.is_whitespace() && !"\"',\\/()".contains(c));
            // udev's link: ...-iscsi-IQN-lun-0-part1.
            let name = s[i..end].split("-lun-").next().unwrap_or("");
            out.push((i, i + name.trim_end_matches(['.', ':']).len()));
        }
    }
    out
}

/// A login name and a server, as one place names them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Login {
    pub(super) user: Option<String>,
    pub(super) host: Option<String>,
    /// Whether one of restic's messages names them, as words of a sentence.
    pub(super) said: bool,
    /// Whether it is one of a mount's several servers (Ceph's monitors).
    pub(super) list: bool,
}

/// `[USER[:PASSWORD]@]HOST[:PORT]`'s user and host, an IPv6 address
/// without its brackets.
fn authority(a: &str) -> Login {
    let (user, host) = a
        .rsplit_once('@')
        .map_or((None, a), |(u, h)| (u.split(':').next(), h));
    let host = match host.strip_prefix('[') {
        Some(h) => h.split(']').next().unwrap_or(""),
        None if host.matches(':').count() > 1 => host,
        None => host.split(':').next().unwrap_or(""),
    };
    let named = |x: &str| !x.is_empty() && x.chars().all(|c| local_char(c) || c == ':');
    Login {
        user: user
            .filter(|u| named(u) && *u != HIDDEN)
            .map(str::to_string),
        host: Some(host).filter(|h| named(h)).map(str::to_string),
        ..Login::default()
    }
}

/// The servers in a mount's source: `HOST:/PATH` (NFS, sshfs), Ceph's
/// `HOST:PORT,HOST:PORT:/PATH`, `//HOST/SHARE` (CIFS) and a URL (davfs),
/// each with a login name before it or not, after FUSE's `sshfs#` or not;
/// for a network mount (NET) sshfs's folder under the home directory too
/// (`USER@HOST:`, `USER@HOST:FOLDER`; elsewhere that is a ZFS snapshot) and
/// the login name of Ceph's `USER@FSID.NAME=/`.  None for a source that is a device, a dataset or a word.
pub(super) fn mount_logins(source: &str, net: bool) -> Vec<Login> {
    let s = source
        .split_once('#')
        .filter(|(p, _)| p.bytes().all(|c| c.is_ascii_alphanumeric()))
        .map_or(source, |(_, r)| r);
    let end = |r: &str| r.split('/').next().unwrap_or("").to_string();
    let heads: Vec<String> = if let Some(r) = s.strip_prefix("//") {
        vec![end(r)]
    } else if let Some((_, r)) = s.split_once("://") {
        vec![end(r)]
    } else if let Some(r) = source.strip_prefix("curlftpfs#") {
        // USER:PASSWORD@HOST/FOLDER, without the password by now.
        vec![end(r)]
    } else {
        match s.split_once(":/") {
            Some((h, _)) if !h.contains(['/', '=', ' ']) => {
                h.split(',').map(str::to_string).collect()
            }
            _ if net && s.contains("=/") => {
                let user = s.split_once('@').map(|(u, _)| format!("{u}@"));
                user.into_iter().collect()
            }
            _ if net => {
                let end = s.find("]:").map(|i| i + 1).or_else(|| s.find(':'));
                end.map(|e| &s[..e])
                    .filter(|h| h.contains('@') && !h.contains(['/', '=', ' ', ',']))
                    .map(str::to_string)
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    };
    let list = heads.len() > 1;
    heads
        .iter()
        .map(|h| Login {
            list,
            ..authority(h)
        })
        .filter(|l| l.user.is_some() || l.host.is_some())
        .collect()
}

/// The login names and servers that S names as USER@HOST:/PATH, as
/// restic's `sftp:USER@HOST:PATH` or as USER@HOST:POOL/DATASET (syncoid,
/// znapzend's properties; a ZFS snapshot's name has no '/'): a kernel built
/// elsewhere (`root@oldbox:/usr/obj`), where a dataset is sent.
pub(super) fn path_logins(s: &str) -> Vec<Login> {
    let mut out = Vec::new();
    for (at, _) in s.match_indices('@') {
        let st = run_back(s, at, local_char);
        let en = run_on(s, at + 1, host_char);
        let (user, host) = (&s[st..at], &s[at + 1..en]);
        let path = &s[en..run_on(s, en, |c| !c.is_whitespace() && !"\"'".contains(c))];
        // Not a URL's password and port (https://zelda:pw@nas:8000/).
        let dataset = path.starts_with(':')
            && path.contains('/')
            && !path[1..].starts_with(|c: char| c.is_ascii_digit())
            && (host.starts_with(char::is_alphabetic) || host.parse::<Ipv4Addr>().is_ok())
            && !s[..st].ends_with(|c: char| !c.is_whitespace() && !"\"'=,([<".contains(c));
        let remote = path.starts_with(":/")
            || path.starts_with(':') && s[..st].ends_with("sftp:")
            || dataset;
        if !user.is_empty() && remote && !builder(host) {
            out.push(authority(&s[st..en]));
        }
    }
    out
}

/// The login names and servers in one word of a kernel command line: an NFS,
/// CIFS, NBD or iSCSI root (dracut's and the kernel's own forms) and
/// `KEY=URL`.  A URL
/// alone is a mirror's (sysupdate's sources), unless it has a login name.
pub(super) fn word_logins(w: &str) -> Vec<Login> {
    let mut out = Vec::new();
    if let Some((k, _)) = w.split_once("://") {
        out = text_logins(w);
        out.retain(|l| k.contains('=') || l.user.is_some());
    }
    for pre in [
        "nfsroot=",
        "root=nfs:",
        "root=nfs4:",
        "netroot=nfs:",
        "netroot=nfs4:",
        "cifsroot=",
    ] {
        if let Some(source) = w.strip_prefix(pre) {
            out.extend(mount_logins(source, false));
        }
    }
    for pre in [
        "netroot=iscsi:",
        "root=iscsi:",
        "iscsi:",
        "netroot=nbd:",
        "root=nbd:",
        "nbd:",
    ] {
        // [USER:PASSWORD@]SERVER:PROTOCOL:PORT:LUN:TARGET, SERVER:PORT; in
        // quotes without the key.
        if let Some(r) = w.strip_prefix(pre) {
            let (user, target) = r.rsplit_once('@').map_or(("", r), |(u, t)| (u, t));
            let user = user.split(':').next().unwrap_or("");
            let host = if target.starts_with('[') {
                target
            } else {
                target.split(':').next().unwrap_or("")
            };
            out.push(authority(&format!("{user}@{host}")));
        }
    }
    let own = ["rd.iscsi.username=", "rd.iscsi.in.username=", "cifsuser="];
    // cifsroot=//SERVER/SHARE,username=USER
    let share = w.strip_prefix("cifsroot=").unwrap_or("").split(',');
    let users = own
        .iter()
        .filter_map(|pre| w.strip_prefix(pre))
        .chain(share.filter_map(|o| {
            o.strip_prefix("username=")
                .or_else(|| o.strip_prefix("user="))
        }));
    out.extend(users.map(|u| authority(&format!("{u}@"))));
    out
}

/// The login names and servers in a program's output that may hold a
/// backslash, from the text as it is (`opened` takes the \n of `CORP\nancy`
/// for a line's end): restic's `... on HOST by USER (UID 1000, GID 1000)` (a
/// lock) and `snapshot ... at TIME by CORP\zelda@HOST`, and the kernel's
/// `\\HOST has not responded`.
pub(super) fn raw_logins(s: &str) -> Vec<Login> {
    let mut out = Vec::new();
    let line = |i: usize| s[..i].rsplit('\n').next().unwrap_or("");
    // In a quoted string a domain's backslash is doubled, and one alone an
    // escape's ("reset by peer\nzelda@tower").
    let escape = |st: usize, name: &str| {
        name.replace(r"\\", "").contains('\\') && line(st).matches('"').count() % 2 == 1
    };
    for (i, _) in s.match_indices(" (UID ") {
        let Some((before, user)) = line(i).rsplit_once(" by ") else {
            continue;
        };
        if escape(i - user.len(), user) {
            continue;
        }
        let mut before = before.rsplit(' ');
        let host = before.next().unwrap_or("");
        let on = before.next() == Some("on");
        out.push(Login {
            user: user.split('@').next().map(str::to_string),
            host: authority(host).host.filter(|_| on),
            said: true,
            list: false,
        });
    }
    for (i, by) in s.match_indices(" by ") {
        let st = i + by.len();
        // NT AUTHORITY\SYSTEM and TOWER\Zelda Smith have a space.
        let nt = if s[st..].starts_with("NT ") { 3 } else { 0 };
        let domain = run_on(s, st + nt, local_char);
        let en = run_on(s, domain, |c| local_char(c) || "\\ ".contains(c));
        if s[domain..].starts_with('\\') && s[en..].starts_with('@') && !escape(st, &s[st..en]) {
            out.push(Login {
                user: Some(s[st..en].to_string()),
                ..authority(&s[en + 1..run_on(s, en + 1, host_char)])
            });
        }
    }
    for (i, _) in s.match_indices(" has not responded") {
        let st = run_back(s, i, host_char);
        if s[..st].ends_with(r"\\") {
            out.push(authority(&s[st..i]));
        }
    }
    out
}

/// The login names and servers in a program's output: a URL's, those of
/// restic's own messages, `snapshot ... at TIME by USER@HOST` and
/// `sftp:HOST:FOLDER`, and those of ssh's, the kernel's, mount(8)'s and
/// curl's (`SAID_BEFORE`).  A lock's: `raw_logins`.
pub(super) fn text_logins(s: &str) -> Vec<Login> {
    let mut out = Vec::new();
    for (i, _) in s.match_indices("://") {
        let st = i + 3;
        let end = run_on(s, st, |c| !c.is_whitespace() && !"/\"'`<>()|\\".contains(c));
        let l = authority(&s[st..end]);
        if l.user.is_some() || l.host.as_deref().is_some_and(private_host) {
            out.push(l);
        }
    }
    let word = |i: usize| &s[i..run_on(s, i, |c| !c.is_whitespace() && !"\"'(),;\\]".contains(c))];
    for (i, by) in s.match_indices(" by ") {
        let st = i + by.len();
        let w = word(st);
        if let Some((u, h)) = w.rsplit_once('@') {
            if !u.is_empty() && !h.is_empty() && !file_name(h) {
                out.push(authority(w));
            }
        }
    }
    for pre in SAID_BEFORE {
        for (i, _) in s.match_indices(pre) {
            let h = word(i + pre.len()).trim_end_matches(':');
            // Not a help text's `--host HOST` or `--host host`, nor
            // dockerd's `--host=unix:///run/docker.sock`.
            let help = h == "host" || h.chars().all(|c| c.is_ascii_uppercase());
            if !pre.starts_with("--host") || !(help || h.contains("://")) {
                out.push(authority(h));
            }
        }
    }
    // Go's `certificate is valid for A, *.B, not C`.
    for (i, pre) in s.match_indices("certificate is valid for ") {
        let line = s[i + pre.len()..].lines().next().unwrap_or("");
        for h in line.split(", ") {
            let not = h.strip_prefix("not ");
            let h = not.unwrap_or(h).trim_start_matches("*.");
            let name = &h[..run_on(h, 0, |c| host_char(c) || c == ':')];
            if name == h || not.is_some() {
                out.push(Login {
                    list: true,
                    ..authority(name)
                });
            }
            if not.is_some() {
                break;
            }
        }
    }
    for (i, pre) in s.match_indices("Connection to ") {
        let h = word(i + pre.len());
        let rest = &s[i + pre.len() + h.len()..];
        if rest.starts_with(" closed") || rest.starts_with(" port ") {
            out.push(authority(h));
        }
    }
    for (i, pre) in s.match_indices("sftp:") {
        let w = word(i + pre.len());
        if let Some((h, _)) = w.split_once(':').filter(|(h, _)| !h.contains(['@', '/'])) {
            out.push(authority(h));
        }
    }
    // ssh's own messages, a prompt, a command, mdadm.conf's line and a kernel
    // someone built themself.
    for (at, _) in s.match_indices('@') {
        let (st, en) = (run_back(s, at, local_char), run_on(s, at + 1, host_char));
        let (head, tail) = (&s[..st], &s[en..]);
        let user = &s[st..at];
        let host = s[at + 1..en].trim_end_matches('.');
        let built = || {
            let mut w = head.rsplit(' ');
            tail.starts_with(')')
                && w.next() == Some("(")
                && w.nth(1) == Some("version")
                && !(KERNEL_BUILDERS.contains(&user) || user.starts_with("linux-"))
                && private_host(host)
        };
        // [zelda@tower backup]$
        let prompt = || {
            let line = || tail.lines().next().and_then(|l| l.split_once(']'));
            head.ends_with('[')
                && tail.starts_with(' ')
                && line().is_some_and(|(_, t)| t.starts_with(['$', '#']))
        };
        let login = [": Permission denied", "'s password", ":~"]
            .iter()
            .any(|t| tail.starts_with(t))
            || head.ends_with("ssh ")
            || head.ends_with("MAILADDR ") && !s[at..en].contains('.')
            || built()
            || prompt();
        if login && !user.is_empty() && !head.ends_with('/') && !file_name(host) && !builder(host) {
            out.push(authority(&format!("{user}@{host}")));
        }
    }
    out
}

/// The machines and login names in a program's JSON (`restic snapshots
/// --json`), which isn't a document of bko-holt's.
pub(super) fn json_names(s: &str) -> Vec<Login> {
    let mut out = Vec::new();
    for (key, is_host) in [("\"hostname\"", true), ("\"username\"", false)] {
        for (i, _) in s.match_indices(key) {
            // A login name's domain as it stands there, CORP\\zelda.
            let ends: &[char] = if is_host {
                &['"', '\\', '\n']
            } else {
                &['"', '\n', '\t']
            };
            let value = s[i + key.len()..]
                .trim_start()
                .strip_prefix(':')
                .and_then(|r| r.trim_start().strip_prefix('"'))
                .and_then(|r| r.split(ends).next())
                .map(|v| v.trim_end_matches('\\'))
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            let (user, host) = if is_host {
                (None, value)
            } else {
                (value, None)
            };
            out.push(Login {
                user,
                host,
                ..Login::default()
            });
        }
    }
    out
}

/// The login names in udisks' mount points, /run/media/USER/VOLUME (true)
/// and /media/USER/VOLUME (false: there the folder can be anything else).
pub(super) fn media_users(s: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    for (i, pre) in s.match_indices("/media/") {
        let head = &s[..i];
        let run = head.ends_with("/run");
        let path = |c: char| c.is_alphanumeric() || "/_-.".contains(c);
        if !run && head.ends_with(path) {
            continue;
        }
        let rest = &s[i + pre.len()..];
        let Some((u, volume)) = rest.split_once('/') else {
            continue;
        };
        // cdrom0, usb1, sda1, xvda1, mmcblk0p1 (SteamOS): a drive's.
        let name = u.trim_end_matches(|c: char| c.is_ascii_digit());
        let drive = [
            "cdrom", "dvd", "floppy", "usb", "sd", "sdcard", "sr", "loop", "dm-",
        ]
        .contains(&name)
            || ["mmcblk", "nvme"].iter().any(|d| u.starts_with(d))
            || ["sd", "hd", "vd", "xvd"]
                .iter()
                .any(|d| name.len() == d.len() + 1 && name.starts_with(d));
        if user_like(u)
            && !drive
            && !generic_login(name)
            // overlayroot's own (Nitrux's lower and upper).
            && !["root-ro", "root-rw"].contains(&u)
            && !volume.is_empty()
            && !volume.starts_with(|c: char| c.is_whitespace() || "\"'".contains(c))
        {
            out.push((u, run));
        }
    }
    out
}

/// The host name in the kernel's `ip=CLIENT:SERVER:GATEWAY:NETMASK:HOST:...`
/// (an IPv6 address there is in brackets).
pub(super) fn ip_param_host(word: &str) -> Option<&str> {
    let v = word.strip_prefix("ip=")?;
    let (mut depth, mut field, mut st) = (0u32, 0, 0);
    for (i, c) in v.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                if field == 4 {
                    return Some(&v[st..i]).filter(|h| !h.is_empty());
                }
                field += 1;
                st = i + 1;
            }
            _ => {}
        }
    }
    (field == 4).then(|| &v[st..]).filter(|h| !h.is_empty())
}

/// S with the escapes of a JSON string opened, for a text that may be
/// JSON: `\nzelda@example.org` isn't nzelda's address.
pub(super) fn opened(s: &str) -> String {
    let mut out = s.to_string();
    for (escape, c) in [
        ("\\n", "\n"),
        ("\\r", "\n"),
        ("\\t", "\t"),
        ("\\\"", "\""),
        ("\\u003c", "<"),
        ("\\u003e", ">"),
        ("\\u0026", "&"),
    ] {
        if out.contains(escape) {
            out = out.replace(escape, c);
        }
    }
    out
}

/// What looks like an e-mail or IP address in a finished text, each once:
/// what is left after redaction, whatever the Collector learned.  Not a
/// public IP address with nothing beside it, which may be a version.
pub fn leftovers(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in opened(text).lines() {
        for (a, b) in mail_spans(line).into_iter().chain(ip_spans(line, false)) {
            if !out.iter().any(|x| x == &line[a..b]) {
                out.push(line[a..b].to_string());
            }
        }
    }
    out
}
