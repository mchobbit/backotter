//! Installed packages from each system's package database (dpkg, pacman,
//! apk, rpm, xbps, eopkg, Portage, pkgtools), the packages boot.packages
//! lists, and debconf's answers: `crate::boot`'s package state, which it
//! re-exports.

use crate::sys::Sys;

/// An installed package, as a system's package database lists it.  The
/// fields' order is the sort order (name, then version, then arch), as the
/// parsers sort their lists.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Package {
    pub name: String,
    pub version: String,
    /// The architecture it's built for; "" where the database has none.
    pub arch: String,
}

impl Package {
    pub(crate) fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        arch: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            arch: arch.into(),
        }
    }
}

/// The package NAME among PACKAGES, when it is installed.
pub(crate) fn find_package<'a>(packages: &'a [Package], name: &str) -> Option<&'a Package> {
    packages.iter().find(|p| p.name == name)
}

/// Whether the package NAME is installed.
pub(crate) fn has_package(packages: &[Package], name: &str) -> bool {
    find_package(packages, name).is_some()
}

/// Installed packages from /var/lib/dpkg/status.
pub(crate) fn parse_dpkg_status(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for stanza in text.split("\n\n") {
        let (mut name, mut ver, mut arch, mut installed) = (None, None, None, false);
        for line in stanza.lines() {
            if let Some(v) = line.strip_prefix("Package: ") {
                name = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Version: ") {
                ver = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Architecture: ") {
                arch = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Status: ") {
                installed = v.split_whitespace().nth(2) == Some("installed");
            }
        }
        if let (Some(n), Some(v), true) = (name, ver, installed) {
            out.push(Package::new(n, v, arch.unwrap_or_default()));
        }
    }
    out
}

/// `SteamOS`'s pacman database, inside its read-only image
/// (`holo-finalize-install` sets `DBPath`; docs/design/steamos.md).
pub(crate) const HOLO_PACMAN_LOCAL: &str = "/usr/lib/holo/pacmandb/local";

/// Installed packages from pacman's local database at LOCAL (Arch's
/// /var/lib/pacman/local, `SteamOS`'s `HOLO_PACMAN_LOCAL`): each
/// `LOCAL/NAME-VERSION/desc` holds %NAME%, %VERSION%, %ARCH%.
pub(crate) fn pacman_packages_in(sys: &Sys, local: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for d in sys.list(local) {
        let Some(t) = sys.read(&format!("{local}/{d}/desc")) else {
            continue;
        };
        let field = |k: &str| {
            let mut it = t.lines();
            it.by_ref().find(|l| l.trim() == k)?;
            it.next().map(|v| v.trim().to_string())
        };
        if let (Some(n), Some(v)) = (field("%NAME%"), field("%VERSION%")) {
            out.push(Package::new(n, v, field("%ARCH%").unwrap_or_default()));
        }
    }
    out.sort();
    out
}

/// Installed packages from apk's database (Alpine): blocks of `K:value`
/// lines, P the name, V the version, A the architecture.
pub(crate) fn parse_apk_installed(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let f = |k: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(k))
                .map(|v| v.trim().to_string())
        };
        if let (Some(n), Some(v)) = (f("P:"), f("V:")) {
            out.push(Package::new(n, v, f("A:").unwrap_or_default()));
        }
    }
    out.sort();
    out
}

/// Installed packages from rpm (Fedora): its database is `SQLite`, so rpm
/// itself reads it.  An error, in words, when it gives none.
pub(crate) fn rpm_packages(sys: &Sys) -> Result<Vec<Package>, String> {
    let t = sys
        .run_slow(
            "rpm",
            &["-qa", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n"],
        )
        .map_err(|why| format!("`rpm -qa` {why}"))?;
    let mut out: Vec<Package> = t
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some(Package::new(f.next()?, f.next()?, f.next().unwrap_or("")))
        })
        .collect();
    if out.is_empty() {
        return Err("`rpm -qa` listed no package".into());
    }
    out.sort();
    Ok(out)
}

/// The package list of a system whose package manager gave none.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unread {
    /// The command, and how it failed.
    pub why: String,
    /// The packages the initramfs generator is known by whose own program
    /// is installed (without a version): what `crate::boot` finds it by.
    pub found: Vec<Package>,
}

/// The initramfs generators of systems with rpm, by their programs: dracut,
/// and `PCLinuxOS`'s mkinitrd (elsewhere a link to dracut, which
/// `boot::mkinitrd_rh` tells by its text).
fn generators_by_program(sys: &Sys) -> Vec<Package> {
    ["dracut", "mkinitrd"]
        .into_iter()
        .filter(|p| {
            ["/usr/bin", "/usr/sbin", "/sbin"]
                .iter()
                .any(|d| sys.is_file(&format!("{d}/{p}")))
        })
        .map(|p| Package::new(p, "", ""))
        .collect()
}

/// Installed packages from xbps's database (Void): a property list whose
/// top-level dict has a dict per package, with `pkgver` ("NAME-VERSION_REV")
/// and `architecture`.
pub(crate) fn parse_xbps_pkgdb(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let (mut name, mut key) = (String::new(), String::new());
    let (mut ver, mut arch) = (String::new(), String::new());
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        let Some(j) = rest[i..].find('>') else { break };
        let tag = &rest[i + 1..i + j];
        let after = &rest[i + j + 1..];
        let body = || {
            after
                .split('<')
                .next()
                .unwrap_or("")
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
        };
        match tag {
            "dict" => depth += 1,
            "/dict" => {
                if depth == 2 {
                    if !ver.is_empty() {
                        let v = ver
                            .strip_prefix(&format!("{name}-"))
                            .unwrap_or(&ver)
                            .to_string();
                        out.push(Package::new(name.clone(), v, arch.clone()));
                    }
                    name.clear();
                    ver.clear();
                    arch.clear();
                }
                depth = depth.saturating_sub(1);
            }
            "key" if depth == 1 => name = body(),
            "key" => key = body(),
            "string" if depth == 2 && key == "pkgver" => ver = body(),
            "string" if depth == 2 && key == "architecture" => arch = body(),
            _ => {}
        }
        rest = after;
    }
    out.sort();
    out
}

/// eopkg's database (Solus): a directory a package.
pub(crate) const EOPKG_PACKAGES: &str = "/var/lib/eopkg/package";

/// An eopkg database directory's name, NAME-VERSION-RELEASE, split into the
/// name (which may hold dashes) and VERSION-RELEASE (VERSION holds none,
/// RELEASE is digits), as testvm/update/pkgset.sh lists it:
/// clr-boot-manager-3.6.0-39 is (clr-boot-manager, 3.6.0-39).
pub(crate) fn split_eopkg(dir: &str) -> Option<(&str, &str)> {
    let r = dir.rfind('-')?;
    let v = dir[..r].rfind('-')?;
    let (name, ver, rel) = (&dir[..v], &dir[v + 1..r], &dir[r + 1..]);
    (!name.is_empty()
        && !ver.is_empty()
        && !rel.is_empty()
        && rel.bytes().all(|c| c.is_ascii_digit()))
    .then(|| (name, &dir[v + 1..]))
}

/// The text of `<tag>` in `xml`'s first `<tag>...</tag>` after `after`
/// (the whole text when `after` is empty), entities left as they are.
fn xml_text<'a>(xml: &'a str, after: &str, tag: &str) -> Option<&'a str> {
    let from = if after.is_empty() {
        0
    } else {
        xml.find(after)? + after.len()
    };
    let open = format!("<{tag}>");
    let i = from + xml[from..].find(&open)? + open.len();
    let j = i + xml[i..].find(&format!("</{tag}>"))?;
    Some(xml[i..j].trim())
}

/// Installed packages from eopkg's database (Solus): each
/// /var/lib/eopkg/package/NAME-VERSION-RELEASE holds metadata.xml (and
/// files.xml).  The name is metadata.xml's <Package><Name> (its first
/// <Name> is the <Source>'s, which a subpackage doesn't share) when the
/// directory's name starts with it, the version the rest of the directory's
/// name (`split_eopkg`, as vm-update lists it), the arch <Architecture>.
pub(crate) fn eopkg_packages(sys: &Sys) -> Vec<Package> {
    let mut out = Vec::new();
    for d in sys.list(EOPKG_PACKAGES) {
        if d.starts_with('.') {
            continue;
        }
        let meta = sys
            .read(&format!("{EOPKG_PACKAGES}/{d}/metadata.xml"))
            .unwrap_or_default();
        let by_meta = xml_text(&meta, "<Package>", "Name").and_then(|n| {
            d.strip_prefix(n)?
                .strip_prefix('-')
                .filter(|v| split_eopkg(&format!("x-{v}")).is_some())
                .map(|v| (n, v))
        });
        let Some((n, v)) = by_meta.or_else(|| split_eopkg(&d)) else {
            continue;
        };
        out.push(Package::new(
            n,
            v,
            xml_text(&meta, "<Package>", "Architecture").unwrap_or(""),
        ));
    }
    out.sort();
    out
}

/// Whether this is Gentoo: baselayout's /etc/gentoo-release, unless
/// os-release says `MocaccinoOS` (`is_mocaccino`), whose ISO carries that
/// file too: the os id wins.
pub(crate) fn is_gentoo(sys: &Sys) -> bool {
    sys.exists("/etc/gentoo-release") && !is_mocaccino(sys)
}

/// Whether this is `MocaccinoOS` (docs/design/mocaccino.md): os-release's
/// `ID=mocaccinoos`.  Built from Gentoo's packages (it has
/// /etc/gentoo-release, no /var/db/pkg), its packages are luet's
/// (`luet_packages`) and its initramfs mocaccino-dracut's.
pub(crate) fn is_mocaccino(sys: &Sys) -> bool {
    crate::osrel::read(sys).is_some_and(|o| o.get("ID") == Some("mocaccinoos"))
}

/// A luet package's `CATEGORY/NAME-VERSION` (`luet search --installed
/// --quiet`'s line) split into its bare name, as Portage's are here, and
/// its version: the version starts after the last dash a digit follows
/// ("kernel/mocaccino-lts-initramfs-6.12.1" is mocaccino-lts-initramfs
/// 6.12.1, "layers/system-x-20261201" system-x 20261201).
pub(crate) fn split_luet(line: &str) -> Option<(&str, &str)> {
    let (cat, pv) = line.split_once('/')?;
    let i = pv
        .char_indices()
        .filter(|&(i, c)| c == '-' && pv[i + 1..].starts_with(|d: char| d.is_ascii_digit()))
        .map(|(i, _)| i)
        .next_back()?;
    (!cat.is_empty() && i > 0 && !cat.contains(char::is_whitespace) && !pv.contains(char::is_whitespace))
        .then(|| (&pv[..i], &pv[i + 1..]))
}

/// Installed packages from luet's system database (`MocaccinoOS`), as luet
/// itself lists them (`luet search --installed --quiet .`, as bs1-common's
/// `luet_packages` lists them), but never from the source's own database:
/// luet opens its bolt file (DB/luet.db, mode 600) read-write, and makes
/// directories beside it, so it reads a private copy (`luet_db_copy`)
/// named by `--system-dbpath`, with `--system-target /` so luet's
/// configuration can't put it elsewhere.  luet's other writes go into
/// that directory too (`luet_env`): by luet's master, every command ends
/// by removing its `system.tmpdir_base` (by default `$TMPDIR/tmpluet`,
/// the source's /tmp/tmpluet), and logs to /var/log/luet.log when
/// luet.yaml turns its log file on (`--logfile ""` turns it off on the
/// command line as well, for a luet that doesn't read the environment's;
/// a luet without that flag fails, and lists nothing).  Names are bare,
/// without the category; luet has no architecture.  Lines that aren't
/// `CATEGORY/NAME-VERSION` (luet's messages) are skipped.  Nothing
/// without root (the database is root's), under --sysroot (no command
/// runs: nothing is copied into the tree), without luet or its database,
/// when the copy can't be made, or when luet fails; the directory, with
/// all luet made in it, goes after (on a panic too), and an earlier
/// dump's left behind goes first (`luet_stale`).
pub(crate) fn luet_packages(sys: &Sys) -> Vec<Package> {
    if !sys.privileged || !sys.runs_commands() || !sys.installed("luet") {
        return Vec::new();
    }
    let Some(db) = luet_db(sys) else {
        return Vec::new();
    };
    luet_stale(sys);
    let dir = format!("{}/luet-db.{}", crate::sys::RUN_DIR, std::process::id());
    let _gone = RemovedAfter(sys.p(&dir));
    let t = if luet_db_copy(sys, &db, &dir) {
        let at = sys.p(&dir).display().to_string();
        let env = luet_env(&at);
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        sys.run_env("luet", &luet_args(&at), &env)
    } else {
        None
    };
    let Some(t) = t else {
        return Vec::new();
    };
    let mut out: Vec<Package> = t
        .lines()
        .filter_map(|l| split_luet(l.trim()))
        .map(|(n, v)| Package::new(n, v, ""))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// luet's arguments in `luet_packages`, AT its private directory (as luet
/// sees it): the installed list, quiet, its log file off, on the copy.
pub(crate) fn luet_args(at: &str) -> [&str; 10] {
    ["search", "--installed", "--quiet", "--logfile", "", "--system-dbpath", at, "--system-target", "/", "."]
}

/// The private directory of `luet_packages`, removed when it goes out of
/// scope, a panic's unwinding too.  Only bko-holt's own directory, made
/// just now (or a leftover of the same name): a link there is removed,
/// never followed.
struct RemovedAfter(std::path::PathBuf);

impl Drop for RemovedAfter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An earlier dump's luet directories (`RUN_DIR/luet-db.PID`) that it
/// didn't remove (killed): each that is a directory of ours (our uid, not
/// a link) whose dump isn't running any more (no /proc/PID) goes; none
/// without /proc, where that can't be told.
fn luet_stale(sys: &Sys) {
    use std::os::unix::fs::MetadataExt;
    if !std::path::Path::new("/proc/self").exists() {
        return;
    }
    let me = std::process::id().to_string();
    let uid = crate::sys::euid();
    for name in sys.list(crate::sys::RUN_DIR) {
        let Some(pid) = name.strip_prefix("luet-db.") else {
            continue;
        };
        if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) || pid == me {
            continue;
        }
        if std::path::Path::new("/proc").join(pid).exists() {
            continue;
        }
        let p = sys.p(&format!("{}/{name}", crate::sys::RUN_DIR));
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir() && m.uid() == uid) {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// luet's environment in `luet_packages`, AT its private directory (as
/// luet sees it), as bs1-common's `luet_packages` sets it: `TMPDIR` (made
/// with the copy) and `system.tmpdir_base` under AT/tmp, the package
/// cache, the log file off and AT/luet.log, and no lock.  The cache path
/// is AT/cache; luet's master joins even an absolute one to its database
/// path (its setCachePath tests the empty `cachepath`, not the setting,
/// for `IsAbs`), so there it is AT/AT/cache (AT/run/bko-holt/luet-db.PID/cache):
/// in AT either way.
pub(crate) fn luet_env(at: &str) -> Vec<(&'static str, String)> {
    vec![
        ("TMPDIR", format!("{at}/tmp")),
        ("LUET_SYSTEM__TMPDIR_BASE", format!("{at}/tmp/tmpluet")),
        ("LUET_SYSTEM__PKGS_CACHE_PATH", format!("{at}/cache")),
        ("LUET_LOGGING__ENABLE_LOGFILE", "false".to_string()),
        ("LUET_LOGGING__PATH", format!("{at}/luet.log")),
        ("LUET_NOLOCK", "true".to_string()),
    ]
}

/// The largest luet database `luet_packages` copies (`MocaccinoOS`'s is 16
/// MiB).
const LUET_DB_MAX: u64 = 1 << 30;

/// luet's system database file: `system.database_path` of
/// /etc/luet/luet.yaml (`MocaccinoOS`: /var/luet/db), else luet's own
/// defaults (/var/luet/db, /var/cache/luet), each with its luet.db; the
/// first that is a file.
pub(crate) fn luet_db(sys: &Sys) -> Option<String> {
    let mut dirs: Vec<String> = Vec::new();
    if let Some(t) = sys.read("/etc/luet/luet.yaml") {
        let mut in_system = false;
        for l in t.lines() {
            let l = l.split(" #").next().unwrap_or("").trim_end();
            if l.trim().is_empty() || l.trim_start().starts_with('#') {
                continue;
            }
            if !l.starts_with([' ', '\t']) {
                in_system = l.trim() == "system:";
                continue;
            }
            if let Some(v) = l.trim().strip_prefix("database_path:").filter(|_| in_system) {
                let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
                if v.starts_with('/') && !v.split('/').any(|p| p == "..") {
                    dirs.push(v.trim_end_matches('/').to_string());
                }
            }
        }
    }
    dirs.extend(["/var/luet/db".to_string(), "/var/cache/luet".to_string()]);
    dirs.into_iter().map(|d| format!("{d}/luet.db")).find(|f| sys.is_file(f))
}

/// DB copied into DIR (a new directory, mode 700, under bko-holt's run
/// directory) as DIR/luet.db, mode 600, read and never written, with
/// DIR/tmp (mode 700) for luet's `TMPDIR` (`luet_env`): whether it was.
fn luet_db_copy(sys: &Sys, db: &str, dir: &str) -> bool {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let run = sys.p(crate::sys::RUN_DIR);
    if std::fs::symlink_metadata(&run).is_err() {
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&run);
    }
    if !std::fs::symlink_metadata(&run).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let d = sys.p(dir);
    let _ = std::fs::remove_dir_all(&d);
    if std::fs::DirBuilder::new().mode(0o700).create(&d).is_err()
        || std::fs::DirBuilder::new().mode(0o700).create(d.join("tmp")).is_err()
    {
        return false;
    }
    let Ok(from) = std::fs::File::open(sys.p(db)) else {
        return false;
    };
    if !from.metadata().is_ok_and(|m| m.is_file() && m.len() <= LUET_DB_MAX) {
        return false;
    }
    let Ok(mut to) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(d.join("luet.db"))
    else {
        return false;
    };
    std::io::copy(&mut std::io::Read::take(from, LUET_DB_MAX), &mut to).is_ok()
}

/// Whether `v` is a Portage version without its revision: `N(.N)*[a-z]?`
/// then any of `_alpha`, `_beta`, `_pre`, `_rc` and `_p`, each with an
/// optional number ("1.0.4", "2.03.39", "`1.2.3b_p20250101`", "9999").
/// Read from the end, as the suffixes come last.
pub(crate) fn is_portage_version(v: &str) -> bool {
    let mut core = v;
    while let Some(i) = core.rfind('_') {
        let word = core[i + 1..].trim_end_matches(|c: char| c.is_ascii_digit());
        if !matches!(word, "alpha" | "beta" | "pre" | "rc" | "p") {
            return false;
        }
        core = &core[..i];
    }
    let core = core
        .strip_suffix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(core);
    !core.is_empty()
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
}

/// A Portage PF ("font-adobe-100dpi-1.0.4", "grub-2.16-r1") split into the
/// package's name and its version with any `-rN` revision ("grub",
/// "2.16-r1").  The name can hold dashes and digits; the version is what
/// follows its last dash once a revision is set aside.
pub(crate) fn split_pf(pf: &str) -> Option<(&str, &str)> {
    let base = match pf.rfind("-r") {
        Some(i) if i + 2 < pf.len() && pf[i + 2..].bytes().all(|c| c.is_ascii_digit()) => &pf[..i],
        _ => pf,
    };
    let j = base.rfind('-')?;
    (j > 0 && is_portage_version(&base[j + 1..])).then(|| (&pf[..j], &pf[j + 1..]))
}

/// Installed packages from Portage's database (Gentoo): a directory per
/// package, /var/db/pkg/CATEGORY/PF, whose files PF and CHOST hold its name
/// and version and the system it was built for (the vdb has no
/// architecture).  Names are bare, without the category, as everywhere
/// here (docs/design/gentoo.md, decision 4).  A merge under way
/// (`-MERGING-PF`) isn't installed yet.
pub(crate) fn portage_packages(sys: &Sys) -> Vec<Package> {
    let mut out = Vec::new();
    for cat in sys.list("/var/db/pkg") {
        let cdir = format!("/var/db/pkg/{cat}");
        if cat.starts_with('.') || !sys.is_dir(&cdir) {
            continue;
        }
        for d in sys.list(&cdir) {
            let dir = format!("{cdir}/{d}");
            if d.starts_with(['-', '.']) || !sys.is_dir(&dir) {
                continue;
            }
            let pf = sys.read_trim(&format!("{dir}/PF")).unwrap_or(d);
            let Some((n, v)) = split_pf(&pf) else {
                continue;
            };
            out.push(Package::new(
                n,
                v,
                sys.read_trim(&format!("{dir}/CHOST")).unwrap_or_default(),
            ));
        }
    }
    out.sort();
    out
}

/// Whether this is Slackware: `aaa_base`'s /etc/slackware-version.
pub(crate) fn is_slackware(sys: &Sys) -> bool {
    sys.is_file("/etc/slackware-version")
}

/// pkgtools' database (Slackware): installpkg's `ADM_DIR`, where
/// /var/log/packages is a link to it since 15.0 (a directory before).
pub(crate) fn pkgtools_dir(sys: &Sys) -> Option<&'static str> {
    ["/var/lib/pkgtools/packages", "/var/log/packages"]
        .into_iter()
        .find(|d| sys.is_dir(d))
}

/// A pkgtools package's file name, NAME-VERSION-ARCH-BUILD, split at its
/// last three dashes (none of the three holds one) into the name, VERSION-BUILD
/// as the version (as dpkg's and rpm's versions carry the packaging
/// revision, and as testvm/update/pkgset.sh lists it: a rebuild is a new
/// version), and the arch: kernel-huge-5.15.161-x86_64-1 is (kernel-huge,
/// 5.15.161-1, `x86_64`).
pub(crate) fn split_pkgtools(file: &str) -> Option<(&str, String, &str)> {
    let mut it = file.rsplitn(4, '-');
    let (build, arch, ver, name) = (it.next()?, it.next()?, it.next()?, it.next()?);
    (!name.is_empty() && !ver.is_empty() && !arch.is_empty() && !build.is_empty())
        .then(|| (name, format!("{ver}-{build}"), arch))
}

/// Installed packages from pkgtools' database (Slackware): a file a
/// package, named NAME-VERSION-ARCH-BUILD (`split_pkgtools`).
pub(crate) fn pkgtools_packages(sys: &Sys) -> Vec<Package> {
    let Some(dir) = pkgtools_dir(sys) else {
        return Vec::new();
    };
    let mut out: Vec<Package> = sys
        .list(dir)
        .iter()
        .filter(|f| !f.starts_with('.'))
        .filter_map(|f| split_pkgtools(f).map(|(n, v, a)| Package::new(n, v, a)))
        .collect();
    out.sort();
    out
}

/// A package database `package_database` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackageDb {
    /// `MocaccinoOS`'s (`luet_packages`).
    Luet,
    Portage,
    Pkgtools,
    Dpkg,
    /// pacman's: `SteamOS`'s `HOLO_PACMAN_LOCAL`, else /var/lib/pacman/local.
    Pacman,
    Rpm,
    Apk,
    Xbps,
    Eopkg,
    /// Guix System's profile manifest (no database).
    Guix,
}

impl PackageDb {
    /// Its name in the dump (`boot.package_db`).
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Luet => "luet",
            Self::Portage => "portage",
            Self::Pkgtools => "pkgtools",
            Self::Dpkg => "dpkg",
            Self::Pacman => "pacman",
            Self::Rpm => "rpm",
            Self::Apk => "apk",
            Self::Xbps => "xbps",
            Self::Eopkg => "eopkg",
            Self::Guix => "guix",
        }
    }

    /// Its packages, or None when the system doesn't have it; Err, why in
    /// words, where rpm, whose database is there, gives none
    /// (`rpm_packages`).
    fn read(self, sys: &Sys) -> Option<Result<Vec<Package>, String>> {
        let list = match self {
            Self::Luet => is_mocaccino(sys).then(|| luet_packages(sys)),
            Self::Portage => is_gentoo(sys).then(|| portage_packages(sys)),
            Self::Pkgtools => is_slackware(sys).then(|| pkgtools_packages(sys)),
            Self::Dpkg => sys
                .read("/var/lib/dpkg/status")
                .map(|t| parse_dpkg_status(&t)),
            // SteamOS's first: its /var may hold an empty /var/lib/pacman too.
            Self::Pacman => [HOLO_PACMAN_LOCAL, "/var/lib/pacman/local"]
                .into_iter()
                .find(|d| sys.is_dir(d))
                .map(|d| pacman_packages_in(sys, d)),
            Self::Rpm => {
                return (sys.is_dir("/var/lib/rpm") || sys.is_dir("/usr/lib/sysimage/rpm"))
                    .then(|| rpm_packages(sys));
            }
            Self::Apk => sys
                .read("/lib/apk/db/installed")
                .map(|t| parse_apk_installed(&t)),
            Self::Xbps => sys
                .list("/var/db/xbps")
                .into_iter()
                .filter(|f| f.starts_with("pkgdb-") && f.ends_with(".plist"))
                .max()
                .and_then(|f| sys.read(&format!("/var/db/xbps/{f}")))
                .map(|t| parse_xbps_pkgdb(&t)),
            Self::Eopkg => sys.is_dir(EOPKG_PACKAGES).then(|| eopkg_packages(sys)),
            Self::Guix => crate::store::is_guix(sys).then(|| crate::store::guix_packages(sys)),
        };
        list.map(Ok)
    }
}

/// The databases in the order `package_database` tries them when
/// os-release names none the system has (`os_release_dbs`).  Guix last:
/// Guix on another system is that system's packages.
const FALLBACK_ORDER: [PackageDb; 7] = [
    PackageDb::Dpkg,
    PackageDb::Pacman,
    PackageDb::Rpm,
    PackageDb::Apk,
    PackageDb::Xbps,
    PackageDb::Eopkg,
    PackageDb::Guix,
];

/// The database of the family an os-release ID or `ID_LIKE` word names
/// (r2bugreport-4): "fedora", "rhel" and "suse" are rpm's whatever else is
/// installed beside it.  None for a word that names no family here.
pub(crate) fn family_db(word: &str) -> Option<PackageDb> {
    Some(match word {
        "debian" | "ubuntu" => PackageDb::Dpkg,
        "arch" | "artix" | "kaos" => PackageDb::Pacman,
        "fedora" | "rhel" | "centos" | "suse" | "sles" | "mandriva" | "mageia" | "qubes" => {
            PackageDb::Rpm
        }
        w if w.starts_with("opensuse") => PackageDb::Rpm,
        "alpine" | "postmarketos" => PackageDb::Apk,
        "void" => PackageDb::Xbps,
        "solus" => PackageDb::Eopkg,
        _ => return None,
    })
}

/// The databases os-release's ID, then its `ID_LIKE` words, name, in that
/// order, each once.
fn os_release_dbs(sys: &Sys) -> Vec<PackageDb> {
    let Some(os) = crate::osrel::read(sys) else {
        return Vec::new();
    };
    let words = os.get("ID").into_iter().chain(
        os.get("ID_LIKE")
            .into_iter()
            .flat_map(str::split_whitespace),
    );
    let mut out = Vec::new();
    for db in words.filter_map(family_db) {
        if !out.contains(&db) {
            out.push(db);
        }
    }
    out
}

/// The installed packages, and the database they came from (None: the
/// system has none bko-holt reads).  `MocaccinoOS`'s luet first, though it
/// has /etc/gentoo-release.  Then Portage: a Gentoo can have dpkg
/// or rpm emerged as tools.  Slackware next: a full install has rpm (series
/// ap).  Then the database of the family os-release names (its ID, then
/// `ID_LIKE`; r2bugreport-4): a Fedora, openSUSE or Arch with dpkg
/// installed (for debootstrap, alien or building .debs; the dpkg package
/// itself ships an empty /var/lib/dpkg/status) is still read from its own.
/// Else, a system whose os-release names no family here (a derivative
/// without `ID_LIKE`), or none it has, the first database present in
/// `FALLBACK_ORDER`.  An error when rpm's database is there and rpm gives
/// no list (`rpm_packages`), and either os-release names rpm's family
/// (another database's list isn't the system's) or no database after it
/// gives one; but on `NixOS` rpm's is a tool's, and load asks for no
/// initramfs generator (`crate::store`).  The database is then rpm's.
pub(crate) fn package_database(sys: &Sys) -> (Option<PackageDb>, Result<Vec<Package>, Unread>) {
    let mut rpm = None;
    let (db, list) = packages_of(sys, &mut rpm);
    let store = || {
        let os = crate::osrel::read(sys);
        crate::store::system(os.as_ref().and_then(|o| o.get("ID"))).is_some()
    };
    match rpm {
        Some(why) if list.is_empty() && !store() => (
            Some(PackageDb::Rpm),
            Err(Unread {
                why,
                found: generators_by_program(sys),
            }),
        ),
        _ => (db, Ok(list)),
    }
}

/// `package_database`'s list and its database; RPM: why rpm, whose
/// database is there, gave none.
fn packages_of(sys: &Sys, rpm: &mut Option<String>) -> (Option<PackageDb>, Vec<Package>) {
    let named = os_release_dbs(sys);
    let first = [PackageDb::Luet, PackageDb::Portage, PackageDb::Pkgtools];
    for db in first
        .into_iter()
        .chain(named.iter().copied())
        .chain(FALLBACK_ORDER)
    {
        match db.read(sys) {
            Some(Ok(p)) => return (Some(db), p),
            Some(Err(why)) => {
                rpm.get_or_insert(why);
                if named.contains(&db) {
                    return (Some(db), Vec::new());
                }
            }
            None => {}
        }
    }
    (None, Vec::new())
}

/// The installed packages, from whichever package manager the system has
/// (`package_database`, which dump uses).
#[cfg(test)]
pub(crate) fn installed_packages(sys: &Sys) -> Result<Vec<Package>, Unread> {
    package_database(sys).1
}

/// The dump's warning when DB, the database the packages came from, lists
/// none while another database is there too: the list may be the wrong
/// one, and load then knows neither the initramfs generator nor the boot
/// packages.
pub(crate) fn warn_empty_package_list(sys: &Sys, db: Option<PackageDb>, packages: &[Package]) {
    let Some(db) = db.filter(|_| packages.is_empty()) else {
        return;
    };
    let others: Vec<&str> = FALLBACK_ORDER
        .into_iter()
        .filter(|o| {
            *o != db
                && *o != PackageDb::Guix
                && matches!(o.read(sys), Some(Ok(p)) if !p.is_empty())
        })
        .map(PackageDb::name)
        .collect();
    if others.is_empty() {
        return;
    }
    sys.warn(format!(
        "the package list is empty: bko-holt read it from {}'s database, but {}'s lists packages; bko-holt load then knows neither the initramfs generator nor the boot packages and may refuse this dump",
        db.name(),
        others.join("'s and ")
    ));
}

/// The packages that make up the storage and boot stack.
pub(crate) const PACKAGES: &[&str] = &[
    "grub-pc",
    "grub-pc-bin",
    "grub-efi-amd64",
    "grub-efi-amd64-bin",
    "grub-efi-amd64-signed",
    "grub-efi-ia32",
    "grub-efi-ia32-bin",
    "grub-efi-arm64",
    "grub-efi-arm64-signed",
    "grub2-common",
    "grub-common",
    "shim-signed",
    "shim-unsigned",
    "shim-helpers-amd64-signed",
    "mokutil",
    "efibootmgr",
    "systemd-boot",
    "systemd-boot-efi",
    "systemd-ukify",
    "refind",
    "syslinux",
    "extlinux",
    "syslinux-efi",
    "os-prober",
    "linux-image-amd64",
    "linux-image-cloud-amd64",
    "linux-image-rt-amd64",
    "initramfs-tools",
    "dracut",
    "tiny-initramfs",
    "mdadm",
    "lvm2",
    "thin-provisioning-tools",
    "cryptsetup",
    "cryptsetup-initramfs",
    "cryptsetup-bin",
    "clevis-luks",
    "systemd-cryptsetup",
    "tpm2-tools",
    "zfsutils-linux",
    "zfs-initramfs",
    "zfs-dracut",
    "zfs-dkms",
    "btrfs-progs",
    "xfsprogs",
    "e2fsprogs",
    "dosfstools",
    "exfatprogs",
    "ntfs-3g",
    "jfsutils",
    "f2fs-tools",
    "nilfs-tools",
    "bcachefs-tools",
    // Arch's and Fedora's names for the same.
    "grub",
    "grub2-pc",
    "grub2-efi-x64",
    "grub2-tools",
    "shim-x64",
    "mkinitcpio",
    "linux",
    "linux-lts",
    "kernel-core",
    "zfs-utils",
    "selinux-policy-targeted",
    // ARM64's (crate::arch): Debian's and Ubuntu's, Fedora's, Chimera's;
    // names no amd64 system has, so no fingerprint changes.
    "grub-efi-arm64-bin",
    "shim-helpers-arm64-signed",
    "linux-image-arm64",
    "linux-image-cloud-arm64",
    "grub2-efi-aa64",
    "shim-aa64",
    "grub-arm64-efi",
    // Alpine's.
    "grub-bios",
    "grub-efi",
    "mkinitfs",
    "linux-virt",
    // EndeavourOS's and Manjaro's.
    "kernel-install-for-dracut",
    "eos-dracut",
    "mhwd",
    // BigLinux's: grub-btrfs's snapshot menu (with Timeshift's hook) and the
    // one-preset mkinitcpio; only names no other guest has, so no other
    // fingerprint changes.
    "grub-btrfs",
    "grub-btrfs-timeshift",
    "faster-mkinitcpio",
    // Garuda's ("grub-btrfs", "snapper" and "dracut" are above): the dracut
    // hook load keys on, its kernel, and how snapshots reach the boot menu.
    "garuda-dracut-support",
    "linux-garuda",
    "snap-pac",
    "snapper-support",
    // Omarchy's, openSUSE's and Void's.
    "limine",
    "limine-mkinitcpio-hook",
    "limine-snapper-sync",
    "grub2",
    "grub2-i386-pc",
    "grub2-x86_64-efi",
    "kernel-default",
    "snapper",
    "linux-base",
    "multipath-tools",
    "dmraid",
    "nvme-cli",
    "open-iscsi",
    // Chimera's ("grub", "linux-lts", "initramfs-tools", "systemd-boot" and
    // the rest are above): its ZFS userland is "zfs", built for the kernel
    // by ckms (zfs-ckms) or prebuilt (linux-*-zfs-bin).
    "grub-i386-pc",
    "grub-x86_64-efi",
    "linux-stable",
    "linux-lts-zfs-bin",
    "linux-stable-zfs-bin",
    "zfs",
    "zfs-ckms",
    "ckms",
    "cryptsetup-scripts",
    // Gentoo's ("grub", "dracut", "lvm2" and the rest are above, by bare
    // name): its kernels, installkernel and the initramfs generators it
    // can call, systemd-utils (udev, and systemd-boot without systemd).
    "gentoo-kernel-bin",
    "gentoo-kernel",
    "gentoo-sources",
    "installkernel",
    "genkernel",
    "ugrd",
    "systemd-utils",
    "zfs-kmod",
    // PikaOS's: booster, its kernel by metapackage (linux-image-K-pikaos is
    // versioned, as Debian's linux-image-K are, and boot.kernels lists K),
    // rEFInd's theme and btrfs snapshot menu, zram swap.
    "booster",
    "kernel-pika",
    "kernel-pika-runtime",
    "pika-refind-theme",
    "refind-btrfs",
    "zram-tools",
    // AnduinOS's: its own GRUB (signed on the machine with a MOK), Ubuntu's
    // shim repackaged, the toolkit that signs and deploys them, and its
    // Btrfs snapshot manager; names no other guest has.
    "anduinos-grub",
    "anduinos-shim-signed",
    "anduinos-secureboot-toolkit",
    "anduinos-btrfs-snapshots-manager",
    // Proxmox VE's ("zfs-initramfs" is above): proxmox-boot-tool, its kernel
    // by metapackage, and the product (pve-manager's version is the PVE
    // release, os.product).
    "proxmox-kernel-helper",
    "proxmox-default-kernel",
    "proxmox-ve",
    "pve-manager",
    // Slackware's ("grub" and "efibootmgr" are above): its loaders, its
    // initrd tool, its kernels (huge, or generic with an initrd) and their
    // modules, and its updater.
    "lilo",
    "elilo",
    "mkinitrd",
    "kernel-huge",
    "kernel-generic",
    "kernel-modules",
    "slackpkg",
    // Guix System's, from its system profile's manifest ("grub", "grub-efi",
    // "cryptsetup", "btrfs-progs", "e2fsprogs" and "efibootmgr" are above):
    // its kernel and its init.
    "linux-libre",
    "shepherd",
    // TrueNAS's ("grub-pc", "grub-efi-amd64-bin" and "zfs-initramfs" are
    // above): its middleware, by the names its packages are guessed to have
    // (docs/design/truenas.md; none on another system, so no fingerprint
    // changes).
    "truenas",
    "middlewared",
    // ZFSBootMenu's ("zfs", "dracut" and "linux" are above): its package
    // (generate-zbm's images; the release EFI has none), and Void's
    // mainline kernel series (docs/design/zfsbootmenu.md).
    "zfsbootmenu",
    "linux-mainline",
    // Solus's ("linux-lts", "shim-signed", "dracut" and "efibootmgr" are
    // above): clr-boot-manager, which writes shim, systemd-boot and the
    // kernels to the ESP, its kernel, and usysconf, which runs it after
    // each eopkg transaction (docs/design/solus.md).  systemd-boot is
    // systemd's own file there, and "systemd" every guest has.
    "clr-boot-manager",
    "linux-current",
    "usysconf",
    // Qubes OS's dom0 ("grub2-efi-x64", "dracut", "lvm2" and the rest are
    // above): the Xen hypervisor GRUB boots and its tools, dom0's newer
    // kernel series, and Qubes's own core and release (docs/design/qubes.md;
    // names no other guest has, so no fingerprint changes).
    "xen",
    "xen-hypervisor",
    "xen-runtime",
    "kernel-latest",
    "qubes-core-dom0",
    "qubes-release",
    // Mageia's ("grub2", "grub2-common", "dracut", "efibootmgr" and the rest
    // are above): its UEFI GRUB, the tools whose detectloader and
    // installkernel drive GRUB and dracut after updates, and its kernels by
    // their -latest metapackages (the kernel packages carry the version in
    // their names).  Names no other guest has (docs/design/mageia.md).
    "grub2-efi",
    "bootloader-utils",
    "kernel-desktop-latest",
    "kernel-server-latest",
    // PCLinuxOS's ("grub2", "grub2-efi", "efibootmgr", "bootloader-utils"
    // and "mkinitrd" are above): nash, which mkinitrd's images have as their
    // init.  Not its drakxtools-backend, which Mageia has, nor its kernels,
    // whose names carry their version (kernel-V-pclosN).  A name no other
    // guest has (docs/design/pclinuxos.md).
    "nash",
    // MiniOS's ("grub-common", "grub-pc" and "efibootmgr" are above): what
    // makes its initramfs, with dracut-core, which other systems have too
    // and so isn't recorded.  A name no other guest has
    // (docs/design/minios-native.md).
    "minios-native-dracut",
    // The rpm families' other kernel flavours ("kernel-core",
    // "kernel-modules", "kernel-default" and Mageia's -latest above):
    // Fedora's and EL's real-time, 64k-page and debug kernels, openSUSE's
    // base, longterm, 64k-page, real-time and small-VM kernels, Mageia's
    // kernel-linus (r2bugreport-4: load's guard against an old dump's
    // foreign list).  Names no guest's dump has, so no fingerprint
    // changes.
    "kernel-rt-core",
    "kernel-64k-core",
    "kernel-debug-core",
    "kernel-default-base",
    "kernel-longterm",
    "kernel-64kb",
    "kernel-rt",
    "kernel-kvmsmall",
    "kernel-linus-latest",
];

/// The names of PACKAGES an rpm database of Fedora and its rebuilds,
/// openSUSE or Mageia lists, and neither dpkg's nor pacman's on such a
/// system: its GRUB 2, shim, SELinux policy, bootloader-utils, dracut and
/// kernels.  Every rpm list of those has some; a list of other names alone
/// came from another package manager (r2bugreport-4, load::commands'
/// `foreign_package_list`), and an empty one says nothing.
pub(crate) const RPM_FAMILY_PACKAGES: &[&str] = &[
    "grub2",
    "grub2-common",
    "grub2-pc",
    "grub2-efi",
    "grub2-efi-x64",
    "grub2-efi-aa64",
    "grub2-i386-pc",
    "grub2-x86_64-efi",
    "grub2-tools",
    "shim-x64",
    "shim-aa64",
    "selinux-policy-targeted",
    "bootloader-utils",
    "dracut",
    "kernel-core",
    "kernel-rt-core",
    "kernel-64k-core",
    "kernel-debug-core",
    "kernel-modules",
    "kernel-default",
    "kernel-default-base",
    "kernel-longterm",
    "kernel-64kb",
    "kernel-rt",
    "kernel-kvmsmall",
    "kernel-desktop-latest",
    "kernel-server-latest",
    "kernel-linus-latest",
];

/// debconf answers from /var/cache/debconf/config.dat whose names start with
/// one of `prefixes`.
pub(crate) fn parse_debconf(text: &str, prefixes: &[&str]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for rec in text.split("\n\n") {
        let mut name = None;
        let mut value = None;
        for line in rec.lines() {
            if let Some(v) = line.strip_prefix("Name: ") {
                name = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Value:") {
                value = Some(v.trim().to_string());
            }
        }
        if let (Some(n), Some(v)) = (name, value) {
            if prefixes.iter().any(|p| n.starts_with(p)) {
                out.push((n, v));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each name RPM_FAMILY_PACKAGES looks for is one dump records.
    #[test]
    fn rpm_family_packages_are_recorded() {
        for n in RPM_FAMILY_PACKAGES {
            assert!(PACKAGES.contains(n), "{n}");
        }
        let mut all = PACKAGES.to_vec();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), PACKAGES.len());
    }
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const DPKG: &str = "Package: grub-efi-amd64-signed
Status: install ok installed
Priority: optional
Architecture: amd64
Version: 1+2.12+9+deb13u2
Description: GRand Unified Bootloader, version 2 (EFI-AMD64 version)
 multi-line
 description

Package: grub-pc
Status: deinstall ok config-files
Architecture: amd64
Version: 2.12-9

Package: lvm2
Status: install ok installed
Architecture: amd64
Version: 2.03.31-2

Package: half
Status: install ok half-installed
Version: 1
";

    #[test]
    fn package_order_and_lookup() {
        // Sorted by name, then version, then arch, as the tuples were.
        let mut p = vec![
            Package::new("b", "1", ""),
            Package::new("a", "2", "x"),
            Package::new("a", "10", "y"),
            Package::new("a", "2", "w"),
        ];
        p.sort();
        let t: Vec<(&str, &str, &str)> = p
            .iter()
            .map(|p| (p.name.as_str(), p.version.as_str(), p.arch.as_str()))
            .collect();
        assert_eq!(
            t,
            [
                ("a", "10", "y"),
                ("a", "2", "w"),
                ("a", "2", "x"),
                ("b", "1", "")
            ]
        );
        assert_eq!(
            find_package(&p, "a").map(|p| p.version.as_str()),
            Some("10")
        );
        assert!(has_package(&p, "b") && !has_package(&p, "c") && !has_package(&[], "a"));
    }

    #[test]
    fn dpkg_status() {
        let p = parse_dpkg_status(DPKG);
        assert_eq!(
            p,
            vec![
                Package::new("grub-efi-amd64-signed", "1+2.12+9+deb13u2", "amd64"),
                Package::new("lvm2", "2.03.31-2", "amd64")
            ]
        );
    }

    #[test]
    fn debconf() {
        let t = "Name: grub-pc/install_devices\nTemplate: grub-pc/install_devices\nValue: /dev/disk/by-id/ata-QEMU_HARDDISK_QM00001\nOwners: grub-pc\nFlags: seen\n\nName: grub2/update_nvram\nTemplate: grub2/update_nvram\nValue: true\nOwners: grub-efi-amd64\n\nName: grub2/kfreebsd_cmdline\nTemplate: grub2/kfreebsd_cmdline\nOwners: grub-efi-amd64\n\nName: tzdata/Areas\nValue: Europe\n";
        let d = parse_debconf(t, &["grub-pc/", "grub2/"]);
        assert_eq!(
            d,
            vec![
                (
                    "grub-pc/install_devices".into(),
                    "/dev/disk/by-id/ata-QEMU_HARDDISK_QM00001".into()
                ),
                ("grub2/update_nvram".into(), "true".into())
            ]
        );
    }

    #[test]
    fn xbps() {
        let db = "<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>dracut</key>\n\t<dict>\n\t\t<key>architecture</key>\n\t\t<string>x86_64-musl</string>\n\t\t<key>pkgver</key>\n\t\t<string>dracut-105_1</string>\n\t\t<key>run_depends</key>\n\t\t<array>\n\t\t\t<string>bash&gt;=0</string>\n\t\t</array>\n\t\t<key>alternatives</key>\n\t\t<dict>\n\t\t\t<key>x</key>\n\t\t\t<array><string>a:b</string></array>\n\t\t</dict>\n\t</dict>\n\t<key>grub</key>\n\t<dict>\n\t\t<key>pkgver</key>\n\t\t<string>grub-2.12_3</string>\n\t\t<key>architecture</key>\n\t\t<string>x86_64-musl</string>\n\t</dict>\n\t<key>_XBPS_ALTERNATIVES_</key>\n\t<dict>\n\t\t<key>x</key>\n\t\t<array><string>dracut</string></array>\n\t</dict>\n</dict>\n</plist>\n";
        assert_eq!(
            parse_xbps_pkgdb(db),
            vec![
                Package::new("dracut", "105_1", "x86_64-musl"),
                Package::new("grub", "2.12_3", "x86_64-musl")
            ]
        );
    }

    #[test]
    fn portage_pf() {
        for (pf, n, v) in [
            ("font-adobe-100dpi-1.0.4", "font-adobe-100dpi", "1.0.4"),
            ("grub-2.16-r1", "grub", "2.16-r1"),
            ("gentoo-kernel-bin-6.18.63", "gentoo-kernel-bin", "6.18.63"),
            ("installkernel-70-r1", "installkernel", "70-r1"),
            ("dracut-112", "dracut", "112"),
            ("linux-firmware-20261019", "linux-firmware", "20261019"),
            ("openssl-3.5.4_p1", "openssl", "3.5.4_p1"),
            ("python-3.14.0_rc3-r2", "python", "3.14.0_rc3-r2"),
            (
                "foo-1.2b_beta2_p20250101-r10",
                "foo",
                "1.2b_beta2_p20250101-r10",
            ),
            ("xf86-video-r128-6.12.1", "xf86-video-r128", "6.12.1"),
            ("avahi-0-r3", "avahi", "0-r3"),
            ("libsigc++-2.12.1-r1", "libsigc++", "2.12.1-r1"),
            ("vim-9999", "vim", "9999"),
        ] {
            assert_eq!(split_pf(pf), Some((n, v)), "{pf}");
        }
        for pf in [
            "grub",
            "grub-",
            "-1.0",
            "foo-r1",
            "foo-1.0_gamma",
            "foo-1..2",
            "foo-1.0ab",
            "foo-v1.0",
            "foo-1.0-rc",
        ] {
            assert_eq!(split_pf(pf), None, "{pf}");
        }
        assert!(
            is_portage_version("2.03.39")
                && is_portage_version("1.0a_pre")
                && !is_portage_version("")
                && !is_portage_version("_p1")
        );
    }

    /// /var/db/pkg read as Portage keeps it, before dpkg's (a Gentoo can
    /// have dpkg emerged): bare names, PF's version, CHOST as the arch;
    /// a merge under way and a stray file left out.
    #[test]
    fn portage_vdb() {
        let t = Tree::new("portage-vdb");
        t.file(
            "/etc/gentoo-release",
            "Gentoo Base System release 2.18
",
        )
        .file(
            "/var/db/pkg/sys-boot/grub-2.16-r1/PF",
            "grub-2.16-r1
",
        )
        .file(
            "/var/db/pkg/sys-boot/grub-2.16-r1/CHOST",
            "x86_64-pc-linux-gnu
",
        )
        .file(
            "/var/db/pkg/sys-kernel/dracut-112/PF",
            "dracut-112
",
        )
        .file(
            "/var/db/pkg/sys-kernel/dracut-112/CHOST",
            "x86_64-pc-linux-gnu
",
        )
        .file(
            "/var/db/pkg/sys-kernel/-MERGING-dracut-113/PF",
            "dracut-113
",
        )
        .dir("/var/db/pkg/virtual/dist-kernel-6.18.63")
        .file("/var/db/pkg/sys-kernel/stray", "x")
        .file(
            "/var/lib/dpkg/status",
            "Package: dpkg\nStatus: install ok installed\nVersion: 1.22\n",
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            installed_packages(&s).unwrap(),
            vec![
                Package::new("dist-kernel", "6.18.63", ""),
                Package::new("dracut", "112", "x86_64-pc-linux-gnu"),
                Package::new("grub", "2.16-r1", "x86_64-pc-linux-gnu")
            ]
        );
        std::fs::remove_file(t.p("/etc/gentoo-release")).unwrap();
        assert_eq!(
            installed_packages(&s).unwrap(),
            vec![Package::new("dpkg", "1.22", "")]
        );
    }

    #[test]
    fn pkgtools() {
        assert_eq!(
            split_pkgtools("kernel-huge-5.15.161-x86_64-1"),
            Some(("kernel-huge", "5.15.161-1".to_string(), "x86_64"))
        );
        assert_eq!(
            split_pkgtools("glibc-zoneinfo-2025b-noarch-1_slack15.0"),
            Some(("glibc-zoneinfo", "2025b-1_slack15.0".to_string(), "noarch"))
        );
        assert_eq!(
            split_pkgtools("lilo-24.2-x86_64-6"),
            Some(("lilo", "24.2-6".to_string(), "x86_64"))
        );
        assert_eq!(split_pkgtools("a-b-c"), None);
        assert_eq!(split_pkgtools("-1-x86_64-1"), None);
        let t = Tree::new("pkgtools");
        t.file("/etc/slackware-version", "Slackware 15.0\n")
            .file(
                "/var/lib/pkgtools/packages/lilo-24.2-x86_64-6",
                "PACKAGE NAME: lilo-24.2-x86_64-6\n",
            )
            .file(
                "/var/lib/pkgtools/packages/kernel-huge-5.15.161-x86_64-1",
                "",
            )
            .file("/var/lib/pkgtools/packages/broken", "")
            .symlink("/var/log/packages", "../lib/pkgtools/packages")
            // A full install's rpm (series ap) has a database too.
            .dir("/var/lib/rpm");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let p = installed_packages(&s).unwrap();
        assert_eq!(
            p,
            vec![
                Package::new("kernel-huge", "5.15.161-1", "x86_64"),
                Package::new("lilo", "24.2-6", "x86_64")
            ]
        );
        // Before 15.0, /var/log/packages was the directory.
        let t = Tree::new("pkgtools-old");
        t.file("/etc/slackware-version", "Slackware 14.2\n")
            .file("/var/log/packages/elilo-3.16-x86_64-1", "");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            pkgtools_packages(&s),
            vec![Package::new("elilo", "3.16-1", "x86_64")]
        );
    }

    /// rpm's database is there and rpm gives no list: an error that says so,
    /// with the generators whose programs are there, never an empty list.
    /// Another database after it answers; a system with none has none.
    #[test]
    fn rpm_that_gives_no_list() {
        const QA: &str = "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n";
        let t = Tree::new("rpm-unread");
        t.dir("/usr/lib/sysimage/rpm")
            .file("/usr/bin/dracut", "#!/bin/bash\n");
        let read = |r: FakeRunner| installed_packages(&Sys::new(t.root(), Box::new(r), false));
        let unread = |why: &str| {
            Err(Unread {
                why: why.into(),
                found: vec![Package::new("dracut", "", "")],
            })
        };
        assert_eq!(read(FakeRunner::default()), unread("`rpm -qa` failed"));
        assert_eq!(
            read(FakeRunner::default().without("rpm")),
            unread("`rpm -qa` isn't installed")
        );
        assert_eq!(
            read(FakeRunner::default().with(QA, "")),
            unread("`rpm -qa` listed no package")
        );
        assert_eq!(
            read(FakeRunner::default().with(QA, "bash\t5.3-1\tx86_64\n")),
            Ok(vec![Package::new("bash", "5.3-1", "x86_64")])
        );
        // rpm as a tool on an apk system: apk's list.
        t.file("/lib/apk/db/installed", "P:musl\nV:1.2.5-r9\nA:x86_64\n");
        assert_eq!(
            read(FakeRunner::default().with(QA, "")),
            Ok(vec![Package::new("musl", "1.2.5-r9", "x86_64")])
        );
        let t = Tree::new("no-database");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(installed_packages(&s), Ok(vec![]));
    }

    /// Names from the Solus 4.9 ISO's eopkg database (eopkg 4.4.2): the
    /// name may hold dashes and digits, the version none, the release is
    /// digits.
    #[test]
    fn eopkg_names() {
        for (d, n, v) in [
            ("clr-boot-manager-3.6.0-39", "clr-boot-manager", "3.6.0-39"),
            ("linux-current-6.18.21-333", "linux-current", "6.18.21-333"),
            ("shim-signed-15.8-7", "shim-signed", "15.8-7"),
            ("openssh-10.3_p1-64", "openssh", "10.3_p1-64"),
            ("grub2-2.14-41", "grub2", "2.14-41"),
            ("efibootmgr-18-3", "efibootmgr", "18-3"),
            ("eopkg-4.4.2-35", "eopkg", "4.4.2-35"),
            ("usysconf-0.5.13-49", "usysconf", "0.5.13-49"),
            ("usysconf-epoch-1.0.0-26", "usysconf-epoch", "1.0.0-26"),
            ("aalib-1.4.0_5-9", "aalib", "1.4.0_5-9"),
            (
                "linux-firmware-amdgpu-20260309-103",
                "linux-firmware-amdgpu",
                "20260309-103",
            ),
        ] {
            assert_eq!(split_eopkg(d), Some((n, v)), "{d}");
        }
        for d in ["eopkg", "eopkg-4.4.2", "eopkg-4.4.2-r35", "-1.0-1", "x--1"] {
            assert_eq!(split_eopkg(d), None, "{d}");
        }
    }

    /// eopkg's database as the ISO has it: metadata.xml's first <Name> is
    /// the source's (linux-firmware for linux-firmware-amdgpu), its
    /// <Package><Name> the package's.
    #[test]
    fn eopkg_database() {
        let t = Tree::new("eopkg-db");
        let meta = |src: &str, n: &str, v: &str, r: &str| {
            format!(
                "<PISI>\n    <Source>\n        <Name>{src}</Name>\n        <Packager>\n            <Name>Someone</Name>\n        </Packager>\n    </Source>\n    <Package>\n        <Name>{n}</Name>\n        <History>\n            <Update release=\"{r}\">\n                <Version>{v}</Version>\n                <Name>Someone</Name>\n            </Update>\n        </History>\n        <Architecture>x86_64</Architecture>\n    </Package>\n</PISI>"
            )
        };
        for (src, n, v, r) in [
            ("clr-boot-manager", "clr-boot-manager", "3.6.0", "39"),
            ("linux-firmware", "linux-firmware-amdgpu", "20260309", "103"),
            ("shim-signed", "shim-signed", "15.8", "7"),
        ] {
            let d = format!("{EOPKG_PACKAGES}/{n}-{v}-{r}");
            t.file(&format!("{d}/metadata.xml"), meta(src, n, v, r))
                .file(&format!("{d}/files.xml"), "<Files>\n</Files>");
        }
        // No metadata.xml: the directory's name alone.
        t.dir(&format!("{EOPKG_PACKAGES}/usysconf-epoch-1.0.0-26"));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let x = |n: &str, v: &str, a: &str| Package::new(n, v, a);
        let want = vec![
            x("clr-boot-manager", "3.6.0-39", "x86_64"),
            x("linux-firmware-amdgpu", "20260309-103", "x86_64"),
            x("shim-signed", "15.8-7", "x86_64"),
            x("usysconf-epoch", "1.0.0-26", ""),
        ];
        assert_eq!(eopkg_packages(&s), want);
        assert_eq!(installed_packages(&s).unwrap(), want);
    }

    /// r2bugreport-4: the database of the family os-release's ID or
    /// ID_LIKE names comes first, whatever other database is beside it;
    /// with none named, or none of it there, today's order.
    #[test]
    fn database_by_os_release() {
        const RPM: &str = "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n";
        let rpms = "kernel-core\t6.19.10-300.fc44\tx86_64\ndracut\t110-1.fc44\tx86_64\n";
        let dpkg_one = "Package: debootstrap\nStatus: install ok installed\nVersion: 1.0.141\n";
        let pacman = |t: &Tree, dir: &str, n: &str| {
            t.file(
                &format!("{dir}/{n}-1-1/desc"),
                format!("%NAME%\n{n}\n\n%VERSION%\n1-1\n"),
            );
        };
        let names = |p: &[Package]| p.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        let sys = |t: &Tree| {
            Sys::new(
                t.root(),
                Box::new(FakeRunner::default().with(RPM, rpms)),
                false,
            )
        };
        // Fedora with dpkg installed (its empty status) and pacman's directory.
        let t = Tree::new("pkgdb-fedora");
        t.file(
            "/etc/os-release",
            "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=44\n",
        )
        .dir("/usr/lib/sysimage/rpm")
        .file("/var/lib/dpkg/status", "")
        .dir("/var/lib/pacman/local");
        let s = sys(&t);
        let (db, p) = package_database(&s);
        let p = p.unwrap();
        assert_eq!(db, Some(PackageDb::Rpm));
        assert_eq!(names(&p), ["dracut", "kernel-core"]);
        // Rocky by ID_LIKE, openSUSE by its ID's prefix and by ID_LIKE.
        for osr in [
            "ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n",
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
            "ID=\"someday-suse\"\nID_LIKE=\"suse\"\n",
            "ID=mageia\nID_LIKE=\"mandriva fedora\"\n",
        ] {
            t.file("/etc/os-release", osr);
            assert_eq!(package_database(&s).0, Some(PackageDb::Rpm), "{osr}");
        }
        // A derivative whose os-release names no family: today's order,
        // dpkg's first; its list is empty while rpm's isn't, so the dump
        // says so.
        t.file("/etc/os-release", "ID=homebrew\n");
        let (db, p) = package_database(&s);
        let p = p.unwrap();
        assert_eq!((db, p.len()), (Some(PackageDb::Dpkg), 0));
        warn_empty_package_list(&s, db, &p);
        let w = s.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("the package list is empty: bko-holt read it from dpkg's database, but rpm's lists packages"), "{w:?}");
        // Fedora's os-release with no rpm database: today's order too.
        let t = Tree::new("pkgdb-fedora-no-rpm");
        t.file("/usr/lib/os-release", "ID=fedora\n")
            .file("/var/lib/dpkg/status", dpkg_one);
        let s = sys(&t);
        let (db, p) = package_database(&s);
        let p = p.unwrap();
        assert_eq!(
            (db, names(&p)),
            (Some(PackageDb::Dpkg), vec!["debootstrap".to_string()])
        );
        warn_empty_package_list(&s, db, &p);
        assert!(s.warnings().is_empty());
        // Arch, and its derivatives by ID_LIKE, with dpkg used.
        let t = Tree::new("pkgdb-arch");
        t.file("/etc/os-release", "ID=endeavouros\nID_LIKE=arch\n")
            .file("/var/lib/dpkg/status", dpkg_one);
        pacman(&t, "/var/lib/pacman/local", "mkinitcpio");
        let s = sys(&t);
        assert_eq!(package_database(&s).0, Some(PackageDb::Pacman));
        assert_eq!(names(&installed_packages(&s).unwrap()), ["mkinitcpio"]);
        // SteamOS: HOLO_PACMAN_LOCAL before an empty /var/lib/pacman/local.
        let t = Tree::new("pkgdb-steamos");
        t.file("/etc/os-release", "ID=steamos\nID_LIKE=arch\n")
            .dir("/var/lib/pacman/local")
            .file("/var/lib/dpkg/status", dpkg_one);
        pacman(&t, HOLO_PACMAN_LOCAL, "grub");
        let s = sys(&t);
        assert_eq!(names(&installed_packages(&s).unwrap()), ["grub"]);
        // Alpine and Void with dpkg; Debian with rpm.
        let t = Tree::new("pkgdb-alpine");
        t.file("/etc/os-release", "ID=alpine\n")
            .file(
                "/lib/apk/db/installed",
                "P:mkinitfs\nV:3.12.0-r0\nA:x86_64\n",
            )
            .file("/var/lib/dpkg/status", dpkg_one);
        assert_eq!(names(&installed_packages(&sys(&t)).unwrap()), ["mkinitfs"]);
        let t = Tree::new("pkgdb-void");
        t.file("/etc/os-release", "ID=\"void\"\n")
            .file("/var/db/xbps/pkgdb-0.38.plist", "<plist><dict><key>dracut</key><dict><key>pkgver</key><string>dracut-110_1</string></dict></dict></plist>")
            .file("/var/lib/dpkg/status", dpkg_one);
        assert_eq!(names(&installed_packages(&sys(&t)).unwrap()), ["dracut"]);
        let t = Tree::new("pkgdb-debian");
        t.file("/etc/os-release", "ID=debian\n")
            .file("/var/lib/dpkg/status", dpkg_one)
            .dir("/var/lib/rpm");
        assert_eq!(package_database(&sys(&t)).0, Some(PackageDb::Dpkg));
        // No database at all.
        let t = Tree::new("pkgdb-none");
        t.file("/etc/os-release", "ID=fedora\n");
        assert_eq!(package_database(&sys(&t)), (None, Ok(Vec::new())));
        // rpm, the database of the family os-release names, gives no list:
        // an error, never dpkg's list beside it (rpm on a system of another
        // family goes on to the next database: `rpm_that_gives_no_list`).
        let t = Tree::new("pkgdb-fedora-rpm-unread");
        t.file("/etc/os-release", "ID=fedora\n")
            .dir("/usr/lib/sysimage/rpm")
            .file("/var/lib/dpkg/status", dpkg_one);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert_eq!(
            package_database(&s),
            (
                Some(PackageDb::Rpm),
                Err(Unread {
                    why: "`rpm -qa` failed".into(),
                    found: vec![],
                })
            )
        );
    }
}
