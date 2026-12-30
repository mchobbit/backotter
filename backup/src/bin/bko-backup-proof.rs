//! A test-only entry point (Cargo feature `proof`, never shipped): BB5's
//! live tree through a real backup, for the QEMU proof of the tree without
//! the rest of a run (testvm/bko-backup-proof/bb5-live.sh).  As root, on the
//! machine to back up:
//!
//! ```text
//! bko-backup-proof [--only-disk DISK]... [--left-out-uuid U]...
//!     [--left-out-partuuid U]... [--left-out-dataset DS]...
//!     [--target-uuid U] [--holt PATH] [--hold SECONDS] [--out DIR]
//!     [--rustic PATH --repo DIR --password-file FILE [--init]]
//! ```
//!
//! In order:
//!
//! 1. the automounts walked into;
//! 2. the private namespace, the sweep in it, Solus's ESP;
//! 3. the dump (`--only-disk`: each DISK; none: every disk);
//! 4. the systems refused in v1, the tree's plan, the other-disks check;
//! 5. the tree built (`--hold`: kept that long, for a look from another
//!    shell through `nsenter -t PID -m`);
//! 6. with `--repo`, rustic-bko's backup of it (`--as-path /`), system.json
//!    added at `/.bko-holt/system.json`, the layout in it with
//!    `snapshot_root`;
//! 7. the tree released.
//!
//! What it does and finds is said on standard error, though not every step.
//!
//! `--out DIR` gets `layout.json` (the dump) and, with `--repo`, `system.json`,
//! each once it is known; and at the end, failed or not, `result.json`
//! (`{"exit", "code", "text", "snapshot", "entries", "said", "staged"}`).
//! Exits with a run's exit statuses (0, 1, 3, 5 partial); 2, with no
//! `result.json`, for bad options or when not root.

fn main() {
    #[cfg(target_os = "linux")]
    std::process::exit(linux::main());
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("bko-backup-proof: Linux only");
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::config::{LeftOut, LeftOutId};
    use bko_backup::exit::{Exit, Stop};
    use bko_backup::run::{bundle, place};
    use bko_backup::rustic::{self, AddFile, Backup, Cache, Rustic};
    use bko_backup::system::{self, Capture, How};
    use bko_backup::tree::{self, Origin, Setup, build, coverage, facts, others, prepare};
    use bko_backup::{installid, ns, rootmeta, special, sweep};
    use bko_holt::json::{Obj, Value};
    use std::path::{Path, PathBuf};

    #[derive(Default)]
    struct Args {
        /// The disks to dump; none: every disk.
        only: Vec<String>,
        left_out: Vec<LeftOut>,
        target_uuid: Option<String>,
        /// None: bko-holt where setup installs the tarball's bundle.
        holt: Option<PathBuf>,
        /// Seconds.
        hold: u64,
        out: Option<PathBuf>,
        rustic: Option<PathBuf>,
        /// None: the tree is built and released, nothing is backed up.  Only
        /// with `rustic` and `password_file`.
        repo: Option<PathBuf>,
        password_file: Option<PathBuf>,
        init: bool,
    }

    /// The options in WORDS, which are taken one by one: `std::env::args`
    /// panics at a word that isn't UTF-8, and an error before it is said
    /// instead.
    fn args(mut words: impl Iterator<Item = String>) -> Result<Args, String> {
        // autorewritten
        let left_out = |id| LeftOut { id, path: None };
        let mut a = Args::default();
        while let Some(option) = words.next() {
            if option == "--init" {
                a.init = true;
                continue;
            }
            let value = words
                .next()
                .ok_or_else(|| format!("{option}: a value is missing"))?;
            match option.as_str() {
                "--only-disk" => a.only.push(value),
                "--left-out-uuid" => a.left_out.push(left_out(LeftOutId::Uuid(value))),
                "--left-out-partuuid" => a.left_out.push(left_out(LeftOutId::Partuuid(value))),
                "--left-out-dataset" => a.left_out.push(left_out(LeftOutId::Dataset(value))),
                "--target-uuid" => a.target_uuid = Some(value),
                "--holt" => a.holt = Some(value.into()),
                "--hold" => {
                    a.hold = value
                        .parse()
                        .map_err(|_| format!("--hold {value}: not seconds"))?;
                }
                "--out" => a.out = Some(value.into()),
                "--rustic" => a.rustic = Some(value.into()),
                "--repo" => a.repo = Some(value.into()),
                "--password-file" => a.password_file = Some(value.into()),
                _ => return Err(format!("{option}: no such option")),
            }
        }
        if a.repo.is_some() && (a.rustic.is_none() || a.password_file.is_none()) {
            return Err("--repo needs --rustic and --password-file".into());
        }
        Ok(a)
    }

    fn say(s: &str) {
        eprintln!("proof: {s}");
    }

    /// What a run leaves for `result.json`; one that fails, what it had by
    /// then.
    #[derive(Default)]
    struct Outcome {
        snapshot: Option<String>,
        entries: Vec<Value>,
        said: Vec<String>,
        /// The directories that are a tmpfs in the tree, for the mount points
        /// they lack.
        staged: Vec<String>,
        /// The snapshot is saved, less what rustic-bko couldn't read.
        partial: bool,
    }

    pub(super) fn main() -> i32 {
        // autorewritten
        let a = match args(std::env::args().skip(1)) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("bko-backup-proof: {e}");
                return i32::from(Exit::Usage.code());
            }
        };
        if bko_holt::sys::euid() != 0 {
            eprintln!("bko-backup-proof: run it as root");
            return i32::from(Exit::Usage.code());
        }
        let mut r = Outcome::default();
        let (exit, code, text) = match run(&a, &mut r) {
            Ok(()) if r.partial => (Exit::Partial, "partial", String::new()),
            Ok(()) => (Exit::Checked, "ok", String::new()),
            Err(stop) => (stop.exit, stop.code, stop.text),
        };
        for line in text.lines() {
            eprintln!("bko-backup-proof: {code}: {line}");
        }
        if let Some(out) = &a.out {
            let result = document(exit.code(), code, &text, &r).pretty();
            if let Err(e) = std::fs::write(out.join("result.json"), result) {
                eprintln!("bko-backup-proof: {}: {e}", out.display());
            }
        }
        i32::from(exit.code())
    }

    /// `result.json`.
    fn document(exit: u8, code: &str, text: &str, r: &Outcome) -> Value {
        // autorewritten
        Obj::new()
            .set("exit", exit)
            .set("code", code)
            .set("text", text)
            .set("snapshot", r.snapshot.clone())
            .set("entries", r.entries.clone())
            .set("said", r.said.clone())
            .set("staged", r.staged.clone())
            .build()
    }

    /// A failure (exit 1) of the proof's own, or of a library function that
    /// gives no `Stop`.
    fn failed(e: impl Into<String>) -> Stop {
        Stop::new(Exit::Failed, "proof", e)
    }

    /// The steps, in the order the module's doc gives.  R gets each thing as
    /// soon as it is known, so a failure's `result.json` has it.
    fn run(a: &Args, r: &mut Outcome) -> Result<(), Stop> {
        // autorewritten
        if let Some(out) = &a.out {
            std::fs::create_dir_all(out).map_err(|e| failed(format!("{}: {e}", out.display())))?;
        }
        enter_clean_namespace()?;
        let root = rootmeta::root_meta(Path::new("/")).map_err(|e| failed(format!("/: {e}")))?;
        let layout = dump(&a.only)?;
        if let Some(out) = &a.out {
            // For a look afterwards: the backup goes on without it.
            let _ = std::fs::write(out.join("layout.json"), layout.pretty());
        }
        special::check(&layout, &special::live())?;
        let setup = Setup {
            left_out: &a.left_out,
            target_uuid: a.target_uuid.as_deref(),
        };
        let plan = checked_plan(&layout, &setup, &mut r.said)?;
        for line in &r.said {
            say(line);
        }

        let holt = a
            .holt
            .clone()
            .unwrap_or_else(|| Path::new(place::LOCAL).join(bundle::HOLT));
        let mut t = build::Tree::build(&plan, &build::Options::new(holt.into()), &mut say)?;
        r.staged.clone_from(&t.staged);
        r.entries = t.built.iter().map(entry).collect();
        if a.hold > 0 {
            say(&format!(
                "the tree is at {} for {} s: nsenter -t {} -m",
                t.dir.display(),
                a.hold,
                std::process::id()
            ));
            std::thread::sleep(std::time::Duration::from_secs(a.hold));
        }
        let end = match &a.repo {
            Some(repo) => {
                let stored = tree::stored::stored(&layout, &setup);
                backup(a, repo, &stored, root, &plan, &t, r)
            }
            None => Ok(()),
        };
        // After a failed backup too.  Dropping the tree would release it as
        // well, but not say what couldn't be.
        for line in t.release() {
            say(&format!("release: {line}"));
        }
        end
    }

    /// Enters the private namespace, takes away what a killed run left, and
    /// mounts Solus's ESP there.
    fn enter_clean_namespace() -> Result<(), Stop> {
        // autorewritten
        // First: an automount's daemon mounts in the system's namespace, and
        // a private one made before that never sees the mount.
        prepare::walk_automounts(&mut say);
        let n = ns::enter().map_err(|e| failed(format!("namespace: {e}")))?;
        say(&format!("namespace {} (the system's {})", n.id, n.caller));
        let swept = sweep::sweep();
        for name in &swept.removed {
            say(&format!("swept: {name}"));
        }
        if !swept.failed.is_empty() {
            return Err(failed(format!("the sweep: {}", swept.failed.join("; "))));
        }
        // Not before `ns::enter`: this way the system never sees the mount.
        prepare::solus_esp(&mut say)?;
        Ok(())
    }

    /// bko-holt's dump of the disks ONLY (none: every disk).
    fn dump(only: &[String]) -> Result<Value, Stop> {
        // autorewritten
        let request = bko_holt::DumpRequest {
            compact: true,
            only: only.to_vec(),
            ..Default::default()
        };
        let text = bko_holt::dump_layout(&request).map_err(|e| {
            // bko-holt's own status for a refusal is 3 as well.
            let exit = if e.code == 3 {
                Exit::Refused
            } else {
                Exit::Failed
            };
            Stop::new(exit, "dump", format!("bko-holt dump: {}", e.message))
        })?;
        bko_holt::json::parse(&text).map_err(|e| failed(format!("the dump: {e:?}")))
    }

    /// The tree's plan, once the check of the other disks refuses nothing.
    /// SAID gets the remarks, those that came before a refusal too.
    fn checked_plan(
        layout: &Value,
        setup: &Setup<'_>,
        said: &mut Vec<String>,
    ) -> Result<tree::Plan, Stop> {
        // autorewritten
        let plan = tree::plan(layout, setup)?;
        said.extend(setup.left_out_lines());
        said.extend_from_slice(&plan.said);
        let facts = facts::gather().map_err(failed)?;
        let (seen, refused) = others::check(&coverage::recorded_disks(layout), setup, &facts);
        said.extend(seen);
        if refused.is_empty() {
            Ok(plan)
        } else {
            Err(Stop::new(Exit::Refused, "other_disk", refused.join("\n")))
        }
    }

    /// B in `result.json`'s `entries`.
    fn entry(b: &build::Built) -> Value {
        Obj::new()
            .set("path", &b.path)
            .set("fstype", &b.fstype)
            .set("source", &b.source)
            .set("how", b.how)
            .build()
    }

    /// The tree T, built from PLAN, into the repository REPO.  LAYOUT is what
    /// system.json keeps of the dump, ROOT the metadata of `/`.
    fn backup(
        a: &Args,
        repo: &Path,
        layout: &Value,
        root: Value,
        plan: &tree::Plan,
        t: &build::Tree,
        r: &mut Outcome,
    ) -> Result<(), Stop> {
        // autorewritten
        let (Some(exe), Some(password_file)) = (&a.rustic, &a.password_file) else {
            return Err(failed("--repo needs --rustic and --password-file"));
        };
        // In the namespace's tmpfs: gone when the process ends.
        let work = Path::new(ns::RUN_DIR).join("work");
        let local = rustic::Repo::local(repo).map_err(failed)?;
        let archiver =
            Rustic::new(exe, &work, password_file, local, Cache::None).map_err(failed)?;
        let config = if a.init {
            archiver.init()
        } else {
            archiver.cat_config()
        }
        .map_err(|e| failed(e.to_string()))?;

        let text = system_json(layout, root, plan, repo, config.id)?;
        let file = work.join("system.json");
        std::fs::write(&file, &text).map_err(|e| failed(format!("{}: {e}", file.display())))?;
        if let Some(out) = &a.out {
            // For a look afterwards: the snapshot gets the one in WORK.
            let _ = std::fs::write(out.join("system.json"), &text);
        }

        let host = layout
            .str_at(&["host", "hostname"])
            .filter(|h| !h.is_empty())
            .unwrap_or("bko-proof");
        let saved = archiver
            .backup(&Backup {
                tree: t.dir.clone(),
                host: host.to_string(),
                tags: Vec::new(),
                globs: Vec::new(),
                add_files: vec![AddFile {
                    at: "/.bko-holt/system.json".into(),
                    file,
                }],
            })
            .map_err(|e| failed(e.to_string()))?;
        for warning in &saved.warnings {
            say(&format!("rustic-bko: {warning}"));
        }
        say(&format!("snapshot {}", saved.snapshot.id));
        r.snapshot = Some(saved.snapshot.id);
        r.partial = saved.partial;
        Ok(())
    }

    /// The text of system.json, as for the first backup of a machine just set
    /// up: a new install ID, and neither setup's keyboard nor its password
    /// hint.
    fn system_json(
        layout: &Value,
        root: Value,
        plan: &tree::Plan,
        repo: &Path,
        repository_id: String,
    ) -> Result<String, Stop> {
        // autorewritten
        let install_id = installid::InstallId::new_random().map_err(failed)?;
        let capture = plan
            .entries
            .iter()
            .map(|e| Capture {
                path: e.path.clone(),
                fstype: e.fstype.clone(),
                how: how(&e.origin),
            })
            .collect();
        let written = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let doc = system::build(&system::Inputs {
            layout,
            install_id: &install_id,
            sequence: 1,
            written,
            written_by: system::written_by(),
            repository: system::Repository::Local {
                url: repo.display().to_string(),
            },
            repository_id,
            snapshot_root: Some(root),
            capture,
            at_setup: None,
            layouts_since: None,
            since_unread: false,
            password_hint: None,
        })
        .map_err(failed)?;
        system::render(&doc).map_err(failed)
    }

    /// How the files of an entry from ORIGIN were captured.
    fn how(origin: &Origin) -> How {
        match origin {
            // `snap::apply` alone makes the views, `Nested` and `View`: the
            // proof doesn't call it, and reads every mounted source live.
            Origin::Live { .. } | Origin::Nested(_) => How::Live,
            Origin::View(_) => How::Snapshot,
            // Not mounted by the system: nothing wrote it.
            Origin::Hint(_) | Origin::Unmounted(_) => How::Quiescent,
        }
    }
}
