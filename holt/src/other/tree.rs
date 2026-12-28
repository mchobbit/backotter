//! `bko-holt dump --altroot DIR` on FreeBSD (`HardenedBSD` and `GhostBSD`
//! too): the installed system whose file systems the rescue stick mounted
//! read-only under DIR is described from outside it, as a dump run on that
//! system itself would describe it (docs/design/freebsd-stick-backup.md,
//! section 4).
//!
//! The stick's tools run on the stick, on this machine's disks; files are
//! read under DIR (`Sys::with_tree`); DIR is taken off every mount point.
//! (Linux's dump runs chrooted into its source instead,
//! `crate::source::chrooted_source`: in a chroot FreeBSD's mount table
//! keeps the stick's paths, and a jail sees no ZFS pools.)
//!
//! What only the running system would know comes from its files and disks:
//! its name (rc.conf), its kernel's version (the kernel file), os-release
//! (made anew at every start in /var/run: `os_release`), its swap (fstab),
//! how it starts (`firmware`).  What the opener's read-only mounts and
//! imports changed is put back as the system has it (`mounts_as_running`,
//! `zfs_as_running`).  What can't be told for sure is refused, by name.

use super::Found;
use super::RawDisk;
use super::freebsd::{ReadDisk, geom_disks, geom_parents, resolve, resolve_all};
use crate::json::{Obj, Value};
use crate::mounts::{self, FstabEntry};
use crate::osrel::OsRelease;
use crate::probe::Content;
use crate::sys::Sys;

/// The disks read, as `resolve` takes them.
type Seen = [ReadDisk];

/// The system to describe, mounted at DIR.
///
/// # Errors
///
/// The exit status (2, a DIR that isn't one; 3 off FreeBSD) and why.
pub fn host(dir: &str) -> Result<Sys, (u8, String)> {
    if super::Family::current() != Some(super::Family::FreeBsd) {
        return Err((3, "--altroot works on FreeBSD only".into()));
    }
    check_dir(dir).map_err(|e| (2, e))?;
    Ok(Sys::host().with_tree(dir))
}

/// Whether DIR can be the tree: a directory given by its real path, as the
/// mount table names it, and not `/`.
fn check_dir(dir: &str) -> Result<(), String> {
    let real = std::fs::canonicalize(dir).map_err(|e| format!("--altroot {dir}: {e}"))?;
    if real.as_os_str() != dir {
        return Err(format!(
            "--altroot {dir}: give the directory by its real path, {}",
            real.display()
        ));
    }
    if dir == "/" || !real.is_dir() {
        return Err(format!(
            "--altroot {dir}: not a directory that a system can be mounted at"
        ));
    }
    Ok(())
}

/// PATH as the system mounted at TREE names it; None outside TREE.
fn inside(path: &str, tree: &str) -> Option<String> {
    match path.strip_prefix(tree.trim_end_matches('/'))? {
        "" => Some("/".into()),
        r if r.starts_with('/') => Some(r.to_string()),
        _ => None,
    }
}

/// `mount -p`'s entries ALL: the system's own mounts, by its own paths.  All
/// of them on the running system.
pub(crate) fn own_mounts(sys: &Sys, all: Vec<FstabEntry>) -> Vec<FstabEntry> {
    let Some(tree) = sys.tree() else {
        return all;
    };
    all.into_iter()
        .filter_map(|mut m| {
            m.file = inside(&m.file, tree)?;
            // (nullfs names a directory.)
            if let Some(d) = inside(&m.spec, tree) {
                m.spec = d;
            }
            Some(m)
        })
        .collect()
}

/// Whether an installed system is mounted in the tree at all: something at
/// its `/`.
///
/// # Errors
///
/// When none is.
pub(super) fn check_mounted(sys: &Sys) -> Result<(), String> {
    let list = sys.ask("mount", &["-p"]).unwrap_or_default();
    let own = own_mounts(sys, mounts::parse_fstab(&list));
    if own.iter().any(|m| m.file == "/") {
        return Ok(());
    }
    Err(format!(
        "no installed system is mounted at {}",
        sys.tree().unwrap_or("/")
    ))
}

/// The disk this system itself runs from (the rescue stick), the one under
/// its own `/` (several under a mirror), which is none of the system's in
/// the tree.
///
/// # Errors
///
/// When it can't be told, when something of it is mounted in the tree, or
/// when another disk is mounted outside the tree: that one may be the
/// installed system's.
fn stick_disks(sys: &Sys) -> Result<Vec<String>, String> {
    let tree = sys.tree().unwrap_or_default();
    let cant = |why: &str| {
        format!(
            "it can't be told which disk this rescue system runs from, so which disks are the installed system's: {why}"
        )
    };
    let conftxt = sys
        .ask("sysctl", &["-n", "kern.geom.conftxt"])
        .ok_or_else(|| cant("`sysctl -n kern.geom.conftxt` gives no answer"))?;
    let geom = geom_disks(&conftxt);
    let all = sys
        .ask("mount", &["-p"])
        .ok_or_else(|| cant("`mount -p` gives no answer"))?;
    let all = mounts::parse_fstab(&all);
    let under = |spec: &str| -> Vec<String> {
        let p = spec.strip_prefix("/dev/").unwrap_or(spec);
        let of = |p: &str| geom.iter().find(|(n, _)| n == p).map(|(_, d)| d.clone());
        // (nvd0p3 is a link to nda0p3, which GEOM knows.)
        of(p)
            .or_else(|| of(&link_target(sys, p)?))
            .unwrap_or_default()
    };
    let (own, out): (Vec<_>, Vec<_>) = all.iter().partition(|m| inside(&m.file, tree).is_some());
    let root = out.iter().rev().find(|m| m.file == "/");
    let stick = root.map(|m| under(&m.spec)).unwrap_or_default();
    if stick.is_empty() {
        return Err(cant("no disk is under its own /"));
    }
    if let Some(m) = own
        .iter()
        .find(|m| under(&m.spec).iter().any(|d| stick.contains(d)))
    {
        return Err(format!(
            "{} is mounted at {}, but it is on the disk this rescue system runs from ({}): unmount it there",
            m.spec,
            m.file,
            stick.join(", ")
        ));
    }
    if let Some(m) = out
        .iter()
        .find(|m| under(&m.spec).iter().any(|d| !stick.contains(d)))
    {
        return Err(cant(&format!(
            "its own / is on {}, but {} is mounted at {}, outside {tree}: unmount that",
            stick.join(", "),
            m.spec,
            m.file
        )));
    }
    Ok(stick)
}

/// Why the system can't be described: some of what is mounted in the tree
/// (AT) is on a disk that --only-disk or --exclude-disk leaves out.
pub(super) fn on_a_disk_left_out(sys: &Sys, at: &[String]) -> String {
    let tree = sys.tree().unwrap_or_default();
    let at: Vec<String> = at.iter().map(|p| format!("{tree}{p}")).collect();
    format!(
        "what is mounted at {} is on a disk that this dump leaves out: keep that disk, or unmount it",
        at.join(", ")
    )
}

/// The disks that the dump is of: those of ONLY (--only-disk's; empty: all of
/// ALL), less the rescue stick.  ONLY itself on the running system.
pub(super) fn kept_disks(
    sys: &Sys,
    only: &[String],
    all: &[RawDisk],
) -> Result<Vec<String>, String> {
    if sys.tree().is_none() {
        return Ok(only.to_vec());
    }
    let stick = stick_disks(sys)?;
    let kept: Vec<String> = all
        .iter()
        .map(|d| d.name.clone())
        .filter(|n| (only.is_empty() || only.contains(n)) && !stick.contains(n))
        .collect();
    if kept.is_empty() {
        return Err(format!(
            "no disk is left to describe without the one this rescue system runs from ({})",
            stick.join(", ")
        ));
    }
    Ok(kept)
}

// ---- what the running system would say of itself ------------------------------

/// The value of NAME in the shell-like files FILES of the tree, the last one
/// that sets it.
fn setting(sys: &Sys, files: &[&str], name: &str) -> Option<String> {
    files
        .iter()
        .filter_map(|f| sys.read(f))
        .flat_map(|t| super::geli::parse_conf(&t))
        .filter(|(k, v)| k == name && !v.is_empty())
        .map(|(_, v)| v)
        .last()
}

/// The value of NAME in the system's rc.conf files, as the service SERVICE
/// of its rc.d reads them.
fn rc_setting(sys: &Sys, service: &str, name: &str) -> Option<String> {
    let own = [
        format!("/etc/rc.conf.d/{service}"),
        format!("/usr/local/etc/rc.conf.d/{service}"),
    ];
    let files = [
        "/etc/defaults/rc.conf",
        "/etc/defaults/vendor.conf",
        "/etc/rc.conf",
        "/etc/rc.conf.local",
        &own[0],
        &own[1],
    ];
    setting(sys, &files, name)
}

/// The host name rc.d/hostname gives the system at its start.
pub(super) fn hostname(sys: &Sys) -> Option<String> {
    rc_setting(sys, "hostname", "hostname")
}

/// Whether the system mounts its datasets, and turns volumes into swap, at
/// its start (rc.d/zfs, zfsbe and zvol: `zfs_enable`, `checkyesno`).
pub(crate) fn zfs_enabled(sys: &Sys) -> bool {
    rc_setting(sys, "zfs", "zfs_enable")
        .is_some_and(|v| ["yes", "true", "on", "1"].contains(&v.to_ascii_lowercase().as_str()))
}

/// What the loader's files set the variable K to: loader.conf, then the .conf
/// files of `loader_conf_dirs`, then loader.conf.local, the last one that sets
/// it (/boot/lua/config.lua).  /boot may be a file system of its own: ask
/// once all are mounted.
///
/// # Errors
///
/// When two files of a directory differ, in words: the loader reads those in
/// the order the directory has them.
pub(crate) fn loader_says(sys: &Sys, k: &str) -> Result<Option<String>, String> {
    const FIRST: [&str; 2] = ["/boot/defaults/loader.conf", "/boot/loader.conf"];
    let get = |files: &[&str], k: &str| {
        let all = files.iter().filter_map(|f| sys.read(f));
        let all = all.flat_map(|t| super::geli::parse_loader_conf(&t));
        all.filter(|(n, v)| n == k && !v.is_empty())
            .map(|(_, v)| v)
            .last()
    };
    let dirs = get(&FIRST, "loader_conf_dirs").unwrap_or_else(|| "/boot/loader.conf.d".into());
    let mut v = get(&FIRST, k);
    for dir in dirs.split_whitespace() {
        let mut set: Vec<String> = sys
            .list(dir)
            .iter()
            .filter(|f| f.ends_with(".conf"))
            .filter_map(|f| get(&[&format!("{dir}/{f}")], k))
            .collect();
        set.dedup();
        if set.len() > 1 {
            return Err(format!(
                "{dir}: its files set {k} to {}, and the loader reads them in no fixed order",
                set.join(" and ")
            ));
        }
        v = set.pop().or(v);
    }
    Ok(get(&["/boot/loader.conf.local"], k).or(v))
}

/// The path of the kernel the loader starts: `bootfile` in the directory
/// `kernel` of /boot, else `kernel` itself (/boot/lua/config.lua's
/// loadKernel), as the loader's files set them (`loader_says`).  None when it
/// isn't there, or, with a warning, when that can't be told.
pub(super) fn kernel_file(sys: &Sys) -> Option<String> {
    let of = |k: &str| match loader_says(sys, k) {
        Ok(v) => Some(v.unwrap_or_else(|| "kernel".into())),
        Err(why) => {
            sys.warn(format!(
                "{why}: the dump doesn't say which kernel this system runs"
            ));
            None
        }
    };
    let (kernel, files) = (of("kernel")?, of("bootfile")?);
    let names: Vec<&str> = files.split(';').chain(["kernel"]).collect();
    let mut tries: Vec<String> = Vec::new();
    for dir in [format!("/boot/{kernel}"), kernel.clone()] {
        tries.extend(names.iter().map(|n| format!("{dir}/{n}")));
    }
    tries.push(kernel);
    tries
        .into_iter()
        .find(|f| f.starts_with('/') && sys.is_file(f))
}

/// The machine the system was made for, by its kernel (or init), in the
/// words of `std::env::consts::ARCH`: this rescue system's own may be
/// another one (an i386 system on an amd64 PC).
pub(super) fn arch(sys: &Sys) -> Option<String> {
    use std::io::Read;
    let machine = |f: &str| {
        let mut b = [0u8; 20];
        let mut f = std::fs::File::open(sys.p(f)).ok()?;
        f.read_exact(&mut b).ok()?;
        if &b[..4] != b"\x7fELF" {
            return None;
        }
        let m = [b[18], b[19]];
        let m = if b[5] == 2 {
            u16::from_be_bytes(m)
        } else {
            u16::from_le_bytes(m)
        };
        Some(match m {
            3 => "x86",
            62 => "x86_64",
            183 => "aarch64",
            40 => "arm",
            243 => "riscv64",
            21 => "powerpc64",
            20 => "powerpc",
            _ => return None,
        })
    };
    let kernel = kernel_file(sys);
    kernel
        .iter()
        .map(String::as_str)
        .chain(["/sbin/init", "/bin/sh"])
        .find_map(machine)
        .map(str::to_string)
}

/// kern.hostid as rc.d/hostid sets it from /etc/hostid: the first four bytes
/// of the MD5 of the UUID there.  None without one (it is made at the next
/// start then).
pub(crate) fn hostid(sys: &Sys) -> Option<u64> {
    let text = sys.read("/etc/hostid")?;
    let uuid = text.lines().next()?.trim();
    let form = uuid.split('-').map(str::len).eq([8, 4, 4, 4, 12]);
    let hex = |b: u8| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (form && uuid.bytes().all(hex)).then(|| u64::from(md5_start(uuid.as_bytes())))
}

/// The first four bytes of the MD5 (RFC 1321) of TEXT, of at most 55 bytes.
fn md5_start(text: &[u8]) -> u32 {
    const SHIFT: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let mut block = [0u8; 64];
    block[..text.len()].copy_from_slice(text);
    block[text.len()] = 0x80;
    block[56..].copy_from_slice(&(text.len() as u64 * 8).to_le_bytes());
    let word = |i: usize| crate::bytes::le32(&block, 4 * i);
    let first = 0x6745_2301u32;
    let (mut a, mut b, mut c, mut d) = (first, 0xefcd_ab89u32, 0x98ba_dcfeu32, 0x1032_5476u32);
    for i in 0..64usize {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), 7 * i % 16),
        };
        // (2^32 times the sine of i + 1, by the RFC.)
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let k = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
        let sum = a.wrapping_add(f).wrapping_add(k).wrapping_add(word(g));
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(sum.rotate_left(SHIFT[i / 16][i % 4]));
    }
    first.wrapping_add(a).swap_bytes()
}

/// The most of a kernel file read for its version.
const KERNEL_MAX: u64 = 512 << 20;

/// The version string in a FreeBSD kernel's bytes: what(1)'s, `@(#)` and then
/// `kern.version` up to a NUL ("FreeBSD 15.1-RELEASE-p8 releng/15.1-n283714-
/// 3eb35a58c777 GENERIC\n").
fn version_in(b: &[u8]) -> Option<String> {
    const MARK: &[u8] = b"@(#)";
    let mut from = 0;
    while let Some(i) = b[from..].windows(MARK.len()).position(|w| w == MARK) {
        from += i + MARK.len();
        let end = b[from..].iter().take(1024).position(|c| *c == 0);
        let Some(text) = end.and_then(|e| std::str::from_utf8(&b[from..from + e]).ok()) else {
            continue;
        };
        let mut w = text.split(' ');
        let name = w.next().unwrap_or_default();
        let release = w.next().unwrap_or_default();
        if !name.is_empty()
            && name.bytes().all(|c| c.is_ascii_alphabetic())
            && release.starts_with(|c: char| c.is_ascii_digit())
        {
            return Some(text.to_string());
        }
    }
    None
}

/// What `uname -s`, `-r` and `-v` say on the system: its kernel file's
/// version string, as the C library's uname(3) gives it.  Nones, with a
/// warning, when there is none to read.
pub(super) fn uname(sys: &Sys) -> [Option<String>; 3] {
    use std::io::Read;
    let file = kernel_file(sys);
    let version = file.as_ref().and_then(|f| {
        let mut b = Vec::new();
        let f = std::fs::File::open(sys.p(f)).ok()?;
        f.take(KERNEL_MAX).read_to_end(&mut b).ok()?;
        version_in(&b)
    });
    let Some(v) = version else {
        sys.warn(format!(
            "{}: no kernel version to read there: the dump doesn't say which kernel this system runs",
            file.as_deref().unwrap_or("/boot/kernel/kernel")
        ));
        return [None, None, None];
    };
    let v = v.replace(['\n', '\t'], " ").trim().to_string();
    let mut w = v.split(' ').map(str::to_string);
    let (name, release) = (w.next(), w.next());
    [name, release, Some(v)]
}

/// The system's os-release.  Where /etc/os-release is FreeBSD's link into
/// /var/run, each start makes the file anew: on the disks it is an old one,
/// or missing (a /var/run in memory).  So it is made here as that system's own
/// /etc/rc.d/os-release makes it, from the version freebsd-version(1) (for
/// `GhostBSD` ghostbsd-version(1)) gives; the one on the disks counts where
/// that script isn't one bko-holt knows.  Never this system's uname.
///
/// # Errors
///
/// When neither says which system this is.
pub(crate) fn os_release(sys: &Sys) -> Result<OsRelease, String> {
    let here = || crate::osrel::read(sys).filter(|o| o.get("ID").is_some_and(|i| !i.is_empty()));
    let anew = |t: String| t.contains("var/run/");
    if !sys.readlink("/etc/os-release").is_some_and(anew) {
        // (A file of its own, or none.)
        if let Some(o) = here() {
            return Ok(o);
        }
    }
    os_release_made(sys).or_else(|e| {
        here().ok_or_else(|| {
            format!(
                "it can't be told which system is mounted at {}: it has no os-release, and {e}",
                sys.tree().unwrap_or("/")
            )
        })
    })
}

/// os-release as the tree's /etc/rc.d/os-release makes it.
fn os_release_made(sys: &Sys) -> Result<OsRelease, String> {
    const SCRIPT: &str = "/etc/rc.d/os-release";
    let text = sys
        .read(SCRIPT)
        .ok_or_else(|| format!("{SCRIPT}, which makes it, can't be read"))?;
    let unknown = || format!("{SCRIPT}, which makes it, isn't one that bko-holt knows");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let version = lines
        .iter()
        .find_map(|l| l.strip_prefix("_version=$("))
        .and_then(|r| r.strip_suffix(')'))
        .ok_or_else(unknown)?;
    let version = match version {
        "freebsd-version -u" => {
            const FILE: &str = "/bin/freebsd-version";
            sys.read(FILE)
                .and_then(|t| {
                    t.lines()
                        .find_map(|l| l.strip_prefix("USERLAND_VERSION="))
                        .map(|v| crate::osrel::unquote(v.trim()))
                })
                .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                .ok_or_else(|| format!("{FILE} gives no version"))?
        }
        "ghostbsd-version -v" => {
            const FILE: &str = "/etc/version";
            sys.read_trim(FILE)
                .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains('\n'))
                .ok_or_else(|| format!("{FILE} gives no version"))?
        }
        _ => return Err(unknown()),
    };
    if !lines.contains(&"_version_id=${_version%%[^0-9.]*}") {
        return Err(unknown());
    }
    let id: String = version
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mut made = String::new();
    let mut body = lines
        .iter()
        .skip_while(|l| !(l.starts_with("cat >") && l.ends_with("<<-__EOF__")))
        .skip(1)
        .take_while(|l| **l != "__EOF__")
        .peekable();
    body.peek().ok_or_else(unknown)?;
    for l in body {
        let l = l
            .replace("$_version_id", &id)
            .replace("$_version", &version);
        if l.contains(['$', '`']) {
            return Err(unknown());
        }
        made += &l;
        made.push('\n');
    }
    let o = crate::osrel::parse(&made);
    o.get("ID").ok_or_else(unknown)?;
    Ok(o)
}

/// The swap the system turns on at its start, in `swapctl -l`'s words and
/// order: the swap lines of its fstab, but the noauto ones (rc.d/swap, then
/// swaplate).  (Its ZFS volumes with the swap property: `add_zvol_swap`.)
/// This system's own swap is the stick's.
pub(super) fn swapctl(sys: &Sys) -> String {
    let mut out = "Device:       1024-blocks     Used:\n".to_string();
    let fstab = mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default());
    let swap: Vec<&FstabEntry> = fstab
        .iter()
        .filter(|e| e.vfstype == "swap" && has(&e.options, "sw") && !has(&e.options, "noauto"))
        .collect();
    let (late, first): (Vec<_>, Vec<_>) = swap.into_iter().partition(|e| has(&e.options, "late"));
    for e in first.into_iter().chain(late) {
        // A swap file: "md99 none swap sw,file=/usr/swap0,late".
        let file = e.options.split(',').find_map(|o| o.strip_prefix("file="));
        let name = e.spec.strip_prefix("/dev/").unwrap_or(&e.spec);
        let (dev, size) = if let Some(f) = file {
            (format!("/dev/{name}"), sys.file_size(f))
        } else if let Some(v) = name.strip_prefix("zvol/") {
            (e.spec.clone(), volume_size(sys, v))
        } else {
            let size = sys
                .run("diskinfo", &[&e.spec])
                .and_then(|t| t.split_whitespace().nth(2)?.parse().ok());
            // (The kernel gives an alias, nvd0p2, as nda0p2.)
            let real = link_target(sys, name).unwrap_or_else(|| name.to_string());
            (format!("/dev/{real}"), size)
        };
        let Some(size) = size else {
            if !has(&e.options, "failok") {
                sys.warn(format!(
                    "{} (swap in fstab): its size can't be read, so the dump has no such swap",
                    file.unwrap_or(&e.spec)
                ));
            }
            continue;
        };
        out.push_str(&swap_line(&dev, size));
    }
    out
}

/// `swapctl -l`'s line of DEV, of SIZE bytes (the kernel swaps whole pages).
fn swap_line(dev: &str, size: u64) -> String {
    format!("{dev} {} 0\n", size / 4096 * 4)
}

/// The size of the imported ZFS volume V; None when there is none.
fn volume_size(sys: &Sys, v: &str) -> Option<u64> {
    let args = ["get", "-H", "-p", "-o", "value", "volsize", v];
    sys.run("zfs", &args)?.trim().parse().ok()
}

/// The ZFS volumes the system swaps on by their property
/// org.freebsd:swap=on (rc.d/zvol), of the dump's zfs section, put in the
/// dump's SWAPS where they stand at its start: after fstab's own, before its
/// late ones.
pub(super) fn add_zvol_swap(sys: &Sys, zfs: &Value, swaps: &mut Vec<Value>) {
    if !zfs_enabled(sys) {
        return;
    }
    let fstab = mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default());
    let late = |s: &Value| {
        let f = s.get_str("file").unwrap_or_default();
        let is = |e: &FstabEntry| {
            f.strip_prefix("/dev/") == e.spec.strip_prefix("/dev/").or(Some(&e.spec))
        };
        fstab.iter().any(|e| is(e) && has(&e.options, "late"))
    };
    let sets = zfs.arr_at(&["tools", "datasets"]);
    let mut at = swaps.iter().position(late).unwrap_or(swaps.len());
    for d in sets.iter().filter(|d| d.get_str("type") == Some("volume")) {
        let (Some(name), Some(size)) = (d.get_str("name"), d.get_u64("volsize")) else {
            continue;
        };
        let on =
            inherited(sets, name, "org.freebsd:swap").is_some_and(|v| v.eq_ignore_ascii_case("on"));
        let file = format!("/dev/zvol/{name}");
        if !on || swaps.iter().any(|s| s.get_str("file") == Some(&file)) {
            continue;
        }
        let swap = Obj::new()
            .set("file", file)
            .set("size_bytes", size / 4096 * 4096)
            .set("device", Value::Null);
        swaps.insert(at, swap.build());
        at += 1;
    }
}

/// The value of the property PROP of the dataset NAME of SETS: its own, else
/// its nearest parent's (for one that a dataset inherits).
fn inherited<'a>(sets: &'a [Value], name: &str, prop: &str) -> Option<&'a str> {
    std::iter::successors(Some(name), |n| n.rsplit_once('/').map(|(up, _)| up)).find_map(|n| {
        let d = sets.iter().find(|d| d.get_str("name") == Some(n))?;
        d.str_at(&["properties", prop, "value"])
    })
}

/// Whether the comma list OPTIONS has O.
fn has(options: &str, o: &str) -> bool {
    options.split(',').any(|x| x == o)
}

/// `efibootmgr -v`'s text less what is the stick's: `BootCurrent` (and the
/// `+` at that entry), that entry itself unless it is one of the system's
/// own (it names a partition of the disks KEPT), and every other entry that
/// names a partition of a disk left out.  With the tree's mount points as
/// the system names them.  The other entries are the machine's.
pub(super) fn efibootmgr(sys: &Sys, text: &str, seen: &Seen, kept: &[String]) -> String {
    let tree = format!("{}/", sys.tree().unwrap_or_default().trim_end_matches('/'));
    /// The number of the entry that the line L starts.
    fn number(l: &str) -> Option<&str> {
        let n = l
            .trim_start_matches(['+', ' '])
            .strip_prefix("Boot")?
            .get(..4)?;
        let rest = &l.trim_start_matches(['+', ' '])[8..];
        let hex = n.bytes().all(|b| b.is_ascii_hexdigit());
        (hex && rest.starts_with(['*', ' '])).then_some(n)
    }
    // How an entry names each partition: HD(1,GPT,GUID,..), HD(3,MBR,0xID,..).
    let ids = |of_kept: bool| -> Vec<String> {
        seen.iter()
            .filter(|(d, _, _)| kept.contains(&d.name) == of_kept)
            .flat_map(|(_, f, _)| f.iter())
            .filter_map(|p| p.field("uuid"))
            .map(str::to_ascii_lowercase)
            .flat_map(|u| match u.split('-').collect::<Vec<_>>()[..] {
                [disk, _] => vec![
                    format!(",mbr,0x{disk},"),
                    format!(",mbr,0x{},", disk.trim_start_matches('0')),
                ],
                _ => vec![format!(",gpt,{u},")],
            })
            .collect()
    };
    let (own, other) = (ids(true), ids(false));
    let current = text
        .lines()
        .find_map(|l| l.strip_prefix("BootCurrent"))
        .map(|r| r.trim_matches([' ', ':']).to_string());
    let sticks: Vec<&str> = text
        .lines()
        .filter_map(|l| Some((number(l)?, l.to_ascii_lowercase())))
        .filter(|(n, l)| {
            let names = |ids: &[String]| ids.iter().any(|i| l.contains(i.as_str()));
            names(&other) || current.as_deref() == Some(n) && !names(&own)
        })
        .map(|(n, _)| n)
        .collect();
    let mut out = String::new();
    let mut skip = false;
    for l in text.lines() {
        if let Some(n) = number(l) {
            skip = sticks.contains(&n);
        } else if !l.starts_with(' ') {
            skip = false;
        }
        if skip || l.starts_with("BootCurrent") {
            continue;
        }
        if let Some((k, v)) = l
            .split_once(':')
            .filter(|(k, _)| matches!(k.trim(), "BootOrder" | "BootNext"))
        {
            let left: Vec<&str> = v
                .split(',')
                .map(str::trim)
                .filter(|n| !sticks.contains(n))
                .collect();
            if !left.is_empty() {
                out += &format!("{k}: {}\n", left.join(", "));
            }
            continue;
        }
        let l = l
            .strip_prefix("+Boot")
            .map_or_else(|| l.to_string(), |r| format!(" Boot{r}"));
        out += &(l.replace(&format!(" {tree}"), " /") + "\n");
    }
    out
}

/// How the system starts, "uefi" or "bios", and the evidence for it.  The
/// stick's own start (STICK, `machdep.bootmethod`'s answer) says only what this
/// machine can do.  In this order: a boot entry in the machine's NVRAM (EFI,
/// `efibootmgr -v`'s text) for an EFI partition of the system's disks; the
/// one kind of boot code that its disks have (BOOT_BLOCKS: the freebsd-boot
/// partitions; an MBR's); how its last start went, by /var/run/dmesg.boot;
/// and with both kinds or neither, as Linux's does (`efi::machine_is_uefi`),
/// how the stick started.  None when that isn't known either.
pub(super) fn firmware(
    sys: &Sys,
    stick: Option<&str>,
    efi: Option<&str>,
    seen: &Seen,
    kept: &[String],
    boot_blocks: &[Value],
) -> Option<(&'static str, String)> {
    let parts = || {
        seen.iter()
            .filter(|(d, _, _)| kept.contains(&d.name))
            .flat_map(|(_, f, _)| f.iter())
    };
    let is_esp = |p: &&Found| {
        let ty = p.field("type").unwrap_or_default();
        ty.eq_ignore_ascii_case(crate::parttable::ESP) || ty.eq_ignore_ascii_case("0xef")
    };
    let nvram = efi.unwrap_or_default().to_ascii_lowercase();
    if let Some(p) = parts().filter(is_esp).find(|p| {
        p.field("uuid")
            .is_some_and(|u| !u.is_empty() && nvram.contains(&u.to_ascii_lowercase()))
    }) {
        return Some((
            "uefi",
            format!("the machine's boot entries name {}", p.name),
        ));
    }
    let esp = parts().find(is_esp).map(|p| p.name.clone());
    let code = boot_blocks
        .iter()
        .find(|b| !matches!(b.get_str("kind"), Some("empty" | "unread") | None))
        .and_then(|b| b.get_str("partition"))
        .map(str::to_string)
        .or_else(|| {
            // An MBR disk's slice marked active: boot0 or boot1 starts it.
            let active = |p: &&Found| {
                let on = p
                    .json
                    .0
                    .iter()
                    .any(|(k, v)| k == "bootable" && *v == Value::Bool(true));
                on && !is_esp(p) && p.field("type").is_some_and(|t| t.starts_with("0x"))
            };
            parts().find(active).map(|p| p.name.clone())
        });
    match (&code, &esp) {
        (Some(c), None) => {
            return Some((
                "bios",
                format!("{c} has boot code, and no disk has an EFI partition"),
            ));
        }
        (None, Some(e)) => {
            return Some((
                "uefi",
                format!("{e} is an EFI partition, and no disk has BIOS boot code"),
            ));
        }
        _ => {}
    }
    let last = sys.read("/var/run/dmesg.boot").unwrap_or_default();
    let said = |w: &str| last.contains(w);
    if said("efirtc0:") || said("VT(efifb)") {
        return Some((
            "uefi",
            "its last start was by UEFI (/var/run/dmesg.boot)".into(),
        ));
    }
    if said("VT(vga)") || said("VT(vbefb)") {
        return Some((
            "bios",
            "its last start was by BIOS (/var/run/dmesg.boot)".into(),
        ));
    }
    let mode = match stick?.to_ascii_lowercase().as_str() {
        "uefi" => "uefi",
        "bios" => "bios",
        _ => return None,
    };
    Some((
        mode,
        format!(
            "nothing on its disks says how it starts; this rescue system started by {}",
            mode.to_uppercase()
        ),
    ))
}

// ---- fstab --------------------------------------------------------------------

/// The names one driver's disks have beside their own: the kernel makes
/// /dev/nvd0p2 a link to nda0p2.  A system from before FreeBSD 14 has the
/// second in its fstab.
const ALIASES: [(&str, &str); 2] = [("nda", "nvd"), ("sdda", "mmcsd")];

/// NAME's driver, its disk's name and what is after that: nda, nda0, p2.
fn parts_of(name: &str) -> Option<(&str, &str, &str)> {
    let d = name.find(|c: char| c.is_ascii_digit()).filter(|d| *d > 0)?;
    let after = name[d..].find(|c: char| !c.is_ascii_digit());
    let end = after.map_or(name.len(), |i| d + i);
    let driver = &name[..d];
    let plain = driver.bytes().all(|b| b.is_ascii_lowercase());
    plain.then(|| (driver, &name[..end], &name[end..]))
}

/// The name of the same disk or partition that the alias NAME (nvd0p2) is a
/// link to on this system (nda0p2); None for a name that is no such link.
fn link_target(sys: &Sys, name: &str) -> Option<String> {
    let to = sys.readlink(&format!("/dev/{name}"))?;
    let (of, _, part) = parts_of(name)?;
    let (real, _, same) = parts_of(&to)?;
    (ALIASES.contains(&(real, of)) && part == same).then(|| to.clone())
}

/// What each device name that fstab and the mounts in the tree have stands
/// for here (`names`).
pub(crate) struct Names(Vec<(String, Option<String>)>);

impl Names {
    /// The disk or partition that SPEC names; None when it is none here.
    pub(super) fn get(&self, spec: &str) -> Option<String> {
        self.0
            .iter()
            .filter(|(s, _)| s == spec)
            .find_map(|(_, d)| d.clone())
    }
}

/// The disks here, and what tells whose name is whose on the system itself.
struct Disks<'a> {
    sys: &'a Sys,
    seen: &'a Seen,
    /// Those of the dump, and the rescue stick's.
    kept: &'a [String],
    stick: Vec<String>,
    /// GEOM's provider under each one.
    under: Vec<(String, String)>,
    /// The names that each disk of SEEN has on the system itself, as far as
    /// something on it says so (`known_names`).
    own: Vec<Vec<String>>,
}

impl Disks<'_> {
    fn disk_of(&self, part: &str) -> &str {
        self.seen
            .iter()
            .find(|(d, f, _)| d.name == part || f.iter().any(|p| p.name == part))
            .map_or("", |(d, _, _)| &d.name)
    }

    /// The partition that GEOM has the label NAME (gpt/swap0) on.
    fn labelled(&self, name: &str) -> Option<&str> {
        let (_, p) = self.under.iter().find(|(n, _)| n == name)?;
        (name.contains('/') && !self.disk_of(p).is_empty()).then_some(p)
    }

    /// The partition that the opener's SPEC names, on this system.
    fn here(&self, spec: &str) -> Option<String> {
        let s = spec.strip_prefix("/dev/")?;
        if let Some(p) = self.labelled(s) {
            return Some(p.to_string());
        }
        let all = resolve_all(spec, self.seen);
        if all.len() > 1 {
            return None;
        }
        all.into_iter().next().or_else(|| self.alias(s))
    }

    /// The partition that the alias NAME (nvd0p2) is of.
    fn alias(&self, name: &str) -> Option<String> {
        link_target(self.sys, name).filter(|t| !self.disk_of(t).is_empty())
    }

    /// The partition that SPEC names on the system itself; None when no disk
    /// here has it.
    ///
    /// # Errors
    ///
    /// Why that can't be told for sure.
    fn told(&self, spec: &str) -> Result<Option<String>, String> {
        let Some(s) = spec.strip_prefix("/dev/") else {
            return Ok(None);
        };
        // (The stick isn't there when the system runs by itself.)
        let sticks = |p: &String| self.stick.iter().any(|d| d == self.disk_of(p));
        let all = resolve_all(spec, self.seen);
        let mut found: Vec<String> = all.iter().filter(|p| !sticks(p)).cloned().collect();
        let mut alias = false;
        if all.is_empty() {
            found.extend(self.alias(s).filter(|p| !sticks(p)));
            alias = !found.is_empty();
        }
        let part = match &found[..] {
            [] if all.is_empty() && self.sys.exists(spec) => {
                return Err("bko-holt can't tell which partition that is".into());
            }
            [] => return Ok(None),
            [p] => p,
            more => return Err(format!("{} have that name", more.join(" and "))),
        };
        let disk = self.disk_of(part);
        if !self.kept.iter().any(|k| k == disk) {
            return Err(format!("it is on {disk}, a disk that isn't in this dump"));
        }
        if s.contains('/') {
            return match self.labelled(s).filter(|g| g != part) {
                Some(g) => Err(format!("{part} has that label, but GEOM has it on {g}")),
                None => Ok(Some(part.clone())),
            };
        }
        self.is_named(s, disk, alias)?;
        Ok(Some(part.clone()))
    }

    /// Whether the plain name NAME (da0p2; ALIAS: nvd0p2) that is DISK's here
    /// is so on the system itself.
    fn is_named(&self, name: &str, disk: &str, alias: bool) -> Result<(), String> {
        let Some((driver, pc, _)) = parts_of(name) else {
            return Ok(());
        };
        // (nvd0 is nda0's: a system that has one name has the other.)
        let real = ALIASES.iter().find(|(_, a)| *a == driver);
        let same = real.and_then(|(r, a)| Some(format!("{r}{}", pc.strip_prefix(a)?)));
        let is = |n: &String| n == pc || Some(n) == same.as_ref();
        let own = |d: &str| {
            let i = self.seen.iter().position(|(x, _, _)| x.name == d);
            i.map_or(&[][..], |i| &self.own[i])
        };
        if own(disk).iter().any(is) {
            return Ok(());
        }
        if let Some(n) = own(disk).first() {
            return Err(format!(
                "{disk} was {n} when this system last ran by itself"
            ));
        }
        if let Some((d, _, _)) = self
            .seen
            .iter()
            .find(|(d, _, _)| own(&d.name).iter().any(is))
        {
            return Err(format!(
                "that was {} when this system last ran by itself",
                d.name
            ));
        }
        // How many disks here NAME's driver may have.
        let kind = parts_of(disk).map_or("", |(d, _, _)| d);
        let family = ALIASES.iter().find(|(r, a)| kind == *r || kind == *a);
        let many = self.seen.iter().filter(|(d, _, _)| {
            let k = parts_of(&d.name).map_or("", |(d, _, _)| d);
            family.is_some_and(|(r, a)| k == *r || k == *a)
        });
        // The stick itself is a da disk, so the system's da0 may be da1
        // here; a card in the reader counts among the mmcsd disks; nvd's
        // numbers were given in another order than nda's.
        let moves = kind == "da" || (alias || matches!(kind, "mmcsd" | "sdda")) && many.count() > 1;
        if moves {
            return Err("the disk may have another name when this system runs by itself, and nothing on it says which".into());
        }
        Ok(())
    }
}

/// The names that each disk of SEEN (WHOLE: what is on each without a table)
/// has on the system itself, as far as something on it says so: a ZFS
/// label's own path, or fstab's line for `/`, which is found by what is in
/// it and not by its name.
fn known_names(
    seen: &Seen,
    whole: &[Vec<Content>],
    root: Option<(&str, String)>,
) -> Vec<Vec<String>> {
    /// The path the vdev GUID has in the tree V of a label.
    fn path_of(v: &Value, guid: u64) -> Option<&str> {
        if v.get_u64("guid") == Some(guid) {
            if let Some(p) = v.get_str("path") {
                return Some(p);
            }
        }
        v.arr_at(&["children"])
            .iter()
            .find_map(|c| path_of(c, guid))
    }
    // The disk in the name PATH, of what is AFTER the disk's name here.
    let disk = |path: &str, after: &str| {
        let p = path.strip_prefix("/dev/")?;
        let (_, d, rest) = parts_of(p.strip_suffix(".eli").unwrap_or(p))?;
        (rest == after).then(|| d.to_string())
    };
    let by_label = |c: &Content, after: &str| {
        let l = c.extra.as_ref().filter(|_| c.kind == "zfs_member")?;
        disk(path_of(l.get("vdev_tree")?, l.get_u64("guid")?)?, after)
    };
    seen.iter()
        .enumerate()
        .map(|(i, (d, found, _))| {
            let whole = whole.get(i).into_iter().flatten();
            let mut own: Vec<String> = whole.filter_map(|c| by_label(c, "")).collect();
            for f in found {
                let after = f.name.strip_prefix(&d.name).unwrap_or_default();
                own.extend(f.contents.iter().filter_map(|c| by_label(c, after)));
                if let Some((spec, _)) = root.as_ref().filter(|(_, at)| *at == f.name) {
                    own.extend(disk(spec, after));
                }
            }
            own.dedup();
            own
        })
        .collect()
}

/// Whether an imported pool lacks a disk, but not its data.
fn short_of_a_disk(sys: &Sys) -> bool {
    sys.run("zpool", &["list", "-H", "-o", "health"])
        .is_some_and(|t| t.lines().any(|l| l.trim() == "DEGRADED"))
}

/// The devices of the pools on the disks here that aren't here themselves,
/// by the names their pools' labels have for them (/dev/ada1p3).
fn missing_devices(seen: &Seen, whole: &[Vec<Content>]) -> Vec<String> {
    /// The devices in the tree V of a label: GUID and name.
    fn leaves(v: &Value, out: &mut Vec<(u64, String)>) {
        if let (Some(g), Some(p)) = (v.get_u64("guid"), v.get_str("path")) {
            out.push((g, p.to_string()));
        }
        for c in v.arr_at(&["children"]) {
            leaves(c, out);
        }
    }
    let parts = seen
        .iter()
        .flat_map(|(_, f, _)| f.iter().flat_map(|p| &p.contents));
    let (mut all, mut here) = (Vec::new(), Vec::new());
    for l in parts
        .chain(whole.iter().flatten())
        .filter(|c| c.kind == "zfs_member")
        .filter_map(|c| c.extra.as_ref())
    {
        here.extend(l.get_u64("guid"));
        if let Some(t) = l.get("vdev_tree") {
            leaves(t, &mut all);
        }
    }
    all.retain(|(g, _)| !here.contains(g));
    let mut out: Vec<String> = all.into_iter().map(|(_, p)| p).collect();
    out.sort();
    out.dedup();
    out
}

/// Whether one of the disks MISSING (`missing_devices`) is why the device
/// NAME (ada1p2, gpt/swap1) can't be told: it was on that disk, or on one
/// of DISKS that has another name since that disk is gone.
fn was_on_missing(name: &str, missing: &[String], disks: &Disks<'_>) -> bool {
    let number = |n: &str| {
        let digits = n.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        n[digits..].to_string()
    };
    let missing: Vec<&str> = missing
        .iter()
        .map(|p| p.strip_prefix("/dev/").unwrap_or(p))
        .collect();
    if let Some((kind, _)) = name.split_once('/') {
        // The installer numbers a disk's labels alike: gpt/swap1, gpt/zfs1.
        let n = number(name);
        return !n.is_empty()
            && missing
                .iter()
                .any(|m| m.split_once('/').is_some_and(|(k, _)| k == kind) && number(m) == n);
    }
    let Some((_, disk, _)) = parts_of(name) else {
        return false;
    };
    let moved = || {
        let all = disks.seen.iter().zip(&disks.own);
        all.into_iter()
            .any(|((d, _, _), own)| d.name != disk && own.iter().any(|o| o == disk))
    };
    !missing.is_empty()
        && (missing
            .iter()
            .any(|m| parts_of(m).is_some_and(|(_, d, _)| d == disk))
            || moved())
}

/// What each device name in the system's FSTAB and of its MOUNTS in the tree
/// is on the disks here (SEEN, WHOLE; KEPT of them are in the dump), told
/// for sure: a disk's name may be another one than when the system itself
/// runs, and a label may be on two disks.  A mount by a name that fstab
/// doesn't have stands for what is mounted.
///
/// # Errors
///
/// Every line that the system needs at its start and that can't be told for
/// sure, by name: its device isn't here, is another one than what the tree
/// has at that place, or may be; and every device mounted where fstab has
/// nothing.  Not for a noauto line, nor for a failok one whose device isn't
/// here: those have no device then.  Nor for swap that was on a disk which one
/// of the PC's pools lacks (`was_on_missing`; a warning says so).
pub(crate) fn names(
    sys: &Sys,
    fstab: &[FstabEntry],
    mounts: &[FstabEntry],
    seen: &Seen,
    whole: &[Vec<Content>],
    kept: &[String],
) -> Result<Names, String> {
    let tree = sys.tree().unwrap_or_default();
    let conftxt = sys.ask("sysctl", &["-n", "kern.geom.conftxt"]);
    let mut disks = Disks {
        sys,
        seen,
        kept,
        stick: stick_disks(sys)?,
        under: geom_parents(&conftxt.unwrap_or_default()),
        own: Vec::new(),
    };
    let root = |l: &[FstabEntry]| {
        l.iter()
            .rev()
            .find(|m| m.file == "/")
            .map(|m| m.spec.clone())
    };
    let root = root(fstab).filter(|s| Some(s) == root(mounts).as_ref());
    let at = root.as_ref().and_then(|s| disks.here(s));
    disks.own = known_names(seen, whole, root.as_deref().zip(at));
    let missing = missing_devices(seen, whole);
    let mut whys: Vec<String> = Vec::new();
    // Whether one of them is about what a name stands for.
    let mut naming = false;
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for e in fstab {
        let swap = e.vfstype == "swap";
        let line = format!("{} ({})", e.spec, if swap { "swap" } else { &e.file });
        let noauto = has(&e.options, "noauto");
        let failok = has(&e.options, "failok");
        // (fstab may name a link: /home, where /usr/home is mounted.)
        let place = sys.real_in_tree(&e.file);
        let at = mounts.iter().rev().find(|m| m.file == place);
        let Some(name) = e.spec.strip_prefix("/dev/") else {
            // A dataset with a legacy mountpoint.
            let there = || at.is_some_and(|m| m.spec == e.spec);
            let gone = || {
                failok
                    && sys
                        .run("zfs", &["list", "-H", "-o", "name", &e.spec])
                        .is_none()
            };
            if e.vfstype == "zfs" && !noauto && !there() && !gone() {
                whys.push(format!("{line} isn't mounted at {tree}{place}"));
            }
            continue;
        };
        if let Some(v) = name.strip_prefix("zvol/").filter(|_| swap) {
            // (On its pool's disks: no disk's own, on the system itself too.)
            if !noauto && !failok && volume_size(sys, v).is_none() {
                whys.push(format!("{line}: no imported pool has that volume"));
            }
            out.push((e.spec.clone(), None));
            continue;
        }
        let dev = disks.told(&e.spec);
        if noauto {
            // (What a dump of the system itself would give a device, and
            // this one can't.)
            if let Some(why) = dev
                .as_ref()
                .err()
                .filter(|_| resolve(&e.spec, seen).is_some())
            {
                sys.warn(format!("fstab's {line}, which isn't mounted at the start, has no device in the dump: {why}"));
            }
            out.push((e.spec.clone(), dev.ok().flatten()));
            continue;
        }
        let why = match (&dev, at) {
            (Ok(None), _) if failok => None,
            (Err(why), _) => Some(why.clone()),
            (Ok(None), _) => Some("no disk here has that device".to_string()),
            (Ok(Some(_)), _) if swap => None,
            (Ok(Some(_)), None) => Some(format!("nothing is mounted at {tree}{place}")),
            (Ok(d), Some(m)) if disks.here(&m.spec) == *d => None,
            (_, Some(m)) => Some(format!("what is mounted at {tree}{place} is {}", m.spec)),
        };
        let explained = || was_on_missing(name, &missing, &disks) && short_of_a_disk(sys);
        if let Some(why) = why.as_ref().filter(|_| swap && explained()) {
            // (The system starts without it too.)
            sys.warn(format!(
                "fstab's {line} has no device in the dump, as a ZFS pool here lacks a disk: {why}"
            ));
            out.push((e.spec.clone(), None));
            continue;
        }
        if let Some(why) = why {
            whys.push(format!("{line}: {why}"));
            naming |= !matches!(dev, Ok(Some(_))) || at.is_some();
        }
        let dev = dev.ok().flatten();
        if let Some(real) = link_target(sys, name) {
            out.push((format!("/dev/{real}"), dev.clone()));
        }
        out.push((e.spec.clone(), dev));
    }
    if !whys.is_empty() {
        let mut e = format!(
            "the installed system's /etc/fstab has lines that can't be told for sure from here: {}.",
            whys.join("; ")
        );
        if naming {
            e += "  A disk's name can change with what is plugged in: then name it by a label in that fstab (/dev/gpt/NAME, /dev/ufs/NAME) that no other disk has, or back this system up from itself";
        }
        return Err(e);
    }
    for m in mounts.iter().filter(|m| m.spec.starts_with("/dev/")) {
        if m.file != "/" && !fstab.iter().any(|e| sys.real_in_tree(&e.file) == m.file) {
            return Err(format!(
                "{} is mounted at {tree}{}, where the installed system's /etc/fstab has nothing: unmount it there",
                m.spec, m.file
            ));
        }
        out.push((m.spec.clone(), disks.here(&m.spec)));
    }
    Ok(Names(out))
}

/// Why this system can't be described from outside yet: GELI on one of its
/// disks (SEEN; WHOLE: what is on each without a table), or GELI swap.
/// (docs/design/freebsd-stick-backup.md, step 8.)
pub(crate) fn geli_refusal(
    seen: &Seen,
    whole: &[Vec<Content>],
    kept: &[String],
    fstab: &[FstabEntry],
) -> Option<String> {
    let geli = |l: &[Content]| l.iter().any(|c| c.kind == "geli");
    let on = seen
        .iter()
        .zip(whole)
        .filter(|((d, _, _), _)| kept.contains(&d.name))
        .find_map(|((d, f, _), w)| {
            let part = f.iter().find(|p| geli(&p.contents)).map(|p| &p.name);
            part.or_else(|| geli(w).then_some(&d.name))
        });
    let swap = || {
        fstab
            .iter()
            .find(|e| e.spec.ends_with(".eli"))
            .map(|e| &e.spec)
    };
    on.or_else(swap).map(|n| {
        format!("{n} is encrypted (GELI), which --altroot doesn't describe yet: back this system up from itself")
    })
}

// ---- what the opener's read-only mounts and imports changed ---------------------

/// The system's MOUNTS with the device and the options it mounts each with:
/// its own fstab's name for the same device, read-write unless fstab says
/// `ro`, and the opener's own options off.  (ZFS's: `zfs_as_running`.)
pub(super) fn mounts_as_running(
    sys: &Sys,
    mounts: &mut [FstabEntry],
    fstab: &[FstabEntry],
    names: &Names,
) {
    for m in mounts.iter_mut().filter(|m| m.vfstype != "zfs") {
        let dev = names.get(&m.spec);
        let line = fstab.iter().find(|e| {
            sys.real_in_tree(&e.file) == m.file
                && (e.spec == m.spec || dev.is_some() && names.get(&e.spec) == dev)
        });
        if let Some(e) = line {
            m.spec.clone_from(&e.spec);
        }
        let own = line.map_or("", |e| e.options.as_str());
        m.options = options(own, &m.options);
    }
}

/// `mount -p`'s options of a mount, in the kernel's order (sbin/mount's
/// flags2opts): fstab's OWN, and of the opener's (HERE) those that the file
/// system itself sets (`acls`), not those an opener gives.
fn options(own: &str, here: &str) -> String {
    const ORDER: [&str; 13] = [
        "sync",
        "noexec",
        "nosuid",
        "union",
        "async",
        "noatime",
        "noclusterr",
        "noclusterw",
        "nosymfollow",
        "suiddir",
        "multilabel",
        "acls",
        "nfsv4acls",
    ];
    const OPENERS: [&str; 6] = ["ro", "rw", "noexec", "nosuid", "noatime", "nosymfollow"];
    let ro = has(own, "ro") || has(own, "rdonly");
    let mut out = vec![if ro { "ro" } else { "rw" }];
    let set = |o: &str| has(here, o) && !OPENERS.contains(&o);
    out.extend(ORDER.iter().filter(|o| has(own, o) || set(o)));
    out.extend(here.split(',').filter(|o| set(o) && !ORDER.contains(o)));
    out.join(",")
}

/// The dataset properties a mount option overrides while it is mounted
/// (`zfs get`'s source "temporary"), with ZFS's default and the option each
/// value shows as.
const MOUNT_PROPS: [(&str, &str, &str, &str); 5] = [
    ("atime", "on", "noatime", "off"),
    ("exec", "on", "noexec", "off"),
    ("setuid", "on", "nosuid", "off"),
    ("readonly", "off", "ro", "on"),
    ("nbmand", "off", "nbmand", "on"),
];

/// Which of the imported pools' datasets (SETS) the system has mounted, as
/// it starts: what rc.d/zfsbe mounts below its boot environment (canmount on
/// or noauto), what `zfs mount -a` does (canmount=on, with a real path, not
/// a jail's), and fstab's legacy ones.  Any other is given back as not
/// mounted, as in a dump of the running system, whether or not the opener
/// looks into it somewhere (its canmount or mountpoint says why: D6 of the
/// design); in the tree it takes the place of nothing the system has, so
/// its mount is no part of MOUNTS either, with a warning.
///
/// # Errors
///
/// Every dataset the system mounts at its start that isn't mounted at that
/// place of the tree, by name, but those of boot environments not started.
fn datasets_mounted(sys: &Sys, sets: &mut [Value], mounts: &mut Vec<Value>) -> Result<(), String> {
    let tree = sys.tree().unwrap_or_default().trim_end_matches('/');
    let all = sys
        .ask("mount", &["-p"])
        .ok_or("`mount -p` gives no answer: which datasets are mounted can't be told")?;
    let all = mounts::parse_fstab(&all);
    let of = |name: &str| -> Vec<&str> {
        let zfs = all.iter().filter(|m| m.vfstype == "zfs" && m.spec == name);
        zfs.map(|m| m.file.as_str()).collect()
    };
    let root = all
        .iter()
        .rev()
        .find(|m| m.file == tree)
        .map_or("", |m| &m.spec);
    let fstab = mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default());
    let on_start = zfs_enabled(sys);
    let below = |name: &str, top: &str| {
        let rest = name.strip_prefix(top);
        !top.is_empty() && rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let text = |d: &Value, k: &str| d.get_str(k).unwrap_or_default().to_string();
    // The other boot environments: those beside the started one that would
    // be / themselves (bectl's), and what is below them.
    let beside = |n: &str| n.rsplit_once('/').map(|(up, _)| up.to_string());
    let others: Vec<String> = sets
        .iter()
        .filter(|d| text(d, "mountpoint") == "/")
        .map(|d| text(d, "name"))
        .filter(|n| n != root && beside(n) == beside(root))
        .collect();
    let mut whys: Vec<String> = Vec::new();
    let mut now: Vec<(usize, bool)> = Vec::new();
    for (i, d) in sets.iter().enumerate() {
        if d.get_str("type") == Some("volume") {
            continue;
        }
        let (name, path, can) = (text(d, "name"), text(d, "mountpoint"), text(d, "canmount"));
        let at = of(&name);
        let is_at = |p: &str| {
            let p = if p == "/" {
                tree.to_string()
            } else {
                format!("{tree}{p}")
            };
            at.contains(&p.as_str())
        };
        let jailed = ["jailed", "zoned"]
            .iter()
            .any(|p| inherited(sets, &name, p) == Some("on"));
        // Where the system mounts it at its start.
        let place = if name == root {
            Some("/".to_string())
        } else if path == "legacy" {
            // (One that has to be there is seen to with fstab's lines.)
            let line = fstab
                .iter()
                .filter(|e| e.vfstype == "zfs" && e.spec == name);
            line.map(|e| sys.real_in_tree(&e.file)).find(|p| is_at(p))
        } else if !on_start || jailed || !path.starts_with('/') || can == "off" {
            None
        } else if below(&name, root) {
            // (A path below the boot environment's own dataset is its /.)
            let own = path
                .strip_prefix(&format!("/{root}"))
                .filter(|r| r.starts_with('/'));
            Some(sys.real_in_tree(own.unwrap_or(&path)))
        } else {
            (can == "on").then(|| sys.real_in_tree(&path))
        };
        let there = place.as_deref().is_some_and(is_at);
        now.push((i, there));
        if there {
            continue;
        }
        let other = others.iter().any(|o| below(&name, o));
        if other && place.is_some() && path != "/" {
            sys.warn(format!(
                "ZFS: {name} (canmount=on) isn't mounted, as it is part of a boot environment that this system doesn't start: its files are no part of this dump"
            ));
        }
        // (Neither can the system, where it has no such directory and can't
        // make it: in a dataset that is read-only itself.)
        let cant = |p: &str| {
            let holds = all
                .iter()
                .rev()
                .filter(|m| inside(&m.file, tree).is_some_and(|at| at == "/" || below(p, &at)));
            let on = holds.max_by_key(|m| m.file.len());
            !sys.is_dir(p) && on.is_some_and(|m| inherited(sets, &m.spec, "readonly") == Some("on"))
        };
        if let Some(p) = place.filter(|p| !other && !cant(p)) {
            let key = d.get_str("keystatus") == Some("unavailable");
            let none = !sys.is_dir(&p);
            whys.push(format!(
                "{name} isn't mounted at {tree}{p}{}{}{}",
                if at.is_empty() {
                    String::new()
                } else {
                    format!(" (but at {})", at.join(", "))
                },
                if key { ": its key isn't loaded" } else { "" },
                if none {
                    " (the system has no such directory yet: it makes it when it starts)"
                } else {
                    ""
                }
            ));
        }
        let off: Vec<String> = at.iter().filter_map(|p| inside(p, tree)).collect();
        if !off.is_empty() {
            sys.warn(format!(
                "ZFS: {name} is mounted at {tree}{}, but this system doesn't mount it there at its start: the dump gives it as not mounted, and its files are no part of this system's",
                off.join(&format!(", {tree}"))
            ));
            mounts.retain(|m| {
                m.get_str("source") != Some(&name)
                    || !off.iter().any(|p| m.get_str("target") == Some(p))
            });
        }
    }
    if !whys.is_empty() {
        return Err(format!(
            "the installed system mounts ZFS datasets at its start that aren't mounted for this dump: {}",
            whys.join("; ")
        ));
    }
    for (i, there) in now {
        if sets[i].get("mounted").is_some() {
            sets[i].put("mounted", if there { "yes" } else { "no" });
        }
    }
    Ok(())
}

/// Why the dump can't be made when a pool that the system imports at its
/// start isn't imported here: one of the dump's zfs section (ZFS) whose
/// GUID its zpool.cache has (rc.d/zpool; the file's numbers are XDR's, the
/// high byte first).  Any other pool has the dump's warning, as in a dump of
/// the running system.
fn pool_not_imported(sys: &Sys, zfs: &Value) -> Option<String> {
    if !zfs_enabled(sys) {
        return None;
    }
    let cache = ["/etc/zfs/zpool.cache", "/boot/zfs/zpool.cache"]
        .iter()
        .find_map(|f| sys.read_bytes(f))?;
    let p = crate::load::commands::unimported_pools(zfs, &[])
        .into_iter()
        .find(|p| {
            let guid = p.get_u64("pool_guid").map(u64::to_be_bytes);
            guid.is_some_and(|g| cache.windows(8).any(|w| w == g))
        })?;
    let name = p.get_str("name").unwrap_or("?");
    let tree = sys.tree().unwrap_or_default();
    Some(format!(
        "the installed system imports the ZFS pool {name} at its start, but it isn't imported here (`zpool import -N -o readonly=on -o cachefile=none -R {tree} {name}`)"
    ))
}

/// The dump's zfs section (ZFS) and MOUNTS as the system has them, not as
/// the opener's `zpool import -N -o readonly=on -o cachefile=none -R TREE`
/// and `zfs mount` made them.  The pool's altroot, readonly and cachefile
/// last no longer than an import (`OpenZFS`'s `spa_sync_props` writes none of
/// them), so after a start of its own a pool has none set.  A property that
/// a mount option overrides has the other value on disk: it's given back,
/// as the dataset's own where it isn't what it would inherit.
///
/// # Errors
///
/// When a pool wasn't imported, or not for this tree, a dataset that the system
/// mounts at its start isn't mounted in it, or zfs doesn't say which
/// properties are overridden.
pub(super) fn zfs_as_running(
    sys: &Sys,
    zfs: &mut Value,
    mounts: &mut Vec<Value>,
) -> Result<(), String> {
    if let Some(why) = pool_not_imported(sys, zfs) {
        return Err(why);
    }
    let tree = sys.tree().unwrap_or_default().trim_end_matches('/');
    let Some(tools) = zfs.get_mut("tools") else {
        return Ok(());
    };
    let pools = tools
        .get_mut("imported_pools")
        .and_then(Value::as_array_mut);
    let Some(pools) = pools.filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    for p in pools {
        let name = p.get_str("name").unwrap_or("?").to_string();
        let at = p.str_at(&["properties", "altroot"]).unwrap_or("-");
        if at.trim_end_matches('/') != tree {
            return Err(format!(
                "the ZFS pool {name} is imported, but not for the system mounted at {tree} (`zpool import -R {tree}`): its altroot is {at}"
            ));
        }
        for (k, v) in [("altroot", "-"), ("readonly", "off"), ("cachefile", "-")] {
            if let Some(props) = p.get_mut("properties").filter(|o| o.get(k).is_some()) {
                props.put(k, v);
            }
            if let Some(Value::Obj(l)) = p.get_mut("local_properties") {
                l.retain(|(n, _)| n != k);
            }
        }
    }
    let sets = tools.get_mut("datasets").and_then(Value::as_array_mut);
    datasets_mounted(sys, sets.map_or(&mut [][..], |l| l), mounts)?;
    let args = [
        "get",
        "-H",
        "-t",
        "filesystem",
        "-s",
        "temporary",
        "-o",
        "name,property,value",
        "all",
    ];
    let text = sys.ask("zfs", &args).ok_or_else(|| {
        "`zfs get -s temporary` gives no answer: the datasets' own settings can't be told from those of the read-only mounts".to_string()
    })?;
    let over: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?, f.next()?))
        })
        .filter(|(_, p)| MOUNT_PROPS.iter().any(|m| m.0 == *p))
        .collect();
    let Some(list) = tools.get_mut("datasets").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    // What each dataset really has, parents first (zfs's order).
    let mut real: Vec<(String, [&str; MOUNT_PROPS.len()])> = Vec::new();
    for d in list.iter_mut() {
        let Some(name) = d.get_str("name").map(str::to_string) else {
            continue;
        };
        let parent = name.rsplit_once('/').map(|(p, _)| p);
        let mut has: [&str; MOUNT_PROPS.len()] = real
            .iter()
            .find(|(n, _)| Some(n.as_str()) == parent)
            .map_or(MOUNT_PROPS.map(|m| m.1), |(_, v)| *v);
        for (i, (prop, ..)) in MOUNT_PROPS.iter().enumerate() {
            if over.contains(&(name.as_str(), prop)) {
                // (What the option shows is the value it isn't.)
                let v = if *prop == "readonly" || *prop == "nbmand" {
                    "off"
                } else {
                    "on"
                };
                if v != has[i] {
                    let own = Obj::new().set("value", v).set("source", "local").build();
                    if let Some(p) = d.get_mut("properties") {
                        p.put(prop, own);
                    }
                }
                has[i] = v;
                if d.get(prop).is_some() {
                    d.put(prop, v);
                }
            } else if let Some(v) = d.str_at(&["properties", prop, "value"]) {
                has[i] = if v == "on" { "on" } else { "off" };
            }
        }
        real.push((name, has));
    }
    for m in mounts
        .iter_mut()
        .filter(|m| m.get_str("fstype") == Some("zfs"))
    {
        let Some((_, has)) = m
            .get_str("source")
            .and_then(|s| real.iter().find(|(n, _)| n == s))
        else {
            continue;
        };
        let on = |o: &str| {
            MOUNT_PROPS
                .iter()
                .zip(has)
                .any(|(p, v)| p.2 == o && p.3 == *v)
        };
        let shown = m.get_str("options").unwrap_or_default();
        // (The properties' options in the kernel's order; the others as shown.)
        let mut own: Vec<&str> = vec![if on("ro") { "ro" } else { "rw" }];
        own.extend(["noexec", "nosuid", "noatime"].iter().filter(|o| on(o)));
        own.extend(
            shown.split(',').filter(|o| {
                !o.is_empty() && !["ro", "rw", "noexec", "nosuid", "noatime"].contains(o)
            }),
        );
        let own = own.join(",");
        m.put("options", own);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Family;
    use super::super::freebsd::choose_disks;
    use super::super::freebsd::tests::{UFS_T, diskinfo, gpt_disk, put_ufs};
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const AT: &str = "/mnt/bko-src";

    /// FreeBSD 15.1's /etc/rc.d/os-release (its part that makes the file),
    /// `GhostBSD` 26.3's and `HardenedBSD` 15's differ in these words only.
    const RC_OS_RELEASE: &str = "osrelease_start()
{
	local _version _version_id

	startmsg -n \"Updating ${osrelease_file} \"
	_version=$(freebsd-version -u)
	_version_id=${_version%%[^0-9.]*}
	t=$(mktemp -t os-release)
	cat > \"$t\" <<-__EOF__
		NAME=FreeBSD
		VERSION=\"$_version\"
		VERSION_ID=\"$_version_id\"
		ID=freebsd
		ANSI_COLOR=\"0;31\"
		PRETTY_NAME=\"FreeBSD $_version\"
		CPE_NAME=\"cpe:/o:freebsd:freebsd:$_version_id\"
		HOME_URL=\"https://FreeBSD.org/\"
		BUG_REPORT_URL=\"https://bugs.FreeBSD.org/\"
__EOF__
	install -C -o root -g wheel -m ${osrelease_perms} \"$t\" \"${osrelease_file}\"
	rm -f \"$t\"
	startmsg 'done.'
}
";
    const KERNEL: &[u8] = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0...@(#)no\0..\0@(#)FreeBSD 15.1-RELEASE-p8 releng/15.1-n283714-3eb35a58c777 GENERIC\n\0FreeBSD 15.1";

    /// The tree's own files.
    fn system(t: &Tree, at: &str, fstab: &str) {
        let f = |p: &str| format!("{at}{p}");
        t.file(&f("/etc/fstab"), fstab)
            .file(
                &f("/etc/rc.conf"),
                "sshd_enable=\"YES\"\nhostname=\"fbsd15\"\n",
            )
            .file(&f("/etc/rc.d/os-release"), RC_OS_RELEASE)
            .file(
                &f("/bin/freebsd-version"),
                "#!/bin/sh\nset -e\n\nUSERLAND_VERSION=\"15.1-RELEASE-p8\"\n",
            )
            .file(&f("/boot/loader.conf"), "autoboot_delay=\"3\"\n")
            .file(&f("/boot/kernel/kernel"), KERNEL)
            .symlink(&f("/etc/os-release"), "../var/run/os-release")
            .dir(&f("/var/run"))
            .dir(&f("/.snap"));
    }

    /// The rescue system's own words: its / on da0, the system's disks
    /// NAMES beside it, MOUNTS in the tree.
    fn stick(names: &[&str], mounts: &str) -> FakeRunner {
        let mut geom = "0 DISK da0 4194304 512 hd 255 sc 63\n1 PART da0s2 1 512 i 2 o 1 ty freebsd xs MBR xt 165\n2 PART da0s2a 1 512 i 1 o 8192 ty freebsd-ufs xs BSD xt 7\n3 LABEL ufs/BACKOTTER-bcb1496d 1 512 i 0 o 0\n".to_string();
        let mut r = FakeRunner::default().with("diskinfo -v da0", &diskinfo("da0", "STICK"));
        for (i, n) in names.iter().enumerate() {
            geom += &format!(
                "0 DISK {n} 4194304 512 hd 16 sc 63\n1 PART {n}p1 1 512 i 1 o 1 ty freebsd-ufs xs GPT\n1 PART {n}p2 1 512 i 2 o 1 ty freebsd-swap xs GPT\n"
            );
            r = r
                .with(&format!("diskinfo -v {n}"), &diskinfo(n, &format!("S{i}")))
                .with(
                    &format!("diskinfo /dev/{n}p2"),
                    &format!("/dev/{n}p2\t512\t1048576\t2048\t0\t0\n"),
                )
                .with(
                    &format!("dumpfs -m /dev/{n}p1"),
                    &format!("newfs -O 2 -U /dev/{n}p1 \n"),
                )
                .with_stderr(
                    &format!("tunefs -p /dev/{n}p1"),
                    "tunefs: POSIX.1e ACLs: (-a)                                disabled\n",
                );
        }
        r.with("sysctl -n kern.disks", &format!("da0 {}", names.join(" ")))
            .with("sysctl -n kern.geom.conftxt", &geom)
            .with("sysctl -n machdep.bootmethod", "UEFI\n")
            .with("sysctl -n kern.hostname", "backotter\n")
            .with("uname -r", "15.1-STICK\n")
            .with("swapctl -l", "Device:       1024-blocks     Used:\n/dev/da0s9 1 0\n")
            .with("mount -p", &format!("/dev/ufs/BACKOTTER-bcb1496d\t/\tufs\tro,noatime\t1 1\ndevfs\t/dev\tdevfs\trw\t0 0\ntmpfs\t/mnt\ttmpfs\trw\t0 0\n{mounts}"))
    }

    const SWAP_T: &str = "516e7cb5-6ecf-11d6-8ff8-00022d09712b";

    /// A disk with a UFS (p1) and swap (p2).
    fn disk(n: u32) -> Vec<u8> {
        let mut img = gpt_disk(n, &[(UFS_T, 40, 4095), (SWAP_T, 4096, 6143)]);
        put_ufs(&mut img, 40);
        img
    }

    fn offline(t: &Tree, r: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(r), true).with_tree(AT)
    }

    fn dump(sys: &Sys, only: &[&str]) -> Result<Value, String> {
        let only: Vec<String> = only.iter().map(ToString::to_string).collect();
        super::super::dump(sys, Family::FreeBsd, "2026-12-27T00:00:00Z", &only)
    }

    /// The same UFS system described by itself and from a rescue stick: the
    /// same dump, but for devfs, the order of evidence and the like.
    #[test]
    fn a_ufs_system_from_outside_is_as_from_itself() {
        let t = Tree::new("tree-ufs");
        let fstab = "/dev/vtbd0p1\t/\tufs\trw\t1\t1\n/dev/vtbd0p2\tnone\tswap\tsw\t0\t0\n/dev/cd0\t/cdrom\tcd9660\tro,noauto\t0\t0\n";
        system(&t, "", fstab);
        system(&t, AT, fstab);
        t.file(
            "/var/run/os-release",
            "ID=freebsd\nVERSION_ID=\"15.1\"\nPRETTY_NAME=\"FreeBSD 15.1-RELEASE-p8\"\n",
        );
        t.file("/dev/vtbd0", disk(0))
            .file("/dev/da0", vec![0u8; 4 << 20]);
        let r = stick(
            &["vtbd0"],
            "/dev/vtbd0p1\t/mnt/bko-src\tufs\tro,noatime\t1 1\n",
        );
        let off = offline(&t, r);
        let off_v = dump(&off, &[]).unwrap();
        let live = FakeRunner::default()
            .with("sysctl -n kern.disks", "vtbd0")
            .with("diskinfo -v vtbd0", &diskinfo("vtbd0", "S0"))
            .with("dumpfs -m /dev/vtbd0p1", "newfs -O 2 -U /dev/vtbd0p1 \n")
            .with_stderr(
                "tunefs -p /dev/vtbd0p1",
                "tunefs: POSIX.1e ACLs: (-a)                                disabled\n",
            )
            .with("sysctl -n machdep.bootmethod", "BIOS\n")
            .with("sysctl -n kern.hostname", "fbsd15\n")
            .with("sysctl -n kern.bootfile", "/boot/kernel/kernel\n")
            .with("uname -s", "FreeBSD\n")
            .with("uname -r", "15.1-RELEASE-p8\n")
            .with(
                "uname -v",
                "FreeBSD 15.1-RELEASE-p8 releng/15.1-n283714-3eb35a58c777 GENERIC\n",
            )
            .with(
                "swapctl -l",
                "Device:       1024-blocks     Used:\n/dev/vtbd0p2    1024         0\n",
            )
            .with("mount -p", "/dev/vtbd0p1\t/\tufs\trw\t1 1\n");
        let live = Sys::new(t.root(), Box::new(live), true);
        let mut live_v = dump(&live, &[]).unwrap();
        // The disk has no boot code and no EFI partition: the stick's word.
        assert_eq!(off_v.str_at(&["firmware", "mode"]), Some("uefi"));
        let mut off_v = off_v;
        for v in [&mut live_v, &mut off_v] {
            v.at_mut(&["firmware"]).unwrap().put("mode", "x");
            let loader = v.at_mut(&["boot", "loader"]).unwrap();
            loader.put("firmware", "x");
            loader.put("evidence", "x");
        }
        // (The tree's kernel is an amd64 one, whatever runs this test.)
        assert_eq!(off_v.str_at(&["os", "architecture"]), Some("x86_64"));
        live_v
            .at_mut(&["os"])
            .unwrap()
            .put("architecture", "x86_64");
        assert_eq!(off_v.pretty(), live_v.pretty());
        assert_eq!(off_v.str_at(&["host", "hostname"]), Some("fbsd15"));
        let swap = &off_v.arr_at(&["storage", "swaps"])[0];
        assert_eq!(
            (swap.get_str("device"), swap.get_u64("size_bytes")),
            (Some("vtbd0p2"), Some(1 << 20))
        );
        assert!(
            off.warnings().iter().all(|w| !w.contains("kernel")),
            "{:?}",
            off.warnings()
        );
    }

    /// The stick's disk is never the system's, and one that can't be told
    /// from the others ends the dump.
    #[test]
    fn the_stick_is_left_out() {
        let t = Tree::new("tree-stick");
        system(&t, AT, "/dev/vtbd0p1 / ufs rw 1 1\n");
        t.file("/dev/vtbd0", disk(0))
            .file("/dev/da0", vec![0u8; 4 << 20]);
        let tree = "/dev/vtbd0p1\t/mnt/bko-src\tufs\tro\t1 1\n";
        let names = |v: &Value| -> Vec<String> {
            v.arr_at(&["storage", "disks"])
                .iter()
                .map(|d| d.get_str("name").unwrap().to_string())
                .collect()
        };
        let sys = offline(&t, stick(&["vtbd0"], tree));
        assert_eq!(names(&dump(&sys, &[]).unwrap()), ["vtbd0"]);
        assert_eq!(names(&dump(&sys, &["da0", "vtbd0"]).unwrap()), ["vtbd0"]);
        let e = choose_disks(&sys, &["da0".to_string()], &[]).unwrap_err();
        assert!(
            e.contains("the one this rescue system runs from (da0)"),
            "{e}"
        );
        // --exclude-disk of a disk the system in the tree needs.
        let e = choose_disks(&sys, &[], &["vtbd0".to_string()]).unwrap_err();
        assert!(e.contains("/ is mounted from vtbd0p1"), "{e}");
        let mut r = stick(&["vtbd0"], tree);
        r.answers.remove("sysctl -n kern.geom.conftxt");
        let e = dump(&offline(&t, r), &[]).unwrap_err();
        assert!(
            e.starts_with("it can't be told which disk this rescue system runs from"),
            "{e}"
        );
        // Nothing in the tree.
        let e = dump(&offline(&t, stick(&["vtbd0"], "")), &[]).unwrap_err();
        assert_eq!(e, "no installed system is mounted at /mnt/bko-src");
    }

    /// fstab lines that can't be told for sure from the stick are refused by
    /// name; those the running system starts without aren't.
    #[test]
    fn fstab_lines_are_told_for_sure_or_refused() {
        // The system's disks here (NAMES), what the tree has mounted, fstab.
        let run = |names: &[&str], mounts: &str, fstab: &str| {
            let t = Tree::new("tree-fstab");
            system(&t, AT, fstab);
            t.file("/dev/da0", vec![0u8; 4 << 20]);
            for (i, n) in names.iter().enumerate() {
                t.file(&format!("/dev/{n}"), disk(i as u32));
            }
            let sys = offline(&t, stick(names, mounts));
            dump(&sys, &[]).map(|v| {
                v.arr_at(&["storage", "fstab"])
                    .iter()
                    .map(|e| e.get_str("resolves_to").unwrap_or("-").to_string())
                    .collect::<Vec<_>>()
            })
        };
        let root = |d: &str| format!("/dev/{d}p1\t/mnt/bko-src\tufs\tro\t1 1\n");
        let err = |r: Result<Vec<String>, String>, want: &str| {
            let e = r.unwrap_err();
            assert!(e.contains(want), "{e}");
        };
        // The system's da0 is da1 beside the stick: its / is another name.
        err(
            run(
                &["da1"],
                &root("da1"),
                "/dev/da0p1 / ufs rw 1 1\n/dev/da0p2 none swap sw 0 0\n",
            ),
            "/dev/da0p1 (/): no disk here has that device; /dev/da0p2 (swap): no disk here has that device.  A disk's name",
        );
        // / by a label, swap by a name that may have moved.
        let label = "/dev/gptid/bc000000-0000-4000-8000-000000000001 / ufs rw 1 1\n";
        err(
            run(
                &["da1"],
                &root("da1"),
                &format!("{label}/dev/da1p2 none swap sw 0 0\n"),
            ),
            "/dev/da1p2 (swap): the disk may have another name when this system runs by itself, and nothing on it says which.",
        );
        // / by the same name says that da1 is da1; an ada disk doesn't move.
        assert_eq!(
            run(
                &["da1"],
                &root("da1"),
                "/dev/da1p1 / ufs rw 1 1\n/dev/da1p2 none swap sw 0 0\n"
            ),
            Ok(vec!["da1p1".into(), "da1p2".into()])
        );
        assert_eq!(
            run(
                &["ada0"],
                &root("ada0"),
                &format!("{label}/dev/ada0p2 none swap sw 0 0\n")
            ),
            Ok(vec!["ada0p1".into(), "ada0p2".into()])
        );
        // Another disk's /data, one that isn't here, and one not mounted.
        let two = format!(
            "{}/dev/ada0p1\t/mnt/bko-src/data\tufs\tro\t2 2\n",
            root("ada0")
        );
        err(
            run(
                &["ada0", "ada1"],
                &two,
                "/dev/ada0p1 / ufs rw 1 1\n/dev/ada1p1 /data ufs rw 2 2\n",
            ),
            "/dev/ada1p1 (/data): what is mounted at /mnt/bko-src/data is /dev/ada0p1.",
        );
        err(
            run(
                &["ada0"],
                &root("ada0"),
                "/dev/ada0p1 / ufs rw 1 1\n/dev/ufs/DATA /data ufs rw 2 2\n",
            ),
            "/dev/ufs/DATA (/data): no disk here has that device.",
        );
        err(
            run(
                &["ada0", "ada1"],
                &root("ada0"),
                "/dev/ada0p1 / ufs rw 1 1\n/dev/ada1p1 /data ufs rw 2 2\n",
            ),
            "/dev/ada1p1 (/data): nothing is mounted at /mnt/bko-src/data.",
        );
        err(
            run(
                &["ada0"],
                &root("ada0"),
                "/dev/ada0p1 / ufs rw 1 1\ntank/x /x zfs rw 0 0\n",
            ),
            "tank/x (/x) isn't mounted at /mnt/bko-src/x",
        );
        // noauto, a CD, a share, memory: as the running system has them.
        assert_eq!(
            run(
                &["ada0"],
                &root("ada0"),
                "/dev/ada0p1 / ufs rw 1 1\n/dev/cd0 /cdrom cd9660 ro,noauto 0 0\n/dev/da0s1 /usb msdosfs rw,noauto 0 0\nnas:/x /nas nfs rw 0 0\nproc /proc procfs rw 0 0\nmd99 none swap sw,file=/usr/swap0,late 0 0\n"
            ),
            Ok(["ada0p1", "-", "-", "-", "-", "-"]
                .map(String::from)
                .to_vec())
        );
        // GELI isn't described from outside yet.
        err(
            run(
                &["ada0"],
                &root("ada0"),
                "/dev/ada0p1 / ufs rw 1 1\n/dev/ada0p2.eli none swap sw 0 0\n",
            ),
            "/dev/ada0p2.eli is encrypted (GELI)",
        );
    }

    #[test]
    fn os_release_is_made_as_the_system_makes_it() {
        let ask = |edit: &dyn Fn(&Tree)| {
            let t = Tree::new("tree-osrel");
            system(&t, AT, "");
            // The stick's own must never be read.
            t.file("/var/run/os-release", "ID=stick\n")
                .file("/etc/os-release", "ID=stick\n");
            edit(&t);
            os_release(&offline(
                &t,
                FakeRunner::default().with("uname -s", "Stick"),
            ))
        };
        let of = |r: Result<OsRelease, String>| {
            let o = r.unwrap();
            ["ID", "VERSION_ID", "PRETTY_NAME"]
                .map(|k| o.get(k).unwrap_or("?").to_string())
                .join("|")
        };
        assert_eq!(of(ask(&|_| {})), "freebsd|15.1|FreeBSD 15.1-RELEASE-p8");
        // An old one under a /var/run in memory doesn't count.
        let p = |f: &str| format!("{AT}{f}");
        assert_eq!(
            of(ask(&|t| {
                t.file(
                    &p("/var/run/os-release"),
                    "ID=freebsd\nVERSION_ID=\"13.2\"\n",
                );
            })),
            "freebsd|15.1|FreeBSD 15.1-RELEASE-p8"
        );
        let ghost = RC_OS_RELEASE
            .replace("freebsd-version -u", "ghostbsd-version -v")
            .replace("NAME=FreeBSD", "NAME=\"GhostBSD\"")
            .replace("\nID=freebsd", "\nID=\"ghostbsd\"")
            .replace("\t\tID=freebsd", "\t\tID=\"ghostbsd\"")
            .replace("FreeBSD $_version", "GhostBSD $_version");
        assert_eq!(
            of(ask(&|t| {
                t.file(&p("/etc/rc.d/os-release"), &ghost)
                    .file(&p("/etc/version"), "26.3.R15.1p7\n");
            })),
            "ghostbsd|26.3.|GhostBSD 26.3.R15.1p7"
        );
        // A script bko-holt doesn't know: the file there is; else refused.
        let odd = RC_OS_RELEASE.replace("freebsd-version -u", "somebsd-version");
        assert_eq!(
            of(ask(&|t| {
                t.file(&p("/etc/rc.d/os-release"), &odd)
                    .file(&p("/var/run/os-release"), "ID=somebsd\n");
            })),
            "somebsd|?|?"
        );
        let e = ask(&|t| {
            t.file(&p("/etc/rc.d/os-release"), &odd);
        });
        assert_eq!(
            e.unwrap_err(),
            "it can't be told which system is mounted at /mnt/bko-src: it has no os-release, and /etc/rc.d/os-release, which makes it, isn't one that bko-holt knows"
        );
    }

    #[test]
    fn a_kernel_says_its_version() {
        assert_eq!(
            version_in(KERNEL).as_deref(),
            Some("FreeBSD 15.1-RELEASE-p8 releng/15.1-n283714-3eb35a58c777 GENERIC\n")
        );
        assert_eq!(version_in(b"@(#)FreeBSD 15.1"), None);
        assert_eq!(version_in(b"@(#)"), None);
        let t = Tree::new("tree-kernel");
        system(&t, AT, "");
        t.file(&format!("{AT}/boot/loader.conf"), "kernel=\"mine\"\n")
            .file(
                &format!("{AT}/boot/mine/kernel"),
                b"@(#)FreeBSD 15.1-RELEASE #3 abc: Fri Dec  4 2026\n\troot@host:/usr/obj\n\0",
            );
        let sys = offline(&t, FakeRunner::default());
        assert_eq!(kernel_file(&sys).as_deref(), Some("/boot/mine/kernel"));
        assert_eq!(
            uname(&sys).map(Option::unwrap),
            [
                "FreeBSD",
                "15.1-RELEASE",
                "FreeBSD 15.1-RELEASE #3 abc: Fri Dec  4 2026  root@host:/usr/obj"
            ]
        );
        // None there: nulls and a warning, never the stick's.
        t.file(&format!("{AT}/boot/loader.conf"), "kernel=\"gone\"\n");
        assert_eq!(uname(&sys), [None, None, None]);
        assert_eq!(sys.warnings().len(), 1);
    }

    #[test]
    fn a_file_under_the_tree_is_the_trees_own() {
        let t = Tree::new("tree-links");
        let f = |p: &str| format!("{AT}{p}");
        t.file("/etc/rc.conf", "stick")
            .file(&f("/etc/rc.conf"), "pc")
            .file("/dev/da0", "stick's da0");
        t.symlink(&f("/etc/abs"), "/etc/rc.conf")
            .symlink(&f("/etc/up"), "../../../../../../etc/rc.conf")
            .symlink(&f("/conf"), "/etc")
            .symlink(&f("/etc/loop"), "loop");
        let sys = offline(&t, FakeRunner::default());
        for p in [
            "/etc/rc.conf",
            "/etc/abs",
            "/etc/up",
            "/conf/abs",
            "/conf/../etc/./rc.conf",
        ] {
            assert_eq!(sys.read(p).as_deref(), Some("pc"), "{p}");
        }
        assert_eq!(sys.read("/etc/loop"), None);
        assert_eq!(sys.readlink("/etc/abs").as_deref(), Some("/etc/rc.conf"));
        assert_eq!(sys.readlink("/conf/abs").as_deref(), Some("/etc/rc.conf"));
        assert!(sys.exists("/etc/loop") && !sys.exists("/etc/none"));
        assert_eq!(sys.read("/dev/da0").as_deref(), Some("stick's da0"));
        assert_eq!((sys.tree(), sys.offline_source()), (Some(AT), true));
        let here = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(
            (here.tree(), here.read("/etc/rc.conf").as_deref()),
            (None, Some("stick"))
        );
    }

    #[test]
    fn mount_options_are_the_systems_own() {
        for (own, here, want) in [
            ("rw", "ro,noatime", "rw"),
            ("", "ro,noatime,acls", "rw,acls"),
            ("rw,noatime,nosuid", "ro,noatime", "rw,nosuid,noatime"),
            ("ro", "ro,noatime,nfsv4acls", "ro,nfsv4acls"),
            ("rw,noauto,failok", "ro,nosuid", "rw"),
        ] {
            assert_eq!(options(own, here), want, "{own} {here}");
        }
        assert_eq!(inside("/mnt/bko-src/usr", AT).as_deref(), Some("/usr"));
        assert_eq!(inside(AT, AT).as_deref(), Some("/"));
        assert_eq!(inside("/mnt/bko-src2", AT), None);
    }

    /// What the opener's import and mounts changed of ZFS is put back.
    #[test]
    fn zfs_settings_of_the_opener_are_put_back() {
        let zfs = |alt: &str| {
            crate::json::parse(&format!(
                r#"{{"tools": {{"imported_pools": [{{"name": "zroot", "properties": {{"altroot": "{alt}", "readonly": "on", "cachefile": "none", "ashift": "0"}},
                   "local_properties": {{"altroot": "{alt}", "cachefile": "none", "bootfs": "zroot/ROOT/default"}}}}],
                   "datasets": [
                     {{"name": "zroot", "atime": "off", "properties": {{"atime": {{"value": "off", "source": "local"}}}}}},
                     {{"name": "zroot/ro1", "atime": "off", "properties": {{"readonly": {{"value": "on", "source": "local"}}}}}},
                     {{"name": "zroot/ro1/rw", "atime": "off", "properties": {{}}}},
                     {{"name": "zroot/ro1/keeps", "atime": "off", "properties": {{}}}},
                     {{"name": "zroot/mail", "atime": "off", "properties": {{}}}}]}}}}"#
            ))
            .unwrap()
        };
        let mount = |d: &str| {
            Obj::new()
                .set("source", d)
                .set("fstype", "zfs")
                .set("options", "ro,noatime,nfsv4acls")
                .build()
        };
        let said = "zroot\treadonly\ton\nzroot/ro1/rw\treadonly\ton\nzroot/mail\treadonly\ton\nzroot/mail\tatime\toff\n";
        let cmd = "zfs get -H -t filesystem -s temporary -o name,property,value all";
        let t = Tree::new("tree-zfs");
        let r = FakeRunner::default().with(cmd, said).with("mount -p", "");
        let sys = offline(&t, r);
        let mut v = zfs(AT);
        let names = [
            "zroot",
            "zroot/ro1",
            "zroot/ro1/rw",
            "zroot/ro1/keeps",
            "zroot/mail",
        ];
        let mut m: Vec<Value> = names.iter().map(|d| mount(d)).collect();
        zfs_as_running(&sys, &mut v, &mut m).unwrap();
        let opts: Vec<&str> = m.iter().map(|m| m.get_str("options").unwrap()).collect();
        assert_eq!(
            opts,
            [
                "rw,noatime,nfsv4acls",
                "ro,noatime,nfsv4acls",
                "rw,noatime,nfsv4acls",
                "ro,noatime,nfsv4acls",
                "rw,nfsv4acls"
            ]
        );
        let ds = |i: &str, k: &[&str]| {
            v.at(&[&["tools", "datasets", i], k].concat())
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(
            ds("2", &["properties", "readonly", "value"]).as_deref(),
            Some("off")
        );
        assert_eq!(ds("0", &["properties", "readonly", "value"]), None);
        assert_eq!(
            ds("4", &["properties", "atime", "value"]).as_deref(),
            Some("on")
        );
        assert_eq!(ds("4", &["atime"]).as_deref(), Some("on"));
        let pool = v.at(&["tools", "imported_pools", "0"]).unwrap();
        assert_eq!(
            pool.compact(),
            r#"{"name":"zroot","properties":{"altroot":"-","readonly":"off","cachefile":"-","ashift":"0"},"local_properties":{"bootfs":"zroot/ROOT/default"}}"#
        );
        // A pool imported for something else, and zfs without an answer.
        let e = zfs_as_running(&sys, &mut zfs("-"), &mut Vec::new()).unwrap_err();
        assert!(
            e.starts_with(
                "the ZFS pool zroot is imported, but not for the system mounted at /mnt/bko-src"
            ),
            "{e}"
        );
        let mute = offline(&t, FakeRunner::default());
        assert!(zfs_as_running(&mute, &mut zfs(AT), &mut Vec::new()).is_err());
    }

    #[test]
    fn how_the_system_starts() {
        let t = Tree::new("tree-fw");
        t.dir(&format!("{AT}/var/run"));
        let sys = offline(&t, FakeRunner::default());
        let d = |parts: &[(&str, u64, u64)]| {
            let raw = RawDisk {
                name: "ada0".into(),
                path: "/dev/ada0".into(),
                size: 4 << 20,
                sector: 512,
                model: None,
                serial: None,
            };
            let src = crate::bytes::MemSource(gpt_disk(0, parts));
            let (_, f) = super::super::read_disk(&src, &raw, &|n, _| format!("ada0p{n}"));
            [(raw, f, Vec::new())]
        };
        let esp = (crate::parttable::ESP, 40, 100);
        let boot = (super::super::freebsd::FREEBSD_BOOT, 101, 200);
        let block = |k: &str| vec![Obj::new().set("partition", "ada0p2").set("kind", k).build()];
        let kept = ["ada0".to_string()];
        let ask = |stick: &str, efi: Option<&str>, parts: &[(&str, u64, u64)], b: &[Value]| {
            firmware(&sys, Some(stick), efi, &d(parts), &kept, b).map(|(m, _)| m)
        };
        let nvram = "+Boot0001* FreeBSD HD(1,GPT,BC000000-0000-4000-8000-000000000001,0x28,0x3d)/File(\\efi\\freebsd\\loader.efi)\n";
        assert_eq!(ask("uefi", None, &[boot], &block("gptboot")), Some("bios"));
        assert_eq!(ask("bios", None, &[esp], &[]), Some("uefi"));
        assert_eq!(
            ask("bios", None, &[esp, boot], &block("empty")),
            Some("uefi")
        );
        // Both kinds (bsdinstall's "GPT (BIOS+UEFI)"): NVRAM, else its last
        // start, else the stick's.
        let both = [esp, boot];
        assert_eq!(
            ask("uefi", Some(nvram), &both, &block("gptboot")),
            Some("uefi")
        );
        assert_eq!(ask("bios", None, &both, &block("gptboot")), Some("bios"));
        assert_eq!(ask("?", None, &both, &block("gptboot")), None);
        t.file(
            &format!("{AT}/var/run/dmesg.boot"),
            "VT(efifb): resolution 1024x768\n",
        );
        assert_eq!(ask("bios", None, &both, &block("gptboot")), Some("uefi"));
        t.file(&format!("{AT}/var/run/dmesg.boot"), "VT(vga): text 80x25\n");
        assert_eq!(ask("uefi", None, &both, &block("gptboot")), Some("bios"));
        // This start's own words go; the tree's mount point as the system's.
        assert_eq!(
            efibootmgr(
                &sys,
                &format!(
                    "Boot to FW : false\nBootCurrent: 0003\nBootOrder  : 0001\n{nvram}    ada0p1:/efi/freebsd/loader.efi {AT}/boot/efi//efi/freebsd/loader.efi\n"
                ),
                &d(&both),
                &kept
            ),
            format!(
                "Boot to FW : false\nBootOrder  : 0001\n{}    ada0p1:/efi/freebsd/loader.efi /boot/efi//efi/freebsd/loader.efi\n",
                nvram.replacen('+', " ", 1)
            )
        );
    }

    #[test]
    fn swap_is_what_fstab_turns_on() {
        let t = Tree::new("tree-swap");
        system(
            &t,
            AT,
            "/dev/label/swap0 none swap sw 0 0\n/dev/ada0p9 none swap sw,noauto 0 0\nmd99 none swap sw,file=/usr/swap0,late 0 0\n",
        );
        t.file(&format!("{AT}/usr/swap0"), vec![0u8; 10000]);
        let r = FakeRunner::default().with(
            "diskinfo /dev/label/swap0",
            "/dev/label/swap0\t512\t2147483136\t4194303\t0\t0\n",
        );
        assert_eq!(
            swapctl(&offline(&t, r)),
            "Device:       1024-blocks     Used:\n/dev/label/swap0 2097148 0\n/dev/md99 8 0\n"
        );
    }

    #[test]
    fn the_directory_is_checked() {
        let t = Tree::new("tree-dir");
        let real = std::fs::canonicalize(t.root()).unwrap();
        t.dir("/src").symlink("/link", "src");
        let p = |s: &str| format!("{}{s}", real.display());
        assert_eq!(check_dir(&p("/src")), Ok(()));
        for bad in [p("/none"), p("/link"), p("/src/"), "/".into()] {
            assert!(check_dir(&bad).is_err(), "{bad}");
        }
        if Family::current() != Some(Family::FreeBsd) {
            assert_eq!(
                host(&p("/src")).err(),
                Some((3, "--altroot works on FreeBSD only".into()))
            );
        }
    }

    /// `run` of a UFS system on the disks NAMES (images IMGS): its fstab's
    /// devices, or why it isn't described.
    fn devices(sys: &Sys, only: &[&str]) -> Result<Vec<String>, String> {
        dump(sys, only).map(|v| {
            v.arr_at(&["storage", "fstab"])
                .iter()
                .map(|e| e.get_str("resolves_to").unwrap_or("-").to_string())
                .collect()
        })
    }

    fn refused<T: std::fmt::Debug>(r: Result<T, String>, want: &str) {
        let e = r.unwrap_err();
        assert!(e.contains(want), "{e}");
    }

    /// A disk whose partitions are UFS (p1) and swap (p2), named NAMES.
    fn labelled_disk(n: u32, names: [&str; 2]) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let g = |i: u32| format!("bd000000-0000-4000-8000-{n:08x}{i:04x}");
        let (d, a, b) = (g(0), g(1), g(2));
        let mut img = vec![0u8; 4 << 20];
        let parts = vec![
            (UFS_T, a.as_str(), 40, 4095, 0, names[0]),
            (SWAP_T, b.as_str(), 4096, 6143, 0, names[1]),
        ];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: &d,
                parts,
            },
        );
        put_ufs(&mut img, 40);
        img
    }

    const POOL: [&str; 9] = [
        "zroot none on",
        "zroot/ROOT none on",
        "zroot/ROOT/default / noauto",
        "zroot/ROOT/default/opt /opt noauto",
        "zroot/ROOT/old / noauto",
        "zroot/ROOT/old/srv /srv on",
        "zroot/home /home on",
        "zroot/look /look noauto",
        "zroot/var /var off",
    ];

    /// Which datasets of POOL (name, mountpoint, canmount; "readonly" if it
    /// is) the dump has as
    /// mounted, and its mounts' targets, when `mount -p` says MOUNTED
    /// ("dataset place").
    fn mounted(
        t: &Tree,
        pool: &[&str],
        mounted: &[&str],
    ) -> (Result<(String, Vec<String>), String>, Vec<String>) {
        let words = |l: &str| l.split(' ').map(str::to_string).collect::<Vec<_>>();
        let (mut table, mut list) = (String::new(), Vec::new());
        for m in mounted {
            let w = words(m);
            table += &format!("{}\t{}\tzfs\tro\t0 0\n", w[0], w[1]);
            if let Some(p) = inside(&w[1], AT) {
                let o = Obj::new().set("source", w[0].as_str()).set("target", p);
                list.push(o.set("fstype", "zfs").set("options", "ro").build());
            }
        }
        let sets: Vec<Value> = pool
            .iter()
            .map(|l| {
                let w = words(l);
                let mut own = Obj::new();
                if w.get(3).is_some_and(|p| p == "readonly") {
                    own.put("readonly", Obj::new().set("value", "on").build());
                }
                let on = mounted.iter().any(|m| words(m)[0] == w[0]);
                Obj::new()
                    .set("name", w[0].as_str())
                    .set("type", "filesystem")
                    .set("mountpoint", w[1].as_str())
                    .set("canmount", w[2].as_str())
                    .set("mounted", if on { "yes" } else { "no" })
                    .set("properties", own.build())
                    .build()
            })
            .collect();
        let mut zfs = crate::json::parse(&format!(
            r#"{{"tools": {{"imported_pools": [{{"name": "zroot", "properties": {{"altroot": "{AT}"}}}}]}}}}"#
        ))
        .unwrap();
        zfs.at_mut(&["tools"])
            .unwrap()
            .put("datasets", Value::Arr(sets));
        let cmd = "zfs get -H -t filesystem -s temporary -o name,property,value all";
        let sys = offline(
            t,
            FakeRunner::default().with(cmd, "").with("mount -p", &table),
        );
        let done = zfs_as_running(&sys, &mut zfs, &mut list).map(|()| {
            let on = zfs.arr_at(&["tools", "datasets"]).iter();
            let on = on.filter(|d| d.get_str("mounted") == Some("yes"));
            let names: Vec<&str> = on.filter_map(|d| d.get_str("name")).collect();
            let at = list.iter().filter_map(|m| m.get_str("target"));
            (names.join(" "), at.map(str::to_string).collect())
        });
        (done, sys.warnings())
    }

    /// Finding 1: a dataset the system mounts at its start is mounted in the
    /// tree, or the dump ends, naming it; any other is as in a live dump.
    #[test]
    fn datasets_the_system_mounts_are_mounted_or_named() {
        let t = Tree::new("tree-datasets");
        system(&t, AT, "zroot/leg /leg zfs rw 0 0\n");
        let rc = format!("{AT}/etc/rc.conf");
        t.file(&rc, "zfs_enable=\"YES\"\n");
        let at = |l: &str| {
            let (d, p) = l.split_once(' ').unwrap();
            format!("{d} {AT}{}", p.trim_end_matches('/'))
        };
        let (root, opt, home) = (
            at("zroot/ROOT/default /"),
            at("zroot/ROOT/default/opt /opt"),
            at("zroot/home /home"),
        );
        let all = [root.as_str(), &opt, &home];
        let want = "zroot/ROOT/default zroot/ROOT/default/opt zroot/home";
        let (done, warned) = mounted(&t, &POOL, &all);
        let (names, at_) = done.unwrap();
        assert_eq!(names, want);
        assert_eq!(at_, ["/", "/opt", "/home"]);
        // The other boot environment's /srv is told of.
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].contains("zroot/ROOT/old/srv"), "{warned:?}");
        // One not mounted, one elsewhere, one outside the tree.
        refused(
            mounted(&t, &POOL, &[&root, &opt]).0,
            "aren't mounted for this dump: zroot/home isn't mounted at /mnt/bko-src/home",
        );
        refused(
            mounted(&t, &POOL, &[&root, &home]).0,
            "zroot/ROOT/default/opt isn't mounted at /mnt/bko-src/opt",
        );
        refused(
            mounted(&t, &POOL, &[&root, &opt, "zroot/home /home"]).0,
            "zroot/home isn't mounted at /mnt/bko-src/home (but at /home)",
        );
        // One that only the opener looks into stays "not mounted".
        let look = at("zroot/look /look");
        for l in [look.as_str(), "zroot/look /mnt/look"] {
            let (names, at_) = mounted(&t, &POOL, &[&root, &opt, &home, l]).0.unwrap();
            assert_eq!(names, want);
            assert_eq!(at_, ["/", "/opt", "/home"]);
        }
        // One that the system can't mount either: no such directory, in a
        // dataset that is read-only itself.  A directory it would make is
        // told of.
        let ro = at("zroot/ro /ro");
        let with = |sub: &'static str| [&POOL[..], &["zroot/ro /ro on readonly", sub]].concat();
        let (done, _) = mounted(
            &t,
            &with("zroot/ro/in /ro/in on"),
            &[&root, &opt, &home, &ro],
        );
        assert_eq!(done.unwrap().0, format!("{want} zroot/ro"));
        refused(
            mounted(
                &t,
                &with("zroot/in /home/in on"),
                &[&root, &opt, &home, &ro],
            )
            .0,
            "zroot/in isn't mounted at /mnt/bko-src/home/in (the system has no such directory yet",
        );
        // Without zfs_enable the system mounts none by itself.
        t.file(&rc, "zfs_enable=\"NO\"\n");
        assert_eq!(
            mounted(&t, &POOL, &[&root]).0.unwrap().0,
            "zroot/ROOT/default"
        );
        // A link in the tree on the way: /home -> usr/home.
        t.file(&rc, "zfs_enable=\"YES\"\n")
            .dir(&format!("{AT}/usr/home"))
            .symlink(&format!("{AT}/home"), "usr/home");
        let real = at("zroot/home /usr/home");
        assert_eq!(mounted(&t, &POOL, &[&root, &opt, &real]).0.unwrap().0, want);
    }

    /// Finding 2: a device bko-holt can't resolve is refused, also when the
    /// tree has it mounted by that name.
    #[test]
    fn a_device_that_cant_be_resolved_is_refused() {
        let t = Tree::new("tree-diskid");
        let id = "/dev/diskid/DISK-S0p1";
        let mounts = format!("{id}\t{AT}\tufs\tro\t1 1\n");
        system(&t, AT, &format!("{id} / ufs rw 1 1\n"));
        t.file("/dev/ada0", disk(0)).file(id, "");
        refused(
            devices(&offline(&t, stick(&["ada0"], &mounts)), &[]),
            "/dev/diskid/DISK-S0p1 (/): bko-holt can't tell which partition that is",
        );
        // A spare line doesn't end the dump.
        t.file(
            &format!("{AT}/etc/fstab"),
            &format!("/dev/ada0p1 / ufs rw 1 1\n{id} /x ufs rw,noauto 0 0\n"),
        );
        let mounts = format!("/dev/ada0p1\t{AT}\tufs\tro\t1 1\n");
        assert_eq!(
            devices(&offline(&t, stick(&["ada0"], &mounts)), &[]),
            Ok(vec!["ada0p1".into(), "-".into()])
        );
    }

    /// Finding 3: a label that two disks have, or that only a disk left out
    /// has, or that GEOM has elsewhere, is refused.
    #[test]
    fn a_label_names_one_partition_of_the_dump() {
        let t = Tree::new("tree-label");
        system(
            &t,
            AT,
            "/dev/gpt/root0 / ufs rw 1 1\n/dev/gpt/swap0 none swap sw 0 0\n",
        );
        let mounts = format!("/dev/gpt/root0\t{AT}\tufs\tro\t1 1\n");
        let two = |a: [&str; 2], b: [&str; 2]| {
            t.file("/dev/ada0", labelled_disk(0, a))
                .file("/dev/ada1", labelled_disk(1, b));
        };
        let r = || {
            stick(&["ada0", "ada1"], &mounts).with(
                "diskinfo /dev/gpt/swap0",
                "/dev/gpt/swap0\t512\t1048576\t2048\t0\t0\n",
            )
        };
        two(["root0", "swap0"], ["data", "swap1"]);
        assert_eq!(
            devices(&offline(&t, r()), &[]),
            Ok(vec!["ada0p1".into(), "ada0p2".into()])
        );
        two(["root0", "swap0"], ["data", "swap0"]);
        for only in [&[][..], &["ada0"][..]] {
            refused(
                devices(&offline(&t, r()), only),
                "/dev/gpt/swap0 (swap): ada0p2 and ada1p2 have that name",
            );
        }
        two(["root0", "swap1"], ["data", "swap0"]);
        refused(
            devices(&offline(&t, r()), &["ada0"]),
            "/dev/gpt/swap0 (swap): it is on ada1, a disk that isn't in this dump",
        );
        // GEOM has it on another partition than its own table says.
        two(["root0", "swap0"], ["data", "swap1"]);
        let cmd = "sysctl -n kern.geom.conftxt";
        let mut odd = r();
        let geom = odd.answers[cmd].clone() + "2 LABEL gpt/swap0 1 512 i 0 o 0\n";
        odd = odd.with(cmd, &geom);
        refused(
            devices(&offline(&t, odd), &[]),
            "/dev/gpt/swap0 (swap): ada0p2 has that label, but GEOM has it on ada1p2",
        );
    }

    /// Finding 4: failok excuses a device that isn't here, not one that is
    /// and isn't mounted.
    #[test]
    fn failok_excuses_a_missing_device_only() {
        let t = Tree::new("tree-failok");
        let mounts = format!("/dev/ada0p1\t{AT}\tufs\tro\t1 1\n");
        t.file("/dev/ada0", disk(0)).file("/dev/ada1", disk(1));
        let ask = |line: &str| {
            system(&t, AT, &format!("/dev/ada0p1 / ufs rw 1 1\n{line}\n"));
            devices(&offline(&t, stick(&["ada0", "ada1"], &mounts)), &[])
        };
        assert_eq!(
            ask("/dev/ufs/GONE /data ufs rw,failok 2 2"),
            Ok(vec!["ada0p1".into(), "-".into()])
        );
        refused(
            ask("/dev/ada1p1 /data ufs rw,failok 2 2"),
            "/dev/ada1p1 (/data): nothing is mounted at /mnt/bko-src/data",
        );
    }

    /// The ZFS label of a vdev whose own path is PATH.
    fn zfs_label(size: usize, path: &str) -> Vec<u8> {
        let cfg = crate::json::parse(&format!(
            r#"{{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 7, "top_guid": 43, "guid": 43, "vdev_children": 1,
               "vdev_tree": {{"type": "disk", "id": 0, "guid": 43, "path": "{path}", "ashift": 12, "asize": 1000}}}}"#
        ))
        .unwrap();
        crate::probe::zfs::pack::vdev(size, &cfg)
    }

    /// Finding 5: FreeBSD 13's nvd names.
    #[test]
    fn nvd_names_are_the_nda_disks() {
        let root = "/dev/gptid/bc000000-0000-4000-8000-000000000001 / ufs rw 1 1\n";
        let run = |disks: &[&str], mount: &str, fstab: &str, img: &dyn Fn(u32) -> Vec<u8>| {
            let t = Tree::new("tree-nvd");
            system(&t, AT, fstab);
            for (i, n) in disks.iter().enumerate() {
                t.file(&format!("/dev/{n}"), img(i as u32));
                for p in ["", "p1", "p2"] {
                    t.symlink(&format!("/dev/nvd{i}{p}"), &format!("nda{i}{p}"));
                }
            }
            let mounts = format!("{mount}\t{AT}\tufs\tro\t1 1\n");
            let r = stick(disks, &mounts).with(
                "diskinfo /dev/nvd0p2",
                "/dev/nvd0p2\t512\t1048576\t2048\t0\t0\n",
            );
            dump(&offline(&t, r), &[]).map(|v| {
                let s = |p: &[&str]| {
                    v.str_at(&[&["storage"], p].concat())
                        .unwrap_or("-")
                        .to_string()
                };
                [
                    s(&["fstab", "0", "resolves_to"]),
                    s(&["fstab", "1", "resolves_to"]),
                    s(&["mounts", "0", "source"]),
                    s(&["mounts", "0", "device"]),
                    s(&["swaps", "0", "file"]),
                    s(&["swaps", "0", "device"]),
                ]
                .join(" ")
            })
        };
        let swap = "/dev/nvd0p2 none swap sw 0 0\n";
        let nvd = format!("/dev/nvd0p1 / ufs rw 1 1\n{swap}");
        // One NVMe disk, mounted by either name.
        for m in ["/dev/nda0p1", "/dev/nvd0p1"] {
            assert_eq!(
                run(&["nda0"], m, &nvd, &disk).as_deref(),
                Ok("nda0p1 nda0p2 /dev/nvd0p1 nda0p1 /dev/nda0p2 nda0p2")
            );
        }
        // Two: nothing says which was nvd0, unless / was found by it.
        let two = &["nda0", "nda1"];
        let by_id = format!("{root}{swap}");
        refused(
            run(two, "/dev/nda0p1", &by_id, &disk),
            "/dev/nvd0p2 (swap): the disk may have another name",
        );
        assert!(run(two, "/dev/nvd0p1", &nvd, &disk).is_ok());
        // A ZFS label says it, or says another.
        let with_label = |path: &'static str| {
            move |n: u32| {
                let mut img = gpt_disk(
                    n,
                    &[(UFS_T, 40, 4095), (SWAP_T, 4096, 6143), (UFS_T, 6144, 8100)],
                );
                put_ufs(&mut img, 40);
                let l = zfs_label(1957 * 512, path);
                img[6144 * 512..8101 * 512].copy_from_slice(&l);
                if n == 0 { img } else { disk(n) }
            }
        };
        assert!(run(two, "/dev/nda0p1", &by_id, &with_label("/dev/nvd0p3")).is_ok());
        refused(
            run(two, "/dev/nda0p1", &by_id, &with_label("/dev/nvd1p3")),
            "/dev/nvd0p2 (swap): nda0 was nvd1 when this system last ran by itself",
        );
    }

    /// Finding 6: the stick is the disk under the rescue system's own /.
    #[test]
    fn the_stick_is_the_disk_under_the_rescue_systems_root() {
        let t = Tree::new("tree-stick2");
        system(&t, AT, "/dev/vtbd0p1 / ufs rw 1 1\n");
        t.file("/dev/vtbd0", disk(0)).file("/dev/ada0", disk(1));
        let root = format!("/dev/vtbd0p1\t{AT}\tufs\tro\t1 1\n");
        let ask = |more: &str| {
            let r = stick(&["vtbd0", "ada0"], &format!("{root}{more}"));
            dump(&offline(&t, r), &[]).map(|v| v.arr_at(&["storage", "disks"]).len())
        };
        assert_eq!(ask(""), Ok(2));
        refused(
            ask("/dev/ada0p1\t/media\tufs\tro\t0 0\n"),
            "its own / is on da0, but /dev/ada0p1 is mounted at /media, outside /mnt/bko-src: unmount that",
        );
        refused(
            ask("/dev/da0s2a\t/mnt/bko-src/mnt\tufs\tro\t0 0\n"),
            "/dev/da0s2a is mounted at /mnt/bko-src/mnt, but it is on the disk this rescue system runs from (da0)",
        );
    }

    /// Finding 7: swap on a ZFS volume, and a mount point that is a link.
    #[test]
    fn zvol_swap_and_linked_mount_points_are_described() {
        let t = Tree::new("tree-linkmount");
        let fstab = "/dev/ada0p1 / ufs rw 1 1\n/dev/ada1p1 /home ufs rw 2 2\n/dev/zvol/tank/swap none swap sw 0 0\n";
        system(&t, AT, fstab);
        t.dir(&format!("{AT}/usr/home"))
            .symlink(&format!("{AT}/home"), "usr/home")
            .file("/dev/ada0", disk(0))
            .file("/dev/ada1", disk(1));
        let mounts =
            format!("/dev/ada0p1\t{AT}\tufs\tro\t1 1\n/dev/ada1p1\t{AT}/usr/home\tufs\tro\t2 2\n");
        let r = || stick(&["ada0", "ada1"], &mounts);
        let size = "zfs get -H -p -o value volsize tank/swap";
        let v = dump(&offline(&t, r().with(size, "2097152\n")), &[]).unwrap();
        let swap = &v.arr_at(&["storage", "swaps"])[0];
        assert_eq!(swap.get_str("file"), Some("/dev/zvol/tank/swap"));
        assert_eq!(swap.get_u64("size_bytes"), Some(2 << 20));
        assert_eq!(swap.get("device"), Some(&Value::Null));
        let home = &v.arr_at(&["storage", "mounts"])[1];
        assert_eq!(home.get_str("target"), Some("/usr/home"));
        assert_eq!(home.get_str("options"), Some("rw"));
        refused(
            devices(&offline(&t, r()), &[]),
            "/dev/zvol/tank/swap (swap): no imported pool has that volume",
        );
    }

    /// Finding 8: GELI on a whole disk.
    #[test]
    fn geli_on_a_whole_disk_is_refused() {
        let t = Tree::new("tree-geli");
        system(&t, AT, "/dev/ada0p1 / ufs rw 1 1\n");
        let mut img = vec![0u8; 4 << 20];
        let at = img.len() - 512;
        let meta = crate::probe::geli::sample::sector(7, 0, 22, 256, 0, 4 << 20, 4096, 1, 1000, 9);
        img[at..].copy_from_slice(&meta);
        t.file("/dev/ada0", disk(0)).file("/dev/ada1", img);
        let mounts = format!("/dev/ada0p1\t{AT}\tufs\tro\t1 1\n");
        let ask = |only: &[&str]| devices(&offline(&t, stick(&["ada0", "ada1"], &mounts)), only);
        refused(ask(&[]), "ada1 is encrypted (GELI)");
        assert!(ask(&["ada0"]).is_ok());
    }

    /// Finding 9: the system's own hostid, architecture and boot entries.
    #[test]
    fn nothing_of_the_stick_gets_in() {
        let t = Tree::new("tree-facts");
        system(&t, AT, "/dev/ada0p1 / ufs rw 1 1\n");
        let f = |p: &str| format!("{AT}{p}");
        let sys = offline(
            &t,
            FakeRunner::default().with("sysctl -n kern.hostid", "77\n"),
        );
        assert_eq!(hostid(&sys), None);
        t.file(&f("/etc/hostid"), "d0033df2-8a2b-4d56-93b4-62d37bb1054f\n");
        // (As FreeBSD 15.1 itself set it.)
        assert_eq!(hostid(&sys), Some(2_456_653_353));
        // An i386 system on this PC.
        let mut k = KERNEL.to_vec();
        k[4] = 1;
        k[18] = 3;
        t.file(&f("/boot/kernel/kernel"), k)
            .file("/dev/ada0", disk(0));
        let mounts = format!("/dev/ada0p1\t{AT}\tufs\tro\t1 1\n");
        let r = || stick(&["ada0"], &mounts);
        let v = dump(&offline(&t, r()), &[]).unwrap();
        assert_eq!(v.str_at(&["os", "architecture"]), Some("x86"));
        t.file(&f("/boot/kernel/kernel"), "?");
        refused(dump(&offline(&t, r()), &[]), "which machine it is for");
        // The stick's entry goes, with its lines and its place in the order.
        let seen = |n: u32, name: &str| {
            let raw = RawDisk {
                name: name.into(),
                path: format!("/dev/{name}"),
                size: 4 << 20,
                sector: 512,
                model: None,
                serial: None,
            };
            let src = crate::bytes::MemSource(disk(n));
            let (_, f) = super::super::read_disk(&src, &raw, &|i, _| format!("{name}p{i}"));
            (raw, f, Vec::new())
        };
        let disks = [seen(0, "ada0"), seen(9, "da0")];
        let pc = " Boot0001* FreeBSD HD(1,GPT,bc000000-0000-4000-8000-000000000001,0x28,0x3d)/File(x)\n    ada0p1:/x /boot/efi/x\n";
        let usb = "+Boot0004* USB PciRoot(0x0)/USB(0x1,0x0)\n    da0:/x\n";
        let old =
            " Boot0005* Stick HD(1,GPT,bc000000-0000-4000-8000-000000090001,0x28,0x3d)/File(x)\n";
        let text = format!(
            "Boot to FW : false\nBootCurrent: 0004\nBootOrder  : 0004, 0001, 0005\n{usb}{pc}{old}\n"
        );
        let kept = ["ada0".to_string()];
        assert_eq!(
            efibootmgr(&sys, &text, &disks, &kept),
            format!("Boot to FW : false\nBootOrder  : 0001\n{pc}\n")
        );
    }

    /// Finding 10: a kernel named in /boot/loader.conf.d, and swap by a
    /// volume's property.
    #[test]
    fn loader_conf_d_and_swap_volumes_are_read() {
        let t = Tree::new("tree-confd");
        system(
            &t,
            AT,
            "/dev/ada0p2 none swap sw 0 0\n/dev/ada0p3 none swap sw,late 0 0\n",
        );
        let f = |p: &str| format!("{AT}{p}");
        for k in ["mine", "local"] {
            t.file(&f(&format!("/boot/{k}/kernel")), KERNEL);
        }
        let sys = offline(&t, FakeRunner::default());
        t.file(&f("/boot/loader.conf.d/k.conf"), "kernel=\"mine\"\n")
            .file(&f("/boot/loader.conf.d/k.off"), "kernel=\"off\"\n");
        assert_eq!(kernel_file(&sys).as_deref(), Some("/boot/mine/kernel"));
        t.file(&f("/boot/loader.conf.local"), "kernel=\"local\"\n");
        assert_eq!(kernel_file(&sys).as_deref(), Some("/boot/local/kernel"));
        t.file(&f("/boot/loader.conf.d/z.conf"), "kernel=\"other\"\n");
        assert_eq!(kernel_file(&sys), None);
        assert_eq!(sys.warnings().len(), 1);

        let zfs = crate::json::parse(
            r#"{"tools": {"datasets": [
                {"name": "zroot", "type": "filesystem", "properties": {}},
                {"name": "zroot/s", "type": "filesystem", "properties": {"org.freebsd:swap": {"value": "ON"}}},
                {"name": "zroot/s/a", "type": "volume", "volsize": 1048576, "properties": {}},
                {"name": "zroot/s/b", "type": "volume", "volsize": 1048576, "properties": {"org.freebsd:swap": {"value": "off"}}},
                {"name": "zroot/c", "type": "volume", "volsize": 1048576, "properties": {}}]}}"#,
        )
        .unwrap();
        let swap = |f: &str| Obj::new().set("file", f).build();
        let ask = || {
            let mut swaps = vec![swap("/dev/ada0p2"), swap("/dev/ada0p3")];
            add_zvol_swap(&sys, &zfs, &mut swaps);
            let f: Vec<&str> = swaps.iter().filter_map(|s| s.get_str("file")).collect();
            f.join(" ")
        };
        assert_eq!(ask(), "/dev/ada0p2 /dev/ada0p3");
        t.file(&f("/etc/rc.conf"), "zfs_enable=\"YES\"\n");
        assert_eq!(ask(), "/dev/ada0p2 /dev/zvol/zroot/s/a /dev/ada0p3");
    }

    /// Finding 11: an SD card in the reader can move mmcsd's numbers.
    #[test]
    fn sd_card_names_can_move() {
        let run = |disks: &[&str], d: &str| {
            let t = Tree::new("tree-sd");
            system(
                &t,
                AT,
                &format!(
                    "/dev/gptid/bc000000-0000-4000-8000-000000000001 / ufs rw 1 1\n/dev/{d}p2 none swap sw 0 0\n"
                ),
            );
            for (i, n) in disks.iter().enumerate() {
                t.file(&format!("/dev/{n}"), disk(i as u32));
            }
            let mounts = format!("/dev/{}p1\t{AT}\tufs\tro\t1 1\n", disks[0]);
            devices(&offline(&t, stick(disks, &mounts)), &[])
        };
        assert!(run(&["mmcsd0"], "mmcsd0").is_ok());
        assert!(run(&["ada0", "ada1"], "ada0").is_ok());
        refused(
            run(&["mmcsd0", "mmcsd1"], "mmcsd0"),
            "/dev/mmcsd0p2 (swap): the disk may have another name",
        );
    }

    /// Finding 1 too: a pool that the system imports at its start.
    #[test]
    fn a_pool_the_system_imports_is_imported_or_named() {
        let t = Tree::new("tree-poolcache");
        system(&t, AT, "");
        let rc = format!("{AT}/etc/rc.conf");
        t.file(&rc, "zfs_enable=\"YES\"\n");
        let guid = 0x0123_4567_89ab_cdefu64;
        let ask = |g: u64| {
            let mut zfs = crate::json::parse(&format!(
                r#"{{"pools_from_labels": [{{"name": "tank", "pool_guid": {g}, "state": 0, "member_devices": ["ada1p1"]}}], "tools": {{"imported_pools": []}}}}"#
            ))
            .unwrap();
            zfs_as_running(
                &offline(&t, FakeRunner::default()),
                &mut zfs,
                &mut Vec::new(),
            )
        };
        assert_eq!(ask(guid), Ok(()));
        let cache = [&b"..pool_guid"[..], &guid.to_be_bytes(), b".."].concat();
        t.file(&format!("{AT}/boot/zfs/zpool.cache"), cache);
        refused(
            ask(guid),
            "imports the ZFS pool tank at its start, but it isn't imported here",
        );
        assert_eq!(ask(guid + 1), Ok(()));
        t.file(&rc, "zfs_enable=\"NO\"\n");
        assert_eq!(ask(guid), Ok(()));
    }
}
