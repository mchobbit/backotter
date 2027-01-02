//! Access times set back after the restore, and kept while the boot stage
//! works.

use super::Builder;
use super::cmd::Cmd;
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
/// `st_dev`): never the boot stage's binds of the rescue system's /dev and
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
/// (`-mindepth 1`: T/run itself and `RUN_KEEP`'s directory are the main
/// list's).
pub(crate) fn atimes_cmd_in(
    t: &str,
    what: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    // autoreviewed: original kept
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    atimes_script(RUN_DIR, &exe, t, what, prune, dirs, run_keep)
}

/// The `find` of `atimes_cmd_in`'s listing (one, or a group of two with
/// DIRS), unsorted.
fn atimes_find(t: &str, prune: &[String], dirs: &[String], run_keep: Option<&str>) -> String {
    // autorewritten
    let under = |p: &str| shell_quote(&format!("{t}/{p}"));
    let run = match run_keep {
        Some(keep) => format!(
            "\\( -path {} ! -path {} ! -path {} \\)",
            under("run/*"),
            under(&format!("run/{keep}")),
            under(&format!("run/{keep}/*"))
        ),
        None => format!("-path {}", under("run")),
    };
    let more = prune
        .iter()
        .map(|p| format!(" -o -path {}", shell_quote(p)));
    let find = format!(
        "find {} \\( -path {} -o -path {} -o -path {} -o {run}{} \\) -prune -o -printf '%A@\\t%p\\0'",
        shell_quote(t),
        under("dev"),
        under("proc"),
        under("sys"),
        more.collect::<String>()
    );
    if dirs.is_empty() {
        return find;
    }
    let dirs: Vec<String> = dirs.iter().map(|d| shell_quote(d)).collect();
    format!(
        "{{ {find}; find {} -maxdepth 0 -printf '%A@\\t%p\\0'; }}",
        dirs.join(" ")
    )
}

/// `atimes_cmd_in`'s listing: every record, sorted for `comm`, on stdout.
pub(crate) fn atimes_list(
    t: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    // autoreviewed: original kept
    format!(
        "{} | LC_ALL=C sort -z",
        atimes_find(t, prune, dirs, run_keep)
    )
}

/// A directory of the target that `atimes_cmd_in` lists apart (F4).
struct Apart {
    /// Its path, and that quoted.
    dir: String,
    quoted: String,
    /// What of it the main list has.  With `RUN_KEEP`, `T/run/RUN_KEEP`; and
    /// T/run itself is the main list's then.
    main: Option<String>,
    /// Its list, and that while it is written, quoted.
    list: String,
    part: String,
}

impl Apart {
    /// Those of T, with their lists in RUN.
    fn all(run: &str, t: &str, run_keep: Option<&str>) -> [Self; 2] {
        // autorewritten
        let apart = |name: &str, main: Option<String>| {
            let dir = format!("{t}/{name}");
            let list = format!("{run}/atimes.before.{name}.gz");
            Self {
                quoted: shell_quote(&dir),
                dir,
                main,
                part: shell_quote(&format!("{list}.part")),
                list: shell_quote(&list),
            }
        };
        let keep = run_keep.map(|k| format!("{t}/run/{k}"));
        [apart("dev", None), apart("run", keep)]
    }

    /// bash: whether it is on T's own file system, the `$tdev` the script
    /// set: what the restore put there, not a mount over it.
    fn is_here(&self) -> String {
        format!(
            "{{ [ -n \"$tdev\" ] && [ \"$(find {} -maxdepth 0 -printf %D 2>/dev/null)\" = \"$tdev\" ]; }}",
            self.quoted
        )
    }

    /// bash: the records of it and of all below it on T's file system, sorted:
    /// `-xdev` doesn't go into a mount, and the loop drops the record of the
    /// mount point itself (its `st_dev` is the mount's).  Of one that the main
    /// list has a part of, neither itself nor that part and what is below it.
    /// `find`'s status is ignored, as the main listing's is.
    fn records(&self) -> String {
        // autorewritten
        let skip = self
            .main
            .as_ref()
            .map(|main| format!(" -mindepth 1 -path {} -prune -o", shell_quote(main)));
        format!(
            "{{ find {} -xdev{} -printf '%D\\t%A@\\t%p\\0'; true; }} | ( LC_ALL=C; while IFS= read -r -d '' r; do if [ \"${{r%%$'\\t'*}}\" = \"$tdev\" ]; then printf '%s\\0' \"${{r#*$'\\t'}}\"; fi; done ) | LC_ALL=C sort -z",
            self.quoted,
            skip.unwrap_or_default()
        )
    }

    /// bash: writes its list, if it is here.
    fn write(&self) -> String {
        let (here, records) = (self.is_here(), self.records());
        let Self { list, part, .. } = self;
        format!(
            "{{ ! {here} || {{ {records} | gzip -1 > {part} && mv -f {part} {list} || {{ rm -f {part}; false; }}; }}; }}"
        )
    }

    /// bash: the records of its list that changed since, if it has one.
    fn changed(&self) -> String {
        let (here, records, list) = (self.is_here(), self.records(), &self.list);
        let said = shell_quote(&format!(
            "atimes: {}: its atimes not put back: it is not on the restored file system now",
            self.dir
        ));
        format!(
            "if [ ! -f {list} ]; then :; elif {here}; then gzip -dc {list} | LC_ALL=C comm -z -23 - <({records}); else printf '%s\\n' {said} >&2; fi"
        )
    }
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
    // autorewritten
    let in_run = |name: &str| shell_quote(&format!("{run}/{name}"));
    let list = in_run("atimes.before.gz");
    let part = in_run("atimes.before.gz.part");
    let [dev, run_dir] = Apart::all(run, t, run_keep);
    // T's st_dev, which an apart directory must be on to be listed.
    let start = format!(
        "set -o pipefail; tdev=$(find {} -maxdepth 0 -printf %D 2>/dev/null); ",
        shell_quote(t)
    );
    if !matches!(what, "before" | "if-missing") {
        return format!(
            "{start}{{ {} && {} && gzip -dc {list} | LC_ALL=C comm -z -23 - <({}); }} | {} atimes-back",
            dev.changed(),
            run_dir.changed(),
            atimes_list(t, prune, dirs, run_keep),
            shell_quote(exe)
        );
    }
    // The lists a "before" may find: an older bko-holt's, the main one, and
    // every apart one, `RUN_KEEP` or not.
    let (older, older_after) = (in_run("atimes.before"), in_run("atimes.after"));
    let found = [
        &older,
        &older_after,
        &list,
        &part,
        &dev.list,
        &dev.part,
        &run_dir.list,
        &run_dir.part,
    ]
    .map(String::as_str);
    let write = format!(
        "mkdir -p -m 700 {} && rm -f {} && {{ {{ {}; true; }} | LC_ALL=C sort -z | gzip -1 > {part} && {} && {} && mv -f {part} {list} || {{ rm -f {part}; false; }}; }}",
        shell_quote(run),
        found.join(" "),
        atimes_find(t, prune, dirs, run_keep),
        dev.write(),
        run_dir.write()
    );
    if what == "before" {
        format!("{start}{write}")
    } else {
        format!("{start}[ -s {list} ] || {{ {write}; }}")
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
        // autorewritten
        let t = &self.opts.target;
        let mut out = Vec::new();
        let shared = self.btrfs.values().flat_map(|p| &p.shared);
        for x in shared.filter(|x| !x.in_row) {
            let at = format!("{t}{}", x.backup);
            if x.readonly {
                out.push(at);
            } else {
                let nested = x.children.iter().filter(|c| c.readonly);
                out.extend(nested.map(|c| format!("{at}/{}", c.rest)));
            }
        }
        out
    }

    /// Every mount the mount stage makes, as a path of the restored system
    /// (`/` for the root).
    pub(super) fn tree_mount_points(&self) -> Vec<String> {
        let dirs = self.mount_points.iter();
        let below = dirs.filter_map(|d| d.strip_prefix(self.opts.target.as_str()));
        below
            .map(|p| if p.is_empty() { "/" } else { p }.to_string())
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
        // autorewritten
        let v = &self.layout.v;
        let keep = if crate::load::snapcore::of(v).is_some() {
            Some("mnt")
        } else if crate::load::tinyhat::of(v).is_some() {
            Some("tinyhat")
        } else if crate::load::puppy::of(v).is_some() {
            Some("puppy")
        } else if crate::load::easyos::of(v).is_some() {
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
        // autorewritten
        if self.layout.str_at(&["boot", "initramfs", "generator"]) != Some("dracut") {
            return None;
        }
        let mut mounts = self.layout.arr(&["storage", "mounts"]).iter();
        let root = mounts.find(|m| m.get_str("target") == Some("/"))?;
        let source = root.get_str("options")?;
        let has = |option: &str| source.split(',').any(|o| o == option);
        let atime = if has("noatime") {
            "noatime"
        } else if has("relatime") {
            "atime,relatime"
        } else {
            "atime,strictatime"
        };
        let dirs = if has("nodiratime") { ",nodiratime" } else { "" };
        let options = format!("remount,{atime}{dirs}");
        Some(Cmd::new(&["mount", "-o", &options, t]).why(format!(
            "/ with the source's atime options ({source}), for host-only dracut's rootflags="
        )))
    }
}
