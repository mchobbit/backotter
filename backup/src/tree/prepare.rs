//! Before the dump (docs/design/bko-backup.md, Run step 4; bs1-backup's
//! preflight): the ESPs a system mounts on demand are mounted, so the dump
//! and the tree have them.
//!
//! - Automounts (`/boot`, `/efi`, `/boot/efi`, and every fstab entry with
//!   `x-systemd.automount`), walked into *before* the tool's namespace is
//!   entered: an automount's daemon mounts in the system's namespace, and a
//!   private namespace made before that never sees the mount (a walk from
//!   inside it waits, then finds nothing).  The copy the namespace takes
//!   keeps the mount even when the system's expires.
//! - Solus's ESP (docs/design/solus.md): out of fstab, mounted at `/boot`
//!   only while clr-boot-manager works.  `clr-boot-manager mount-boot`, the
//!   user's own step, run *in* the namespace, so the system never sees the
//!   mount and nothing has to undo it.

use crate::exit::{Exit, Stop};
use bko_holt::mounts::Mount;
use std::time::Duration;

/// The automount points always walked into.
pub const AUTOMOUNTS: &[&str] = &["/boot", "/efi", "/boot/efi"];

fn table() -> Vec<Mount> {
    std::fs::read_to_string("/proc/thread-self/mountinfo")
        .map(|t| bko_holt::mounts::parse_mountinfo(&t))
        .unwrap_or_default()
}

/// The automount points: `AUTOMOUNTS`, then fstab's `x-systemd.automount`
/// file systems, each once, those an autofs is mounted at in TABLE only.
pub fn automount_points(table: &[Mount], fstab: &[bko_holt::mounts::FstabEntry]) -> Vec<String> {
    let mut want: Vec<String> = AUTOMOUNTS.iter().map(|s| (*s).to_string()).collect();
    for e in fstab {
        if e.file.starts_with('/')
            && e.options.split(',').any(|o| o == "x-systemd.automount")
            && !want.contains(&e.file)
        {
            want.push(e.file.clone());
        }
    }
    want.into_iter()
        .filter(|p| table.iter().any(|m| m.target == *p && m.fstype == "autofs"))
        .collect()
}

/// Walks into each automount point, so its file system is mounted when
/// the namespace is entered; says each, and each that stayed empty.  Call
/// it before `ns::enter`, with one thread: it starts none.
pub fn walk_automounts(say: &mut dyn FnMut(&str)) {
    let fstab = std::fs::read_to_string("/etc/fstab")
        .map(|t| bko_holt::mounts::parse_fstab(&t))
        .unwrap_or_default();
    for p in automount_points(&table(), &fstab) {
        // Opening the directory crosses the automount, as `ls` does.
        let _ = std::fs::read_dir(&p).map(|mut d| d.next());
        let after = table();
        match after.iter().rev().find(|m| m.target == p) {
            Some(m) if m.fstype != "autofs" => {
                say(&format!(
                    "{p}: an automount, mounted ({} {})",
                    m.fstype, m.source
                ));
            }
            _ => say(&format!(
                "{p}: an automount that mounted nothing when walked into"
            )),
        }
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
    let out = crate::tool::system(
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
    Ok(Some(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points() {
        let t = bko_holt::mounts::parse_mountinfo(
            "30 1 0:40 / /efi rw - autofs systemd-1 rw\n\
             31 1 0:41 / /data rw - autofs systemd-1 rw\n\
             32 1 8:1 / /boot rw - ext4 /dev/sda1 rw\n\
             33 1 0:42 / /media/x rw - autofs systemd-1 rw\n",
        );
        let f = bko_holt::mounts::parse_fstab(
            "UUID=a /data ext4 defaults,x-systemd.automount 0 2\nUUID=b /home ext4 defaults 0 2\n",
        );
        assert_eq!(automount_points(&t, &f), ["/efi", "/data"]);
    }
}
