//! A test-only entry point (Cargo feature `proof`, never shipped): BB5's
//! live tree through a real backup, for the QEMU proof before BB6's run
//! exists.  As root, on the machine to back up:
//!
//! ```text
//! bko-backup-proof [--only-disk DISK]... [--left-out-uuid U]...
//!     [--left-out-partuuid U]... [--left-out-dataset DS]...
//!     [--target-uuid U] [--holt PATH] [--hold SECONDS] [--out DIR]
//!     [--rustic PATH --repo DIR --password-file FILE [--init]]
//! ```
//!
//! In order: the automounts walked into; the private namespace; the
//! sweep; Solus's ESP; the dump (`--only-disk` each DISK; none: every
//! disk); the systems refused in v1; the tree's plan and the other-disks
//! check; the tree built (`--hold`: kept that long, for a look from
//! another shell through `nsenter -t PID -m`); with `--repo`, rustic-bko's
//! backup of it (`--as-path /`, system.json added at
//! `/.bko-holt/system.json`, the layout in it with `snapshot_root`); the
//! tree released.  Every step said on standard error; `--out DIR` gets
//! `layout.json`, `system.json` and `result.json` (`{"exit", "code",
//! "text", "snapshot", "entries", "said", "staged"}`).  Exits as a run
//! would (0, 1, 3, 5 partial).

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
        only: Vec<String>,
        left_out: Vec<LeftOut>,
        target_uuid: Option<String>,
        holt: Option<PathBuf>,
        hold: u64,
        out: Option<PathBuf>,
        rustic: Option<PathBuf>,
        repo: Option<PathBuf>,
        password_file: Option<PathBuf>,
        init: bool,
    }

    fn args() -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = std::env::args().skip(1);
        while let Some(k) = it.next() {
            if k == "--init" {
                a.init = true;
                continue;
            }
            let v = it
                .next()
                .ok_or_else(|| format!("{k}: a value is missing"))?;
            match k.as_str() {
                "--only-disk" => a.only.push(v),
                "--left-out-uuid" => a.left_out.push(LeftOut {
                    id: LeftOutId::Uuid(v),
                    path: None,
                }),
                "--left-out-partuuid" => a.left_out.push(LeftOut {
                    id: LeftOutId::Partuuid(v),
                    path: None,
                }),
                "--left-out-dataset" => a.left_out.push(LeftOut {
                    id: LeftOutId::Dataset(v),
                    path: None,
                }),
                "--target-uuid" => a.target_uuid = Some(v),
                "--holt" => a.holt = Some(v.into()),
                "--hold" => a.hold = v.parse().map_err(|_| format!("--hold {v}: not seconds"))?,
                "--out" => a.out = Some(v.into()),
                "--rustic" => a.rustic = Some(v.into()),
                "--repo" => a.repo = Some(v.into()),
                "--password-file" => a.password_file = Some(v.into()),
                _ => return Err(format!("{k}: no such option")),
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

    #[derive(Default)]
    struct Outcome {
        snapshot: Option<String>,
        entries: Vec<Value>,
        said: Vec<String>,
        staged: Vec<String>,
        partial: bool,
    }

    pub(super) fn main() -> i32 {
        let a = match args() {
            Ok(a) => a,
            Err(e) => {
                eprintln!("bko-backup-proof: {e}");
                return i32::from(Exit::Usage.code());
            }
        };
        if bko_holt::sys::euid() != 0 {
            eprintln!("bko-backup-proof: run it as root");
            return 2;
        }
        let mut r = Outcome::default();
        let end = run(&a, &mut r);
        let (exit, code, text) = match &end {
            Ok(()) if r.partial => (Exit::Partial.code(), "partial", String::new()),
            Ok(()) => (0, "ok", String::new()),
            Err(s) => (s.exit.code(), s.code, s.text.clone()),
        };
        if !text.is_empty() {
            for l in text.lines() {
                eprintln!("bko-backup-proof: {code}: {l}");
            }
        }
        if let Some(out) = &a.out {
            let doc = Obj::new()
                .set("exit", Value::Int(i64::from(exit)))
                .set("code", code)
                .set("text", text.as_str())
                .set(
                    "snapshot",
                    r.snapshot.clone().map_or(Value::Null, Value::Str),
                )
                .set("entries", Value::Arr(r.entries.clone()))
                .set(
                    "said",
                    Value::Arr(r.said.iter().map(|s| Value::Str(s.clone())).collect()),
                )
                .set(
                    "staged",
                    Value::Arr(r.staged.iter().map(|s| Value::Str(s.clone())).collect()),
                )
                .build();
            if let Err(e) = std::fs::write(out.join("result.json"), doc.pretty()) {
                eprintln!("bko-backup-proof: {}: {e}", out.display());
            }
        }
        i32::from(exit)
    }

    fn failed(e: impl Into<String>) -> Stop {
        Stop::new(Exit::Failed, "proof", e)
    }

    #[allow(clippy::many_single_char_names)]
    fn run(a: &Args, r: &mut Outcome) -> Result<(), Stop> {
        if let Some(o) = &a.out {
            std::fs::create_dir_all(o).map_err(|e| failed(format!("{}: {e}", o.display())))?;
        }
        prepare::walk_automounts(&mut |s| say(s));
        let n = ns::enter().map_err(|e| failed(format!("namespace: {e}")))?;
        say(&format!("namespace {} (the system's {})", n.id, n.caller));
        let swept = sweep::sweep();
        for s in &swept.removed {
            say(&format!("swept: {s}"));
        }
        if !swept.failed.is_empty() {
            return Err(failed(format!("the sweep: {}", swept.failed.join("; "))));
        }
        prepare::solus_esp(&mut |s| say(s))?;
        let root = rootmeta::root_meta(Path::new("/")).map_err(|e| failed(format!("/: {e}")))?;
        let req = bko_holt::DumpRequest {
            compact: true,
            only: a.only.clone(),
            ..Default::default()
        };
        let text = bko_holt::dump_layout(&req).map_err(|e| {
            Stop::new(
                if e.code == 3 {
                    Exit::Refused
                } else {
                    Exit::Failed
                },
                "dump",
                format!("bko-holt dump: {}", e.message),
            )
        })?;
        let layout =
            bko_holt::json::parse(&text).map_err(|e| failed(format!("the dump: {e:?}")))?;
        if let Some(o) = &a.out {
            let _ = std::fs::write(o.join("layout.json"), layout.pretty());
        }
        special::check(&layout, &special::live())?;
        let setup = Setup {
            left_out: &a.left_out,
            target_uuid: a.target_uuid.as_deref(),
        };
        let plan = tree::plan(&layout, &setup)?;
        r.said.extend(setup.left_out_lines());
        r.said.extend(plan.said.iter().cloned());
        let facts = facts::gather().map_err(failed)?;
        let (said, refused) = others::check(&coverage::recorded_disks(&layout), &setup, &facts);
        r.said.extend(said);
        if !refused.is_empty() {
            return Err(Stop::new(Exit::Refused, "other_disk", refused.join("\n")));
        }
        for s in &r.said {
            say(s);
        }
        let holt = a
            .holt
            .clone()
            .unwrap_or_else(|| Path::new(place::LOCAL).join(bundle::HOLT));
        let o = build::Options::new(holt.into());
        let mut t = build::Tree::build(&plan, &o, &mut |s| say(s))?;
        r.staged.clone_from(&t.staged);
        r.entries = t
            .built
            .iter()
            .map(|b| {
                Obj::new()
                    .set("path", b.path.as_str())
                    .set("fstype", b.fstype.as_str())
                    .set("source", b.source.as_str())
                    .set("how", b.how)
                    .build()
            })
            .collect();
        if a.hold > 0 {
            say(&format!(
                "the tree is at {} for {} s: nsenter -t {} -m",
                t.dir.display(),
                a.hold,
                std::process::id()
            ));
            std::thread::sleep(std::time::Duration::from_secs(a.hold));
        }
        let res = match &a.repo {
            Some(repo) => {
                let kept = tree::stored::stored(&layout, &setup);
                backup(a, repo, &kept, root, &plan, &t, r)
            }
            None => Ok(()),
        };
        for l in t.release() {
            say(&format!("release: {l}"));
        }
        res
    }

    fn backup(
        a: &Args,
        repo: &Path,
        layout: &Value,
        root: Value,
        plan: &tree::Plan,
        t: &build::Tree,
        r: &mut Outcome,
    ) -> Result<(), Stop> {
        let (Some(exe), Some(pw)) = (&a.rustic, &a.password_file) else {
            return Err(failed("--repo needs --rustic and --password-file"));
        };
        let work = Path::new(ns::RUN_DIR).join("work");
        let rr = Rustic::new(
            exe,
            &work,
            pw,
            rustic::Repo::local(repo).map_err(failed)?,
            Cache::None,
        )
        .map_err(failed)?;
        let cfg =
            if a.init { rr.init() } else { rr.cat_config() }.map_err(|e| failed(e.to_string()))?;
        let id = installid::InstallId::new_random().map_err(failed)?;
        let capture: Vec<Capture> = plan
            .entries
            .iter()
            .map(|e| Capture {
                path: e.path.clone(),
                fstype: e.fstype.clone(),
                how: match e.origin {
                    Origin::Live { .. } | Origin::Nested(_) => How::Live,
                    Origin::View(_) => How::Snapshot,
                    Origin::Hint(_) | Origin::Unmounted(_) => How::Quiescent,
                },
            })
            .collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let doc = system::build(&system::Inputs {
            layout,
            install_id: &id,
            sequence: 1,
            written: now,
            written_by: system::written_by(),
            repository: system::Repository::Local {
                url: repo.display().to_string(),
            },
            repository_id: cfg.id.clone(),
            snapshot_root: Some(root),
            capture,
            at_setup: None,
            layouts_since: None,
            since_unread: false,
            password_hint: None,
        })
        .map_err(failed)?;
        let text = system::render(&doc).map_err(failed)?;
        let sj = work.join("system.json");
        std::fs::write(&sj, &text).map_err(|e| failed(format!("{}: {e}", sj.display())))?;
        if let Some(o) = &a.out {
            let _ = std::fs::write(o.join("system.json"), &text);
        }
        let host = layout
            .str_at(&["host", "hostname"])
            .filter(|h| !h.is_empty())
            .unwrap_or("bko-proof")
            .to_string();
        let saved = rr
            .backup(&Backup {
                tree: t.dir.clone(),
                host,
                tags: Vec::new(),
                globs: Vec::new(),
                add_files: vec![AddFile {
                    at: "/.bko-holt/system.json".into(),
                    file: sj,
                }],
            })
            .map_err(|e| failed(e.to_string()))?;
        for w in &saved.warnings {
            say(&format!("rustic-bko: {w}"));
        }
        say(&format!("snapshot {}", saved.snapshot.id));
        r.snapshot = Some(saved.snapshot.id.clone());
        r.partial = saved.partial;
        Ok(())
    }
}
