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

/// The e-mail addresses in S, as byte ranges: LOCAL@DOMAIN, where the '@' may
/// be a URL's `%40`.  Not a unit, a file, a sysupdate pattern or a ZFS
/// snapshot, which only look like one, nor an address that names no one: a
/// public mailing list's or a BSD project's build machine's.
pub(super) fn mail_spans(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (at, sign) in s.match_indices(['@', '%']) {
        let after = match sign {
            "@" => at + 1,
            _ if s[at..].starts_with("%40") => at + 3,
            _ => continue,
        };
        // Not back into the address before it ("a@b.org@c.org").
        let previous = spans.last().map_or(0, |&(_, end)| end);
        let start = run_back(s, at, local_char).max(previous);
        // Without a sentence's full stop.
        let domain = s[after..run_on(s, after, host_char)].trim_end_matches(['.', '-']);
        let end = after + domain.len();
        let local = &s[start..at];
        if !local.is_empty()
            && local != HIDDEN
            && is_mail_domain(domain)
            && !file_name(domain)
            && !is_locale(domain)
            && !is_public_list(domain)
            && !is_specifier(local, domain)
            && !is_snapshot(&s[..start], &s[end..])
            && !builder(domain)
        {
            spans.push((start, end));
        }
    }
    spans
}

/// Whether DOMAIN has a dot and ends as a top-level domain does: in letters,
/// more than one, or in one written as `xn--p1ai`.
fn is_mail_domain(domain: &str) -> bool {
    let Some((_, last)) = domain.rsplit_once('.') else {
        return false;
    };
    let last = last.to_lowercase();
    domain.split('.').all(|label| !label.is_empty())
        && last.chars().count() > 1
        && (last.starts_with("xn--") || last.chars().all(char::is_alphabetic))
}

/// GRUB's `en@quot.mo`, but not `zelda@umac.mo`.
fn is_locale(domain: &str) -> bool {
    domain
        .rsplit_once('.')
        .is_some_and(|(name, last)| last.eq_ignore_ascii_case("mo") && LOCALES.contains(&name))
}

/// A public mailing list's, as in a kernel's build signature
/// (`debian-kernel@lists.debian.org`), but not `zelda@lists.corp.example`.
fn is_public_list(domain: &str) -> bool {
    let list = ["lists.", "vger."].iter().any(|l| domain.starts_with(l));
    list && !private_host(domain)
}

/// A sysupdate pattern's @v, @u...: one letter, after a separator
/// (`kde-linux_@v.erofs.caibx`).
fn is_specifier(local: &str, domain: &str) -> bool {
    let one_letter = domain
        .split_once('.')
        .is_some_and(|(first, _)| first.len() == 1 && "vufagrtmsdlh".contains(first));
    one_letter && local.ends_with(['_', '-', '.'])
}

/// Whether what stands between HEAD and TAIL is a ZFS snapshot
/// (`rpool/ROOT/debian@before.upgrade`): a name after a '/', at the end of
/// its word.
fn is_snapshot(head: &str, tail: &str) -> bool {
    let folder = &head[run_back(head, head.len(), |c| !apart(c))..];
    // A path may hold an address, a domain's home directory
    // (/home/alice@corp.example; tar writes home/...).
    let path = folder.starts_with('/') || folder.starts_with("home/");
    // So may a subvolume's name (@home/...).
    let subvolume = folder.contains('@');
    folder.ends_with('/') && !path && !subvolume && !tail.starts_with('/')
}

/// The IP addresses in S, as byte ranges, IPv4's first: none that every
/// machine has (a loopback or multicast address, 0.0.0.0, a netmask).  Four
/// numbers can be a version too (cryptsetup 2.8.6.2): they are an address in
/// a private range, or where something beside them says so
/// (`is_said_address`), or in FREE text, such as a log, where one of them is
/// larger than a version's are.
pub(super) fn ip_spans(s: &str, free: bool) -> Vec<(usize, usize)> {
    let mut spans = ipv4_spans(s, free);
    spans.extend(ipv6_spans(s));
    spans
}

/// The runs of OK characters in S, as byte ranges.
fn runs(s: &str, ok: impl Fn(char) -> bool + Copy) -> impl Iterator<Item = (usize, usize)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        let start = from + s[from..].find(ok)?;
        from = run_on(s, start, ok);
        Some((start, from))
    })
}

/// The characters of an IPv4 address.
fn ipv4_char(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

/// `ip_spans`, IPv4's.
fn ipv4_spans(s: &str, free: bool) -> Vec<(usize, usize)> {
    // autorewritten
    let mut spans = Vec::new();
    for (start, end) in runs(s, ipv4_char) {
        // Without a sentence's full stop.
        let numbers = s[start..end].trim_end_matches('.');
        let Ok(ip) = numbers.parse::<Ipv4Addr>() else {
            continue;
        };
        let end = start + numbers.len();
        let (head, tail) = (&s[..start], &s[end..]);
        let no_version = || free && ip.octets().iter().any(|&n| n > 31);
        if !is_common(ip)
            && stands_alone(head, tail)
            && (is_private(ip) || no_version() || is_said_address(head, tail))
        {
            spans.push((start, end));
        }
    }
    spans
}

/// Whether every machine has IP (loopback, multicast, 0.x), or it is a netmask.
fn is_common(ip: Ipv4Addr) -> bool {
    matches!(ip.octets()[0], 0 | 255) || ip.is_loopback() || ip.is_multicast()
}

/// Whether IP is in a private range, 100.64.0.0/10 (a provider's own) among
/// them.
fn is_private(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private() || ip.is_link_local() || a == 100 && b & 0xc0 == 64
}

/// Whether the four numbers between HEAD and TAIL are a word of their own,
/// not a part of one (`v10.0.2.6`, `unzip-6.0.0.1`, `10.0.2.6-1`).
fn stands_alone(head: &str, tail: &str) -> bool {
    // autorewritten
    let glued = |c: char| c.is_alphanumeric() || "_+~-".contains(c);
    // A range's two ends (192.168.1.5-192.168.1.9).
    let is_ipv4 = |t: &str| t.trim_end_matches('.').parse::<Ipv4Addr>().is_ok();
    let ends_range = head
        .strip_suffix('-')
        .is_some_and(|h| is_ipv4(&h[run_back(h, h.len(), ipv4_char)..]));
    let starts_range = tail
        .strip_prefix('-')
        .is_some_and(|t| is_ipv4(&t[..run_on(t, 0, ipv4_char)]));
    let starts = !head.ends_with(glued) || ends_range || is_after_by_path(head);
    // mount.cifs prints no space there.
    let ends = !tail.starts_with(glued) || starts_range || tail.starts_with(UNABLE);
    starts && ends
}

/// Whether HEAD ends as udev's /dev/disk/by-path/ip-ADDRESS:3260-iscsi-...
/// does before the address.
fn is_after_by_path(head: &str) -> bool {
    head.strip_suffix("ip-")
        .is_some_and(|h| !h.ends_with(char::is_alphanumeric))
}

/// Whether something beside the four numbers between HEAD and TAIL says that
/// they are an address, not a version.
fn is_said_address(head: &str, tail: &str) -> bool {
    // autorewritten
    let ends_word = |c: char| c.is_whitespace() || "\"'".contains(c);
    // addr=203.0.113.5, rw=@203.0.113.0, zelda@[203.0.113.5], //203.0.113.5
    let before = head.ends_with(['=', '@', '[']) || head.ends_with("//") || is_after_by_path(head);
    // ip=203.0.113.10::203.0.113.1:255.255.255.192:..., a field of the same
    // word; not `1:2.8.6.2`, a package's epoch.
    let word = || &head[run_back(head, head.len(), |c| !ends_word(c))..];
    let is_field = || head.ends_with(':') && word().contains('=');
    // 203.0.113.5:/export, 203.0.113.5:6789
    let path_or_port = tail
        .strip_prefix(':')
        .is_some_and(|t| t.starts_with(|c: char| c == '/' || c.is_ascii_digit()));
    // 203.0.113.0/24, not a folder's /usr/lib/1.2.3.4/64.
    let mask = tail.strip_prefix('/').is_some_and(|t| {
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        (1..=2).contains(&digits) && !head.ends_with('/')
    });
    before || path_or_port || mask || is_field()
}

/// `ip_spans`, IPv6's: hex digits and colons, a digit among them (`add::dec`
/// is none).
fn ipv6_spans(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    // No '-': a range's ("2001:db8::5-2001:db8::9").
    let glued = |c: char| c.is_alphanumeric() || "_+~".contains(c);
    let mut spans = Vec::new();
    for (mut start, end) in runs(s, |c| c.is_ascii_hexdigit() || c == ':') {
        // What belongs to the word before it ("via:fe80::1").
        if s[..start].ends_with(glued) {
            start = run_on(s, start, |c| c.is_ascii_hexdigit());
        }
        // One colon at either end is the text's ("addr:fe80::1: refused").
        let run = &s[start..end];
        let run = run
            .strip_prefix(':')
            .filter(|r| !r.starts_with(':'))
            .unwrap_or(run);
        let start = end - run.len();
        let run = run
            .strip_suffix(':')
            .filter(|r| !r.ends_with(':'))
            .unwrap_or(run);
        let end = start + run.len();
        if run.len() < 4 || !run.contains(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Ok(ip) = run.parse::<Ipv6Addr>() else {
            continue;
        };
        let (head, tail) = (&s[..start], &s[end..]);
        // A sentence's full stop may follow it, not the rest of a name.
        let goes_on = tail.starts_with(glued)
            || tail
                .strip_prefix('.')
                .is_some_and(|t| t.starts_with(char::is_alphanumeric));
        // passwd's `1000:1000::/home/amy`; 2001:db8::/32 is a prefix.
        let ids = run.ends_with("::")
            && tail
                .strip_prefix('/')
                .is_some_and(|t| !t.starts_with(|c: char| c.is_ascii_digit()));
        let common = ip.is_loopback() || ip.is_unspecified() || ip.is_multicast();
        let in_word = head.ends_with(glued) || head.ends_with('.');
        if !common && !in_word && !goes_on && !ids {
            spans.push((start, end));
        }
    }
    spans
}

/// The iSCSI names in S, as byte ranges (`iqn.2003-01.org.example.nas:sn.1`):
/// they hold a server's name, a domain or a serial number.
pub(super) fn iqn_spans(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let ends_name = |c: char| c.is_whitespace() || "\"',\\/()".contains(c);
    let mut spans = Vec::new();
    for (start, iqn) in s.match_indices("iqn.") {
        let starts_word = !s[..start].ends_with(char::is_alphanumeric);
        // 2003-01: when the domain was the maker's.
        let has_date = s[start + iqn.len()..].starts_with(|c: char| c.is_ascii_digit());
        if starts_word && has_date {
            let name = &s[start..run_on(s, start, |c| !ends_name(c))];
            // udev's link: ...-iscsi-IQN-lun-0-part1.
            let name = name.split_once("-lun-").map_or(name, |(iqn, _)| iqn);
            spans.push((start, start + name.trim_end_matches(['.', ':']).len()));
        }
    }
    spans
}

/// A login name and a server, as one place names them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Login {
    pub(super) user: Option<String>,
    pub(super) host: Option<String>,
    /// Whether one of restic's messages names them, as words of a sentence.
    pub(super) said: bool,
    /// Whether it is one of a mount's several servers (Ceph's monitors) or
    /// of a certificate's.
    pub(super) list: bool,
}

/// S up to its first STOP, all of it where there is none.
fn up_to(s: &str, stop: char) -> &str {
    s.split_once(stop).map_or(s, |(start, _)| start)
}

/// `[USER[:PASSWORD]@]HOST[:PORT]`'s user and host, an IPv6 address
/// without its brackets.
fn authority(a: &str) -> Login {
    // autorewritten
    let (login, server) = a.rsplit_once('@').unwrap_or(("", a));
    let user = up_to(login, ':');
    let host = if let Some(ipv6) = server.strip_prefix('[') {
        up_to(ipv6, ']')
    } else if server.matches(':').count() > 1 {
        // An IPv6 address without brackets.
        server
    } else {
        up_to(server, ':')
    };
    let is_name = |x: &str| !x.is_empty() && x.chars().all(|c| local_char(c) || c == ':');
    Login {
        user: (is_name(user) && user != HIDDEN).then(|| user.to_string()),
        host: is_name(host).then(|| host.to_string()),
        ..Login::default()
    }
}

/// The servers in a mount's source and the login names before them, after
/// FUSE's `sshfs#` or not (`mount_authorities` has the forms).  None for a
/// source that is a device, a dataset or a word.
pub(super) fn mount_logins(source: &str, net: bool) -> Vec<Login> {
    // autorewritten
    let servers = mount_authorities(source, net);
    let list = servers.len() > 1;
    servers
        .into_iter()
        .map(|server| Login {
            list,
            ..authority(server)
        })
        .filter(|login| login.user.is_some() || login.host.is_some())
        .collect()
}

/// The parts of a mount's source that `authority` knows, USER@ before each or
/// not.  Two forms are only a network mount's (NET): elsewhere `USER@HOST:x`
/// is a ZFS snapshot.
fn mount_authorities(source: &str, net: bool) -> Vec<&str> {
    // autorewritten
    let (fuse, s) = source
        .split_once('#')
        .filter(|(kind, _)| kind.bytes().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(("", source));
    // `//HOST/SHARE` (CIFS), a URL (davfs).
    let url = s
        .strip_prefix("//")
        .or_else(|| s.split_once("://").map(|(_, rest)| rest));
    if let Some(rest) = url {
        return vec![up_to(rest, '/')];
    }
    // USER:PASSWORD@HOST/FOLDER, without the password by now.
    if fuse == "curlftpfs" {
        return vec![up_to(s, '/')];
    }
    // `HOST:/PATH` (NFS, sshfs), Ceph's `HOST:PORT,HOST:PORT:/PATH`; not a
    // bind mount's `/data:/data`.
    if let Some((servers, _)) = s.split_once(":/")
        && !servers.contains(['/', '=', ' '])
    {
        return servers.split(',').collect();
    }
    if !net {
        return Vec::new();
    }
    let part = if s.contains("=/") {
        // Ceph's `USER@FSID.NAME=/` names no server.
        s.find('@').map(|at| &s[..=at])
    } else {
        // sshfs's folder under the home directory: `USER@HOST:`,
        // `USER@HOST:FOLDER`, `USER@[2001:db8::5]:FOLDER`.
        let end = s.find("]:").map(|i| i + 1).or_else(|| s.find(':'));
        end.map(|end| &s[..end])
            .filter(|server| server.contains('@') && !server.contains(['/', '=', ' ', ',']))
    };
    part.into_iter().collect()
}

/// The login names and servers that S names as USER@HOST:/PATH, as
/// restic's `sftp:USER@HOST:PATH` or as USER@HOST:POOL/DATASET: a kernel
/// built elsewhere (`root@oldbox:/usr/obj`), where a dataset is sent.
pub(super) fn path_logins(s: &str) -> Vec<Login> {
    // autorewritten
    let mut logins = Vec::new();
    for (at, _) in s.match_indices('@') {
        let start = run_back(s, at, local_char);
        let end = run_on(s, at + 1, host_char);
        let (head, user, host) = (&s[..start], &s[start..at], &s[at + 1..end]);
        let Some(path) = s[end..].strip_prefix(':') else {
            continue;
        };
        let remote =
            path.starts_with('/') || head.ends_with("sftp:") || is_dataset(head, host, path);
        if remote && !user.is_empty() && !builder(host) {
            logins.push(authority(&s[start..end]));
        }
    }
    logins
}

/// Whether HOST and PATH, what follows its ':', are where syncoid or
/// znapzend's properties send a dataset (`zelda@tower:tank/b`).  HEAD is the
/// text before the login name.
fn is_dataset(head: &str, host: &str, path: &str) -> bool {
    // autorewritten
    let starts_word = !head.ends_with(|c: char| !c.is_whitespace() && !"\"'=,([<".contains(c));
    // Not a number, as in a device's path (`disk@0:a/x`).
    let is_host = host.starts_with(char::is_alphabetic) || host.parse::<Ipv4Addr>().is_ok();
    // Not a URL's password and port (https://zelda:pw@nas:8000/).
    let is_port = path.starts_with(|c: char| c.is_ascii_digit());
    // A ZFS snapshot's name has no '/' (`rpool@zfs-auto-snap:daily`).
    let word = run_on(path, 0, |c| !c.is_whitespace() && !"\"'".contains(c));
    starts_word && is_host && !is_port && path[..word].contains('/')
}

/// Before a mount's source on a kernel command line, dracut's and the
/// kernel's own forms.
const MOUNT_ROOTS: [&str; 6] = [
    "nfsroot=",
    "root=nfs:",
    "root=nfs4:",
    "netroot=nfs:",
    "netroot=nfs4:",
    "cifsroot=",
];
/// Before an iSCSI or NBD server there; in quotes (`netroot="iscsi:..."`)
/// it stands without the key.
const BLOCK_ROOTS: [&str; 6] = [
    "netroot=iscsi:",
    "root=iscsi:",
    "iscsi:",
    "netroot=nbd:",
    "root=nbd:",
    "nbd:",
];
/// Before a login name there.
const LOGIN_KEYS: [&str; 3] = ["rd.iscsi.username=", "rd.iscsi.in.username=", "cifsuser="];

/// The login names and servers in one word of a kernel command line: an NFS,
/// CIFS, NBD or iSCSI root and `KEY=URL`.
pub(super) fn word_logins(w: &str) -> Vec<Login> {
    // autorewritten
    let mut logins = Vec::new();
    if let Some((key, _)) = w.split_once("://") {
        // A URL alone is a mirror's (sysupdate's sources), unless it has a
        // login name.
        logins = text_logins(w);
        logins.retain(|login| key.contains('=') || login.user.is_some());
    }
    // No word starts with two of a table's.
    let after = |starts: &[&str]| starts.iter().find_map(|start| w.strip_prefix(start));
    if let Some(source) = after(&MOUNT_ROOTS) {
        logins.extend(mount_logins(source, false));
    }
    if let Some(target) = after(&BLOCK_ROOTS) {
        logins.push(block_login(target));
    }
    // cifsroot=//SERVER/SHARE,username=USER
    let options = w.strip_prefix("cifsroot=").unwrap_or("").split(',');
    let share_users = options.filter_map(|option| {
        option
            .strip_prefix("username=")
            .or_else(|| option.strip_prefix("user="))
    });
    let users = after(&LOGIN_KEYS).into_iter().chain(share_users);
    logins.extend(users.map(|user| authority(&format!("{user}@"))));
    logins
}

/// The login of `[USER:PASSWORD@]SERVER:PROTOCOL:PORT:LUN:TARGET` (iSCSI) or
/// `SERVER:PORT` (NBD), an IPv6 address in brackets.
fn block_login(target: &str) -> Login {
    let server = target.rfind('@').map_or(0, |at| at + 1);
    if target[server..].starts_with('[') {
        return authority(target);
    }
    // Several colons would be an IPv6 address to `authority`.
    authority(&target[..run_on(target, server, |c| c != ':')])
}

/// The login names and servers in a program's output that may hold a
/// backslash, from the text as it is (`opened` takes the \n of `CORP\nancy`
/// for a line's end): those of restic's locks and snapshots, and the
/// kernel's `\\HOST has not responded`.
pub(super) fn raw_logins(s: &str) -> Vec<Login> {
    let locks = s.match_indices(" (UID ");
    let snapshots = s.match_indices(" by ");
    let silent = s.match_indices(" has not responded");
    locks
        .filter_map(|(end, _)| lock_login(s, end))
        .chain(snapshots.filter_map(|(i, by)| domain_login(s, i + by.len())))
        .chain(silent.filter_map(|(end, _)| cifs_server(s, end)))
        .collect()
}

/// The line that END is in, up to END.
fn line_to(s: &str, end: usize) -> &str {
    s[..end].rsplit('\n').next().unwrap_or("")
}

/// Whether a backslash in NAME, which starts at START, is a JSON escape's
/// ("reset by peer\nzelda@tower"): one alone in a quoted string, where a
/// domain's is doubled.
fn has_escape(s: &str, start: usize, name: &str) -> bool {
    let quoted = || line_to(s, start).matches('"').count() % 2 == 1;
    name.replace(r"\\", "").contains('\\') && quoted()
}

/// restic's lock, `... on HOST by USER (UID 1000, GID 1000)`, USER ending at
/// END.
fn lock_login(s: &str, end: usize) -> Option<Login> {
    // autorewritten
    let (before, user) = line_to(s, end).rsplit_once(" by ")?;
    if has_escape(s, end - user.len(), user) {
        return None;
    }
    let mut words = before.rsplit(' ');
    let host = words.next().unwrap_or("");
    let is_host = words.next() == Some("on");
    Some(Login {
        // Without a domain after it (zelda@corp.example.com).
        user: user.split('@').next().map(str::to_string),
        host: authority(host).host.filter(|_| is_host),
        said: true,
        list: false,
    })
}

/// restic's `snapshot ... at TIME by CORP\zelda@HOST`, the login name from
/// START on.  One without a domain is `text_logins`'.
fn domain_login(s: &str, start: usize) -> Option<Login> {
    // autorewritten
    // NT AUTHORITY\SYSTEM and TOWER\Zelda Smith have a space.
    let nt = if s[start..].starts_with("NT ") { 3 } else { 0 };
    let domain_end = run_on(s, start + nt, local_char);
    if !s[domain_end..].starts_with('\\') {
        return None;
    }
    let end = run_on(s, domain_end, |c| local_char(c) || "\\ ".contains(c));
    let user = &s[start..end];
    let host = s[end..].strip_prefix('@')?;
    if has_escape(s, start, user) {
        return None;
    }
    Some(Login {
        user: Some(user.to_string()),
        ..authority(&host[..run_on(host, 0, host_char)])
    })
}

/// The kernel's `CIFS: VFS: \\HOST has not responded in 180 seconds`, HOST
/// ending at END.
fn cifs_server(s: &str, end: usize) -> Option<Login> {
    let start = run_back(s, end, host_char);
    s[..start]
        .ends_with(r"\\")
        .then(|| authority(&s[start..end]))
}

/// The login names and servers in a program's output: a URL's, those of
/// restic's own messages, `snapshot ... at TIME by USER@HOST` and
/// `sftp:HOST:FOLDER`, and those of ssh's, the kernel's, mount(8)'s, curl's
/// and Go's (`SAID_BEFORE`).  A lock's: `raw_logins`.
pub(super) fn text_logins(s: &str) -> Vec<Login> {
    // autorewritten
    let said = SAID_BEFORE
        .into_iter()
        .flat_map(|before| rests(s, before).filter_map(|rest| said_server(before, rest)));
    let logins = s.match_indices('@');
    rests(s, "://")
        .filter_map(url_login)
        .chain(rests(s, " by ").filter_map(snapshot_login))
        .chain(said)
        .chain(rests(s, "certificate is valid for ").flat_map(certificate_names))
        .chain(rests(s, "Connection to ").filter_map(connection_server))
        .chain(rests(s, "sftp:").filter_map(sftp_server))
        .chain(logins.filter_map(|(at, _)| login_at(s, at)))
        .collect()
}

/// What follows each BEFORE in S, to the end of S.
fn rests<'a>(s: &'a str, before: &'a str) -> impl Iterator<Item = &'a str> {
    s.match_indices(before)
        .map(|(i, before)| &s[i + before.len()..])
}

/// The word that REST starts with, without the punctuation of a message.
fn first_word(rest: &str) -> &str {
    &rest[..run_on(rest, 0, |c| !c.is_whitespace() && !"\"'(),;\\]".contains(c))]
}

/// A URL's login, from after its `://`: only with a login name, or where the
/// server is someone's own.
fn url_login(rest: &str) -> Option<Login> {
    let ends = |c: char| c.is_whitespace() || "/\"'`<>()|\\".contains(c);
    let login = authority(&rest[..run_on(rest, 0, |c| !ends(c))]);
    let own = login.user.is_some() || login.host.as_deref().is_some_and(private_host);
    own.then_some(login)
}

/// restic's `snapshot ... at TIME by USER@HOST`; not `by getty@tty1.service`.
fn snapshot_login(rest: &str) -> Option<Login> {
    let word = first_word(rest);
    let (user, host) = word.rsplit_once('@')?;
    (!user.is_empty() && !host.is_empty() && !file_name(host)).then(|| authority(word))
}

/// The server after BEFORE, one of `SAID_BEFORE`.
fn said_server(before: &str, rest: &str) -> Option<Login> {
    let host = first_word(rest).trim_end_matches(':');
    // A help text's `--host HOST` or `--host host`, dockerd's
    // `--host=unix:///run/docker.sock`.
    let no_host =
        host == "host" || host.chars().all(|c| c.is_ascii_uppercase()) || host.contains("://");
    (!before.starts_with("--host") || !no_host).then(|| authority(host))
}

/// Go's `certificate is valid for A, *.B, not C`, from A on: C is the last.
fn certificate_names(rest: &str) -> Vec<Login> {
    // autorewritten
    let mut names = Vec::new();
    for item in rest.lines().next().unwrap_or("").split(", ") {
        let wanted = item.strip_prefix("not ");
        let host = wanted.unwrap_or(item).trim_start_matches("*.");
        let name = &host[..run_on(host, 0, |c| host_char(c) || c == ':')];
        // An item that is more than a name is the text's ("valid for 101
        // names"), but C has the rest of the message after it.
        if name == host || wanted.is_some() {
            names.push(Login {
                list: true,
                ..authority(name)
            });
        }
        if wanted.is_some() {
            break;
        }
    }
    names
}

/// ssh's `Connection to HOST closed by remote host.` and `Connection to HOST
/// port 22 timed out`; not `Connection to the server was lost`.
fn connection_server(rest: &str) -> Option<Login> {
    let host = first_word(rest);
    let after = &rest[host.len()..];
    (after.starts_with(" closed") || after.starts_with(" port ")).then(|| authority(host))
}

/// restic's `sftp:HOST:FOLDER`.  One with a login name is `path_logins`', and
/// a URL's `sftp://HOST` is `url_login`'s.
fn sftp_server(rest: &str) -> Option<Login> {
    let (host, _) = first_word(rest).split_once(':')?;
    (!host.contains(['@', '/'])).then(|| authority(host))
}

/// USER@HOST with its '@' at AT, where what stands beside it says that it is
/// a login: ssh's own messages, a prompt, a command, mdadm.conf's line and a
/// kernel someone built themself.
fn login_at(s: &str, at: usize) -> Option<Login> {
    // autorewritten
    let start = run_back(s, at, local_char);
    let end = run_on(s, at + 1, host_char);
    let (head, tail) = (&s[..start], &s[end..]);
    let (user, name) = (&s[start..at], &s[at + 1..end]);
    // Without a sentence's full stop.
    let host = name.trim_end_matches('.');
    // A subvolume (/mnt/@home) or a file (/etc/x@y).
    if user.is_empty() || head.ends_with('/') {
        return None;
    }
    let is_login = [": Permission denied", "'s password", ":~"]
        .iter()
        .any(|said| tail.starts_with(said))
        || head.ends_with("ssh ")
        // With a dot it is an e-mail address.
        || head.ends_with("MAILADDR ") && !name.contains('.')
        || is_own_kernel(head, user, host, tail)
        || is_prompt(head, tail);
    (is_login && !file_name(host) && !builder(host))
        .then(|| authority(&s[start..at + 1 + host.len()]))
}

/// `Linux version 6.12.0 (zelda@tower) (gcc...`, but not a system's own
/// kernel.
fn is_own_kernel(head: &str, user: &str, host: &str, tail: &str) -> bool {
    // autorewritten
    let after_version = || {
        let mut words = head.rsplit(' ');
        words.next() == Some("(") && words.nth(1) == Some("version")
    };
    tail.starts_with(')')
        && after_version()
        && !KERNEL_BUILDERS.contains(&user)
        && !user.starts_with("linux-")
        && private_host(host)
}

/// `[zelda@tower backup]$ restic...`: the end of a shell's prompt is on the
/// same line.
fn is_prompt(head: &str, tail: &str) -> bool {
    let line = || tail.lines().next().and_then(|line| line.split_once(']'));
    head.ends_with('[')
        && tail.starts_with(' ')
        && line().is_some_and(|(_, typed)| typed.starts_with(['$', '#']))
}

/// The machines and login names in a program's JSON (`restic snapshots
/// --json`), which isn't a document of bko-holt's: the machines first, and
/// an empty `Login` for a value that is no string or empty.
pub(super) fn json_names(s: &str) -> Vec<Login> {
    // autorewritten
    let hosts = json_strings(s, "\"hostname\"", &['"', '\\', '\n']).map(|host| Login {
        host,
        ..Login::default()
    });
    // A login name's domain as it stands there, CORP\\zelda.
    let users = json_strings(s, "\"username\"", &['"', '\n', '\t']).map(|user| Login {
        user,
        ..Login::default()
    });
    hosts.chain(users).collect()
}

/// The string after each KEY and its ':' in S, up to one of ENDS; none for
/// `null` or an empty one.
fn json_strings(s: &str, key: &str, ends: &[char]) -> impl Iterator<Item = Option<String>> {
    s.match_indices(key).map(move |(i, key)| {
        let value = s[i + key.len()..].trim_start().strip_prefix(':')?;
        let string = value.trim_start().strip_prefix('"')?;
        // A backslash at the end is an escaped quote's.
        let name = string.split(ends).next()?.trim_end_matches('\\');
        (!name.is_empty()).then(|| name.to_string())
    })
}

/// The names of the directories where source open has the ESPs that nothing
/// mounts (`crate::boot::TREE_ESP_DIR`), in the backup and on the stick.
pub(super) fn esp_places(s: &str) -> impl Iterator<Item = &str> {
    ["/run/bko-esp/", "/run/bko-holt/source/esp/"]
        .into_iter()
        .flat_map(move |dir| s.split(dir).skip(1))
        .filter_map(|rest| {
            rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .next()
        })
}

/// The login names in udisks' mount points, /run/media/USER/VOLUME (true)
/// and /media/USER/VOLUME (false: there the folder can be anything else).
pub(super) fn media_users(s: &str) -> Vec<(&str, bool)> {
    // autorewritten
    let mut users = Vec::new();
    for (i, media) in s.match_indices("/media/") {
        let head = &s[..i];
        let run = head.ends_with("/run");
        // Inside another path (/usr/share/media/...).
        if !run && head.ends_with(|c: char| c.is_alphanumeric() || "/_-.".contains(c)) {
            continue;
        }
        let Some((folder, volume)) = s[i + media.len()..].split_once('/') else {
            continue;
        };
        let no_volume = volume.is_empty()
            || volume.starts_with(|c: char| c.is_whitespace() || "\"'".contains(c));
        if user_like(folder) && !is_media_folder(folder) && !no_volume {
            users.push((folder, run));
        }
    }
    users
}

/// Whether FOLDER, in /media, is a drive's or a system's own, not a user's.
fn is_media_folder(folder: &str) -> bool {
    // autorewritten
    const DRIVES: [&str; 9] = [
        "cdrom", "dvd", "floppy", "usb", "sd", "sdcard", "sr", "loop", "dm-",
    ];
    // cdrom0, usb1; root1 is as generic as root.
    let name = folder.trim_end_matches(|c: char| c.is_ascii_digit());
    // mmcblk0p1 (SteamOS)
    let numbered = ["mmcblk", "nvme"].iter().any(|d| folder.starts_with(d));
    // sda1, xvda1: one letter more.
    let lettered = ["sd", "hd", "vd", "xvd"]
        .iter()
        .any(|d| name.strip_prefix(d).is_some_and(|letter| letter.len() == 1));
    // overlayroot's own (Nitrux's lower and upper).
    let overlay = ["root-ro", "root-rw"].contains(&folder);
    DRIVES.contains(&name) || numbered || lettered || overlay || generic_login(name)
}

/// The host name in the kernel's `ip=CLIENT:SERVER:GATEWAY:NETMASK:HOST:...`
/// (an IPv6 address there is in brackets).
pub(super) fn ip_param_host(word: &str) -> Option<&str> {
    // autorewritten
    let mut depth = 0_usize;
    let ends_field = |c: char| {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ':' && depth == 0
    };
    let host = word.strip_prefix("ip=")?.split(ends_field).nth(4)?;
    (!host.is_empty()).then_some(host)
}

/// S with the escapes of a JSON string opened, for a text that may be
/// JSON: `\nzelda@example.org` isn't nzelda's address.
pub(super) fn opened(s: &str) -> String {
    // autorewritten
    const ESCAPES: [(&str, &str); 7] = [
        ("\\n", "\n"),
        ("\\r", "\n"),
        ("\\t", "\t"),
        ("\\\"", "\""),
        ("\\u003c", "<"),
        ("\\u003e", ">"),
        ("\\u0026", "&"),
    ];
    let mut text = s.to_string();
    for (escape, c) in ESCAPES {
        if text.contains(escape) {
            text = text.replace(escape, c);
        }
    }
    text
}

/// What looks like an e-mail or IP address in a finished text, each once:
/// what is left after redaction, whatever the Collector learned.  Not a
/// public IP address with nothing beside it, which may be a version.
pub fn leftovers(text: &str) -> Vec<String> {
    // autorewritten
    let mut found: Vec<String> = Vec::new();
    for line in opened(text).lines() {
        for (start, end) in mail_spans(line).into_iter().chain(ip_spans(line, false)) {
            let address = &line[start..end];
            if !found.iter().any(|known| known == address) {
                found.push(address.to_string());
            }
        }
    }
    found
}
