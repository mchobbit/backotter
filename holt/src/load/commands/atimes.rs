//! Access times set back after the restore, and kept while the boot stage
//! works.

use super::Builder;
use super::cmd::Cmd;
use super::names::s;
use crate::load::{RUN_DIR, shell_quote};

/// Every path's atime under the target, T/dev and T/run listed apart (see
/// below), T/proc and T/sys left out: "before" lists them, compressed, to
/// `RUN_DIR/atimes.before.gz` (the restore stage, right after the archiver:
/// nothing has read the tree yet); "if-missing" does so unless it's done
/// (boot, after a restore made some other way); "restore" lists them again
/// and puts back each that changed with `bko-holt atimes-back`
/// (atimesback.rs: one utimensat a path, a symlink's own atime, what is gone
/// skipped, an immutable or append-only one's flags off for the moment),
/// which reads `comm`'s records of the paths whose atime moved.  What PRUNE
/// names is left out, with all below it.
///
/// The restored T/dev and T/run (the source's own, under the devtmpfs and
/// tmpfs a running system mounts there: Debian's dev/fd and dev/std*
/// symlinks, run/shm; F4, docs/design/stick-stacks.md) are listed apart,
/// each to its own `RUN_DIR/atimes.before.NAME.gz` (`atimes_apart`), and
/// only where the directory is on T's own file system (`find`'s `%D`, the
/// st_dev): never the boot stage's binds of the rescue system's /dev and
/// /run over them, nor a mount below them (`-xdev`, and no record of a
/// mount point itself: load's tree ESPs at run/bko-esp, `TrueNAS`'s boot
/// environments at run/bko-be).  "restore" puts one back only when its
/// list was made and its directory is T's again (a list made by an older
/// bko-holt, or while it wasn't, is no list, and the directory is then left
/// unread, as before); a list made whose directory isn't T's own now
/// (mounted over, or gone) is said on stderr, one line, and left.  T/proc
/// and T/sys are left out as they were.
///
/// The order of the reads: "before" lists the main tree first, then the
/// apart ones (T/run itself, with `RUN_KEEP`, is the main list's, recorded
/// before T/run's apart listing reads it); "restore" lists the apart ones
/// first, so that atimes-back sets none of T/run's records before every
/// listing that reads T/run is done (the main one's records go to
/// atimes-back only once its `sort` has all of them).
///
/// The lists are in RAM (`RUN_DIR`, a tmpfs that is 10 % of RAM on the Linux
/// rescue image) and a million-file tree's is some 200 MiB, so the before
/// list is kept `gzip -1`ed (some 12 times smaller; gzip is on every Linux
/// load runs on, busybox's too), and the after list is never a file: it goes
/// from `sort` straight into `comm` (bash's process substitution).  The
/// order of the reads is as with a file: `sort` writes nothing until `find`
/// is done, so every read of the after listing (its readdirs move directory
/// atimes) is over before `comm` has a record for atimes-back.
///
/// The before list is written to a `.part` file and renamed, under
/// `pipefail`, so a `sort` or `gzip` that fails (ENOSPC) fails the step and
/// leaves no list for "if-missing" to take as done (`find`'s own status is
/// ignored, as it always was: a btrfs loop it won't go into is an error to
/// it).  The apart lists are written before the main list is renamed, each
/// the same way, so the main list's being there says they are done too.
/// "if-missing" finds only a list of its own restore's: any other is gone
/// before the boot stage's first step (load/kept.rs).  Its own
/// stays after a boot stage that ended, for one run again: what read the
/// tree since (load's own look at it as the stage ended, for one) changed
/// atimes that a new list would take for the source's.
/// "restore" fails on a list missing, cut short or damaged (gzip's CRC); an
/// after list cut short only sends atimes-back more records, each set to
/// the atime the restore gave it.  "before" also removes the uncompressed
/// lists an older bko-holt left in `RUN_DIR`.  Every form needs bash
/// (`Builder::atimes_cmd`).
///
/// DIRS are directories listed by name, beside what `find` comes to from T:
/// the mount points a btrfs subvolume shows bare where it appears again
/// below itself (`Builder::atime_dirs`).  `find` doesn't go into such a
/// loop, but openSUSE's setfiles and grub2-mkconfig do, in this stage (Q40
/// leap16; the user's decision, 2026-12-14).
///
/// With `RUN_KEEP` (a directory of T/run), that directory is
/// listed, not pruned with the rest of T/run: Ubuntu Core's whole tree is
/// in run/mnt (load/snapcore.rs), Tiny Hat's ESP and TINYHAT in run/tinyhat
/// (load/tinyhat.rs).  The rest of T/run is listed apart, as without
/// (`-mindepth 1`: T/run itself and RUN_KEEP's directory are the main
/// list's).
pub(crate) fn atimes_cmd_in(
    t: &str,
    what: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    atimes_script(RUN_DIR, &exe, t, what, prune, dirs, run_keep)
}

/// The `find` of `atimes_cmd_in`'s listing (one, or a group of two with
/// DIRS), unsorted.
fn atimes_find(t: &str, prune: &[String], dirs: &[String], run_keep: Option<&str>) -> String {
    let more: String = prune
        .iter()
        .map(|p| format!(" -o -path {}", shell_quote(p)))
        .collect();
    let qt = shell_quote(t);
    let run = if let Some(k) = run_keep {
        format!(
            "\\( -path {} ! -path {} ! -path {} \\)",
            shell_quote(&format!("{t}/run/*")),
            shell_quote(&format!("{t}/run/{k}")),
            shell_quote(&format!("{t}/run/{k}/*"))
        )
    } else {
        format!("-path {}", shell_quote(&format!("{t}/run")))
    };
    let mut find = format!(
        "find {qt} \\( -path {} -o -path {} -o -path {} -o {run}{more} \\) -prune -o -printf '%A@\\t%p\\0'",
        shell_quote(&format!("{t}/dev")),
        shell_quote(&format!("{t}/proc")),
        shell_quote(&format!("{t}/sys"))
    );
    if !dirs.is_empty() {
        let dirs: Vec<String> = dirs.iter().map(|d| shell_quote(d)).collect();
        find = format!(
            "{{ {find}; find {} -maxdepth 0 -printf '%A@\\t%p\\0'; }}",
            dirs.join(" ")
        );
    }
    find
}

/// `atimes_cmd_in`'s listing: every record, sorted for `comm`, on stdout.
pub(crate) fn atimes_list(
    t: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    format!(
        "{} | LC_ALL=C sort -z",
        atimes_find(t, prune, dirs, run_keep)
    )
}

/// The directories of T that `atimes_cmd_in` lists apart (F4), each as
/// (NAME, its path, what of it the main list has): dev, and run; with
/// RUN_KEEP, T/run/RUN_KEEP (and T/run itself) is the main list's.
fn atimes_apart(t: &str, run_keep: Option<&str>) -> Vec<(&'static str, String, Option<String>)> {
    vec![
        ("dev", format!("{t}/dev"), None),
        (
            "run",
            format!("{t}/run"),
            run_keep.map(|k| format!("{t}/run/{k}")),
        ),
    ]
}

/// bash: whether the directory D (quoted) is on T's own file system, the
/// `$tdev` the script set: what the restore put there, not a mount over it.
fn atimes_apart_here(qd: &str) -> String {
    format!(
        "{{ [ -n \"$tdev\" ] && [ \"$(find {qd} -maxdepth 0 -printf %D 2>/dev/null)\" = \"$tdev\" ]; }}"
    )
}

/// bash: the records of D (quoted) and of all below it on T's file system,
/// unsorted: `-xdev` doesn't go into a mount, and the loop drops the record
/// of the mount point itself (its st_dev is the mount's).  With MAIN (what
/// of D the main list has), neither D itself nor MAIN and what is below it.
/// `find`'s status is ignored, as the main listing's is.
fn atimes_apart_find(qd: &str, main: Option<&str>) -> String {
    let skip = main.map_or_else(String::new, |m| {
        format!(" -mindepth 1 -path {} -prune -o", shell_quote(m))
    });
    format!(
        "{{ find {qd} -xdev{skip} -printf '%D\\t%A@\\t%p\\0'; true; }} | ( LC_ALL=C; while IFS= read -r -d '' r; do if [ \"${{r%%$'\\t'*}}\" = \"$tdev\" ]; then printf '%s\\0' \"${{r#*$'\\t'}}\"; fi; done )"
    )
}

/// `atimes_cmd_in` with the list in RUN (a directory of the tests' own) and
/// EXE run as atimes-back's command (a stand-in in the tests).
pub(crate) fn atimes_script(
    run: &str,
    exe: &str,
    t: &str,
    what: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    let r = shell_quote(run);
    let b = shell_quote(&format!("{run}/atimes.before.gz"));
    let part = shell_quote(&format!("{run}/atimes.before.gz.part"));
    let find = atimes_find(t, prune, dirs, run_keep);
    // T's st_dev, which an apart directory must be on to be listed.
    let tdev = format!(
        "tdev=$(find {} -maxdepth 0 -printf %D 2>/dev/null); ",
        shell_quote(t)
    );
    let apart = atimes_apart(t, run_keep);
    // Every apart list a "before" may find, RUN_KEEP or not.
    let mut gone = String::new();
    for name in ["dev", "run"] {
        gone.push_str(&format!(
            " {} {}",
            shell_quote(&format!("{run}/atimes.before.{name}.gz")),
            shell_quote(&format!("{run}/atimes.before.{name}.gz.part"))
        ));
    }
    let mut write_apart = String::new();
    let mut back_apart = String::new();
    for (name, d, main) in &apart {
        let qd = shell_quote(d);
        let (bd, pd) = (
            shell_quote(&format!("{run}/atimes.before.{name}.gz")),
            shell_quote(&format!("{run}/atimes.before.{name}.gz.part")),
        );
        let (here, list) = (
            atimes_apart_here(&qd),
            atimes_apart_find(&qd, main.as_deref()),
        );
        let said = shell_quote(&format!(
            "atimes: {d}: its atimes not put back: it is not on the restored file system now"
        ));
        write_apart.push_str(&format!(
            "{{ ! {here} || {{ {list} | LC_ALL=C sort -z | gzip -1 > {pd} && mv -f {pd} {bd} || {{ rm -f {pd}; false; }}; }}; }} && "
        ));
        back_apart.push_str(&format!(
            "if [ ! -f {bd} ]; then :; elif {here}; then gzip -dc {bd} | LC_ALL=C comm -z -23 - <({list} | LC_ALL=C sort -z); else printf '%s\\n' {said} >&2; fi && "
        ));
    }
    let write = format!(
        "mkdir -p -m 700 {r} && rm -f {old} {oldafter} {b} {part}{gone} && {{ {{ {find}; true; }} | LC_ALL=C sort -z | gzip -1 > {part} && {write_apart}mv -f {part} {b} || {{ rm -f {part}; false; }}; }}",
        old = shell_quote(&format!("{run}/atimes.before")),
        oldafter = shell_quote(&format!("{run}/atimes.after")),
    );
    if what == "before" {
        format!("set -o pipefail; {tdev}{write}")
    } else if what == "if-missing" {
        format!("set -o pipefail; {tdev}[ -s {b} ] || {{ {write}; }}")
    } else {
        format!(
            "set -o pipefail; {tdev}{{ {back_apart}gzip -dc {b} | LC_ALL=C comm -z -23 - <({}); }} | {} atimes-back",
            atimes_list(t, prune, dirs, run_keep),
            shell_quote(exe)
        )
    }
}

/// For tests: every step of TEXT (`Cmd::shell`s) that names the atimes list
/// is run by bash (`Builder::atimes_cmd`: pipefail and the process
/// substitution are bash's), and there is one.
#[cfg(test)]
pub(crate) fn assert_atimes_by_bash(text: &str) {
    let steps: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with('#') && l.contains("atimes.before"))
        .collect();
    assert!(!steps.is_empty(), "no atimes step: {text}");
    for l in steps {
        assert!(l.starts_with("bash -c "), "{l}");
    }
}

impl Builder<'_> {
    /// The read-only shared snapshots, as paths in the target: made
    /// read-only in the restore stage, which nothing reads after.
    pub(crate) fn ro_shared(&self) -> Vec<String> {
        let t = &self.opts.target;
        self.btrfs
            .values()
            .flat_map(|p| p.shared.iter())
            .flat_map(|x| {
                let me = x.readonly.then(|| format!("{t}{}", x.backup));
                let kids = x
                    .children
                    .iter()
                    .filter(|c| c.readonly && !x.readonly)
                    .map(move |c| format!("{t}{}/{}", x.backup, c.rest));
                me.into_iter().chain(kids)
            })
            .collect()
    }

    /// Every mount the mount stage makes, as a path of the restored system
    /// (`/` for the root).
    pub(super) fn tree_mount_points(&self) -> Vec<String> {
        self.mount_points
            .iter()
            .filter_map(|d| d.strip_prefix(self.opts.target.as_str()))
            .map(|r| {
                if r.is_empty() {
                    "/".to_string()
                } else {
                    r.to_string()
                }
            })
            .collect()
    }

    /// The directories, as paths in the target, that the atimes' listing has
    /// to name because `find` won't come to them (`looped_mount_points`);
    /// those in a read-only shared snapshot are left out with it
    /// (`ro_shared`: no atime can be put back there).
    fn atime_dirs(&self) -> Vec<String> {
        let (t, ro) = (&self.opts.target, self.ro_shared());
        let mount_points = self.tree_mount_points();
        self.btrfs
            .values()
            .flat_map(|p| p.looped_mount_points(&mount_points))
            .map(|p| format!("{t}{p}"))
            .filter(|p| !ro.iter().any(|r| crate::load::shared::under_dir(p, r)))
            .collect()
    }

    /// `atimes_cmd_in` for this layout (Ubuntu Core's tree is under T/run/mnt,
    /// Tiny Hat's ESP and TINYHAT under T/run/tinyhat, Puppy's ESP under
    /// T/run/puppy).
    pub(crate) fn atimes(&self, t: &str, what: &str) -> String {
        let keep = if crate::load::snapcore::of(&self.layout.v).is_some() {
            Some("mnt")
        } else if crate::load::tinyhat::of(&self.layout.v).is_some() {
            Some("tinyhat")
        } else if crate::load::puppy::of(&self.layout.v).is_some() {
            Some("puppy")
        } else if crate::load::easyos::of(&self.layout.v).is_some() {
            Some("easyos")
        } else {
            None
        };
        atimes_cmd_in(t, what, &self.ro_shared(), &self.atime_dirs(), keep)
    }

    /// The step of `atimes` WHAT ("before", "if-missing" or "restore"), run
    /// with bash (pipefail, and the after list's process substitution).
    pub(crate) fn atimes_cmd(&self, t: &str, what: &str) -> Cmd {
        let why = match what {
            "before" => "the atimes the restore set, for boot to put back after its reads",
            "if-missing" => {
                "the restored atimes (the restore stage lists them), to put back after this stage's reads"
            }
            _ => "the atimes this stage's reads changed, put back",
        };
        Cmd::new(&["bash", "-c", &self.atimes(t, what)]).why(why)
    }

    /// The target's / remounted with the atime options the source's / was
    /// mounted with (the dump's storage.mounts), before dracut runs in the
    /// chroot.  Host-only dracut writes the root's mount options as it
    /// finds them (findmnt's OPTIONS for /) into the image's
    /// etc/cmdline.d/20-root-dev.conf as rootflags=, and the restored
    /// machine's initramfs then mounts / with them: whatever changed the
    /// rescue system's mount since the mount stage would last on the
    /// restored machine.  `BackShot1`'s diff remounts the target noatime and
    /// puts it back with remount,relatime, which a ZFS dataset ignores (it
    /// stays noatime, atime=off temporary): the Thinkpad's Ubuntu 26.10 on
    /// ZFS came back with rootflags=...,noatime,... and / noatime (run
    /// ubuntu-26.10-20261119-050205).  So `atime` with relatime or
    /// strictatime, which a ZFS dataset takes too; only the atime options:
    /// the rest of the root's options come from the same fstab line or
    /// dataset properties as the source's.  Only for dracut: no other
    /// generator records the root's options.
    pub(super) fn root_atime_remount(&self, t: &str) -> Option<Cmd> {
        if self.layout.str_at(&["boot", "initramfs", "generator"]) != Some("dracut") {
            return None;
        }
        let m = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target").as_deref() == Some("/"))?;
        let o = s(m, "options")?;
        let has = |x: &str| o.split(',').any(|y| y == x);
        let mut a = if has("noatime") {
            "noatime"
        } else if has("relatime") {
            "atime,relatime"
        } else {
            "atime,strictatime"
        }
        .to_string();
        if has("nodiratime") {
            a.push_str(",nodiratime");
        }
        Some(
            Cmd::new(&["mount", "-o", &format!("remount,{a}"), t]).why(format!(
                "/ with the source's atime options ({o}), for host-only dracut's rootflags="
            )),
        )
    }
}
