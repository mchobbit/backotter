//! Before the dump (docs/design/bko-backup.md, Run step 4; bs1-backup's
//! preflight): the ESPs a system mounts on demand are mounted, so the dump
//! and the tree have them.
//!
//! - Automounts: `/boot`, `/efi`, `/boot/efi`, and fstab's entries with
//!   `x-systemd.automount` of a local disk file system.  Never a network
//!   one, nor `_netdev`: the tree leaves those out anyway, and their server
//!   could hang the walk.  They are walked into *before* the tool's
//!   namespace is entered: an automount's daemon mounts in the system's
//!   namespace, and a private one made before that never sees the mount (a
//!   walk from inside it waits, then finds nothing).  The copy the namespace
//!   takes keeps the mount even when the system's expires.  Each walk is a
//!   child (`ls`), stopped after `AUTOMOUNT_TIMEOUT`: a device that never
//!   comes doesn't hold the run.
//! - Solus's ESP (docs/design/solus.md): out of fstab, mounted at `/boot`
//!   only while clr-boot-manager works.  `clr-boot-manager mount-boot`, the
//!   user's own step, is run *in* the namespace, so the system never sees
//!   the mount and nothing has to undo it; then the mount is made read-only
//!   (`read_only_boot` says when).

use super::facts::fstab;
use crate::exit::{Exit, Stop};
use crate::ns::read_lossy;
use crate::tool::{shown, system};
use bko_holt::mounts::{FstabEntry, Mount, parse_mountinfo};
use std::path::Path;
use std::time::Duration;

/// The automount points always walked into.
pub const AUTOMOUNTS: &[&str] = &["/boot", "/efi", "/boot/efi"];

/// The file system types of fstab's other automounts that are walked into:
/// local disk ones.
pub const LOCAL_TYPES: &[&str] = &[
    "vfat", "msdos", "exfat", "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "jfs",
];

/// How long one walk into an automount may take.
pub const AUTOMOUNT_TIMEOUT: Duration = Duration::from_secs(120);

/// The mounts this thread sees now; none when they can't be read.
fn table() -> Vec<Mount> {
    let text = read_lossy("/proc/thread-self/mountinfo").unwrap_or_default();
    parse_mountinfo(&text)
}

/// The last mount at AT in TABLE; None when that is an autofs (an automount
/// that waits), or when there is none.
fn mounted<'a>(table: &'a [Mount], at: &str) -> Option<&'a Mount> {
    let last = table.iter().rfind(|m| m.target == at)?;
    (last.fstype != "autofs").then_some(last)
}

/// Runs the system's tool NAME with ARGS, for LIMIT at most; an error when
/// it can't be started, or ends other than with exit 0.
fn run(name: &str, args: &[&str], limit: Duration) -> Result<(), String> {
    let out = system(name, args, limit)?;
    if out.ok() {
        Ok(())
    } else {
        Err(out.why(&shown(name, args)))
    }
}

/// The automount points: `AUTOMOUNTS`, then those of fstab's automounts of
/// local disks, each once, and only where TABLE has an autofs (what it
/// mounted may be there too).
pub fn automount_points(table: &[Mount], fstab: &[FstabEntry]) -> Vec<String> {
    // autorewritten
    let known = AUTOMOUNTS.iter().copied();
    let of_fstab = fstab.iter().filter(|e| is_local_automount(e));
    let mut points: Vec<String> = Vec::new();
    for at in known.chain(of_fstab.map(|e| e.file.as_str())) {
        let is_automount = table.iter().any(|m| m.target == at && m.fstype == "autofs");
        if is_automount && !points.iter().any(|p| p == at) {
            points.push(at.to_string());
        }
    }
    points
}

/// Whether fstab's ENTRY is an `x-systemd.automount` of one of `LOCAL_TYPES`,
/// at a path (not `none`), and not `_netdev`.
fn is_local_automount(entry: &FstabEntry) -> bool {
    let has = |option: &str| entry.options.split(',').any(|o| o == option);
    entry.file.starts_with('/')
        && LOCAL_TYPES.contains(&entry.vfstype.as_str())
        && has("x-systemd.automount")
        && !has("_netdev")
}

/// Walks into each automount point, so its file system is mounted when
/// the namespace is entered; says each, and each that stayed empty.  Call
/// it before `ns::enter`: the threads it starts (a child's output read) are
/// gone when it returns.
pub fn walk_automounts(say: &mut dyn FnMut(&str)) {
    // autorewritten
    let entries = fstab(Path::new("/etc/fstab")).unwrap_or_else(|e| {
        say(&e);
        Vec::new()
    });
    for at in automount_points(&table(), &entries) {
        // Opening the directory crosses the automount; a child does it, so
        // that one that never answers can be stopped.
        let args = ["-a", "--", &format!("{at}/")];
        if let Err(why) = run("ls", &args, AUTOMOUNT_TIMEOUT) {
            say(&format!("{at}: {why}"));
        }
        // Whatever ls said, the mount table tells.
        say(&match mounted(&table(), &at) {
            Some(m) => format!("{at}: an automount, mounted ({} {})", m.fstype, m.source),
            None => format!("{at}: an automount that mounted nothing when walked into"),
        });
    }
}

/// Solus's ESP at `/boot`, by `clr-boot-manager mount-boot`, in this
/// process's namespace (call `ns::enter` first): what was mounted, or
/// None where there is no clr-boot-manager or `/boot` is mounted already.
///
/// # Errors
///
/// mount-boot failed, or mounted nothing at `/boot` (exit 1).
pub fn solus_esp(say: &mut dyn FnMut(&str)) -> Result<Option<String>, Stop> {
    if crate::tool::which("clr-boot-manager").is_none() {
        return Ok(None);
    }
    let mounted = |t: &[Mount]| {
        t.iter()
            .rev()
            .find(|m| m.target == "/boot")
            .filter(|m| m.fstype != "autofs")
            .map(|m| format!("{} {}", m.fstype, m.source))
    };
    if mounted(&table()).is_some() {
        return Ok(None);
    }
    let out = system(
        "clr-boot-manager",
        &["mount-boot"],
        Duration::from_secs(120),
    )
    .map_err(|e| Stop::new(Exit::Failed, "solus_esp", format!("Solus's ESP: {e}")))?;
    if !out.ok() {
        return Err(Stop::new(
            Exit::Failed,
            "solus_esp",
            format!("Solus's ESP: {}", out.why("clr-boot-manager mount-boot")),
        ));
    }
    let Some(m) = mounted(&table()) else {
        return Err(Stop::new(
            Exit::Failed,
            "solus_esp",
            "Solus's ESP: clr-boot-manager mount-boot left nothing mounted at /boot",
        ));
    };
    say(&format!(
        "Solus's ESP, out of fstab: mounted at /boot by clr-boot-manager mount-boot, in the tool's own namespace ({m})"
    ));
    read_only_boot(say);
    Ok(Some(m))
}

/// mount-boot mounts the ESP read-write, and a FAT mounted read-write is
/// marked dirty on disk until it is unmounted: so the mount at `/boot` is
/// made read-only (which clears the mark), when it is that file system's
/// only one here (one the system has mounted elsewhere is read-write
/// there, and stays so).  Said when it can't be.
fn read_only_boot(say: &mut dyn FnMut(&str)) {
    let t = table();
    let Some(m) = t.iter().rev().find(|m| m.target == "/boot") else {
        return;
    };
    if m.options.split(',').any(|o| o == "ro")
        || t.iter().filter(|x| x.devno == m.devno).count() > 1
    {
        return;
    }
    let args = ["-o", "remount,ro", "--", "/boot"];
    match system("mount", &args, Duration::from_secs(60)) {
        Ok(o) if o.ok() => {}
        Ok(o) => say(&format!(
            "Solus's ESP stays read-write for the run: {}",
            o.why(&shown("mount", &args))
        )),
        Err(e) => say(&format!("Solus's ESP stays read-write for the run: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points() {
        let t = parse_mountinfo(
            "30 1 0:40 / /efi rw - autofs systemd-1 rw\n\
             31 1 0:41 / /data rw - autofs systemd-1 rw\n\
             32 1 8:1 / /boot rw - ext4 /dev/sda1 rw\n\
             33 1 0:42 / /media/x rw - autofs systemd-1 rw\n",
        );
        let f = bko_holt::mounts::parse_fstab(
            "UUID=a /data ext4 defaults,x-systemd.automount 0 2\nUUID=b /home ext4 defaults 0 2\n\
             srv:/x /media/x nfs4 x-systemd.automount 0 0\n\
             UUID=c /media/y ext4 x-systemd.automount,_netdev 0 0\n",
        );
        assert_eq!(automount_points(&t, &f), ["/efi", "/data"]);
        let t = parse_mountinfo(
            "30 1 0:40 / /media/x rw - autofs systemd-1 rw\n\
             31 1 0:41 / /media/y rw - autofs systemd-1 rw\n",
        );
        assert!(automount_points(&t, &f).is_empty());
    }
}
