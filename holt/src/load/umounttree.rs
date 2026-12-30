//! `bko-holt umount-tree T` unmounts every mount at or under T that
//! /proc/self/mountinfo lists, each before the one it's on, and stops at the
//! first umount that fails (busy and the like).
//!
//! Load's close stage runs it where nothing is mounted at T itself:
//! `umount --recursive T` fails there with "not mounted".  Ubuntu Core's tree
//! is always so, as its four partitions are at snap-bootstrap's mount points
//! under T/run/mnt (load/snapcore.rs).  Any other tree is so when close runs
//! again, or after a stop before the mount stage: there may be nothing under T
//! either then, and that is success.

use crate::mounts::{Mount, parse_mountinfo};
use std::cmp::Reverse;
use std::collections::HashMap;

/// Those of MOUNTS at or under T, in the order they come off: the deepest in
/// the tree of mounts first, so each before the mount it's on, and of two
/// stacked at one path the top one.  Of two at the same depth the one listed
/// later is first.
///
/// T is compared as it's written, so it should have no end slash.
pub fn order<'a>(mounts: &'a [Mount], t: &str) -> Vec<&'a Mount> {
    // autorewritten
    let parent: HashMap<u32, u32> = mounts.iter().map(|m| (m.id, m.parent)).collect();
    // The length of the way up from M.  The longest there can be has every
    // mount and a parent that isn't listed; a cycle is cut off there.
    let depth = |m: &Mount| {
        std::iter::successors(Some(m.id), |id| {
            parent.get(id).copied().filter(|up| up != id)
        })
        .take(mounts.len() + 1)
        .count()
    };
    let at_or_under = |m: &&Mount| {
        m.target
            .strip_prefix(t)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut found: Vec<&Mount> = mounts.iter().rev().filter(at_or_under).collect();
    // A stable sort: those at the same depth stay as they are, last listed first.
    found.sort_by_cached_key(|m| Reverse(depth(m)));
    found
}

/// Unmounts what's at or under T, and gives back the paths in the order they
/// were unmounted.  READ gives mountinfo's text, UMOUNT unmounts what is at a
/// path.  The mounts are read again before each umount, as the one before may
/// have taken others with it (propagation).
///
/// # Errors
///
/// When T is / or not an absolute path, and at the first READ or UMOUNT that
/// fails.  Also when a mount is still there after its umount: without that,
/// it would be tried forever.
pub fn run(
    t: &str,
    mut read: impl FnMut() -> Result<String, String>,
    mut umount: impl FnMut(&str) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    // autorewritten
    // Nothing is left of /, so it's refused too.
    let t = t.trim_end_matches('/');
    if !t.starts_with('/') {
        return Err("umount-tree: the target is an absolute path other than /".into());
    }
    let mut done = Vec::new();
    let mut last = None;
    loop {
        let mounts = parse_mountinfo(&read()?);
        let Some(&next) = order(&mounts, t).first() else {
            return Ok(done);
        };
        // By its ID: another mount may have been under it at the same path.
        if last == Some(next.id) {
            return Err(format!(
                "{} is still mounted (mount {}) after umount said it wasn't",
                next.target, next.id
            ));
        }
        umount(&next.target)?;
        done.push(next.target.clone());
        last = Some(next.id);
    }
}

/// `bko-holt umount-tree T`, with ARGS what follows the subcommand's name.
/// Gives back the exit status: 0 also when nothing was mounted, 1 for a
/// failure, 2 for wrong usage.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let [t] = args else {
        eprintln!("usage: bko-holt umount-tree TARGET");
        return 2;
    };
    match run(t, mountinfo, umount) {
        Ok(done) => {
            if done.is_empty() {
                println!("umount-tree: nothing is mounted at or under {t}");
            }
            0
        }
        Err(e) => {
            eprintln!("bko-holt umount-tree: {e}");
            1
        }
    }
}

/// The text of this process's mountinfo.
fn mountinfo() -> Result<String, String> {
    const MOUNTINFO: &str = "/proc/self/mountinfo";
    crate::bytes::read_to_string_bounded(std::path::Path::new(MOUNTINFO), 16 << 20)
        .map_err(|e| format!("{MOUNTINFO}: {e}"))
}

/// Prints `umount P`, then runs it.  An error has what umount said on stderr, in
/// English whatever the locale.
fn umount(p: &str) -> Result<(), String> {
    // autorewritten
    println!("umount {}", super::shell_quote(p));
    let out = std::process::Command::new("umount")
        .arg(p)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("umount: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let failed = format!("umount {p} failed ({})", out.status);
    Err(match String::from_utf8_lossy(&out.stderr).trim() {
        "" => failed,
        why => format!("{failed}: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Ubuntu Core's tree after the boot stage: nothing at T, the four
    /// partitions under T/run/mnt, and a bind under one of them.
    const UC24: &str = "\
22 1 0:21 / / rw - tmpfs tmpfs rw
40 22 252:21 / /mnt/bko-target/run/mnt/data rw - ext4 /dev/vdb5 rw
41 22 252:19 / /mnt/bko-target/run/mnt/ubuntu-boot rw - ext4 /dev/vdb3 rw
42 22 252:20 / /mnt/bko-target/run/mnt/ubuntu-save rw - ext4 /dev/vdb4 rw
43 22 252:18 / /mnt/bko-target/run/mnt/ubuntu-seed rw - vfat /dev/vdb2 rw
44 40 0:5 / /mnt/bko-target/run/mnt/data/system-data/dev rw - devtmpfs udev rw
45 22 0:30 / /mnt/bko-target2 rw - tmpfs tmpfs rw
46 22 0:31 / /mnt/other rw - tmpfs tmpfs rw
";

    /// A fake system: its mountinfo, from which each umount takes the top
    /// mount at the path (and fails where BUSY says).
    struct Fake {
        lines: RefCell<Vec<String>>,
        busy: Option<&'static str>,
        calls: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(text: &str) -> Self {
            Self {
                lines: RefCell::new(text.lines().map(str::to_string).collect()),
                busy: None,
                calls: RefCell::new(vec![]),
            }
        }
        fn go(&self, t: &str) -> Result<Vec<String>, String> {
            run(
                t,
                || Ok(self.lines.borrow().join("\n")),
                |p| {
                    self.calls.borrow_mut().push(p.to_string());
                    if self.busy == Some(p) {
                        return Err(format!(
                            "umount {p} failed (exit status: 32): umount: {p}: target is busy."
                        ));
                    }
                    let mut l = self.lines.borrow_mut();
                    let ms = parse_mountinfo(&l.join("\n"));
                    let Some(top) = ms.iter().rposition(|m| m.target == p) else {
                        return Err(format!("umount: {p}: not mounted"));
                    };
                    if ms.iter().any(|m| m.parent == ms[top].id) {
                        return Err(format!("umount: {p}: target is busy."));
                    }
                    l.remove(top);
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn uc24_tree_without_a_root_mount() {
        let f = Fake::new(UC24);
        let d = f.go("/mnt/bko-target").unwrap();
        assert_eq!(d[0], "/mnt/bko-target/run/mnt/data/system-data/dev");
        assert_eq!(d.len(), 5, "{d:?}");
        assert_eq!(
            d[1..],
            [
                "/mnt/bko-target/run/mnt/ubuntu-seed",
                "/mnt/bko-target/run/mnt/ubuntu-save",
                "/mnt/bko-target/run/mnt/ubuntu-boot",
                "/mnt/bko-target/run/mnt/data"
            ]
        );
        // Only T's: not /mnt/bko-target2, not the rest.
        let left = f.lines.borrow().join("\n");
        assert!(
            left.contains("/mnt/bko-target2")
                && left.contains("/mnt/other")
                && !left.contains("/mnt/bko-target/"),
            "{left}"
        );
        // Run again (close again): nothing to do, and no umount.
        f.calls.borrow_mut().clear();
        assert!(f.go("/mnt/bko-target/").unwrap().is_empty());
        assert!(f.calls.borrow().is_empty());
    }

    #[test]
    fn root_mounted_tree_and_stacked_mounts() {
        let f = Fake::new(
            "22 1 0:21 / / rw - tmpfs tmpfs rw
50 22 253:1 / /mnt/bko-target rw - btrfs /dev/vdb3 rw
51 50 253:2 / /mnt/bko-target/boot rw - ext4 /dev/vdb1 rw
52 51 253:3 / /mnt/bko-target/boot/efi rw - vfat /dev/vdb2 rw
53 50 0:40 / /mnt/bko-target/home rw - btrfs /dev/vdb3 rw
54 53 0:41 / /mnt/bko-target/home rw - tmpfs tmpfs rw
55 50 0:42 / /mnt/bko-target/my\\040dir rw - tmpfs tmpfs rw
",
        );
        let d = f.go("/mnt/bko-target").unwrap();
        let at = |p: &str| d.iter().position(|x| x == p).unwrap();
        assert_eq!(d.len(), 6, "{d:?}");
        assert!(at("/mnt/bko-target/boot/efi") < at("/mnt/bko-target/boot"));
        assert_eq!(d.iter().filter(|x| *x == "/mnt/bko-target/home").count(), 2);
        assert!(d.contains(&"/mnt/bko-target/my dir".to_string()));
        assert_eq!(d.last().unwrap(), "/mnt/bko-target");
        assert_eq!(f.lines.borrow().len(), 1);
    }

    #[test]
    fn a_busy_mount_fails() {
        let mut f = Fake::new(UC24);
        f.busy = Some("/mnt/bko-target/run/mnt/ubuntu-save");
        let e = f.go("/mnt/bko-target").unwrap_err();
        assert!(e.contains("target is busy"), "{e}");
        // It stops there: ubuntu-boot and data stay mounted.
        assert_eq!(
            f.calls.borrow().last().unwrap(),
            "/mnt/bko-target/run/mnt/ubuntu-save"
        );
        assert!(
            f.lines
                .borrow()
                .join("\n")
                .contains("/mnt/bko-target/run/mnt/data rw")
        );
    }

    #[test]
    fn a_umount_that_does_nothing_fails_and_slash_is_refused() {
        let e = run("/mnt/bko-target", || Ok(UC24.into()), |_| Ok(())).unwrap_err();
        assert!(e.contains("is still mounted"), "{e}");
        assert!(run("/", || Ok(UC24.into()), |_| Ok(())).is_err());
        assert!(run("mnt", || Ok(UC24.into()), |_| Ok(())).is_err());
        assert!(
            run(
                "/mnt/bko-target",
                || Err("/proc/self/mountinfo: gone".into()),
                |_| Ok(())
            )
            .unwrap_err()
            .contains("gone")
        );
    }

    #[test]
    fn order_is_children_first() {
        let ms = parse_mountinfo(UC24);
        let o: Vec<&str> = order(&ms, "/mnt/bko-target")
            .iter()
            .map(|m| m.target.as_str())
            .collect();
        assert_eq!(
            o.first(),
            Some(&"/mnt/bko-target/run/mnt/data/system-data/dev")
        );
        assert_eq!(o.last(), Some(&"/mnt/bko-target/run/mnt/data"));
        assert!(!o.contains(&"/mnt/bko-target2"));
    }

    /// The subcommand: its usage, and a TARGET nothing is mounted at or
    /// under (read from this process's own mountinfo), which it leaves
    /// alone and says so.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_subcommand_on_a_tree_with_nothing_mounted() {
        assert_eq!(main(&[]), 2);
        assert_eq!(main(&["a".into(), "b".into()]), 2);
        let t = crate::testutil::TempDir::new("umount-tree-none");
        assert_eq!(
            main(&[t.path().join("t").to_string_lossy().into_owned()]),
            0
        );
    }
}
