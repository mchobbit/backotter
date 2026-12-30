//! What the app asks of the system, behind one trait so the screens'
//! tests run on a fake (`Sys`): the programs it starts (bko-holt,
//! rustic-bko, the keyboard tools, mount), the shell, the clock, files
//! it reads (zoneinfo), the network ports, and the session's private
//! directory in RAM.
//!
//! Every program gets a small, known environment (holt-json.md, Secrets
//! 8), never bko-rescue's own, standard input from /dev/null or a pipe
//! (never the terminal: nothing can prompt), its own process group, and
//! its standard output and error in files of the session's private
//! directory, read back capped once it exits.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::secret::Secret;

/// The environment's variables a child may get from ours: only those the
/// pty tests' fakes read (`FAKE_BKO_HOLT_*`), which nothing on a stick
/// sets.
pub const PASS_PREFIX: &str = "FAKE_BKO_";

/// Set to 1 by the pty tests, whose repositories are fakes with no
/// server: every server counts as reachable, and there is no known_hosts
/// file.  Nothing on a stick sets it.
pub const ASSUME_REACHABLE: &str = "BKO_RESCUE_ASSUME_REACHABLE";

/// The PATH every child gets when ours is unset, empty or not UTF-8.
pub const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// A program to run.
pub struct Cmd {
    pub prog: PathBuf,
    pub args: Vec<OsString>,
    /// Added to the small environment (PATH, LC_ALL=C).
    pub env: Vec<(String, String)>,
    /// The session's file with a rest-server's address, its login's
    /// password in it (restlogin.rs): read as the program starts, given to
    /// it in its environment alone, and taken out of its standard error.
    pub repo_file: Option<PathBuf>,
    /// Bytes for its standard input through a pipe (the recovery words);
    /// None is /dev/null.  Kept in a `Secret`, wiped after the write.
    pub stdin: Option<Secret>,
    /// The most of its standard output kept; past it the run is
    /// `Output::too_big`.
    pub stdout_max: usize,
    /// Killed after this long.
    pub timeout_ms: u64,
    /// The systemd unit a detached load runs in (`Sys::new_unit`).
    pub unit: Option<String>,
}

impl Cmd {
    pub fn new(prog: &Path, args: Vec<OsString>) -> Cmd {
        Cmd { prog: prog.to_path_buf(), args, env: Vec::new(), repo_file: None, stdin: None, stdout_max: 64 * 1024, timeout_ms: 120_000, unit: None }
    }

    /// The command line, for raw output and tests: the program and its
    /// arguments as given (never a secret: those go in files).
    pub fn line(&self) -> String {
        let mut v = vec![self.prog.to_string_lossy()];
        v.extend(self.args.iter().map(|a| a.to_string_lossy()));
        v.join(" ")
    }
}

/// How a program ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Its exit status; None when a signal ended it, it couldn't start, or
    /// it was killed and didn't end (`KILL_WAIT`).
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// Its last 64 KiB.
    pub stderr: Vec<u8>,
    /// Standard output was over `stdout_max`: `stdout` is empty then.
    pub too_big: bool,
    pub timed_out: bool,
    /// It couldn't be started: why.
    pub not_started: Option<String>,
}

impl Output {
    pub fn failed_to_start(why: String) -> Output {
        Output { not_started: Some(why), ..Output::default() }
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).to_string()
    }
}

/// A program running.
pub trait Job {
    /// How it ended, once it has.
    fn poll(&mut self) -> Option<Output>;
    fn kill(&mut self);
}

/// A network port (rescue-screens.md, "2. Network").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    /// The kernel's name (`enp3s0`).
    pub name: String,
    /// A cable is in: None when the system can't tell.
    pub carrier: Option<bool>,
    pub has_address: Option<bool>,
}

/// How the Restore starts `bko-holt load` (rescue-tui.md, RT12;
/// holt-json.md, "Stop" and "The flow").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// A dry run's: a direct child in a session of its own (`setsid`),
    /// with exactly the small environment (BKO_HOLT_NO_COMMIT among it),
    /// stopped and reaped when bko-rescue is done with it.
    Child,
    /// A restore's: outlives bko-rescue.  A transient unit (`systemd-run`)
    /// where `Cmd::unit` names one, else a session of its own.
    Detached,
}

/// Why `Sys::start_load` gives no load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// It wasn't started: why.
    No(String),
    /// systemd was asked to start it in `unit`, and doesn't say whether it
    /// did: it may be running, or start yet.  `why`: what came instead of
    /// an answer.
    Unsure { unit: String, why: String },
}

impl From<String> for NotStarted {
    fn from(why: String) -> NotStarted {
        NotStarted::No(why)
    }
}

impl From<&str> for NotStarted {
    fn from(why: &str) -> NotStarted {
        NotStarted::No(why.to_string())
    }
}

/// A `bko-holt load` started for the Restore, or found running: its
/// events file followed, its end seen, its stop asked for.
pub trait Running {
    /// What's new in its events file since the last read, at most `max`
    /// bytes, added to `buf`; true when it read to the file's end.
    fn read(&mut self, buf: &mut Vec<u8>, max: usize) -> bool;
    /// Whether load has ended: Some(its exit status, when it can be had).
    /// `pid` is load's own, from its `start` event, when one came.
    fn ended(&mut self, pid: Option<u32>) -> Option<Option<i32>>;
    /// Load's pid where the system says it at the start, before its events
    /// do: our child's, or its unit's main process.
    fn pid(&self) -> Option<u32>;
    /// SIGTERM to load's pid, which the caller checked against its lock
    /// (J7): never to a group.  Whether the signal went.
    fn term(&mut self, pid: u32) -> bool;
    /// The last 64 KiB of its standard error.
    fn stderr(&self) -> Vec<u8>;
    /// It outlives bko-rescue: its key files must too.
    fn detached(&self) -> bool;
    /// A dry run's child, still running, stopped and reaped (its whole
    /// session's group, which setsid made it lead).
    fn kill(&mut self);
}

pub trait Sys {
    fn start(&mut self, c: Cmd) -> Box<dyn Job>;
    /// Start a load for the Restore, its standard output (the events) to
    /// `events` and its standard error to `stderr`, both new 0600 files.
    fn start_load(&mut self, c: Cmd, how: How, events: &Path, stderr: &Path) -> Result<Box<dyn Running>, NotStarted>;
    /// The name of a new unit for a detached load, where systemd runs and
    /// we are root: known before systemd is asked, so that run.json has it
    /// by then.
    fn new_unit(&mut self) -> Option<String> {
        None
    }
    /// Follow a load an earlier bko-rescue started (its `run.json`), whose
    /// process is `pid`, once that is known.  `unit`: the one it runs in,
    /// whose end is its end until it says its pid.
    fn attach(&mut self, pid: Option<u32>, events: &Path, stderr: &Path, unit: Option<&str>) -> Result<Box<dyn Running>, String>;
    /// Whether a process `pid` is there.
    fn alive(&self, pid: u32) -> bool;
    /// A process's start time as bko-holt's lock records it (Linux:
    /// /proc/PID/stat's starttime); None where this can't read it.
    fn proc_start(&self, pid: u32) -> Option<String>;
    /// Whether a path is there (the stick's partition, before Restart).
    fn exists(&self, path: &Path) -> bool;
    /// A shell on the terminal, until it exits.  The full screen has
    /// handed the terminal back first.
    fn shell(&mut self);
    /// Now, in seconds since 1970 (UTC).
    fn now(&self) -> i64;
    /// A file's bytes (zoneinfo, a report to view); None when it isn't
    /// there or is longer than `max`.
    fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>>;
    /// A file's last `max` bytes (a log that may be long).
    fn read_tail(&self, path: &Path, max: usize) -> Option<Vec<u8>>;
    /// Which file PATH is (its device and inode), and how long.
    fn file_mark(&self, path: &Path) -> Option<(u64, u64, u64)> {
        fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| (m.dev(), m.ino(), m.len()))
    }
    /// A program on PATH, as an absolute path.
    fn which(&self, name: &str) -> Option<PathBuf>;
    fn ports(&self) -> Option<Vec<Port>>;
    /// Whether HOST:PORT takes a TCP connection within `ms`.
    fn reachable(&mut self, host: &str, port: u16, ms: u64) -> bool;
    /// Where bko-rescue keeps its files in RAM: `/run/bko-rescue`.
    fn run_base(&self) -> PathBuf;
    /// Where a file for the stick waits while the stick is gone
    /// (docs/design/rescue-ram.md, R5c): PENDING_DIR, its paths as on the
    /// config partition.
    fn pending_base(&self) -> PathBuf {
        PathBuf::from(PENDING_DIR)
    }
    /// Wait a little (a gauge's step).
    fn sleep_ms(&mut self, ms: u64);
    /// The room on the file system `dir` is on (statvfs): bytes free and
    /// the fragment size (FAT's cluster); None when it can't be read.
    fn room(&self, dir: &Path) -> Option<(u64, u64)>;
    /// The partitions the kernel lists (Linux: `/sys/block/*/*/partition`),
    /// as devices, for the stick that comes back (pending.rs); none
    /// elsewhere.
    fn partitions(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    /// The FAT file system on DEV: its serial and labels, read off the
    /// device, nothing mounted (pending.rs); None when it isn't one or
    /// can't be read.
    fn fat_id(&self, _dev: &Path) -> Option<super::pending::FatId> {
        None
    }
    /// PATH with every link resolved (a `/dev/disk/by-uuid/UUID` to the
    /// device it names: drive.rs); None when it isn't there or can't be
    /// told.
    fn real_path(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
    /// The known_hosts file ssh reads for us: `~/.ssh/known_hosts` in our
    /// user's home as the passwd file names it (as ssh does; $HOME only when
    /// that file names none); None when it can't be told (hostkey.rs).
    fn known_hosts(&self) -> Option<PathBuf> {
        None
    }
}

/// Where files for the stick wait while it is gone: the restore log and
/// bug reports of a system run from RAM whose stick was pulled
/// (docs/design/rescue-ram.md, R5c).  Under key-access's /run/backotter,
/// root's alone.
pub const PENDING_DIR: &str = "/run/backotter/pending";

/// The source.json of the copy key-access makes of the config partition at
/// boot (docs/design/rescue-ram.md, R5a; bko-holt's stick.rs `RAM_COPY`):
/// there, this is the Linux image, which may run from RAM with its stick
/// pulled.
pub const RAM_COPY_SOURCE: &str = "/run/backotter/config/source.json";

/// The real system.
pub struct RealSys {
    pub base: PathBuf,
    /// Where each job's output files go: the session's directory.
    pub scratch: PathBuf,
    /// The number in the last name made: a job's or a load's files, a unit.
    n: u32,
}

impl RealSys {
    pub fn new(base: PathBuf, scratch: PathBuf) -> RealSys {
        RealSys { base, scratch, n: 0 }
    }

    /// `Sys::start`.
    fn start_job(&mut self, c: Cmd) -> Box<dyn Job> {
        match self.try_start(c) {
            Ok(job) => Box::new(job),
            Err(why) => Box::new(Done(Output::failed_to_start(why))),
        }
    }

    /// C as a job, or why it couldn't be started.
    fn try_start(&mut self, c: Cmd) -> Result<RealJob, String> {
        // autorewritten
        self.n += 1;
        let files = OutFiles { out: self.scratch.join(format!("out-{}", self.n)), err: self.scratch.join(format!("err-{}", self.n)) };
        let (out, err) = files.make().map_err(|e| format!("its output files: {e}"))?;
        let not_started = |why: String| {
            files.wipe();
            why
        };
        let address = c.repo_file.as_deref().map(super::restlogin::Address::read).transpose();
        let address = address.map_err(|e| not_started(format!("the server's login, as it was typed: {e}")))?;
        let ssh = SshState::new(&self.scratch, self.n);
        let mut cmd = Command::new(&c.prog);
        cmd.args(&c.args)
            .env_clear()
            .envs(small_env(&c.env))
            .envs(address.as_ref().map(|a| a.vars()))
            .stdin(if c.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(out)
            .stderr(err)
            .process_group(0);
        ssh.set(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| not_started(e.to_string()))?;
        if let (Some(s), Some(mut pipe)) = (c.stdin.as_ref(), child.stdin.take()) {
            // At most 1 KiB: the pipe takes it whole.
            let _ = pipe.write_all(s.expose());
        }
        drop(c.stdin);
        Ok(RealJob {
            child: Some(child),
            address,
            ssh,
            files,
            max: c.stdout_max,
            started: Instant::now(),
            timeout: Duration::from_millis(c.timeout_ms),
            timed_out: false,
            done: None,
        })
    }
}

/// A program's end, waited for.
fn wait(mut j: Box<dyn Job>) -> Output {
    loop {
        if let Some(o) = j.poll() {
            return o;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Our PATH, or DEFAULT_PATH when it is unset, empty or not UTF-8.
fn our_path() -> String {
    std::env::var("PATH").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| DEFAULT_PATH.to_string())
}

/// The small environment: PATH (`our_path`), LC_ALL=C, the fakes'
/// variables, then the command's own.
pub fn small_env(extra: &[(String, String)]) -> Vec<(String, String)> {
    let mut v = vec![("PATH".to_string(), our_path()), ("LC_ALL".to_string(), "C".to_string())];
    v.extend(passed_on(std::env::vars_os()));
    v.extend(extra.iter().cloned());
    v
}

/// The fakes' variables of VARS.  What isn't UTF-8 is none of them
/// (std::env::vars() panics on it: a PWD on an old disk, say).
fn passed_on(vars: impl Iterator<Item = (OsString, OsString)>) -> impl Iterator<Item = (String, String)> {
    vars.filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).filter(|(k, _)| k.starts_with(PASS_PREFIX))
}

/// A job's own `XDG_STATE_HOME`, for rustic-bko's ssh masters (bko-holt's
/// holt/src/sftp.rs, `Masters`, says why): opendal's sftp service starts
/// `ssh -M -f -N -o ControlPersist=yes`, its control socket in
/// `$XDG_STATE_HOME/.ssh-connection*/master`, a daemon out of the job's
/// process group that only the session's drop ends.  A job killed (its
/// time out, a quit) or one that exits without it would leave a root ssh
/// logged in to the backup server, the key file wiped or not.  So each job
/// gets a new directory 0700 in the session's (bko-holt, given it, makes
/// its own runs' there too), and when the job ends, however, each master's
/// socket in it gets `ssh -O exit` and the directory goes.
struct SshState(Option<PathBuf>);

/// The variable opendal's ssh (crate `openssh`) reads for its control
/// directory.
pub const SSH_STATE_VAR: &str = "XDG_STATE_HOME";

impl SshState {
    /// `xN` in SCRATCH, made new; none when it can't be made (the job runs
    /// as before).  Short: a socket's path must fit in 108 bytes.
    fn new(scratch: &Path, n: u32) -> SshState {
        let d = scratch.join(format!("x{n}"));
        let made = fs::DirBuilder::new().mode(0o700).create(&d).is_ok();
        SshState(made.then_some(d))
    }

    fn set(&self, cmd: &mut Command) {
        if let Some(d) = &self.0 {
            cmd.env(SSH_STATE_VAR, d);
        }
    }

    /// Its masters ended and the directory removed (once).
    fn end(&mut self) {
        if let Some(d) = self.0.take() {
            if let Some(ssh) = which("ssh") {
                end_ssh_masters(&d, &ssh);
            }
            let _ = fs::remove_dir_all(&d);
        }
    }
}

impl Drop for SshState {
    fn drop(&mut self) {
        self.end();
    }
}

/// Each `master` socket in a `.ssh-connection*` directory in DIR, at most
/// three levels down (a bko-holt run's own directory is one), links never
/// followed.
pub fn ssh_master_sockets(dir: &Path) -> Vec<PathBuf> {
    // autoreviewed: original kept
    use std::os::unix::fs::FileTypeExt as _;
    fn walk(d: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        // autoreviewed: original kept
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with(".ssh-connection") {
                let m = p.join("master");
                if fs::symlink_metadata(&m).is_ok_and(|x| x.file_type().is_socket()) {
                    out.push(m);
                }
            } else if depth > 1 {
                walk(&p, depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 3, &mut out);
    out.sort();
    out
}

/// `SSH -S SOCKET -O exit` for each master's socket in DIR, 5 s each.
pub fn end_ssh_masters(dir: &Path, ssh: &Path) {
    // autorewritten
    for s in ssh_master_sockets(dir) {
        let Ok(mut child) = Command::new(ssh)
            .arg("-S")
            .arg(&s)
            .args(["-O", "exit", "bko-master"])
            .env_clear()
            .envs(small_env(&[]))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Ok(None) = end_within(&mut child, Duration::from_secs(5)) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Where a job's standard output and error go until it ends.
struct OutFiles {
    out: PathBuf,
    err: PathBuf,
}

impl OutFiles {
    fn make(&self) -> io::Result<(File, File)> {
        Ok((new_file(&self.out)?, new_file(&self.err)?))
    }

    fn wipe(&self) {
        wipe_file(&self.out);
        wipe_file(&self.err);
    }
}

struct RealJob {
    /// None once it has ended: `done` says how, then.
    child: Option<Child>,
    /// What its standard error must not say (`Cmd::repo_file`).
    address: Option<super::restlogin::Address>,
    ssh: SshState,
    files: OutFiles,
    max: usize,
    started: Instant,
    timeout: Duration,
    timed_out: bool,
    done: Option<Output>,
}

impl RealJob {
    /// It has ended, with CODE: its ssh masters go, and `done` gets what it
    /// said, out of its files, which go too.
    fn finish(&mut self, code: Option<i32>) {
        // autorewritten
        self.ssh.end();
        let (stdout, too_big) = read_capped(&self.files.out, self.max, false);
        let (stderr, _) = read_capped(&self.files.err, 64 * 1024, true);
        self.files.wipe();
        self.done = Some(Output {
            code,
            stdout: if too_big { Vec::new() } else { stdout },
            stderr: match &self.address {
                Some(a) => a.scrub(&stderr),
                None => stderr,
            },
            too_big,
            timed_out: self.timed_out,
            not_started: None,
        });
    }
}

impl Job for RealJob {
    fn poll(&mut self) -> Option<Output> {
        // autorewritten
        if let Some(c) = self.child.as_mut() {
            match c.try_wait() {
                Ok(Some(st)) => {
                    self.child = None;
                    self.finish(st.code());
                }
                Ok(None) if self.started.elapsed() < self.timeout => {}
                Ok(None) => {
                    self.timed_out = true;
                    self.kill();
                }
                Err(_) => self.kill(),
            }
        }
        self.done.clone()
    }

    fn kill(&mut self) {
        // autorewritten
        if let Some(mut c) = self.child.take() {
            // The whole group it leads (`process_group(0)` in `try_start`),
            // so what it started (rustic-bko's ssh, report-bug's dump) goes
            // too; before the wait, so the group's id can't have been
            // reused.
            crate::term::ffi::kill_group(c.id(), crate::term::ffi::SIGKILL);
            let _ = c.kill();
            // Not wait(): a child in uninterruptible sleep (a mount, a read
            // of a failing disk) never ends, SIGKILL or not, and a wait for
            // it would hang the console for good (rescue-tui.md, "What RT13
            // built").  It is left behind after KILL_WAIT, its status unknown.
            let st = reap(&mut c, KILL_WAIT);
            self.finish(st.and_then(|s| if s.signal().is_some() { None } else { s.code() }));
        }
    }
}

impl Drop for RealJob {
    fn drop(&mut self) {
        self.kill();
        self.files.wipe();
    }
}

/// The last `max` bytes of a file, or the first `max` and whether there
/// was more.
fn read_capped(path: &Path, max: usize, tail: bool) -> (Vec<u8>, bool) {
    // autoreviewed: original kept
    let Ok(mut f) = File::open(path) else { return (Vec::new(), false) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0) as usize;
    if tail && len > max {
        use std::io::{Seek, SeekFrom};
        let _ = f.seek(SeekFrom::Start((len - max) as u64));
    }
    let mut b = Vec::new();
    let _ = (&mut f).take(max as u64 + 1).read_to_end(&mut b);
    let over = b.len() > max;
    b.truncate(max);
    (b, over)
}

/// How long a killed job's child gets to end before it is left behind.
const KILL_WAIT: Duration = Duration::from_secs(5);

/// C's exit status once it has ended, waiting at most LIMIT; None if it
/// hasn't (or can't be asked).
fn reap(c: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    end_within(c, limit).ok().flatten()
}

/// What `try_wait` says of C once it has ended, or after LIMIT (Ok(None):
/// it still runs), or when it can't be asked.
fn end_within(c: &mut Child, limit: Duration) -> io::Result<Option<std::process::ExitStatus>> {
    let t0 = Instant::now();
    loop {
        match c.try_wait() {
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            end => return end,
        }
    }
}

struct Done(Output);

impl Job for Done {
    fn poll(&mut self) -> Option<Output> {
        Some(self.0.clone())
    }
    fn kill(&mut self) {}
}

impl RealSys {
    /// `Sys::start_load`.
    fn start_running(&mut self, c: Cmd, how: How, events: &Path, stderr: &Path) -> Result<Box<dyn Running>, NotStarted> {
        let made = |p: &Path| OpenOptions::new().write(true).create_new(true).mode(0o600).open(p).map_err(|e| format!("{}: {e}", p.display()));
        let out = made(events)?;
        let err = match made(stderr) {
            Ok(f) => f,
            Err(e) => {
                wipe_file(events);
                return Err(e.into());
            }
        };
        let ev = Events::open(events, stderr)?;
        if let (How::Detached, Some(unit)) = (how, c.unit.clone()) {
            drop((out, err));
            let prog = which("systemd-run").ok_or("systemd-run isn't here")?;
            let ctl = which("systemctl").ok_or("systemctl isn't here")?;
            let mut r = Cmd::new(&prog, systemd_run_args(&unit, &c, events, stderr));
            r.timeout_ms = 60_000;
            self.start_unit(r, &ctl, &unit, events, ASK_SYSTEMD)?;
            let pid = self.unit_pid(&ctl, &unit, ASK_PID);
            return Ok(Box::new(OtherLoad { ev, unit: Some((ctl, unit)), followed: false, pid, status: None, asked: None }));
        }
        let detached = how == How::Detached;
        let ssh = if detached {
            SshState(None)
        } else {
            self.n += 1;
            SshState::new(&self.scratch, self.n)
        };
        let mut cmd = Command::new(&c.prog);
        cmd.args(&c.args).env_clear().envs(small_env(&c.env)).stdin(Stdio::null()).stdout(out).stderr(err);
        ssh.set(&mut cmd);
        // No terminal, and no one signals it but by its pid.
        crate::term::ffi::new_session(&mut cmd);
        let child = cmd.spawn().map_err(|e| e.to_string())?;
        let pid = child.id();
        Ok(Box::new(ChildLoad { ev, child: Some(child), pid, status: None, detached, ssh }))
    }

    /// `Sys::attach`.
    fn follow(&mut self, pid: Option<u32>, events: &Path, stderr: &Path, unit: Option<&str>) -> Result<Box<dyn Running>, String> {
        let unit = unit.and_then(|u| Some((which("systemctl")?, u.to_string())));
        Ok(Box::new(OtherLoad { ev: Events::open(events, stderr)?, unit, followed: true, pid, status: None, asked: None }))
    }

    /// Start a detached load's UNIT: RUN is systemd-run, with its
    /// arguments.  When that fails, or gives no answer, systemd may have
    /// started the unit all the same, or start it yet: it is asked (CTL is
    /// systemctl), for LIMIT at most.  The unit of a load that has ended by
    /// then is gone, or failed, as one's that never ran: but that load
    /// wrote its EVENTS, which say how it ended.
    fn start_unit(&mut self, run: Cmd, ctl: &Path, unit: &str, events: &Path, limit: Duration) -> Result<(), NotStarted> {
        let secs = run.timeout_ms / 1000;
        let o = wait(self.start(run));
        if o.code == Some(0) {
            return Ok(());
        }
        let no = |why: &str| Err(format!("systemd-run: {why}").into());
        if let Some(why) = &o.not_started {
            return no(why);
        }
        let why = if o.timed_out { format!("no answer in {secs} s") } else { o.stderr_text().lines().next().unwrap_or("it failed").to_string() };
        let t0 = Instant::now();
        loop {
            let c = ask_unit(ctl, unit, limit.saturating_sub(t0.elapsed()));
            match unit_started(&wait(self.start(c)).stdout) {
                Some(true) => return Ok(()),
                Some(false) if fs::metadata(events).is_ok_and(|m| m.len() > 0) => return Ok(()),
                Some(false) => return no(&why),
                None if t0.elapsed() >= limit => return Err(NotStarted::Unsure { unit: unit.to_string(), why }),
                None => std::thread::sleep(Duration::from_secs(1)),
            }
        }
    }

    /// The pid of the load in a UNIT that systemd started, if it says it
    /// within LIMIT.
    fn unit_pid(&mut self, ctl: &Path, unit: &str, limit: Duration) -> Option<u32> {
        let o = wait(self.start(ask(ctl, unit, "--property=ExecMainPID", limit)));
        main_pid(&String::from_utf8_lossy(&o.stdout))
    }
}

const UNIT_PREFIX: &str = "bko-rescue-load-";

/// A unit's name for a detached load: ours, and new each time.
fn unit_name(n: u32) -> String {
    format!("{UNIT_PREFIX}{}-{n}", std::process::id())
}

/// Whether NAME is one `unit_name` gives.
pub fn is_unit_name(name: &str) -> bool {
    let n = name.strip_prefix(UNIT_PREFIX).and_then(|r| r.split_once('-'));
    n.is_some_and(|(pid, n)| [pid, n].iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())))
}

/// Whether a detached load goes in a systemd unit: Linux, systemd as its
/// init, its tools there, and we are root (a system unit needs it).
fn use_systemd(scratch: &Path) -> bool {
    cfg!(target_os = "linux")
        && Path::new("/run/systemd/system").is_dir()
        && which("systemd-run").is_some()
        && which("systemctl").is_some()
        && fs::metadata(scratch).map(|m| m.uid() == 0).unwrap_or(false)
}

/// How long systemd is asked whether it started a unit.
pub const ASK_SYSTEMD: Duration = Duration::from_secs(30);

/// How long it is asked for the pid of a unit it started: without it, the
/// load's `start` says the pid.
const ASK_PID: Duration = Duration::from_secs(5);

/// The question for `unit_started`, to CTL, systemctl, for LIMIT at most.
pub fn ask_unit(ctl: &Path, unit: &str, limit: Duration) -> Cmd {
    ask(ctl, unit, "--property=LoadState,ActiveState,Job", limit)
}

/// `systemctl show`'s PROPS of UNIT, asked of CTL for LIMIT at most.
fn ask(ctl: &Path, unit: &str, props: &str, limit: Duration) -> Cmd {
    let mut c = Cmd::new(ctl, ["show", props, unit].iter().map(OsString::from).collect());
    c.timeout_ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    c
}

/// Whether systemd started the unit that `systemctl show` says this TEXT
/// of.  None: it doesn't say, or the unit's start still waits (its job).
pub fn unit_started(text: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(text);
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
    match (get("LoadState")?, get("ActiveState")?) {
        (_, "active" | "activating" | "reloading" | "refreshing" | "deactivating") => Some(true),
        (_, "failed") | ("not-found", _) => Some(false),
        (_, "inactive") if matches!(get("Job"), None | Some("" | "0")) => Some(false),
        _ => None,
    }
}

/// `systemd-run`'s arguments for a detached load (holt-json.md, "Stop"):
/// SIGTERM to load alone on a stop or a shutdown (`KillMode=mixed`), five
/// minutes for it to end, no core, its output to the files, and exactly
/// the small environment.
pub fn systemd_run_args(unit: &str, c: &Cmd, events: &Path, stderr: &Path) -> Vec<OsString> {
    // Not `--collect`: a unit that failed stays loaded, so its exit
    // status can be read when the events have no `end`.
    let mut v: Vec<OsString> = ["--quiet", "--no-ask-password"].iter().map(OsString::from).collect();
    v.push(format!("--unit={unit}").into());
    for p in ["KillMode=mixed", "TimeoutStopSec=300", "LimitCORE=0", "StandardInput=null"] {
        v.push("-p".into());
        v.push(p.into());
    }
    let mut out = OsString::from("StandardOutput=file:");
    out.push(events);
    let mut err = OsString::from("StandardError=file:");
    err.push(stderr);
    v.extend(["-p".into(), out, "-p".into(), err]);
    for (k, val) in small_env(&c.env) {
        v.push(format!("--setenv={k}={val}").into());
    }
    v.push("--".into());
    v.push(c.prog.as_os_str().to_owned());
    v.extend(c.args.iter().cloned());
    v
}

/// A load's events file, read as it grows.
struct Events {
    file: Option<File>,
    stderr: PathBuf,
}

impl Events {
    fn open(events: &Path, stderr: &Path) -> Result<Events, String> {
        let file = File::open(events).map_err(|e| format!("{}: {e}", events.display()))?;
        Ok(Events { file: Some(file), stderr: stderr.to_path_buf() })
    }

    fn read(&mut self, buf: &mut Vec<u8>, max: usize) -> bool {
        let Some(f) = self.file.as_mut() else { return true };
        let mut chunk = [0u8; 64 * 1024];
        let mut got = 0;
        while got < max {
            // A regular file: this never blocks.
            match f.read(&mut chunk[..(max - got).min(64 * 1024)]) {
                Ok(0) => return true,
                Ok(n) => {
                    got += n;
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return true,
            }
        }
        false
    }

    fn stderr(&self) -> Vec<u8> {
        read_capped(&self.stderr, 64 * 1024, true).0
    }
}

/// A load that is our child: a dry run's (`How::Child`), or a detached one
/// in a session of its own where there's no systemd.
struct ChildLoad {
    ev: Events,
    child: Option<Child>,
    pid: u32,
    status: Option<Option<i32>>,
    detached: bool,
    /// A dry run's ssh state (`SshState`), ended when it is reaped; a
    /// detached load's none (it outlives us: bko-holt ends its own).
    ssh: SshState,
}

impl Running for ChildLoad {
    fn read(&mut self, buf: &mut Vec<u8>, max: usize) -> bool {
        self.ev.read(buf, max)
    }
    fn ended(&mut self, _pid: Option<u32>) -> Option<Option<i32>> {
        if self.status.is_none() {
            if let Some(c) = self.child.as_mut() {
                match c.try_wait() {
                    Ok(Some(st)) => {
                        self.status = Some(st.code());
                        self.child = None;
                        self.ssh.end();
                    }
                    Ok(None) => {}
                    Err(_) => {
                        self.status = Some(None);
                        self.child = None;
                        self.ssh.end();
                    }
                }
            }
        }
        self.status
    }
    fn pid(&self) -> Option<u32> {
        Some(self.pid)
    }
    fn term(&mut self, pid: u32) -> bool {
        // Only our own child, not yet reaped: its pid can't be another's.
        pid == self.pid && self.child.is_some() && crate::term::ffi::signal_pid(pid, crate::term::ffi::SIGTERM)
    }
    fn stderr(&self) -> Vec<u8> {
        self.ev.stderr()
    }
    fn detached(&self) -> bool {
        self.detached
    }
    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            // setsid made it its group's leader: the group goes.  Under
            // --json bko-holt puts each command in a group of its own (J7),
            // so what it started is left to end by itself: a dry run's are
            // read-only probes, and its read-only archiver (open question
            // 5) runs in load's group, so it goes too.
            crate::term::ffi::kill_group(self.pid, crate::term::ffi::SIGKILL);
            let _ = c.kill();
            self.status = Some(c.wait().ok().and_then(|s| s.code()));
            self.ssh.end();
        }
    }
}

impl Drop for ChildLoad {
    fn drop(&mut self) {
        if !self.detached {
            self.kill();
        }
    }
}

/// A load in a transient systemd unit, or one an earlier bko-rescue
/// started: not our child, so its end is seen by its pid (and the unit's
/// state, for a unit), its exit status from the unit when it can be had.
struct OtherLoad {
    ev: Events,
    /// Its unit, and systemctl to ask of it.
    unit: Option<(PathBuf, String)>,
    /// An earlier bko-rescue's: its pid tells its end, once it is known.
    followed: bool,
    /// The unit's main process, asked for once it was started; or the one
    /// the earlier bko-rescue's run.json (or its events) said.
    pid: Option<u32>,
    status: Option<Option<i32>>,
    /// When systemctl was last asked.
    asked: Option<Instant>,
}

/// `systemctl show`'s PROPS of UNIT, as it prints them (CTL: systemctl).
fn unit_show(ctl: &Path, unit: &str, props: &str) -> Option<String> {
    let out = Command::new(ctl)
        .args(["show", props, unit])
        .env_clear()
        .envs(small_env(&[]))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The pid in `systemctl show --property=ExecMainPID`'s TEXT (MainPID is 0
/// once the process ended); none for 0, a unit systemd doesn't know.
fn main_pid(text: &str) -> Option<u32> {
    text.trim().strip_prefix("ExecMainPID=")?.parse().ok().filter(|p| *p > 0)
}

impl OtherLoad {
    /// The unit's state, at most every 2 s: Some(exit status) once it
    /// is inactive or failed.
    fn unit_ended(&mut self) -> Option<Option<i32>> {
        let (ctl, unit) = self.unit.as_ref()?;
        if self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        self.asked = Some(Instant::now());
        let text = unit_show(ctl, unit, "--property=ActiveState,ExecMainCode,ExecMainStatus")?;
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(str::trim).map(str::to_string);
        match get("ActiveState").as_deref() {
            Some("inactive" | "failed") => {}
            _ => return None,
        }
        // ExecMainCode 1 is CLD_EXITED: the status is an exit code.
        let code = if get("ExecMainCode").as_deref() == Some("1") { get("ExecMainStatus").and_then(|x| x.parse().ok()) } else { None };
        Some(code)
    }
}

impl Running for OtherLoad {
    fn read(&mut self, buf: &mut Vec<u8>, max: usize) -> bool {
        self.ev.read(buf, max)
    }
    fn ended(&mut self, pid: Option<u32>) -> Option<Option<i32>> {
        if self.status.is_none() {
            self.status = match pid.or(self.pid) {
                Some(p) if self.followed => (!crate::term::ffi::exists(p)).then_some(None),
                _ => self.unit_ended(),
            };
        }
        self.status
    }
    fn pid(&self) -> Option<u32> {
        self.pid
    }
    fn term(&mut self, pid: u32) -> bool {
        crate::term::ffi::exists(pid) && crate::term::ffi::signal_pid(pid, crate::term::ffi::SIGTERM)
    }
    fn stderr(&self) -> Vec<u8> {
        self.ev.stderr()
    }
    fn detached(&self) -> bool {
        true
    }
    fn kill(&mut self) {}
}

impl Sys for RealSys {
    fn start(&mut self, c: Cmd) -> Box<dyn Job> {
        self.start_job(c)
    }

    fn start_load(&mut self, c: Cmd, how: How, events: &Path, stderr: &Path) -> Result<Box<dyn Running>, NotStarted> {
        self.start_running(c, how, events, stderr)
    }

    fn new_unit(&mut self) -> Option<String> {
        use_systemd(&self.scratch).then(|| {
            self.n += 1;
            unit_name(self.n)
        })
    }

    fn attach(&mut self, pid: Option<u32>, events: &Path, stderr: &Path, unit: Option<&str>) -> Result<Box<dyn Running>, String> {
        self.follow(pid, events, stderr, unit)
    }

    fn alive(&self, pid: u32) -> bool {
        crate::term::ffi::exists(pid)
    }

    fn proc_start(&self, pid: u32) -> Option<String> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let st = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // After the command's name, in parentheses: field 3 on; starttime
        // is field 22.
        let (_, rest) = st.rsplit_once(')')?;
        rest.split_whitespace().nth(19).map(str::to_string)
    }

    fn exists(&self, path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn shell(&mut self) {
        let sh = ["/bin/sh", "/system/bin/sh"].into_iter().find(|p| Path::new(p).exists()).unwrap_or("/bin/sh");
        {
            use std::io::Write as _;
            let mut o = std::io::stdout().lock();
            let _ = o.write_all(b"A shell.  Type exit to go back to bko-rescue.\n");
            let _ = o.flush();
        }
        let _ = Command::new(sh).arg("-i").status();
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        let (b, over) = read_capped(path, max, false);
        (!over && fs::metadata(path).is_ok()).then_some(b)
    }

    fn read_tail(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        fs::metadata(path).ok().filter(|m| m.is_file())?;
        Some(read_capped(path, max, true).0)
    }

    fn which(&self, name: &str) -> Option<PathBuf> {
        which(name)
    }

    fn ports(&self) -> Option<Vec<Port>> {
        linux_ports()
    }

    fn reachable(&mut self, host: &str, port: u16, ms: u64) -> bool {
        // The pty tests' servers are fakes with no network behind them.
        if std::env::var_os(ASSUME_REACHABLE).is_some_and(|v| v == "1") {
            return true;
        }
        reachable(host, port, ms)
    }

    fn run_base(&self) -> PathBuf {
        self.base.clone()
    }

    fn known_hosts(&self) -> Option<PathBuf> {
        // The pty tests' fakes: never the developer's own file.
        if std::env::var_os(ASSUME_REACHABLE).is_some_and(|v| v == "1") {
            return None;
        }
        // Our uid: the session's directory is ours, made by us.
        let uid = fs::symlink_metadata(&self.scratch).ok()?.uid();
        let passwd = fs::read("/etc/passwd").ok().filter(|b| b.len() <= 4 << 20);
        let home = passwd.and_then(|b| home_of(&String::from_utf8_lossy(&b), uid)).or_else(|| std::env::var("HOME").ok().filter(|h| h.starts_with('/')))?;
        Some(Path::new(&home).join(".ssh/known_hosts"))
    }

    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn partitions(&self) -> Vec<PathBuf> {
        if cfg!(target_os = "linux") {
            super::pending::partitions_in(Path::new("/sys/block"))
        } else {
            Vec::new()
        }
    }

    fn fat_id(&self, dev: &Path) -> Option<super::pending::FatId> {
        super::pending::read_fat_id(dev)
    }

    fn real_path(&self, path: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(path).ok()
    }

    fn room(&self, dir: &Path) -> Option<(u64, u64)> {
        crate::term::ffi::free_room(dir).ok()
    }
}

/// `name` on PATH (or the default PATH), as an absolute path; a name
/// with a `/` is taken as it is, made absolute.
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = Path::new(name);
        let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().ok()?.join(p) };
        return is_exe(&abs).then_some(abs);
    }
    let path = std::env::var("PATH").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| DEFAULT_PATH.to_string());
    path.split(':').filter(|d| d.starts_with('/')).map(|d| Path::new(d).join(name)).find(|p| is_exe(p))
}

fn is_exe(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Linux's wired ports, from /sys/class/net: not the loopback, not
/// Wi-Fi (the images are wired only), not virtual.  Elsewhere None: the
/// screen says the ports can't be listed.
fn linux_ports() -> Option<Vec<Port>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let mut v = Vec::new();
    let rd = fs::read_dir("/sys/class/net").ok()?;
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    for n in names {
        let d = Path::new("/sys/class/net").join(&n);
        if n == "lo" || d.join("wireless").exists() || d.join("phy80211").exists() || !d.join("device").exists() {
            continue;
        }
        let carrier = fs::read_to_string(d.join("carrier")).ok().map(|s| s.trim() == "1");
        let has_address = Some(ipv4_on(&n));
        v.push(Port { name: n, carrier, has_address });
    }
    Some(v)
}

/// Whether the port has a route of its own in /proc/net/route (a DHCP
/// lease gives one).
fn ipv4_on(name: &str) -> bool {
    fs::read_to_string("/proc/net/route").map(|s| s.lines().skip(1).any(|l| l.split_whitespace().next() == Some(name))).unwrap_or(false)
}

/// A TCP connection to HOST:PORT within `ms`, the name looked up on a
/// thread of its own so a resolver that hangs can't hold the screen.
pub fn reachable(host: &str, port: u16, ms: u64) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let (tx, rx) = std::sync::mpsc::channel();
    let h = host.to_string();
    let looking = std::thread::Builder::new().spawn(move || {
        let addrs: Vec<_> = (h.as_str(), port).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
        let ok = addrs.iter().any(|a| TcpStream::connect_timeout(a, Duration::from_millis(ms.max(100))).is_ok());
        let _ = tx.send(ok);
    });
    // (No thread to be had: not known to answer.)
    looking.is_ok() && rx.recv_timeout(Duration::from_millis(ms.saturating_mul(2).max(500))).unwrap_or(false)
}

/// UID's home in a passwd file's TEXT (`name:pw:uid:gid:gecos:home:shell`),
/// when it is an absolute path.
pub fn home_of(text: &str, uid: u32) -> Option<String> {
    text.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() >= 7 && f[2].parse::<u32>().ok() == Some(uid) && f[5].starts_with('/')).then(|| f[5].to_string())
    })
}

/// Overwrites PATH with zeros to its length, then unlinks it
/// (holt-json.md, Secrets 6).  Only a regular file (lstat) is
/// overwritten: anything else in its place is only unlinked.
pub fn wipe_file(path: &Path) {
    // autorewritten
    if let Some(m) = fs::symlink_metadata(path).ok().filter(|m| m.is_file()) {
        if let Ok(mut f) = OpenOptions::new().write(true).open(path) {
            let zeros = [0u8; 4096];
            let mut left = m.len();
            while left > 0 {
                let n = left.min(zeros.len() as u64) as usize;
                if f.write_all(&zeros[..n]).is_err() {
                    break;
                }
                left -= n as u64;
            }
            let _ = f.sync_data();
        }
    }
    let _ = fs::remove_file(path);
}

/// A new file at PATH, 0600; an error if anything is there.
fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// A new directory at DIR, 0700 whatever our umask.
fn new_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// What is in DIR, as far as it can be read.
fn entries(dir: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(dir).into_iter().flatten().flatten()
}

/// The secret files a session writes (holt-json.md's open question 25):
/// the repository's password (typed, or from the recovery words), the
/// sftp login's key file, a rest-server's address with its login's
/// password (restlogin.rs), and each passphrase's `kN`.
pub const SECRET_NAMES: &[&str] = &["password", "recovery-password", "ssh-key", super::restlogin::FILE];

/// Whether NAME is one of a session's secret files: `SECRET_NAMES`, or
/// `k` and digits (review.rs's passphrase files).
pub fn is_secret_name(name: &str) -> bool {
    SECRET_NAMES.contains(&name) || name.strip_prefix('k').is_some_and(|d| !d.is_empty() && d.len() <= 6 && d.bytes().all(|b| b.is_ascii_digit()))
}

/// The secret files (`is_secret_name`) at the top of the session directory
/// DIR, by name: what a run that may reach the boot stage hands bko-holt
/// as `--wipe-secret`, so they are gone before the first chroot whatever
/// bko-rescue is doing then (holt-json.md's open question 25, review of
/// 2026-12-10).
pub fn secret_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = entries(dir).filter(|e| is_secret_name(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    out.sort();
    out
}

/// Every secret file (`is_secret_name`) at the top of the session
/// directory DIR wiped, as `wipe_file` does, once the boot stage's key
/// steps are done (`keys_done`, approved 2026-12-10 by the user): before
/// anything from the restored system runs as root here.  The other files
/// (the events being written, the layout, the LUKS2 headers) stay.  The
/// names wiped.
pub fn wipe_secrets(dir: &Path) -> Vec<String> {
    // autorewritten
    let mut gone = Vec::new();
    for e in entries(dir) {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_secret_name(&name) {
            wipe_file(&e.path());
            gone.push(name);
        }
    }
    gone.sort();
    gone
}

/// A directory of ours with no group or other bits, made 0700 if it
/// isn't there: a real directory (not a symlink), owned by `uid` when
/// given.
pub fn own_dir(dir: &Path, uid: Option<u32>) -> io::Result<()> {
    // autorewritten
    match new_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        made => made?,
    }
    let m = fs::symlink_metadata(dir)?;
    if !m.is_dir() {
        return Err(io::Error::other(format!("{} is not a directory", dir.display())));
    }
    let mode = m.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(io::Error::other(format!("{} can be read by others (mode {mode:o})", dir.display())));
    }
    if uid.is_some_and(|u| u != m.uid()) {
        return Err(io::Error::other(format!("{} isn't bko-rescue's own (owner {})", dir.display(), m.uid())));
    }
    Ok(())
}

/// The session's private directory: a new one under `base`, made here
/// with mode 0700 (never one that was there already), `base` itself
/// checked to be ours with no group or other bits.  Every file in it is
/// wiped and the directory removed when it drops: on Done, the shell's
/// exit, a caught signal or a panic's unwinding.
pub struct Session {
    pub dir: PathBuf,
    /// A detached load uses the files (its key files, the password, its
    /// events): Some(its pid, once known) keeps them while it runs, for a
    /// later bko-rescue to wipe once it is gone (rescue-tui.md, "Security":
    /// "Load outlives the UI").
    pub keep: Option<Option<u32>>,
}

impl Session {
    pub fn new(base: &Path) -> io::Result<Session> {
        // autorewritten
        own_dir(base, None)?;
        let pid = std::process::id();
        for i in 0..1000 {
            let d = base.join(format!("s-{pid}-{i}"));
            match new_dir(&d) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                made => made?,
            }
            let me = fs::symlink_metadata(&d)?.uid();
            let s = Session { dir: d, keep: None };
            // The base is ours too: made by us, or root's /run made it for
            // root, who we are.
            own_dir(base, Some(me))?;
            return Ok(s);
        }
        Err(io::Error::other("no free name for bko-rescue's directory"))
    }

    /// A path in the directory for a new file (not made).
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// A secret written to a new 0600 file `name` (no newline), the file
    /// wiped first if one of ours is there (a password typed again).
    pub fn secret_file(&self, name: &str, s: &Secret) -> io::Result<PathBuf> {
        let p = self.path(name);
        wipe_file(&p);
        s.write_file(&self.dir, name)
    }

    /// A file of strings, one a line, for `report-bug --strip-file`.
    pub fn strip_file(&self, lines: &[String]) -> io::Result<PathBuf> {
        self.write_new("strip", |f| {
            lines.iter().try_for_each(|l| {
                let one: String = l.chars().filter(|c| !c.is_control()).collect();
                f.write_all(one.as_bytes())?;
                f.write_all(b"\n")
            })
        })
    }

    /// BYTES in a new 0600 file `name`, one of ours there wiped first
    /// (an old stick's layout, copied off its read-only folder).
    pub fn bytes_file(&self, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        self.write_new(name, |f| f.write_all(bytes))
    }

    /// A new 0600 file `name`, one of ours there wiped first, for WRITE to
    /// fill; wiped when that fails.
    fn write_new(&self, name: &str, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<PathBuf> {
        let p = self.path(name);
        wipe_file(&p);
        let mut f = new_file(&p)?;
        write(&mut f).inspect_err(|_| wipe_file(&p))?;
        Ok(p)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let in_use = self.keep.is_some_and(|pid| pid.is_none_or(crate::term::ffi::exists));
        if !in_use {
            end_session(&self.dir);
        }
    }
}

/// A session's directory at its end: the host keys it added to
/// known_hosts taken out (hostkey.rs), then its files wiped.
pub fn end_session(dir: &Path) {
    super::hostkey::undo_all(dir);
    wipe_dir(dir);
}

/// Every file in a session's directory wiped, then the directory gone.
/// Of the directories in it, only the LUKS2 headers' (`h`,
/// layout::HEADERS_DIR) on the session's own file system has its files
/// wiped too; any other is only removed when empty.  So a mount point
/// left there (the stick's config partition at `mnt`, its umount
/// failed) stays as it is, every file on it untouched.
pub fn wipe_dir(dir: &Path) {
    wipe_in(dir, true);
}

fn wipe_in(dir: &Path, top: bool) {
    // autorewritten
    let dev = fs::symlink_metadata(dir).ok().map(|m| m.dev());
    for e in entries(dir) {
        let p = e.path();
        // symlink_metadata: a link is never followed.
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {
                if top && e.file_name() == super::layout::HEADERS_DIR && Some(m.dev()) == dev {
                    wipe_in(&p, false);
                } else {
                    let _ = fs::remove_dir(&p);
                }
            }
            _ => wipe_file(&p),
        }
    }
    let _ = fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The secrets go at keys_done; the session's other files stay.
    #[test]
    fn secrets_wiped_after_the_key_steps() {
        let d = scratch("secrets");
        let s = Session { dir: d.clone(), keep: Some(None) };
        for n in ["password", "recovery-password", "ssh-key", "repo-url", "k0", "k12"] {
            s.secret_file(n, &Secret::from_bytes(b"hunter2")).unwrap();
        }
        for n in ["events-1", "layout.json", "host-key", "keymap", "kx", "k"] {
            s.bytes_file(n, b"x").unwrap();
        }
        assert!(!is_secret_name("k") && !is_secret_name("kx") && !is_secret_name("k1234567") && is_secret_name("k3"));
        let gone = wipe_secrets(&d);
        assert_eq!(gone, ["k0", "k12", "password", "recovery-password", "repo-url", "ssh-key"]);
        let mut left: Vec<String> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["events-1", "host-key", "k", "keymap", "kx", "layout.json"]);
        assert!(wipe_secrets(&d).is_empty());
        drop(s);
        let _ = fs::remove_dir_all(&d);
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bko-rescue-sys-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
        d
    }

    #[test]
    fn a_session_is_new_private_and_wiped() {
        let base = scratch("session");
        let s = Session::new(&base).unwrap();
        let m = fs::metadata(&s.dir).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o700);
        let p = s.secret_file("password", &Secret::from_bytes(b"hunter2")).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"hunter2");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        // Typed again: the old one wiped, a new one made.
        let p2 = s.secret_file("password", &Secret::from_bytes(b"x")).unwrap();
        assert_eq!((p.clone(), fs::read(&p2).unwrap()), (p2, b"x".to_vec()));
        // A directory of its own (the LUKS2 headers', h): its files too,
        // and a link in it is removed, not followed.
        let h = s.path("h");
        fs::DirBuilder::new().mode(0o700).create(&h).unwrap();
        fs::write(h.join("luks2-header-a.img"), b"LUKS header").unwrap();
        let outside = base.join("outside");
        fs::write(&outside, b"not ours to wipe").unwrap();
        std::os::unix::fs::symlink(&outside, h.join("link")).unwrap();
        // Any other directory (`mnt`, the stick's config partition, its
        // umount failed): never gone into, so its files are left; an
        // empty one goes.
        let mnt = s.path("mnt");
        fs::create_dir_all(mnt.join("x")).unwrap();
        fs::write(mnt.join("x").join("system.json"), b"another machine's layout").unwrap();
        fs::write(mnt.join("system.json"), b"a layout").unwrap();
        fs::create_dir(s.path("empty")).unwrap();
        let dir = s.dir.clone();
        drop(s);
        assert_eq!(fs::read(mnt.join("system.json")).unwrap(), b"a layout", "a directory other than h/ is left as it is");
        assert_eq!(fs::read(mnt.join("x").join("system.json")).unwrap(), b"another machine's layout");
        assert!(!dir.join("h").exists() && !dir.join("empty").exists() && !dir.join("password").exists());
        fs::remove_dir_all(&mnt).unwrap();
        wipe_dir(&dir);
        assert!(!dir.exists(), "removed with every file");
        assert_eq!(fs::read(&outside).unwrap(), b"not ours to wipe", "a link's target is left as it is");
        // A base others can read is refused.
        fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Session::new(&base).is_err());
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn systemd_runs_load_with_kill_mode_mixed_and_the_small_environment() {
        let mut c = Cmd::new(Path::new("/usr/bin/bko-holt"), vec!["load".into(), "/run/bko-rescue/s-1-0/layout.json".into(), "--commit".into()]);
        c.env.push(("X".into(), "1".into()));
        let a: Vec<String> = systemd_run_args("bko-rescue-load-1-1", &c, Path::new("/run/bko-rescue/s-1-0/events-1"), Path::new("/run/bko-rescue/s-1-0/stderr-1"))
            .iter()
            .map(|x| x.to_string_lossy().to_string())
            .collect();
        let line = a.join(" ");
        for want in [
            "--unit=bko-rescue-load-1-1",
            "-p KillMode=mixed",
            "-p TimeoutStopSec=300",
            "-p LimitCORE=0",
            "-p StandardInput=null",
            "-p StandardOutput=file:/run/bko-rescue/s-1-0/events-1",
            "-p StandardError=file:/run/bko-rescue/s-1-0/stderr-1",
            "--setenv=LC_ALL=C",
            "--setenv=X=1",
            "-- /usr/bin/bko-holt load /run/bko-rescue/s-1-0/layout.json --commit",
        ] {
            assert!(line.contains(want), "{want}: {line}");
        }
        assert!(!line.contains("--collect"), "a failed unit stays, for its exit status");
        assert!(line.ends_with("--commit"), "load's own arguments last, as given");
    }

    /// A shell script to run at AT.  A child writes it: a test that forks
    /// meanwhile would hold it open for writing, and it couldn't be run.
    fn tool(at: &Path, body: &str) {
        let made = Command::new("/bin/sh").args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(at).arg(body).status().unwrap();
        assert!(made.success());
    }

    /// Fakes of systemd-run and systemctl, in shell; systemctl's
    /// questions, one a line.
    struct Unit {
        base: PathBuf,
        sys: RealSys,
    }

    const UNIT: &str = "bko-rescue-load-411-1";
    /// systemd-run gives no answer; it, or systemd, lost the other.
    const HANGS: &str = "exec sleep 30";
    const LOST: &str = "echo 'Failed to start transient service unit: Connection timed out' >&2; echo more >&2; exit 1";

    impl Unit {
        fn new(name: &str) -> Unit {
            let base = scratch(name);
            Unit { sys: RealSys::new(base.clone(), base.clone()), base }
        }

        /// start_unit with RUN and CTL as their bodies, the load having
        /// written WROTE; systemd-run gets 1 s, systemctl LIMIT_MS.
        fn start(&mut self, run: &str, ctl: &str, wrote: &str, limit_ms: u64) -> Result<(), NotStarted> {
            let (at, asked, events) = (self.base.join("systemctl"), self.base.join("asked"), self.base.join("events-1"));
            let _ = fs::remove_file(&asked);
            tool(&at, &format!("echo \"$@\" >> {}; {ctl}", asked.display()));
            fs::write(&events, wrote).unwrap();
            let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), run.into()]);
            c.timeout_ms = 1000;
            self.sys.start_unit(c, &at, UNIT, &events, Duration::from_millis(limit_ms))
        }

        fn asked(&self) -> Vec<String> {
            fs::read_to_string(self.base.join("asked")).unwrap_or_default().lines().map(str::to_string).collect()
        }
    }

    impl Drop for Unit {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    /// What `systemctl show` prints of the unit: not in the order asked.
    fn shown(job: &str, load: &str, active: &str) -> String {
        format!("printf 'Job={job}\\nLoadState={load}\\nActiveState={active}\\n'")
    }

    #[test]
    fn a_unit_systemd_started_without_saying_so_runs() {
        let mut u = Unit::new("unit-runs");
        assert_eq!(u.start("exit 0", "exit 1", "", 5000), Ok(()));
        assert!(u.asked().is_empty(), "systemd-run said so: no question");
        for run in [HANGS, LOST, "kill -9 $$"] {
            assert_eq!(u.start(run, &shown("", "loaded", "active"), "", 5000), Ok(()), "{run}");
            assert_eq!(u.asked(), [format!("show --property=LoadState,ActiveState,Job {UNIT}")], "{run}");
        }
        for state in ["activating", "reloading", "refreshing", "deactivating"] {
            assert_eq!(u.start(LOST, &shown("", "loaded", state), "", 5000), Ok(()), "{state}");
        }
        // Its start waits for its turn; then no answer; then it runs.
        let n = u.base.join("n");
        let turns = format!(
            "echo >> {n}; case $(wc -l < {n} | tr -d ' ') in 1) {};; 2) exit 1;; *) {};; esac",
            shown("1207", "loaded", "inactive"),
            shown("", "loaded", "active"),
            n = n.display()
        );
        assert_eq!(u.start(LOST, &turns, "", 20_000), Ok(()));
        assert_eq!(u.asked().len(), 3);
    }

    #[test]
    fn a_unit_that_isnt_there_or_failed_didnt_start() {
        let mut u = Unit::new("unit-no");
        let no = |why: &str| Err(NotStarted::No(format!("systemd-run: {why}")));
        let gone = shown("", "not-found", "inactive");
        assert_eq!(u.start(LOST, &gone, "", 5000), no("Failed to start transient service unit: Connection timed out"));
        assert_eq!(u.start("exit 1", &gone, "", 5000), no("it failed"));
        assert_eq!(u.start(HANGS, &gone, "", 5000), no("no answer in 1 s"));
        for state in ["failed", "inactive"] {
            assert_eq!(u.start("exit 1", &shown("", "loaded", state), "", 5000), no("it failed"), "{state}");
        }
        // One that ran, and ended before the question: what it wrote says
        // how, as any load's.
        for (load, state) in [("not-found", "inactive"), ("loaded", "failed")] {
            assert_eq!(u.start(LOST, &shown("", load, state), "{\"event\":\"start\"}\n", 5000), Ok(()), "{state}");
        }
        // systemd-run itself couldn't be run: nothing to ask about.
        let _ = fs::remove_file(u.base.join("asked"));
        let r = u.sys.start_unit(Cmd::new(&u.base.join("none"), Vec::new()), &u.base.join("systemctl"), UNIT, &u.base.join("events-1"), Duration::from_secs(5));
        assert!(matches!(&r, Err(NotStarted::No(why)) if why.starts_with("systemd-run: ")), "{r:?}");
        assert!(u.asked().is_empty());
    }

    #[test]
    fn a_unit_systemd_says_nothing_of_may_run() {
        let mut u = Unit::new("unit-unsure");
        let unsure = |why: &str| Err(NotStarted::Unsure { unit: UNIT.into(), why: why.into() });
        let queued = shown("1207", "loaded", "inactive");
        for ctl in ["exit 1", "echo Access denied", "exec sleep 30", queued.as_str()] {
            let t0 = Instant::now();
            assert_eq!(u.start(LOST, ctl, "", 500), unsure("Failed to start transient service unit: Connection timed out"), "{ctl}");
            assert!(t0.elapsed() < Duration::from_secs(20), "{ctl}: {:?}", t0.elapsed());
        }
        assert_eq!(u.start(HANGS, "exit 1", "", 500), unsure("no answer in 1 s"));
        // No systemctl at all.
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "exit 1".into()]);
        c.timeout_ms = 1000;
        let r = u.sys.start_unit(c, &u.base.join("none"), UNIT, &u.base.join("events-1"), Duration::from_millis(100));
        assert_eq!(r, unsure("it failed"));
    }

    /// A unit's pid is asked for once; with no answer in time it is the
    /// load's `start` that says it.
    #[test]
    fn a_units_pid_is_asked_for_a_bounded_time() {
        let mut u = Unit::new("unit-pid");
        for (ctl, secs, pid) in [("echo ExecMainPID=4711", 20, Some(4711)), ("echo ExecMainPID=0", 20, None), ("exit 1", 20, None), ("exec sleep 30", 1, None)] {
            assert_eq!(u.start("exit 0", ctl, "", 5000), Ok(()));
            let t0 = Instant::now();
            assert_eq!(u.sys.unit_pid(&u.base.join("systemctl"), UNIT, Duration::from_secs(secs)), pid, "{ctl}");
            assert!(t0.elapsed() < Duration::from_secs(20), "{ctl}: {:?}", t0.elapsed());
            assert_eq!(u.asked(), [format!("show --property=ExecMainPID {UNIT}")], "{ctl}");
        }
    }

    #[test]
    fn a_followed_load_gone_before_its_start_is_seen_by_its_unit() {
        let mut u = Unit::new("unit-followed");
        let at = |name: &str| u.base.join(name);
        let (ctl, asked, ev, er) = (at("systemctl"), at("asked"), at("events-1"), at("stderr-1"));
        for f in [&ev, &er] {
            fs::write(f, "").unwrap();
        }
        // How it ended, as far as is known, and whether systemd was asked.
        let ended = |followed: bool, says: &str, pid: Option<u32>| {
            let _ = fs::remove_file(&asked);
            tool(&ctl, &format!("echo \"$@\" >> {}; {says}", asked.display()));
            let ev = Events::open(&ev, &er).unwrap();
            let mut l = OtherLoad { ev, unit: Some((ctl.clone(), UNIT.to_string())), followed, pid: None, status: None, asked: None };
            (l.ended(pid), asked.exists())
        };
        let failed = "printf 'ActiveState=failed\\nExecMainCode=1\\nExecMainStatus=2\\n'";
        let runs = shown("", "loaded", "active");
        let here = std::process::id();
        let mut child = Command::new("/bin/sh").args(["-c", "exit 0"]).spawn().unwrap();
        let gone = child.id();
        child.wait().unwrap();
        assert_eq!(ended(true, failed, None), (Some(Some(2)), true));
        assert_eq!(ended(true, &shown("", "not-found", "inactive"), None), (Some(None), true));
        assert_eq!(ended(true, &runs, None), (None, true));
        // Its pid tells, once it said that.
        assert_eq!(ended(true, failed, Some(here)), (None, false));
        assert_eq!(ended(true, &runs, Some(gone)), (Some(None), false));
        // One we started: always its unit, which has its exit status.
        assert_eq!(ended(false, failed, Some(here)), (Some(Some(2)), true));
        // An older bko-rescue's names no unit: only its pid tells.
        let mut l = u.sys.attach(None, &ev, &er, None).unwrap();
        assert_eq!((l.ended(None), l.ended(Some(here)), l.ended(Some(gone))), (None, None, Some(None)));
    }

    #[test]
    fn a_units_name_in_run_json_is_one_of_ours() {
        assert!(is_unit_name(&unit_name(7)) && is_unit_name(UNIT));
        for x in ["", "bko-rescue-load-", "bko-rescue-load-411", "bko-rescue-load-411-", "bko-rescue-load--1", "bko-rescue-load-411-1-2", "bko-rescue-load-411-1.service", "ssh.service", "--host=nas.local"] {
            assert!(!is_unit_name(x), "{x:?}");
        }
    }

    #[test]
    #[cfg_attr(target_os = "haiku", ignore = "Haiku's ps has no -o: no session id to read")]
    fn a_dry_runs_load_is_a_child_in_a_session_of_its_own() {
        let base = scratch("load");
        let mut sys = RealSys::new(base.clone(), base.clone());
        // Its session id is its own pid.  Linux: /proc/self/stat's field
        // 6.  FreeBSD, NetBSD and illumos: ps's `sid` (no /proc/self/stat;
        // FreeBSD mounts no /proc).  OpenBSD and DragonFly: ps's `sess`
        // (their keyword.c: p_sid, and kinfo_proc's sid; neither has a
        // `sid` keyword; NetBSD's `sess` is a pointer).  macOS (development
        // only), whose ps gives no session id (sess= is 0): its process
        // group, and ps's "s" (session leader) flag, which setpgid alone
        // would not give.  One -o per column: FreeBSD's ps takes all after
        // the first `=` as that column's header.
        let leader = cfg!(target_os = "macos");
        let script = if leader {
            "set -- $(ps -o pgid= -o stat= -p $$); echo \"{\\\"sid\\\":$1,\\\"pid\\\":$$,\\\"stat\\\":\\\"$2\\\"}\"; echo oops >&2; exit 3"
        } else if cfg!(target_os = "linux") {
            "read -r st < /proc/self/stat; set -- ${st##*) }; echo \"{\\\"sid\\\":$4,\\\"pid\\\":$$}\"; echo oops >&2; exit 3"
        } else if cfg!(any(target_os = "openbsd", target_os = "dragonfly")) {
            "set -- $(ps -o sess= -p $$); echo \"{\\\"sid\\\":$1,\\\"pid\\\":$$}\"; echo oops >&2; exit 3"
        } else {
            "set -- $(ps -o sid= -p $$); echo \"{\\\"sid\\\":$1,\\\"pid\\\":$$}\"; echo oops >&2; exit 3"
        };
        let c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()]);
        let (ev, er) = (base.join("events-1"), base.join("stderr-1"));
        let mut j = sys.start_load(c, How::Child, &ev, &er).unwrap();
        assert!(!j.detached());
        let mut buf = Vec::new();
        let code = loop {
            j.read(&mut buf, 1 << 20);
            if let Some(c) = j.ended(None) {
                j.read(&mut buf, 1 << 20);
                break c;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(code, Some(3));
        let line = String::from_utf8_lossy(&buf).to_string();
        let v = crate::json::parse(line.trim()).unwrap();
        assert_eq!(v.get_u64("sid"), v.get_u64("pid"), "{line}");
        assert_eq!(j.pid().map(u64::from), v.get_u64("pid"), "known from the start, not from its events");
        assert!(!leader || v.get_str("stat").is_some_and(|s| s.contains('s')), "a session leader: {line}");
        assert_eq!(j.stderr(), b"oops\n");
        assert_eq!(fs::metadata(&ev).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(sys.start_load(Cmd::new(Path::new("/bin/true"), Vec::new()), How::Child, &ev, &er).is_err(), "never a file that was there");
        drop(j);
        let _ = fs::remove_dir_all(&base);
    }

    /// A rest-server's login (restlogin.rs): the address, password and all,
    /// in the program's environment, not in its arguments, and the password
    /// in nothing it says; without its file the program isn't started.
    #[test]
    fn a_login_is_given_in_the_environment_and_taken_out_of_what_is_said() {
        let base = scratch("login");
        let mut sys = RealSys::new(base.clone(), base.clone());
        let file = base.join("repo-url");
        fs::write(&file, "rest:http://m:p%40ss@nas:8000/x").unwrap();
        let mut run = || {
            let script = "printf %s \"$RUSTIC_REPOSITORY\"; echo \"p@ss refused at $RUSTIC_REPOSITORY\" >&2; exit 1";
            let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()]);
            c.repo_file = Some(file.clone());
            assert!(!c.line().contains("ss@nas") && c.env.is_empty());
            let mut j = sys.start(c);
            loop {
                if let Some(o) = j.poll() {
                    break o;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let o = run();
        assert_eq!(o.stdout, b"rest:http://m:p%40ss@nas:8000/x");
        assert_eq!(o.stderr_text(), "REDACTED refused at rest:http://m:REDACTED@nas:8000/x\n");
        fs::remove_file(&file).unwrap();
        assert!(run().not_started.is_some_and(|w| w.contains("the server's login")));
        let _ = fs::remove_dir_all(&base);
    }

    /// A followed load that was killed before its `start` is seen to have
    /// ended, by the pid run.json said.
    #[test]
    fn a_followed_load_is_known_by_its_recorded_pid() {
        let base = scratch("attach");
        let (ev, er) = (base.join("events-1"), base.join("stderr-1"));
        fs::write(&ev, b"").unwrap();
        let mut c = Command::new("/bin/sh").args(["-c", "sleep 30"]).spawn().unwrap();
        let mut j = RealSys::new(base.clone(), base.clone()).attach(Some(c.id()), &ev, &er, None).unwrap();
        assert_eq!((j.pid(), j.ended(None)), (Some(c.id()), None));
        let _ = c.kill();
        let _ = c.wait();
        assert_eq!(j.ended(None), Some(None));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_units_main_pid() {
        assert_eq!(main_pid("ExecMainPID=4711\n"), Some(4711));
        for x in ["ExecMainPID=0\n", "ExecMainPID=\n", "", "Failed to connect to bus\n"] {
            assert_eq!(main_pid(x), None, "{x:?}");
        }
    }

    /// A child that doesn't end (as one in uninterruptible sleep, which
    /// SIGKILL can't end) is waited for KILL_WAIT at most, never for good.
    #[test]
    fn reap_waits_a_bounded_time() {
        let mut c = Command::new("/bin/sh").args(["-c", "sleep 30"]).spawn().unwrap();
        let t0 = Instant::now();
        assert!(reap(&mut c, Duration::from_millis(200)).is_none());
        let took = t0.elapsed();
        assert!(took >= Duration::from_millis(200) && took < Duration::from_secs(5), "{took:?}");
        let _ = c.kill();
        assert!(reap(&mut c, Duration::from_secs(5)).is_some_and(|st| st.signal().is_some()));
        assert!(KILL_WAIT <= Duration::from_secs(10));
    }

    /// Each job and a dry run's load get an ssh state directory of their
    /// own in the session's, gone once they end; each master's socket in
    /// one, a nested bko-holt run's too, gets `ssh -S SOCKET -O exit`.
    #[test]
    fn a_jobs_ssh_masters_are_ended() {
        let base = scratch("ssh");
        let mut sys = RealSys::new(base.clone(), base.clone());
        let script = "test -d \"$XDG_STATE_HOME\" && printf %s \"$XDG_STATE_HOME\"";
        let mut j = sys.start(Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()]));
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let d = PathBuf::from(String::from_utf8_lossy(&o.stdout).to_string());
        assert!(d.starts_with(&base) && d != base, "{d:?}");
        assert!(!d.exists(), "{d:?}");
        // Killed at its time out: gone too.
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "printf %s \"$XDG_STATE_HOME\"; exec sleep 30".into()]);
        c.timeout_ms = 200;
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(o.timed_out);
        let d = PathBuf::from(String::from_utf8_lossy(&o.stdout).to_string());
        assert!(d.starts_with(&base) && !d.exists(), "{d:?}");
        // A dry run's load.
        let c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()]);
        let (ev, er) = (base.join("events-1"), base.join("stderr-1"));
        let mut l = sys.start_load(c, How::Child, &ev, &er).unwrap();
        let mut buf = Vec::new();
        while l.ended(None).is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
        l.read(&mut buf, 1 << 20);
        let d = PathBuf::from(String::from_utf8_lossy(&buf).to_string());
        assert!(d.starts_with(&base) && !d.exists(), "{d:?}");
        drop(l);
        let _ = fs::remove_dir_all(&base);
        // The sockets, in a short directory (a socket's path must fit).
        let d = PathBuf::from(format!("/tmp/bkor-sm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let sock = |p: PathBuf| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::os::unix::net::UnixListener::bind(&p).unwrap()
        };
        let _a = sock(d.join(".ssh-connectionAb12Cd/master"));
        let _b = sock(d.join("h9.0/.ssh-connectionEf34Gh/master"));
        fs::create_dir_all(d.join(".ssh-connectionX")).unwrap();
        fs::write(d.join(".ssh-connectionX/master"), "").unwrap();
        let found = ssh_master_sockets(&d);
        assert_eq!(found, [d.join(".ssh-connectionAb12Cd/master"), d.join("h9.0/.ssh-connectionEf34Gh/master")]);
        let said = d.join("said");
        let ssh = d.join("ssh");
        fs::write(&ssh, format!("#!/bin/sh\necho \"$@\" >> {}\n", said.display())).unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
        end_ssh_masters(&d, &ssh);
        let want: Vec<String> = found.iter().map(|s| format!("-S {} -O exit bko-master", s.display())).collect();
        assert_eq!(fs::read_to_string(&said).unwrap().lines().collect::<Vec<_>>(), want);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_variable_that_isnt_utf8_is_left_out() {
        use std::os::unix::ffi::OsStringExt as _;
        let o = |b: &[u8]| OsString::from_vec(b.to_vec());
        let vars = [
            (o(b"PWD"), o(b"/mnt/B\xfcro")),
            (o(b"FAKE_BKO_X\xfc"), o(b"1")),
            (o(b"FAKE_BKO_ODD"), o(b"\xfc")),
            (o(b"HOME"), o(b"/root")),
            (o(b"FAKE_BKO_HOLT_LOG"), o(b"/x")),
        ];
        let got: Vec<_> = passed_on(vars.into_iter()).collect();
        assert_eq!(got, [("FAKE_BKO_HOLT_LOG".to_string(), "/x".to_string())]);
    }

    #[test]
    fn a_job_runs_with_the_small_environment_and_its_output_capped() {
        let base = scratch("job");
        let mut sys = RealSys::new(base.clone(), base.clone());
        std::env::set_var("BKO_RESCUE_TEST_SECRET", "leak");
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "env; echo oops >&2; exit 3".into()]);
        c.env.push(("BKO_HOLT_NO_COMMIT".into(), "1".into()));
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert_eq!(o.code, Some(3));
        assert!(out.contains("BKO_HOLT_NO_COMMIT=1") && out.contains("LC_ALL=C"), "{out}");
        assert!(!out.contains("BKO_RESCUE_TEST_SECRET"), "never our own environment: {out}");
        assert_eq!(o.stderr_text(), "oops\n");
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "yes | head -c 100000".into()]);
        c.stdout_max = 1000;
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(o.too_big && o.stdout.is_empty());
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "cat".into()]);
        c.stdin = Some(Secret::from_bytes(b"words on a pipe"));
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(o.stdout, b"words on a pipe");
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), "sleep 30".into()]);
        c.timeout_ms = 100;
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(o.timed_out && o.code.is_none());
        // What it started goes with it: its whole process group.
        let pidfile = base.join("bg.pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pidfile.display());
        let mut c = Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()]);
        c.timeout_ms = 1000;
        let mut j = sys.start(c);
        let o = loop {
            if let Some(o) = j.poll() {
                break o;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(o.timed_out);
        let pid: u32 = fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        fs::remove_file(&pidfile).unwrap();
        // Killed: gone once reaped, a zombie (`Z`) until then.
        let zombie = || fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| st.rsplit_once(')').is_some_and(|(_, r)| r.trim_start().starts_with('Z')));
        let gone = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            !crate::term::ffi::exists(pid) || zombie()
        });
        assert!(gone, "the background sleep {pid} outlived its job");
        assert_eq!(fs::read_dir(&base).unwrap().count(), 0, "every output file gone");
        let _ = fs::remove_dir_all(&base);
    }
}
