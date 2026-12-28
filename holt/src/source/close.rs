//! Undoing what `source open` did, last first: unmount (after taking the
//! mounts out of every other mount namespace that copied them: S1 saw them
//! spread into chronyd, udevd, logind and others), export pools, remove the
//! hand-made device-mapper devices, deactivate VGs, stop arrays, close LUKS,
//! and only when all of that went, `blockdev --setrw`.  Each step checks
//! first whether its thing is still there, so a second close, or a close
//! after a partial open or a crash, does what is left and nothing more.

use super::host::Host;
use super::state::{State, Step};
use crate::fsstat::Mounted;
use crate::mounts::{mount_point, parse_mountinfo};
use crate::sys::dm_escaped;

/// `zpool export`'s tries while the pool is busy, a second apart.
const POOL_EXPORT_TRIES: u32 = 5;

/// Whether TARGET is a mount point here (this namespace's mountinfo),
/// however its slashes are.  No link in it is followed: one of the installed
/// system's may lead to a mount that isn't TARGET's.
pub fn is_mounted<H: Host + ?Sized>(h: &H, target: &str) -> bool {
    let target = mount_point(target);
    h.read("/proc/self/mountinfo")
        .is_some_and(|t| parse_mountinfo(&t).iter().any(|m| m.target == target))
}

/// Whether there is a device-mapper device NAME here.  Before the open
/// makes it, that is another's (`name_taken`).
pub fn name_there(h: &dyn Host, name: &str) -> bool {
    h.lexists(&format!("/dev/mapper/{}", dm_escaped(name)))
}

/// Why nothing of the disks' is opened as NAME.
pub fn name_taken(name: &str) -> String {
    format!(
        "/dev/mapper/{} is in use on this system already: close that one first",
        dm_escaped(name)
    )
}

/// Undoes STEP if its thing is still there.
///
/// # Errors
///
/// The undoing command's failure, said.
pub fn undo(h: &dyn Host, step: &Step) -> Result<(), String> {
    let run = |argv: &[&str]| {
        let o = h.run(argv);
        if o.ok() {
            Ok(())
        } else {
            Err(format!("{}: {}", super::shell_words(argv), o.why()))
        }
    };
    match step {
        Step::SetRo { dev } => run(&["blockdev", "--setrw", dev]),
        Step::BtrfsScan => run(&["btrfs", "device", "scan", "--forget"]),
        Step::Md { dev, members } => {
            if h.lexists(dev) {
                run(&["mdadm", "--stop", dev])?;
            }
            // An array its link doesn't show (left inactive by a failed
            // assembly, or the link gone): by its members' holders.
            for md in md_holders(h, members) {
                run(&["mdadm", "--stop", &format!("/dev/{md}")])?;
            }
            Ok(())
        }
        Step::Luks { name } | Step::Dm { name } => {
            if !name_there(h, name) {
                return Ok(());
            }
            if matches!(step, Step::Luks { .. }) {
                run(&["cryptsetup", "close", name])
            } else {
                run(&["dmsetup", "remove", name])
            }
        }
        Step::Vg { vg, config } => {
            let argv = [
                "vgchange",
                "-an",
                "--devicesfile",
                "",
                "--config",
                config.as_str(),
                vg.as_str(),
            ];
            let o = h.run(&argv);
            // Its PVs gone already: nothing of it can be active.
            if o.ok() || o.stderr.contains("not found") {
                Ok(())
            } else {
                Err(format!("vgchange -an {vg}: {}", o.why()))
            }
        }
        Step::Pool { pool, id } => {
            // The datasets' unmounts leave the pool busy for a moment (their
            // holds go on ZFS's eviction taskq): stick-stacks 2026-12-10 saw
            // "pool is busy" whenever the export followed the last unmount at
            // once (ubuntu26-zfs, void-zbm-enc), and a close a second later
            // exported it.  So a busy pool gets up to 5 tries, a second apart
            // after udev settles, as load's export (and OpenZFS's own tests).
            let argv = ["zpool", "export", pool.as_str()];
            // (FreeBSD's zpool export says nothing and waits, as long as a
            // program has one of the pool's volumes open.)
            if let Some(by) = h.held_by(&format!("/dev/zvol/{pool}")) {
                return Err(format!("a volume of the pool {pool} is {by}"));
            }
            let mut tries = 0;
            let mounted = pool_mounts(h, pool)?;
            loop {
                let here = h.run(&["zpool", "list", "-H", "-o", "guid", pool]);
                if !here.ok() {
                    // Any other failure doesn't say that it is gone.
                    if here.stderr.contains("no such pool") {
                        return Ok(());
                    }
                    return Err(format!(
                        "zpool list: {}: whether the pool {pool} is still imported can't be told",
                        here.why()
                    ));
                }
                // zpool exports by name only: another pool of that name (the
                // rescue system's own) isn't the one opened here.
                let guid = here.stdout.trim();
                if !id.is_empty() && guid != id {
                    if !crate::sys::is_pool_id(guid) {
                        return Err(format!(
                            "zpool list gives no ID for the pool {pool}: not exported, as it may be another one"
                        ));
                    }
                    h.log(&format!(
                        "the pool {pool} here has ID {guid}, not {id}: not the one opened, left alone"
                    ));
                    return Ok(());
                }
                if !mounted.is_empty() {
                    return Err(format!(
                        "something of the pool {pool} is still mounted: {}.  Unmount it first (umount PLACE)",
                        mounted.join(", ")
                    ));
                }
                let o = h.run(&argv);
                if o.ok() {
                    return Ok(());
                }
                tries += 1;
                if tries >= POOL_EXPORT_TRIES || !o.stderr.contains("busy") {
                    return Err(format!("{}: {}", super::shell_words(&argv), o.why()));
                }
                h.log(&format!("pool {pool} is busy; trying its export again"));
                h.sleep(1);
                let _ = h.run(&["udevadm", "settle"]);
            }
        }
        Step::Mount { target } => {
            if !h.mounted(target)? {
                return Ok(());
            }
            run(&["umount", target]).map_err(|e| match h.held_by(target) {
                Some(by) => format!("{e} ({by})"),
                None => e,
            })
        }
        Step::MountOf {
            target,
            source,
            fsid,
        } => undo_mount(h, target, source, fsid),
    }
}

/// Unmounts SOURCE, the file system with FSID (empty: an open that was killed
/// didn't get to record it), from TARGET, and nothing else that is mounted
/// there.  (The same one, unmounted and mounted there again by a person, can't
/// be told from the open's: it is unmounted too.)
fn undo_mount(h: &dyn Host, target: &str, source: &str, fsid: &str) -> Result<(), String> {
    let at = mount_point(target);
    let there = || -> Result<Vec<Mounted>, String> {
        let all = h.mount_table()?.into_iter();
        Ok(all.filter(|m| m.target == at).collect())
    };
    let ours = |m: &Mounted| m.source == source && (fsid.is_empty() || m.fsid == fsid);
    let now = there()?;
    if !now.iter().any(ours) {
        return Ok(());
    }
    if let Some(over) = now.last().filter(|m| !ours(m)) {
        return Err(format!(
            "{} was mounted over it there: unmount that first ({})",
            over.source,
            super::shell_words(&["umount", target])
        ));
    }
    let argv = ["umount", target];
    let o = h.run(&argv);
    if !o.ok() {
        let e = format!("{}: {}", super::shell_words(&argv), o.why());
        return Err(match h.held_by(target) {
            Some(by) => format!("{e} ({by})"),
            None => e,
        });
    }
    if there()?.iter().any(ours) {
        return Err(format!("{source} is still mounted at {target}"));
    }
    Ok(())
}

/// Where something of the open POOL is mounted, or on one of its volumes: by
/// a person, once the open's own mounts are gone.  `zpool export` would
/// unmount it, wherever it is.
fn pool_mounts(h: &dyn Host, pool: &str) -> Result<Vec<String>, String> {
    let of = |m: &Mounted| {
        let name = m.source.strip_prefix("/dev/zvol/").unwrap_or(&m.source);
        let volume = name.len() < m.source.len();
        name.strip_prefix(pool)
            .is_some_and(|r| r.is_empty() || r.starts_with(['/', '@']))
            && (volume || m.fstype == "zfs")
    };
    let all = h.mount_table()?;
    let of = all.iter().filter(|m| of(m));
    Ok(of.map(|m| format!("{} at {}", m.source, m.target)).collect())
}

/// The md arrays (kernel names, `md127` or `md_home`) holding any of
/// MEMBERS, from sysfs: the internal disks had no holder when the open
/// began, so any array on a member is one this open assembled.
pub fn md_holders(h: &dyn Host, members: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in members {
        let real = h.realpath(m).unwrap_or_else(|| m.clone());
        let Some(k) = real.rsplit('/').next().filter(|k| !k.is_empty()) else {
            continue;
        };
        for x in h.list(&format!("/sys/class/block/{k}/holders")) {
            if crate::blockdev::is_md(&x) && !out.contains(&x) {
                out.push(x);
            }
        }
    }
    out
}

/// Takes each of ROOTS (and what is under it) out of every other mount
/// namespace that has it: a service started while the tree was mounted got
/// a copy, which holds the filesystem (and the stack under it) open.
pub fn release(h: &dyn Host, roots: &[String]) {
    if roots.is_empty() {
        return;
    }
    let me = h.readlink("/proc/self/ns/mnt");
    let mut seen: Vec<String> = me.iter().cloned().collect();
    for pid in h.list("/proc") {
        if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(info) = h.read(&format!("/proc/{pid}/mountinfo")) else {
            continue;
        };
        let mounts = parse_mountinfo(&info);
        let has: Vec<&String> = roots
            .iter()
            .filter(|r| {
                mounts
                    .iter()
                    .any(|m| m.target == **r || m.target.starts_with(&format!("{r}/")))
            })
            .collect();
        if has.is_empty() {
            continue;
        }
        let Some(ns) = h.readlink(&format!("/proc/{pid}/ns/mnt")) else {
            continue;
        };
        if seen.contains(&ns) {
            continue;
        }
        for r in has {
            h.log(&format!(
                "taking {r} out of mount namespace {ns} (pid {pid})"
            ));
            let _ = h.run(&["nsenter", "-t", &pid, "-m", "umount", "--recursive", r]);
        }
        // A short-lived process (a udev worker) may be gone before nsenter
        // opens its namespace: the namespace is done only if PID is still
        // in it, else the next process in it does it again.
        if h.readlink(&format!("/proc/{pid}/ns/mnt")).as_ref() == Some(&ns) {
            seen.push(ns);
        }
    }
}

/// The mount steps' targets that aren't under another's: what `release`
/// takes out of the other namespaces.
pub fn mount_roots(steps: &[Step]) -> Vec<String> {
    let targets: Vec<&String> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Mount { target } | Step::MountOf { target, .. } => Some(target),
            _ => None,
        })
        .collect();
    let mut out: Vec<String> = targets
        .iter()
        .filter(|t| {
            !targets
                .iter()
                .any(|o| o != *t && t.starts_with(&format!("{}/", o.trim_end_matches('/'))))
        })
        .map(|t| (*t).clone())
        .collect();
    out.dedup();
    out
}

/// What a close did: each step undone (its words), and each that couldn't
/// be, with why.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Closed {
    pub undone: Vec<String>,
    pub problems: Vec<(String, String)>,
}

/// Undoes STATE's steps, last first, saving the state file as they go:
/// all but the `SetRo` ones when `keep_guard`; else those too, but only when
/// everything else went (a disk keeps its guard while anything on it is
/// still open).  A step that can't be undone stays in the file and the
/// close goes on with the others.  The file is removed once no step is
/// left (and not `keep_guard`).
pub fn close_steps(h: &dyn Host, state: &mut State, keep_guard: bool) -> Closed {
    let mut c = Closed::default();
    release(h, &mount_roots(&state.steps));
    let mut i = state.steps.len();
    while i > 0 {
        i -= 1;
        let step = state.steps[i].clone();
        if matches!(step, Step::SetRo { .. }) {
            continue;
        }
        match undo(h, &step) {
            Ok(()) => {
                c.undone.push(step.undo_words());
                state.steps.remove(i);
                let _ = state.save(h, false);
            }
            Err(e) => c.problems.push((step.undo_words(), e)),
        }
    }
    if keep_guard {
        return c;
    }
    if !c.problems.is_empty() {
        for s in &state.steps {
            if matches!(s, Step::SetRo { .. }) {
                c.problems.push((
                    s.undo_words(),
                    "left read-only: something on it couldn't be closed".into(),
                ));
            }
        }
        return c;
    }
    let mut i = state.steps.len();
    while i > 0 {
        i -= 1;
        let step = state.steps[i].clone();
        match undo(h, &step) {
            Ok(()) => {
                c.undone.push(step.undo_words());
                state.steps.remove(i);
                let _ = state.save(h, false);
            }
            Err(e) => c.problems.push((step.undo_words(), e)),
        }
    }
    if state.steps.is_empty() {
        h.remove(&state.path);
    }
    c
}
