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

use super::freebsd::{geom_disks, resolve};
use super::{Found, RawDisk};
use crate::json::{Obj, Value};
use crate::mounts::{self, FstabEntry};
use crate::osrel::OsRelease;
use crate::sys::Sys;

/// The disks read, as `resolve` takes them.
type Seen = [(RawDisk, Vec<Found>, Vec<(String, String)>)];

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

/// The disks this system itself runs from (the rescue stick), which are none
/// of the system's in the tree: those under a mount outside the tree and
/// under none in it.
///
/// # Errors
///
/// When it can't be told which disk that is.
fn stick_disks(sys: &Sys, tree: &str) -> Result<Vec<String>, String> {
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
        geom.iter()
            .find(|(n, _)| n == p)
            .map(|(_, d)| d.clone())
            .unwrap_or_default()
    };
    let (own, out): (Vec<_>, Vec<_>) = all.iter().partition(|m| inside(&m.file, tree).is_some());
    let root = out.iter().find(|m| m.file == "/").map(|m| under(&m.spec));
    if root.is_none_or(|d| d.is_empty()) {
        return Err(cant("no disk is under its own /"));
    }
    let own: Vec<String> = own.iter().flat_map(|m| under(&m.spec)).collect();
    let mut stick: Vec<String> = out
        .iter()
        .flat_map(|m| under(&m.spec))
        .filter(|d| !own.contains(d))
        .collect();
    stick.sort();
    stick.dedup();
    Ok(stick)
}

/// The disks that the dump is of: those of ONLY (--only-disk's; empty: all of
/// ALL), less the rescue stick.  ONLY itself on the running system.
pub(super) fn kept_disks(
    sys: &Sys,
    only: &[String],
    all: &[RawDisk],
) -> Result<Vec<String>, String> {
    let Some(tree) = sys.tree() else {
        return Ok(only.to_vec());
    };
    let stick = stick_disks(sys, tree)?;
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
pub(crate) fn setting(sys: &Sys, files: &[&str], name: &str) -> Option<String> {
    files
        .iter()
        .filter_map(|f| sys.read(f))
        .flat_map(|t| super::geli::parse_conf(&t))
        .filter(|(k, v)| k == name && !v.is_empty())
        .map(|(_, v)| v)
        .last()
}

/// The host name rc.d/hostname gives the system at its start.
pub(super) fn hostname(sys: &Sys) -> Option<String> {
    const FILES: [&str; 5] = [
        "/etc/defaults/rc.conf",
        "/etc/rc.conf",
        "/etc/rc.conf.local",
        "/etc/rc.conf.d/hostname",
        "/usr/local/etc/rc.conf.d/hostname",
    ];
    setting(sys, &FILES, "hostname")
}

/// The path of the kernel the loader starts, as freebsd-version(1) finds it
/// (`/boot/${kernel}/${bootfile}` of loader.conf); None when it isn't there.
pub(super) fn kernel_file(sys: &Sys) -> Option<String> {
    const FILES: [&str; 3] = [
        "/boot/defaults/loader.conf",
        "/boot/loader.conf",
        "/boot/loader.conf.local",
    ];
    let of = |k: &str| setting(sys, &FILES, k).unwrap_or_else(|| "kernel".into());
    let f = format!("/boot/{}/{}", of("kernel"), of("bootfile"));
    sys.is_file(&f).then_some(f)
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

/// The swap the system turns on at its start, in `swapctl -l`'s words: the
/// swap lines of its fstab, but the noauto ones (rc.d/swap and swaplate).
/// This system's own swap is the stick's.
pub(super) fn swapctl(sys: &Sys) -> String {
    let mut out = "Device:       1024-blocks     Used:\n".to_string();
    let fstab = mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default());
    for e in fstab
        .iter()
        .filter(|e| e.vfstype == "swap" && has(&e.options, "sw") && !has(&e.options, "noauto"))
    {
        // A swap file: "md99 none swap sw,file=/usr/swap0,late".
        let file = e.options.split(',').find_map(|o| o.strip_prefix("file="));
        let (dev, size) = if let Some(f) = file {
            (format!("/dev/{}", e.spec), sys.file_size(f))
        } else {
            let size = sys
                .run("diskinfo", &[&e.spec])
                .and_then(|t| t.split_whitespace().nth(2)?.parse().ok());
            (e.spec.clone(), size)
        };
        // (The kernel swaps whole pages.)
        let Some(size) = size else { continue };
        out.push_str(&format!("{dev} {} 0\n", size / 4096 * 4));
    }
    out
}

/// Whether the comma list OPTIONS has O.
fn has(options: &str, o: &str) -> bool {
    options.split(',').any(|x| x == o)
}

/// `efibootmgr -v`'s text less what is this start's own (`BootCurrent`, and
/// the `+` at that entry), with the tree's mount points as the system names
/// them.  The boot entries themselves are the machine's.
pub(super) fn efibootmgr(sys: &Sys, text: &str) -> String {
    let tree = format!("{}/", sys.tree().unwrap_or_default().trim_end_matches('/'));
    text.lines()
        .filter(|l| !l.starts_with("BootCurrent"))
        .map(|l| {
            let l = l
                .strip_prefix("+Boot")
                .map_or_else(|| l.to_string(), |r| format!(" Boot{r}"));
            l.replace(&format!(" {tree}"), " /") + "\n"
        })
        .collect()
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

/// Whether NAME (da0p2) is on a disk whose number depends on what else is
/// plugged in: the stick itself is a da disk, so the installed system's da0
/// may be da1 here.
fn can_move(name: &str) -> bool {
    name.strip_prefix("da")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// The disks of SEEN that have here the name they have on the system itself,
/// as far as something on them says so: a ZFS label's own path, or fstab's
/// line for `/`, which is found by what is in it and not by its name.
fn known_names(seen: &Seen, fstab: &[FstabEntry], mounts: &[FstabEntry]) -> Vec<String> {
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
    let root = |l: &[FstabEntry]| l.iter().find(|m| m.file == "/").map(|m| m.spec.clone());
    let root = root(fstab).filter(|s| Some(s) == root(mounts).as_ref());
    seen.iter()
        .filter(|(_, found, _)| {
            found.iter().any(|f| {
                let dev = format!("/dev/{}", f.name);
                root.as_ref() == Some(&dev)
                    || f.contents.iter().any(|c| {
                        c.extra
                            .as_ref()
                            .filter(|_| c.kind == "zfs_member")
                            .is_some_and(|l| {
                                l.get_u64("guid")
                                    .and_then(|g| path_of(l.get("vdev_tree")?, g))
                                    == Some(dev.as_str())
                            })
                    })
            })
        })
        .map(|(d, _, _)| d.name.clone())
        .collect()
}

/// What each line of the system's FSTAB resolves to on the disks here (SEEN;
/// LEFT_OUT of them aren't in the dump), checked against what is mounted in
/// the tree (MOUNTS), as a disk's name may be another one than when the
/// system itself runs.
///
/// # Errors
///
/// Every line that can't be told for sure, by name: its device isn't here,
/// is another one than what the tree has at that place, or may be.  Not for
/// a line the system itself starts without (noauto, failok) whose device
/// isn't here.
pub(crate) fn fstab_devices(
    sys: &Sys,
    fstab: &[FstabEntry],
    mounts: &[FstabEntry],
    seen: &Seen,
    left_out: &[String],
) -> Result<Vec<Option<String>>, String> {
    let tree = sys.tree().unwrap_or_default();
    let known = known_names(seen, fstab, mounts);
    let disk_of = |part: &str| {
        seen.iter()
            .find(|(d, f, _)| d.name == part || f.iter().any(|p| p.name == part))
            .map(|(d, _, _)| d.name.clone())
    };
    let mut whys: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for e in fstab {
        let line = format!(
            "{} ({})",
            e.spec,
            if e.vfstype == "swap" { "swap" } else { &e.file }
        );
        let spare = has(&e.options, "noauto") || has(&e.options, "failok");
        let at = mounts.iter().rev().find(|m| m.file == e.file);
        let Some(name) = e.spec.strip_prefix("/dev/") else {
            // A dataset with a legacy mountpoint.
            if e.vfstype == "zfs" && !spare && at.is_none_or(|m| m.spec != e.spec) {
                whys.push(format!("{line} isn't mounted at {tree}{}", e.file));
            }
            out.push(None);
            continue;
        };
        let dev = resolve(&e.spec, seen);
        let disk = dev.as_deref().and_then(disk_of);
        let left = disk.as_ref().is_some_and(|d| left_out.contains(d));
        let same = at.is_some_and(|m| match (&dev, resolve(&m.spec, seen)) {
            (Some(a), Some(b)) => *a == b,
            // (One that a dump of the running system can't resolve either,
            // a gmirror's say.)
            _ => m.spec == e.spec,
        });
        let unsure = can_move(name) && disk.as_ref().is_some_and(|d| !known.contains(d));
        let why = if e.vfstype != "swap" && !spare && !same {
            Some(match at {
                None if dev.is_none() => "no disk here has that device".to_string(),
                None => format!("nothing is mounted at {tree}{}", e.file),
                Some(m) => format!("what is mounted at {tree}{} is {}", e.file, m.spec),
            })
        } else if dev.is_none() && !same && !spare {
            Some("no disk here has that device".to_string())
        } else if left && can_move(name) && !spare {
            Some("the disk of that name here isn't in this dump".to_string())
        } else if unsure && !left {
            Some("the disk may have another name when this system runs by itself, and nothing on it says which".to_string())
        } else {
            None
        };
        if let Some(why) = why {
            whys.push(format!("{line}: {why}"));
        }
        out.push(dev.filter(|_| !left));
    }
    if whys.is_empty() {
        return Ok(out);
    }
    Err(format!(
        "the installed system's /etc/fstab has lines that can't be told for sure from here: {}.  A disk's name can change with what is plugged in: then name it by a label in that fstab (/dev/gpt/NAME, /dev/ufs/NAME), or back this system up from itself",
        whys.join("; ")
    ))
}

/// Why this system can't be described from outside yet: a GELI partition on
/// one of its disks, or GELI swap.  (docs/design/freebsd-stick-backup.md,
/// step 8.)
pub(crate) fn geli_refusal(seen: &Seen, kept: &[String], fstab: &[FstabEntry]) -> Option<String> {
    let part = seen
        .iter()
        .filter(|(d, _, _)| kept.contains(&d.name))
        .flat_map(|(_, f, _)| f.iter())
        .find(|p| p.contents.iter().any(|c| c.kind == "geli"))
        .map(|p| p.name.clone());
    let swap = || {
        fstab
            .iter()
            .find(|e| e.spec.ends_with(".eli"))
            .map(|e| e.spec.clone())
    };
    part.or_else(swap).map(|n| {
        format!("{n} is encrypted (GELI), which --altroot doesn't describe yet: back this system up from itself")
    })
}

// ---- what the opener's read-only mounts and imports changed ---------------------

/// The system's MOUNTS with the device and the options it mounts each with:
/// its own fstab's name for the same device, read-write unless fstab says
/// `ro`, and the opener's own options off.  (ZFS's: `zfs_as_running`.)
pub(super) fn mounts_as_running(mounts: &mut [FstabEntry], fstab: &[FstabEntry], seen: &Seen) {
    for m in mounts.iter_mut().filter(|m| m.vfstype != "zfs") {
        let dev = resolve(&m.spec, seen);
        let line = fstab.iter().find(|e| {
            e.file == m.file && (e.spec == m.spec || dev.is_some() && resolve(&e.spec, seen) == dev)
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
/// When a pool wasn't imported for this tree, or zfs doesn't say which
/// properties are overridden.
pub(super) fn zfs_as_running(
    sys: &Sys,
    zfs: &mut Value,
    mounts: &mut [Value],
) -> Result<(), String> {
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
    const KERNEL: &[u8] = b"\0\x7fELF...@(#)no\0..\0@(#)FreeBSD 15.1-RELEASE-p8 releng/15.1-n283714-3eb35a58c777 GENERIC\n\0FreeBSD 15.1";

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
            "/dev/da0p1 (/): what is mounted at /mnt/bko-src/ is /dev/da1p1; /dev/da0p2 (swap): no disk here has that device.  A disk's name",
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
        let sys = offline(&t, FakeRunner::default().with(cmd, said));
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
        let e = zfs_as_running(&sys, &mut zfs("-"), &mut []).unwrap_err();
        assert!(
            e.starts_with(
                "the ZFS pool zroot is imported, but not for the system mounted at /mnt/bko-src"
            ),
            "{e}"
        );
        let mute = offline(&t, FakeRunner::default());
        assert!(zfs_as_running(&mute, &mut zfs(AT), &mut []).is_err());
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
                )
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
}
