//! `bko-holt luks-headers LAYOUT DIR --repo REPO ...`: the LUKS2 headers a
//! dump kept (`crate::luksheader`), fetched from the backup into DIR for
//! `load --luks-header-dir DIR` (holt-json.md, "bko-holt-luks-headers";
//! its open question 12, approved 2026-11-26).
//!
//! dump keeps each header as a file and its SHA-256 and size in
//! `storage.luks_headers`.  The backup tool keeps those files in the backup
//! itself, in the same snapshot as the files of the system, at
//! `REPO_DIR/FILE` (stick-config.md, "LUKS2 headers in the backup"): the
//! repository is encrypted, and a header backup (16 MiB or more) would
//! fill the stick's config partition.  So the stick carries the layout
//! only, and this reads each header back with the archiver's `dump` of
//! that one path, read-only toward the repository and every disk.  Each
//! is checked against the layout's size and SHA-256 before it is kept, and
//! written to a new 0600 file in DIR, a new 0700 directory: a header is key
//! material (with an old passphrase it opens the volume).  Any failure
//! leaves nothing: what was written is zeroed and removed, and DIR too.
//!
//! The backup tool runs the same command on the snapshot it just made, as
//! its read-back: the headers it holds are the ones its layout names.

use crate::json::{Obj, Value};
use crate::load::jsonout::{self, ErrorCode as E};
use crate::luksheader::HEADER_MAX;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where the backup keeps the kept headers, inside the snapshot of the
/// system (beside Qubes's raw volumes, `crate::qubes::RAW_DIR`).  load's
/// restore leaves the directory out of the tree it restores.
pub const REPO_DIR: &str = "/.bko-holt/luks-headers";

/// The directory `REPO_DIR` is in: the backup tool's own, not the system's
/// (Qubes's raw volumes are in it too).  load leaves it out of the restore
/// with the headers, unless raw volumes are under it.
pub const BKO_DIR: &str = "/.bko-holt";

/// The opener's document a stick backup of stacked disks keeps beside
/// system.json (`bko-stick-backup --add-file`, stick-stacks.md S4): a record
/// of how the backup was read, not of the system.  load leaves it out of
/// every restore, as it does system.json (stick-stacks.md E3).
pub const SOURCE_OPEN_PATH: &str = "/.bko-holt/source-open.json";

/// The archiver load runs unless --archiver says.
const DEFAULT_ARCHIVER: &str = "rustic-bko";

pub const USAGE: &str = "Usage: bko-holt luks-headers LAYOUT DIR --repo REPO|--repo-file FILE
                             [--password-file FILE] [--ssh-key FILE] [--snapshot ID] [--archiver PROGRAM]
                             [--json]

Fetches the LUKS2 headers the dump LAYOUT kept (storage.luks_headers: dump
--keep-luks-header, and Ubuntu Core's encrypted partitions always) from the
backup, where the backup tool keeps them (/.bko-holt/luks-headers/FILE in
the snapshot), into DIR, for `bko-holt load LAYOUT --luks-header-dir DIR`.
Each is read with the archiver's dump of that one file and checked against
the size and SHA-256 the dump recorded.  DIR must be a new directory in one
of bko-holt's own user that no one else may enter; it is made with mode
0700, and each header goes in it with mode 0600.  If any header can't be
fetched or isn't the dump's, nothing is left: DIR is removed.

  --repo REPO          the repository (as load's --repo)
  --repo-file FILE     instead: the file that holds a rest-server's address,
                       login included (as load's --repo-file)
  --password-file FILE its password (under --json, required: nothing asks;
                       without it the archiver asks on the terminal)
  --ssh-key FILE       the private key that logs in to an sftp repository's
                       server (as load's --ssh-key)
  --snapshot ID        the snapshot load restores (default latest)
  --archiver PROGRAM   rustic-bko (the default) or restic-bko
  --json               one JSON document on standard output
                       (`bko-holt-luks-headers`, docs/design/holt-json.md)
  -h, --help           show this help

It reads the repository only and writes no disk, so the dry-run lock
(BKO_HOLT_NO_COMMIT) allows it.

Exit status: 0 when every header is in DIR (none kept: DIR made, empty), 1
when the layout can't be read or a header can't be fetched or isn't the
dump's (nothing left), 2 for bad arguments or a DIR that isn't a new
directory in a private one.
";

/// One header `storage.luks_headers` names.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub device: String,
    pub label: Option<String>,
    pub file: String,
    /// The size dump recorded (absent in a dump from before it did).
    pub bytes: Option<u64>,
    pub sha256: String,
}

/// Whether FILE is a header file's name as dump makes them
/// (`luksheader::file_name)`: one name, no directory, nothing hidden.
pub fn file_ok(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 200
        && !file.starts_with('.')
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The headers LAYOUT (a dump) kept, each checked to be one this can
/// fetch: a device, a file name of dump's kind (no two the same), a
/// SHA-256, a size no bigger than a header can be.  Else why not.
pub fn entries(layout: &Value) -> Result<Vec<Entry>, String> {
    let list = match layout.at(&["storage", "luks_headers"]) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Arr(a)) => a,
        Some(_) => return Err("storage.luks_headers isn't a list".into()),
    };
    let mut out: Vec<Entry> = Vec::new();
    for (i, h) in list.iter().enumerate() {
        let at = format!("storage.luks_headers[{i}]");
        let device = h
            .get_str("device")
            .filter(|d| !d.is_empty())
            .ok_or_else(|| format!("{at} names no device"))?;
        let file = h
            .get_str("file")
            .ok_or_else(|| format!("{at} ({device}) names no file"))?;
        if !file_ok(file) {
            return Err(format!(
                "{at} ({device}): {file:?} isn't a header file's name as dump makes them"
            ));
        }
        if out.iter().any(|e| e.file == file) {
            return Err(format!("{at} ({device}): {file} is named twice"));
        }
        let sha256 = h.get_str("sha256").unwrap_or("");
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "{at} ({device}) has no SHA-256 to check its header by"
            ));
        }
        let bytes = match h.get("bytes") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64() {
                Some(n) if n > 0 && n <= HEADER_MAX => Some(n),
                _ => {
                    return Err(format!(
                        "{at} ({device}): its size isn't one a LUKS2 header can have (1 to {HEADER_MAX} bytes)"
                    ));
                }
            },
        };
        out.push(Entry {
            device: device.to_string(),
            label: h.get_str("label").map(str::to_string),
            file: file.to_string(),
            bytes,
            sha256: sha256.to_ascii_lowercase(),
        });
    }
    Ok(out)
}

/// The shared check: whether B is the header E names (its size, when the
/// dump recorded one, and its SHA-256).  None when it is, else why not.
pub fn check_bytes(e: &Entry, b: &[u8]) -> Option<String> {
    if let Some(n) = e.bytes.filter(|&n| n != b.len() as u64) {
        return Some(format!("{} bytes, and the dump kept {n}", b.len()));
    }
    if crate::bytes::sha256_hex(b) != e.sha256 {
        return Some("its SHA-256 isn't the one the dump recorded".into());
    }
    None
}

/// Where E is in the snapshot.
pub fn repo_path(file: &str) -> String {
    format!("{REPO_DIR}/{file}")
}

/// What to fetch, and from where.
#[derive(Debug, Clone)]
pub struct Fetch {
    pub repo: String,
    /// --repo-file FILE, whose address `repo` then only stands for
    /// (`crate::repofile`).
    pub repo_file: Option<String>,
    pub password_file: Option<String>,
    /// --ssh-key FILE: the key that logs in to an sftp repository's server
    /// (`crate::sftp`).
    pub ssh_key: Option<String>,
    pub snapshot: String,
    pub archiver: String,
    /// Standard input for the archiver: none under --json (nothing may
    /// ask), the terminal's in text mode.
    pub stdin_null: bool,
    /// The archiver's thread cap (load/archcap.rs): the command reads it
    /// from bko-holt's environment (`BKO_ARCHIVER_THREADS`, `env_cap`).
    pub archiver_threads: Option<u32>,
}

impl Fetch {
    /// Whether the archiver may ask for the password: text mode with no
    /// --password-file.  Its standard error is then the terminal's, not
    /// read, since restic-bko writes its prompt there (rustic-bko's goes
    /// to /dev/tty).
    pub fn asks(&self) -> bool {
        !self.stdin_null && self.password_file.is_none()
    }

    /// What names the repository to the archiver: its arguments and its
    /// variables (`crate::repofile::args`).
    fn repo_args(&self) -> (Vec<String>, Vec<(String, String)>) {
        crate::repofile::args(
            &self.archiver,
            "--repository",
            &self.repo,
            self.repo_file.as_deref(),
            self.ssh_key.as_deref(),
        )
    }

    /// The variables the archiver runs with: an sftp repository's
    /// (`crate::sftp`) or --repo-file's (`crate::repofile`), then the thread
    /// cap's (load/archcap.rs); none without any of these.
    pub fn env(&self) -> Vec<(String, String)> {
        let (_, mut env) = self.repo_args();
        env.extend(crate::load::archcap::env(self.archiver_threads));
        env
    }

    /// The cap bko-holt's environment names (`BKO_ARCHIVER_THREADS`,
    /// load/archcap.rs) for a command's `archiver_threads`: an invalid one
    /// is no cap here (these dumps are small).
    pub fn env_cap() -> Option<u32> {
        crate::load::archcap::from_env().ok().flatten()
    }

    /// The archiver's argv for one header: `ARCHIVER [-P PROFILE]
    /// --repository REPO [--password-file FILE] --no-progress dump
    /// SNAPSHOT:PATH` (restic's takes SNAPSHOT and PATH, and no profile:
    /// load/archprofile.rs), as load's raw volumes are read.  An sftp
    /// REPO is rustic-bko's `opendal:sftp`, its address in `env`.
    pub fn argv(&self, file: &str) -> Vec<String> {
        self.argv_path(&repo_path(file))
    }

    /// The archiver's argv for PATH in the snapshot (a `SNAPSHOT:SUBPATH`
    /// snapshot puts SUBPATH first): `snapshot-layout`'s system.json too.
    pub fn argv_path(&self, path: &str) -> Vec<String> {
        // autorewritten
        let mut pre = vec![self.archiver.clone()];
        pre.extend(crate::load::archprofile::args(&self.archiver));
        let (repo, _) = self.repo_args();
        pre.extend(repo);
        if let Some(p) = &self.password_file {
            pre.extend(["--password-file".to_string(), p.clone()]);
        }
        pre.push("--no-progress".into());
        crate::load::rawvol::dump_argv(&pre, &self.archiver, &self.snapshot, path)
    }
}

/// What the archiver said on standard error, in one short line: the line
/// after rustic's `Message:`, else its last `error` line, else the last
/// line that isn't its backtrace's (restic's `Fatal: ...`), at most 300
/// characters; then, in brackets, the cause those lines leave out
/// (`crate::sftp::archiver_cause`: ssh's reason an sftp login failed).
fn last_line(err: &[u8]) -> String {
    // autorewritten
    let text = String::from_utf8_lossy(err);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let message = || {
        let at = lines.iter().position(|l| *l == "Message:")?;
        lines[at + 1..].iter().find(|l| !l.is_empty())
    };
    let error = || lines.iter().rfind(|l| l.starts_with("error"));
    let last = || {
        let backtrace = |l: &str| l.to_ascii_lowercase().contains("backtrace");
        lines.iter().rfind(|l| !l.is_empty() && !backtrace(l))
    };
    let said = message().or_else(error).or_else(last);
    // Every URL's password, not only the first's (ext-audit 006), before
    // the cut.
    let redacted = |s: &str| crate::load::plan::text_repo_redacted(s).into_owned();
    let mut said = redacted(said.copied().unwrap_or(""));
    if let Some((cut, _)) = said.char_indices().nth(300) {
        said.truncate(cut);
        said.push('…');
    }
    match crate::sftp::archiver_cause(&text).map(|cause| redacted(&cause)) {
        Some(cause) if said.is_empty() => cause,
        Some(cause) if !said.contains(&cause) => format!("{said} ({cause})"),
        _ => said,
    }
}

/// What was read; or what there was of it, for the caller to wipe, and why
/// there's no more.  (Empty from `take_pieces`: TO got the pieces.)
type Captured = Result<Vec<u8>, (Vec<u8>, String)>;

/// The buffer's first size: the header's, or this much when the dump
/// recorded none (it then grows, each old copy zeroed).
const FIRST_READ: usize = 1 << 20;

/// At most MAX bytes and one more of R, in a buffer that never leaves a
/// copy of what it held.
fn read_capped(r: &mut impl Read, max: u64) -> Captured {
    // autorewritten
    let cap = usize::try_from(max.saturating_add(1)).unwrap_or(usize::MAX);
    let mut body = empty_buffer(cap.min(FIRST_READ)).map_err(|why| (Vec::new(), why))?;
    let mut chunk = [0u8; 65536];
    let read = fill(&mut body, cap, r, &mut chunk);
    crate::recovery::zeroize_bytes(&mut chunk);
    match read {
        Ok(()) => Ok(body),
        Err(why) => Err((body, why)),
    }
}

/// R's bytes put in BODY, by way of CHUNK, until R ends or BODY has CAP of
/// them; else why not (a read failed, or there was no memory).  A `Vec` that
/// grows by itself leaves its old copy in memory: here each regrowth copies
/// into a new buffer and zeroes the old one.
fn fill(body: &mut Vec<u8>, cap: usize, r: &mut impl Read, chunk: &mut [u8]) -> Result<(), String> {
    // autorewritten
    while body.len() < cap {
        let want = chunk.len().min(cap - body.len());
        let n = match r.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("its output couldn't be read: {e}")),
        };
        let needed = body.len() + n;
        if needed > body.capacity() {
            let doubled = body.capacity().saturating_mul(2);
            let mut bigger = empty_buffer(doubled.max(needed).min(cap))?;
            bigger.extend_from_slice(body);
            crate::recovery::zeroize_bytes(body);
            *body = bigger;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(())
}

/// A buffer with room for SIZE bytes.  An allocation that fails is an
/// error, not an abort.
fn empty_buffer(size: usize) -> Result<Vec<u8>, String> {
    let mut buffer = Vec::new();
    match buffer.try_reserve_exact(size) {
        Ok(()) => Ok(buffer),
        Err(_) => Err("no memory for what it wrote".into()),
    }
}

/// What R gives to its end, the last 16 KiB of it kept (an archiver's
/// standard error), whole lines only: a line the cut split is dropped, as
/// its rest could be a repository URL's password without the `SCHEME://`
/// `last_line`'s redaction looks for.  A read `EINTR` broke off is retried
/// (ext-audit 010), any other read error ends it.
fn tail_of(r: &mut impl Read) -> Vec<u8> {
    // autorewritten
    const KEEP: usize = 16384;
    let mut kept = Vec::new();
    let mut buf = [0u8; 4096];
    // Whether the last cut fell inside a line.
    let mut split = false;
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > KEEP {
            let cut = kept.len() - KEEP;
            split = kept[cut - 1] != b'\n';
            kept.drain(..cut);
        }
    }
    if split {
        let newline = kept.iter().position(|&b| b == b'\n');
        kept.drain(..newline.map_or(kept.len(), |i| i + 1));
    }
    kept
}

/// A piece of a command's output; an empty one at its end.
type Piece = std::io::Result<Vec<u8>>;

/// PIPE to its end, or until nobody takes the pieces any more.
fn send_pieces(pipe: &mut impl Read, to: &std::sync::mpsc::SyncSender<Piece>) {
    // autorewritten
    let mut buf = vec![0; 1 << 16];
    loop {
        let piece = match pipe.read(&mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            read => read.map(|n| buf[..n].to_vec()),
        };
        let last = piece.as_ref().map_or(true, Vec::is_empty);
        if to.send(piece).is_err() || last {
            return;
        }
    }
}

/// The pieces of OF, each given to TO, for LIMIT from now, or (LATE) from the
/// first of them.  None: that wasn't time enough.
fn take_pieces(
    of: &std::sync::mpsc::Receiver<Piece>,
    limit: Duration,
    late: bool,
    to: &mut dyn FnMut(&[u8]),
) -> Option<Captured> {
    // autorewritten
    let gone = |_| Err(std::io::ErrorKind::BrokenPipe.into());
    let mut first = late.then(|| of.recv().unwrap_or_else(gone));
    let end = Instant::now() + limit;
    loop {
        let piece = if let Some(piece) = first.take() {
            piece
        } else {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            of.recv_timeout(left).ok()?
        };
        match piece {
            Ok(p) if p.is_empty() => return Some(Ok(p)),
            Ok(p) => to(&p),
            Err(e) => return Some(Err((Vec::new(), e.to_string()))),
        }
    }
}

/// Why a dump wasn't the file: the archiver failed (or couldn't be read:
/// WHY, and SAID, the archiver's own last line, empty when it said none
/// or wasn't read), or it wrote more than MAX.
#[derive(Debug, PartialEq)]
pub(crate) enum DumpFailed {
    Fetch { why: String, said: String },
    TooBig(String),
}

impl DumpFailed {
    fn fetch(why: String) -> DumpFailed {
        DumpFailed::Fetch {
            why,
            said: String::new(),
        }
    }
}

/// Runs ARGV, with ENV's variables, and reads at most MAX bytes of its
/// standard output: the bytes, or why not.  ASKS: its standard error is the
/// terminal's (it may ask for the password there), not read.
pub(crate) fn run_dump(
    argv: &[String],
    env: &[(String, String)],
    max: u64,
    stdin_null: bool,
    asks: bool,
) -> Result<Vec<u8>, DumpFailed> {
    run_dump_within(argv, env, max, stdin_null, asks, None)
}

/// `run_dump`, ended and given up where there's a LIMIT and its output
/// hasn't ended by then.
pub(crate) fn run_dump_within(
    argv: &[String],
    env: &[(String, String)],
    max: u64,
    stdin_null: bool,
    asks: bool,
    limit: Option<Duration>,
) -> Result<Vec<u8>, DumpFailed> {
    // autorewritten
    use std::process::ChildStdout;
    let mut archiver = Archiver::prepare(argv, env)?;
    let Some(limit) = limit else {
        let mut running = archiver.start(stdin_null, asks)?;
        let read = match running.child.stdout.take() {
            Some(mut pipe) => read_capped(&mut pipe, max),
            None => Ok(Vec::new()),
        };
        return running.finish(read, max, None);
    };
    // Where there's a LIMIT, its output has a thread of its own too, as its
    // standard error has: given up, both are left behind with what still has
    // the pipes (a program the archiver ran).
    let (to, output) = std::sync::mpsc::channel();
    let reader = pipe_thread(&archiver.prog, move |mut pipe: ChildStdout| {
        let _ = to.send(read_capped(&mut pipe, max));
    })?;
    let mut running = archiver.start(stdin_null, asks)?;
    let Some(pipe) = running.child.stdout.take() else {
        return running.finish(Ok(Vec::new()), max, Some(limit));
    };
    let _ = reader.with(Some(pipe));
    match output.recv_timeout(limit) {
        Ok(read) => running.finish(read, max, Some(limit)),
        Err(_) => Err(running.give_up("gave no answer in", limit)),
    }
}

/// `run_dump`, each piece of its output given to TO as it comes, and none
/// kept; ended and given up where its output hasn't ended after LIMIT.
/// (ASKS: counted from its first output, as someone may be typing until then.)
pub(crate) fn run_dump_to(
    argv: &[String],
    env: &[(String, String)],
    stdin_null: bool,
    asks: bool,
    limit: Duration,
    to: &mut dyn FnMut(&[u8]),
) -> Result<(), DumpFailed> {
    // autorewritten
    use std::process::ChildStdout;
    let mut archiver = Archiver::prepare(argv, env)?;
    // A few pieces at a time, so that none pile up.
    let (piece_to, pieces) = std::sync::mpsc::sync_channel(4);
    let reader = pipe_thread(&archiver.prog, move |mut pipe: ChildStdout| {
        send_pieces(&mut pipe, &piece_to);
    })?;
    let mut running = archiver.start(stdin_null, asks)?;
    // MAX is 0 below: none of it is kept.
    let Some(pipe) = running.child.stdout.take() else {
        return running.finish(Ok(Vec::new()), 0, Some(limit)).map(|_| ());
    };
    let _ = reader.with(Some(pipe));
    match take_pieces(&pieces, limit, asks, to) {
        Some(read) => running.finish(read, 0, Some(limit)).map(|_| ()),
        None => Err(running.give_up("wasn't done after", limit)),
    }
}

/// A thread that reads a pipe of PROG's with WORK, once it is given one.
/// Made before PROG is started: without a thread nothing runs.
fn pipe_thread<P: Send + 'static>(
    prog: &str,
    work: impl FnOnce(P) + Send + 'static,
) -> Result<crate::sys::Aside<P, ()>, DumpFailed> {
    crate::sys::Aside::new(work)
        .map_err(|e| DumpFailed::fetch(format!("{prog} wasn't started: no thread for it: {e}")))
}

/// What an archiver needs, from before its start until it's done.
struct Archiver<'a> {
    prog: String,
    env: &'a [(String, String)],
    /// Reads its standard error, whose end (`tail_of`) then comes to `err`;
    /// nothing comes when that is the terminal's.  None once it was started.
    err_reader: Option<crate::sys::Aside<std::process::ChildStderr, ()>>,
    err: std::sync::mpsc::Receiver<Vec<u8>>,
    /// --repo-file's address (`crate::repofile`).
    address: Option<crate::repofile::Address>,
    /// Its argv, and the empty profile for rustic-bko (load/archprofile.rs),
    /// kept until it is done: dropping this can remove that file.
    ready: crate::load::archprofile::Ready,
}

impl<'a> Archiver<'a> {
    fn prepare(argv: &[String], env: &'a [(String, String)]) -> Result<Self, DumpFailed> {
        // autorewritten
        let ready = crate::load::archprofile::ready(argv).map_err(DumpFailed::fetch)?;
        let Some(prog) = ready.argv.first().cloned() else {
            return Err(DumpFailed::fetch("no archiver".into()));
        };
        let address = crate::repofile::for_env(env).map_err(DumpFailed::fetch)?;
        // Standard error in a thread of its own, so a full pipe there can't
        // stop the dump.
        let (to, err) = std::sync::mpsc::channel();
        let err_reader = pipe_thread(&prog, move |mut pipe| {
            let _ = to.send(tail_of(&mut pipe));
        })?;
        Ok(Archiver {
            prog,
            env,
            err_reader: Some(err_reader),
            err,
            address,
            ready,
        })
    }

    fn start(&mut self, stdin_null: bool, asks: bool) -> Result<Running<'_>, DumpFailed> {
        // autorewritten
        use std::process::{Command, Stdio};
        let masters = crate::sftp::Masters::for_env(self.env);
        let mut command = Command::new(&self.prog);
        masters.set(&mut command);
        // The archiver's thread cap, when ENV names one (load/archcap.rs).
        crate::load::archcap::pin(&mut command, self.env);
        command
            .args(&self.ready.argv[1..])
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdout(Stdio::piped())
            .stderr(if asks {
                Stdio::inherit()
            } else {
                Stdio::piped()
            });
        if let Some(address) = &self.address {
            address.set(&mut command);
        }
        if stdin_null {
            command.stdin(Stdio::null());
        }
        let mut child = command
            .spawn()
            .map_err(|e| DumpFailed::fetch(format!("{} couldn't be started: {e}", self.prog)))?;
        if let Some(reader) = self.err_reader.take() {
            let _ = reader.with(child.stderr.take());
        }
        Ok(Running {
            child,
            _masters: masters,
            archiver: self,
        })
    }
}

/// An archiver that was started.
struct Running<'a> {
    child: std::process::Child,
    /// An sftp repository's ssh masters (`crate::sftp::Masters`), ended when
    /// this is dropped: after the archiver, as they carry its connection.
    _masters: crate::sftp::Masters,
    /// Borrowed, so that its profile goes last: after the masters, and after
    /// the caller's receiver of the output, if it has one.  With that gone,
    /// `send_pieces` stops at its next piece, which closes the pipe a program
    /// the archiver left behind may write to; `read_capped` reads on.
    archiver: &'a Archiver<'a>,
}

impl Running<'_> {
    /// Waits for its end, its output read: READ, when that is no more than
    /// MAX bytes and it did well, else why not (READ's bytes wiped).  Its
    /// standard error is waited for no longer than LIMIT, where there's one:
    /// a program the archiver ran may still have that pipe.
    fn finish(
        mut self,
        read: Result<Vec<u8>, (Vec<u8>, String)>,
        max: u64,
        limit: Option<Duration>,
    ) -> Result<Vec<u8>, DumpFailed> {
        // autorewritten
        let (mut body, unread) = match read {
            Ok(body) => (body, None),
            Err((body, why)) => (body, Some(why)),
        };
        let too_big = body.len() as u64 > max;
        // Stopped before its end (more than the dump kept, or a read that
        // failed): killed, so the wait can't block on an archiver still
        // writing.
        if too_big || unread.is_some() {
            let _ = self.child.kill();
        }
        let status = self.child.wait();
        let err = match limit {
            Some(limit) => self.archiver.err.recv_timeout(limit).unwrap_or_default(),
            None => self.archiver.err.recv().unwrap_or_default(),
        };
        let err = match &self.archiver.address {
            Some(address) => address.scrub(&err),
            None => err,
        };
        let prog = &self.archiver.prog;
        let failed = match (unread, status) {
            (Some(why), _) => DumpFailed::fetch(format!("{prog}: {why}")),
            _ if too_big => DumpFailed::TooBig(format!("{prog} wrote more than {max} bytes")),
            (None, Err(e)) => DumpFailed::fetch(format!("{prog}: {e}")),
            (None, Ok(status)) if status.success() => return Ok(body),
            (None, Ok(status)) => ended_badly(prog, status, last_line(&err)),
        };
        crate::recovery::zeroize_bytes(&mut body);
        Err(failed)
    }

    /// Ends it, as its output hasn't ended within LIMIT, and says HOW that
    /// went.  What still has its pipes (a program the archiver ran) is left
    /// behind, and so are the threads that read them.
    fn give_up(mut self, how: &str, limit: Duration) -> DumpFailed {
        end(&mut self.child);
        let prog = &self.archiver.prog;
        DumpFailed::fetch(format!("{prog} {how} {} s", limit.as_secs()))
    }
}

/// PROG ran and failed.  SAID is what `last_line` made of its standard
/// error: it can be empty.
fn ended_badly(prog: &str, status: std::process::ExitStatus, said: String) -> DumpFailed {
    // autorewritten
    let how = match status.code() {
        Some(code) => format!("exited {code}"),
        None => "was killed by a signal".to_string(),
    };
    let why = if said.is_empty() {
        format!("{prog} {how}")
    } else {
        format!("{prog} {how}: {said}")
    };
    DumpFailed::Fetch { why, said }
}

/// Ends CHILD: with SIGTERM first, as restic then takes its lock off the
/// repository.  Not waited for once it's killed: asleep in the kernel (a
/// dead NFS server) it outlives that.
fn end(child: &mut std::process::Child) {
    // autorewritten
    if let Ok(pid) = i32::try_from(child.id()) {
        crate::sys::send_signal(pid, crate::sys::SIGTERM);
    }
    let asked = Instant::now();
    while !matches!(child.try_wait(), Ok(Some(_))) && asked.elapsed() < crate::sys::KILL_GRACE {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.try_wait();
}

/// Every file written so far, zeroed and removed, then DIR.
fn undo(dir: &Path, written: &[(PathBuf, usize)]) {
    for (path, len) in written {
        // Removed even if it couldn't be zeroed.
        let _ = zero_file(path, *len);
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir(dir);
}

/// Writes LEN zeros over what PATH holds, in place (no truncating: that
/// would free the blocks with the header still in them), and syncs them.
fn zero_file(path: &Path, len: usize) -> std::io::Result<()> {
    // autorewritten
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let zeros = vec![0u8; len.min(1 << 20)];
    let mut left = len;
    let mut wrote = Ok(());
    while left > 0 && wrote.is_ok() {
        let n = left.min(zeros.len());
        wrote = file.write_all(&zeros[..n]);
        left -= n;
    }
    // What was zeroed before a write failed is synced too.
    file.sync_all().and(wrote)
}

/// Fetches the headers ENTRIES name into DIR (checked by the caller to be
/// a new path in a private directory): each file's row for the document,
/// else the refusal's code and why (nothing left in DIR, DIR gone).
pub fn fetch(entries: &[Entry], dir: &Path, f: &Fetch) -> Result<Vec<Value>, (E, String)> {
    // autorewritten
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    // The mode twice: the umask can take bits off mkdir's.
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .and_then(|()| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)))
        .map_err(|e| (E::CopyFailed, format!("{}: {e}", dir.display())))?;
    let mut written = Vec::new();
    let mut rows = Vec::new();
    for e in entries {
        let path = dir.join(&e.file);
        match fetch_one(e, &path, f) {
            Ok((row, len)) => {
                rows.push(row);
                written.push((path, len));
            }
            Err(refused) => {
                undo(dir, &written);
                return Err(refused);
            }
        }
    }
    Ok(rows)
}

/// Fetches the header E names into PATH, a new file: its row and its size,
/// else the refusal's code and why (the bytes wiped, and no file made).
fn fetch_one(e: &Entry, path: &Path, f: &Fetch) -> Result<(Value, usize), (E, String)> {
    // autorewritten
    let argv = f.argv(&e.file);
    // What the archiver's dump was given: SNAPSHOT:PATH (rustic's),
    // or SNAPSHOT PATH (restic's).
    let from = match argv.iter().rposition(|a| a == "dump") {
        Some(dump) => argv[dump + 1..].join(" "),
        None => String::new(),
    };
    let what = format!("{}'s LUKS2 header ({from})", e.device);
    let max = e.bytes.unwrap_or(HEADER_MAX);
    let mut body =
        run_dump(&argv, &f.env(), max, f.stdin_null, f.asks()).map_err(|failed| match failed {
            DumpFailed::TooBig(why) => (E::HeaderMismatch, format!("{what}: {why}")),
            DumpFailed::Fetch { why, .. } => (E::HeaderFetchFailed, format!("{what}: {why}")),
        })?;
    if let Some(why) = check_bytes(e, &body) {
        crate::recovery::zeroize_bytes(&mut body);
        return Err((
            E::HeaderMismatch,
            format!(
                "{what} isn't the header the dump kept: {why} (a snapshot other than the one the layout was dumped with?)"
            ),
        ));
    }
    let wrote = crate::recoverycmd::write_new(path, &body);
    crate::recovery::zeroize_bytes(&mut body);
    wrote.map_err(|err| (E::CopyFailed, format!("{what}: {}: {err}", path.display())))?;
    let row = Obj::new()
        .set("device", e.device.as_str())
        .set("label", e.label.clone())
        .set("file", e.file.as_str())
        .set("path", path.display().to_string())
        .set("from", from)
        .set("bytes", body.len())
        .set("sha256", e.sha256.as_str())
        .build();
    Ok((row, body.len()))
}

/// `bko-holt luks-headers ARGS`: the exit status.
pub fn main(args: &[String]) -> u8 {
    const VALUE_FLAGS: &[&str] = &[
        "--repo",
        "--repo-file",
        "--password-file",
        "--ssh-key",
        "--snapshot",
        "--archiver",
    ];
    if jsonout::asks_for_help(args, VALUE_FLAGS) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, VALUE_FLAGS).is_some();
    let refuse = |exit: u8, code: E, line: String| -> u8 {
        if json {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        if exit == 2 && code == E::BadArgs {
            eprintln!("{line}\n\n{USAGE}");
        } else {
            eprintln!("{line}");
        }
        exit
    };
    if let Some(e) = jsonout::schema_error(args, VALUE_FLAGS) {
        return refuse(2, E::SchemaUnknown, format!("bko-holt luks-headers: {e}"));
    }
    let mut pos: Vec<String> = Vec::new();
    let mut repo = None;
    let mut repo_file = None;
    let mut password_file = None;
    let mut ssh_key = None;
    let mut snapshot = None;
    let mut archiver = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            a if jsonout::is_json_flag(a) => continue,
            "--repo" => &mut repo,
            "--repo-file" => &mut repo_file,
            "--password-file" => &mut password_file,
            "--ssh-key" => &mut ssh_key,
            "--snapshot" => &mut snapshot,
            "--archiver" => &mut archiver,
            a if a.starts_with('-') => {
                return refuse(
                    2,
                    E::BadArgs,
                    format!("bko-holt luks-headers: unknown argument {a:?}"),
                );
            }
            _ => {
                pos.push(a.clone());
                continue;
            }
        };
        match it.next() {
            Some(v) if slot.is_none() => *slot = Some(v.clone()),
            Some(_) => {
                return refuse(
                    2,
                    E::BadArgs,
                    format!("bko-holt luks-headers: {a} is given twice"),
                );
            }
            None => {
                return refuse(
                    2,
                    E::BadArgs,
                    format!("bko-holt luks-headers: {a} needs a value"),
                );
            }
        }
    }
    let [layout_path, dir] = pos.as_slice() else {
        return refuse(
            2,
            E::BadArgs,
            "bko-holt luks-headers: give the layout and the directory to fetch its headers into"
                .into(),
        );
    };
    let what = "the headers are fetched from";
    let repo = match crate::repofile::chosen(repo, repo_file.as_deref(), json, what) {
        Ok(r) => r,
        Err(e) => return refuse(2, E::BadArgs, format!("bko-holt luks-headers: {e}")),
    };
    let archiver = archiver.unwrap_or_else(|| DEFAULT_ARCHIVER.to_string());
    if let Some(why) = crate::sftp::args_refused(&archiver, Some(&repo), ssh_key.as_deref(), json) {
        return refuse(2, E::BadArgs, format!("bko-holt luks-headers: {why}"));
    }
    if json {
        // Nothing asks under --json, and the password file is checked as
        // load checks it (holt-json.md, "Secrets" 4).
        let Some(p) = &password_file else {
            return refuse(2, E::BadArgs, "bko-holt luks-headers: --repo: give the repository's password with --password-file FILE (under --json nothing asks for it)".into());
        };
        if let Some((_, why)) =
            crate::load::plan::key_file_unsafe(&crate::sys::Sys::host(), p, false)
        {
            return refuse(
                2,
                E::BadArgs,
                format!(
                    "bko-holt luks-headers: --password-file {p}: {why}; under --json it must be a private file of bko-holt's own user"
                ),
            );
        }
    }
    if !Path::new(dir).is_absolute() {
        return refuse(
            2,
            E::OutUnsafe,
            "bko-holt luks-headers: DIR isn't an absolute path".into(),
        );
    }
    if let Some(why) = crate::recoverycmd::out_unsafe(dir) {
        let why = why.replace("OUT must be a new file", "DIR must be a new directory");
        return refuse(
            2,
            E::OutUnsafe,
            format!("bko-holt luks-headers: {dir}: {why}"),
        );
    }
    // No core dumps: the archiver holds the repository's key, and this
    // process each header (Secrets, item 10).
    crate::sys::no_core_dumps();
    let say = |what: String| format!("bko-holt luks-headers: {what}");
    let text = match crate::bytes::read_to_string_bounded(Path::new(layout_path), crate::LAYOUT_MAX)
    {
        Ok(t) => t,
        Err(e) => return refuse(1, E::LayoutUnreadable, say(format!("{layout_path}: {e}"))),
    };
    let v = match crate::json::parse(&text) {
        Ok(v) => v,
        Err(e) => {
            return refuse(
                1,
                E::LayoutNotJson,
                say(format!("{layout_path}: not JSON ({e})")),
            );
        }
    };
    if let Err(e) = crate::load::layout::Layout::from_json(v.clone()) {
        return refuse(1, E::LayoutRefused, say(format!("{layout_path}: {e}")));
    }
    let list = match entries(&v) {
        Ok(l) => l,
        Err(e) => return refuse(1, E::LayoutRefused, say(format!("{layout_path}: {e}"))),
    };
    let snapshot = snapshot.unwrap_or_else(|| "latest".to_string());
    let f = Fetch {
        repo,
        repo_file,
        password_file,
        ssh_key,
        snapshot: snapshot.clone(),
        archiver,
        stdin_null: json,
        archiver_threads: Fetch::env_cap(),
    };
    match fetch(&list, Path::new(dir), &f) {
        Ok(rows) => {
            if json {
                let doc = jsonout::header("bko-holt-luks-headers")
                    .set("layout", layout_path.as_str())
                    .set("dir", dir.as_str())
                    .set("snapshot", snapshot.as_str())
                    .set("repo_dir", REPO_DIR)
                    .set("headers", rows)
                    .build();
                jsonout::write_stdout(&jsonout::line(&doc));
            } else if rows.is_empty() {
                println!("{layout_path} kept no LUKS2 header: {dir} is empty");
            } else {
                for r in &rows {
                    println!(
                        "{}: {}'s LUKS2 header, {} bytes, the dump's SHA-256",
                        r.get_str("path").unwrap_or(""),
                        r.get_str("device").unwrap_or(""),
                        r.get_u64("bytes").unwrap_or(0)
                    );
                }
            }
            0
        }
        Err((code, line)) => refuse(1, code, say(line)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt;

    /// A listing too slow for its limit is given up, whether nothing comes or
    /// it only goes on; one read in time is given whole.
    #[test]
    fn a_listing_has_a_time_limit() {
        let run = |script: &str, limit: u64| {
            let argv = ["/bin/sh", "-c", script].map(String::from);
            let mut got = 0;
            let began = Instant::now();
            let r = run_dump_to(
                &argv,
                &[],
                true,
                false,
                Duration::from_millis(limit),
                &mut |b| got += b.len(),
            );
            assert!(began.elapsed() < Duration::from_secs(20), "{script}");
            (r.is_ok(), got)
        };
        assert_eq!(run("echo x; exec sleep 60", 500), (false, 2));
        assert!(!run("exec yes", 500).0);
        assert_eq!(run("head -c 3000000 /dev/zero", 15000), (true, 3_000_000));
        assert_eq!(run("echo x; exit 3", 15000), (false, 2));
    }

    /// An sftp repository's run (`OPENDAL_ENDPOINT` in its variables) gets
    /// a state directory of its own for opendal's ssh masters
    /// (crate::sftp::Masters), there while it runs and gone after, even
    /// when the run is killed for writing too much.
    #[test]
    fn an_sftp_dumps_masters_dir_is_its_own() {
        let env = [("OPENDAL_ENDPOINT".to_string(), "ssh://nas:22".to_string())];
        let sh = |script: &str| vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];
        let out = run_dump(
            &sh("test -d \"$XDG_STATE_HOME\" && printf %s \"$XDG_STATE_HOME\""),
            &env,
            4096,
            true,
            false,
        )
        .unwrap();
        let d = String::from_utf8(out).unwrap();
        assert!(d.starts_with('/'), "{d}");
        assert!(!Path::new(&d).exists(), "{d}");
        // Killed over its cap: gone too.
        let t = TempDir::new("luksfetch-masters");
        let said = t.path().join("dir");
        let script = format!(
            "printf %s \"$XDG_STATE_HOME\" > {}; exec yes",
            said.display()
        );
        assert!(matches!(
            run_dump(&sh(&script), &env, 64, true, false),
            Err(DumpFailed::TooBig(_))
        ));
        let d = std::fs::read_to_string(&said).unwrap();
        assert!(d.starts_with('/') && !Path::new(&d).exists(), "{d}");
    }

    /// The archiver's standard error is read to its end through `EINTR`
    /// (ext-audit 010), its last 16 KiB kept; another read error ends it.
    #[test]
    fn tail_of_retries_eintr() {
        struct R(Vec<std::io::Result<Vec<u8>>>);
        impl Read for R {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.0.pop() {
                    None => Ok(0),
                    Some(Ok(b)) => {
                        buf[..b.len()].copy_from_slice(&b);
                        Ok(b.len())
                    }
                    Some(Err(e)) => Err(e),
                }
            }
        }
        let eintr = || Err(std::io::ErrorKind::Interrupted.into());
        let mut r = R(vec![
            Ok(b"cd".to_vec()),
            eintr(),
            eintr(),
            Ok(b"ab".to_vec()),
        ]);
        assert_eq!(tail_of(&mut r), b"abcd");
        let other = Err(std::io::ErrorKind::BrokenPipe.into());
        let mut r = R(vec![Ok(b"cd".to_vec()), other, Ok(b"ab".to_vec())]);
        assert_eq!(tail_of(&mut r), b"ab");
        // Lines of 4096 bytes, the newline theirs: the last 4 whole.
        let mut r = R((0..5)
            .map(|_| Ok([vec![b'x'; 4095], vec![b'\n']].concat()))
            .collect());
        assert_eq!(tail_of(&mut r).len(), 16384);
    }

    /// A line the 16 KiB cut split is left out of what `tail_of` keeps: its
    /// rest (`er:s3cret@nas/r`) has no `SCHEME://` for the redaction to see,
    /// so `last_line` would have shown the password (ext-audit 006).
    #[test]
    fn tail_of_drops_the_line_its_cut_split() {
        let url = "unable to open rest:https://user:s3cret@nas/r\n";
        // The cut falls inside the URL, after `https://us`; blank lines
        // after it, so the split line would be `last_line`'s.
        let k = url.find("er:s3cret").unwrap();
        let blank = vec![b'\n'; 16384 - (url.len() - k)];
        let input = [vec![b'x'; 100], url.as_bytes().to_vec(), blank].concat();
        let before = &input[input.len() - 16384..];
        assert!(
            last_line(before).contains("s3cret"),
            "the case is the leak's"
        );
        let kept = tail_of(&mut std::io::Cursor::new(input));
        assert!(
            kept.iter().all(|&b| b == b'\n'),
            "{}",
            String::from_utf8_lossy(&kept)
        );
        assert_eq!(last_line(&kept), "");
        // A cut at a line's start keeps that line.
        let mut r = std::io::Cursor::new(
            [
                vec![b'z'; 99],
                b"\n".to_vec(),
                vec![b'w'; 16383],
                b"\n".to_vec(),
            ]
            .concat(),
        );
        assert_eq!(tail_of(&mut r).len(), 16384);
    }

    fn h(file: &str, body: &[u8]) -> Value {
        Obj::new()
            .set("device", "vda5")
            .set("luks_uuid", "u")
            .set("label", "ubuntu-data-enc")
            .set("file", file)
            .set("written_to", format!("/run/bko-holt/luks-headers/{file}"))
            .set("bytes", body.len())
            .set("sha256", crate::bytes::sha256_hex(body))
            .build()
    }

    fn layout(hs: Vec<Value>) -> Value {
        let mut v =
            crate::json::parse(r#"{"format": "bko-holt", "schema": 1, "storage": {}}"#).unwrap();
        v.at_mut(&["storage"]).unwrap().put("luks_headers", hs);
        v
    }

    /// A private directory, and in it an archiver: a shell script that
    /// logs its argv, then writes the file named by the dump argument's
    /// basename from FILES, or fails as rustic does.
    fn rig() -> (TempDir, PathBuf, PathBuf) {
        let d = TempDir::new("luksfetch");
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let files = d.path().join("files");
        std::fs::create_dir(&files).unwrap();
        let arch = d.path().join("rustic-bko");
        std::fs::write(
            &arch,
            format!(
                "#!/bin/sh\nif [ \"$1\" = -P ]; then if [ -f \"$2\" ] && [ ! -s \"$2\" ]; then echo profile:empty; else echo profile:bad; fi >> '{log}'; fi\nprintf '%s\\n' \"$@\" >> '{log}'\nfor a; do last=$a; done\nf='{files}'/\"${{last##*/}}\"\n[ -f \"$f\" ] || {{ echo 'error: path not found in snapshot' >&2; exit 1; }}\ncat \"$f\"\n",
                log = d.path().join("argv").display(),
                files = files.display()
            ),
        )
        .unwrap();
        crate::testutil::executable(&arch);
        (d, files, arch)
    }

    fn fetcher(arch: &Path, snapshot: &str) -> Fetch {
        Fetch {
            repo: "sftp://nas/bko".into(),
            repo_file: None,
            password_file: Some("/k/pw".into()),
            ssh_key: None,
            snapshot: snapshot.into(),
            archiver: arch.display().to_string(),
            stdin_null: true,
            archiver_threads: None,
        }
    }

    #[test]
    fn entries_are_checked() {
        let a = h("luks2-header-a.img", b"A");
        assert_eq!(entries(&layout(vec![])).unwrap(), vec![]);
        assert_eq!(
            entries(&crate::json::parse(r#"{"storage": {}}"#).unwrap()).unwrap(),
            vec![]
        );
        let e = entries(&layout(vec![a.clone()])).unwrap();
        assert_eq!(
            (
                e[0].device.as_str(),
                e[0].file.as_str(),
                e[0].bytes,
                e[0].label.as_deref()
            ),
            (
                "vda5",
                "luks2-header-a.img",
                Some(1),
                Some("ubuntu-data-enc")
            )
        );
        for bad in ["../x.img", "a/b.img", ".hidden", "", "x y.img"] {
            let err = entries(&layout(vec![h(bad, b"A")])).unwrap_err();
            assert!(
                err.contains("name") || err.contains("no file"),
                "{bad}: {err}"
            );
        }
        assert!(
            entries(&layout(vec![a.clone(), a.clone()]))
                .unwrap_err()
                .contains("named twice")
        );
        let mut no_sum = a.clone();
        no_sum.put("sha256", "00");
        assert!(
            entries(&layout(vec![no_sum]))
                .unwrap_err()
                .contains("SHA-256")
        );
        let mut huge = a.clone();
        huge.put("bytes", HEADER_MAX + 1);
        assert!(entries(&layout(vec![huge])).unwrap_err().contains("size"));
        let mut old = a;
        old.put("bytes", Value::Null);
        assert_eq!(entries(&layout(vec![old])).unwrap()[0].bytes, None);
        assert!(
            entries(&crate::json::parse(r#"{"storage": {"luks_headers": {}}}"#).unwrap()).is_err()
        );
    }

    #[test]
    fn the_check_is_size_then_sum() {
        let e = &entries(&layout(vec![h(
            "luks2-header-a.img",
            b"LUKS\xba\xbe header",
        )]))
        .unwrap()[0];
        assert_eq!(check_bytes(e, b"LUKS\xba\xbe header"), None);
        assert!(
            check_bytes(e, b"LUKS\xba\xbe heade")
                .unwrap()
                .contains("bytes")
        );
        assert!(
            check_bytes(e, b"LUKS\xba\xbe HEADER")
                .unwrap()
                .contains("SHA-256")
        );
    }

    #[test]
    fn argv_reads_one_file_of_the_snapshot() {
        let f = fetcher(Path::new("rustic-bko"), "latest");
        // rustic-bko's empty profile (load/archprofile.rs); restic-bko
        // reads none.
        let profile = crate::load::archprofile::path();
        assert_eq!(
            f.argv("h.img"),
            [
                "rustic-bko",
                "-P",
                profile.as_str(),
                "--repository",
                "opendal:sftp",
                "--password-file",
                "/k/pw",
                "--no-progress",
                "dump",
                "latest:/.bko-holt/luks-headers/h.img"
            ]
        );
        // The sftp address in the variables, the key with it (crate::sftp).
        let keyed = Fetch {
            ssh_key: Some("/k/ssh-key".into()),
            ..f.clone()
        };
        let env = keyed.env();
        assert_eq!(env[0], ("OPENDAL_ENDPOINT".into(), "ssh://nas:22".into()));
        assert_eq!(env[1], ("OPENDAL_ROOT".into(), "/bko".into()));
        assert_eq!(
            env.last().unwrap(),
            &("OPENDAL_KEY".into(), "/k/ssh-key".into())
        );
        assert_eq!(keyed.argv("h.img"), f.argv("h.img"));
        let sub = fetcher(Path::new("/usr/bin/rustic-bko"), "1a2b3c4d:/mnt/src");
        assert_eq!(
            sub.argv("h.img").last().unwrap(),
            "1a2b3c4d:/mnt/src/.bko-holt/luks-headers/h.img"
        );
        let restic = Fetch {
            archiver: "restic-bko".into(),
            password_file: None,
            ..fetcher(Path::new("x"), "1a2b")
        };
        assert_eq!(
            restic.argv("h.img"),
            [
                "restic-bko",
                "--repository",
                "sftp://nas/bko",
                "--no-progress",
                "dump",
                "1a2b",
                "/.bko-holt/luks-headers/h.img"
            ]
        );
    }

    #[test]
    fn fetched_headers_are_private_and_checked() {
        let (d, files, arch) = rig();
        let (a, b) = (
            b"LUKS\xba\xbe first header".to_vec(),
            b"LUKS\xba\xbe second".to_vec(),
        );
        std::fs::write(files.join("luks2-header-a.img"), &a).unwrap();
        std::fs::write(files.join("luks2-header-b.img"), &b).unwrap();
        let list = entries(&layout(vec![
            h("luks2-header-a.img", &a),
            h("luks2-header-b.img", &b),
        ]))
        .unwrap();
        let out = d.path().join("h");
        let rows = fetch(&list, &out, &fetcher(&arch, "1a2b3c4d")).unwrap();
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o7777,
            0o700
        );
        for (r, body) in rows.iter().zip([&a, &b]) {
            let p = r.get_str("path").unwrap();
            assert_eq!(&std::fs::read(p).unwrap(), body);
            assert_eq!(
                std::fs::metadata(p).unwrap().permissions().mode() & 0o7777,
                0o600
            );
            assert_eq!(r.get_u64("bytes"), Some(body.len() as u64));
            assert!(
                r.get_str("from")
                    .unwrap()
                    .starts_with("1a2b3c4d:/.bko-holt/luks-headers/luks2-header-")
            );
        }
        let argv = std::fs::read_to_string(d.path().join("argv")).unwrap();
        assert!(
            argv.contains("dump\n1a2b3c4d:/.bko-holt/luks-headers/luks2-header-b.img\n"),
            "{argv}"
        );
        // Each run read its empty profile (load/archprofile.rs): as any
        // user but root, a file of its own, gone after the run.
        assert!(
            argv.starts_with("profile:empty\n-P\n") && !argv.contains("profile:bad"),
            "{argv}"
        );
        let profile = argv.lines().nth(2).unwrap();
        assert!(
            profile.ends_with(crate::load::archprofile::NAME)
                && profile != crate::load::archprofile::path()
                && !Path::new(profile).exists(),
            "{argv}"
        );
        // DIR there already: mkdir refuses (the caller checks it first).
        assert_eq!(
            fetch(&list, &out, &fetcher(&arch, "x")).unwrap_err().0,
            E::CopyFailed
        );
    }

    #[test]
    fn any_failure_leaves_nothing() {
        let (d, files, arch) = rig();
        let a = b"LUKS\xba\xbe first header".to_vec();
        std::fs::write(files.join("luks2-header-a.img"), &a).unwrap();
        // The second isn't in the snapshot: the first is wiped too.
        let list = entries(&layout(vec![
            h("luks2-header-a.img", &a),
            h("luks2-header-b.img", b"other"),
        ]))
        .unwrap();
        let out = d.path().join("h1");
        let (code, why) = fetch(&list, &out, &fetcher(&arch, "latest")).unwrap_err();
        assert_eq!(code, E::HeaderFetchFailed);
        assert!(
            why.contains("vda5's LUKS2 header (latest:/.bko-holt/luks-headers/luks2-header-b.img)")
                && why.contains("exited 1: error: path not found in snapshot"),
            "{why}"
        );
        assert!(!out.exists());
        // Another header than the dump's (another snapshot's): refused.
        std::fs::write(files.join("luks2-header-b.img"), b"LUKS\xba\xbe not it").unwrap();
        let list = entries(&layout(vec![h(
            "luks2-header-b.img",
            b"LUKS\xba\xbe is it!",
        )]))
        .unwrap();
        let (code, why) =
            fetch(&list, &d.path().join("h2"), &fetcher(&arch, "latest")).unwrap_err();
        assert_eq!(code, E::HeaderMismatch);
        assert!(
            why.contains("its SHA-256 isn't") && why.contains("other than the one"),
            "{why}"
        );
        assert!(!d.path().join("h2").exists());
        // More than the dump kept: stopped at its size and one byte.
        std::fs::write(files.join("luks2-header-c.img"), vec![7u8; 4096]).unwrap();
        let mut c = h("luks2-header-c.img", &[7u8; 4096]);
        c.put("bytes", 100u64);
        let (code, why) = fetch(
            &entries(&layout(vec![c])).unwrap(),
            &d.path().join("h3"),
            &fetcher(&arch, "latest"),
        )
        .unwrap_err();
        assert_eq!(code, E::HeaderMismatch, "{why}");
        assert!(why.contains("more than 100 bytes"), "{why}");
        // No archiver at all.
        let none = Fetch {
            archiver: d.path().join("nope").display().to_string(),
            ..fetcher(&arch, "latest")
        };
        let (code, why) = fetch(
            &entries(&layout(vec![h("luks2-header-a.img", &a)])).unwrap(),
            &d.path().join("h4"),
            &none,
        )
        .unwrap_err();
        assert_eq!(code, E::HeaderFetchFailed);
        assert!(why.contains("couldn't be started"), "{why}");
        assert!(!d.path().join("h4").exists());
    }

    #[test]
    fn an_old_dump_without_sizes_reads_a_big_header() {
        // No `bytes`: the buffer starts at FIRST_READ and grows (each old
        // copy zeroed), never HEADER_MAX at once (oq12 review).
        let (d, files, arch) = rig();
        let big: Vec<u8> = (0..(3 * FIRST_READ + 5)).map(|i| (i % 251) as u8).collect();
        std::fs::write(files.join("luks2-header-a.img"), &big).unwrap();
        let mut e = h("luks2-header-a.img", &big);
        e.put("bytes", Value::Null);
        let list = entries(&layout(vec![e])).unwrap();
        let out = d.path().join("h");
        let rows = fetch(&list, &out, &fetcher(&arch, "latest")).unwrap();
        assert_eq!(
            std::fs::read(rows[0].get_str("path").unwrap()).unwrap(),
            big
        );
        // The cap holds: at most MAX and one more byte is read.
        let mut r: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        assert_eq!(read_capped(&mut r, 4).unwrap(), [1, 2, 3, 4, 5]);
        let mut r: &[u8] = &[1, 2, 3];
        assert_eq!(read_capped(&mut r, 4).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn the_code_is_the_failures_kind_not_its_words() {
        // An archiver that fails with "wrote more than" in its own words:
        // still header_fetch_failed (oq12 review).
        let (d, _, _) = rig();
        let arch = d.path().join("liar");
        std::fs::write(
            &arch,
            "#!/bin/sh\necho 'error: it wrote more than it should' >&2\nexit 1\n",
        )
        .unwrap();
        crate::testutil::executable(&arch);
        let list = entries(&layout(vec![h("luks2-header-a.img", b"A")])).unwrap();
        let (code, why) = fetch(&list, &d.path().join("h"), &fetcher(&arch, "latest")).unwrap_err();
        assert_eq!(code, E::HeaderFetchFailed, "{why}");
        assert!(
            why.contains("exited 1: error: it wrote more than it should"),
            "{why}"
        );
    }

    /// --repo-file (crate::repofile): the address in the archiver's
    /// environment, not its arguments, and its login in no line said.
    #[test]
    fn a_repo_files_address_is_given_in_the_environment() {
        use crate::repofile::tests::{ADDRESS, PASSWORD, file};
        let (d, _, _) = rig();
        let at = file(&d, "url", ADDRESS, 0o600);
        let arch = d.path().join("rustic");
        std::fs::write(
            &arch,
            format!(
                "#!/bin/sh\ncase \"$*\" in *rest:*|*--repository*) echo argv >&2; exit 9;; esac\n[ \"$RUSTIC_REPOSITORY\" = '{ADDRESS}' ] || exit 8\necho 'error: login {}' >&2\nexit 1\n",
                PASSWORD[2]
            ),
        )
        .unwrap();
        crate::testutil::executable(&arch);
        let f = Fetch {
            repo: crate::repofile::STANDS_FOR.into(),
            repo_file: Some(at.clone()),
            ..fetcher(&arch, "latest")
        };
        let list = entries(&layout(vec![h("luks2-header-a.img", b"A")])).unwrap();
        let (code, why) = fetch(&list, &d.path().join("h"), &f).unwrap_err();
        assert_eq!(code, E::HeaderFetchFailed);
        assert!(why.contains("exited 1: error: login REDACTED"), "{why}");
        std::fs::remove_file(&at).unwrap();
        let (_, why) = fetch(&list, &d.path().join("h"), &f).unwrap_err();
        assert!(
            why.contains(&format!("--repo-file {at}: it isn't there")),
            "{why}"
        );
    }

    #[test]
    fn text_mode_without_a_password_file_lets_the_archiver_ask() {
        // restic-bko asks on standard error: it is the terminal's then, not
        // read (oq12 review), so the refusal has no line of it.
        let (d, _, arch) = rig();
        let asks = Fetch {
            password_file: None,
            stdin_null: false,
            ..fetcher(&arch, "latest")
        };
        assert!(asks.asks());
        assert!(
            !fetcher(&arch, "latest").asks(),
            "a password file: nothing asks"
        );
        assert!(
            !Fetch {
                password_file: None,
                ..fetcher(&arch, "latest")
            }
            .asks(),
            "under --json nothing asks"
        );
        let list = entries(&layout(vec![h("luks2-header-a.img", b"A")])).unwrap();
        let (code, why) = fetch(&list, &d.path().join("h"), &asks).unwrap_err();
        assert_eq!(code, E::HeaderFetchFailed);
        assert!(
            why.ends_with("exited 1") && !why.contains("path not found"),
            "{why}"
        );
    }

    #[test]
    fn none_kept_is_an_empty_directory() {
        let (d, _, arch) = rig();
        let out = d.path().join("h");
        assert_eq!(fetch(&[], &out, &fetcher(&arch, "latest")).unwrap(), vec![]);
        assert!(out.is_dir() && std::fs::read_dir(&out).unwrap().next().is_none());
        assert!(!d.path().join("argv").exists(), "the archiver isn't run");
    }

    #[test]
    fn stderr_lines_are_short_and_redacted() {
        assert_eq!(last_line(b"one\nerror: bad\n\n"), "error: bad");
        // rustic-bko's own (a wrong password), and restic's.
        let rustic = b"[INFO] using no config file\nerror: `rustic_core` experienced an error related to `credentials handling`.\n\nMessage:\nThe password that has been entered, seems to be incorrect.\n\nSome additional details ...\n\nBacktrace:\ndisabled backtrace (set 'RUST_BACKTRACE=\"1\"' environment variable to enable)\n";
        assert_eq!(
            last_line(rustic),
            "The password that has been entered, seems to be incorrect."
        );
        assert_eq!(
            last_line(b"Fatal: wrong password or no key found\n"),
            "Fatal: wrong password or no key found"
        );
        assert_eq!(
            last_line(b"x sftp://u:secret@h/r y"),
            "x sftp://u:REDACTED@h/r y"
        );
        assert_eq!(
            last_line(b"error at https://mirror/x then rest:https://u:p@h/r"),
            "error at https://mirror/x then rest:https://u:REDACTED@h/r"
        );
        assert!(last_line(&[b'a'; 400]).chars().count() == 301);
    }

    /// An sftp login that failed: ssh's reason after rustic's message,
    /// which alone is the same for a wrong key, an unknown host key and a
    /// closed port (the real-sftp test, case 3).
    #[test]
    fn an_sftp_login_failure_says_ssh_s_reason() {
        assert_eq!(
            last_line(crate::sftp::tests::RUSTIC_REFUSED.as_bytes()),
            "Checking for the presence of `config` in the backend failed. (failed to connect to the remote host: bkosftpusr@otterhost-sftp: Permission denied (publickey))"
        );
        assert_eq!(
            last_line(b"subprocess ssh: Host key verification failed.\nFatal: unable to open repository at sftp:nas:/r: unable to start the sftp session, error: EOF\n"),
            "Fatal: unable to open repository at sftp:nas:/r: unable to start the sftp session, error: EOF (Host key verification failed)"
        );
    }
}
