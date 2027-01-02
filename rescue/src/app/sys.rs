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

use crate::secret::{wipe, Secret};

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
        let (mut stderr, _) = read_capped(&self.files.err, 64 * 1024, true);
        if let Some(a) = &self.address {
            let scrubbed = a.scrub(&stderr);
            wipe(&mut stderr);
            stderr = scrubbed;
        }
        self.files.wipe();
        self.done = Some(Output { code, stdout: if too_big { Vec::new() } else { stdout }, stderr, too_big, timed_out: self.timed_out, not_started: None });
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
    // Room for all of it: growing would leave copies behind, with what a
    // caller wipes (`RealJob::finish`).
    let mut b = Vec::with_capacity(len.min(max) + 2);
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
        // autorewritten
        let made = |p: &Path| new_file(p).map_err(|e| format!("{}: {e}", p.display()));
        let out = made(events)?;
        let err = made(stderr).inspect_err(|_| wipe_file(events))?;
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
        // autoreviewed: original kept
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
        && fs::metadata(scratch).is_ok_and(|m| m.uid() == 0)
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

/// `systemctl show`'s PROPS of UNIT, as it prints them (CTL: systemctl).
fn unit_show(ctl: &Path, unit: &str, props: &str) -> Option<String> {
    // autoreviewed: original kept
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

/// NAME's value in TEXT, what `systemctl show` printed: `NAME=value` lines,
/// in an order of its own.
fn property<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
}

/// The pid in `systemctl show --property=ExecMainPID`'s TEXT (MainPID is 0
/// once the process ended); none for 0, a unit systemd doesn't know.
fn main_pid(text: &str) -> Option<u32> {
    text.trim().strip_prefix("ExecMainPID=")?.parse().ok().filter(|p| *p > 0)
}

/// Whether systemd started the unit that `systemctl show` says this TEXT
/// of.  None: it doesn't say, or the unit's start still waits (its job).
pub fn unit_started(text: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(text);
    match (property(&text, "LoadState")?, property(&text, "ActiveState")?) {
        (_, "active" | "activating" | "reloading" | "refreshing" | "deactivating") => Some(true),
        (_, "failed") | ("not-found", _) => Some(false),
        (_, "inactive") if matches!(property(&text, "Job"), None | Some("" | "0")) => Some(false),
        _ => None,
    }
}

/// `systemd-run`'s arguments for a detached load (holt-json.md, "Stop"):
/// SIGTERM to load alone on a stop or a shutdown (`KillMode=mixed`), five
/// minutes for it to end, no core, its output to the files, and exactly
/// the small environment.
pub fn systemd_run_args(unit: &str, c: &Cmd, events: &Path, stderr: &Path) -> Vec<OsString> {
    // autorewritten
    // Not `--collect`: a unit that failed stays loaded, so its exit
    // status can be read when the events have no `end`.
    let mut v: Vec<OsString> = vec!["--quiet".into(), "--no-ask-password".into(), format!("--unit={unit}").into()];
    let mut out = OsString::from("StandardOutput=file:");
    out.push(events);
    let mut err = OsString::from("StandardError=file:");
    err.push(stderr);
    for p in ["KillMode=mixed".into(), "TimeoutStopSec=300".into(), "LimitCORE=0".into(), "StandardInput=null".into(), out, err] {
        v.extend(["-p".into(), p]);
    }
    v.extend(small_env(&c.env).iter().map(|(k, val)| format!("--setenv={k}={val}").into()));
    v.extend(["--".into(), c.prog.clone().into()]);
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
        // autoreviewed: original kept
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
    /// None once it has ended: `status` says how, then.
    child: Option<Child>,
    pid: u32,
    status: Option<Option<i32>>,
    detached: bool,
    /// A dry run's ssh state (`SshState`), ended when it is reaped; a
    /// detached load's none (it outlives us: bko-holt ends its own).
    ssh: SshState,
}

impl ChildLoad {
    /// It has ended, as ST says when that is known.
    fn finish(&mut self, st: Option<std::process::ExitStatus>) {
        self.child = None;
        self.status = Some(st.and_then(|s| s.code()));
        self.ssh.end();
    }
}

impl Running for ChildLoad {
    fn read(&mut self, buf: &mut Vec<u8>, max: usize) -> bool {
        self.ev.read(buf, max)
    }
    fn ended(&mut self, _pid: Option<u32>) -> Option<Option<i32>> {
        if let Some(c) = self.child.as_mut() {
            match c.try_wait() {
                Ok(None) => {}
                Ok(st) => self.finish(st),
                Err(_) => self.finish(None),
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
        // autorewritten
        if let Some(mut c) = self.child.take() {
            // setsid made it its group's leader: the group goes.  Under
            // --json bko-holt puts each command in a group of its own (J7),
            // so what it started is left to end by itself: a dry run's are
            // read-only probes, and its read-only archiver (open question
            // 5) runs in load's group, so it goes too.
            crate::term::ffi::kill_group(self.pid, crate::term::ffi::SIGKILL);
            let _ = c.kill();
            self.finish(c.wait().ok());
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

impl OtherLoad {
    /// The unit's state, at most every 2 s: Some(exit status) once it
    /// is inactive or failed.
    fn unit_ended(&mut self) -> Option<Option<i32>> {
        // autorewritten
        let (ctl, unit) = self.unit.as_ref()?;
        if self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        self.asked = Some(Instant::now());
        let text = unit_show(ctl, unit, "--property=ActiveState,ExecMainCode,ExecMainStatus")?;
        let get = |name: &str| property(&text, name).map(str::trim);
        if !matches!(get("ActiveState"), Some("inactive" | "failed")) {
            return None;
        }
        // ExecMainCode 1 is CLD_EXITED: the status is an exit code.
        Some(if get("ExecMainCode") == Some("1") { get("ExecMainStatus").and_then(|x| x.parse().ok()) } else { None })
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
        let exists = |p: &str| Path::new(p).exists();
        let (sh, args) = match bash_at(exists).filter(|(bash, _)| runs(bash)) {
            Some((bash, rc)) => (bash, vec!["--rcfile", rc, "-i"]),
            None => (sh_at(exists), vec!["-i"]),
        };
        let _ = io::stdout().write_all(b"A shell.  Type exit to go back to bko-rescue.\n");
        let _ = io::stdout().flush();
        let _ = Command::new(sh).args(args).status();
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        let (b, over) = read_capped(path, max, false);
        (!over && fs::metadata(path).is_ok()).then_some(b)
    }

    fn read_tail(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
        fs::metadata(path).is_ok_and(|m| m.is_file()).then(|| read_capped(path, max, true).0)
    }

    fn which(&self, name: &str) -> Option<PathBuf> {
        which(name)
    }

    fn ports(&self) -> Option<Vec<Port>> {
        linux_ports()
    }

    fn reachable(&mut self, host: &str, port: u16, ms: u64) -> bool {
        // The pty tests' servers are fakes with no network behind them.
        assume_reachable() || reachable(host, port, ms)
    }

    fn run_base(&self) -> PathBuf {
        self.base.clone()
    }

    fn known_hosts(&self) -> Option<PathBuf> {
        // autorewritten
        // The pty tests' fakes: never the developer's own file.
        if assume_reachable() {
            return None;
        }
        // Our uid: the session's directory is ours, made by us.
        let uid = fs::symlink_metadata(&self.scratch).ok()?.uid();
        let passwd = fs::read("/etc/passwd").ok().filter(|b| b.len() <= 4 << 20);
        let home = passwd.and_then(|b| home_of(&String::from_utf8_lossy(&b), uid));
        let home = home.or_else(|| std::env::var("HOME").ok().filter(|h| h.starts_with('/')))?;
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
        fs::canonicalize(path).ok()
    }

    fn room(&self, dir: &Path) -> Option<(u64, u64)> {
        crate::term::ffi::free_room(dir).ok()
    }
}

/// Whether the pty tests run us (`ASSUME_REACHABLE`).
fn assume_reachable() -> bool {
    std::env::var_os(ASSUME_REACHABLE).is_some_and(|v| v == "1")
}

/// `name` on PATH (or the default PATH), as an absolute path; a name
/// with a `/` is taken as it is, made absolute.
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = Path::new(name);
        let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().ok()?.join(p) };
        return is_exe(&abs).then_some(abs);
    }
    our_path().split(':').filter(|d| d.starts_with('/')).map(|d| Path::new(d).join(name)).find(|p| is_exe(p))
}

fn is_exe(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Linux's wired ports, from /sys/class/net: not the loopback, not
/// Wi-Fi (the images are wired only), not virtual.  Elsewhere None: the
/// screen says the ports can't be listed.
fn linux_ports() -> Option<Vec<Port>> {
    // autorewritten
    if !cfg!(target_os = "linux") {
        return None;
    }
    let net = Path::new("/sys/class/net");
    let mut names: Vec<String> = fs::read_dir(net).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    let mut v = Vec::new();
    for n in names {
        let d = net.join(&n);
        if n == "lo" || d.join("wireless").exists() || d.join("phy80211").exists() || !d.join("device").exists() {
            continue;
        }
        let carrier = fs::read_to_string(d.join("carrier")).ok().map(|s| s.trim() == "1");
        let has_address = Some(has_route(&n));
        v.push(Port { name: n, carrier, has_address });
    }
    Some(v)
}

/// Whether the port has a route of its own in /proc/net/route (a DHCP
/// lease gives one).
fn has_route(name: &str) -> bool {
    fs::read_to_string("/proc/net/route").is_ok_and(|s| s.lines().skip(1).any(|l| l.split_whitespace().next() == Some(name)))
}

/// A TCP connection to HOST:PORT within `ms`, the name looked up on a
/// thread of its own so a resolver that hangs can't hold the screen.
pub fn reachable(host: &str, port: u16, ms: u64) -> bool {
    // autoreviewed: original kept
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

/// The shell key's bash, and BackOtter's start-up file for it (TAB completion,
/// the `menu` alias), where the image has both: Linux and the four BSDs.  The
/// file is the switch: illumos has a bash, but no such file, and keeps its sh.
fn bash_at(exists: impl Fn(&str) -> bool) -> Option<(&'static str, &'static str)> {
    let bash = ["/bin/bash", "/usr/bin/bash", "/usr/local/bin/bash", "/usr/pkg/bin/bash"].into_iter().find(|p| exists(p))?;
    let rc = ["/usr/lib/backotter/bashrc", "/usr/local/lib/backotter/bashrc"].into_iter().find(|p| exists(p))?;
    Some((bash, rc))
}

/// The shell key's sh, where there is no such bash or it doesn't run.
fn sh_at(exists: impl Fn(&str) -> bool) -> &'static str {
    ["/bin/sh", "/system/bin/sh"].into_iter().find(|p| exists(p)).unwrap_or("/bin/sh")
}

/// Whether BASH runs at all: one short of a library starts, and ends at once.
fn runs(bash: &str) -> bool {
    Command::new(bash).args(["-c", ":"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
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
    use crate::term::ffi::{exists, free_room, new_session, SIGKILL, SIGTERM};
    use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    // What the tests share.

    /// A new 0700 directory for one test, removed with all in it at the
    /// end, also when the test fails.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            Scratch::under(&std::env::temp_dir())
        }

        /// One with a short name, for sockets: a socket's path must fit in
        /// 108 bytes, and macOS's own temp directory is a long one.
        fn short() -> Scratch {
            Scratch::under(Path::new("/tmp"))
        }

        /// A name that is there is never taken, so other tests, users and
        /// left-over directories are never in the way.
        fn under(top: &Path) -> Scratch {
            // autorewritten
            for n in 0.. {
                let dir = top.join(format!("bkor-sys-{}-{n}", std::process::id()));
                match fs::DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => return Scratch(dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => panic!("{}: {e}", dir.display()),
                }
            }
            unreachable!()
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        /// A file with TEXT in it.
        fn file(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let p = self.path(name);
            fs::write(&p, text).unwrap();
            p
        }

        fn sys(&self) -> RealSys {
            RealSys::new(self.0.clone(), self.0.clone())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The names in DIR, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn text(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    fn sh(script: &str) -> Cmd {
        Cmd::new(Path::new("/bin/sh"), vec!["-c".into(), script.into()])
    }

    /// The system's words for a file that isn't there.
    fn not_there() -> String {
        fs::read("/none/there").unwrap_err().to_string()
    }

    /// Waits until IT holds, in the time a loaded machine may need.
    #[track_caller]
    fn until(what: &str, mut it: impl FnMut() -> bool) {
        let t0 = Instant::now();
        while !it() {
            assert!(t0.elapsed() < Duration::from_secs(50), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for the end of PID, which sleeps far longer than `until` waits:
    /// it is gone, or on Linux a zombie (`Z`) that init has yet to reap.
    #[track_caller]
    fn until_gone(pid: u32, whose: &str) {
        let zombie = || fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| st.rsplit_once(')').is_some_and(|(_, r)| r.starts_with(" Z")));
        until(&format!("{whose}: the end of its sleep {pid}"), || !exists(pid) || zombie());
    }

    /// Waits for a load's end: its exit status.
    #[track_caller]
    fn end_of(l: &mut dyn Running) -> Option<i32> {
        until("the load's end", || l.ended(None).is_some());
        l.ended(None).expect("it says so again")
    }

    /// The pid a script wrote in FILE, a whole line.
    #[track_caller]
    fn pid_in(file: &Path) -> u32 {
        let said = || fs::read_to_string(file).unwrap_or_default();
        until("a pid from the script", || said().ends_with('\n'));
        said().trim().parse().unwrap()
    }

    /// A child that sleeps, killed and reaped at the test's end.
    struct Sleeper(Child);

    impl Sleeper {
        fn new() -> Sleeper {
            Sleeper(Command::new("/bin/sh").args(["-c", "exec sleep 300"]).spawn().unwrap())
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }

        /// The pid of one that has ended and been reaped.
        fn gone() -> u32 {
            Sleeper::new().pid()
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A shell script to run, made at AT.  A child writes it: a test that forks
    /// meanwhile would hold it open for writing, and it couldn't be run.
    fn tool(at: &Path, body: &str) {
        let mut sh = Command::new("/bin/sh");
        sh.args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(at).arg(body);
        assert!(sh.env("PATH", "/usr/bin:/bin").status().unwrap().success());
    }

    /// Set in the process that `alone` starts, and there alone: its directory.
    const ALONE: &str = "BKO_RESCUE_SYS_TEST";

    /// For a TEST that changes its environment or its umask, or reads its
    /// standard input: in this process they are every test's.  So it is run
    /// again in a new one, for each of BEFORE: what a shell does there first.
    /// There, Ok(a directory for it); here, once it passed, Err(what it said).
    /// It has INPUT, no terminal, and no variable but PATH and ALONE.
    fn alone<T: Fn()>(_test: T, before: &[impl AsRef<str>], input: &str) -> Result<PathBuf, String> {
        // autorewritten
        if let Some(dir) = std::env::var_os(ALONE) {
            return Ok(dir.into());
        }
        let (_crate, name) = std::any::type_name::<T>().split_once("::").unwrap();
        let mut all = String::new();
        for first in before {
            let t = Scratch::short();
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", &format!("{}\nexec \"$@\"", first.as_ref()), "sh"]).arg(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]);
            cmd.current_dir(&t.0).env_clear().env("PATH", "/usr/bin:/bin").env(ALONE, &t.0);
            new_session(&mut cmd);
            let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            // (One that failed already doesn't read it.)
            let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
            let o = child.wait_with_output().unwrap();
            let said = text(&o.stdout);
            assert!(o.status.success() && said.contains("1 passed"), "after {:?}: {said}\n{}", first.as_ref(), text(&o.stderr));
            all += &said;
        }
        Err(all)
    }

    /// A file held open: what it holds is seen after its name is gone.
    struct Seen(File);

    impl Seen {
        fn new(path: &Path) -> Seen {
            Seen(File::open(path).unwrap())
        }

        fn zeros(mut self, len: usize) -> bool {
            let mut b = Vec::new();
            self.0.read_to_end(&mut b).unwrap();
            b == vec![0; len]
        }
    }

    // The interface.

    #[test]
    fn a_command_starts_with_its_limits_and_shows_as_given() {
        let c = Cmd::new(Path::new("/bin/x"), vec!["a b".into(), OsString::from_vec(b"\xff".to_vec())]);
        assert_eq!(c.line(), "/bin/x a b \u{fffd}");
        assert_eq!((c.stdout_max, c.timeout_ms), (65_536, 120_000));
        assert!(c.env.is_empty() && c.repo_file.is_none() && c.stdin.is_none() && c.unit.is_none());
    }

    #[test]
    fn a_reason_alone_means_not_started() {
        assert_eq!(NotStarted::from("why"), NotStarted::No("why".into()));
        assert_eq!(NotStarted::from("why".to_string()), NotStarted::No("why".into()));
        let o = Output::failed_to_start("why".into());
        assert_eq!(o, Output { code: None, stdout: vec![], stderr: vec![], too_big: false, timed_out: false, not_started: Some("why".into()) });
        assert_eq!(Output { stderr: b"a\xff\n".to_vec(), ..o }.stderr_text(), "a\u{fffd}\n");
    }

    /// What `Sys` itself answers, for a system that has no answer of its own;
    /// and the paths that key-access and bko-holt know too.
    #[test]
    fn a_system_that_cant_tell_names_nothing() {
        // autorewritten
        struct Bare;
        macro_rules! not_asked {
            ($($name:ident($($arg:tt)*) $(-> $out:ty)?;)*) => { $(fn $name($($arg)*) $(-> $out)? { unreachable!() })* };
        }
        impl Sys for Bare {
            not_asked! {
                start(&mut self, _: Cmd) -> Box<dyn Job>;
                start_load(&mut self, _: Cmd, _: How, _: &Path, _: &Path) -> Result<Box<dyn Running>, NotStarted>;
                attach(&mut self, _: Option<u32>, _: &Path, _: &Path, _: Option<&str>) -> Result<Box<dyn Running>, String>;
                alive(&self, _: u32) -> bool;
                proc_start(&self, _: u32) -> Option<String>;
                exists(&self, _: &Path) -> bool;
                shell(&mut self);
                now(&self) -> i64;
                read(&self, _: &Path, _: usize) -> Option<Vec<u8>>;
                read_tail(&self, _: &Path, _: usize) -> Option<Vec<u8>>;
                which(&self, _: &str) -> Option<PathBuf>;
                ports(&self) -> Option<Vec<Port>>;
                reachable(&mut self, _: &str, _: u16, _: u64) -> bool;
                run_base(&self) -> PathBuf;
                sleep_ms(&mut self, _: u64);
                room(&self, _: &Path) -> Option<(u64, u64)>;
            }
        }
        let root = Path::new("/");
        assert_eq!((Bare.new_unit(), Bare.real_path(root), Bare.known_hosts()), (None, None, None));
        assert!(Bare.partitions().is_empty() && Bare.fat_id(root).is_none());
        assert_eq!(Bare.pending_base(), Path::new("/run/backotter/pending"));
        assert_eq!(RAM_COPY_SOURCE, "/run/backotter/config/source.json");
    }

    // Jobs.

    #[test]
    fn a_program_gets_the_small_environment_and_nothing_else_of_ours() {
        // autorewritten
        let paths = [("/usr/bin:/bin", "PATH=/usr/bin:/bin"), (DEFAULT_PATH, "unset PATH"), (DEFAULT_PATH, "PATH="), (DEFAULT_PATH, "PATH=$(printf '/bin:/B\\374')")];
        let before = paths.map(|(want, path)| format!("export FAKE_BKO_PATH={want} LC_ALL=xx; {path}"));
        let Ok(dir) = alone(a_program_gets_the_small_environment_and_nothing_else_of_ours, &before, "") else { return };
        let path = std::env::var("FAKE_BKO_PATH").unwrap();
        let own = |k: &str, v: &str| (k.to_string(), v.to_string());
        let extra = own("BKO_HOLT_NO_COMMIT", "1");
        let small = [own("PATH", &path), own("LC_ALL", "C"), own("FAKE_BKO_PATH", &path), extra.clone()];
        assert_eq!(small_env(std::slice::from_ref(&extra)), small);
        let env = || {
            let mut c = Cmd::new(&which("env").expect("env is on this PATH too"), Vec::new());
            c.env.push(extra.clone());
            c
        };
        // The small one, and its ssh state.
        let check = |said: &[u8], state: Option<&str>| {
            let mut want: Vec<String> = small.iter().map(|(k, v)| format!("{k}={v}")).collect();
            want.extend(state.map(|x| format!("{SSH_STATE_VAR}={}", dir.join(x).display())));
            want.sort();
            let said = text(said);
            let mut got: Vec<&str> = said.lines().collect();
            got.sort();
            assert_eq!(got, want);
        };
        let mut sys = RealSys::new(dir.clone(), dir.clone());
        check(&wait(sys.start(env())).stdout, Some("x1"));
        // A detached load outlives us, and any state of ours.
        for (how, state) in [(How::Child, Some("x2")), (How::Detached, None)] {
            let ev = dir.join(format!("{how:?}"));
            end_of(&mut *sys.start_load(env(), how, &ev, &ev.with_extension("err")).ok().unwrap());
            check(&fs::read(ev).unwrap(), state);
        }
    }

    #[test]
    fn only_the_fakes_variables_in_utf8_are_passed_on() {
        // autorewritten
        let o = |b: &[u8]| OsString::from_vec(b.to_vec());
        let vars = [
            (o(b"PWD"), o(b"/mnt/B\xfcro")),
            (o(b"FAKE_BKO_X\xfc"), o(b"1")),
            (o(b"FAKE_BKO_ODD"), o(b"\xfc")),
            (o(b"NO_FAKE_BKO_X"), o(b"1")),
            (o(b"FAKE_BKO_HOLT_LOG"), o(b"/x")),
        ];
        let got: Vec<_> = passed_on(vars.into_iter()).collect();
        assert_eq!(got, [("FAKE_BKO_HOLT_LOG".to_string(), "/x".to_string())]);
    }

    #[test]
    fn a_job_says_how_it_ended_and_leaves_no_file() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let mut j = sys.start(sh("echo out; echo oops >&2; exit 3"));
        until("the job's end", || j.poll().is_some());
        assert!(names(&t.0).is_empty(), "already before the job drops");
        j.kill();
        let want = Output { code: Some(3), stdout: b"out\n".to_vec(), stderr: b"oops\n".to_vec(), ..Output::default() };
        assert_eq!(j.poll(), Some(want), "it says so again, and a late kill changes nothing");
        // Ended by a signal: no exit status.
        assert_eq!(wait(sys.start(sh("kill -9 $$"))), Output::default());
    }

    #[test]
    fn a_jobs_output_is_capped() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        for (len, too_big) in [(1000, false), (1001, true)] {
            let mut c = sh(&format!("head -c {len} /dev/zero | tr '\\0' x"));
            c.stdout_max = 1000;
            let o = wait(sys.start(c));
            assert_eq!((o.code, o.too_big, o.stdout.len()), (Some(0), too_big, if too_big { 0 } else { 1000 }));
        }
        // Of standard error the end.
        let o = wait(sys.start(sh("(echo start; head -c 65533 /dev/zero | tr '\\0' x; echo end) >&2")));
        assert!(o.stderr.len() == 65_536 && o.stderr.starts_with(b"xxx") && o.stderr.ends_with(b"xend\n") && !o.too_big);
    }

    /// (What is on our own standard input is never a job's or a load's.)
    #[test]
    fn a_job_reads_what_it_is_given_or_nothing() {
        // autorewritten
        let Ok(dir) = alone(a_job_reads_what_it_is_given_or_nothing, &[""], "ours") else { return };
        let mut sys = RealSys::new(dir.clone(), dir.clone());
        assert_eq!(wait(sys.start(sh("cat; echo ."))).stdout, b".\n");
        for how in [How::Child, How::Detached] {
            let ev = dir.join(format!("{how:?}"));
            end_of(&mut *sys.start_load(sh("cat; echo ."), how, &ev, &ev.with_extension("err")).ok().unwrap());
            assert_eq!(fs::read(&ev).unwrap(), b".\n", "{how:?}");
        }
        let mut c = sh("cat; echo .");
        c.stdin = Some(Secret::from_bytes(b"words on a pipe"));
        assert_eq!(wait(sys.start(c)).stdout, b"words on a pipe.\n", "and then its end");
    }

    #[test]
    fn a_running_jobs_files_are_private_its_own_and_wiped() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let mut start = || sys.start(sh("echo x; echo x >&2; exec sleep 30"));
        let (mut a, b) = (start(), start());
        assert_eq!(names(&t.0), ["err-1", "err-2", "out-1", "out-2", "x1", "x2"]);
        let files = ["out-1", "err-1"].map(|n| t.path(n));
        assert_eq!((files.each_ref().map(|f| mode(f)), mode(&t.path("x1"))), ([0o600; 2], 0o700));
        until("what the job says", || files.iter().all(|f| fs::read(f).unwrap() == b"x\n"));
        let seen = files.map(|f| Seen::new(&f));
        assert_eq!(a.poll(), None);
        a.kill();
        let want = Output { stdout: b"x\n".to_vec(), stderr: b"x\n".to_vec(), ..Output::default() };
        assert_eq!(a.poll(), Some(want), "killed: no status, and no time out");
        assert_eq!(names(&t.0), ["err-2", "out-2", "x2"]);
        assert!(seen.into_iter().all(|f| f.zeros(2)), "wiped, not only unlinked");
        drop(b);
        assert!(names(&t.0).is_empty());
    }

    /// Its time out, a kill and a drop each end a job with all it started:
    /// its whole process group, also what ignores a SIGTERM.
    #[test]
    fn a_job_goes_with_what_it_started() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let mut start = |name: &str, timeout_ms: u64| {
            let file = t.path(name);
            let mut c = sh(&format!("trap '' TERM; sleep 300 & echo $! > {}; wait", file.display()));
            c.timeout_ms = timeout_ms;
            (sys.start(c), file)
        };
        let (mut j, file) = start("killed", 120_000);
        let pid = pid_in(&file);
        j.kill();
        until_gone(pid, "killed");
        let (j, file) = start("dropped", 120_000);
        let pid = pid_in(&file);
        drop(j);
        until_gone(pid, "dropped");
        // The first poll after its time finds it over, but not one before.
        let t0 = Instant::now();
        let (j, file) = start("late", 700);
        let o = wait(j);
        assert!(t0.elapsed() >= Duration::from_millis(700));
        assert_eq!(o, Output { timed_out: true, ..Output::default() });
        // (A loaded machine may have killed it before it wrote its pid.)
        if let Some(pid) = fs::read_to_string(file).ok().and_then(|s| s.trim().parse().ok()) {
            until_gone(pid, "late");
        }
    }

    #[test]
    fn a_job_that_cant_start_says_why_and_leaves_no_file() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let mut j = sys.start(Cmd::new(&t.path("none"), Vec::new()));
        let why = Some(Output::failed_to_start(not_there()));
        assert_eq!([j.poll(), j.poll()], [why.clone(), why], "each time it is asked");
        assert!(names(&t.0).is_empty());
        // A file in the way of its output is never written to.
        for name in ["out-2", "err-3"] {
            let ours = t.file(name, "ours");
            let why = wait(sys.start(sh("echo x; echo x >&2"))).not_started.unwrap();
            assert!(why.starts_with("its output files: "), "{name}: {why}");
            assert_eq!(fs::read(ours).unwrap(), b"ours");
        }
    }

    /// A rest-server's login (restlogin.rs): the address, password and all,
    /// in the program's environment, not in its arguments, and the password
    /// in nothing it says; without its file the program isn't started.
    #[test]
    fn a_login_is_given_in_the_environment_and_taken_out_of_what_is_said() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let file = t.file("repo-url", "rest:http://m:p%40ss@nas:8000/x");
        let mut run = || {
            // (An argument after the script would be its $0.)
            let mut c = sh("echo \"$0 $RUSTIC_REPOSITORY\"; echo \"p@ss refused at $RUSTIC_REPOSITORY\" >&2; exit 1");
            c.repo_file = Some(file.clone());
            wait(sys.start(c))
        };
        let o = run();
        assert_eq!(text(&o.stdout), "/bin/sh rest:http://m:p%40ss@nas:8000/x\n");
        assert_eq!(o.stderr_text(), "REDACTED refused at rest:http://m:REDACTED@nas:8000/x\n");
        fs::remove_file(&file).unwrap();
        let why = run().not_started.unwrap();
        assert!(why.starts_with("the server's login, as it was typed: "), "{why}");
        assert!(names(&t.0).is_empty());
    }

    /// A child that doesn't end (as one in uninterruptible sleep, which
    /// SIGKILL can't end) is waited for KILL_WAIT at most, never for good.
    #[test]
    fn reap_waits_a_bounded_time() {
        let mut c = Sleeper::new();
        let (t0, limit) = (Instant::now(), Duration::from_secs(3));
        assert!(reap(&mut c.0, limit).is_none());
        let took = t0.elapsed();
        assert!(took >= limit && took < limit * 8, "{took:?}");
        c.0.kill().unwrap();
        assert_eq!(reap(&mut c.0, Duration::from_secs(60)).and_then(|st| st.signal()), Some(SIGKILL));
        assert!((1..=10).contains(&KILL_WAIT.as_secs()));
    }

    // The ssh masters of a job.

    #[test]
    fn an_ssh_state_is_a_new_private_directory_until_it_ends() {
        // autorewritten
        let t = Scratch::new();
        let mut s = SshState::new(&t.0, 7);
        let d = t.path("x7");
        assert_eq!((s.0.as_deref(), mode(&d)), (Some(d.as_path()), 0o700));
        let given = |s: &SshState| {
            let mut c = Command::new("x");
            s.set(&mut c);
            c.get_envs().map(|(k, v)| (k.to_owned(), v.unwrap().to_owned())).collect::<Vec<_>>()
        };
        assert_eq!(given(&s), [(OsString::from("XDG_STATE_HOME"), d.clone().into_os_string())]);
        // One that is there is never taken.
        let none = SshState::new(&t.0, 7);
        assert!(none.0.is_none() && given(&none).is_empty());
        drop(none);
        fs::write(d.join("f"), "x").unwrap();
        s.end();
        assert!(!d.exists() && s.0.is_none());
        // Ended once: another's in its place stays.
        fs::create_dir(&d).unwrap();
        drop(s);
        assert!(d.exists());
        drop(SshState(Some(d.clone())));
        assert!(!d.exists(), "a drop ends it");
    }

    fn socket(at: &Path) -> UnixListener {
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        UnixListener::bind(at).unwrap()
    }

    #[test]
    fn ssh_masters_are_found_three_levels_down_and_no_link_is_followed() {
        // autorewritten
        let t = Scratch::short();
        let at = ["h9.0/.ssh-connectionEf/master", "a/b/.ssh-connection/master", ".ssh-connectionAb/master"].map(|p| t.path(p));
        let _held = at.each_ref().map(|p| socket(p));
        let _not = ["a/b/c/.ssh-connection/master", ".ssh-other/master", ".ssh-connectionAb/other"].map(|p| socket(&t.path(p)));
        fs::create_dir(t.path(".ssh-connectionFile")).unwrap();
        t.file(".ssh-connectionFile/master", "");
        fs::create_dir(t.path(".ssh-connectionLink")).unwrap();
        symlink(&at[0], t.path(".ssh-connectionLink/master")).unwrap();
        symlink(t.path("h9.0"), t.path("link")).unwrap();
        symlink(t.path(".ssh-connectionAb"), t.path(".ssh-connectionToo")).unwrap();
        let mut want = at.to_vec();
        want.sort();
        assert_eq!(ssh_master_sockets(&t.0), want);
        assert!(ssh_master_sockets(&t.path("none")).is_empty());
    }

    /// One master that doesn't answer is given up, and the next one asked.
    #[test]
    fn each_ssh_master_is_told_to_exit_for_a_bounded_time() {
        // autorewritten
        let t = Scratch::short();
        let at = [t.path(".ssh-connectionA/master"), t.path(".ssh-connectionB/master")];
        let _held = at.each_ref().map(|p| socket(p));
        let (said, pid, ssh) = (t.path("said"), t.path("pid"), t.path("ssh"));
        tool(&ssh, &format!("echo \"$@\" >> {}; case $2 in *A/master) echo $$ > {}; exec sleep 100;; esac", said.display(), pid.display()));
        let t0 = Instant::now();
        end_ssh_masters(&t.0, &ssh);
        let took = t0.elapsed();
        assert!(took >= Duration::from_secs(5) && took < Duration::from_secs(45), "{took:?}");
        assert!(!exists(pid_in(&pid)), "the one given up is killed and reaped");
        assert_eq!(fs::read_to_string(&said).unwrap(), at.map(|s| format!("-S {} -O exit bko-master\n", s.display())).concat());
        // No ssh to run: nothing to be done.
        end_ssh_masters(&t.0, &t.path("none"));
    }

    /// However a job or a dry run's load ends, its masters do too, before
    /// their directory goes.
    #[test]
    fn a_jobs_ssh_masters_end_with_it() {
        // autorewritten
        let Ok(dir) = alone(a_jobs_ssh_masters_end_with_it, &[format!("PATH=${ALONE}/bin:$PATH")], "") else { return };
        let (s, bin) = (dir.join("s"), dir.join("bin"));
        for d in [&s, &bin] {
            fs::create_dir(d).unwrap();
        }
        // (It gets nothing of our environment: no ALONE after its words.)
        tool(&bin.join("ssh"), &format!("test -S \"$2\" && echo \"$@${ALONE}\" >> {}", dir.join("said").display()));
        let mut sys = RealSys::new(s.clone(), s.clone());
        let mut want = String::new();
        for (n, load, killed) in [(1, false, false), (2, true, false), (3, false, true), (4, true, true)] {
            let (x, go) = (s.join(format!("x{n}")), s.join(format!("go{n}")));
            let c = sh(&format!("until test -e {}; do sleep 1; done", go.display()));
            let mut end: Box<dyn FnMut()> = if load {
                let mut l = sys.start_load(c, How::Child, &s.join(format!("ev{n}")), &s.join(format!("er{n}"))).ok().unwrap();
                Box::new(move || if killed { l.kill() } else { assert_eq!(end_of(&mut *l), Some(0)) })
            } else {
                let mut j = sys.start(c);
                Box::new(move || if killed { j.kill() } else { until("the job's end", || j.poll().is_some()) })
            };
            let master = x.join(".ssh-connectionA/master");
            let _held = socket(&master);
            if !killed {
                fs::write(go, "").unwrap();
            }
            end();
            want += &format!("-S {} -O exit bko-master\n", master.display());
            assert_eq!((fs::read_to_string(dir.join("said")).unwrap_or_default(), x.exists()), (want.clone(), false), "{n}");
        }
    }

    // Loads.

    /// Prints its session's id and its pid (on macOS more), then ends with 3.
    fn session_script() -> String {
        // autorewritten
        // Linux: /proc/self/stat's field 6.  FreeBSD, NetBSD and illumos:
        // ps's `sid` (no /proc/self/stat; FreeBSD mounts no /proc).
        // OpenBSD and DragonFly: ps's `sess` (their keyword.c: p_sid, and
        // kinfo_proc's sid; neither has a `sid` keyword; NetBSD's `sess` is
        // a pointer).  macOS (development only), whose ps gives no session
        // id (sess= is 0): its process group, and ps's "s" (session leader)
        // flag, which setpgid alone would not give.  One -o per column:
        // FreeBSD's ps takes all after the first `=` as that column's header.
        let ids = if cfg!(target_os = "macos") {
            "set -- $(ps -o pgid= -o stat= -p $$); echo \"$1 $$ $2\""
        } else if cfg!(target_os = "linux") {
            "read -r st < /proc/self/stat; set -- ${st##*) }; echo \"$4 $$\""
        } else if cfg!(any(target_os = "openbsd", target_os = "dragonfly")) {
            "set -- $(ps -o sess= -p $$); echo \"$1 $$\""
        } else {
            "set -- $(ps -o sid= -p $$); echo \"$1 $$\""
        };
        format!("{ids}; echo oops >&2; exit 3")
    }

    #[test]
    #[cfg_attr(target_os = "haiku", ignore = "Haiku's ps has no -o: no session id to read")]
    fn a_load_is_a_child_in_a_session_of_its_own() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        for how in [How::Child, How::Detached] {
            let (ev, er) = (t.path(&format!("{how:?}-events")), t.path(&format!("{how:?}-stderr")));
            let mut c = sh(&session_script());
            // A dry run's is a child whatever unit there is.
            c.unit = (how == How::Child).then(|| UNIT.to_string());
            let mut l = sys.start_load(c, how, &ev, &er).ok().unwrap();
            assert_eq!(l.detached(), how == How::Detached);
            assert_eq!(end_of(&mut *l), Some(3));
            let mut buf = Vec::new();
            assert!(l.read(&mut buf, 1 << 20));
            let said = text(&buf);
            let ids: Vec<&str> = said.split_whitespace().collect();
            assert_eq!(ids[0], ids[1], "{said}");
            assert!(!cfg!(target_os = "macos") || ids[2].contains('s'), "a session leader: {said}");
            assert_eq!(l.pid().map(|p| p.to_string()).as_deref(), Some(ids[1]), "known from the start, not from its events");
            assert_eq!(l.stderr(), b"oops\n");
            assert_eq!((mode(&ev), mode(&er)), (0o600, 0o600));
            assert!(!l.term(l.pid().unwrap()), "it has ended: its pid may be another's");
        }
        assert_eq!(names(&t.0), ["Child-events", "Child-stderr", "Detached-events", "Detached-stderr"]);
    }

    #[test]
    fn a_load_never_writes_to_a_file_that_was_there() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        let ours = t.file("ours", "ours");
        let new = t.path("new");
        for (ev, er) in [(&ours, &new), (&new, &ours)] {
            for how in [How::Child, How::Detached] {
                let Err(NotStarted::No(why)) = sys.start_load(sh("echo x; echo x >&2"), how, ev, er) else { panic!("started") };
                assert!(why.starts_with(&format!("{}: ", ours.display())), "{why}");
                assert_eq!((fs::read(&ours).unwrap(), new.exists()), (b"ours".to_vec(), false));
            }
        }
        let r = sys.start_load(Cmd::new(&t.path("none"), Vec::new()), How::Child, &new, &t.path("err"));
        assert_eq!(r.err(), Some(NotStarted::No(not_there())));
    }

    #[test]
    fn a_dry_runs_load_goes_with_us_and_all_its_group() {
        // autorewritten
        let t = Scratch::new();
        let mut sys = t.sys();
        for dropped in [true, false] {
            let name = |what: &str| t.path(&format!("{what}-{dropped}"));
            let c = sh(&format!("trap '' TERM; sleep 300 & echo $! > {}; wait", name("pid").display()));
            let mut l = sys.start_load(c, How::Child, &name("ev"), &name("er")).ok().unwrap();
            let (pid, inner) = (l.pid().unwrap(), pid_in(&name("pid")));
            if dropped {
                drop(l);
            } else {
                l.kill();
                assert_eq!(l.ended(None), Some(None), "a signal's end has no exit status");
            }
            assert!(!exists(pid), "stopped and reaped");
            until_gone(inner, "its group");
        }
    }

    #[test]
    fn a_detached_load_outlives_us() {
        let t = Scratch::new();
        let (ev, hold) = (t.path("ev"), t.file("hold", ""));
        let c = sh(&format!("echo here; while test -e {}; do sleep 1; done; echo still", hold.display()));
        let l = t.sys().start_load(c, How::Detached, &ev, &t.path("er")).ok().unwrap();
        until("its first line", || fs::read(&ev).unwrap() == b"here\n");
        drop(l);
        fs::remove_file(&hold).unwrap();
        until("what it says without us", || fs::read(&ev).unwrap() == b"here\nstill\n");
    }

    #[test]
    fn a_stop_goes_to_the_loads_own_pid() {
        // autorewritten
        let t = Scratch::new();
        let (ev, pid) = (t.path("ev"), t.path("pid"));
        // Told to end, it ends its sleep, and with 7 if nothing else had.
        let stop = "kill -9 $p; wait $p; test $(kill -l $?) = KILL && exit 7";
        let c = sh(&format!("sleep 300 & p=$!; trap '{stop}' TERM; echo $p > {}; wait", pid.display()));
        let mut l = t.sys().start_load(c, How::Child, &ev, &t.path("er")).ok().unwrap();
        pid_in(&pid);
        let mut other = Sleeper::new();
        assert!(!l.term(other.pid()));
        assert_eq!((l.ended(None), other.0.try_wait().unwrap()), (None, None));
        assert!(l.term(l.pid().unwrap()));
        assert_eq!(end_of(&mut *l), Some(7), "a SIGTERM, to load alone");
        // One that isn't our child: the pid its caller checked.
        let mut l = t.sys().attach(None, &ev, &ev, None).unwrap();
        assert!(l.term(other.pid()));
        assert_eq!(other.0.wait().unwrap().signal(), Some(SIGTERM));
        assert!(!l.term(other.pid()), "gone");
        // Ended by a signal: no exit status.
        let mut l = t.sys().start_load(sh("kill -9 $$"), How::Child, &t.path("ev-2"), &t.path("er-2")).ok().unwrap();
        assert_eq!(end_of(&mut *l), None);
    }

    #[test]
    fn a_loads_events_are_read_as_they_grow() {
        // autorewritten
        let t = Scratch::new();
        let ev = t.file("ev", vec![b'x'; 100_000]);
        let er = t.file("er", [vec![b'a'], vec![b'b'; 65_536]].concat());
        let mut l = t.sys().attach(None, &ev, &er, None).unwrap();
        let mut buf = b"kept".to_vec();
        assert!(!l.read(&mut buf, 70_000));
        assert_eq!(buf.len(), 70_004);
        assert!(!l.read(&mut buf, 30_000), "the end isn't seen yet");
        assert!(l.read(&mut buf, 10) && l.read(&mut buf, 10));
        assert!(buf.len() == 100_004 && buf.starts_with(b"keptx"));
        OpenOptions::new().append(true).open(&ev).unwrap().write_all(b"more").unwrap();
        assert!(l.read(&mut buf, 10) && buf.ends_with(b"xmore"));
        assert!(l.stderr() == vec![b'b'; 65_536], "its last 64 KiB");
        let why = Events::open(&t.path("none"), &er).err().unwrap();
        assert!(why.starts_with(&format!("{}: ", t.path("none").display())), "{why}");
    }

    // Loads in a systemd unit.

    const UNIT: &str = "bko-rescue-load-411-1";
    /// systemd-run gives no answer; it, or systemd, lost the other.
    const HANGS: &str = "exec sleep 30";
    const LOST: &str = "echo 'Failed to start transient service unit: Connection timed out' >&2; echo more >&2; exit 1";
    const LOST_WHY: &str = "Failed to start transient service unit: Connection timed out";

    /// Fakes of systemd-run and systemctl, in shell; systemctl's
    /// questions, one a line.
    struct Fakes(Scratch);

    impl Fakes {
        fn new() -> Fakes {
            let t = Scratch::new();
            t.file("events", "");
            t.file("stderr", "");
            Fakes(t)
        }

        fn systemctl(&self, body: &str) -> PathBuf {
            let (at, asked) = (self.0.path("systemctl"), self.0.path("asked"));
            let _ = fs::remove_file(&asked);
            tool(&at, &format!("echo \"$@\" >> {}; {body}", asked.display()));
            at
        }

        fn asked(&self) -> String {
            fs::read_to_string(self.0.path("asked")).unwrap_or_default()
        }

        /// start_unit with RUN and CTL as their bodies, the load having
        /// written WROTE, systemctl asked for LIMIT_MS.
        fn start(&self, run: &str, ctl: &str, wrote: &str, limit_ms: u64) -> Result<(), NotStarted> {
            let (at, events) = (self.systemctl(ctl), self.0.file("events", wrote));
            let mut c = sh(run);
            c.timeout_ms = if run == HANGS { 1000 } else { 60_000 };
            self.0.sys().start_unit(c, &at, UNIT, &events, Duration::from_millis(limit_ms))
        }

        /// The load in UNIT, with BODY as what systemctl does.
        fn load(&self, followed: bool, body: &str) -> OtherLoad {
            let ev = Events::open(&self.0.path("events"), &self.0.path("stderr")).unwrap();
            OtherLoad { ev, unit: Some((self.systemctl(body), UNIT.to_string())), followed, pid: None, status: None, asked: None }
        }
    }

    /// What `systemctl show` prints of the unit: not in the order asked.
    fn shown(job: &str, load: &str, active: &str) -> String {
        format!("printf 'Job={job}\\nLoadState={load}\\nActiveState={active}\\n'")
    }

    #[test]
    fn what_systemd_shows_of_a_unit_says_whether_it_started() {
        // autorewritten
        let said = |job: &str, load: &str, active: &str| unit_started(format!("{job}LoadState={load}\nActiveState={active}\n").as_bytes());
        for state in ["active", "activating", "reloading", "refreshing", "deactivating"] {
            assert_eq!(said("Job=\n", "loaded", state), Some(true), "{state}");
        }
        for job in ["", "Job=7\n"] {
            assert_eq!([said(job, "loaded", "failed"), said(job, "not-found", "inactive")], [Some(false); 2], "{job:?}");
        }
        for job in ["", "Job=\n", "Job=0\n"] {
            assert_eq!(said(job, "loaded", "inactive"), Some(false), "{job:?}");
        }
        // Its start still waits; a state we don't know.
        for (job, active) in [("Job=1207\n", "inactive"), ("", "maintenance"), ("", "")] {
            assert_eq!(said(job, "loaded", active), None, "{job:?} {active}");
        }
        for text in ["", "LoadState=loaded\n", "ActiveState=active\n", "XLoadState=loaded\nActiveStates=active\n", "Access denied\n"] {
            assert_eq!(unit_started(text.as_bytes()), None, "{text:?}");
        }
    }

    #[test]
    fn systemctl_is_asked_of_one_unit_for_a_bounded_time() {
        let c = ask_unit(Path::new("/bin/systemctl"), UNIT, Duration::from_millis(1234));
        assert_eq!((c.line(), c.timeout_ms), (format!("/bin/systemctl show --property=LoadState,ActiveState,Job {UNIT}"), 1234));
        assert_eq!(ask_unit(Path::new("x"), UNIT, Duration::MAX).timeout_ms, u64::MAX);
    }

    #[test]
    fn a_unit_systemd_started_without_saying_so_runs() {
        // autorewritten
        let f = Fakes::new();
        let (queued, runs) = (shown("1207", "loaded", "inactive"), shown("", "loaded", "active"));
        assert_eq!(f.start("exit 0", "exit 1", "", 60_000), Ok(()));
        assert_eq!(f.asked(), "", "systemd-run said so: no question");
        for run in [HANGS, LOST, "kill -9 $$"] {
            assert_eq!(f.start(run, &runs, "", 60_000), Ok(()), "{run}");
            assert_eq!(f.asked(), format!("show --property=LoadState,ActiveState,Job {UNIT}\n"), "{run}");
        }
        // Its start waits for its turn; then no answer; then it runs.
        let turns = format!("case $(wc -l < {} | tr -d ' ') in 1) {queued};; 2) exit 1;; *) {runs};; esac", f.0.path("asked").display());
        let t0 = Instant::now();
        assert_eq!(f.start(LOST, &turns, "", 60_000), Ok(()));
        assert!(t0.elapsed() >= Duration::from_secs(2), "a second between two questions");
        assert_eq!(f.asked().lines().count(), 3);
    }

    #[test]
    fn a_unit_that_isnt_there_or_failed_didnt_start() {
        // autorewritten
        let f = Fakes::new();
        let no = |why: &str| Err(NotStarted::No(format!("systemd-run: {why}")));
        let gone = shown("", "not-found", "inactive");
        assert_eq!(f.start(LOST, &gone, "", 60_000), no(LOST_WHY));
        assert_eq!(f.start("exit 1", &gone, "", 60_000), no("it failed"));
        assert_eq!(f.start(HANGS, &gone, "", 60_000), no("no answer in 1 s"));
        // One that ran, and ended before the question: what it wrote says
        // how, as any load's.
        for state in [&gone, &shown("", "loaded", "failed")] {
            assert_eq!(f.start(LOST, state, "{\"event\":\"start\"}\n", 60_000), Ok(()), "{state}");
        }
        // systemd-run itself couldn't be run: nothing to ask about.
        let ctl = f.systemctl(&shown("", "loaded", "active"));
        let r = f.0.sys().start_unit(Cmd::new(&f.0.path("none"), Vec::new()), &ctl, UNIT, &f.0.path("events"), Duration::from_secs(60));
        assert_eq!(r, no(&not_there()));
        assert_eq!(f.asked(), "");
    }

    #[test]
    fn a_unit_systemd_says_nothing_of_may_run() {
        // autorewritten
        let unsure = |why: &str| Err(NotStarted::Unsure { unit: UNIT.into(), why: why.into() });
        let (queued, runs) = (shown("1207", "loaded", "inactive"), shown("", "loaded", "active"));
        // Side by side: each takes its second.
        std::thread::scope(|s| {
            for ctl in ["exit 1", "echo Access denied", "exec sleep 100", queued.as_str()] {
                s.spawn(move || {
                    let t0 = Instant::now();
                    // Even events don't say that it is over.
                    assert_eq!(Fakes::new().start(LOST, ctl, "{}\n", 500), unsure(LOST_WHY), "{ctl}");
                    let took = t0.elapsed();
                    assert!(took >= Duration::from_millis(500) && took < Duration::from_secs(55), "{ctl}: {took:?}");
                });
            }
            s.spawn(|| assert_eq!(Fakes::new().start(HANGS, "exit 1", "", 500), unsure("no answer in 1 s")));
            // The first question took its time: the second's answer is too late.
            s.spawn(|| {
                let f = Fakes::new();
                let ctl = format!("sleep 2; if test $(wc -l < {}) -eq 1; then {queued}; else {runs}; fi", f.0.path("asked").display());
                assert_eq!(f.start(LOST, &ctl, "", 2900), unsure(LOST_WHY));
            });
            s.spawn(|| {
                let f = Fakes::new();
                let r = f.0.sys().start_unit(sh("exit 1"), &f.0.path("no-systemctl"), UNIT, &f.0.path("events"), Duration::from_millis(100));
                assert_eq!(r, unsure("it failed"));
            });
        });
    }

    /// A unit's pid is asked for once; with no answer in time it is the
    /// load's `start` that says it.
    #[test]
    fn a_units_pid_is_asked_for_a_bounded_time() {
        // autorewritten
        let f = Fakes::new();
        for (ctl, ms, pid) in [
            ("echo ExecMainPID=4711", 60_000, Some(4711)),
            ("echo ExecMainPID=0", 60_000, None),
            ("echo MainPID=4711", 60_000, None),
            ("exit 1", 60_000, None),
            ("sleep 2; echo ExecMainPID=4711", 100, None),
        ] {
            let at = f.systemctl(ctl);
            assert_eq!(f.0.sys().unit_pid(&at, UNIT, Duration::from_millis(ms)), pid, "{ctl}");
            // (In the short time it may not have come to say what it was asked.)
            assert!(ms == 100 || f.asked() == format!("show --property=ExecMainPID {UNIT}\n"), "{ctl}: {}", f.asked());
        }
        assert!((1..=10).contains(&ASK_PID.as_secs()), "the screen waits for it");
    }

    #[test]
    fn a_loads_unit_says_how_it_ended() {
        // autorewritten
        let f = Fakes::new();
        // ExecMainCode 2 is CLD_KILLED: its status is a signal.
        let exited = |code: u32, status: u32| format!("printf 'ActiveState=failed\\nExecMainCode={code}\\nExecMainStatus={status}\\n'");
        for (says, end) in [
            (exited(1, 2), Some(Some(2))),
            (exited(2, 9), Some(None)),
            (shown("", "not-found", "inactive"), Some(None)),
            (shown("", "loaded", "active"), None),
            (shown("", "loaded", "deactivating"), None),
            ("exit 1".to_string(), None),
        ] {
            assert_eq!(f.load(true, &says).ended(None), end, "{says}");
            assert_eq!(f.asked(), format!("show --property=ActiveState,ExecMainCode,ExecMainStatus {UNIT}\n"));
        }
    }

    /// Of one we started the unit is asked, which has its exit status; of
    /// one we follow the pid tells, once it is known.
    #[test]
    fn a_followed_loads_pid_goes_before_its_unit() {
        let f = Fakes::new();
        let (failed, runs) = (shown("", "loaded", "failed"), shown("", "loaded", "active"));
        let (here, gone) = (std::process::id(), Sleeper::gone());
        for (followed, says, pid, end) in [(true, &failed, here, None), (true, &runs, gone, Some(None)), (false, &failed, here, Some(None)), (false, &runs, gone, None)] {
            let mut l = f.load(followed, says);
            assert_eq!((l.ended(Some(pid)), f.asked().is_empty()), (end, followed), "{followed} {says}");
        }
    }

    /// An older bko-rescue's run.json names no unit.
    #[test]
    fn a_followed_load_without_a_unit_is_known_by_its_pid() {
        // autorewritten
        let t = Scratch::new();
        let ev = t.file("ev", "");
        let follow = |pid: Option<u32>| t.sys().attach(pid, &ev, &ev, None).unwrap();
        let (here, gone) = (Some(std::process::id()), Some(Sleeper::gone()));
        let mut l = follow(None);
        assert!(l.detached() && l.pid().is_none());
        assert_eq!([None, here, gone, here].map(|pid| l.ended(pid)), [None, None, Some(None), Some(None)], "once it ended it stays so");
        assert_eq!(follow(here).ended(gone), Some(None), "its `start` goes before run.json");
        // Killed before its `start`: seen by the pid run.json said.
        let mut c = Sleeper::new();
        let mut l = follow(Some(c.pid()));
        assert_eq!((l.pid(), l.ended(None)), (Some(c.pid()), None));
        l.kill();
        c.0.kill().unwrap();
        assert_eq!(c.0.wait().unwrap().signal(), Some(SIGKILL), "ours: a load that we follow is never killed");
        assert_eq!(l.ended(None), Some(None));
        assert!(t.sys().attach(None, &t.path("none"), &ev, None).is_err());
    }

    #[test]
    fn a_unit_is_asked_of_every_two_seconds() {
        // autorewritten
        let f = Fakes::new();
        let mut l = f.load(false, &shown("", "loaded", "active"));
        // (Asked "later" than now: however slow the machine, not 2 s ago.)
        l.asked = Some(Instant::now() + Duration::from_secs(600));
        assert_eq!((l.ended(None), f.asked().as_str()), (None, ""));
        let Some(before) = Instant::now().checked_sub(Duration::from_secs(2)) else { return };
        l.asked = Some(before);
        assert_eq!((l.ended(None), f.asked().lines().count()), (None, 1));
        assert!(l.asked.is_some_and(|t| t > before));
    }

    #[test]
    fn a_units_name_in_run_json_is_one_of_ours() {
        assert_eq!(unit_name(7), format!("bko-rescue-load-{}-7", std::process::id()));
        assert!(is_unit_name(&unit_name(7)) && is_unit_name(UNIT));
        for x in ["", "bko-rescue-load-411", "bko-rescue-load-411-", "bko-rescue-load--1", "bko-rescue-load-411-1-2", "bko-rescue-load-411-1a", "ssh.service", "--host=nas.local"] {
            assert!(!is_unit_name(x), "{x:?}");
        }
    }

    /// Only root's session gets one: a system unit needs it.
    #[test]
    fn a_new_unit_is_named_only_where_systemd_can_run_it() {
        // autorewritten
        let t = Scratch::new();
        let there = cfg!(target_os = "linux") && Path::new("/run/systemd/system").is_dir() && which("systemd-run").is_some() && which("systemctl").is_some();
        for dir in [&t.0, Path::new("/")] {
            assert_eq!(use_systemd(dir), there && fs::metadata(dir).unwrap().uid() == 0, "{}", dir.display());
        }
        let mut sys = t.sys();
        let (a, b) = (sys.new_unit(), sys.new_unit());
        assert_eq!(a.is_some(), use_systemd(&t.0));
        assert!(a.is_none() || a != b, "new each time");
    }

    /// The whole command, in its order: load's own arguments last, as
    /// given, and no `--collect` (a failed unit stays, for its exit status).
    #[test]
    fn systemd_runs_load_with_kill_mode_mixed_and_the_small_environment() {
        // autorewritten
        let mut c = Cmd::new(Path::new("/usr/bin/bko-holt"), vec!["load".into(), "/s/layout.json".into(), "--commit".into()]);
        c.env.push(("X".into(), "1".into()));
        let odd = PathBuf::from(OsString::from_vec(b"/s/\xff".to_vec()));
        let mut want: Vec<OsString> = ["--quiet", "--no-ask-password", "--unit=bko-rescue-load-1-1"].map(OsString::from).into();
        for p in ["KillMode=mixed", "TimeoutStopSec=300", "LimitCORE=0", "StandardInput=null", "StandardOutput=file:/s/events-1"] {
            want.extend(["-p".into(), p.into()]);
        }
        want.extend(["-p".into(), OsString::from_vec(b"StandardError=file:/s/\xff".to_vec())]);
        want.extend(small_env(&c.env).iter().map(|(k, v)| format!("--setenv={k}={v}").into()));
        assert_eq!(want.last().unwrap(), "--setenv=X=1");
        want.extend(["--", "/usr/bin/bko-holt", "load", "/s/layout.json", "--commit"].map(OsString::from));
        assert_eq!(systemd_run_args("bko-rescue-load-1-1", &c, Path::new("/s/events-1"), &odd), want);
    }

    #[test]
    fn a_detached_load_runs_in_its_unit() {
        // autorewritten
        let bin = format!("PATH=${ALONE}/bin");
        let without = |tool: &str| format!("export FAKE_BKO_WITHOUT={tool}; {bin}");
        let Ok(dir) = alone(a_detached_load_runs_in_its_unit, &[format!("{bin}:$PATH"), without("systemctl"), without("systemd-run")], "") else { return };
        fs::create_dir(dir.join("bin")).unwrap();
        let without = std::env::var("FAKE_BKO_WITHOUT").unwrap_or_default();
        let fake = |name: &str, body: &str| {
            if name != without {
                tool(&dir.join("bin").join(name), body);
            }
        };
        // (systemd may take its time; systemctl gets nothing of our environment.)
        fake("systemd-run", &format!("sleep 2; printf '%s\\n' \"$@\" > {}", dir.join("ran").display()));
        let ended = "printf 'ActiveState=inactive\\nExecMainCode=1\\nExecMainStatus=7\\n'";
        let gone = shown("", "not-found", "inactive");
        fake("systemctl", &format!("test -z \"${ALONE}\" || exit 1; case $2 in *PID) echo ExecMainPID=4711;; *Job) {gone};; *) {ended};; esac"));
        let load = || {
            let mut c = Cmd::new(Path::new("/bin/bko-holt"), vec!["load".into()]);
            c.unit = Some(UNIT.to_string());
            c
        };
        let mut sys = RealSys::new(dir.clone(), dir.clone());
        let (ev, er) = (dir.join("events"), dir.join("stderr"));
        let r = sys.start_load(load(), How::Detached, &ev, &er);
        if !without.is_empty() {
            assert_eq!(r.err(), Some(NotStarted::No(format!("{without} isn't here"))));
            return;
        }
        let mut l = r.ok().unwrap();
        let ran = systemd_run_args(UNIT, &load(), &ev, &er).iter().map(|a| text(a.as_bytes()) + "\n").collect::<String>();
        assert_eq!(fs::read_to_string(dir.join("ran")).unwrap(), ran);
        assert_eq!((mode(&ev), mode(&er)), (0o600, 0o600));
        assert_eq!((l.pid(), l.detached(), l.ended(None)), (Some(4711), true, Some(Some(7))));
        drop(l);
        // A later bko-rescue finds it by the unit run.json names.
        assert_eq!(sys.attach(None, &ev, &er, Some(UNIT)).unwrap().ended(None), Some(Some(7)));
        // One that systemd doesn't start is no load.
        fake("systemd-run", "echo no >&2; exit 1");
        let r = sys.start_load(load(), How::Detached, &dir.join("events-2"), &dir.join("stderr-2"));
        assert_eq!(r.err(), Some(NotStarted::No("systemd-run: no".into())));
    }

    // The system.

    #[test]
    fn a_program_is_found_on_path_as_an_absolute_path() {
        // autorewritten
        let before = format!("PATH=rel:${ALONE}/a::${ALONE}/b");
        let Ok(dir) = alone(a_program_is_found_on_path_as_an_absolute_path, &[before], "") else { return };
        for d in ["a", "b", "a/dir", "rel"] {
            fs::create_dir(dir.join(d)).unwrap();
        }
        for (at, bits) in [("a/plain", 0o644), ("b/plain", 0o755), ("a/two", 0o755), ("b/two", 0o755), ("b/dir", 0o755), ("rel/only", 0o755), ("b/other", 0o601)] {
            fs::write(dir.join(at), "").unwrap();
            set_mode(&dir.join(at), bits);
        }
        for (name, at) in [("two", "a/two"), ("plain", "b/plain"), ("dir", "b/dir"), ("other", "b/other")] {
            assert_eq!(which(name), Some(dir.join(at)));
        }
        assert_eq!((which("only"), which("none")), (None, None), "a relative PATH entry is none");
        // A name with a `/`: that file.
        let here = std::env::current_dir().unwrap();
        assert_eq!(which("rel/only"), Some(here.join("rel/only")));
        assert_eq!(which(dir.join("a/two").to_str().unwrap()), Some(dir.join("a/two")));
        assert_eq!((which("a/plain"), which("a/dir"), which("a/none")), (None, None, None));
        assert_eq!(RealSys::new(dir.clone(), dir.clone()).which("two"), Some(dir.join("a/two")));
    }

    #[test]
    fn a_users_home_is_the_passwd_files() {
        // autorewritten
        let text = [
            "# x",
            "root:x:0:0:root:/root:/bin/sh",
            "short:x:7:7::/home/short",
            "odd:x:8:8::home/odd:/bin/sh",
            "m:x:1000:1000:M:/home/m:",
            "m2:x:1000:1000::/home/m2:/bin/sh",
            "n:x:n:1::/home/n:/bin/sh",
        ];
        let text = &text.join("\n");
        assert_eq!((home_of(text, 0).as_deref(), home_of(text, 1000).as_deref()), (Some("/root"), Some("/home/m")));
        assert_eq!([7, 8, 1, 100].map(|uid| home_of(text, uid)), [None, None, None, None]);
    }

    /// The pty tests' fakes: every server answers, and the developer's own
    /// known_hosts isn't touched.  Without them our user's file is named.
    #[test]
    fn servers_and_known_hosts_are_real_but_for_the_pty_tests() {
        // autorewritten
        // (Its name as the pty tests, in testvm/ and stick/, have it.)
        let before = ["1", "0"].map(|v| format!("export BKO_RESCUE_ASSUME_REACHABLE={v} HOME=/elsewhere"));
        let Ok(dir) = alone(servers_and_known_hosts_are_real_but_for_the_pty_tests, &before, "") else { return };
        let fakes = std::env::var("BKO_RESCUE_ASSUME_REACHABLE").unwrap() == "1";
        let mut sys = RealSys::new(dir.clone(), dir.clone());
        // Nothing listens on tcpmux's port.
        assert_eq!(sys.reachable("127.0.0.1", 1, 1000), fakes);
        let passwd = text(&fs::read("/etc/passwd").unwrap_or_default());
        let home = home_of(&passwd, fs::metadata(&dir).unwrap().uid()).unwrap_or("/elsewhere".into());
        assert_eq!(sys.known_hosts(), (!fakes).then(|| Path::new(&home).join(".ssh/known_hosts")));
        assert_eq!(RealSys::new(dir.clone(), dir.join("none")).known_hosts(), None);
    }

    #[test]
    fn a_server_is_reachable_when_it_takes_a_connection() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // (Tried again: a tenth of a second can be short on a loaded machine.)
        until("a connection in no time, which is 100 ms", || reachable("127.0.0.1", port, 0));
        assert!(!reachable("127.0.0.1", 1, 1000));
        assert!(!reachable(&"x".repeat(300), 1, 1000));
    }

    #[test]
    fn the_shell_is_announced_and_runs_until_it_exits() {
        // autorewritten
        let typed = "sleep 1\ncase $- in *i*) echo $((40 + 2))-said;; esac\nexit 5\n";
        let said = match alone(the_shell_is_announced_and_runs_until_it_exits, &[""], typed) {
            Ok(dir) => {
                RealSys::new(dir.clone(), dir).shell();
                return println!("back");
            }
            Err(said) => said,
        };
        let at = ["A shell.  Type exit to go back to bko-rescue.\n", "42-said\n", "back\n"].map(|s| said.find(s).unwrap_or_else(|| panic!("{s:?} not in {said:?}")));
        assert!(at.is_sorted(), "{said}");
    }

    #[test]
    fn the_shell_is_bash_only_with_our_start_up_file() {
        let at = |have: &[&str]| {
            let exists = |p: &str| have.contains(&p);
            (bash_at(exists), sh_at(exists))
        };
        let (linux, bsd) = ("/usr/lib/backotter/bashrc", "/usr/local/lib/backotter/bashrc");
        // Linux (/bin is a link to /usr/bin), FreeBSD, OpenBSD and DragonFly, NetBSD.
        assert_eq!(at(&["/bin/sh", "/bin/bash", "/usr/bin/bash", linux]), (Some(("/bin/bash", linux)), "/bin/sh"));
        assert_eq!(at(&["/bin/sh", "/usr/bin/bash", linux]).0, Some(("/usr/bin/bash", linux)));
        assert_eq!(at(&["/bin/sh", "/usr/local/bin/bash", bsd]).0, Some(("/usr/local/bin/bash", bsd)));
        assert_eq!(at(&["/bin/sh", "/usr/pkg/bin/bash", bsd]).0, Some(("/usr/pkg/bin/bash", bsd)));
        // No bash; a bash without the file (illumos, Haiku, an image from before it).
        assert_eq!(at(&["/bin/sh", bsd]), (None, "/bin/sh"));
        assert_eq!(at(&["/bin/sh", "/usr/bin/bash"]), (None, "/bin/sh"));
        assert_eq!(at(&["/bin/sh", "/bin/bash"]), (None, "/bin/sh"));
        // Android's sh; nothing found.
        assert_eq!(at(&["/system/bin/sh"]), (None, "/system/bin/sh"));
        assert_eq!(at(&[]), (None, "/bin/sh"));
        assert!(runs("/bin/sh") && !runs("/nowhere/bash") && !runs("/bin/false"));
    }

    #[test]
    fn files_are_looked_at_as_they_are() {
        // autorewritten
        let t = Scratch::new();
        let sys = t.sys();
        let (f, none) = (t.file("f", "0123456789"), t.path("none"));
        // Whole or not at all.
        assert_eq!([sys.read(&f, 10), sys.read(&f, 9), sys.read(&none, 9)], [Some(b"0123456789".to_vec()), None, None]);
        assert_eq!([sys.read_tail(&f, 3), sys.read_tail(&f, 99)], [Some(b"789".to_vec()), Some(b"0123456789".to_vec())]);
        assert_eq!([sys.read_tail(&none, 9), sys.read_tail(&t.0, 9)], [None, None]);
        // A link is there, whatever it names; what it names has the mark.
        let (link, dangling) = (t.path("link"), t.path("dangling"));
        symlink(&f, &link).unwrap();
        symlink(&none, &dangling).unwrap();
        assert_eq!([&f, &t.0, &dangling, &none].map(|p| sys.exists(p)), [true, true, true, false]);
        assert_eq!([sys.real_path(&link), sys.real_path(&dangling)], [fs::canonicalize(&f).ok(), None]);
        let m = fs::metadata(&f).unwrap();
        let mark = Some((m.dev(), m.ino(), 10));
        assert_eq!([&f, &link, &none, &t.0].map(|p| sys.file_mark(p)), [mark, mark, None, None]);
        // (Free room changes meanwhile; the fragment size doesn't.)
        assert_eq!(sys.room(&t.0).unwrap().1, free_room(&t.0).unwrap().1);
        assert!(sys.room(&none).is_none());
        assert_eq!(RealSys::new(t.path("base"), t.0.clone()).run_base(), t.path("base"));
        // The least that is a FAT's boot sector (pending.rs).
        let mut fat = [0; 512];
        for (at, b) in [(12, 2), (13, 1), (14, 1), (16, 1), (22, 1), (38, 0x28), (39, 7), (510, 0x55), (511, 0xaa)] {
            fat[at] = b;
        }
        assert_eq!([t.file("fat", fat), f].map(|p| sys.fat_id(&p).map(|id| id.serial)), [Some("0000-0007".to_string()), None]);
    }

    #[test]
    fn the_clock_and_a_sleep() {
        let mut sys = RealSys::new(PathBuf::new(), PathBuf::new());
        let secs = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (before, now, after) = (secs(), sys.now(), secs());
        assert!(before <= now && now <= after);
        let t0 = Instant::now();
        sys.sleep_ms(30);
        assert!(t0.elapsed() >= Duration::from_millis(30));
    }

    #[test]
    fn a_process_is_told_by_its_pid_and_start_time() {
        // autorewritten
        let t = Scratch::new();
        let sys = t.sys();
        // A name that moves the fields of /proc/PID/stat for a careless reader.
        let at = t.path("x) y (z");
        tool(&at, "read x");
        let mut c = Command::new(&at).stdin(Stdio::piped()).spawn().unwrap();
        let (pid, start) = (c.id(), sys.proc_start(c.id()));
        assert!(sys.alive(pid));
        if cfg!(target_os = "linux") {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let from_3 = stat.strip_prefix(&format!("{pid} (x) y (z) ")).unwrap();
            assert_eq!(start.as_deref(), from_3.split(' ').nth(22 - 3), "{stat}");
        } else {
            assert_eq!(start, None);
        }
        drop(c.stdin.take());
        c.wait().unwrap();
        assert!(!sys.alive(pid) && sys.proc_start(pid).is_none());
    }

    #[test]
    fn ports_and_partitions_are_the_kernels() {
        // autorewritten
        let t = Scratch::new();
        let (ports, parts) = (t.sys().ports(), t.sys().partitions());
        if !cfg!(target_os = "linux") {
            assert!(ports.is_none() && parts.is_empty());
            return;
        }
        assert_eq!(parts, super::super::pending::partitions_in(Path::new("/sys/block")));
        let net = Path::new("/sys/class/net");
        if !net.exists() {
            return;
        }
        let wired = |n: &String| {
            let [device, wireless, phy] = ["device", "wireless", "phy80211"].map(|f| net.join(n).join(f).exists());
            n != "lo" && device && !wireless && !phy
        };
        let want: Vec<String> = names(net).into_iter().filter(wired).collect();
        let ports = ports.unwrap();
        assert_eq!(ports.iter().map(|p| &p.name).collect::<Vec<_>>(), want.iter().collect::<Vec<_>>());
        let routes = fs::read_to_string("/proc/net/route").unwrap_or_default();
        for p in &ports {
            let carrier = fs::read_to_string(net.join(&p.name).join("carrier")).ok().map(|s| s == "1\n");
            assert_eq!((p.carrier, p.has_address), (carrier, Some(routes.contains(&format!("\n{}\t", p.name)))), "{}", p.name);
        }
    }

    // The session's files.

    #[test]
    fn a_wiped_file_is_zeros_and_gone() {
        // autorewritten
        let t = Scratch::new();
        for len in [0, 5, 4096, 10_000] {
            let f = t.file("f", vec![b'x'; len]);
            let seen = Seen::new(&f);
            wipe_file(&f);
            assert!(!f.exists() && seen.zeros(len), "{len}");
        }
        // Anything but a plain file is only unlinked.
        let ours = t.file("ours", "ours");
        symlink(&ours, t.path("link")).unwrap();
        wipe_file(&t.path("link"));
        assert_eq!(names(&t.0), ["ours"]);
        assert_eq!(fs::read(&ours).unwrap(), b"ours");
        // One that can't be written goes all the same.
        set_mode(&ours, 0o400);
        wipe_file(&ours);
        wipe_file(&ours);
        assert!(names(&t.0).is_empty());
    }

    /// The secrets go at keys_done; the session's other files stay.
    #[test]
    fn secrets_wiped_after_the_key_steps() {
        // autorewritten
        let t = Scratch::new();
        let secret = ["k0", "k12", "password", "recovery-password", "repo-url", "ssh-key"];
        let other = ["events-1", "host-key", "k", "k1234567", "keymap", "kx", "layout.json", "passwords", "x1"];
        for n in secret.iter().chain(&other) {
            t.file(n, "hunter2");
        }
        assert!(secret.iter().all(|n| is_secret_name(n)) && is_secret_name("k123456") && !other.iter().any(|n| is_secret_name(n)));
        assert_eq!(secret_files(&t.0), secret.map(|n| t.path(n)));
        let seen = Seen::new(&t.path("k0"));
        assert_eq!(wipe_secrets(&t.0), secret);
        assert!(seen.zeros(7), "wiped, not only unlinked");
        assert_eq!(names(&t.0), other);
        assert!(wipe_secrets(&t.0).is_empty() && secret_files(&t.0).is_empty());
        assert!(wipe_secrets(&t.path("none")).is_empty() && secret_files(&t.path("none")).is_empty());
    }

    #[test]
    fn a_directory_of_ours_is_real_private_and_ours() {
        // autorewritten
        let t = Scratch::new();
        let d = t.path("d");
        own_dir(&d, None).unwrap();
        assert_eq!(mode(&d), 0o700);
        let me = fs::metadata(&d).unwrap().uid();
        own_dir(&d, Some(me)).unwrap();
        let no = |p: &Path, uid: Option<u32>| own_dir(p, uid).unwrap_err().to_string();
        assert_eq!(no(&d, Some(me + 1)), format!("{} isn't bko-rescue's own (owner {me})", d.display()));
        for (bits, shown) in [(0o710, "710"), (0o701, "701"), (0o755, "755")] {
            set_mode(&d, bits);
            assert_eq!(no(&d, None), format!("{} can be read by others (mode {shown})", d.display()));
            assert_eq!(mode(&d), bits, "left as it is");
        }
        set_mode(&d, 0o700);
        let (link, file) = (t.path("link"), t.file("file", ""));
        symlink(&d, &link).unwrap();
        for p in [&link, &file] {
            assert_eq!(no(p, None), format!("{} is not a directory", p.display()));
        }
        assert_eq!(own_dir(&t.path("none/d"), None).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_session_is_new_and_private_whatever_the_umask() {
        // autorewritten
        let Ok(dir) = alone(a_session_is_new_and_private_whatever_the_umask, &["umask 777"], "") else { return };
        let base = dir.join("base");
        let pid = std::process::id();
        let a = Session::new(&base).unwrap();
        // A name that is taken is left alone, and the next one tried.
        let taken = base.join(format!("s-{pid}-1"));
        fs::create_dir(&taken).unwrap();
        set_mode(&taken, 0o700);
        let b = Session::new(&base).unwrap();
        assert_eq!([&a, &b].map(|s| s.dir.clone()), [0, 2].map(|n| base.join(format!("s-{pid}-{n}"))));
        assert_eq!([&base, &a.dir, &b.dir].map(|d| mode(d)), [0o700; 3]);
        assert!(a.keep.is_none() && a.path("x") == a.dir.join("x"));
        drop((a, b));
        assert_eq!(names(&base), [format!("s-{pid}-1")]);
        // A base others can read is refused, and nothing made in it.
        set_mode(&base, 0o755);
        assert!(Session::new(&base).is_err());
        assert_eq!(names(&base).len(), 1);
    }

    #[test]
    fn a_sessions_files_are_new_and_the_old_one_wiped() {
        // autorewritten
        let t = Scratch::new();
        let s = Session::new(&t.0).unwrap();
        type Make = fn(&Session) -> io::Result<PathBuf>;
        let makes: [(&str, &[u8], Make); 3] = [
            ("password", b"hunter2", |s| s.secret_file("password", &Secret::from_bytes(b"hunter2"))),
            ("strip", b"one\n\ntwo\n", |s| s.strip_file(&["o\nn\x1be".into(), String::new(), "two".into()])),
            ("layout.json", b"\x00{}\xff\n", |s| s.bytes_file("layout.json", b"\x00{}\xff\n")),
        ];
        for (name, want, make) in makes {
            // Made twice: typed again, say.
            fs::write(s.path(name), "old").unwrap();
            for old in [3, want.len()] {
                let seen = Seen::new(&s.path(name));
                let p = make(&s).unwrap();
                assert_eq!((&p, fs::read(&p).unwrap(), mode(&p)), (&s.path(name), want.to_vec(), 0o600));
                assert!(seen.zeros(old), "{name}: the old one wiped");
            }
        }
    }

    /// A write that fails part-way (a full RAM disk) leaves no file: here
    /// a limit on a file's length, 512 bytes or 1 KiB, as the shell counts.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_file_that_cant_be_written_whole_goes() {
        let Ok(dir) = alone(a_file_that_cant_be_written_whole_goes, &["trap '' XFSZ; ulimit -f 1"], "") else { return };
        let s = Session { dir: dir.clone(), keep: Some(None) };
        assert!(s.bytes_file("b", &[b'x'; 3000]).is_err());
        assert!(s.strip_file(&["x".repeat(3000)]).is_err());
        assert!(names(&dir).is_empty());
        assert!(s.bytes_file("b", b"x").is_ok(), "a short one fits");
    }

    #[test]
    fn a_sessions_directory_goes_but_no_mount_in_it() {
        // autorewritten
        let t = Scratch::new();
        let s = Session::new(&t.0).unwrap();
        let outside = t.file("outside", "not ours to wipe");
        // A directory of its own (the LUKS2 headers', h): its files too,
        // and a link in it is removed, not followed.
        for d in ["h", "h/h", "mnt", "mnt/x", "empty"] {
            fs::create_dir(s.path(d)).unwrap();
        }
        let seen = ["password", "h/luks2-header-a.img"].map(|f| {
            fs::write(s.path(f), "secret").unwrap();
            Seen::new(&s.path(f))
        });
        symlink(&outside, s.path("h/link")).unwrap();
        symlink(s.path("mnt"), s.path("link")).unwrap();
        // Any other directory (`mnt`, the stick's config partition, its
        // umount failed): never gone into, so its files are left; an
        // empty one goes.
        let left = ["mnt/x/system.json", "mnt/system.json", "h/h/deep"].map(|f| s.path(f));
        for f in &left {
            fs::write(f, "a layout").unwrap();
        }
        let dir = s.dir.clone();
        drop(s);
        assert_eq!((names(&dir), names(&dir.join("h"))), (vec!["h".to_string(), "mnt".into()], vec!["h".into()]));
        for f in &left {
            assert_eq!(fs::read(f).unwrap(), b"a layout", "{}", f.display());
        }
        assert!(seen.into_iter().all(|f| f.zeros(6)), "wiped, not only unlinked");
        assert_eq!(fs::read(&outside).unwrap(), b"not ours to wipe", "a link's target is left as it is");
    }

    #[test]
    fn a_session_stays_while_a_load_uses_it() {
        // autorewritten
        let t = Scratch::new();
        let gone = Sleeper::gone();
        for (keep, stays) in [(None, false), (Some(None), true), (Some(Some(std::process::id())), true), (Some(Some(gone)), false)] {
            let mut s = Session::new(&t.0).unwrap();
            s.bytes_file("k0", b"x").unwrap();
            s.keep = keep;
            let dir = s.dir.clone();
            drop(s);
            assert_eq!(dir.join("k0").exists(), stays, "{keep:?}");
            assert_eq!(dir.exists(), stays, "{keep:?}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_sessions_end_takes_its_host_keys_out_first() {
        // autorewritten
        let t = Scratch::new();
        let s = Session::new(&t.0).unwrap();
        let hosts = t.file("known_hosts", "a ssh-rsa AAAA\n");
        super::super::hostkey::add(&s.dir, 1, &hosts, "nas ssh-ed25519 BBBB", &[]).unwrap();
        assert!(fs::read_to_string(&hosts).unwrap().contains("nas"));
        let dir = s.dir.clone();
        drop(s);
        assert_eq!(fs::read_to_string(&hosts).unwrap(), "a ssh-rsa AAAA\n");
        assert!(!dir.exists());
    }
}
