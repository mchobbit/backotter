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
/// (`Rustic::check`, when the trees can't be walked, and
/// `Rustic::check_by_name`).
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

    /// Every pack the index names, read in full by its name, whether a
    /// tree is missing or not: the whole read of a repository whose every
    /// snapshot may lack some. ID is a snapshot, as rustic-bko wants one:
    /// its trees alone are walked, and what they lack is found too. Passed
    /// when the index names no pack.
    ///
    /// # Errors
    ///
    /// As `check`; the packs couldn't be listed, or their list written.
    pub fn check_by_name(&self, id: &str) -> Result<Checked, Failed> {
        self.fresh()?;
        let ids = [id.to_string()];
        let checked = self.read_by_name(&ids, true)?;
        self.judged(&ids, false, checked)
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
        // `check --repair` tags its snapshot and reads again, by name
        // itself once every backup is tagged (`check_by_name`).
        let gone = every && c.findings.missing_trees > 0 && !c.findings.damaged().is_empty();
        if c.findings.unread_trees > 0 || gone {
            c.findings
                .add_packs(self.read_by_name(ids, every)?.findings);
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
    /// by name (`argv::check_packs`): what is found, not judged. Which
    /// snapshot it names doesn't matter: the first of IDS, or the newest
    /// there is. Passed, and nothing read, with no snapshot or no such pack.
    fn read_by_name(&self, ids: &[String], every: bool) -> Result<Checked, Failed> {
        // autorewritten
        let nothing = Checked {
            passed: true,
            findings: Findings::default(),
        };
        let packs = self.index_packs(every)?;
        let id = match ids.first() {
            Some(id) => id.clone(),
            None => match self.snapshots()?.pop() {
                Some(newest) => newest.id,
                None => return Ok(nothing),
            },
        };
        if packs.is_empty() {
            return Ok(nothing);
        }
        // In the run's private directory, beside the profile.
        let profile = &self.globals.profile;
        let dir = profile.parent().unwrap_or(profile);
        let list = format!("{}\n", packs.join("\n"));
        crate::state::write_file(dir, BY_NAME, list.as_bytes())
            .map_err(|e| Failed::refused("check", e))?;
        self.check_with(argv::check_packs(&[id], &dir.join(BY_NAME)))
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

    /// The packs the repository has and the index doesn't name, by their
    /// whole IDs: `repair index` may bring them back. Not those a prune
    /// marked for deletion: the index files name them apart, `list
    /// indexpacks` leaves them out, and `repair index` leaves them marked.
    ///
    /// # Errors
    ///
    /// Any list's; an index file that can't be read.
    pub fn unindexed_packs(&self) -> Result<Vec<String>, Failed> {
        let there = self.list_packs()?;
        let unnamed = parse::added_packs(&self.list_index_packs()?, &there);
        if unnamed.is_empty() {
            return Ok(unnamed);
        }
        let mut unnamed: BTreeSet<String> = unnamed.into_iter().collect();
        for index in self.list("index", index_ids)? {
            let what = "cat index";
            let args = vec!["cat".into(), "index".into(), index];
            let ran = self.ok(what, Ok(args), 256 * MIB)?;
            let file = bko_holt::json::parse(&String::from_utf8_lossy(&ran.stdout))
                .map_err(|e| Failed::refused(what, format!("not JSON: {e:?}")))?;
            for marked in ["packs_to_delete", "packs_to_recover"] {
                for pack in file.arr_at(&[marked]) {
                    unnamed.remove(pack.get_str("id").unwrap_or_default());
                }
            }
        }
        Ok(unnamed.into_iter().collect())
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

/// `list index`'s output OUT, a line for each index file: their whole IDs.
fn index_ids(out: &str) -> Result<Vec<String>, String> {
    out.lines()
        .map(|l| {
            let id = l.trim_start_matches("IndexId(").trim_end_matches(')');
            if parse::is_id(id) {
                Ok(id.to_string())
            } else {
                Err(format!("list index: {l:?} isn't a whole index ID"))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::exec::Ran;
    use super::local::{Drive, PackRead};
    use super::{
        Backup, Cache, Dumped, End, Failed, PATH, PROBE_TIMEOUT, PROFILE, PackTrouble, Probe,
        PruneSaid, ReadData, Repo, RepoConfig, Rustic, TagChange,
    };
    use bko_holt::testutil::TempDir;
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    /// Two packs of data whose names start alike, and one of trees.
    const DATA: &str = "ab01234567890abcdef01234567890abcdef01234567890abcdef0123456789a";
    const DATA2: &str = "ab012345ffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    const TREE: &str = "cd01234567890abcdef01234567890abcdef01234567890abcdef0123456789c";
    const SNAP: &str = "ef01234567890abcdef01234567890abcdef01234567890abcdef0123456789e";
    const SNAP2: &str = "fe01234567890abcdef01234567890abcdef01234567890abcdef0123456789f";
    const FOUND: &str = "[ERROR] check found errors!\n";

    /// A driver whose program isn't there: in T, as a call that isn't
    /// refused would start an installed one.
    fn driver(t: &TempDir, repo: Repo) -> Rustic {
        Rustic::new(
            t.path().join("rustic-bko"),
            &t.path().join("run"),
            "/var/lib/backotter/password",
            repo,
            Cache::Dir("/var/cache/backotter/rustic".into()),
        )
        .unwrap()
    }

    /// A driver whose rustic-bko is a script, which gives one answer a call.
    struct Played {
        dir: TempDir,
        rustic: Rustic,
    }

    /// What the script does: notes its arguments (the globals taken off, or
    /// `bare` before them when there were none), then runs its answer.
    const SCRIPT: &str = r#"#!/bin/sh
d=${0%/*}
if [ "$1" = -P ]; then shift 6; else set -- bare "$@"; fi
echo "$*" >> "$d/calls"
n=0
while read -r _; do n=$((n+1)); done < "$d/calls"
. "$d/answer$n"
"#;

    impl Played {
        fn new() -> Self {
            Self::on(|dir| Repo::local(dir.join("repo")).unwrap())
        }

        fn on(repo: impl Fn(&Path) -> Repo) -> Self {
            // autorewritten
            let dir = TempDir::new("bkob-rustic");
            let exe = dir.path().join("rustic-bko");
            // Written by another process: one this process wrote may be held
            // open by another test's fork, and can't be run then (ETXTBSY).
            let made = std::process::Command::new("/bin/sh")
                .args(["-c", r#"printf %s "$1" > "$0" && chmod 700 "$0""#])
                .arg(&exe)
                .arg(SCRIPT)
                .status()
                .unwrap();
            assert!(made.success());
            let rustic = Rustic::new(
                exe,
                &dir.path().join("run"),
                "/pw",
                repo(dir.path()),
                Cache::None,
            )
            .unwrap();
            Played { dir, rustic }
        }

        /// The next calls get ANSWERS, one each (`gives`, or any shell
        /// text); a call beyond them fails.  The calls are noted anew.
        fn answers(&self, answers: &[String]) {
            let _ = std::fs::remove_file(self.dir.path().join("calls"));
            for n in 1..=9 {
                let answer = answers.get(n - 1).map_or("exit 99", String::as_str);
                std::fs::write(self.dir.path().join(format!("answer{n}")), answer).unwrap();
            }
        }

        /// The calls made since `answers`, a line each.
        fn calls(&self) -> Vec<String> {
            let calls = std::fs::read_to_string(self.dir.path().join("calls"));
            calls
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        /// The drive is a `Fake` from now on: what is asked of it, in order.
        fn drive(&mut self, fake: Fake) -> Rc<RefCell<Vec<String>>> {
            let asked = Rc::clone(&fake.asked);
            self.rustic.on_drive(Box::new(fake));
            asked
        }
    }

    /// The answer OUT on standard output, ERR on standard error, exit CODE.
    fn gives(out: &str, err: &str, code: i32) -> String {
        let quoted = |text: &str| text.replace('\'', r"'\''");
        format!(
            "printf %s '{}'\nprintf %s '{}' >&2\nexit {code}\n",
            quoted(out),
            quoted(err)
        )
    }

    /// A check that ends with rustic's "check found errors!", after SAID.
    fn finds(said: &str) -> String {
        gives("", &format!("{said}{FOUND}"), 1)
    }

    /// `list indexpacks` of all three packs.
    fn index() -> String {
        let out =
            format!("Data PackId({DATA}) 9 x\nData PackId({DATA2}) 9 x\nTree PackId({TREE}) 9 x\n");
        gives(&out, "", 0)
    }

    /// A snapshot's JSON, saved in SECOND.
    fn snapshot(id: &str, original: Option<&str>, tag: &str, second: u8) -> String {
        let original = original.map_or(String::new(), |o| format!(r#""original":"{o}","#));
        format!(
            r#"{{"time":"2026-12-16T03:01:0{second}Z","tags":["{tag}"],{original}"id":"{id}"}}"#
        )
    }

    /// `snapshots --json` of SNAPSHOTS.
    fn list(snapshots: &[String]) -> String {
        gives(&format!("[{}]", snapshots.join(",")), "", 0)
    }

    /// The error line of a check that couldn't read PACK, whose name it
    /// shortens; and of one that didn't find it.
    fn unread(pack: &str) -> String {
        format!("[ERROR] error reading pack {} : the backend\n", &pack[..8])
    }

    fn missing(pack: &str) -> String {
        format!(
            "[ERROR] pack {} mark: no mark is referenced by the index with size 9 but not present!\n",
            &pack[..8]
        )
    }

    /// A drive that gives PACK for every pack, and answers its first
    /// ANSWERS questions.
    struct Fake {
        pack: PackRead,
        answers: Cell<usize>,
        syncs: bool,
        /// Set by the first read of a pack.
        stop: Option<&'static AtomicBool>,
        /// `fresh`, `answers`, or the ID of the pack read.
        asked: Rc<RefCell<Vec<String>>>,
    }

    impl Fake {
        fn new(pack: PackRead, answers: usize) -> Self {
            Fake {
                pack,
                answers: answers.into(),
                syncs: true,
                stop: None,
                asked: Rc::default(),
            }
        }

        fn note(&self, what: &str) {
            self.asked.borrow_mut().push(what.to_string());
        }
    }

    impl Drive for Fake {
        fn fresh(&self) -> Result<(), String> {
            self.note("fresh");
            if self.syncs {
                Ok(())
            } else {
                Err("no sync".into())
            }
        }

        fn read_pack(&self, id: &str) -> PackRead {
            self.note(id);
            if let Some(stop) = self.stop {
                stop.store(true, Ordering::SeqCst);
            }
            self.pack.clone()
        }

        fn answers(&self) -> Result<(), String> {
            self.note("answers");
            let n = self.answers.get();
            self.answers.set(n.saturating_sub(1));
            if n > 0 { Ok(()) } else { Err("gone".into()) }
        }
    }

    fn lost() -> PackRead {
        PackRead::Lost("bad sector".into())
    }

    #[test]
    fn profile_made_empty_and_private() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt;
        let t = TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let p = t.path().join("run").join(PROFILE);
        let made = std::fs::metadata(&p).unwrap();
        assert_eq!(made.len(), 0);
        assert_eq!(made.permissions().mode() & 0o777, 0o600);
        let argv = r.argv(&["snapshots".into(), "--json".into()]).unwrap();
        assert_eq!(&argv[..2], ["-P", p.to_str().unwrap()]);
        assert_eq!(argv[argv.len() - 2..], ["snapshots", "--json"]);
        assert!(argv.contains(&"--no-progress".to_string()));
        assert!(!argv.iter().any(|a| a.contains("/mnt/t/repo")));
        let e = r.argv(&["-r".into(), "/x".into()]).unwrap_err();
        assert_eq!(e, "\"-r\" never goes on rustic-bko's command line");
        assert_eq!(r.exe(), t.path().join("rustic-bko"));
        assert_eq!(r.repo().shown(), "/mnt/t/repo");
        let shown = format!("{r:?}");
        assert!(shown.starts_with("Rustic { exe: ") && shown.contains("repo: \"/mnt/t/repo\", .."));
    }

    /// A check never reads this machine's cache; the other calls do, until
    /// it is taken away.
    #[test]
    fn whose_files_are_read() {
        // autorewritten
        let t = TempDir::new("bkob-rustic");
        let mut r = driver(&t, Repo::rest("rest:http://nas/r").unwrap());
        let cached = |r: &Rustic, c: &str| {
            let argv = r.argv(&[c.into()]).unwrap();
            let dir = argv.contains(&"--cache-dir".to_string());
            assert_ne!(dir, argv.contains(&"--no-cache".to_string()));
            dir
        };
        assert!(cached(&r, "backup") && cached(&r, "dump") && !cached(&r, "check"));
        let was = r.use_cache(Cache::None);
        assert_eq!(was, Cache::Dir("/var/cache/backotter/rustic".into()));
        assert!(!cached(&r, "backup") && !cached(&r, "dump"));
        r.use_cache(was);
        assert!(cached(&r, "backup"));
    }

    #[test]
    fn repository_by_environment() {
        // autorewritten
        let t = TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let named = |vars: &[(&str, &str)]| -> Vec<(String, String)> {
            vars.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        let bare = [("PATH", PATH), ("LC_ALL", "C")];
        let whole = [
            bare[0],
            bare[1],
            ("RUSTIC_STRICT_EXIT", "true"),
            ("RUSTIC_REPOSITORY", "local:/mnt/t/repo"),
        ];
        assert_eq!(r.env(false), named(&bare));
        assert_eq!(r.env(true), named(&whole));
        // A ':' in the path (a drive label's): still the local backend.
        let colon = Repo::local("/run/media/m/Backup:2/repo").unwrap();
        assert_eq!(colon.value(), "local:/run/media/m/Backup:2/repo");
        assert_eq!(colon.shown(), "/run/media/m/Backup:2/repo");
        assert_eq!(colon.again().value(), colon.value());
        assert_eq!(colon.rest_url_bytes(), None);
        for bad in ["repo", "", "/a\nb"] {
            assert_eq!(
                Repo::local(bad).unwrap_err(),
                format!("the repository {bad}: not an absolute path")
            );
        }
        assert!(Repo::rest("rest:http://u:pw@nas/r").is_err());
        assert!(Repo::rest("/mnt/repo").is_err());
        let rest = Repo::rest("rest:https://bko@nas:8000/m").unwrap();
        assert_eq!(rest.shown(), "rest:https://bko@nas:8000/m");
        assert_eq!(rest.value(), rest.shown());
        assert_eq!(rest.again().value(), rest.shown());
        assert_eq!(rest.rest_url_bytes(), None);
    }

    #[test]
    fn rest_login_from_its_file() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt;
        const URL: &str = "rest:https://bko:s%40cret@nas:8000/m";
        let t = TempDir::new("bkob-rustic");
        let dir = t.path().join("state");
        let login = |name: &str, text: &str| {
            crate::state::write_file(&dir, name, text.as_bytes()).unwrap();
            Repo::rest_login(&dir.join(name))
        };
        let repo = login("rest-url", &format!("{URL}\n")).unwrap();
        assert_eq!(repo.shown(), "rest:https://bko@nas:8000/m");
        assert!(!format!("{repo:?}").contains("cret"));
        assert_eq!(repo.rest_url_bytes(), Some(format!("{URL}\n").into_bytes()));
        assert_eq!(repo.again().value(), URL);
        assert_eq!(login("lines", &format!("{URL}\n\n")).unwrap().value(), URL);
        let r = driver(&t, repo);
        assert!(!format!("{r:?}").contains("cret"));
        let env = r.env(true);
        assert!(env.contains(&("RUSTIC_REPOSITORY".into(), URL.into())));
        assert_eq!(r.redactor.line("x s@cret s%40cret"), "x *** ***");
        // The same from what setup is typed.
        let typed = Repo::rest_with_password("rest:https://bko@nas:8000/m", "s@cret").unwrap();
        assert_eq!(typed.value(), URL);
        let e = Repo::rest_with_password(URL, "s@cret").unwrap_err();
        assert!(e.starts_with("a password in it"), "{e}");
        let e = Repo::rest_with_password("rest:https://nas/m", "s@cret").unwrap_err();
        assert_eq!(e, "no login's user name in it");
        // Open to others: refused.
        let open = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(dir.join("rest-url"), open).unwrap();
        let e = Repo::rest_login(&dir.join("rest-url")).unwrap_err();
        assert!(e.contains("open to"), "{e}");
        let none = dir.join("none");
        let e = Repo::rest_login(&none).unwrap_err();
        assert_eq!(e, format!("{} isn't there", none.display()));
        let e = Repo::rest_login(Path::new("/")).unwrap_err();
        assert_eq!(e, "/: not a file's path");
        let e = login("bad", "/mnt/repo\n").unwrap_err();
        let named = format!("{}: ", dir.join("bad").display());
        assert!(e.starts_with(&named), "{e}");
        // A raw '/' in the password: refused, never quoted.
        let e = login("raw", "rest:http://u:pa/ss@nas/m\n").unwrap_err();
        assert!(!e.contains("pa/ss"), "{e}");
        let e = login("long", &"x".repeat(4097)).unwrap_err();
        assert!(e.ends_with("is over 4096 bytes"), "{e}");
    }

    #[test]
    fn refused_before_running() {
        // autorewritten
        let t = TempDir::new("bkob-rustic");
        let r = driver(&t, Repo::local("/mnt/t/repo").unwrap());
        let f = r.forget(&[]).unwrap_err();
        assert_eq!(f.end, None);
        assert!(f.to_string().starts_with("rustic-bko forget: "), "{f}");
        assert!(f.said.contains("no snapshot ID"), "{f}");
        let f = r.dump("latest", "/x", 10).unwrap_err();
        assert!(f.said.contains("whole snapshot ID"), "{f}");
        let f = r.backup(&backup_tagged("a,b")).unwrap_err();
        assert!(f.said.contains("comma"), "{f}");
        // One that can't be started says so as a call not run.
        let f = r.prune().unwrap_err();
        assert_eq!(f.end, None);
        assert!(f.said.contains("couldn't be started"), "{f}");
        assert_eq!(
            r.probe(),
            Probe::Failed(Failed {
                what: "cat config".into(),
                ..f
            })
        );
        let new = |exe: &str, password_file: &str| {
            let repo = Repo::local("/r").unwrap();
            Rustic::new(exe, &t.path().join("run"), password_file, repo, Cache::None)
                .map(drop)
                .unwrap_err()
        };
        assert_eq!(
            new("rustic-bko", "/pw"),
            "rustic-bko rustic-bko: not an absolute path"
        );
        assert!(new("/rustic-bko", "pw").contains("the password file"));
    }

    fn backup_tagged(tag: &str) -> Backup {
        Backup {
            tree: "/t".into(),
            host: "h".into(),
            tags: vec![tag.into()],
            globs: vec![],
            add_files: vec![],
        }
    }

    /// The calls that give nothing back, and `init`, which then reads the
    /// new config: what each runs, and its failure.
    #[test]
    fn calls_that_must_end_well() {
        // autorewritten
        type Does = fn(&Rustic) -> Result<(), Failed>;
        let calls: [(&str, String, Does); 5] = [
            ("forget", format!("forget {SNAP}"), |r| {
                r.forget(&[SNAP.into()])
            }),
            ("prune", "prune".into(), Rustic::prune),
            ("key add", "key add --new-password-file /new".into(), |r| {
                r.key_add(Path::new("/new"))
            }),
            ("repair index", "repair index".into(), Rustic::repair_index),
            ("init", "init".into(), |r| r.init().map(drop)),
        ];
        let p = Played::new();
        for (what, line, does) in calls {
            let config = format!(r#"{{"id":"{SNAP}","version":2}}"#);
            p.answers(&[gives("", "", 0), gives(&config, "", 0)]);
            assert_eq!(does(&p.rustic), Ok(()), "{what}");
            assert_eq!(p.calls()[0], line);
            p.answers(&[gives("", "Message:\nit broke\n", 3)]);
            let f = does(&p.rustic).unwrap_err();
            assert_eq!(
                (f.what.as_str(), f.end, f.said.as_str()),
                (what, Some(End::Exit(3)), "it broke")
            );
            assert_eq!(f.tail, ["Message:", "it broke"]);
        }
    }

    /// How much a call may write: that, and not a byte more.  (The lists
    /// may write 256 MiB, too much to try here.)
    #[test]
    fn no_call_writes_more_than_it_may() {
        // autorewritten
        const KIB: usize = 1024;
        type Does = fn(&Rustic) -> Option<End>;
        fn end<T>(call: Result<T, Failed>) -> Option<End> {
            call.err().and_then(|f| f.end)
        }
        let calls: [(usize, Does); 12] = [
            (64 * KIB, |r| end(r.version())),
            (64 * KIB, |r| end(r.cat_config())),
            (64 * KIB, |r| match r.probe() {
                Probe::Failed(f) => f.end,
                _ => None,
            }),
            (1024 * KIB, |r| end(r.init())),
            (1024 * KIB, |r| end(r.forget(&[SNAP.into()]))),
            (1024 * KIB, |r| end(r.prune())),
            (1024 * KIB, |r| end(r.prune_least(false, false))),
            (1024 * KIB, |r| end(r.key_add(Path::new("/new")))),
            (1024 * KIB, |r| end(r.repair_index())),
            (4096 * KIB, |r| end(r.backup(&backup_tagged("x")))),
            (4096 * KIB, |r| end(r.check(&[], ReadData::None))),
            (10, |r| end(r.dump(SNAP, "/x", 10))),
        ];
        let p = Played::new();
        let try_out = |before: &[String], max: usize, does: Does| {
            for (bytes, too_much) in [(max, false), (max + 1, true)] {
                let writes = format!("exec head -c {bytes} /dev/zero");
                p.answers(&[before, &[writes]].concat());
                let end = does(&p.rustic);
                assert_eq!(end == Some(End::TooMuch), too_much, "{bytes} of {max}");
            }
        };
        for (max, does) in calls {
            try_out(&[], max, does);
        }
        // `backup --help` comes after `--version`, `tag` after a list.
        try_out(&[gives("rustic\n", "", 0)], 4096 * KIB, |r| end(r.gate()));
        let before = list(&[snapshot(SNAP, None, "x", 1)]);
        try_out(&[before], 1024 * KIB, |r| {
            end(r.tag(SNAP, &TagChange::Add(vec!["new".into()])))
        });
    }

    /// The version line, and a gate that needs `--add-file`: both asked
    /// without the globals or the repository.
    #[test]
    fn version_and_gate() {
        // autorewritten
        let p = Played::new();
        let version = gives("  rustic 0.12.0 \nmore\n", "", 0);
        let bare = r#"[ -z "$RUSTIC_REPOSITORY" ] || exit 9; "#;
        p.answers(&[format!("{bare}{version}"), gives("--add-file=X\n", "", 0)]);
        assert_eq!(p.rustic.gate().unwrap(), "rustic 0.12.0");
        assert_eq!(p.calls(), ["bare --version", "bare backup --help"]);

        p.answers(&[version.clone(), gives("--glob\n", "", 0)]);
        let f = p.rustic.gate().unwrap_err();
        assert_eq!(
            f.to_string(),
            "rustic-bko backup --help: rustic 0.12.0 has no --add-file, \
             which every backup needs to carry its own layout"
        );
        p.answers(&[version, gives("--add-file=X\n", "", 1)]);
        let f = p.rustic.gate().unwrap_err();
        assert_eq!(
            (f.what, f.end),
            ("backup --help".into(), Some(End::Exit(1)))
        );

        for (answer, code) in [("", 0), (" \nrustic\n", 0), ("rustic\n", 1)] {
            p.answers(&[gives(answer, "", code)]);
            let f = p.rustic.gate().unwrap_err();
            assert_eq!((f.what, f.end), ("--version".into(), Some(End::Exit(code))));
            assert_eq!(p.calls().len(), 1);
        }
    }

    #[test]
    fn config_read_and_probed() {
        // autorewritten
        let mut p = Played::new();
        let config = gives(&format!(r#"{{"id":"{SNAP}","version":2}}"#), "", 0);
        let read = RepoConfig {
            id: SNAP.into(),
            version: 2,
        };
        p.answers(&[gives("", "", 0), config.clone()]);
        assert_eq!(p.rustic.init().unwrap(), read);
        assert_eq!(p.calls(), ["init", "cat config"]);
        // One that can't be read: no end, since the call ended well.
        p.answers(&[gives("{}", "", 0)]);
        let f = p.rustic.cat_config().unwrap_err();
        assert_eq!((f.what.as_str(), f.end), ("cat config", None));
        p.answers(&[gives("{}", "", 0)]);
        assert_eq!(p.rustic.probe(), Probe::Failed(f));

        // A missing config wins over a wrong password, and that over a server
        // not reached, at any end but exit 0 or the time over.
        let no_config = "No repository config file found\n";
        let password = "No suitable key found for the given password\n";
        let request = "  error sending request for url (http://nas/): ";
        let given_up = "Message:\nBackoff failed\n";
        let unreachable = |why: &str| Probe::Unreachable(why.into());
        for (answer, found) in [
            (config, Probe::Opens(read)),
            (
                gives("", &format!("{password}{no_config}"), 1),
                Probe::NoConfig,
            ),
            (
                gives("", &format!("{given_up}{password}"), 1),
                Probe::WrongPassword,
            ),
            (
                gives("", &format!("{request}1\n{request}2 \n{given_up}"), 1),
                unreachable("error sending request for url (http://nas/): 2"),
            ),
            (gives("", given_up, 1), unreachable("Backoff failed")),
            (
                format!("echo '{}' >&2; kill -KILL $$", no_config.trim()),
                Probe::NoConfig,
            ),
        ] {
            p.answers(&[answer]);
            assert_eq!(p.rustic.probe(), found);
            assert_eq!(p.calls(), ["cat config"]);
        }
        p.answers(&[gives("", "error: else\n", 1)]);
        let Probe::Failed(f) = p.rustic.probe() else {
            panic!("another error is no answer");
        };
        assert_eq!(f.to_string(), "rustic-bko cat config exited 1: error: else");
        // No answer in time.
        p.answers(&["exec sleep 60".into()]);
        p.rustic.until = Some(Instant::now());
        let why = format!("no answer in {} s", PROBE_TIMEOUT.as_secs());
        assert_eq!(p.rustic.probe(), unreachable(&why));
    }

    /// A backup's warnings counted from every line, the parent's apart.
    #[test]
    fn what_a_backup_saved() {
        // autorewritten
        let p = Played::new();
        let parent = "[WARN] ignoring error when loading parent tree x\n";
        let warned = format!("[WARN] a\n[INFO] b\n{parent}x [WARN] c\n[WARN] d\n");
        let json = format!("\n{}\n", snapshot(SNAP, None, "x", 1));
        for (err, code, partial, warnings, parents) in [
            ("", 0, false, &[][..], 0),
            ("", 3, true, &[], 0),
            (parent, 3, false, &[], 1),
            (&warned, 3, true, &["a", "d"], 1),
            (&warned, 0, false, &["a", "d"], 1),
        ] {
            p.answers(&[gives(&json, err, code)]);
            let s = p.rustic.backup(&backup_tagged("x")).unwrap();
            assert_eq!(s.snapshot.id, SNAP);
            assert_eq!((s.partial, s.parent_warnings), (partial, parents));
            assert_eq!(s.warnings, warnings);
            assert_eq!((s.unreadable(), s.warnings_left_out), (warnings.len(), 0));
        }
        assert!(p.calls()[0].starts_with("backup --json "));
        // Files it couldn't read, by the snapshot's own count.
        let counted = json.replacen('{', r#"{"summary":{"error_count":2},"#, 1);
        p.answers(&[gives(&counted, parent, 3)]);
        assert!(p.rustic.backup(&backup_tagged("x")).unwrap().partial);
        // Any other end saved nothing, whatever it wrote.
        p.answers(&[gives(&json, "write: (os error 28)\n", 1)]);
        let f = p.rustic.backup(&backup_tagged("x")).unwrap_err();
        assert_eq!(f.end, Some(End::Exit(1)));
        assert!(f.no_room(), "{f}");
        // No snapshot to be read: how it ended is kept.
        p.answers(&[gives("junk", "error: x\n", 3)]);
        let f = p.rustic.backup(&backup_tagged("x")).unwrap_err();
        assert_eq!((f.what.as_str(), f.end), ("backup", Some(End::Exit(3))));
        assert!(f.said.starts_with("its --json output: "), "{f}");
        assert_eq!(f.tail, ["error: x"]);
    }

    /// Past the most listed, warnings are only counted; a doubtful pack
    /// found whole doesn't clear a check with such lines.
    #[test]
    fn more_warnings_than_are_listed() {
        // autorewritten
        const MORE: usize = super::parse::MAX_LISTED + 2;
        let mut p = Played::new();
        let warned = |then: &str| format!("yes '[WARN] a' | head -n {MORE} >&2\n{then}");
        let json = gives(&snapshot(SNAP, None, "x", 1), "", 3);
        p.answers(&[warned(&json)]);
        let s = p.rustic.backup(&backup_tagged("x")).unwrap();
        assert_eq!((s.warnings_left_out, s.unreadable()), (2, MORE));
        p.answers(&[warned(&finds(&unread(TREE))), index()]);
        p.drive(Fake::new(PackRead::Whole, 9));
        let c = p.rustic.check(&[SNAP.into()], ReadData::All).unwrap();
        assert!(!c.passed && c.findings.packs.is_empty());
        assert_eq!(c.findings.left_out, 2);
    }

    /// How a check ended, and when the drive is asked.
    #[test]
    fn a_check_that_checked() {
        // autorewritten
        let mut p = Played::new();
        let ids = [SNAP.to_string()];
        for (err, code, passed) in [
            ("[WARN] x\n", 0, Some(true)),
            ("[ERROR] x\n", 0, Some(false)),
            (FOUND, 1, Some(false)),
            ("[ERROR] check found errors\n", 1, None),
            (FOUND, 2, None),
        ] {
            let asked = p.drive(Fake::new(PackRead::Whole, 9));
            p.answers(&[gives("", err, code)]);
            let c = p.rustic.check(&ids, ReadData::None);
            assert_eq!(c.map(|c| c.passed).ok(), passed, "{err}");
            assert_eq!(p.calls(), [format!("check {SNAP}")]);
            // No pack is read, so none is judged.
            assert!(asked.borrow().is_empty());
        }
        // Reading packs starts with a sync, even before an ID is refused.
        let named = Path::new("/packs");
        let short = ["short".to_string()];
        for syncs in [true, false] {
            let mut fake = Fake::new(PackRead::Whole, 9);
            fake.syncs = syncs;
            let asked = p.drive(fake);
            p.answers(&[gives("", "", 0), gives("", "", 0)]);
            let all = p.rustic.check(&ids, ReadData::All);
            let some = p.rustic.check_packs(&ids, named);
            let refused = [
                p.rustic.check(&short, ReadData::All),
                p.rustic.check_packs(&short, named),
            ];
            assert_eq!(*asked.borrow(), ["fresh"; 4]);
            assert_eq!((all.is_ok(), some.is_ok()), (syncs, syncs));
            let why = if syncs {
                "\"short\" isn't a whole snapshot ID"
            } else {
                "the backup drive can't be synced: no sync"
            };
            for c in refused {
                assert_eq!(
                    c.unwrap_err().to_string(),
                    format!("rustic-bko check: {why}")
                );
            }
            let ran = [
                format!("check --read-data {SNAP}"),
                format!("check --read-data --read-data-packs-from=/packs {SNAP}"),
            ];
            assert_eq!(p.calls(), if syncs { &ran[..] } else { &[] });
        }
        // A server's drive is nobody's to ask.
        let mut p = Played::on(|_| Repo::rest("rest:http://nas/r").unwrap());
        let asked = p.drive(Fake::new(PackRead::Whole, 9));
        p.answers(&[finds(&unread(DATA))]);
        let c = p.rustic.check(&ids, ReadData::All).unwrap();
        assert_eq!((c.passed, c.findings.packs.len()), (false, 1));
        assert!(asked.borrow().is_empty());
    }

    /// A pack a check couldn't read, or didn't find: read once more, and
    /// damaged only while the drive answers, before that read and after it.
    #[test]
    fn a_doubtful_pack_judged() {
        // autorewritten
        let subset = || ReadData::Subset { n: 1, m: 7 };
        let ids = [SNAP.to_string()];
        let mut p = Played::new();
        for said in [
            unread(TREE),
            missing(TREE),
            format!("{}{}", unread(TREE), missing(TREE)),
        ] {
            let mut check = |pack: PackRead, answers: usize| {
                p.answers(&[finds(&said), index()]);
                let asked = p.drive(Fake::new(pack, answers));
                let c = p.rustic.check(&ids, subset());
                (c, asked.borrow().join(" "))
            };
            let (c, asked) = check(PackRead::Whole, 2);
            let c = c.unwrap();
            assert!(c.passed && c.findings.packs.is_empty());
            assert_eq!(asked, format!("fresh answers {TREE}"));
            for (pack, kind, why) in [
                (lost(), PackTrouble::Lost, "bad sector"),
                (
                    PackRead::Wrong,
                    PackTrouble::Corrupt,
                    "its bytes aren't the ones written",
                ),
                (PackRead::Gone, PackTrouble::Missing, "it isn't there"),
                (
                    PackRead::Unsure("no right".into()),
                    PackTrouble::Unreadable,
                    "no right",
                ),
            ] {
                let damaged = kind != PackTrouble::Unreadable;
                let (c, asked) = check(pack, 2);
                let c = c.unwrap();
                assert!(!c.passed, "{why}");
                let again = if damaged { " answers" } else { "" };
                assert_eq!(asked, format!("fresh answers {TREE}{again}"));
                let ids: &[&str] = if damaged { &[TREE] } else { &[] };
                assert_eq!(c.findings.damaged(), ids, "{why}");
                let [found] = &c.findings.packs[..] else {
                    panic!("one finding for the pack: {:?}", c.findings.packs);
                };
                assert_eq!((found.id.as_str(), found.kind), (TREE, kind));
                assert_eq!(found.line, format!("pack {TREE}, read once more: {why}"));
            }
            // It no longer answers: before the second read, and after it.
            for (answers, wanted) in [
                (0, "fresh answers".to_string()),
                (1, format!("fresh answers {TREE} answers")),
            ] {
                let (c, asked) = check(PackRead::Lost("no device".into()), answers);
                assert_eq!(
                    c.unwrap_err().to_string(),
                    "rustic-bko check: the backup drive doesn't answer (gone), \
                     so no pack counts as damaged"
                );
                assert_eq!(asked, wanted);
            }
        }
        // Nor does one with wrong bytes count on such a drive.
        let wrong = format!("[ERROR] error checking pack {} : the hash\n", &DATA[..8]);
        for answers in [0, 1, 2] {
            p.answers(&[finds(&wrong)]);
            p.drive(Fake::new(PackRead::Whole, answers));
            let c = p.rustic.check(&ids, ReadData::All);
            assert_eq!(c.is_ok(), answers == 2);
            assert!(c.is_err() || !c.unwrap().findings.damaged().is_empty());
        }
    }

    /// What a second read clears, and what it can't.
    #[test]
    fn what_is_left_of_a_check() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(false);
        let ids = [SNAP.to_string()];
        let mut p = Played::new();
        let log = p.dir.path().join("log");
        p.rustic.log_to(std::fs::File::create(&log).unwrap());
        let cleared = unread(DATA);
        let unknown = "99999999";
        for (said, passed, left) in [
            (cleared.clone(), true, &[][..]),
            (format!("{cleared}[ERROR] other\n"), false, &[]),
            (cleared.replace(&DATA[..8], unknown), false, &[unknown]),
            (
                format!("[WARN] error reading pack {unknown} : x\n"),
                false,
                &[unknown],
            ),
        ] {
            p.answers(&[finds(&said), index()]);
            let asked = p.drive(Fake::new(PackRead::Whole, 9));
            let c = p.rustic.check_packs(&ids, Path::new("/packs")).unwrap();
            assert_eq!(c.passed, passed, "{said}");
            let packs: Vec<&str> = c.findings.packs.iter().map(|f| f.id.as_str()).collect();
            assert_eq!(packs, left, "{said}");
            // Every pack the short name can mean, each once.
            let known = left.is_empty();
            let reads = if known { &[DATA, DATA2][..] } else { &[] };
            assert_eq!(asked.borrow()[2..], *reads);
            assert_eq!(p.calls()[1..], ["list indexpacks"]);
        }
        let log = std::fs::read_to_string(log).unwrap();
        let read = format!("\nbko-backup: pack {DATA2}, read once more: whole\n");
        assert!(log.contains(&read), "{log}");

        // Stopped between two packs.
        p.rustic.stop_on(&STOP);
        p.answers(&[finds(&cleared), index()]);
        let mut fake = Fake::new(lost(), 9);
        fake.stop = Some(&STOP);
        let asked = p.drive(fake);
        let f = p.rustic.check(&ids, ReadData::All).unwrap_err();
        assert_eq!((f.end, f.said.as_str()), (Some(End::Stopped), ""));
        assert_eq!(*asked.borrow(), ["fresh", "answers", DATA]);
    }

    /// Trees that can't be walked: rustic-bko names no pack, so the tree
    /// packs are read by name, or all of them for a whole read.
    #[test]
    fn packs_read_by_name_when_the_trees_cannot_be() {
        // autorewritten
        let trees = "[ERROR] error checking trees : the backend\nMessage:\nreading failed\n";
        let ids = [SNAP.to_string()];
        let mut p = Played::new();
        let run = p.dir.path().join("run");
        let by_name = format!("--read-data-packs-from={}/packs-by-name", run.display());
        let by_name = |id: &str| format!("check --read-data {by_name} {id}");
        let list_file = run.join("packs-by-name");
        // The list as that check finds it.
        let named = p.dir.path().join("named");
        let copy = r#"cp "$d/run/packs-by-name" "$d/named"; "#;
        let second = finds(&format!("{trees}{}", unread(TREE)));
        let second = format!("{copy}{second}");
        for (how, packs) in [
            (ReadData::Subset { n: 1, m: 7 }, format!("{TREE}\n")),
            (ReadData::All, format!("{DATA}\n{DATA2}\n{TREE}\n")),
        ] {
            p.answers(&[finds(trees), index(), second.clone(), index()]);
            let asked = p.drive(Fake::new(lost(), 9));
            let c = p.rustic.check(&ids, how).unwrap();
            assert!(!c.passed);
            assert_eq!(c.findings.damaged(), [TREE]);
            assert_eq!(std::fs::read_to_string(&named).unwrap(), packs);
            assert_eq!(*asked.borrow(), ["fresh", "answers", TREE, "answers"]);
            let list = "list indexpacks".to_string();
            assert_eq!(p.calls()[1..], [list.clone(), by_name(SNAP), list]);
        }
        // A tree the index lacks stops it as well: with a damaged pack beside
        // it, a whole read reads all by name (`check --repair` reads once
        // only then).
        let gone = "[ERROR] error checking trees : Tree ID `0a5a616e` not found in index\n";
        let beside = format!("{}{gone}", missing(DATA2));
        let some = || ReadData::Subset { n: 1, m: 7 };
        for (said, how, read) in [
            (beside.as_str(), ReadData::All, true),
            (&beside, some(), false),
            (gone, ReadData::All, false),
        ] {
            std::fs::remove_file(&list_file).unwrap_or_default();
            let second = finds(&unread(TREE));
            p.answers(&if read {
                vec![finds(said), index(), second, index()]
            } else {
                vec![finds(said), index()]
            });
            p.drive(Fake::new(lost(), 9));
            let c = p.rustic.check(&ids, how).unwrap();
            assert_eq!(c.findings.missing_trees, 1);
            assert_eq!(list_file.exists(), read);
            let damaged: &[&str] = match (said == gone, read) {
                (true, _) => &[],
                (_, true) => &[DATA, DATA2, TREE],
                (_, false) => &[DATA, DATA2],
            };
            assert_eq!(c.findings.damaged(), damaged);
        }
        // Nor does a read of named packs read all.
        p.answers(&[finds(&beside), index()]);
        p.drive(Fake::new(lost(), 9));
        p.rustic.check_packs(&ids, Path::new("/packs")).unwrap();
        assert_eq!(p.calls().len(), 2);
        // With no snapshot named: the newest there is, if any.
        let (old, new) = (snapshot(SNAP, None, "x", 1), snapshot(SNAP2, None, "x", 2));
        let empty = gives("", "", 0);
        for (packs, snapshots, last) in [
            (index(), vec![new, old.clone()], by_name(SNAP2)),
            (index(), vec![], "snapshots --json".into()),
            (empty, vec![old], "snapshots --json".into()),
        ] {
            p.answers(&[finds(trees), packs, list(&snapshots), finds("")]);
            p.drive(Fake::new(lost(), 9));
            let c = p.rustic.check(&[], ReadData::All).unwrap();
            assert!(!c.passed && c.findings.packs.is_empty());
            let calls = p.calls();
            assert_eq!(calls[1..3], ["list indexpacks", "snapshots --json"]);
            assert_eq!(calls.last(), Some(&last));
        }
        // Without `--read-data` no pack is read.
        p.answers(&[finds(trees)]);
        let c = p.rustic.check(&ids, ReadData::None).unwrap();
        assert!(c.findings.packs.is_empty());
        assert_eq!(p.calls().len(), 1);
    }

    /// Every pack read by name at once, whatever the trees are like.
    #[test]
    fn every_pack_read_by_name() {
        let mut p = Played::new();
        let run = p.dir.path().join("run");
        let list = "list indexpacks".to_string();
        let read = format!(
            "check --read-data --read-data-packs-from={}/packs-by-name {SNAP}",
            run.display()
        );
        let gone = "[ERROR] error checking trees : x\nTree ID `0a5a616e` not found in index\n";
        // What it finds, what the drive gives then; whether it passed, the
        // packs damaged, and what was asked of the drive after its sync.
        let doubtful = format!("{gone}{}", unread(TREE));
        let wrong = format!("{gone}[ERROR] error checking pack {} : x\n", &DATA[..8]);
        for (answer, pack, passed, damaged, asks) in [
            (gives("", "", 0), lost(), true, &[][..], &[][..]),
            (finds(gone), lost(), false, &[], &["answers"]),
            (
                finds(&wrong),
                lost(),
                false,
                &[&DATA[..8]],
                &["answers", "answers"],
            ),
            (
                finds(&doubtful),
                PackRead::Whole,
                false,
                &[],
                &["answers", TREE],
            ),
            (
                finds(&doubtful),
                lost(),
                false,
                &[TREE],
                &["answers", TREE, "answers"],
            ),
        ] {
            p.answers(&[index(), answer, index()]);
            let asked = p.drive(Fake::new(pack, 9));
            let c = p.rustic.check_by_name(SNAP).unwrap();
            assert_eq!((c.passed, c.findings.damaged()), (passed, damaged.to_vec()));
            assert_eq!(c.findings.missing_trees, usize::from(!passed));
            assert_eq!(p.calls()[..2], [list.clone(), read.clone()]);
            assert_eq!(asked.borrow()[0], "fresh");
            assert_eq!(asked.borrow()[1..], *asks);
        }
        let named = std::fs::read_to_string(run.join("packs-by-name")).unwrap();
        assert_eq!(named, format!("{DATA}\n{DATA2}\n{TREE}\n"));
        // An index with no pack: rustic-bko would refuse an empty list.
        p.answers(&[gives("", "", 0)]);
        assert!(p.rustic.check_by_name(SNAP).unwrap().passed);
        assert_eq!(p.calls(), [list]);
        // A drive that doesn't answer, and one that can't be synced.
        p.answers(&[index(), finds(gone)]);
        p.drive(Fake::new(lost(), 0));
        assert!(p.rustic.check_by_name(SNAP).is_err());
        let mut fake = Fake::new(lost(), 9);
        fake.syncs = false;
        p.drive(fake);
        p.answers(&[]);
        assert!(p.rustic.check_by_name(SNAP).is_err());
        assert!(p.calls().is_empty());
        // On a server: read as well, and not judged.
        let p = Played::on(|_| Repo::rest("rest:http://nas/r").unwrap());
        p.answers(&[index(), finds(&doubtful)]);
        let c = p.rustic.check_by_name(SNAP).unwrap();
        assert_eq!(c.findings.unreadable().count(), 1);
        assert_eq!((c.passed, p.calls().len()), (false, 2));
    }

    /// With the stop flag set no call starts; after `after_stop` they
    /// run, until the time they have together is over.  A tag change made
    /// already, by a call stopped before it said so, is found.
    #[test]
    fn calls_after_a_stop() {
        // autorewritten
        static STOP: AtomicBool = AtomicBool::new(true);
        static HALT: AtomicBool = AtomicBool::new(true);
        let mut p = Played::new();
        // Lists SNAP2, first saved as SNAP.
        let now = || vec![list(&[snapshot(SNAP2, Some(SNAP), "x", 1)])];
        p.rustic.stop_on(&STOP);
        let add = TagChange::Add(vec!["x".into()]);
        p.answers(&now());
        let f = p.rustic.tag(SNAP, &add).unwrap_err();
        assert!(f.interrupted(), "{f}");
        // (`tag` lists the snapshots first; the other calls.)
        assert!(p.rustic.prune().unwrap_err().interrupted());
        assert!(p.calls().is_empty());
        assert_eq!(p.rustic.snapshots_after_stop().unwrap()[0].id, SNAP2);
        p.rustic.after_stop();
        assert!(p.rustic.until.is_some());
        p.answers(&now());
        assert_eq!(p.rustic.tag(SNAP, &add).unwrap().id, SNAP2);
        assert_eq!(p.calls(), ["snapshots --json"]);
        p.answers(&now());
        let f = p
            .rustic
            .tag(SNAP, &TagChange::Remove(vec!["x".into()]))
            .unwrap_err();
        assert_eq!(f.said, format!("no snapshot {SNAP}"));
        // The watch of the run's snapshots stops them all the same.
        p.rustic.halt_on(Some(&HALT));
        assert!(p.rustic.snapshots().unwrap_err().halted());
        assert!(p.rustic.snapshots_after_stop().unwrap_err().halted());
        p.rustic.halt_on(None);
        p.answers(&vec!["exec sleep 60".into(); 2]);
        p.rustic.until = Some(Instant::now());
        let f = p.rustic.snapshots().unwrap_err();
        assert_eq!(f.end, Some(End::TimedOut));
        let f = p.rustic.snapshots_after_stop().unwrap_err();
        assert_eq!(f.end, Some(End::TimedOut));
    }

    #[test]
    fn a_tag_changed() {
        // autorewritten
        let p = Played::new();
        let (add, remove) = (
            TagChange::Add(vec!["new".into()]),
            TagChange::Remove(vec!["old".into()]),
        );
        let was = snapshot(SNAP, None, "old", 1);
        let before = list(std::slice::from_ref(&was));
        let now = snapshot(SNAP2, Some(SNAP), "new", 1);
        let done = || gives("", "", 0);
        for (change, option) in [(&add, "--add=new"), (&remove, "--remove=old")] {
            let after = list(&[was.clone(), now.clone()]);
            p.answers(&[before.clone(), done(), after]);
            assert_eq!(p.rustic.tag(SNAP, change).unwrap().id, SNAP2);
            let tag = format!("tag {option} {SNAP}");
            assert_eq!(p.calls(), ["snapshots --json", &tag, "snapshots --json"]);
            for (after, why) in [
                (
                    vec![was.clone()],
                    format!("snapshot {SNAP} doesn't show the tag change"),
                ),
                (
                    vec![],
                    format!(
                        "snapshot {SNAP} (first saved as {SNAP}) can't be found after its tag change"
                    ),
                ),
            ] {
                p.answers(&[before.clone(), done(), list(&after)]);
                let f = p.rustic.tag(SNAP, change).unwrap_err();
                assert_eq!((f.what.as_str(), f.end, f.said), ("tag", None, why));
            }
        }
        // One tag of two shown isn't the change.
        let both = TagChange::Add(vec!["new".into(), "more".into()]);
        p.answers(&[before.clone(), done(), list(std::slice::from_ref(&now))]);
        let f = p.rustic.tag(SNAP, &both).unwrap_err();
        assert_eq!(
            f.said,
            format!("snapshot {SNAP2} doesn't show the tag change")
        );
        // rustic-bko's own failure, and a change it is never given.
        p.answers(&[before.clone(), gives("", "error: x\n", 1)]);
        let f = p.rustic.tag(SNAP, &add).unwrap_err();
        assert_eq!((f.what.as_str(), f.end), ("tag", Some(End::Exit(1))));
        p.answers(&[before]);
        let f = p.rustic.tag(SNAP, &TagChange::Add(vec![])).unwrap_err();
        assert_eq!(f.said, "a tag change with no tag");
        assert_eq!(p.calls().len(), 1);
    }

    /// The lists of snapshots and packs; one of another form fails.
    #[test]
    fn lists_read() {
        // autorewritten
        type Lists = fn(&Rustic) -> Result<Vec<String>, Failed>;
        let p = Played::new();
        let (old, new) = (snapshot(SNAP, None, "x", 1), snapshot(SNAP2, None, "x", 2));
        p.answers(&[list(&[new, old]), gives("{}", "", 0), gives("[]", "", 1)]);
        let ids: Vec<String> = p
            .rustic
            .snapshots()
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, [SNAP, SNAP2]);
        let f = p.rustic.snapshots().unwrap_err();
        assert_eq!((f.what.as_str(), f.end), ("snapshots", None));
        let f = p.rustic.snapshots_after_stop().unwrap_err();
        assert_eq!(f.end, Some(End::Exit(1)));

        // The packs there in their order, then those only the index names.
        let there = gives(&format!("PackId({TREE})\nPackId({DATA})\n"), "", 0);
        p.answers(&[there.clone(), index(), index()]);
        assert_eq!(p.rustic.known_packs().unwrap(), [TREE, DATA, DATA2]);
        assert_eq!(p.calls(), ["list packs", "list indexpacks"]);
        let indexed = p.rustic.list_index_packs().unwrap();
        assert_eq!(indexed, [DATA, DATA2, TREE]);

        let lists: [(&str, Lists); 2] = [
            ("list packs", Rustic::list_packs),
            ("list indexpacks", Rustic::list_index_packs),
        ];
        for (what, lists) in lists {
            p.answers(&[gives("odd\n", "error: x\n", 0)]);
            let f = lists(&p.rustic).unwrap_err();
            assert_eq!((f.what.as_str(), f.end), (what, Some(End::Exit(0))));
            assert!(f.said.starts_with(&format!("{what}: \"odd\"")), "{f}");
            assert_eq!(f.tail, ["error: x"]);
        }
    }

    /// A pack the index names, one a prune marked, and one it doesn't name.
    #[test]
    fn packs_that_are_in_no_index() {
        let p = Played::new();
        let there = |ids: &[&str]| gives(&ids.join("\n"), "", 0);
        // All named: no index file is read.
        p.answers(&[there(&[DATA, TREE]), index()]);
        assert!(p.rustic.unindexed_packs().unwrap().is_empty());
        assert_eq!(p.calls().len(), 2);

        let files = gives(&format!("IndexId({SNAP})\nIndexId({SNAP2})\n"), "", 0);
        let named = gives(&format!("Tree PackId({TREE}) 9 x\n"), "", 0);
        let marks =
            |key: &str, id: &str| gives(&format!(r#"{{"{key}":[{{"id":"{id}"}}]}}"#), "", 0);
        let used = marks("packs", TREE);
        for (first, left) in [
            (marks("packs_to_delete", DATA), &[DATA2][..]),
            (marks("packs_to_recover", DATA2), &[DATA]),
            (used.clone(), &[DATA, DATA2]),
        ] {
            p.answers(&[
                there(&[DATA, DATA2, TREE]),
                named.clone(),
                files.clone(),
                first,
                used.clone(),
            ]);
            assert_eq!(p.rustic.unindexed_packs().unwrap(), left);
            let cat = [SNAP, SNAP2].map(|id| format!("cat index {id}"));
            assert_eq!(p.calls()[2], "list index");
            assert_eq!(p.calls()[3..], cat);
        }
        for (list, file) in [("odd\n", "{}"), (SNAP, "odd")] {
            let odd = [list, file].map(|out| gives(out, "", 0));
            p.answers(&[&[there(&[DATA]), named.clone()], &odd[..]].concat());
            assert!(p.rustic.unindexed_packs().is_err());
        }
    }

    #[test]
    fn a_file_dumped() {
        // autorewritten
        let p = Played::new();
        let dump = || p.rustic.dump(SNAP, "/x", 10);
        let not_in_tree = "Node `x` not found in tree.\n";
        p.answers(&[gives("bytes", not_in_tree, 0)]);
        assert_eq!(dump().unwrap(), Dumped::Bytes(b"bytes".to_vec()));
        assert_eq!(p.calls(), [format!("dump {SNAP}:/x")]);
        p.answers(&[gives("", not_in_tree, 1)]);
        assert_eq!(dump().unwrap(), Dumped::NotInTree);
        for (err, code) in [(not_in_tree, 2), ("error: x\n", 1)] {
            p.answers(&[gives("some", err, code)]);
            let f = dump().unwrap_err();
            assert_eq!((f.what.as_str(), f.end), ("dump", Some(End::Exit(code))));
        }
    }

    #[test]
    fn what_a_prune_frees() {
        // autorewritten
        let p = Played::new();
        let said = "[INFO] total prune: 1 packs, 1 KiB\n\
                    [INFO] - complete deletion: 1 packs, 2 KiB\n\
                    [INFO] - keep marked: 1 packs, 3 KiB\n";
        let sizes = PruneSaid {
            unused: 1024,
            due: 2048,
            young: 3072,
            idle: false,
        };
        p.answers(&[gives("", said, 0), gives("", "", 0), gives("", said, 1)]);
        assert_eq!(p.rustic.prune_least(true, false).unwrap(), Some(sizes));
        assert_eq!(p.rustic.prune_least(false, true).unwrap(), None);
        assert!(p.rustic.prune_least(false, false).is_err());
        assert_eq!(
            p.calls(),
            [
                "prune --max-repack=0 --instant-delete",
                "prune --max-repack=0 --dry-run",
                "prune --max-repack=0",
            ]
        );
    }

    /// The log has each command line and what it said, no password.
    #[test]
    fn a_login_kept_out_of_the_log() {
        // autorewritten
        let mut p =
            Played::on(|_| Repo::rest_with_password("rest:http://bko@nas/m", "s@cret").unwrap());
        let log = p.dir.path().join("log");
        p.rustic.log_to(std::fs::File::create(&log).unwrap());
        p.answers(&[r#"echo "strict $RUSTIC_STRICT_EXIT ${RUSTIC_REPOSITORY#*bko:}" >&2"#.into()]);
        p.rustic.prune().unwrap();
        let log = std::fs::read_to_string(log).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert!(lines[0].starts_with("$ /") && lines[0].ends_with(" --no-cache prune"));
        assert_eq!(lines[1..], ["strict true ***@nas/m", "rustic-bko exited 0"]);
    }

    #[test]
    fn failed_said() {
        // autorewritten
        let failed = |end: End, stderr: &[&str]| {
            Failed::of(
                "cat config",
                &Ran {
                    end,
                    stdout: vec![],
                    stderr: stderr.iter().map(|l| (*l).to_string()).collect(),
                    stderr_dropped: 0,
                },
            )
        };
        let f = failed(End::Exit(1), &["Message:", "Backoff failed"]);
        assert_eq!(
            f.to_string(),
            "rustic-bko cat config exited 1: Backoff failed"
        );
        assert!(!f.interrupted() && !f.halted() && !f.no_room());
        let silent = failed(End::Exit(1), &[]);
        assert_eq!(silent.to_string(), "rustic-bko cat config exited 1");
        let not_run = Failed {
            end: None,
            ..silent
        };
        assert_eq!(not_run.to_string(), "rustic-bko cat config: ");

        let f = failed(End::Exit(1), &["error: x (os error 28)"]);
        assert!(f.no_room());
        assert_eq!(
            f.said,
            "no room left on the backup drive or server (error: x (os error 28))"
        );

        for (end, interrupted) in [
            (End::Exit(130), true),
            (End::Signal(2), true),
            (End::Signal(15), true),
            (End::Stopped, true),
            (End::Signal(1), false),
            (End::Signal(9), false),
            (End::TimedOut, false),
            (End::Halted, false),
        ] {
            let f = failed(end, &[]);
            assert_eq!(f.interrupted(), interrupted, "{end}");
            assert_eq!(f.halted(), end == End::Halted);
        }

        // The last 40 lines are kept.
        let lines: Vec<String> = (0..41).map(|n| n.to_string()).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(failed(End::Exit(1), &lines).tail, lines[1..]);
        assert_eq!(failed(End::Exit(1), &lines[..3]).tail, lines[..3]);
    }
}
