//! The restore stage: `restic` or `rustic` run on the mounted tree.

use super::Builder;
use super::cmd::{Cmd, dq_escape};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};
use crate::redact::address;

/// CMDS with ENV (an sftp repository's variables, crate::sftp, or
/// --repo-file's, crate::repofile, and the thread cap's, archcap.rs) added to each step that runs the archiver
/// (`Cmd::archiver`): the restore, its msdosfs wrapper and `restore
/// --help` check, the shared snapshots' and the raw images' scripts.  Every
/// step knows REPO, the address, if that may hold a password (`Cmd::repo`).
pub(super) fn with_repo_env(mut cmds: Vec<Cmd>, env: &[(String, String)], repo: &str) -> Vec<Cmd> {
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

impl Builder<'_> {
    /// The restore's exclusions for `left_empty_paths`: what the backup has
    /// under each, its directory kept.
    pub(crate) fn left_empty_globs(&self) -> Vec<String> {
        self.left_empty_paths
            .iter()
            .map(|p| {
                format!(
                    "!{}/**",
                    crate::load::shared::glob_literal(p.trim_end_matches('/'))
                )
            })
            .collect()
    }

    pub(super) fn restore(&mut self) -> Vec<Cmd> {
        self.last.globs = self.tree_globs(&self.last.mounts);
        let Some(repo) = &self.opts.repo else {
            let mut v = vec![Cmd::note(format!(
                "no --repo: restore the backup into {} yourself, leaving out {} (the backup tool's own files: the machine's system.json, the disk opener's document and any kept LUKS2 headers' copies, key material), then run `bko-holt load ... --only boot`",
                self.opts.target,
                crate::luksfetch::BKO_DIR
            ))];
            v.extend(self.be_by_hand_note());
            v.extend(self.thin_by_hand_note());
            v.extend(self.rawpart_by_hand_note());
            v.extend(self.root_meta_by_hand_note());
            v.extend(
                self.puppy_restore_globs()
                    .iter()
                    .map(|g| Cmd::note(format!("Puppy: leave out {} too (its save folder's work/ restored empty: overlayfs's scratch)", g.trim_start_matches('!')))),
            );
            v.extend(self.zimaos_restore_globs().iter().map(|g| {
                Cmd::note(format!(
                    "ZimaOS: leave out {} too (p7's work_etc restored empty: overlayfs's scratch)",
                    g.trim_start_matches('!')
                ))
            }));
            v.extend(
                self.easyos_restore_globs()
                    .iter()
                    .map(|g| Cmd::note(format!("EasyOS: leave out {} too (its .session/tempwork restored empty: overlayfs's work directory)", g.trim_start_matches('!')))),
            );
            // A filesystem mounted at two paths (load/unlisted.rs): its
            // files restored at the one that holds them.
            let twice = self.unlisted_globs.iter();
            v.extend(twice.filter(|g| g.starts_with('!') || g.ends_with("/**")).map(|g| {
                Cmd::note(match g.strip_prefix('!') {
                    Some(g) => format!("leave out {g} too (a filesystem mounted at two paths, its files restored at the other: the plan's notes say which)"),
                    None => format!("but restore {g} (it isn't what that filesystem has at the other)"),
                })
            }));
            // What the backup has where one was hidden (load/elsewhere.rs).
            let moved = self.moved_globs.iter().filter(|g| g.ends_with("/**"));
            v.extend(moved.map(|g| {
                Cmd::note(match g.strip_prefix('!') {
                    Some(g) => format!("leave out {g} too (a filesystem was hidden there, whose files are restored at another place: the plan's notes say which)"),
                    None => format!("but restore {g} (what was mounted there goes back onto that)"),
                })
            }));
            return v;
        };
        // rustic-bko's empty profile (archprofile.rs), in every archiver
        // command of the stage: the restore, the shared snapshots', the raw
        // volumes' and partitions' dumps.
        let profile = crate::load::archprofile::args(&self.opts.archiver);
        let mut a = vec![self.opts.archiver.clone()];
        a.extend(profile.iter().cloned());
        // An sftp repository is rustic-bko's opendal:sftp, its address and
        // key in variables every archiver step of the stage runs with
        // (crate::sftp, `with_repo_env`).  --repo-file's is in no argument:
        // the variable that names the file (crate::repofile).
        let (repo_args, mut repo_env) = crate::repofile::args(
            &self.opts.archiver,
            "--repository",
            repo,
            self.opts.repo_file.as_deref(),
            self.opts.ssh_key.as_deref(),
        );
        // The archiver's thread cap (archcap.rs, --archiver-threads): its
        // variables in every archiver step too; nothing without one.
        repo_env.extend(crate::load::archcap::env(self.opts.archiver_threads));
        a.extend(repo_args);
        if let Some(p) = &self.opts.password_file {
            a.extend(["--password-file".into(), p.clone()]);
        }
        // The raw volumes' dumps (rawvol.rs) write the image on standard
        // output, so they never take --json-progress: their prefix keeps
        // --no-progress.  The restores do under --json (holt-json.md, "What
        // differs under --json" 1): rustic-bko's status lines for the
        // events' progress, once a second.
        let mut dump_prefix = a.clone();
        dump_prefix.push("--no-progress".into());
        if self.opts.json {
            a.extend([
                "--json-progress".into(),
                "--progress-interval".into(),
                "1s".into(),
            ]);
        } else {
            a.push("--no-progress".into());
        }
        let prefix = a.clone();
        a.extend(["restore".into(), "--numeric-id".into()]);
        // Aliases and shared snapshots left out of the main restore, the
        // pools --pools leaves untouched, and with --reformat, a reformatted
        // btrfs's aliases and snapshots.
        let mut globs: Vec<String> = self
            .btrfs
            .values()
            .flat_map(crate::load::shared::Plan::globs)
            .collect();
        // The mount-point directories the aliases show, and what they hold
        // under the mounts, let through again (stick-stacks.md E4: the
        // source's times on openSUSE's /home, /var, ... under / rather than
        // the mount stage's mkdir's; MicroOS's slot's own /var and
        // /usr/local, which only the alias shows), right after the
        // aliases' exclusions, so that what --pools, --reformat and the
        // rest leave out after them stays out.
        let mount_points = self.tree_mount_points();
        let alias_mps: Vec<String> = self
            .btrfs
            .values()
            .flat_map(|p| p.alias_mount_point_globs(&mount_points))
            .collect();
        let alias_mps_any = !alias_mps.is_empty();
        // What the aliases' and shared snapshots' exclusions leave out below
        // those directories stays out, and a directory below that comes
        // through again: each glob after those of the paths above it.
        // Mount points below an alias let through again (Plan::globs), and
        // --reformat's likewise: positive globs too (audit meta-1).
        let mounts_let_through = self
            .btrfs
            .values()
            .any(crate::load::shared::Plan::lets_through)
            || self
                .layout
                .arr(&["load_reformat", "restore_globs"])
                .iter()
                .filter_map(Value::as_str)
                .any(|g| !g.starts_with('!'));
        let ordered = crate::load::shared::let_through_in_order(&globs, alias_mps);
        globs.extend(ordered);
        let mut pool_globs = self.left_out_pool_globs();
        let pools_left_out = !pool_globs.is_empty();
        // What the backup has under an NTFS or exFAT left empty and not
        // mounted (`left_empty_note`): with the pools' exclusions, which it
        // is like (a path whose filesystem isn't restored).
        let empty_globs = self.left_empty_globs();
        let windows_left_out = !empty_globs.is_empty();
        pool_globs.extend(empty_globs);
        let reformat_globs: Vec<String> = self
            .layout
            .arr(&["load_reformat", "restore_globs"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let raw_globs = self.raw_globs();
        // Puppy (load/puppy.rs): the save folder's work/ restored empty;
        // EasyOS (load/easyos.rs): its .session/tempwork likewise.
        let easyos_globs = self.easyos_restore_globs();
        let easyos_scratch = !easyos_globs.is_empty();
        let mut puppy_globs = self.puppy_restore_globs();
        puppy_globs.extend(easyos_globs);
        // The backup tool's own files in the snapshot, never put in the
        // tree, whatever the layout given says: the copies of the LUKS2
        // headers a dump kept (luksfetch.rs: key material, fetched by
        // `bko-holt luks-headers`) with their directory, left out even when
        // this layout kept none (a stick's copy or a layout given by hand
        // may be another backup's than the snapshot's); the machine's
        // system.json, in every snapshot since open question 15
        // (snaplayout.rs); the opener's document a stick backup of stacked
        // disks keeps beside it (stick-stacks.md E3: a record of the backup,
        // left out even when /.bko-holt is restored); and /.bko-holt with
        // all that is under it when no raw volume is under it
        // (raw_globs leaves the raw partitions' directory out too):
        // the backup tool's staging, not the system's (a glob leaves out
        // the one path it names, `/**` only what is under it; rustic-bko
        // 0.12.0+backotter.4 checked, oq12 review and record-snaplayout.py),
        // so both, as for the headers' directory: a file a later backup run
        // puts there that no glob names comes back otherwise (approved
        // 2026-12-10, stick-backup.md B6).
        // A snapshot without them matches nothing.  When nothing else is
        // left out, they go on the command line (`--glob`), with no glob
        // file to write; else in the glob file with the rest.
        let mut bko_globs: Vec<String> = vec![
            format!("!{}/**", crate::luksfetch::REPO_DIR),
            format!("!{}", crate::luksfetch::REPO_DIR),
            format!("!{}", crate::snaplayout::SYSTEM_PATH),
            format!("!{}", crate::luksfetch::SOURCE_OPEN_PATH),
        ];
        if !self.has_raw_volumes() {
            bko_globs.push(format!("!{}/**", crate::luksfetch::BKO_DIR));
            bko_globs.push(format!("!{}", crate::luksfetch::BKO_DIR));
        }
        // `.zfs` of a dataset with snapdir=visible, which a backup of the
        // running system goes through (load/zfs_be.rs).
        let snapdir_globs = self.snapdir_globs();
        let snapdirs = !snapdir_globs.is_empty();
        bko_globs.extend(snapdir_globs);
        // FreeBSD's UFS journals, each its new file system's own.
        let journals = crate::other::freebsd::journal_paths(&self.layout.v);
        let journals_any = !journals.is_empty();
        bko_globs.extend(
            journals
                .iter()
                .map(|p| format!("!{}", crate::load::shared::glob_literal(p))),
        );
        let be_globs = self.be_globs();
        let bes = !be_globs.is_empty();
        // A filesystem's second mount point (load/unlisted.rs), and what was
        // seen where one was hidden (load/elsewhere.rs).
        let twice_globs = [&self.unlisted_globs[..], &self.moved_globs].concat();
        let only_twice = !twice_globs.is_empty()
            && globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && puppy_globs.is_empty();
        let only_bko = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && puppy_globs.is_empty()
            && twice_globs.is_empty();
        let only_puppy = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && !puppy_globs.is_empty();
        let args_only = only_bko;
        let only_raw = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && !raw_globs.is_empty();
        let only_pools = globs.is_empty() && !pool_globs.is_empty() && reformat_globs.is_empty();
        let only_reformat = globs.is_empty() && pool_globs.is_empty();
        let twice_any = !twice_globs.is_empty();
        globs.extend(pool_globs);
        globs.extend(reformat_globs);
        globs.extend(twice_globs);
        debug_assert_eq!(globs, self.last.globs, "load/landing.rs goes by these");
        globs.extend(raw_globs);
        globs.extend(puppy_globs);
        // ZimaOS (load/zimaos.rs), live: p7's work_etc restored empty.
        let zimaos_globs = self.zimaos_restore_globs();
        let zimaos_any = !zimaos_globs.is_empty();
        globs.extend(zimaos_globs);
        globs.extend(bko_globs);
        globs.splice(0..0, be_globs);
        // A glob without `!` lets only what some glob lets through: `**`
        // first, once (illumos' BE globs may have it already).
        let below_moved = self.moved_globs.iter().any(|g| !g.starts_with('!'));
        let below_twice = self.unlisted_globs.iter().any(|g| !g.starts_with('!'));
        if (alias_mps_any || mounts_let_through || below_moved || below_twice)
            && globs.first().is_none_or(|g| g != "**")
        {
            globs.insert(0, "**".into());
        }
        let aliases = self.btrfs.values().any(|p| !p.aliases.is_empty());
        let mut pre = Vec::new();
        // The empty profile, made before the stage's first archiver
        // command (a dry run makes it in exec.rs, which writes no step's
        // file).
        let mut run_dir_made = false;
        if !profile.is_empty() {
            pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
            pre.push(
                Cmd::write_file(&crate::load::archprofile::path(), String::new()).why("an empty profile for the archiver: rustic-bko reads this one alone, not the machine's (/etc/rustic, root's own), whose hooks and restore options would apply"),
            );
            run_dir_made = true;
        }
        // What the archiver must have: --exact for shared snapshots,
        // --target-metadata where an alias is left out.  The message names
        // 0.11.4+backotter.11: before it, --clone-from into a snapshot inside
        // the subvolume cloned from (CachyOS's and Fedora's @/.snapshots/N)
        // could empty a file there of the snapshot's size.
        let mut need = Vec::new();
        let made = |p: &crate::load::shared::Plan| !p.shared.is_empty() || !p.filled.is_empty();
        if self.btrfs.values().any(made) {
            need.push("--exact");
        }
        if aliases {
            need.push("--target-metadata");
        }
        if !need.is_empty() {
            let arch = shell_quote(&self.opts.archiver);
            let checks: Vec<String> = need
                .iter()
                .map(|f| format!("grep -q -- '{f}' {RUN_DIR}/restore.help"))
                .collect();
            if !run_dir_made {
                pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
                run_dir_made = true;
            }
            pre.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "{arch} restore --help > {RUN_DIR}/restore.help 2>&1; {} || {{ {} \"{} has no restore {}, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\" >&2; exit 1; }}",
                        checks.join(" && "),
                        echo_for(&[&self.opts.archiver]),
                        dq_escape(&self.opts.archiver),
                        need.join(" and ")
                    ),
                ])
                .why(format!("the archiver's restore {}, for the btrfs snapshots and aliases", need.join(" and ")))
                // It runs the archiver (holt-json.md: the plan's `archiver`).
                .archiver(),
            );
        }
        // The target's root gets the snapshot's root's metadata (owner,
        // mode, times, extended attributes, ACLs, flags), set last, whatever
        // is in it.  A fresh root (a new file system's, with only mount
        // points below it) got it without the flag; a restore run again on
        // a root it already filled (Go on after a reboot, J14, or Try again
        // after a failed restore) didn't, and kept the times its own writes
        // and listings gave it.  Also where a btrfs alias is left out, whose
        // root the backup holds only so.
        a.push("--target-metadata".into());
        if args_only {
            for g in &globs {
                a.extend(["--glob".into(), g.clone()]);
            }
        } else {
            let file = format!("{RUN_DIR}/restore.globs");
            if !run_dir_made {
                pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
            }
            let mut bko_why = "the backup tool's own files: the machine's system.json and the disk opener's document (a stick's backup of stacked disks), records of the backup, not of the system, and any copies of LUKS2 headers a dump kept, which `bko-holt luks-headers` fetches for load to write back: key material, kept out of the tree, their directory with them".to_string();
            if bes {
                bko_why.push_str(
                    "; and what the backup has of boot environments that aren't mounted here",
                );
            }
            if snapdirs {
                bko_why.push_str(
                    "; and ZFS datasets' .zfs, their snapshots as snapdir=visible shows them: no file of theirs, and nothing can be written there",
                );
            }
            let why = if only_bko {
                format!("left out of the restore: {bko_why}")
            } else {
                let twice_why = if below_twice {
                    "what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other), but not what is mounted below that, nor what the directory under it has"
                } else {
                    "what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other)"
                };
                let moved_why = if below_moved {
                    "what the backup has where another mount hid a filesystem, whose files are restored at its other place, but not what is mounted below that again"
                } else {
                    "what the backup has where another mount hid a filesystem, whose files are restored at its other place"
                };
                let twice_why = match (self.unlisted_globs.is_empty(), self.moved_globs.is_empty())
                {
                    (_, true) => twice_why.to_string(),
                    (true, false) => moved_why.to_string(),
                    (false, false) => format!("{twice_why}; and {moved_why}"),
                };
                let only_these = format!("left out of the restore: {twice_why}");
                let base = if only_twice && self.moved_globs.is_empty() && !below_twice {
                    "left out of the restore: what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other; this one stays an empty directory)"
                } else if only_twice {
                    &only_these
                } else if only_puppy && easyos_scratch {
                    "left out of the restore: what EasyOS's .session/tempwork has (overlayfs's work directory, which it wants empty at mount; the directory itself restored)"
                } else if only_puppy {
                    "left out of the restore: what Puppy's save folder has in work/ (overlayfs's scratch, which it wants empty at mount; the directory itself restored)"
                } else if only_raw {
                    match (
                        self.has_raw_volumes(),
                        crate::rawpart::of_layout(&self.layout.v).is_empty(),
                    ) {
                        (true, true) => {
                            "left out of the restore: the raw volumes' images, written to their LVs after it"
                        }
                        (true, false) => {
                            "left out of the restore: the raw volumes' and raw partitions' images, written to their LVs and partitions after it"
                        }
                        (false, _) => {
                            "left out of the restore: the raw partitions' images, written to their partitions after it"
                        }
                    }
                } else if only_pools && !windows_left_out {
                    "left out of the restore: the files of the pools --pools leaves untouched"
                } else if only_pools && !pools_left_out {
                    "left out of the restore: the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else if only_pools {
                    "left out of the restore: the files of the pools --pools leaves untouched, and those under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else if only_reformat {
                    "left out of the restore (--reformat): btrfs subvolumes mounted elsewhere, seen again (aliases), and btrfs snapshots, which the new type can't hold as snapshots"
                } else if alias_mps_any {
                    "left out of the restore: btrfs subvolumes mounted elsewhere, seen again (aliases), but for the mount-point directories they show, with what those hold under the mounts (which the backup holds only there), and the contents of the shared snapshots, made after it"
                } else {
                    "left out of the restore: btrfs subvolumes mounted elsewhere, seen again (aliases), and the contents of the shared snapshots, made after it"
                };
                let below = if mounts_let_through {
                    "; what is mounted below an alias (another filesystem, another subvolume) restored all the same, the backup holding it there"
                } else {
                    ""
                };
                let windows = if windows_left_out && !only_pools {
                    "; the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else {
                    ""
                };
                if twice_any && !only_twice {
                    format!("{base}{below}{windows}; and {twice_why}; and {bko_why}")
                } else {
                    format!("{base}{below}{windows}; and {bko_why}")
                }
            };
            let why = if self.btrfs.values().any(|p| !p.filled.is_empty()) {
                format!("{why}; and what the mounted snapshots have that are filled after it")
            } else {
                why
            };
            let why = if journals_any {
                format!(
                    "{why}; and the journals of the source's UFS file systems (.sujournal): newfs made new ones, which the kernel writes to from the mount on"
                )
            } else {
                why
            };
            let why = if zimaos_any {
                format!(
                    "{why}; and on ZimaOS what p7's work_etc has (overlayfs's scratch, which it wants empty at mount; the directory itself restored)"
                )
            } else {
                why
            };
            pre.push(
                Cmd::write_file(&file, globs.iter().map(|g| format!("{g}\n")).collect()).why(why),
            );
            a.extend(["--glob-file".into(), file]);
        }
        a.extend([self.opts.snapshot.clone(), self.opts.target.clone()]);
        self.note_restore_options(&a);
        // rustic-bko's --strict-exit, as its environment variable: the
        // restore exits 1 when it couldn't set metadata or make a special
        // file, as restic-bko does, where by default it only warns, and this
        // stage would pass.  An archiver that predates the option
        // (0.11.4+backotter.8) ignores the variable; the plan refuses one
        // (plan.rs `archiver_lacks`).
        let env = vec![("RUSTIC_STRICT_EXIT".to_string(), "true".to_string())];
        self.note_restore_options(&["--strict-exit".to_string()]);
        let why = Some(format!(
            "snapshot {} of {}, with BackOtter's restore flags",
            self.opts.snapshot,
            address::shown(repo)
        ));
        if self.fam.is_some() {
            // The boot stage there reads nothing of the restored tree.  The
            // glob file (--pools) is written first there too.
            // (illumos' inactive boot environments, before all.)
            let mut out = self.be_remount_cmds();
            out.extend(pre);
            out.extend(self.msdosfs_roots_spared(Cmd {
                argv: a,
                why,
                env,
                archiver: true,
                ..Cmd::default()
            }));
            out.extend(self.root_meta_cmds());
            return with_repo_env(out, &repo_env, repo);
        }
        // openKylin: the mount points the boot stage takes away, mounted
        // (load/ostree.rs).
        let mut out = self.ostree_absent_guards();
        out.extend(pre);
        out.extend(self.shared_ro_off());
        out.push(Cmd {
            argv: a,
            why,
            env,
            archiver: true,
            ..Cmd::default()
        });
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
        if let Some(c) = self.easyos_flags_clear() {
            out.push(c);
        }
        out.push(self.atimes_cmd(&self.opts.target, "before"));
        with_repo_env(out, &repo_env, repo)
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
