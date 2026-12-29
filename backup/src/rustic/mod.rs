//! The rustic-bko driver (docs/design/bko-backup.md, build step BB2):
//! every call bko-backup makes to the bundle's rustic-bko, as a child
//! process (decision 3), never linked.
//!
//! - Every call gets the empty `-P` profile (made here, in the run's
//!   private directory), `--no-progress`, the password file and the
//!   cache (`--cache-dir`, or `--no-cache`: every `check`, which with a
//!   cache would compare it with itself).
//! - The repository goes in `RUSTIC_REPOSITORY`, never on argv (no `-r`),
//!   so a REST login's URL, password included, stays out of `ps`; the
//!   login's password is filtered out of rustic-bko's standard error
//!   (redact.rs, bs1-rustic's filter ported).
//! - `RUSTIC_STRICT_EXIT=true` on every call: a backup that couldn't read
//!   everything exits 3 with its snapshot saved; an interrupt exits 130.
//! - The environment is only that (and `PATH`, `LC_ALL=C`): the caller's
//!   `RUSTIC_*` and `RESTIC_*` variables never reach it.
//! - Version gate: `backup --help` must offer `--add-file`.
//! - On a local repository a pack counts as damaged only while the drive
//!   answers, and one a check couldn't read is read once more (local.rs).
//!
//! Each call's standard error goes, filtered, to the log the driver is
//! given, under the command line it ran.

pub mod argv;
pub mod exec;
pub mod local;
pub mod parse;
pub mod redact;

pub use argv::{AddFile, Backup, Cache, Glob, ReadData, TagChange, UNCHECKED};
pub use exec::End;
pub use parse::{Findings, PackFinding, PackTrouble, PruneSaid, RepoConfig, Snapshot};

use crate::program::Program;
use exec::{Call, Ran};
use local::{Drive, LocalDrive, PackRead};
use redact::Redactor;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The empty profile's name in the run's private directory (as bko-holt
/// load's, load/archprofile.rs).
pub const PROFILE: &str = "archiver-profile.toml";

/// The packs a check reads by name, listed in the run's private directory
/// (`Rustic::check`, when the trees can't be walked).
const BY_NAME: &str = "packs-by-name";

/// The children's `PATH`.
pub const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// How long a probe (`cat config`) may take: rustic-bko's REST backend
/// retries a server it can't reach for about 31 s before it gives up.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(180);
/// `snapshots_after_stop`'s time limit, and that of all the calls after
/// `Rustic::after_stop` together: a stopped run doesn't wait long.
pub const AFTER_STOP: Duration = Duration::from_secs(60);

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

/// A REST login's URL, password included: held, never shown.
pub struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        bko_holt::recovery::zeroize_string(&mut self.0);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::state::without_password(&self.0))
    }
}

/// Where the repository is.
#[derive(Debug)]
pub enum Repo {
    /// A directory (on the target drive, mounted).
    Local(PathBuf),
    /// A rest-server URL with no password (none, or a login whose
    /// password the server doesn't ask for).
    Rest(String),
    /// A rest-server URL with its login's password, read from the 0600
    /// file `rest-url` (Secrets).
    RestLogin(Secret),
}

impl Repo {
    /// # Errors
    ///
    /// PATH isn't absolute and UTF-8, or holds a control character.
    pub fn local(path: impl Into<PathBuf>) -> Result<Self, String> {
        // autorewritten
        let path = path.into();
        let usable = path
            .to_str()
            .is_some_and(|p| p.starts_with('/') && !p.chars().any(char::is_control));
        if !usable {
            return Err(format!(
                "the repository {}: not an absolute path",
                path.display()
            ));
        }
        Ok(Repo::Local(path))
    }

    /// # Errors
    ///
    /// URL isn't a rest-server URL, or holds a password.
    pub fn rest(url: &str) -> Result<Self, String> {
        crate::config::rest_url_ok(url, false)?;
        Ok(Repo::Rest(url.to_string()))
    }

    /// URL, a login's without its password, with that password, PW (as
    /// typed, not percent-encoded): setup's, before `rest-url` is written.
    ///
    /// # Errors
    ///
    /// URL isn't a rest-server URL with a login, or holds a password.
    pub fn rest_with_password(url: &str, pw: &str) -> Result<Self, String> {
        crate::config::rest_url_ok(url, false)?;
        // A `Secret` before it is checked, so a refused one is wiped too.
        let full = crate::state::with_password(url, pw)
            .map(Secret)
            .ok_or("no login's user name in it")?;
        crate::config::rest_url_ok(&full.0, true)?;
        Ok(Repo::RestLogin(full))
    }

    /// The same repository again, for another driver.
    #[must_use]
    pub fn again(&self) -> Self {
        match self {
            Repo::Local(path) => Repo::Local(path.clone()),
            Repo::Rest(url) => Repo::Rest(url.clone()),
            Repo::RestLogin(url) => Repo::RestLogin(Secret(url.0.clone())),
        }
    }

    /// The bytes of the state's `rest-url` file, for a REST login.
    pub fn rest_url_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Repo::RestLogin(url) => Some(format!("{}\n", url.0).into_bytes()),
            Repo::Local(_) | Repo::Rest(_) => None,
        }
    }

    /// The URL in FILE (the state's `rest-url`: the tool's own, 0600).
    ///
    /// # Errors
    ///
    /// FILE isn't such a file, or doesn't hold a rest-server URL.
    pub fn rest_login(file: &Path) -> Result<Self, String> {
        // autorewritten
        let shown = file.display();
        let name = file.file_name().and_then(|name| name.to_str());
        let Some((dir, name)) = file.parent().zip(name) else {
            return Err(format!("{shown}: not a file's path"));
        };
        let mut text = crate::state::read_own(dir, name, 4096)?
            .ok_or_else(|| format!("{shown} isn't there"))?;
        let url = Secret(text.trim_end_matches('\n').to_string());
        bko_holt::recovery::zeroize_string(&mut text);
        crate::config::rest_url_ok(&url.0, true).map_err(|e| format!("{shown}: {e}"))?;
        Ok(Repo::RestLogin(url))
    }

    /// As it may be shown (no password).
    pub fn shown(&self) -> String {
        match self {
            Repo::Local(path) => path.display().to_string(),
            Repo::Rest(url) => url.clone(),
            Repo::RestLogin(url) => format!("{url:?}"),
        }
    }

    /// `RUSTIC_REPOSITORY`'s value, a login's password included.  A
    /// directory goes as `local:PATH`: rustic takes what comes before a
    /// location's first ':' as its backend, so a path with a ':' in it (a
    /// drive label's) would otherwise name no backend.
    fn value(&self) -> String {
        match self {
            Repo::Local(path) => format!("local:{}", path.to_string_lossy()),
            Repo::Rest(url) => url.clone(),
            Repo::RestLogin(url) => url.0.clone(),
        }
    }
}

/// A call that didn't do its job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// The command, e.g. `backup`, `cat config`.
    pub what: String,
    /// How it ended; None when it wasn't run (its arguments refused, or
    /// it couldn't be started), and for some answers that can't be used
    /// (`Failed::refused`).
    pub end: Option<End>,
    /// What it said about it (its standard error's telling line), or why
    /// it wasn't run or its answer can't be used.
    pub said: String,
    /// Its standard error's last lines, filtered.
    pub tail: Vec<String>,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Failed { what, said, .. } = self;
        match self.end {
            Some(end) if said.is_empty() => write!(f, "rustic-bko {what} {end}"),
            Some(end) => write!(f, "rustic-bko {what} {end}: {said}"),
            None => write!(f, "rustic-bko {what}: {said}"),
        }
    }
}

/// `Failed::said`'s start when the repository's drive or server is full.
const NO_ROOM: &str = "no room left on the backup drive or server";

impl Failed {
    /// WHAT wasn't run, or its answer can't be used: WHY.
    fn refused(what: &str, why: impl Into<String>) -> Self {
        Failed {
            what: what.to_string(),
            end: None,
            said: why.into(),
            tail: Vec::new(),
        }
    }

    /// WHAT ran, as RAN tells, and failed.
    fn of(what: &str, ran: &Ran) -> Self {
        // autorewritten
        let mut said = parse::last_word(&ran.stderr);
        if parse::says_no_room(&ran.stderr) {
            // (Its message names the file alone, the cause far below it.)
            said = format!("{NO_ROOM} ({said})");
        }
        let last_40 = ran.stderr.len().saturating_sub(40)..;
        Failed {
            what: what.to_string(),
            end: Some(ran.end),
            said,
            tail: ran.stderr[last_40].to_vec(),
        }
    }

    /// Whether rustic-bko was interrupted (strict exit's 130, killed by
    /// SIGINT or SIGTERM, or stopped by the stop flag).
    pub fn interrupted(&self) -> bool {
        matches!(
            self.end,
            Some(End::Exit(130) | End::Signal(2 | 15) | End::Stopped)
        )
    }

    /// Whether the run's watch of its snapshots stopped rustic-bko.
    pub fn halted(&self) -> bool {
        self.end == Some(End::Halted)
    }

    /// Whether there was no room left to write in the repository
    /// (`parse::says_no_room`).
    pub fn no_room(&self) -> bool {
        self.said.starts_with(NO_ROOM)
    }
}

/// A backup that saved its snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub snapshot: Snapshot,
    /// rustic-bko exited 3 for files, directories or metadata it couldn't
    /// read, left out (Run step 9: listed, the run partial). Not when every
    /// warning it gave was about its parent (`parse::is_parent_warning`:
    /// blobs a damaged pack took out of the index, the file read again
    /// whole), which rustic-bko 0.12.0+backotter.10 counts as incomplete
    /// too though nothing is missing.
    pub partial: bool,
    /// Its `[WARN]` lines but the parent's: what it couldn't read
    /// (bko-stick-backup's `unreadable_list` reads these), the first
    /// `parse::MAX_LISTED`.
    pub warnings: Vec<String>,
    /// Such `[WARN]` lines counted but not listed.
    pub warnings_left_out: usize,
    /// `[WARN]` lines about the parent (counted, each in the log).
    pub parent_warnings: usize,
}

impl Saved {
    /// How many entries it said it couldn't read (`partial:N`).
    pub fn unreadable(&self) -> usize {
        self.warnings.len() + self.warnings_left_out
    }
}

/// A check's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// rustic-bko found nothing wrong, or nothing that stood when the
    /// packs were read once more.
    pub passed: bool,
    pub findings: Findings,
}

/// What `dump` gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Dumped {
    Bytes(Vec<u8>),
    /// The path isn't in the snapshot.
    NotInTree,
}

/// What a probe of the repository (`cat config`) found (Targets: "its
/// errors sorted").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// There, and the password opens it.
    Opens(RepoConfig),
    /// There, and the password opens none of its keys.
    WrongPassword,
    /// No repository config: nothing there; or, on a REST server, any
    /// answer to `HEAD config` but a success, a refused login (401, 403)
    /// and a server error (500) included: rustic-bko
    /// 0.12.0+backotter.8's REST backend can't tell them apart.
    NoConfig,
    /// The server couldn't be reached (refused, no route or name, TLS),
    /// or the probe took over `PROBE_TIMEOUT`.
    Unreachable(String),
    /// Anything else.
    Failed(Failed),
}

/// The driver: one rustic-bko, one repository, one password.
pub struct Rustic {
    exe: Program,
    globals: argv::Globals,
    repo: Repo,
    /// The drive a local repository is on.
    drive: Option<Box<dyn Drive>>,
    redactor: Redactor,
    log: Option<std::fs::File>,
    stop: Option<&'static AtomicBool>,
    halt: Option<&'static AtomicBool>,
    /// When the calls after `after_stop` end.
    until: Option<Instant>,
}

impl std::fmt::Debug for Rustic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rustic")
            .field("exe", &self.exe)
            .field("globals", &self.globals)
            .field("repo", &self.repo.shown())
            .finish_non_exhaustive()
    }
}

impl Rustic {
    /// The driver for EXE (the bundle's rustic-bko, its checked copy), its
    /// empty profile made in `WORK_DIR` (the run's private directory, made
    /// 0700 when it isn't there; its parent must be), `PASSWORD_FILE` read
    /// by rustic-bko (never here), REPO and CACHE.
    ///
    /// # Errors
    ///
    /// A path that can't be given, or the profile can't be made.
    pub fn new(
        exe: impl Into<Program>,
        work_dir: &Path,
        password_file: impl Into<PathBuf>,
        repo: Repo,
        cache: Cache,
    ) -> Result<Self, String> {
        // autorewritten
        let exe = exe.into();
        if !exe.name().is_absolute() {
            return Err(format!(
                "rustic-bko {}: not an absolute path",
                exe.name().display()
            ));
        }
        crate::state::write_file(work_dir, PROFILE, b"")?;
        let globals = argv::Globals {
            profile: work_dir.join(PROFILE),
            password_file: password_file.into(),
            cache,
        };
        // Each call that takes them builds them anew; a path that can't be
        // given is said here, before any call.
        globals.args()?;

        let mut drive: Option<Box<dyn Drive>> = None;
        let mut redactor = Redactor::new();
        match &repo {
            Repo::Local(dir) => drive = Some(Box::new(LocalDrive::new(dir.clone()))),
            Repo::Rest(_) => {}
            Repo::RestLogin(url) => {
                if let Some(password) = redact::url_password(&url.0) {
                    redactor.learn_url_password(password);
                }
            }
        }
        Ok(Rustic {
            exe,
            globals,
            repo,
            drive,
            redactor,
            log: None,
            stop: None,
            halt: None,
            until: None,
        })
    }

    /// Every call's command line and filtered standard error go to LOG
    /// from now on.
    pub fn log_to(&mut self, log: std::fs::File) {
        self.log = Some(log);
    }

    /// Every call from now on is stopped (SIGTERM, then SIGKILL after
    /// `exec::GRACE`), or not started, once FLAG is set: bko-backup's
    /// SIGTERM, SIGINT and SIGHUP handlers set it (Run step 0), so the
    /// exit path finds rustic-bko gone before it unmounts the tree. The
    /// call then fails `interrupted`.
    pub fn stop_on(&mut self, flag: &'static AtomicBool) {
        self.stop = Some(flag);
    }

    /// The stop flag stops no call from now on; all of them together end
    /// within `AFTER_STOP`: the tags a stopped run still has to write.
    pub fn after_stop(&mut self) {
        self.stop = None;
        self.until = Some(Instant::now() + AFTER_STOP);
    }

    /// Every call from now on is stopped as by `stop_on`, or not started,
    /// once FLAG is set (the run's watch of its LVM snapshots, during the
    /// backup alone; None: no longer). The call then fails `halted`.
    pub fn halt_on(&mut self, flag: Option<&'static AtomicBool>) {
        self.halt = flag;
    }

    /// The drive of a local repository is asked through D from now on.
    pub fn on_drive(&mut self, d: Box<dyn Drive>) {
        if matches!(self.repo, Repo::Local(_)) {
            self.drive = Some(d);
        }
    }

    /// The cache the calls use from now on (`check` uses none); the one
    /// they used.
    pub fn use_cache(&mut self, cache: Cache) -> Cache {
        std::mem::replace(&mut self.globals.cache, cache)
    }

    pub fn repo(&self) -> &Repo {
        &self.repo
    }

    /// What starts it.
    pub fn exe(&self) -> &Path {
        self.exe.start()
    }

    /// A call's whole environment. `WITH_REPO`: the repository in it, and
    /// with it a login's password: wipe it after use.
    fn env(&self, with_repo: bool) -> Vec<(String, String)> {
        // autorewritten
        let mut env = vec![
            ("PATH".to_string(), PATH.to_string()),
            ("LC_ALL".to_string(), "C".to_string()),
        ];
        if with_repo {
            env.push(("RUSTIC_STRICT_EXIT".to_string(), "true".to_string()));
            env.push(("RUSTIC_REPOSITORY".to_string(), self.repo.value()));
        }
        env
    }

    /// The argv a call runs with: the globals, then ARGS.
    ///
    /// # Errors
    ///
    /// The globals can't be given, or the whole holds a word of
    /// `argv::NEVER`.
    pub fn argv(&self, args: &[String]) -> Result<Vec<String>, String> {
        // autorewritten
        let mut globals = self.globals.clone();
        if args.first().is_some_and(|command| command == "check") {
            // With a cache it would compare the cache with itself.
            globals.cache = Cache::None;
        }
        let mut argv = globals.args()?;
        argv.extend_from_slice(args);
        match argv::forbidden(&argv) {
            Some(bad) => Err(format!("{bad:?} never goes on rustic-bko's command line")),
            None => Ok(argv),
        }
    }

    /// Runs ARGS (after the globals, unless BARE: `--help`, `--version`)
    /// to its end, however it ends: at most MAX bytes of standard output,
    /// at most TIMEOUT long. WHAT names the call in an error.
    fn run(
        &self,
        what: &str,
        args: Result<Vec<String>, String>,
        bare: bool,
        max: u64,
        timeout: Option<Duration>,
    ) -> Result<Ran, Failed> {
        self.run_with(what, args, bare, max, timeout, &mut |_| {})
    }

    /// `run`, each filtered standard error line also given to EACH.
    fn run_with(
        &self,
        what: &str,
        args: Result<Vec<String>, String>,
        bare: bool,
        max: u64,
        timeout: Option<Duration>,
        each: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Ran, Failed> {
        // autorewritten
        self.run_call(what, args, bare, max, timeout, self.stop, each)
    }

    /// `run_with`, stopped by STOP (None: not by the stop flag).
    #[allow(
        clippy::too_many_arguments,
        reason = "run_with's, and the flag that stops it"
    )]
    fn run_call(
        &self,
        what: &str,
        args: Result<Vec<String>, String>,
        bare: bool,
        max: u64,
        timeout: Option<Duration>,
        stop: Option<&'static AtomicBool>,
        each: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Ran, Failed> {
        // autorewritten
        let refused = |why: String| Failed::refused(what, why);
        let mut argv = args.map_err(refused)?;
        if !bare {
            argv = self.argv(&argv).map_err(refused)?;
        }
        // The call's own limit, or what is left of `after_stop`'s: the
        // shorter one of those there are.
        let left = self
            .until
            .map(|end| end.saturating_duration_since(Instant::now()));
        let timeout = timeout.into_iter().chain(left).min();

        let mut env = self.env(!bare);
        let ran = exec::run(
            &Call {
                exe: &self.exe,
                argv: &argv,
                env: &env,
                stdout_max: max,
                timeout,
                redactor: &self.redactor,
                stop,
                halt: self.halt,
                log: self.log.as_ref(),
                kill: true,
            },
            each,
        );
        // Before anything returns: a login's password is in it.
        for (_, value) in &mut env {
            bko_holt::recovery::zeroize_string(value);
        }
        ran.map_err(refused)
    }

    /// `run`, which must exit 0.
    fn ok(&self, what: &str, args: Result<Vec<String>, String>, max: u64) -> Result<Ran, Failed> {
        let ran = self.run(what, args, false, max, None)?;
        match ran.end {
            End::Exit(0) => Ok(ran),
            _ => Err(Failed::of(what, &ran)),
        }
    }

    /// What rustic-bko says of itself, WHAT its whole command line: no
    /// repository, no globals, at most MAX bytes.
    fn about(&self, what: &str, max: u64) -> Result<Ran, Failed> {
        let args = what.split(' ').map(String::from).collect();
        self.run(what, Ok(args), true, max, Some(Duration::from_secs(60)))
    }

    /// `rustic-bko --version`'s first line.
    ///
    /// # Errors
    ///
    /// It didn't run, or said nothing.
    pub fn version(&self) -> Result<String, Failed> {
        let ran = self.about("--version", 64 * KIB)?;
        let out = String::from_utf8_lossy(&ran.stdout);
        let line = out.lines().next().unwrap_or_default().trim();
        if ran.end != End::Exit(0) || line.is_empty() {
            return Err(Failed::of("--version", &ran));
        }
        Ok(line.to_string())
    }

    /// The version gate (decision 3): `backup --help` must offer
    /// `--add-file`. Its version line.
    ///
    /// # Errors
    ///
    /// It doesn't, or doesn't run.
    pub fn gate(&self) -> Result<String, Failed> {
        // autorewritten
        let version = self.version()?;
        let ran = self.about("backup --help", 4 * MIB)?;
        if ran.end != End::Exit(0) {
            return Err(Failed::of("backup --help", &ran));
        }
        if !parse::has_add_file(&String::from_utf8_lossy(&ran.stdout)) {
            return Err(Failed::refused(
                "backup --help",
                format!(
                    "{version} has no --add-file, which every backup needs to carry its own layout"
                ),
            ));
        }
        Ok(version)
    }

    /// `init`: a new repository; its config.
    ///
    /// # Errors
    ///
    /// rustic-bko's.
    pub fn init(&self) -> Result<RepoConfig, Failed> {
        self.ok("init", Ok(vec!["init".into()]), MIB)?;
        self.cat_config()
    }

    /// `cat config`.
    ///
    /// # Errors
    ///
    /// rustic-bko's, or a config it can't be read from.
    pub fn cat_config(&self) -> Result<RepoConfig, Failed> {
        let args = vec!["cat".into(), "config".into()];
        let ran = self.ok("cat config", Ok(args), 64 * KIB)?;
        Self::config_of(&ran)
    }

    /// The config that RAN, a `cat config`, wrote.
    fn config_of(ran: &Ran) -> Result<RepoConfig, Failed> {
        parse::repo_config(&String::from_utf8_lossy(&ran.stdout))
            .map_err(|e| Failed::refused("cat config", e))
    }

    /// Whether the repository is there and opens (Targets: probed at
    /// setup and each run).
    pub fn probe(&self) -> Probe {
        // autorewritten
        let args = vec!["cat".into(), "config".into()];
        let limit = Some(PROBE_TIMEOUT);
        let ran = match self.run("cat config", Ok(args), false, 64 * KIB, limit) {
            Ok(ran) => ran,
            Err(e) => return Probe::Failed(e),
        };
        let stderr = &ran.stderr;
        match ran.end {
            End::Exit(0) => Self::config_of(&ran).map_or_else(Probe::Failed, Probe::Opens),
            End::TimedOut => {
                Probe::Unreachable(format!("no answer in {} s", PROBE_TIMEOUT.as_secs()))
            }
            _ if parse::says_no_config(stderr) => Probe::NoConfig,
            _ if parse::says_wrong_password(stderr) => Probe::WrongPassword,
            _ if parse::says_unreachable(stderr) => {
                // The last request's own error says why.
                let request = stderr
                    .iter()
                    .rfind(|l| l.contains("error sending request"))
                    .map(|l| l.trim().to_string());
                Probe::Unreachable(request.unwrap_or_else(|| parse::last_word(stderr)))
            }
            _ => Probe::Failed(Failed::of("cat config", &ran)),
        }
    }

    /// `snapshots --json`: every snapshot, oldest first.
    ///
    /// # Errors
    ///
    /// rustic-bko's, or a list it can't be read from.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>, Failed> {
        self.list_snapshots(None, self.stop)
    }

    /// `snapshots`, run even once the stop flag is set, within
    /// `AFTER_STOP`: a read only, for a stopped run's result to name its
    /// snapshot by the ID a tag change interrupted mid-way left it with.
    ///
    /// # Errors
    ///
    /// As `snapshots`, or it took longer.
    pub fn snapshots_after_stop(&self) -> Result<Vec<Snapshot>, Failed> {
        self.list_snapshots(Some(AFTER_STOP), None)
    }

    /// `snapshots`, at most TIMEOUT long, stopped by STOP.
    fn list_snapshots(
        &self,
        timeout: Option<Duration>,
        stop: Option<&'static AtomicBool>,
    ) -> Result<Vec<Snapshot>, Failed> {
        // autorewritten
        let what = "snapshots";
        let args = Ok(vec![what.into(), "--json".into()]);
        let ran = self.run_call(what, args, false, 256 * MIB, timeout, stop, &mut |_| {})?;
        if ran.end != End::Exit(0) {
            return Err(Failed::of(what, &ran));
        }
        parse::snapshots(&String::from_utf8_lossy(&ran.stdout))
            .map_err(|e| Failed::refused(what, e))
    }

    /// Run step 9's backup. Exit 3 is a snapshot saved less what couldn't
    /// be read (`partial`).
    ///
    /// # Errors
    ///
    /// Nothing saved, or no snapshot document to say what was.
    pub fn backup(&self, b: &Backup) -> Result<Saved, Failed> {
        // autorewritten
        let mut warnings = Vec::new();
        let mut warnings_left_out = 0;
        let mut parent_warnings = 0;
        // Counted as they come: only the last lines are kept.
        let ran = self.run_with("backup", b.args(), false, 4 * MIB, None, &mut |line| {
            let Some(warning) = line.strip_prefix("[WARN] ") else {
                return;
            };
            if parse::is_parent_warning(warning) {
                parent_warnings += 1;
            } else if warnings.len() < parse::MAX_LISTED {
                warnings.push(warning.to_string());
            } else {
                warnings_left_out += 1;
            }
        })?;
        let exit3 = match ran.end {
            End::Exit(0) => false,
            End::Exit(3) => true,
            _ => return Err(Failed::of("backup", &ran)),
        };
        let snapshot = bko_holt::json::parse(String::from_utf8_lossy(&ran.stdout).trim())
            .map_err(|e| format!("its --json output: {e:?}"))
            .and_then(|document| parse::snapshot(&document))
            .map_err(|said| Failed {
                said,
                ..Failed::of("backup", &ran)
            })?;
        let partial = parse::partial(
            exit3,
            warnings.len() + warnings_left_out,
            parent_warnings,
            snapshot.error_count,
        );
        Ok(Saved {
            snapshot,
            partial,
            warnings,
            warnings_left_out,
            parent_warnings,
        })
    }

    /// What is read next of a local repository comes from its drive, not
    /// from the memory an earlier step wrote it through (`Drive::fresh`).
    /// Every check that reads packs starts so.
    ///
    /// # Errors
    ///
    /// The drive can't be synced: what it was given may not be on it.
    pub fn fresh(&self) -> Result<(), Failed> {
        let Some(drive) = self.drive.as_deref() else {
            return Ok(());
        };
        drive
            .fresh()
            .map_err(|e| Failed::refused("check", format!("the backup drive can't be synced: {e}")))
    }

    /// `check`: IDS (none: every snapshot), reading READ. A check that
    /// found something is `passed: false`, not an error. Its findings are
    /// read from every line of its standard error, however many. A local
    /// repository's packs are then judged (`judged`).
    ///
    /// # Errors
    ///
    /// It couldn't check (the repository didn't open, the backend failed
    /// before the check could end, it was stopped): any end but exit 0,
    /// or exit 1 with rustic's "check found errors!". A local
    /// repository's drive that can't be synced, or no longer answers.
    pub fn check(&self, ids: &[String], read: ReadData) -> Result<Checked, Failed> {
        if read == ReadData::None {
            // No pack read: none to judge.
            return self.check_with(argv::check(ids, read));
        }
        let every = read == ReadData::All;
        self.fresh()?;
        let checked = self.check_with(argv::check(ids, read))?;
        self.judged(ids, every, checked)
    }

    /// `check --read-data --read-data-packs-from=FILE ID...` (Run step
    /// 14): the trees of the snapshots IDS (at least one; which packs are
    /// read doesn't depend on them), and in full exactly the packs FILE
    /// names (whole IDs, white space between them), no other. A named
    /// pack the repository has only in the index is a finding
    /// (`PackTrouble::Missing`); one the index hasn't is
    /// `PackTrouble::NotIndexed`, not damage (both by the whole ID). FILE
    /// is the caller's own record of the packs (a file in state): it must
    /// name at least one pack, else rustic-bko refuses (`Failed`).
    ///
    /// # Errors
    ///
    /// As `check`; no snapshot ID, one that isn't whole, FILE isn't
    /// absolute, or names no pack or a word that isn't a whole pack ID.
    pub fn check_packs(&self, ids: &[String], file: &Path) -> Result<Checked, Failed> {
        self.fresh()?;
        let checked = self.check_with(argv::check_packs(ids, file))?;
        self.judged(ids, false, checked)
    }

    /// What C, a check of the snapshots IDS on a local repository, says of
    /// its packs, judged against the drive. When the trees couldn't be
    /// walked rustic-bko read no pack and named none: the packs the index
    /// names are read by name (EVERY one, or the tree packs). Each pack it
    /// couldn't read, or didn't find, is then read once more (`judge_doubtful`).
    /// None counts as damaged unless the drive still answers.
    ///
    /// # Errors
    ///
    /// The drive doesn't answer, or a call failed: nothing is known of the
    /// packs.
    fn judged(&self, ids: &[String], every: bool, mut c: Checked) -> Result<Checked, Failed> {
        // autorewritten
        let Some(drive) = self.drive.as_deref() else {
            return Ok(c);
        };
        if c.passed {
            return Ok(c);
        }
        Self::still_answers(drive)?;
        // A tree the index lacks stops it too: with no pack damaged,
        // `check --repair` tags its snapshot and reads again.
        let gone = every && c.findings.missing_trees > 0 && !c.findings.damaged().is_empty();
        if c.findings.unread_trees > 0 || gone {
            c.findings.add_packs(self.read_by_name(ids, every)?);
        }
        self.judge_doubtful(drive, &mut c)?;
        if !c.findings.damaged().is_empty() {
            // It may have gone during those reads.
            Self::still_answers(drive)?;
        }
        Ok(c)
    }

    /// Fails when DRIVE no longer answers: a read that failed then says
    /// nothing about the pack.
    fn still_answers(drive: &dyn Drive) -> Result<(), Failed> {
        drive.answers().map_err(|e| {
            Failed::refused(
                "check",
                format!("the backup drive doesn't answer ({e}), so no pack counts as damaged"),
            )
        })
    }

    /// Reads each pack that C couldn't read, or didn't find, from DRIVE once
    /// more: whole, it is no finding; failing again, it is what that read
    /// says. C passes if one at least was read, no error is left but
    /// rustic-bko's own last word (that it found some), and none of its
    /// lines went unlisted.
    fn judge_doubtful(&self, drive: &dyn Drive, c: &mut Checked) -> Result<(), Failed> {
        // autorewritten
        let doubtful: Vec<&str> = c
            .findings
            .packs
            .iter()
            .filter(|p| matches!(p.kind, PackTrouble::Unreadable | PackTrouble::Missing))
            .map(|p| p.id.as_str())
            .collect();
        if doubtful.is_empty() {
            return Ok(());
        }
        // A finding often gives an ID's first digits alone: every pack in
        // the index whose ID starts so is read. A name that fits none is
        // left out, and its finding stays.
        let indexed: BTreeSet<String> = self.list_index_packs()?.into_iter().collect();
        let mut names = BTreeSet::new();
        let mut packs = BTreeSet::new();
        for name in doubtful {
            let ids: Vec<&String> = indexed
                .range(name.to_string()..)
                .take_while(|id| id.starts_with(name))
                .collect();
            if !ids.is_empty() {
                names.insert(name.to_string());
                packs.extend(ids);
            }
        }

        let mut now = Vec::new();
        for id in packs {
            if self.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
                return Err(Failed {
                    end: Some(End::Stopped),
                    ..Failed::refused("check", "")
                });
            }
            now.extend(self.read_again(drive, id));
        }
        c.findings.read_again(&names, now);
        c.passed = !names.is_empty()
            && c.findings.left_out == 0
            && c.findings
                .errors
                .iter()
                .all(|e| e.contains("check found errors"));
        Ok(())
    }

    /// The pack ID read once more from DRIVE, said in the log: what is
    /// wrong with it, None when nothing is.
    fn read_again(&self, drive: &dyn Drive, id: &str) -> Option<PackFinding> {
        // autorewritten
        let (trouble, why) = match drive.read_pack(id) {
            PackRead::Whole => (None, "whole".to_string()),
            PackRead::Wrong => (
                Some(PackTrouble::Corrupt),
                "its bytes aren't the ones written".to_string(),
            ),
            PackRead::Gone => (Some(PackTrouble::Missing), "it isn't there".to_string()),
            PackRead::Lost(e) => (Some(PackTrouble::Lost), e),
            PackRead::Unsure(e) => (Some(PackTrouble::Unreadable), e),
        };
        let line = format!("pack {id}, read once more: {why}");
        let mut log = self.log.as_ref().and_then(|f| f.try_clone().ok());
        exec::log_line(log.as_mut(), &format!("bko-backup: {line}"));
        trouble.map(|kind| PackFinding {
            id: id.to_string(),
            kind,
            line,
        })
    }

    /// The packs the index names, EVERY one or its tree packs, read in full
    /// by name (`check_packs`): what is found of them. Which snapshot it
    /// names doesn't matter: the first of IDS, or the newest there is.
    fn read_by_name(&self, ids: &[String], every: bool) -> Result<Findings, Failed> {
        // autorewritten
        let packs = self.index_packs(every)?;
        let id = match ids.first() {
            Some(id) => id.clone(),
            None => match self.snapshots()?.pop() {
                Some(newest) => newest.id,
                None => return Ok(Findings::default()),
            },
        };
        if packs.is_empty() {
            return Ok(Findings::default());
        }
        // In the run's private directory, beside the profile.
        let profile = &self.globals.profile;
        let dir = profile.parent().unwrap_or(profile);
        let list = format!("{}\n", packs.join("\n"));
        crate::state::write_file(dir, BY_NAME, list.as_bytes())
            .map_err(|e| Failed::refused("check", e))?;
        let checked = self.check_with(argv::check_packs(&[id], &dir.join(BY_NAME)))?;
        Ok(checked.findings)
    }

    /// Runs a `check` of ARGS.
    fn check_with(&self, args: Result<Vec<String>, String>) -> Result<Checked, Failed> {
        // autorewritten
        let mut findings = Findings::default();
        let mut found_errors = false;
        let ran = self.run_with("check", args, false, 4 * MIB, None, &mut |line| {
            findings.add(line);
            found_errors |= line.contains("check found errors!");
        })?;
        let passed = match ran.end {
            End::Exit(0) => findings.errors.is_empty(),
            End::Exit(1) if found_errors => false,
            _ => return Err(Failed::of("check", &ran)),
        };
        Ok(Checked { passed, findings })
    }

    /// `tag` ID (a whole ID): the snapshot as it is after the change,
    /// under its new ID (a tag change saves it anew; found by the ID it
    /// was first saved with, `parse::retagged`). The change made already
    /// by a call that a signal ended before it said so: as that left it.
    ///
    /// # Errors
    ///
    /// rustic-bko's, or the snapshot can't be found after, or doesn't
    /// show the change.
    pub fn tag(&self, id: &str, change: &TagChange) -> Result<Snapshot, Failed> {
        // autorewritten
        let refused = |why: String| Failed::refused("tag", why);
        let shows_it = |s: &Snapshot| match change {
            TagChange::Add(tags) => tags.iter().all(|t| s.has_tag(t)),
            TagChange::Remove(tags) => !tags.iter().any(|t| s.has_tag(t)),
        };

        let before = self.snapshots()?;
        let Some(was) = before.iter().find(|s| s.id == id) else {
            // Saved anew already, by a call cut short.
            return before
                .iter()
                .find(|s| s.original.as_deref() == Some(id) && shows_it(s))
                .cloned()
                .ok_or_else(|| refused(format!("no snapshot {id}")));
        };
        self.ok("tag", argv::tag(id, change), MIB)?;
        let after = self.snapshots()?;
        let now = parse::retagged(&before, &after, id).ok_or_else(|| {
            refused(format!(
                "snapshot {id} (first saved as {}) can't be found after its tag change",
                was.first_id()
            ))
        })?;
        if !shows_it(now) {
            return Err(refused(format!(
                "snapshot {} doesn't show the tag change",
                now.id
            )));
        }
        Ok(now.clone())
    }

    /// `forget ID...` (by ID only, never by a policy of rustic-bko's).
    ///
    /// # Errors
    ///
    /// rustic-bko's; no ID.
    pub fn forget(&self, ids: &[String]) -> Result<(), Failed> {
        self.ok("forget", argv::forget(ids), MIB).map(drop)
    }

    /// `prune`, rustic-bko's defaults.
    ///
    /// # Errors
    ///
    /// rustic-bko's.
    pub fn prune(&self) -> Result<(), Failed> {
        self.ok("prune", Ok(vec!["prune".into()]), MIB).map(drop)
    }

    /// `bko-backup prune`'s prune (`argv::prune_least`), and what it said
    /// it frees (DRY: would free). Stopped or failed at any point, it has
    /// deleted nothing a snapshot uses, and an index still names it all.
    ///
    /// # Errors
    ///
    /// rustic-bko's.
    pub fn prune_least(&self, instant: bool, dry: bool) -> Result<Option<PruneSaid>, Failed> {
        let ran = self.ok("prune", Ok(argv::prune_least(instant, dry)), MIB)?;
        Ok(parse::prune_said(&ran.stderr))
    }

    /// `key add --new-password-file FILE`: a second key (Setup step 8,
    /// the recovery words' password).
    ///
    /// # Errors
    ///
    /// rustic-bko's.
    pub fn key_add(&self, file: &Path) -> Result<(), Failed> {
        self.ok("key add", argv::key_add(file), MIB).map(drop)
    }

    /// `dump ID:PATH`, at most MAX bytes.
    ///
    /// # Errors
    ///
    /// rustic-bko's (more than MAX bytes included), but a path that isn't
    /// in the snapshot (`NotInTree`).
    pub fn dump(&self, id: &str, path: &str, max: u64) -> Result<Dumped, Failed> {
        // autorewritten
        let mut ran = self.run("dump", argv::dump(id, path), false, max, None)?;
        match ran.end {
            End::Exit(0) => Ok(Dumped::Bytes(ran.stdout)),
            End::Exit(1) if parse::says_not_in_tree(&ran.stderr) => Ok(Dumped::NotInTree),
            _ => {
                // What came of the file is wiped, not only freed.
                ran.stdout.fill(0);
                Err(Failed::of("dump", &ran))
            }
        }
    }

    /// `list packs`: every pack's whole ID (open question 19: a pack a
    /// check names by its first 8 hex digits, found; Run step 14: the
    /// packs before and after a prune).
    ///
    /// # Errors
    ///
    /// rustic-bko's; a line of its output that isn't a pack ID (a changed
    /// output must fail, never give a shorter list: step 14 would read
    /// fewer packs).
    pub fn list_packs(&self) -> Result<Vec<String>, Failed> {
        self.list("packs", parse::pack_ids)
    }

    /// `list indexpacks`: the whole ID of every pack the index names,
    /// whether the backend has it or not (`check --repair`: a damaged pack
    /// that is gone from the backend, or that an interrupted repair
    /// already moved out, is found here, not in `list_packs`).
    ///
    /// # Errors
    ///
    /// rustic-bko's; a line of its output of another form.
    pub fn list_index_packs(&self) -> Result<Vec<String>, Failed> {
        self.index_packs(true)
    }

    /// `list_index_packs`, EVERY pack or only the tree packs.
    fn index_packs(&self, every: bool) -> Result<Vec<String>, Failed> {
        if every {
            self.list("indexpacks", parse::index_pack_ids)
        } else {
            self.list("indexpacks", parse::index_tree_pack_ids)
        }
    }

    /// `list KIND`: the IDs that `IDS_IN` finds in its output.
    fn list(
        &self,
        kind: &str,
        ids_in: impl Fn(&str) -> Result<Vec<String>, String>,
    ) -> Result<Vec<String>, Failed> {
        // autorewritten
        let what = format!("list {kind}");
        let ran = self.ok(&what, Ok(vec!["list".into(), kind.into()]), 256 * MIB)?;
        ids_in(&String::from_utf8_lossy(&ran.stdout)).map_err(|said| Failed {
            said,
            ..Failed::of(&what, &ran)
        })
    }

    /// The whole IDs of every pack the backend or the index has (`list
    /// packs`, then `list indexpacks`), one that both have once: where a
    /// damaged pack a check names by its first 8 hex digits is found.
    ///
    /// # Errors
    ///
    /// Either list's.
    pub fn known_packs(&self) -> Result<Vec<String>, Failed> {
        let mut packs = self.list_packs()?;
        let indexed = self.list_index_packs()?;
        let there: HashSet<String> = packs.iter().cloned().collect();
        packs.extend(indexed.into_iter().filter(|id| !there.contains(id)));
        Ok(packs)
    }

    /// `repair index`: the index made to match the packs there (open
    /// question 19: a pack taken out of a local repository leaves the
    /// index with it).
    ///
    /// # Errors
    ///
    /// rustic-bko's.
    pub fn repair_index(&self) -> Result<(), Failed> {
        let args = vec!["repair".into(), "index".into()];
        self.ok("repair index", Ok(args), MIB).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    fn driver(t: &bko_holt::testutil::TempDir, repo: Repo) -> Rustic {
        // autoreviewed: original kept
        let work = t.path().join("run");
        Rustic::new(
            "/usr/local/lib/backotter/rustic-bko",
            &work,
            "/var/lib/backotter/password",
            repo,
            Cache::Dir("/var/cache/backotter/rustic".into()),
        )
        .unwrap()
    }

    #[test]
    fn profile_made_empty_and_private() {
        // autoreviewed: original kept
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let p = t.path().join("run").join(PROFILE);
        let m = std::fs::metadata(&p).unwrap();
        assert_eq!(m.len(), 0);
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
        let argv = r.argv(&["snapshots".into(), "--json".into()]).unwrap();
        assert_eq!(&argv[..2], ["-P", p.to_str().unwrap()]);
        assert!(argv.contains(&"--no-progress".to_string()));
        assert!(!argv.iter().any(|a| a.contains("/mnt/t/repo")));
        assert!(r.argv(&["-r".into(), "/x".into()]).is_err());
    }

    /// A check never reads this machine's cache; the other calls do, until
    /// it is taken away.
    #[test]
    fn whose_files_are_read() {
        // autoreviewed: original kept
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let mut r = driver(&t, Repo::rest("rest:http://nas/r").unwrap());
        let cached = |r: &Rustic, c: &str| {
            let argv = r.argv(&[c.into()]).unwrap();
            let dir = argv.contains(&"--cache-dir".to_string());
            assert_ne!(dir, argv.contains(&"--no-cache".to_string()));
            dir
        };
        assert!(cached(&r, "backup") && cached(&r, "dump") && !cached(&r, "check"));
        let was = r.use_cache(Cache::None);
        assert!(!cached(&r, "backup") && !cached(&r, "dump"));
        r.use_cache(was);
        assert!(cached(&r, "backup"));
    }

    #[test]
    fn repository_by_environment() {
        // autoreviewed: original kept
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let env = r.env(true);
        assert!(env.contains(&("RUSTIC_REPOSITORY".into(), "local:/mnt/t/repo".into())));
        // A ':' in the path (a drive label's): still the local backend.
        let colon = Repo::local("/run/media/m/Backup:2/repo").unwrap();
        assert_eq!(colon.value(), "local:/run/media/m/Backup:2/repo");
        assert_eq!(colon.shown(), "/run/media/m/Backup:2/repo");
        assert!(env.contains(&("RUSTIC_STRICT_EXIT".into(), "true".into())));
        assert!(env.contains(&("LC_ALL".into(), "C".into())));
        assert!(!r.env(false).iter().any(|(k, _)| k.starts_with("RUSTIC_")));
        assert!(Repo::local("repo").is_err());
        assert!(Repo::rest("rest:http://u:pw@nas/r").is_err());
        assert_eq!(
            Repo::rest("rest:https://bko@nas:8000/m").unwrap().shown(),
            "rest:https://bko@nas:8000/m"
        );
    }

    #[test]
    fn rest_login_from_its_file() {
        // autoreviewed: original kept
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let dir = t.path().join("state");
        crate::state::write_file(&dir, "rest-url", b"rest:https://bko:s%40cret@nas:8000/m\n")
            .unwrap();
        let repo = Repo::rest_login(&dir.join("rest-url")).unwrap();
        assert_eq!(repo.shown(), "rest:https://bko@nas:8000/m");
        assert!(!format!("{repo:?}").contains("cret"));
        let r = driver(&t, repo);
        assert!(!format!("{r:?}").contains("cret"));
        let env = r.env(true);
        assert!(env.contains(&(
            "RUSTIC_REPOSITORY".into(),
            "rest:https://bko:s%40cret@nas:8000/m".into()
        )));
        assert_eq!(r.redactor.line("x s@cret s%40cret"), "x *** ***");
        // Open to others: refused.
        std::fs::set_permissions(dir.join("rest-url"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        assert!(
            Repo::rest_login(&dir.join("rest-url"))
                .unwrap_err()
                .contains("open to")
        );
        assert!(Repo::rest_login(&dir.join("none")).is_err());
        crate::state::write_file(&dir, "bad", b"/mnt/repo\n").unwrap();
        assert!(Repo::rest_login(&dir.join("bad")).is_err());
        // A raw '/' in the password: refused, never quoted.
        crate::state::write_file(&dir, "raw", b"rest:http://u:pa/ss@nas/m\n").unwrap();
        let e = Repo::rest_login(&dir.join("raw")).unwrap_err();
        assert!(!e.contains("pa/ss"), "{e}");
    }

    #[test]
    fn refused_before_running() {
        // autoreviewed: original kept
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let f = r.forget(&[]).unwrap_err();
        assert_eq!(f.end, None);
        assert!(f.to_string().starts_with("rustic-bko forget: "), "{f}");
        assert!(r.dump("latest", "/x", 10).is_err());
        let f = r
            .backup(&Backup {
                tree: "/t".into(),
                host: "h".into(),
                tags: vec!["a,b".into()],
                globs: vec![],
                add_files: vec![],
            })
            .unwrap_err();
        assert!(f.said.contains("comma"), "{f}");
        assert!(
            Rustic::new(
                "rustic-bko",
                &t.path().join("run"),
                "/pw",
                Repo::local("/r").unwrap(),
                Cache::None
            )
            .is_err()
        );
    }

    const DATA: &str = "ab01234567890abcdef01234567890abcdef01234567890abcdef0123456789a";
    const TREE: &str = "cd01234567890abcdef01234567890abcdef01234567890abcdef0123456789c";
    const SNAP: &str = "ef01234567890abcdef01234567890abcdef01234567890abcdef0123456789e";
    const FOUND: &str = "[ERROR] check found errors!\n";

    /// A program in T that answers as rustic-bko does: `list` with an index
    /// of DATA and TREE, a check of named packs with BY-NAME, any other
    /// check with CHECK (standard error; both exit 1).  It notes its calls
    /// in `calls`, and the packs named in `named`.
    fn as_rustic(t: &bko_holt::testutil::TempDir, check: &str, by_name: &str) -> Rustic {
        // autoreviewed: original kept
        let d = t.path();
        let w = |n: &str, s: &str| std::fs::write(d.join(n), s).unwrap();
        w("check", &format!("{check}{FOUND}"));
        w("by-name", &format!("{by_name}{FOUND}"));
        w(
            "index",
            &format!("Data PackId({DATA}) 9 x\nTree PackId({TREE}) 9 x\n"),
        );
        w(
            "script",
            "#!/bin/sh\nd=${0%/*}\nsay=check\nfor a; do\n case $a in\n list) cat \"$d/index\"; exit ;;\n \
             --read-data-packs-from=*) cat \"${a#*=}\" > \"$d/named\"; say=by-name ;;\n esac\ndone\n\
             echo \"$*\" >> \"$d/calls\"\ncat \"$d/$say\" >&2\nexit 1\n",
        );
        // Copied by another process: one this process wrote may be held
        // open by another test's fork, and can't be run then (ETXTBSY).
        let exe = d.join("rustic-bko");
        let made = std::process::Command::new("/bin/sh")
            .args(["-c", "cp \"$0\" \"$1\" && chmod 700 \"$1\""])
            .args([&d.join("script"), &exe])
            .status()
            .unwrap();
        assert!(made.success());
        Rustic::new(
            exe,
            &d.join("run"),
            d.join("password"),
            Repo::local(d.join("repo")).unwrap(),
            Cache::None,
        )
        .unwrap()
    }

    /// A drive that gives PACK for every pack, and answers its first
    /// ANSWERS questions.
    struct Fake {
        pack: PackRead,
        answers: Cell<usize>,
        read: Rc<RefCell<Vec<String>>>,
    }

    impl Drive for Fake {
        fn fresh(&self) -> Result<(), String> {
            Ok(())
        }

        fn read_pack(&self, id: &str) -> PackRead {
            self.read.borrow_mut().push(id.to_string());
            self.pack.clone()
        }

        fn answers(&self) -> Result<(), String> {
            let n = self.answers.get();
            self.answers.set(n.saturating_sub(1));
            if n > 0 { Ok(()) } else { Err("gone".into()) }
        }
    }

    /// A pack a check couldn't read, or didn't find: read once more, and
    /// damaged only while the drive answers, before that read and after it.
    #[test]
    fn a_doubtful_pack_judged() {
        // autoreviewed: original kept
        let unread = format!("[ERROR] error reading pack {} : the backend\n", &DATA[..8]);
        let missing = format!(
            "[ERROR] pack {} mark: no mark is referenced by the index with size 9 but not present!\n",
            &DATA[..8]
        );
        for said in [&unread, &missing, &format!("{unread}{missing}")] {
            let t = bko_holt::testutil::TempDir::new("bkob-judged");
            let mut r = as_rustic(&t, said, "");
            let read: Rc<RefCell<Vec<String>>> = Rc::default();
            let mut check = |pack: PackRead, answers: usize| {
                read.borrow_mut().clear();
                r.on_drive(Box::new(Fake {
                    pack,
                    answers: answers.into(),
                    read: Rc::clone(&read),
                }));
                let c = r.check(&[SNAP.into()], ReadData::Subset { n: 1, m: 7 });
                (c, read.borrow().len())
            };
            let (c, reads) = check(PackRead::Whole, 2);
            assert_eq!((c.unwrap().passed, reads), (true, 1));
            for (pack, damaged) in [
                (PackRead::Lost("bad sector".into()), true),
                (PackRead::Wrong, true),
                (PackRead::Gone, true),
                (PackRead::Unsure("no right".into()), false),
            ] {
                let (c, reads) = check(pack.clone(), 2);
                let c = c.unwrap();
                assert_eq!((c.passed, reads), (false, 1), "{pack:?}");
                let ids: &[&str] = if damaged { &[DATA] } else { &[] };
                assert_eq!(c.findings.damaged(), ids, "{pack:?}");
                assert_eq!(c.findings.packs.len(), 1);
            }
            // It no longer answers: before the second read, and after it.
            for (answers, wanted) in [(0, 0), (1, 1)] {
                let (c, reads) = check(PackRead::Lost("no device".into()), answers);
                let said = c.unwrap_err().to_string();
                assert!(
                    said.contains("the backup drive doesn't answer (gone)"),
                    "{said}"
                );
                assert_eq!(reads, wanted);
            }
        }
        // Nor does one with wrong bytes count on such a drive.
        let t = bko_holt::testutil::TempDir::new("bkob-judged");
        let wrong = format!("[ERROR] error checking pack {} : the hash\n", &DATA[..8]);
        let mut r = as_rustic(&t, &wrong, "");
        for answers in [0, 1, 2] {
            r.on_drive(Box::new(Fake {
                pack: PackRead::Whole,
                answers: answers.into(),
                read: Rc::default(),
            }));
            let c = r.check(&[SNAP.into()], ReadData::All);
            assert_eq!(c.is_ok(), answers == 2);
            assert!(c.is_err() || !c.unwrap().findings.damaged().is_empty());
        }
    }

    /// Trees that can't be walked: rustic-bko names no pack, so the tree
    /// packs are read by name, or all of them for a whole read.
    #[test]
    fn packs_read_by_name_when_the_trees_cannot_be() {
        // autoreviewed: original kept
        let t = bko_holt::testutil::TempDir::new("bkob-byname");
        let trees = "[ERROR] error checking trees : the backend\nMessage:\nreading failed\n";
        let unread = format!("[ERROR] error reading pack {} : the backend\n", &TREE[..8]);
        let mut r = as_rustic(&t, trees, &format!("{trees}{unread}"));
        let read = Rc::default();
        r.on_drive(Box::new(Fake {
            pack: PackRead::Lost("bad sector".into()),
            answers: 9.into(),
            read: Rc::clone(&read),
        }));
        for (how, named) in [
            (ReadData::Subset { n: 1, m: 7 }, format!("{TREE}\n")),
            (ReadData::All, format!("{DATA}\n{TREE}\n")),
        ] {
            let c = r.check(&[SNAP.into()], how).unwrap();
            assert!(!c.passed);
            assert_eq!(c.findings.damaged(), [TREE]);
            assert_eq!(
                std::fs::read_to_string(t.path().join("named")).unwrap(),
                named
            );
        }
        assert_eq!(*read.borrow(), [TREE, TREE]);
        // A tree the index lacks stops it as well: with a damaged pack beside
        // it, a whole read reads all by name (`check --repair` reads once
        // only then).
        let gone = "[ERROR] error checking trees : Tree ID `0a5a616e` not found in index\n";
        let missing = format!(
            "[ERROR] pack {} mark: no mark is referenced by the index with size 9 but not present!\n",
            &DATA[..8]
        );
        for (said, by_name) in [(format!("{missing}{gone}"), true), (gone.into(), false)] {
            let t = bko_holt::testutil::TempDir::new("bkob-byname");
            let mut r = as_rustic(&t, &said, &unread);
            r.on_drive(Box::new(Fake {
                pack: PackRead::Lost("bad sector".into()),
                answers: 9.into(),
                read: Rc::default(),
            }));
            let c = r.check(&[SNAP.into()], ReadData::All).unwrap();
            assert_eq!(c.findings.missing_trees, 1);
            assert_eq!(t.path().join("named").exists(), by_name);
            let ids: &[&str] = if by_name { &[DATA, TREE] } else { &[] };
            assert_eq!(c.findings.damaged(), ids);
        }
        // Without `--read-data` no pack is read.
        let calls = || std::fs::read_to_string(t.path().join("calls")).unwrap();
        let before = calls().lines().count();
        let c = r.check(&[SNAP.into()], ReadData::None).unwrap();
        assert!(c.findings.packs.is_empty());
        assert_eq!(calls().lines().count(), before + 1);
    }

    /// With the stop flag set no call starts; after `after_stop` they
    /// run, until the time they have together is over.  A tag change made
    /// already, by a call stopped before it said so, is found.
    #[test]
    fn calls_after_a_stop() {
        // autoreviewed: original kept
        static STOP: AtomicBool = AtomicBool::new(true);
        let (first, now) = ("a".repeat(64), "b".repeat(64));
        let t = bko_holt::testutil::TempDir::new("bkob-rustic");
        let exe = t.path().join("rustic-bko");
        // Lists NOW, first saved as FIRST.  A shell writes it: a file this
        // process has open for writing can't be run.
        let script = format!(
            r#"#!/bin/sh
[ -e "$0.slow" ] && exec sleep 60
echo '[{{"time":"2026-12-16T03:01:04Z","tree":"e1","paths":["/"],"hostname":"h","tags":["x"],"original":"{first}","id":"{now}"}}]'
"#
        );
        let made = std::process::Command::new("/bin/sh")
            .args(["-c", r#"printf %s "$2" > "$1" && chmod 700 "$1""#, "sh"])
            .arg(&exe)
            .arg(script)
            .status()
            .unwrap();
        assert!(made.success());
        let repo = Repo::local("/mnt/t/repo").unwrap();
        let mut r = Rustic::new(&exe, &t.path().join("run"), "/pw", repo, Cache::None).unwrap();
        r.stop_on(&STOP);
        let add = TagChange::Add(vec!["x".into()]);
        let f = r.tag(&first, &add).unwrap_err();
        assert!(f.interrupted(), "{f}");
        // (`tag` lists the snapshots first; the other calls.)
        assert!(r.prune().unwrap_err().interrupted());
        r.after_stop();
        assert_eq!(r.tag(&first, &add).unwrap().id, now);
        let f = r
            .tag(&first, &TagChange::Remove(vec!["x".into()]))
            .unwrap_err();
        assert!(f.said.contains("no snapshot"), "{f}");
        std::fs::write(t.path().join("rustic-bko.slow"), b"").unwrap();
        r.until = Some(Instant::now());
        assert_eq!(r.snapshots().unwrap_err().end, Some(End::TimedOut));
    }

    #[test]
    fn failed_said() {
        // autoreviewed: original kept
        let ran = Ran {
            end: End::Exit(1),
            stdout: vec![],
            stderr: vec!["Message:".into(), "Backoff failed".into()],
            stderr_dropped: 0,
        };
        let f = Failed::of("cat config", &ran);
        assert_eq!(
            f.to_string(),
            "rustic-bko cat config exited 1: Backoff failed"
        );
        assert!(!f.interrupted());
        let f = Failed::of(
            "backup",
            &Ran {
                end: End::Exit(130),
                ..ran
            },
        );
        assert!(f.interrupted());
    }
}
