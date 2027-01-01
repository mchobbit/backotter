//! The restore stage: `restic` or `rustic` run on the mounted tree.

use super::Builder;
use super::cmd::{Cmd, dq_escape};
use crate::json::Value;
use crate::load::shared::{Plan, glob_plain};
use crate::load::{RUN_DIR, shell_quote};
use crate::redact::address;

/// CMDS with ENV (an sftp repository's variables, `crate::sftp`, or
/// --repo-file's, `crate::repofile`, and the thread cap's, archcap.rs) added to
/// each step that runs the archiver (`Cmd::archiver`): the restore, its
/// msdosfs wrapper and `restore --help` check, the shared snapshots' and the
/// raw images' scripts.  Every step knows REPO, the address, if that may hold
/// a password (`Cmd::repo`).
pub(super) fn with_repo_env(mut cmds: Vec<Cmd>, env: &[(String, String)], repo: &str) -> Vec<Cmd> {
    // autoreviewed: original kept
    for c in cmds.iter_mut().filter(|c| c.archiver) {
        c.env.extend(env.iter().cloned());
    }
    if address::shown(repo) != repo {
        for c in &mut cmds {
            c.repo = Some(repo.to_string());
        }
    }
    cmds
}

/// What prints a message in a script, with VALUES in it (`dq_escape`d):
/// echo, or printf where one has a backslash, which dash's echo reads into
/// (`\c` ends the message there).
pub(crate) fn echo_for(values: &[&str]) -> &'static str {
    if values.iter().any(|v| v.contains('\\')) {
        "printf '%s\\n'"
    } else {
        "echo"
    }
}

/// Makes `RUN_DIR` in STEPS, which are to write there, once: whatever they have
/// already began so.
fn make_run_dir(steps: &mut Vec<Cmd>) {
    if steps.is_empty() {
        steps.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
    }
}

/// Whether one of GLOBS lets something through.
fn lets_some_through(globs: &[String]) -> bool {
    globs.iter().any(|g| !g.starts_with('!'))
}

/// For a restore by hand, a note for each path that GLOBS leave out whole, and
/// WHY; not one more for what is in it (`/**`): a directory's WHY says that.
fn whole_notes(globs: &[String], why: &str) -> Vec<Cmd> {
    let paths = globs.iter().filter(|g| !g.ends_with("/**"));
    let paths = paths.map(|g| glob_plain(g.trim_start_matches('!')));
    paths
        .map(|p| Cmd::note(format!("leave out {p} too ({why})")))
        .collect()
}

/// The backup tool's own files in the snapshot, never put in the tree,
/// whatever the layout given says.  A snapshot without them matches nothing.
/// A glob leaves out the one path it names, `/**` only what is under it
/// (rustic-bko 0.12.0+backotter.4 checked, oq12 review and
/// record-snaplayout.py), so both for a directory.  `HAS_RAW_VOLUMES`: their
/// images are under /.bko-holt.
fn own_globs(has_raw_volumes: bool) -> Vec<String> {
    // autorewritten
    use crate::luksfetch::{BKO_DIR, REPO_DIR, SOURCE_OPEN_PATH};
    let mut globs = vec![
        // The copies of the LUKS2 headers a dump kept (luksfetch.rs: key
        // material, fetched by `bko-holt luks-headers`), left out even when
        // this layout kept none (a stick's copy or a layout given by hand may
        // be another backup's than the snapshot's).
        format!("!{REPO_DIR}/**"),
        format!("!{REPO_DIR}"),
        // The machine's system.json, in every snapshot since open question 15
        // (snaplayout.rs).
        format!("!{}", crate::snaplayout::SYSTEM_PATH),
        // The opener's document a stick backup of stacked disks keeps beside
        // it (stick-stacks.md E3: a record of the backup, left out even when
        // /.bko-holt is restored).
        format!("!{SOURCE_OPEN_PATH}"),
    ];
    // The directory itself is the backup tool's staging, not the system's
    // (raw_globs leaves the raw partitions' directory out too): a file a later
    // backup run puts there that no glob names comes back otherwise (approved
    // 2026-12-10, stick-backup.md B6).
    if !has_raw_volumes {
        globs.extend([format!("!{BKO_DIR}/**"), format!("!{BKO_DIR}")]);
    }
    globs
}

/// Those of the raw volumes' and partitions' images, and which of the two there are.
struct RawGlobs {
    globs: Vec<String>,
    has_volumes: bool,
    has_partitions: bool,
}

impl RawGlobs {
    /// What is said of them.
    fn why(&self) -> &'static str {
        match (self.has_volumes, self.has_partitions) {
            (true, false) => "the raw volumes' images, written to their LVs after it",
            (true, true) => {
                "the raw volumes' and raw partitions' images, written to their LVs and partitions after it"
            }
            (false, _) => "the raw partitions' images, written to their partitions after it",
        }
    }
}

/// What the main restore leaves out, and lets through again: globs, by reason.
struct Globs {
    /// Boot environments that aren't mounted here.
    bes: Vec<String>,
    /// Aliases and shared snapshots, left out of the main restore; and let
    /// through again, the mount-point directories the aliases show, with what
    /// they hold under the mounts (stick-stacks.md E4: the source's times on
    /// openSUSE's /home, /var, ... under / rather than the mount stage's
    /// mkdir's; `MicroOS`'s slot's own /var and /usr/local, which only the alias
    /// shows).  Before what --pools, --reformat and the rest leave out, so that
    /// this stays out.
    btrfs: Vec<String>,
    has_alias_points: bool,
    /// Mount points below an alias are let through again (`Plan::globs`), or
    /// --reformat's likewise: positive globs too (audit meta-1).
    has_mounts_below: bool,
    /// Mounted snapshots are filled after the main restore.
    has_filled: bool,
    /// The pools --pools leaves untouched.
    pools: Vec<String>,
    /// What the backup has under an NTFS or exFAT left empty and not mounted
    /// (`left_empty_note`).
    windows: Vec<String>,
    /// With --reformat, a reformatted btrfs's aliases and snapshots.
    reformat: Vec<String>,
    /// A filesystem's second mount point (load/unlisted.rs).
    unlisted: Vec<String>,
    /// What was seen where a filesystem was hidden (load/elsewhere.rs).
    moved: Vec<String>,
    raw: RawGlobs,
    /// The save folder's work/, restored empty (load/puppy.rs).
    puppy: Vec<String>,
    /// .session/tempwork likewise (load/easyos.rs).
    easyos: Vec<String>,
    /// Live: p7's `work_etc` likewise (load/zimaos.rs).
    zimaos: Vec<String>,
    /// `.zfs` of a dataset with snapdir=visible, which a backup of the
    /// running system goes through (`load/zfs_be.rs`).
    snapdirs: Vec<String>,
    /// FreeBSD's UFS journals, each its new file system's own.
    journals: Vec<String>,
}

impl Globs {
    /// Those that load/landing.rs goes by.
    fn of_the_tree(&self) -> Vec<String> {
        // autorewritten
        [
            &self.btrfs[..],
            &self.pools,
            &self.windows,
            &self.reformat,
            &self.unlisted,
            &self.moved,
        ]
        .concat()
    }

    /// All, in the order that the archiver goes by.
    fn in_order(&self) -> Vec<String> {
        // autorewritten
        let mut all = [
            &self.bes[..],
            &self.of_the_tree(),
            &self.raw.globs,
            &self.puppy,
            &self.easyos,
            &self.zimaos,
            &own_globs(self.raw.has_volumes),
            &self.snapdirs,
            &self.journals,
        ]
        .concat();
        // A glob without `!` lets only what some glob lets through: `**`
        // first, once (illumos' BE globs may have it already).
        let lets_through = self.has_alias_points
            || self.has_mounts_below
            || lets_some_through(&self.moved)
            || lets_some_through(&self.unlisted);
        if lets_through && all.first().is_none_or(|g| g != "**") {
            all.insert(0, "**".into());
        }
        all
    }

    /// Whether they go on the command line (`--glob`), with no glob file to
    /// write: little but the backup tool's own files is left out.
    fn are_few(&self) -> bool {
        self.of_the_tree().is_empty()
            && self.raw.globs.is_empty()
            && self.puppy.is_empty()
            && self.easyos.is_empty()
    }

    /// What the plan says of the file of globs.
    fn why(&self) -> String {
        // autorewritten
        let is_reformat_first = self.btrfs.is_empty() && !self.reformat.is_empty();
        let mut why = format!(
            "left out of the restore{}: {}",
            if is_reformat_first {
                " (--reformat)"
            } else {
                ""
            },
            self.reasons().join("; ")
        );
        why += "; and the backup tool's own files: the machine's system.json and the disk opener's document (a stick's backup of stacked disks), records of the backup, not of the system, and any copies of LUKS2 headers a dump kept, which `bko-holt luks-headers` fetches for load to write back: key material, kept out of the tree, their directory with them";
        let others = [
            (
                !self.bes.is_empty(),
                "; and what the backup has of boot environments that aren't mounted here",
            ),
            (
                !self.snapdirs.is_empty(),
                "; and ZFS datasets' .zfs, their snapshots as snapdir=visible shows them: no file of theirs, and nothing can be written there",
            ),
            (
                self.has_filled,
                "; and what the mounted snapshots have that are filled after it",
            ),
            (
                !self.journals.is_empty(),
                "; and the journals of the source's UFS file systems (.sujournal): newfs made new ones, which the kernel writes to from the mount on",
            ),
            (
                !self.zimaos.is_empty(),
                "; and on ZimaOS what p7's work_etc has (overlayfs's scratch, which it wants empty at mount; the directory itself restored)",
            ),
        ];
        why.extend(others.iter().filter(|(is, _)| *is).map(|(_, text)| *text));
        why
    }

    /// The reasons why `are_few` isn't so, each kind of path that is left out
    /// with its own.
    fn reasons(&self) -> Vec<String> {
        // autorewritten
        let kinds = [
            (!self.btrfs.is_empty(), self.btrfs_why()),
            (!self.reformat.is_empty(), self.reformat_why()),
            (
                self.has_mounts_below,
                "what is mounted below an alias (another filesystem, another subvolume) restored all the same, the backup holding it there",
            ),
            (
                !self.pools.is_empty() || !self.windows.is_empty(),
                self.not_restored_why(),
            ),
            (!self.raw.globs.is_empty(), self.raw.why()),
            (
                !self.puppy.is_empty(),
                "what Puppy's save folder has in work/ (overlayfs's scratch, which it wants empty at mount; the directory itself restored)",
            ),
            (
                !self.easyos.is_empty(),
                "what EasyOS's .session/tempwork has (overlayfs's work directory, which it wants empty at mount; the directory itself restored)",
            ),
        ];
        let kinds = kinds.iter().filter(|(is, _)| *is);
        let mut reasons: Vec<String> = kinds.map(|(_, why)| (*why).to_string()).collect();
        if !self.unlisted.is_empty() || !self.moved.is_empty() {
            let alone = reasons.is_empty();
            reasons.push(self.twice_why(alone));
        }
        reasons
    }

    /// What is said of `btrfs`.
    fn btrfs_why(&self) -> &'static str {
        if self.has_alias_points {
            "btrfs subvolumes mounted elsewhere, seen again (aliases), but for the mount-point directories they show, with what those hold under the mounts (which the backup holds only there), and the contents of the shared snapshots, made after it"
        } else {
            "btrfs subvolumes mounted elsewhere, seen again (aliases), and the contents of the shared snapshots, made after it"
        }
    }

    /// What is said of `reformat`; beside `btrfs`, that it is another btrfs's.
    fn reformat_why(&self) -> &'static str {
        if self.btrfs.is_empty() {
            "btrfs subvolumes mounted elsewhere, seen again (aliases), and btrfs snapshots, which the new type can't hold as snapshots"
        } else {
            "of a btrfs that --reformat makes another type, its subvolumes mounted elsewhere, seen again (aliases), and its snapshots, which the new type can't hold as snapshots"
        }
    }

    /// What is said of `pools` and `windows`, paths whose filesystem isn't
    /// restored.
    fn not_restored_why(&self) -> &'static str {
        match (self.pools.is_empty(), self.windows.is_empty()) {
            (_, true) => "the files of the pools --pools leaves untouched",
            (true, false) => {
                "the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
            }
            (false, false) => {
                "the files of the pools --pools leaves untouched, and those under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
            }
        }
    }

    /// What is said of `unlisted` and `moved`; ALONE, with no other reason
    /// before it.
    fn twice_why(&self, alone: bool) -> String {
        // autorewritten
        if alone && self.moved.is_empty() && !lets_some_through(&self.unlisted) {
            return "what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other; this one stays an empty directory)".into();
        }
        let mut whys = Vec::new();
        if !self.unlisted.is_empty() {
            let but = if lets_some_through(&self.unlisted) {
                ", but not what is mounted below that, nor what the directory under it has"
            } else {
                ""
            };
            whys.push(format!("what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other){but}"));
        }
        if !self.moved.is_empty() {
            let but = if lets_some_through(&self.moved) {
                ", but not what is mounted below that again"
            } else {
                ""
            };
            whys.push(format!("what the backup has where another mount hid a filesystem, whose files are restored at its other place{but}"));
        }
        let and = if alone { "" } else { "and " };
        and.to_string() + &whys.join("; and ")
    }
}

impl Builder<'_> {
    /// The restore's exclusions for `left_empty_paths`: what the backup has
    /// under each, its directory kept.
    pub(crate) fn left_empty_globs(&self) -> Vec<String> {
        let literal = |p: &String| crate::load::shared::glob_literal(p.trim_end_matches('/'));
        let paths = self.left_empty_paths.iter();
        paths.map(|p| format!("!{}/**", literal(p))).collect()
    }

    /// The restore stage.
    pub(super) fn restore(&mut self) -> Vec<Cmd> {
        // autorewritten
        self.last.globs = self.tree_globs(&self.last.mounts);
        let Some(repo) = &self.opts.repo else {
            return self.by_hand_notes();
        };
        let (archiver, repo_env) = self.archiver_args(repo);
        // The raw volumes' dumps (rawvol.rs) write the image on standard
        // output, so they never take --json-progress: their prefix keeps
        // --no-progress.  The restores do under --json (holt-json.md, "What
        // differs under --json" 1): rustic-bko's status lines for the
        // events' progress, once a second.
        let with = |more: &[&str]| -> Vec<String> {
            let more = more.iter().map(ToString::to_string);
            archiver.iter().cloned().chain(more).collect()
        };
        let dump_prefix = with(&["--no-progress"]);
        let prefix = if self.opts.json {
            with(&["--json-progress", "--progress-interval", "1s"])
        } else {
            dump_prefix.clone()
        };
        let mut pre = self.profile_steps();
        self.check_archiver(&mut pre);
        let main = self.main_restore(&prefix, repo, &mut pre);
        if self.fam.is_some() {
            // The boot stage there reads nothing of the restored tree.  The
            // glob file (--pools) is written first there too.
            // (illumos' inactive boot environments, before all.)
            let mut out = self.be_remount_cmds();
            out.extend(pre);
            out.extend(self.msdosfs_roots_spared(main));
            out.extend(self.root_meta_cmds());
            return with_repo_env(out, &repo_env, repo);
        }
        // openKylin: the mount points the boot stage takes away, mounted
        // (load/ostree.rs).
        let mut out = self.ostree_absent_guards();
        out.extend(pre);
        out.extend(self.limits_off_in(crate::load::Stage::Restore));
        out.extend(self.shared_ro_off());
        out.push(main);
        self.shared_snapshots(&prefix, &mut out);
        // Thin snapshots and raw volumes (load/rawvol.rs), once their
        // origins' content is restored.
        self.thin_restore(&dump_prefix, &mut out);
        // Raw GPT partitions (load/rawvol.rs, crate::rawpart).
        self.rawpart_restore(&dump_prefix, &mut out);
        // The root's own metadata, which a snapshot of / has no node for
        // (load/rootmeta.rs), before the atimes are listed: the boot
        // stage's reads of / move its atime back too.
        out.extend(self.root_meta_cmds());
        // EasyOS: this restore put the running flags back as the snapshot
        // has them, so no times a reset saved before it count
        // (load/easyos.rs, `flags_refs`).
        out.extend(self.easyos_flags_clear());
        out.push(self.atimes_cmd(&self.opts.target, "before"));
        with_repo_env(out, &repo_env, repo)
    }

    /// What to know for a restore by hand (no --repo).
    fn by_hand_notes(&mut self) -> Vec<Cmd> {
        // autorewritten
        let mut notes = vec![Cmd::note(format!(
            "no --repo: restore the backup into {} yourself, leaving out {} (the backup tool's own files: the machine's system.json, the disk opener's document and any kept LUKS2 headers' copies, key material), then run `bko-holt load ... --only boot`",
            self.opts.target,
            crate::luksfetch::BKO_DIR
        ))];
        notes.extend(self.be_by_hand_note());
        notes.extend(self.thin_by_hand_note());
        notes.extend(self.rawpart_by_hand_note());
        notes.extend(self.root_meta_by_hand_note());
        // Every kind of path that `main_restore` leaves out, by name, so that a
        // new one doesn't build until it is given a note, or left out here.
        let Globs {
            // Their own notes, above.
            bes: _,
            raw: _,
            // The plan's notes name the aliases and snapshots (btrfsplan.rs,
            // reformat.rs), the pools (`Layout::only_pools`) and the empty
            // mount points (`left_empty_note`).  What is let through again
            // below an alias has no note.
            btrfs: _,
            has_alias_points: _,
            has_mounts_below: _,
            has_filled: _,
            reformat: _,
            pools: _,
            windows: _,
            unlisted,
            moved,
            puppy,
            easyos,
            zimaos,
            snapdirs,
            journals,
        } = self.globs();
        let kept_empty = [
            (
                puppy,
                "Puppy",
                "its save folder's work/ restored empty: overlayfs's scratch",
            ),
            (
                zimaos,
                "ZimaOS",
                "p7's work_etc restored empty: overlayfs's scratch",
            ),
            (
                easyos,
                "EasyOS",
                "its .session/tempwork restored empty: overlayfs's work directory",
            ),
        ];
        for (globs, os, why) in &kept_empty {
            notes.extend(globs.iter().map(|g| {
                let path = g.trim_start_matches('!');
                Cmd::note(format!("{os}: leave out {path} too ({why})"))
            }));
        }
        // A filesystem mounted at two paths (load/unlisted.rs): its
        // files restored at the one that holds them.
        let twice = unlisted.iter();
        let twice = twice.filter(|g| g.starts_with('!') || g.ends_with("/**"));
        notes.extend(twice.map(|g| {
            Cmd::note(match glob_plain(g).strip_prefix('!') {
                Some(g) => format!("leave out {g} too (a filesystem mounted at two paths, its files restored at the other: the plan's notes say which)"),
                None => format!("but restore {g} (it isn't what that filesystem has at the other)"),
            })
        }));
        // What the backup has where one was hidden (load/elsewhere.rs).
        let moved = moved.iter().filter(|g| g.ends_with("/**"));
        notes.extend(moved.map(|g| {
            Cmd::note(match glob_plain(g).strip_prefix('!') {
                Some(g) => format!("leave out {g} too (a filesystem was hidden there, whose files are restored at another place: the plan's notes say which)"),
                None => format!("but restore {g} (what was mounted there goes back onto that)"),
            })
        }));
        notes.extend(whole_notes(
            &snapdirs,
            "with all that is in it, for which rustic needs a second --glob, '!PATH/**' beside '!PATH'; a ZFS dataset's snapshots, as snapdir=visible shows them: nothing can be written there",
        ));
        notes.extend(whole_notes(
            &journals,
            "a UFS's journal: the new file system has its own, which the kernel writes to, and the backup's put over it can spoil other files",
        ));
        notes
    }

    /// The archiver and its options for REPO, as every command of the stage has
    /// them; and the variables it runs with (`with_repo_env`).
    fn archiver_args(&self, repo: &str) -> (Vec<String>, Vec<(String, String)>) {
        // autorewritten
        let mut args = vec![self.opts.archiver.clone()];
        // rustic-bko's empty profile (archprofile.rs), in every archiver
        // command of the stage: the restore, the shared snapshots', the raw
        // volumes' and partitions' dumps.
        args.extend(crate::load::archprofile::args(&self.opts.archiver));
        // An sftp repository is rustic-bko's opendal:sftp, its address and
        // key in variables every archiver step of the stage runs with
        // (crate::sftp).  --repo-file's is in no argument: the variable that
        // names the file (crate::repofile).
        let (repo_args, mut env) = crate::repofile::args(
            &self.opts.archiver,
            "--repository",
            repo,
            self.opts.repo_file.as_deref(),
            self.opts.ssh_key.as_deref(),
        );
        // The archiver's thread cap (archcap.rs, --archiver-threads): its
        // variables in every archiver step too; nothing without one.
        env.extend(crate::load::archcap::env(self.opts.archiver_threads));
        args.extend(repo_args);
        if let Some(file) = &self.opts.password_file {
            args.extend(["--password-file".into(), file.clone()]);
        }
        (args, env)
    }

    /// The empty profile, made before the stage's first archiver command (a
    /// dry run makes it in exec.rs, which writes no step's file).
    fn profile_steps(&self) -> Vec<Cmd> {
        let mut steps = Vec::new();
        if !crate::load::archprofile::args(&self.opts.archiver).is_empty() {
            make_run_dir(&mut steps);
            steps.push(
                Cmd::write_file(&crate::load::archprofile::path(), String::new()).why("an empty profile for the archiver: rustic-bko reads this one alone, not the machine's (/etc/rustic, root's own), whose hooks and restore options would apply"),
            );
        }
        steps
    }

    /// Checks, in PRE, that the archiver has what this layout's btrfs needs:
    /// --exact for shared snapshots, --target-metadata where an alias is left
    /// out.  The message names 0.11.4+backotter.11: before it, --clone-from into
    /// a snapshot inside the subvolume cloned from (`CachyOS`'s and Fedora's
    /// @/.snapshots/N) could empty a file there of the snapshot's size.
    fn check_archiver(&self, pre: &mut Vec<Cmd>) {
        // autorewritten
        let mut plans = self.btrfs.values();
        let has_snapshots = plans.any(|p| !p.shared.is_empty() || !p.filled.is_empty());
        let has_aliases = self.btrfs.values().any(|p| !p.aliases.is_empty());
        let need = [
            (has_snapshots, "--exact"),
            (has_aliases, "--target-metadata"),
        ];
        let need: Vec<&str> = need.iter().filter(|n| n.0).map(|n| n.1).collect();
        if need.is_empty() {
            return;
        }
        make_run_dir(pre);
        let help = format!("{RUN_DIR}/restore.help");
        let checks = need.iter().map(|f| format!("grep -q -- '{f}' {help}"));
        let checks = checks.collect::<Vec<_>>().join(" && ");
        let need = need.join(" and ");
        let archiver = &self.opts.archiver;
        let script = format!(
            "{} restore --help > {help} 2>&1; {checks} || {{ {} \"{} has no restore {need}, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\" >&2; exit 1; }}",
            shell_quote(archiver),
            echo_for(&[archiver]),
            dq_escape(archiver)
        );
        pre.push(
            Cmd::new(&["sh", "-c", &script])
                .why(format!(
                    "the archiver's restore {need}, for the btrfs snapshots and aliases"
                ))
                // It runs the archiver (holt-json.md: the plan's `archiver`).
                .archiver(),
        );
    }

    /// The restore of the tree by PREFIX, the archiver from REPO; in PRE, the
    /// file of globs that it needs.
    fn main_restore(&mut self, prefix: &[String], repo: &str, pre: &mut Vec<Cmd>) -> Cmd {
        // autorewritten
        let mut argv = prefix.to_vec();
        // The target's root gets the snapshot's root's metadata (owner,
        // mode, times, extended attributes, ACLs, flags), set last, whatever
        // is in it.  A fresh root (a new file system's, with only mount
        // points below it) got it without the flag; a restore run again on
        // a root it already filled (Go on after a reboot, J14, or Try again
        // after a failed restore) didn't, and kept the times its own writes
        // and listings gave it.  Also where a btrfs alias is left out, whose
        // root the backup holds only so.
        argv.extend(["restore", "--numeric-id", "--target-metadata"].map(str::to_string));
        let globs = self.globs();
        let all = globs.in_order();
        if globs.are_few() {
            argv.extend(all.into_iter().flat_map(|g| ["--glob".to_string(), g]));
        } else {
            make_run_dir(pre);
            let file = format!("{RUN_DIR}/restore.globs");
            let lines = all.iter().map(|g| format!("{g}\n")).collect();
            pre.push(Cmd::write_file(&file, lines).why(globs.why()));
            argv.extend(["--glob-file".into(), file]);
        }
        argv.extend([self.opts.snapshot.clone(), self.opts.target.clone()]);
        self.note_restore_options(&argv);
        // rustic-bko's --strict-exit, as its environment variable: the
        // restore exits 1 when it couldn't set metadata or make a special
        // file, as restic-bko does, where by default it only warns, and this
        // stage would pass.  An archiver that predates the option
        // (0.11.4+backotter.8) ignores the variable; the plan refuses one
        // (plan.rs `archiver_lacks`).
        self.note_restore_options(&["--strict-exit".to_string()]);
        Cmd {
            env: vec![("RUSTIC_STRICT_EXIT".to_string(), "true".to_string())],
            ..Cmd::new(&argv)
        }
        .why(format!(
            "snapshot {} of {}, with BackOtter's restore flags",
            self.opts.snapshot,
            address::shown(repo)
        ))
        .archiver()
    }

    /// What the main restore leaves out, and lets through again.
    fn globs(&self) -> Globs {
        // autorewritten
        let plans = || self.btrfs.values();
        let mut btrfs: Vec<String> = plans().flat_map(Plan::globs).collect();
        let mount_points = self.tree_mount_points();
        let alias_points: Vec<String> = plans()
            .flat_map(|p| p.alias_mount_point_globs(&mount_points))
            .collect();
        let has_alias_points = !alias_points.is_empty();
        // What the aliases' and shared snapshots' exclusions leave out below
        // those directories stays out, and a directory below that comes
        // through again: each glob after those of the paths above it.
        let ordered = crate::load::shared::let_through_in_order(&btrfs, alias_points);
        btrfs.extend(ordered);
        let reformat = self.layout.arr(&["load_reformat", "restore_globs"]).iter();
        let reformat: Vec<String> = reformat
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let globs = Globs {
            bes: self.be_globs(),
            btrfs,
            has_alias_points,
            has_mounts_below: plans().any(Plan::lets_through) || lets_some_through(&reformat),
            has_filled: plans().any(|p| !p.filled.is_empty()),
            pools: self.left_out_pool_globs(),
            windows: self.left_empty_globs(),
            reformat,
            unlisted: self.unlisted_globs.clone(),
            moved: self.moved_globs.clone(),
            raw: RawGlobs {
                globs: self.raw_globs(),
                has_volumes: self.has_raw_volumes(),
                has_partitions: !crate::rawpart::of_layout(&self.layout.v).is_empty(),
            },
            puppy: self.puppy_restore_globs(),
            easyos: self.easyos_restore_globs(),
            zimaos: self.zimaos_restore_globs(),
            snapdirs: self.snapdir_globs(),
            journals: crate::other::freebsd::journal_paths(&self.layout.v)
                .iter()
                .map(|p| format!("!{}", crate::load::shared::glob_literal(p)))
                .collect(),
        };
        debug_assert_eq!(
            globs.of_the_tree(),
            self.last.globs,
            "load/landing.rs goes by these"
        );
        globs
    }

    /// The long options of ARGV, an archiver `restore`, into
    /// `restore_options`, each once.
    pub(super) fn note_restore_options(&mut self, argv: &[String]) {
        for a in argv.iter().filter(|a| a.starts_with("--")) {
            if !self.restore_options.contains(a) {
                self.restore_options.push(a.clone());
            }
        }
    }
}
