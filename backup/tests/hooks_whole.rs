//! BB9's whole run (docs/design/bko-backup.md, "Hooks", Run steps 1, 5 and
//! 7, planted faults F9 and F17): the run sequence over a test `Host` (a
//! corpus dump, a tree in a temporary folder, a local store) with the real
//! rustic-bko and bko-holt, named by `BKO_BACKUP_TEST_RUSTIC` and
//! `BKO_BACKUP_TEST_HOLT` (without them the test says so and passes), and
//! real hook scripts.  No root needed.
//!
//! In order: a dry run runs no hook; hooks that pass (each post recorded
//! before its pre starts, the posts after the backup in reverse order, the
//! file gone, their output in the log, the password filtered out of it,
//! the result's hooks); the posts right after the snapshots when nothing
//! but the ESP is read live; the database warning (covered, not covered,
//! a hook whose pre failed); F9 (a pre exiting 1: exit 1, nothing saved,
//! the later hooks not run, the earlier ones' posts and its own run); a
//! pre past its timeout; `on_fail: warn`; busy right before the snapshots
//! (exit 4, the posts run); F17 (a lock-style pre holding while the run is
//! stopped by its signal: its post releases the holder; a pre stopped by
//! the signal); a panic; a killed run's pending posts run first of all, a
//! pending file others could write refused.

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "one run after another, as a machine makes them"
)]

use bko_backup::exit::{Exit, Stop};
use bko_backup::hook::db::{Db, Kind};
use bko_backup::hook::exec::{self, Cmd, Group, Stage};
use bko_backup::hook::pending;
use bko_backup::installid::InstallId;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start};
use bko_backup::rustic::redact::Redactor;
use bko_backup::rustic::{Cache, Repo, Rustic};
use bko_backup::snap;
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const PW: &str = "correct horse battery";
const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID_A: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";

/// The run's stop flag (its SIGTERM, SIGINT, SIGHUP).
static STOP: AtomicBool = AtomicBool::new(false);

fn tool(var: &str) -> Option<PathBuf> {
    let p = std::env::var_os(var).map(PathBuf::from);
    if p.is_none() {
        eprintln!("{var} is not set: the whole run isn't tested");
    }
    p
}

fn write(p: &Path, bytes: &[u8]) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, bytes).unwrap();
}

fn private_dir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn private(p: &Path, bytes: &[u8]) {
    write(p, bytes);
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn script(p: &Path, body: &str) {
    write(p, format!("#!/bin/sh\n{body}\n").as_bytes());
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What a step of the test host appends to the calls file.
fn mark(calls: &Path, what: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(calls)
        .unwrap();
    writeln!(f, "{what}").unwrap();
}

struct Test {
    paths: Paths,
    drive: PathBuf,
    repo: PathBuf,
    layout: String,
    header: Vec<u8>,
    tree: PathBuf,
    calls: PathBuf,
    dbs: Vec<Db>,
    /// The busy check (counted from 1) that finds the system busy: 2 is
    /// right before the snapshots.
    busy_at: Option<usize>,
    busy_calls: usize,
    /// At the tree's build: the stop flag set (the run's SIGTERM), or a
    /// panic.
    stop_at_tree: bool,
    panic_at_tree: bool,
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        self.busy_calls = 0;
        Ok(())
    }

    fn sweep(&mut self, _dry: bool, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        mark(&self.calls, "sweep");
        Ok(())
    }

    fn databases(&mut self) -> Vec<Db> {
        self.dbs.clone()
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        Some(&STOP)
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap())
    }

    fn mount_target(
        &mut self,
        uuid: &str,
        _dry: bool,
        _say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        assert_eq!(uuid, UUID);
        Ok(Some(self.drive.clone()))
    }

    fn pin(&mut self, _m: &Machine) -> Result<PathBuf, String> {
        Ok(self.repo.clone())
    }

    fn busy(&mut self) -> Vec<String> {
        self.busy_calls += 1;
        if self.busy_at == Some(self.busy_calls) {
            return vec!["apt-get holds /var/lib/dpkg/lock-frontend".into()];
        }
        Vec::new()
    }

    fn hold_awake(&mut self, _say: &mut dyn FnMut(&str)) {}

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        let text = &self.layout;
        if let Some(dir) = &req.luks.dir {
            std::fs::write(Path::new(dir).join("luks-vdb1.img"), &self.header).unwrap();
        }
        let mut v = bko_holt::json::parse(text).unwrap();
        let entry = bko_holt::json::parse(&format!(
            r#"{{"device": "/dev/vdb1", "file": "luks-vdb1.img", "bytes": {}, "sha256": "{}"}}"#,
            self.header.len(),
            bko_holt::bytes::sha256_hex(&self.header)
        ))
        .unwrap();
        if let Value::Obj(top) = &mut v {
            if let Some((_, Value::Obj(storage))) = top.iter_mut().find(|(k, _)| k == "storage") {
                storage.retain(|(k, _)| k != "luks_headers");
                storage.push(("luks_headers".into(), Value::Arr(vec![entry])));
            }
        }
        Ok(v.compact())
    }

    fn special(&self) -> bko_backup::special::Live {
        bko_backup::special::Live::default()
    }

    fn others(&mut self, _layout: &Value, _setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        Ok(Vec::new())
    }

    fn root_meta(&self) -> Result<Value, String> {
        bko_backup::rootmeta::root_meta(&self.tree)
    }

    fn build_tree(&mut self, _plan: &Plan, _say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
        mark(&self.calls, "tree built");
        if self.stop_at_tree {
            STOP.store(true, Ordering::SeqCst);
        }
        assert!(!self.panic_at_tree, "a planted panic at the tree's build");
        Ok(self.tree.clone())
    }

    fn release_tree(&mut self) -> Vec<String> {
        mark(&self.calls, "tree released");
        Vec::new()
    }

    fn listing(&mut self, from: &str) -> Result<snap::listing::Listing, String> {
        snap::listing::list(
            &self.tree.join(from.trim_start_matches('/')),
            snap::listing::LISTING_MAX,
        )
    }
}

fn run(t: &mut Test, dry: bool) -> (Result<usize, Stop>, Report) {
    let _ = std::fs::remove_file(&t.calls);
    let mut rep = Report::default();
    let done = run::run(
        t,
        &Options {
            dry_run: dry,
            no_stick: false,
        },
        &mut rep,
    );
    STOP.store(false, Ordering::SeqCst);
    eprintln!(
        "== run: {:?}",
        done.as_ref().map_err(|s| (s.exit, s.code, &s.text))
    );
    (done, rep)
}

/// The calls the hooks and the host made, in order (a timestamp's word
/// left out).
fn calls(t: &Test) -> Vec<String> {
    std::fs::read_to_string(&t.calls)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn code(d: &Result<usize, Stop>) -> Exit {
    run::decide::exit_of(d)
}

fn config(repo_id: &str, hooks: &str) -> String {
    format!(
        r#"{{"format": "bko-backup-config", "schema": 1,
            "target": {{"kind": "local", "uuid": "{UUID}"}},
            "repository_id": "{repo_id}", "disks": ["QM00001"],
            "hooks": [{hooks}]}}"#
    )
}

/// A hook of the scripts': `rec NAME STAGE CODE` for its pre and post.
fn hook(dir: &Path, name: &str, pre_code: u32, extra: &str) -> String {
    let rec = dir.join("rec").display().to_string();
    format!(
        r#"{{"name": "{name}", "pre": ["{rec}", "{name}", "pre", "{pre_code}"], "post": ["{rec}", "{name}", "post", "0"]{extra}}}"#
    )
}

#[test]
fn hooks_around_whole_runs() {
    let (Some(rustic_bko), Some(holt)) =
        (tool("BKO_BACKUP_TEST_RUSTIC"), tool("BKO_BACKUP_TEST_HOLT"))
    else {
        return;
    };
    let tmp = TempDir::new("bkob-bb9");
    let tp = tmp.path();
    let paths = Paths {
        state: tp.join("state"),
        logs: tp.join("logs"),
        bundle: tp.join("bundle"),
        cache: tp.join("cache/rustic"),
        work: tp.join("run/work"),
        pin: tp.join("run/machine"),
        hooks_pending: tp.join("run/backotter/hooks-pending"),
    };
    private_dir(&tp.join("run"));
    private_dir(&tp.join("run/backotter"));
    std::fs::create_dir_all(&paths.bundle).unwrap();
    let mut sums = String::new();
    for (from, name) in [
        (&rustic_bko, run::bundle::RUSTIC),
        (&holt, run::bundle::HOLT),
    ] {
        let to = paths.bundle.join(name);
        std::fs::copy(from, &to).unwrap();
        let b = std::fs::read(&to).unwrap();
        sums = format!(
            "{sums}{}  linux-amd64/{name}\n",
            bko_holt::bytes::sha256_hex(&b)
        );
    }
    write(&paths.bundle.join(run::bundle::SUMS), sums.as_bytes());
    let drive = tp.join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let id_a = InstallId::parse(ID_A).unwrap();
    let store = Store::open(&drive, "2026-12-21T00:00:00Z").unwrap();
    let m = store.machine(&id_a).unwrap();
    let repo = m.path().join("repo");
    private_dir(&paths.state);
    private(&paths.state.join("password"), PW.as_bytes());
    private(
        &paths.state.join("install-id"),
        format!("{ID_A}\n").as_bytes(),
    );
    let layout = std::fs::read_to_string(format!(
        "{}/../holt/tests/corpus/debian13-4kn/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let calls_file = tp.join("calls");
    let mut t = Test {
        paths: paths.clone(),
        drive,
        repo: repo.clone(),
        layout: layout.clone(),
        header: {
            let mut h = b"LUKS\xba\xbe\x00\x02".to_vec();
            h.extend(std::iter::repeat_n(7u8, 16384 - 8));
            h
        },
        tree: tp.join("tree"),
        calls: calls_file.clone(),
        dbs: vec![Db::new(
            Kind::PostgreSql,
            "postgresql@16-main.service",
            "/var/lib/postgresql/16/main",
        )],
        busy_at: None,
        busy_calls: 0,
        stop_at_tree: false,
        panic_at_tree: false,
    };
    private_dir(&paths.work);
    let r = Rustic::new(
        paths.rustic(),
        &paths.work.join("t"),
        paths.state.join("password"),
        Repo::local(&repo).unwrap(),
        Cache::None,
    )
    .unwrap();
    let cfg = r.init().unwrap();
    let set_hooks = |hooks: &str| {
        private(
            &paths.state.join("config.json"),
            config(&cfg.id, hooks).as_bytes(),
        );
    };
    let tree = t.tree.clone();
    write(&tree.join("etc/hostname"), b"debian13\n");
    write(&tree.join("var/lib/postgresql/16/main/PG_VERSION"), b"16\n");
    write(&tree.join("boot/efi/EFI/BOOT/BOOTX64.EFI"), &[1u8; 4096]);

    // The hook scripts: rec records each call (the stage and stamp it was
    // given, how many posts hooks-pending held as it started), prints a
    // line and the repository's password (which the log must not keep),
    // and exits as told.
    let hd = tp.join("hooks");
    std::fs::create_dir_all(&hd).unwrap();
    // Whatever the umask: a run refuses a command others could change.
    std::fs::set_permissions(&hd, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pend = paths.hooks_pending.display().to_string();
    let cf = calls_file.display().to_string();
    script(
        &hd.join("rec"),
        &format!(
            "n=$(grep -c '\"name\"' {pend} 2>/dev/null || echo 0)\necho \"$1 $2 stage=$BKO_BACKUP_STAGE pending=$n stamp=${{BKO_BACKUP_STAMP:+set}}\" >> {cf}\necho \"hook $1 $2 says hello\"\necho \"{PW}\" >&2\nexit $3"
        ),
    );
    // A lock-style pair: the pre leaves a holder, the post ends it.
    let holdpid = hd.join("hold.pid");
    script(
        &hd.join("hold"),
        &format!(
            "sleep 600 &\necho $! > {}\necho 'lock pre' >> {cf}\necho held",
            holdpid.display()
        ),
    );
    script(
        &hd.join("release"),
        &format!(
            "kill $(cat {0}) && rm {0} && echo 'lock post released' >> {cf}",
            holdpid.display()
        ),
    );
    let holder_alive = || {
        std::fs::read_to_string(&holdpid)
            .ok()
            .and_then(|p| p.trim().parse::<u32>().ok())
            .is_some_and(|p| {
                std::fs::read_to_string(format!("/proc/{p}/stat"))
                    .is_ok_and(|s| !s.contains(") Z "))
            })
    };
    let lock_hook = format!(
        r#"{{"name": "lock", "pre": ["{}"], "post": ["{}"], "covers": ["postgresql.service"]}}"#,
        hd.join("hold").display(),
        hd.join("release").display()
    );
    let count = || r.snapshots().unwrap().len();

    // An exclude with a comma, of a setup that took one: a run stops at it
    // before any hook, and a dry run stops too.
    private(
        &paths.state.join("config.json"),
        config(&cfg.id, &hook(&hd, "a", 0, ""))
            .replace(r#""hooks""#, r#""excludes": ["/srv/Smith, John"], "hooks""#)
            .as_bytes(),
    );
    for ((d, rep), called) in [true, false].map(|dry| (run(&mut t, dry), calls(&t))) {
        assert_eq!(called, ["sweep", "tree released"], "{d:?}");
        assert!(rep.hooks.is_empty());
        let e = d.expect_err("the exclude taken");
        assert_eq!((e.exit, e.code), (Exit::Usage, "bad_state"), "{e:?}");
        assert!(e.text.contains("/srv/Smith, John"), "{e:?}");
        assert_eq!(count(), 0);
    }

    // A dry run: no hook runs.
    set_hooks(&format!(
        "{}, {}",
        hook(&hd, "a", 0, r#", "covers": ["postgresql"]"#),
        hook(&hd, "b", 0, "")
    ));
    let (d, rep) = run(&mut t, true);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    assert_eq!(calls(&t), ["sweep", "tree released"]);
    assert!(rep.hooks.is_empty());
    // Hook a covers the database (would): no warning.
    assert!(
        !rep.said.iter().any(|l| l.starts_with("database:")),
        "{:?}",
        rep.said
    );

    // QA 2, 10: this config.json is from before setup asked about partitions
    // with nothing recognised on them: a run that finds one goes on, and
    // tells its hooks, its result and so status.  (A pre that fails ends it.)
    let mut unknown = bko_holt::json::parse(&layout).unwrap();
    let part = r#"{"name": "vda21", "path": "/dev/vda21", "type": "0x83", "size_bytes": 32768,
        "uuid": "bc000001-15", "links": [], "holders": [], "mounted_at": [], "content": null}"#;
    if let Some(Value::Arr(parts)) = unknown.at_mut(&["storage", "disks", "0", "partitions"]) {
        parts.push(bko_holt::json::parse(part).unwrap());
    }
    t.layout = unknown.compact();
    let told = hd.join("told");
    script(
        &hd.join("tell"),
        &format!(
            "printf '%s' \"$BKO_BACKUP_SETUP_AGAIN\" > {}\nexit 3",
            told.display()
        ),
    );
    set_hooks(&format!(
        r#"{{"name": "tell", "pre": ["{}"]}}"#,
        hd.join("tell").display()
    ));
    let (d, rep) = run(&mut t, false);
    assert_eq!(
        d.as_ref().map_err(|s| s.code),
        Err("hook_failed"),
        "{:?}",
        rep.said
    );
    let again = rep.setup_again.clone().unwrap();
    assert_eq!(again.len(), 1, "{again:?}");
    assert!(again[0].contains("vda21 (type 0x83"), "{again:?}");
    assert!(rep.said.contains(&again[0]), "{:?}", rep.said);
    assert_eq!(std::fs::read_to_string(&told).unwrap(), again[0]);
    let runs = bko_backup::store::Logs::open(&paths.logs).unwrap().runs();
    assert_eq!(bko_backup::status::setup_again(&runs.unwrap()), again);
    t.layout = layout.clone();
    set_hooks(&format!(
        "{}, {}",
        hook(&hd, "a", 0, r#", "covers": ["postgresql"]"#),
        hook(&hd, "b", 0, "")
    ));

    // Hooks that pass: posts after the backup (/ is read live), reverse
    // order, each recorded before its pre started.
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    assert_eq!(
        calls(&t),
        [
            "sweep",
            "a pre stage=pre pending=1 stamp=set",
            "b pre stage=pre pending=2 stamp=set",
            "tree built",
            "b post stage=post pending=2 stamp=set",
            "a post stage=post pending=1 stamp=set",
            "tree released",
            "tree released",
        ]
    );
    assert!(!paths.hooks_pending.exists());
    assert_eq!(rep.hooks.len(), 4);
    assert!(rep.hooks.iter().all(|h| h.end.ok()));
    assert!(
        !rep.said.iter().any(|l| l.starts_with("database:")),
        "{:?}",
        rep.said
    );
    let log = rep.log.clone().unwrap();
    let text = std::fs::read_to_string(log.join("run.log")).unwrap();
    assert!(text.contains("hook a pre: hook a pre says hello"), "{text}");
    assert!(text.contains("hook b post: ***"), "{text}");
    assert!(!text.contains(PW), "the password in the run's log");
    let result = std::fs::read_to_string(log.join("result.json")).unwrap();
    assert!(result.contains("\"stage\": \"post\""), "{result}");
    assert!(!result.contains(PW));
    assert_eq!(count(), 1);

    // Nothing but the ESP read live (/ mounted read-only by the system):
    // the posts right after the snapshots, before the tree is built.
    t.layout = layout.replace(
        r#""super_options": "rw,errors=remount-ro""#,
        r#""super_options": "ro,errors=remount-ro""#,
    );
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let c = calls(&t);
    assert_eq!(
        c[..5],
        [
            "sweep",
            "a pre stage=pre pending=1 stamp=set",
            "b pre stage=pre pending=2 stamp=set",
            "b post stage=post pending=2 stamp=set",
            "a post stage=post pending=1 stamp=set",
        ],
        "{c:?}"
    );
    assert_eq!(c[5], "tree built");
    t.layout = layout.clone();

    // The database warning: no hook covers it, then one whose pre failed
    // (on_fail warn: the run goes on).
    set_hooks(&hook(&hd, "b", 0, ""));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    let w: Vec<&String> = rep
        .said
        .iter()
        .filter(|l| l.starts_with("database:"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", rep.said);
    assert!(w[0].contains("postgresql@16-main.service (PostgreSQL, its data in /var/lib/postgresql/16/main) is on / (ext4), read live"), "{w:?}");
    set_hooks(&hook(
        &hd,
        "w",
        3,
        r#", "covers": ["postgresql@.service"], "on_fail": "warn""#,
    ));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    // Saved and checked (the count of snapshots tells nothing since BB11:
    // the run forgets the day's older checked one).
    assert!(rep.checked && rep.first_id.is_some(), "{:?}", rep.said);
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("hook w pre exited 3") && l.contains("on_fail warn")),
        "{:?}",
        rep.said
    );
    assert!(
        rep.said.iter().any(
            |l| l.starts_with("database:") && l.contains("hook w names it, but its pre failed")
        ),
        "{:?}",
        rep.said
    );
    // Its post still ran.
    assert!(calls(&t).iter().any(|l| l.starts_with("w post")));

    // F9: a pre exiting 1: exit 1 before any snapshot, nothing saved, the
    // later hook not run, the earlier one's post and its own run.
    set_hooks(&format!(
        "{}, {}, {}",
        hook(&hd, "a", 0, ""),
        hook(&hd, "b", 1, ""),
        hook(&hd, "c", 0, "")
    ));
    let before = count();
    let (d, rep) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "hook_failed"), "{e:?}");
    assert!(e.text.contains("hook b pre exited 1"), "{e:?}");
    assert_eq!(count(), before);
    assert_eq!(
        calls(&t),
        [
            "sweep",
            "a pre stage=pre pending=1 stamp=set",
            "b pre stage=pre pending=2 stamp=set",
            "b post stage=post pending=2 stamp=set",
            "a post stage=post pending=1 stamp=set",
            "tree released",
        ]
    );
    assert!(!paths.hooks_pending.exists());
    assert!(rep.id.is_none());

    // A pre past its timeout.
    set_hooks(&format!(
        r#"{{"name": "slow", "pre": ["/bin/sh", "-c", "exec sleep 30"], "post": ["{}", "slow", "post", "0"], "timeout_s": 1}}"#,
        hd.join("rec").display()
    ));
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!(e.code, "hook_failed", "{e:?}");
    assert!(e.text.contains("ran past its timeout (1 s)"), "{e:?}");
    assert!(calls(&t).iter().any(|l| l.starts_with("slow post")));

    // Busy right before the snapshots: exit 4, after the post hooks.
    set_hooks(&hook(&hd, "a", 0, ""));
    t.busy_at = Some(2);
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Deferred, "{d:?}");
    assert!(calls(&t).iter().any(|l| l.starts_with("a post")));
    assert!(!paths.hooks_pending.exists());
    t.busy_at = None;

    // F17: the run's SIGTERM while a lock-style pre holds: its post runs
    // on the way out, and ends the holder.
    set_hooks(&lock_hook);
    t.stop_at_tree = true;
    let before = count();
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "interrupted"), "{e:?}");
    assert_eq!(count(), before);
    let c = calls(&t);
    assert!(c.contains(&"lock post released".to_string()), "{c:?}");
    let at = |s: &str| c.iter().position(|l| l == s).unwrap();
    assert!(at("lock post released") < at("tree released"), "{c:?}");
    assert!(!holder_alive());
    assert!(!paths.hooks_pending.exists());
    t.stop_at_tree = false;

    // The signal during a pre (once it has started): it is stopped, and
    // its post runs.
    let started = hd.join("long.started");
    set_hooks(&format!(
        r#"{{"name": "long", "pre": ["/bin/sh", "-c", "echo > {}; exec sleep 30"], "post": ["{}", "long", "post", "0"]}}"#,
        started.display(),
        hd.join("rec").display()
    ));
    let t0 = std::time::Instant::now();
    let (d, _) = std::thread::scope(|s| {
        s.spawn(|| {
            while !started.exists() && t0.elapsed() < std::time::Duration::from_secs(60) {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            STOP.store(true, Ordering::SeqCst);
        });
        run(&mut t, false)
    });
    let e = d.unwrap_err();
    assert_eq!(e.code, "interrupted", "{e:?}");
    assert!(t0.elapsed() < std::time::Duration::from_secs(60));
    assert!(calls(&t).iter().any(|l| l.starts_with("long post")));

    // A panic in a step: the posts still run.
    set_hooks(&hook(&hd, "a", 0, ""));
    t.panic_at_tree = true;
    let (d, _) = run(&mut t, false);
    assert_eq!(d.unwrap_err().code, "panic");
    assert!(calls(&t).iter().any(|l| l.starts_with("a post")));
    assert!(!paths.hooks_pending.exists());
    t.panic_at_tree = false;

    // A killed run (SIGKILL: nothing of its own ran its post): its holder
    // still holds, its post in hooks-pending.  The next run runs it first
    // of all, before the sweep and the pres.
    let held = std::process::Command::new("/bin/sh")
        .arg(hd.join("hold"))
        .status()
        .unwrap();
    assert!(held.success());
    assert!(holder_alive());
    pending::write(
        &paths.hooks_pending,
        &[pending::Entry {
            name: "lock".into(),
            post: Some(vec![hd.join("release").display().to_string()]),
            timeout_s: 60,
            run: "20261221-000000".into(),
            group: None,
        }],
    )
    .unwrap();
    set_hooks(&hook(&hd, "a", 0, ""));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let c = calls(&t);
    assert_eq!(c[0], "lock post released", "{c:?}");
    assert_eq!(c[1], "sweep", "{c:?}");
    assert!(!holder_alive());
    assert!(!paths.hooks_pending.exists());
    assert!(rep.hooks[0].pending && rep.hooks[0].end.ok());
    assert!(
        rep.said.iter().any(|l| l.contains("a killed run left")),
        "{:?}",
        rep.said
    );

    // A dry run leaves a pending file alone, said.
    pending::write(
        &paths.hooks_pending,
        &[pending::Entry {
            name: "x".into(),
            post: Some(vec![
                hd.join("rec").display().to_string(),
                "x".into(),
                "post".into(),
                "0".into(),
            ]),
            timeout_s: 60,
            run: "20261221-000000".into(),
            group: None,
        }],
    )
    .unwrap();
    let (d, rep) = run(&mut t, true);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    assert!(paths.hooks_pending.exists());
    assert!(!calls(&t).iter().any(|l| l.starts_with("x post")));
    assert!(
        rep.said
            .iter()
            .any(|l| l.contains("a dry run doesn't run them"))
    );

    // A pending file others could write: never run, the run stops.
    std::fs::set_permissions(&paths.hooks_pending, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "hooks_pending"), "{e:?}");
    assert!(!calls(&t).iter().any(|l| l.starts_with("x post")));
    std::fs::set_permissions(&paths.hooks_pending, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (d, _) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    assert!(
        calls(&t)
            .iter()
            .any(|l| l.starts_with("x post stage=post pending=1"))
    );
    assert!(!paths.hooks_pending.exists());

    // A pre killed by the run's own signal (systemd's stop reaches the
    // hook too): stopped, not failed, whatever on_fail says.
    let s_started = hd.join("self.started");
    let flagged = hd.join("flagged");
    set_hooks(&format!(
        r#"{{"name": "selfkill", "pre": ["/bin/sh", "-c", "echo > {}; while [ ! -e {} ]; do sleep 0.05; done; kill -TERM $$; sleep 5"], "on_fail": "warn", "covers": ["postgresql"]}}"#,
        s_started.display(),
        flagged.display()
    ));
    let t0 = std::time::Instant::now();
    let (d, rep) = std::thread::scope(|s| {
        s.spawn(|| {
            while !s_started.exists() && t0.elapsed() < std::time::Duration::from_secs(60) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            STOP.store(true, Ordering::SeqCst);
            write(&flagged, b"");
        });
        run(&mut t, false)
    });
    let e = d.unwrap_err();
    assert_eq!(e.code, "interrupted", "{e:?}");
    assert!(
        !rep.said.iter().any(|l| l.contains("on_fail warn")),
        "{:?}",
        rep.said
    );
    assert!(!rep.said.iter().any(|l| l.contains("its pre failed")));

    // While a pre runs, its process group is in hooks-pending (with its
    // post's entry, or one of its own; recorded once it started, so the
    // pres read the file a second on); struck once it ended.
    let during = hd.join("during");
    let solo = hd.join("during.solo");
    set_hooks(&format!(
        r#"{{"name": "g", "pre": ["/bin/sh", "-c", "sleep 1; cat {pend} > {}"], "post": ["{}", "g", "post", "0"]}}, {{"name": "solo", "pre": ["/bin/sh", "-c", "sleep 1; cat {pend} > {}"]}}"#,
        during.display(),
        hd.join("rec").display(),
        solo.display()
    ));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let g = pending::parse(&std::fs::read_to_string(&during).unwrap()).unwrap();
    assert_eq!(g.len(), 1);
    assert!(g[0].group.is_some_and(|g| g.pgid > 1), "{g:?}");
    let s = pending::parse(&std::fs::read_to_string(&solo).unwrap()).unwrap();
    assert_eq!(s.len(), 2, "{s:?}");
    assert!(s[0].group.is_none() && s[0].post.is_some(), "{s:?}");
    assert!(s[1].group.is_some() && s[1].post.is_none(), "{s:?}");
    assert!(!paths.hooks_pending.exists());

    // A killed run's pre still running (its leader gone with the run, a
    // dump of its group going on): ended first of all, before any post.
    let sleeper = hd.join("sleeper.pid");
    let told = std::sync::Mutex::new(None);
    let tell = |g: Group| *told.lock().unwrap() = Some(g);
    let o = exec::run(&Cmd {
        name: "dump",
        stage: Stage::Pre,
        argv: &[
            "/bin/sh".into(),
            "-c".into(),
            format!(
                "sleep 600 >/dev/null 2>&1 & echo $! > {}",
                sleeper.display()
            ),
        ],
        timeout_s: 60,
        stamp: "20261221-000001",
        setup_again: "",
        stop: None,
        log: None,
        redactor: &Arc::new(Redactor::new()),
        spawned: Some(&tell),
    });
    assert!(o.end.ok(), "{o:?}");
    let g = told.lock().unwrap().expect("its group");
    let alive = |pidf: &Path| {
        std::fs::read_to_string(pidf)
            .ok()
            .and_then(|p| p.trim().parse::<u32>().ok())
            .is_some_and(|p| {
                std::fs::read_to_string(format!("/proc/{p}/stat"))
                    .is_ok_and(|s| !s.contains(") Z "))
            })
    };
    assert!(alive(&sleeper));
    script(
        &hd.join("check"),
        &format!(
            "p=$(cat {}); s=$(cut -d' ' -f3 /proc/$p/stat 2>/dev/null); if [ -n \"$s\" ] && [ \"$s\" != Z ]; then echo 'check post: alive' >> {cf}; else echo 'check post: gone' >> {cf}; fi",
            sleeper.display()
        ),
    );
    pending::write(
        &paths.hooks_pending,
        &[
            pending::Entry {
                name: "check".into(),
                post: Some(vec![hd.join("check").display().to_string()]),
                timeout_s: 60,
                run: "20261221-000001".into(),
                group: None,
            },
            pending::Entry {
                name: "dump".into(),
                post: None,
                timeout_s: 60,
                run: "20261221-000001".into(),
                group: Some(g),
            },
        ],
    )
    .unwrap();
    set_hooks(&hook(&hd, "a", 0, ""));
    let (d, rep) = run(&mut t, false);
    assert_eq!(code(&d), Exit::Checked, "{d:?} {:?}", rep.said);
    let c = calls(&t);
    assert_eq!(c[0], "check post: gone", "{c:?}");
    assert_eq!(c[1], "sweep", "{c:?}");
    assert!(!alive(&sleeper));
    assert!(
        rep.said
            .iter()
            .any(|l| l
                .contains("hook dump's pre was still running when run 20261221-000001 was killed")),
        "{:?}",
        rep.said
    );
    assert_eq!(rep.hooks.iter().filter(|h| h.pending).count(), 1);
    assert!(!paths.hooks_pending.exists());

    // A hook's command others could change: refused before any pre.
    let open = hd.join("open");
    script(&open, &format!("echo 'open pre' >> {cf}"));
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    set_hooks(&format!(
        r#"{}, {{"name": "open", "pre": ["{}"]}}"#,
        hook(&hd, "a", 0, ""),
        open.display()
    ));
    let (d, _) = run(&mut t, false);
    let e = d.unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Failed, "hook_failed"), "{e:?}");
    assert!(
        e.text.contains("is refused, as it would run as root"),
        "{e:?}"
    );
    assert!(
        !calls(&t)
            .iter()
            .any(|l| l.starts_with("a pre") || l == "open pre")
    );
    let (d, rep) = run(&mut t, true);
    assert_eq!(code(&d), Exit::Checked, "{d:?}");
    assert!(rep.said.iter().any(|l| l.contains("a run stops at it")));
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
}
