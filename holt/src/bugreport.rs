//! `bko-holt report-bug`: everything a `BackOtter` bug report needs, in one
//! text file to attach to a GitHub issue, redacted by default (`redact.rs`).
//!
//! It lives in bko-holt rather than in a script on the stick because
//! bko-holt is the one `BackOtter` program on every platform the stick runs
//! (Linux, the BSDs, illumos, Haiku), it already reads the dump the
//! redaction has to understand, and the redaction's proof (that `load`'s
//! plan of a redacted dump is the plan of the original) needs load's own
//! code.  It covers restic-bko and rustic-bko too: their versions, the
//! archiver's output that load logged, and any error output saved to a file
//! (`--stderr FILE`).

use crate::json::{Obj, Value};
use crate::load::{self, Options, Parsed, RUN_DIR};
use crate::redact::address::{self, Known};
use crate::redact::{Collector, Redactor};
use crate::sys::{FakeRunner, Sys};
use std::process::ExitCode;

/// Where issues go: in the help, the last line of `main` and load's hint at
/// this command (main.rs) alike.
pub const ISSUES: &str = "https://github.com/mchobbit/backotter/issues";

/// The file in `RUN_DIR` where `load` records its last run, for this command
/// to find.
pub const LAST_RUN: &str = "last-load.json";

/// Lines kept from the end of each log and each file given.
const LOG_LINES: usize = 3000;

/// What `--help` prints.
pub const USAGE: &str =
    "Usage: bko-holt report-bug [--output FILE] [--stderr FILE]... [--attach FILE]...
                          [--strip-file FILE]... [--no-redact] [-- LOAD-ARGUMENTS...]

Gathers what a BackOtter bug report needs into one text file to attach to
an issue at https://github.com/mchobbit/backotter/issues :

  - the versions of bko-holt, restic-bko, rustic-bko, the rescue image, the
    operating system and the kernel
  - this system's `bko-holt dump`
  - the last `bko-holt load` run (it records itself in /run/bko-holt, or
    /var/run/bko-holt on systems other than Linux): its command line, exit
    status and error output, the layout it loaded, the plan for it with its
    Problems, and the target disks' status
  - bko-holt's logs: load.log in that directory's log/, and /var/log/bko-holt/
  - error output you saved (--stderr FILE), for example from
    `restic-bko backup ... 2> backup-errors.txt`
  - other files you attach (--attach FILE): bko-rescue attaches its events
    file, the last plan and status documents and its own log

GitHub issues are public, so by default every hostname, machine-id, UUID,
serial number, label, user name (from /home and /run/media paths and
Ubuntu's USERDATA datasets, in the dump, the logs and the error output
alike), key-file path, MAC address, e-mail address, IP address, repository
(an sftp one's server, login name and folder too), password-file and ssh-key
path gets a pseudonym (host-1, label2, bc000000-...-0003), the same one
everywhere in the file, so references still resolve.  So do the server and
the login name in a network mount, a URL, USER@HOST:/PATH and restic's and
ssh's messages.  Sizes, offsets, feature flags, types and the device
topology stay as they are.  It prints what it redacted, what it kept, what
still looks like an e-mail or IP address, and the file's path.  Read the
file before you attach it: it is plain text, and a name with nothing around
it to say what it is (a person's in a comment) stays as it is (--strip-file
replaces it).  The value of a
password=, password2=, pass=, pass2=, passwd=, passphrase= or secret=
item (LILO's lilo.conf, a mount's options; also as --KEY VALUE and
\"KEY\": \"VALUE\") and a URL's password are <password> or REDACTED
everywhere in the file, and a network mount's options (cifs, smb3, smbfs,
ceph, davfs, sshfs, curlftpfs, ncpfs) are <mount-options> in fstab's,
mountinfo's and findmnt's lines and a mount command's -o, --no-redact or
not.  load's output and log hide the same.  Of arguments that load refused
the report has the flags' names and the .json layout only.

  --output FILE   write the report here (default: bko-report-DATE.txt in
                  the current directory)
  --stderr FILE   also include this file of error output (repeatable)
  --attach FILE   also include this file, redacted as --stderr's are; a
                  bko-holt plan or status document's disks are learned too
                  (repeatable)
  --strip-file FILE
                  a file of strings, one a line, each replaced wherever it
                  appears, as an other identifier: a password hint, a
                  place's name (repeatable; a line under 3 characters is
                  left as it is)
  --no-redact     leave identifiers as they are (for a private report;
                  --strip-file is ignored then)
  -- LOAD-ARGUMENTS
                  report this load run instead of the last one: the
                  arguments you gave `bko-holt load` (the layout and --map,
                  --erase, --key-file...); only its plan and status are run
  -h, --help      show this help

Exit status: 0 written, 1 it couldn't be written, 2 bad arguments.
";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// --output FILE: where the report goes (None: a new name with the date
    /// in it, here).
    pub output: Option<String>,
    /// --stderr FILE: saved error output.
    pub stderr: Vec<String>,
    /// --attach FILE: bko-rescue's files (its events, the last plan and
    /// status documents, its log), included as --stderr's are.
    pub attach: Vec<String>,
    /// --strip-file FILE: strings, one a line, to strip wherever they are.
    pub strip_files: Vec<String>,
    /// --no-redact: identifiers stay as they are.
    pub no_redact: bool,
    /// What follows `--`: the arguments of the load run to report, instead of
    /// the last one's.
    pub load_args: Option<Vec<String>>,
    /// For tests: read the system from this tree, running no commands.
    pub sysroot: Option<String>,
}

/// The flags `parse_args` takes a value after, for `--json`'s first pass
/// (`crate::load::jsonout::find_json_flag`); `parse_args` asserts it.
pub const VALUE_FLAGS: &[&str] = &[
    "--output",
    "-o",
    "--stderr",
    "--attach",
    "--strip-file",
    "--sysroot",
];

/// The command line ARGS, or None when it asks for the help.
///
/// # Errors
///
/// The first argument that isn't one of report-bug's, or a flag whose value
/// is missing, in words for the user.
pub fn parse_args(args: &[String]) -> Result<Option<Args>, String> {
    // autorewritten
    let mut parsed = Args::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |flag: &str| {
            debug_assert!(
                VALUE_FLAGS.contains(&flag),
                "{flag} takes a value: add it to VALUE_FLAGS"
            );
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--output" | "-o" => parsed.output = Some(value(arg)?),
            "--stderr" => parsed.stderr.push(value(arg)?),
            "--attach" => parsed.attach.push(value(arg)?),
            "--strip-file" => parsed.strip_files.push(value(arg)?),
            "--no-redact" => parsed.no_redact = true,
            "--sysroot" => parsed.sysroot = Some(value(arg)?),
            "--" => {
                parsed.load_args = Some(rest.cloned().collect());
                break;
            }
            other => {
                return Err(format!(
                    "unknown argument {other:?} (load's arguments go after --)"
                ));
            }
        }
    }
    Ok(Some(parsed))
}

/// `bko-holt report-bug ARGS`: writes the report, says on standard output
/// what was redacted and where the file is, and on standard error what went
/// wrong.
pub fn main(args: &[String]) -> ExitCode {
    // autorewritten
    if let Some(flag) = load::jsonout::find_json_flag(args, VALUE_FLAGS) {
        return answer_json_flag(args, flag);
    }
    let a = match parse_args(args) {
        Ok(Some(a)) => a,
        Ok(None) => return print_help(),
        Err(e) => return end_saying(2, &format!("{e}\n\n{USAGE}")),
    };
    let sys = match &a.sysroot {
        Some(d) if !std::path::Path::new(d).is_dir() => {
            return end_saying(2, &format!("--sysroot {d}: not a directory"));
        }
        Some(d) => Sys::sysroot(d, crate::sys::euid() == 0),
        None => Sys::host().without_sizes(),
    };
    let now = crate::timestamp();
    let path = a.output.clone().unwrap_or_else(|| dated_name(&now));
    // A dry run writes only a new file, so a device (or anything else that
    // is there) can't be written over.
    let new_only = load::jsonout::no_commit().is_some();
    if new_only {
        if std::fs::symlink_metadata(&path).is_ok() {
            eprintln!("{}", load::jsonout::exists_refusal("report-bug", &path));
            return ExitCode::from(2);
        }
    } else if let Some(why) = known_refusal(&path) {
        return end_saying(1, &format!("{path}: {why}"));
    }
    let report = build(&sys, &a, &now);
    // 0600, and under sudo the invoking user's: they can attach it, no one
    // else can read it (a --no-redact one holds what redaction would hide).
    if let Err(e) = write_report(&path, &report.text, new_only) {
        return end_saying(1, &format!("{path}: {e}"));
    }
    for note in &report.notes {
        eprintln!("bko-holt report-bug: {note}");
    }
    print!("{}", report.terminal);
    let shown = std::fs::canonicalize(&path).map_or(path, |p| p.display().to_string());
    let kib = report.text.len().div_ceil(1024);
    println!("\nWrote {shown} ({kib} KiB).");
    println!("Read it, then attach it to a new issue at {ISSUES}");
    ExitCode::SUCCESS
}

/// The help on standard output, which is a success.
fn print_help() -> ExitCode {
    print!("{USAGE}");
    ExitCode::SUCCESS
}

/// WHY on standard error, after the command's name; the exit status is STATUS.
fn end_saying(status: u8, why: &str) -> ExitCode {
    eprintln!("bko-holt report-bug: {why}");
    ExitCode::from(status)
}

/// ARGS with FLAG, a `--json`, in them: the help when they ask for it too, else
/// a refusal, as a document as well (holt-json.md, "Commands and flags"), as
/// the report is text for people.
fn answer_json_flag(args: &[String], flag: &str) -> ExitCode {
    use load::jsonout::{ErrorCode, asks_for_help, error_doc, write_stdout};
    if asks_for_help(args, VALUE_FLAGS) {
        return print_help();
    }
    let why = format!("{flag}: the report is text for people; run it without --json");
    let line = format!("bko-holt report-bug: {why}");
    write_stdout(&error_doc(2, ErrorCode::JsonNotHere, &line));
    end_saying(2, &why)
}

/// The report's name when none is given, made at NOW (`2026-11-07T03:42:00Z`):
/// `bko-report-20261107-034200.txt`.
fn dated_name(now: &str) -> String {
    let digits = now.replace(['-', ':'], "").replace('T', "-");
    format!("bko-report-{}.txt", digits.trim_end_matches('Z'))
}

/// Why `write_report` would refuse the file at PATH, as far as a look at it
/// tells: said before the report is built, not after.  `write_report` looks
/// again, and at the descriptor it opened.
fn known_refusal(path: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    if link_to_file(path) {
        return Some(link_refusal().to_string());
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|file| file.is_file() && file.nlink() > 1)
        .then(|| crate::snapcore::HARD_LINKED.to_string())
}

/// The report, and what to print on the terminal.
pub struct Bundle {
    pub text: String,
    /// What was redacted (with originals: the terminal only) and kept.
    pub terminal: String,
    /// Things that went wrong gathering it.
    pub notes: Vec<String>,
}

/// A section of the report, not redacted yet.
struct Part {
    title: String,
    body: Body,
}

enum Body {
    Text(String),
    Json(Value),
}

/// The last load run, from load's record or from `--`: of the latter only the
/// arguments are known.
#[derive(Default)]
struct Run {
    /// Where the run is known from, as the report says it.
    source: String,
    args: Vec<String>,
    cwd: Option<String>,
    exit: Option<u64>,
    stderr: Option<String>,
    time: Option<String>,
    /// The archiver thread cap the run's own environment named
    /// (`BKO_ARCHIVER_THREADS`, load/archcap.rs): its plan has it unless
    /// its arguments give `--archiver-threads`.
    env_cap: Option<u32>,
}

/// The layout at PATH: under SYS's root when it's absolute, else from here.
fn read_any(sys: &Sys, path: &str) -> std::io::Result<String> {
    let file = if path.starts_with('/') {
        sys.p(path)
    } else {
        path.into()
    };
    let bytes = crate::bytes::read_bounded(&file, crate::LAYOUT_MAX)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// How much of the end of a --stderr or --attach file is read: far more than
/// its last `LOG_LINES` lines, which are what the report keeps.
const STDERR_TAIL_MAX: u64 = 16 << 20;

/// The end of the file at PATH, its last `STDERR_TAIL_MAX` bytes at most,
/// whole lines only: a line the cut split is left out, as its rest could
/// be a repository URL's password without the `SCHEME://` the report's
/// redaction looks for (ext-audit 006).
fn read_tail_lines(path: &str) -> std::io::Result<Vec<u8>> {
    // autorewritten
    let path = std::path::Path::new(path);
    let len = std::fs::metadata(path)?.len();
    // One byte more: the one before the cut, a newline when it split none.
    let mut end = crate::bytes::read_tail(path, STDERR_TAIL_MAX + 1)?;
    if len > STDERR_TAIL_MAX {
        let newline = end.iter().position(|&b| b == b'\n');
        end.drain(..newline.map_or(end.len(), |i| i + 1));
    }
    Ok(end)
}

/// The last N lines of TEXT, after a line that says how many were left out;
/// a TEXT of no more than N lines as it is.
fn tail(text: &str, n: usize) -> String {
    // autorewritten
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines.len().saturating_sub(n);
    if cut == 0 {
        return text.to_string();
    }
    format!(
        "[... {cut} earlier lines left out ...]\n{}\n",
        lines[cut..].join("\n")
    )
}

/// The load run to report: the one given after `--`, else the one load
/// recorded last.  None when there is no record, or none that can be used.
fn last_run(sys: &Sys, a: &Args) -> Option<Run> {
    // autorewritten
    if let Some(args) = &a.load_args {
        return Some(Run {
            source: "given after --".into(),
            args: args.clone(),
            ..Run::default()
        });
    }
    let path = format!("{RUN_DIR}/{LAST_RUN}");
    let record = crate::json::parse(&sys.read(&path)?).ok()?;
    let args = record.get_arr("args")?.iter().filter_map(Value::as_str);
    let text = |key: &str| record.get_str(key).map(str::to_string);
    Some(Run {
        source: path,
        args: args.map(str::to_string).collect(),
        cwd: text("cwd"),
        exit: record.get_u64("exit"),
        stderr: text("stderr"),
        time: text("time"),
        env_cap: record
            .get_u64("archiver_threads_env")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=load::archcap::MAX).contains(n)),
    })
}

/// The last MAX bytes of TEXT at most, starting at a character boundary
/// (error output may hold multibyte UTF-8).
fn tail_bytes(text: &str, max: usize) -> &str {
    let start = text.ceil_char_boundary(text.len().saturating_sub(max));
    &text[start..]
}

/// `bko-holt load` records each run (but not --sysroot ones or --help)
/// for `report-bug`.  It's in RAM, and failing to write it changes nothing.
pub fn record_load_run(args: &[String], exit: u8, stderr: &str) {
    // autorewritten
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if args
        .iter()
        .any(|a| a == "--sysroot" || a == "-h" || a == "--help")
    {
        return;
    }
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    // The cap the run took from its environment, if any (an invalid one
    // ended it with exit 2 before it ran anything).
    let env_cap = load::archcap::from_env().ok().flatten();
    let record = load_run_record(args, exit, stderr, &cwd, env_cap);
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(RUN_DIR);
    // One that was there may have another mode.
    let _ = std::fs::set_permissions(RUN_DIR, std::fs::Permissions::from_mode(0o700));
    let _ = write_private_file(&format!("{RUN_DIR}/{LAST_RUN}"), &record.pretty());
}

/// How much of the end of a run's error output its record keeps, in bytes.
const RECORDED_STDERR_MAX: usize = 64 << 10;

/// `record_load_run`'s document for a run of ARGS in CWD that exited EXIT
/// and wrote STDERR.
///
/// - ARGS are there as a report shows them (`shown_args`).
/// - STDERR has the password of every repository URL as `REDACTED` (`Known`,
///   `load::plan::text_repo_redacted`): text mode takes `--repo
///   rest:https://user:pass@host/`, and its failure may quote the archiver's
///   words.  The passwords are hidden before STDERR is cut to its end: the cut
///   could leave the end of one without what the redaction knows it by.
/// - `ENV_CAP`, the archiver thread cap `BKO_ARCHIVER_THREADS` named in the
///   run's environment (load/archcap.rs), is `archiver_threads_env`:
///   report-bug's plan of the run has it, whatever report-bug's own
///   environment says.
pub(crate) fn load_run_record(
    args: &[String],
    exit: u8,
    stderr: &str,
    cwd: &str,
    env_cap: Option<u32>,
) -> Value {
    // autorewritten
    let hidden = Known::of(args).hide(stderr);
    let hidden = load::plan::text_repo_redacted(&hidden);
    Obj::new()
        .set("format", "bko-holt-last-load")
        .set("time", crate::timestamp())
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("cwd", cwd)
        .set("args", shown_args(args))
        .set("exit", exit)
        .set("stderr", tail_bytes(&hidden, RECORDED_STDERR_MAX))
        .set_some("archiver_threads_env", env_cap)
        .build()
}

/// TEXT in the file at PATH, 0600; a PATH that isn't a regular file (a
/// device) keeps its mode.
fn write_private_file(path: &str, text: &str) -> std::io::Result<()> {
    // autorewritten
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    make_regular_private(&f)?;
    f.write_all(text.as_bytes())
}

/// Makes F 0600 if it is a regular file, and says whether it is: a device or
/// a pipe keeps its mode.
fn make_regular_private(f: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let regular = f.metadata()?.is_file();
    if regular {
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    Ok(regular)
}

/// The report's TEXT in the file at PATH.
///
/// - A file this makes is 0600 and, when root runs it under sudo, the
///   invoking user's (`report_owner`), so they can attach it and no one else
///   can read it.
/// - A regular file already there is written over and made 0600 (the report
///   may hold what redaction would hide), but keeps its owner: handing root's
///   existing files to the sudo user (--output /etc/passwd) would be a way
///   past sudo's rules.
/// - A PATH that isn't a regular file (a device, a FIFO, or a link to one) is
///   written to as it is.
/// - `open_existing` says which files are refused.
///
/// `NEW_ONLY` (a dry run): only a file this run makes is written, never one
/// that was there.
fn write_report(path: &str, text: &str, new_only: bool) -> std::io::Result<()> {
    // autorewritten
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // O_EXCL first, which never follows a link in PATH's last place:
    // whether this run made the file decides whether it may be chowned.
    let new = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path);
    let (mut f, created) = match new {
        Ok(f) => (f, true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !new_only => {
            (open_existing(path)?, false)
        }
        Err(e) => return Err(e),
    };
    if make_regular_private(&f)? {
        give_report_to_sudo_user(&f, path, created);
    }
    f.write_all(text.as_bytes())
}

/// Hands F, the report's file at PATH, to its `report_owner`, if it has one.
/// When that fails it is said on standard error, and the report is written all
/// the same.
fn give_report_to_sudo_user(f: &std::fs::File, path: &str, created: bool) {
    // autorewritten
    let sudo_uid = std::env::var("SUDO_UID").ok();
    let sudo_gid = std::env::var("SUDO_GID").ok();
    let euid = crate::sys::euid();
    let owner = report_owner(created, euid, sudo_uid.as_deref(), sudo_gid.as_deref());
    if let Some((uid, gid)) = owner
        && let Err(e) = std::os::unix::fs::fchown(f, Some(uid), gid)
    {
        eprintln!("bko-holt report-bug: {path}: can't give it to uid {uid} ({e}): it stays root's");
    }
}

/// The file already at PATH, opened for the report, a regular one emptied.
/// Refused, neither emptied nor made 0600:
///
/// - a symbolic link to a regular file: a name planted in a shared directory,
///   or a link to a shared file (HD4-03);
/// - a regular file that isn't PATH's own: a name swapped between the look and
///   the open, or a descriptor of our own on a file (/dev/stdout redirected to
///   one: on Linux a link to it, on the BSDs and illumos not);
/// - a regular file with other hard links (the user's decision, 2026-12-06:
///   another name for it could be anyone's, and would read the report).
///
/// A link to a device or a pipe (/dev/stdout -> /proc/self/fd/1) is followed.
fn open_existing(path: &str) -> std::io::Result<std::fs::File> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let named = std::fs::symlink_metadata(path)?;
    if link_to_file(path) {
        return Err(link_refusal());
    }
    // Without O_TRUNC: what was opened is checked first, from its descriptor,
    // so that a file swapped in after the look is refused untouched.
    let f = std::fs::OpenOptions::new().write(true).open(path)?;
    let opened = f.metadata()?;
    // Only a regular file is held to what was looked at: opening /dev/stdout
    // or /dev/fd/N on the BSDs and illumos gives a copy of the descriptor,
    // whose (dev, ino) is the pipe's or the terminal's, never the /dev node's.
    if !opened.is_file() {
        return Ok(f);
    }
    if named.file_type().is_symlink() || (opened.dev(), opened.ino()) != (named.dev(), named.ino())
    {
        return Err(std::io::Error::other(
            "it opened a regular file that isn't this name's own (a link, a name swapped while being opened, or a descriptor redirected to a file): not written",
        ));
    }
    if opened.nlink() > 1 {
        return Err(std::io::Error::other(crate::snapcore::HARD_LINKED));
    }
    f.set_len(0)?;
    Ok(f)
}

/// PATH is a symbolic link to a regular file (HD4-03).
fn link_to_file(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|l| l.file_type().is_symlink())
        && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// The refusal of a symbolic link to a regular file.
fn link_refusal() -> std::io::Error {
    std::io::Error::other(
        "a symbolic link to a regular file: not written through (give the file itself, or a new name)",
    )
}

/// Who a report file is handed to: under sudo (root, `SUDO_UID` a user's
/// uid), that user and `SUDO_GID`'s group, for a file this run made only.
/// None: it stays whose it is.
fn report_owner(
    created: bool,
    euid: u32,
    sudo_uid: Option<&str>,
    sudo_gid: Option<&str>,
) -> Option<(u32, Option<u32>)> {
    // autorewritten
    if !created || euid != 0 {
        return None;
    }
    let id = |text: &str| text.trim().parse::<u32>().ok();
    let uid = sudo_uid.and_then(id).filter(|&uid| uid != 0)?;
    Some((uid, sudo_gid.and_then(id)))
}

/// Above this many base64 characters, a dump's boot-area or ESP image is
/// left out of the report (its size and CRC-32 stay): such images are
/// almost all of a report's bytes, and the plan and status sections already
/// ran on the whole layout.
const BLOB_MAX: usize = 4096;

/// V with every base64 image longer than `BLOB_MAX` replaced: KEY becomes
/// `KEY_omitted`, {"bytes", "crc32"}.  `load` refuses to write a layout that
/// has one.
fn slim(v: &Value) -> Value {
    // autorewritten
    let member = |(key, x): &(String, Value)| match x {
        Value::Str(b64) if crate::redact::is_b64_key(key) && b64.len() > BLOB_MAX => {
            let image = crate::bytes::unbase64(b64).unwrap_or_default();
            let facts = Obj::new()
                .set("bytes", image.len())
                .set("crc32", format!("{:08x}", crate::bytes::crc32(&image)));
            (format!("{key}{}", load::OMITTED), facts.build())
        }
        _ => (key.clone(), slim(x)),
    };
    match v {
        Value::Obj(members) => Value::Obj(members.iter().map(member).collect()),
        Value::Arr(items) => Value::Arr(items.iter().map(slim).collect()),
        _ => v.clone(),
    }
}

/// The report's first section, a line for each program and for the system it
/// runs on, and the notes of what couldn't be found out.
fn versions(sys: &Sys) -> (String, Vec<String>) {
    // autorewritten
    let mut text = String::new();
    let mut line = |what: &str, version: &str| text += &format!("{what:<13} {version}\n");
    line("bko-holt", env!("CARGO_PKG_VERSION"));
    for (prog, arg) in [("restic-bko", "version"), ("rustic-bko", "--version")] {
        line(prog, &archiver_version(sys, prog, arg));
    }
    line("image", &image_marker(sys));
    line("os", &os_named(sys));
    let kernel = sys.run("uname", &["-s", "-r", "-v", "-m"]);
    line("kernel", kernel.as_deref().map_or("?", str::trim));
    let notes = match kernel {
        Some(_) => Vec::new(),
        None => vec!["uname -srvm failed; the kernel isn't in the report".into()],
    };
    (text, notes)
}

/// What the archiver PROG says to ARG, its way to ask for the version, and
/// where it is installed.
fn archiver_version(sys: &Sys, prog: &str, arg: &str) -> String {
    let Some(exe) = load::plan::find(sys, prog) else {
        return "not installed here".into();
    };
    match sys.run_file(&exe, &[arg]) {
        Some(said) => format!("{} ({exe})", said.trim()),
        None => format!("{exe} {arg} failed"),
    }
}

/// Where a `BackOtter` rescue image keeps its marker (stick/marker.py): the
/// image's root on the BSDs and illumos; Haiku's boot volume; the Linux
/// image's medium, which casper mounts on /cdrom.
const MARKERS: [&str; 3] = [
    "/.disk/backotter.json",
    "/boot/.disk/backotter.json",
    "/cdrom/.disk/backotter.json",
];

/// The rescue image this runs from, by its marker: what identifies it, not
/// the marker's list of ZFS features.
fn image_marker(sys: &Sys) -> String {
    // autorewritten
    let found = MARKERS
        .iter()
        .find_map(|path| Some((path, sys.read(path)?)));
    let Some((path, text)) = found else {
        return "none: not running from a BackOtter rescue image (no .disk/backotter.json)".into();
    };
    let Ok(marker) = crate::json::parse(&text) else {
        return format!("{path} isn't JSON");
    };
    let mut short = Obj::new();
    for key in ["image_id", "built", "platform", "base", "kernel"] {
        short.put(key, marker.get(key).cloned());
    }
    short.put("zfs", marker.at(&["zfs", "version"]).cloned());
    format!("{} ({path})", short.build().compact())
}

/// The running system, from the os-release that dump reads: `NetBSD`,
/// `OpenBSD` and Haiku have none, and `EasyOS` and Puppy another file.
fn os_named(sys: &Sys) -> String {
    // autorewritten
    let os = if crate::other::Family::current().is_some() {
        crate::other::os_release(sys)
    } else {
        crate::easyos::live_os(sys)
            .or_else(|| crate::puppy::live_os(sys))
            .or_else(|| crate::osrel::read(sys))
    };
    let Some(os) = os else {
        return "no os-release".into();
    };
    let field = |key: &str| os.get(key).unwrap_or("?");
    format!(
        "{} ({} {})",
        field("PRETTY_NAME"),
        field("ID"),
        field("VERSION_ID")
    )
}

/// The plan stage of a load run's arguments (whatever stage it ran), in
/// text mode: without `--commit`, `--through`/`--only` and their stage,
/// and a --json run's `--json` and `--expect-plan` (holt-json.md, "Bug
/// reports"), so the report's plan and status read as they do for a text
/// run.  A flag's value is kept as it is (`--snapshot --json` names a
/// snapshot).
fn plan_args(args: &[String]) -> Vec<String> {
    // autorewritten
    let mut kept = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--commit" => {}
            "--through" | "--only" | "--expect-plan" => {
                rest.next();
            }
            flag if load::jsonout::is_json_flag(flag) => {}
            other => {
                kept.push(arg.clone());
                if load::VALUE_FLAGS.contains(&other) {
                    kept.extend(rest.next().cloned());
                }
            }
        }
    }
    kept
}

/// The most of a --strip-file read: far more than the strings a person
/// types (bko-rescue's hint and names).
const STRIP_FILE_MAX: u64 = 1 << 20;

/// The strings of a --strip-file, one a line (a trailing CR dropped),
/// empty lines skipped.
fn strip_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// The documents in an attached file's TEXT that teach the Collector more
/// than the text does: a bko-holt document (a plan's candidates and targets, a
/// status's targets: serials, WWIDs, by-id links and labels of this machine's
/// disks, which no dump may hold), or each event of an events file but the
/// progress ones, which hold figures only (a long copy has thousands).
fn attached_documents(text: &str) -> Vec<Value> {
    // autorewritten
    let ours = |v: &Value| {
        v.get_str("format")
            .is_some_and(|f| f.starts_with("bko-holt-"))
            || v.get("event").is_some()
    };
    if let Ok(document) = crate::json::parse(text) {
        return Some(document).filter(ours).into_iter().collect();
    }
    text.lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .filter_map(|l| crate::json::parse(l).ok())
        .filter(|v| ours(v) && v.get_str("event") != Some("progress"))
        .collect()
}

/// The flags whose value is a repository or a password file (or the file
/// that holds a rest-server's address, and the variable that names it to an
/// archiver step: `crate::repofile`): load's own (a plan document's `args`)
/// and the archiver's (its argv in a plan's stages, in `cmd` and `failed`
/// events, in a log's command lines).
const SECRET_FLAGS: [&str; 5] = [
    "--repo",
    "--repository",
    "--password-file",
    "--repo-file",
    crate::repofile::ENV,
];

/// The flags whose value is a key file's path: --wipe-secret's (the
/// caller's own key and password files), --ssh-key's and opendal's
/// `OPENDAL_KEY` (an sftp repository's key, `crate::sftp`).
const KEY_PATH_FLAGS: [&str; 3] = ["--wipe-secret", "--ssh-key", "OPENDAL_KEY"];

/// The variables an archiver step runs with whose value `learn_flag` knows:
/// where an sftp repository is and its key (`crate::sftp`, `env`), and the
/// file that holds a rest-server's address (`crate::repofile`).
const STEP_VARIABLES: [&str; 5] = [
    "OPENDAL_ENDPOINT",
    "OPENDAL_ROOT",
    "OPENDAL_USER",
    "OPENDAL_KEY",
    crate::repofile::ENV,
];

/// An sftp repository's folder, learned as a secret (replaced wherever it
/// appears) when it is this long at least: a shorter one (`/bko`) would
/// take bko-holt's own paths with it, so it is replaced only where it is
/// said to be the folder (`learn_sftp_folder`).
const SFTP_ROOT_MIN: usize = 8;

/// An sftp repository's FOLDER.  One shorter than `SFTP_ROOT_MIN` is replaced
/// only as opendal's `OPENDAL_ROOT`: in a log's command line
/// (`OPENDAL_ROOT=FOLDER`, shell-quoted as `Cmd::shell` writes it) and in a
/// plan's or an event's `env` pair (`["OPENDAL_ROOT", "FOLDER"]`, compact or
/// pretty).  A log line or plan step that names it so would otherwise keep a
/// folder named after a person or a machine.
fn learn_sftp_folder(c: &mut Collector, folder: &str) {
    // autorewritten
    if folder.len() >= SFTP_ROOT_MIN {
        c.learn_secret(folder);
        return;
    }
    let quoted = Value::from(folder).compact();
    let in_json = &quoted[1..quoted.len() - 1];
    let forms = [
        ["OPENDAL_ROOT=", &load::shell_quote(folder), ""],
        ["\"OPENDAL_ROOT\",\"", in_json, "\""],
        ["\"OPENDAL_ROOT\", \"", in_json, "\""],
    ];
    c.learn_keyed(folder, forms.map(|f| f.map(str::to_string)).to_vec());
}

/// A load run's ARGS as its record and a report show them: the passwords in
/// addresses hidden; of ARGS that load refuses, whichever of them it is
/// for, the flags' names and the layout only.
fn shown_args(args: &[String]) -> Vec<String> {
    if is_refused(args) {
        return args.iter().map(|a| address::refused(a)).collect();
    }
    load::plan::args_shown(args)
        .iter()
        .map(|a| load::plan::text_repo_redacted(&load::plan::repo_redacted(a)).into_owned())
        .collect()
}

/// Whether load refuses ARGS (but for what a report's plan leaves out), or
/// did: a record then has no values.
fn is_refused(args: &[String]) -> bool {
    load::parse_args(&plan_args(args)).is_err() || args.iter().any(|a| a == "REDACTED")
}

/// What FLAG's VALUE teaches the Collector, FLAG a command line's or one of
/// `STEP_VARIABLES`: a repository or a password file (`learn_repository`), a
/// key file's path (--key-file NAME=FILE's FILE and `KEY_PATH_FLAGS`'), or the
/// server, login name or folder of an sftp repository, which its archiver
/// steps' `OPENDAL_*` variables say apart (`crate::sftp`).  Any other FLAG's
/// teaches nothing.  A value that is itself a flag is a flag with its value
/// missing.
fn learn_flag(c: &mut Collector, flag: &str, value: &str) {
    // autorewritten
    if value.starts_with("--") || value == "REDACTED" {
        return;
    }
    match flag {
        _ if SECRET_FLAGS.contains(&flag) => learn_repository(c, value),
        "--key-file" => c.learn_key_file(value.split_once('=').map_or(value, |(_, file)| file)),
        _ if KEY_PATH_FLAGS.contains(&flag) => c.learn_key_file(value),
        "OPENDAL_ENDPOINT" => {
            // ssh://HOST:PORT, an IPv6 HOST in brackets.
            let server = value.strip_prefix("ssh://").unwrap_or(value);
            let host = server.rsplit_once(':').map_or(server, |(host, _)| host);
            let host = host.trim_start_matches('[').trim_end_matches(']');
            c.learn_login(None, Some(host));
        }
        "OPENDAL_USER" => c.learn_login(Some(value), None),
        "OPENDAL_ROOT" => learn_sftp_folder(c, value),
        _ => {}
    }
}

/// Learns ADDRESS, a repository's (or a password file's path), as a secret
/// (`Kind::Secret`), and what the archivers' messages name of it alone: its
/// server, a REST one's URL without the `rest:` and without the login too, and
/// an sftp one's login name and folder.
fn learn_repository(c: &mut Collector, address: &str) {
    // autorewritten
    // As `Redactor::text` leaves it when it replaces the names.
    let shown = crate::redact::scrub_passwords(&address::shown(address)).into_owned();
    c.learn_secret(&shown);
    // The archiver's errors name its server alone too, and a REST
    // server's address without the `rest:`.
    c.learn_text(&shown);
    if let Some(url) = shown.strip_prefix("rest:") {
        let url = url.trim_end_matches('/');
        c.learn_secret(url);
        // rustic-bko's errors leave the login out.
        if let Some((scheme, _)) = url.split_once("://")
            && let Some((_, server)) = url.split_once("REDACTED@")
        {
            c.learn_secret(&format!("{scheme}://{server}"));
        }
    }
    if let Some(Ok(sftp)) = crate::sftp::parse(address) {
        c.learn_login(Some(&sftp.user), Some(&sftp.host));
        learn_sftp_folder(c, &sftp.root);
    }
}

/// The repositories, password files and key files named in a document's
/// or an event's argument lists, at any depth.  Neither the dump nor this
/// machine holds them, and the recorded run (last-load.json) may be none
/// or another's: under --json, plan and status runs record nothing.
fn learn_argv_values(c: &mut Collector, v: &Value) {
    // autorewritten
    match v {
        Value::Arr(items) => {
            for (i, item) in items.iter().enumerate() {
                if let Some(flag) = item.as_str() {
                    if let Some(value) = items.get(i + 1).and_then(Value::as_str) {
                        learn_flag(c, flag, value);
                    }
                } else {
                    learn_argv_values(c, item);
                }
            }
        }
        Value::Obj(members) => members.iter().for_each(|(_, x)| learn_argv_values(c, x)),
        _ => {}
    }
}

/// The same in free text (a log's or error output's command lines): the value
/// of each step's variable (VAR=VALUE, as `Cmd::shell` writes them), then each
/// flag's next word, shell quotes and a JSON string's escapes taken off.
fn learn_text_flags(c: &mut Collector, text: &str) {
    // autorewritten
    const QUOTES: [char; 2] = ['\'', '"'];
    const AROUND_A_VALUE: [char; 6] = ['\'', '"', ',', ';', ')', '`'];
    // A word in capitals is help's placeholder ("--password-file FILE",
    // "--key-file NAME=FILE"), not a value; nor is an empty one.
    let placeholder = |word: &str| {
        word.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"_-.=".contains(&b))
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    for word in &words {
        if let Some((name, value)) = word.trim_start_matches(QUOTES).split_once('=')
            && STEP_VARIABLES.contains(&name)
        {
            let value = value.trim_matches(AROUND_A_VALUE);
            if !placeholder(value) {
                learn_flag(c, name, value);
            }
        }
    }
    for pair in words.windows(2) {
        let flag = pair[0].trim_start_matches(QUOTES);
        if flag != "--key-file" && !SECRET_FLAGS.contains(&flag) && !KEY_PATH_FLAGS.contains(&flag)
        {
            continue;
        }
        let value = pair[1].split('\\').next().unwrap_or("");
        let value = value.trim_matches(AROUND_A_VALUE);
        // Of NAME=FILE the FILE decides: where the whole is a placeholder, so is
        // its FILE.
        let file = value.split_once('=').map_or(value, |(_, file)| file);
        if !placeholder(file) {
            learn_flag(c, flag, value);
        }
    }
}

/// What report-bug learns from an attached file's TEXT (`--attach`): the
/// text, the flags' values in it, and each bko-holt document or event in
/// it, its argument lists' too.
pub fn learn_attachment(c: &mut Collector, text: &str) {
    learn_kept(c, text);
    for v in attached_documents(text) {
        learn_argv_values(c, &v);
        c.learn(&v);
    }
}

/// Learns the names in TEXT, a file's, and gives the end of it that the
/// report keeps (`LOG_LINES`).  Of what is left out only the names are
/// learned, not the addresses (`Collector::learn_cut`).
fn learn_kept(c: &mut Collector, text: &str) -> String {
    learn_text_flags(c, text);
    let kept = tail(text, LOG_LINES);
    if kept != text {
        c.learn_cut(text);
    }
    c.learn_text(&kept);
    kept
}

/// The `--no-redact` report's first line: every Kind the redaction would
/// have replaced, from `Kind::plural` (its first words, without what a
/// parenthesis adds), so it can't drift.
fn not_redacted_line() -> String {
    let kinds = crate::redact::Kind::ALL.map(|kind| {
        let plural = kind.plural();
        plural.split_once(" (").map_or(plural, |(first, _)| first)
    });
    format!(
        "NOT redacted: it holds this machine's {}, as they are.\n",
        kinds.join(", ")
    )
}

/// The line for the terminal, never the file, that names the addresses still
/// in the report's TEXT (`redact::leftovers`), the first few: none when there
/// are none.
fn left_line(text: &str) -> String {
    // autorewritten
    const NAMED_MAX: usize = 8;
    let left = crate::redact::leftovers(text);
    if left.is_empty() {
        return String::new();
    }
    let named = left[..left.len().min(NAMED_MAX)].join(", ");
    let more = if left.len() > NAMED_MAX { ", ..." } else { "" };
    format!(
        "Still in the file: {named}{more}\n  These look like e-mail or IP addresses: look at them before you post it.\n"
    )
}

/// Options with the names in --key-file NAME=FILE redacted, to run against
/// the redacted layout (a crypttab name such as luks-UUID changes with it).
fn redacted_opts(o: &Options, r: &Redactor) -> Options {
    let mut redacted = o.clone();
    for (name, _) in &mut redacted.key_files {
        *name = r.text(name);
    }
    redacted
}

/// The report A asks for, made at NOW on SYS: what the last load run did and
/// would do now, this system's dump, the logs and the files given, all redacted
/// (unless A says not to) by one Redactor.
///
/// The Redactor needs every name before the first is replaced, so what is
/// gathered is learned first and the text made last.  The order of the learning
/// gives the pseudonyms their numbers: this system's dump, the run's layout, its
/// arguments, its free text, the logs, the --stderr files, the --attach ones,
/// the strings to strip.  The dumps come before any free text, so that what
/// they hold keeps the pseudonyms it gets without it (`RustAudit1` H5-01).
pub fn build(sys: &Sys, a: &Args, now: &str) -> Bundle {
    // autorewritten
    let mut c = Collector::new();
    let (programs, mut notes) = versions(sys);
    let mut parts = vec![text_part("versions", programs)];

    let run = last_run(sys, a);
    let shown = run
        .as_ref()
        .map_or_else(Vec::new, |run| shown_args(&run.args));
    let known = run
        .as_ref()
        .map_or_else(Known::default, |run| Known::of(&run.args));
    // The run's free text, for the Collector.
    let mut said: Vec<String> = Vec::new();
    let about_run = match &run {
        None => format!(
            "none recorded ({RUN_DIR}/{LAST_RUN} isn't there); give load's arguments after -- to report one\n"
        ),
        Some(run) => run_described(run, &shown, &known, &mut said),
    };
    parts.push(text_part("last bko-holt load run", about_run));
    let real = match &run {
        None => None,
        Some(run) => run_to_make_again(sys, run, &shown, &mut said).unwrap_or_else(|why| {
            notes.push(format!("{why}; its plan isn't in the report"));
            None
        }),
    };

    let own = crate::dump(sys);
    match &own {
        Ok(dump) => c.learn(dump),
        Err(e) => {
            crate::sys::end_if_stopped(&format!("bko-holt report-bug: {e}"));
            notes.push(format!("bko-holt dump of this system failed: {e}"));
        }
    }
    if let Some((_, layout)) = &real {
        c.learn(layout);
    }
    if let Some(run) = &run {
        learn_run_args(&mut c, &run.args);
    }
    for text in &said {
        c.learn_text(text);
    }

    let mut files = log_parts(sys, &known, &mut c);
    for path in &a.stderr {
        if let Some(text) = given_file("--stderr", path, &known, &mut notes) {
            c.learn_text(path);
            let kept = learn_kept(&mut c, &text);
            files.push(text_part(format!("saved error output: {path}"), kept));
        }
    }
    for path in &a.attach {
        if let Some(text) = given_file("--attach", path, &known, &mut notes) {
            c.learn_text(path);
            learn_attachment(&mut c, &text);
            let kept = tail(&text, LOG_LINES);
            files.push(text_part(format!("attached: {path}"), kept));
        }
    }
    let r = if a.no_redact {
        if !a.strip_files.is_empty() {
            notes.push("--strip-file is ignored with --no-redact: nothing is replaced".into());
        }
        Collector::new().seal()
    } else {
        learn_strip_files(&mut c, &a.strip_files, &mut notes);
        c.seal()
    };

    if let (Some(run), Some((real, layout))) = (&run, real) {
        let redacted = RedactedRun::of(&real, &layout, &r, a.no_redact, sys);
        let plan = plan_text(sys, run, &shown, &real, &redacted, &mut notes);
        let status = status_text(sys, &real, &redacted);
        let path = &real.opts.layout;
        parts.push(text_part(format!("plan for that run, of {path}"), plan));
        parts.push(text_part(
            "status of the target disks (--only status)",
            status,
        ));
        parts.push(Part {
            title: format!("layout: {path} (the dump that run loaded)"),
            body: Body::Json(layout),
        });
    }
    parts.push(Part {
        title: "dump of this system (bko-holt dump)".into(),
        body: own.map_or_else(|e| Body::Text(format!("failed: {e}\n")), Body::Json),
    });
    parts.extend(files);

    let text = report_text(&parts, &r, a.no_redact, now);
    let terminal = if a.no_redact {
        "Not redacted (--no-redact): don't post this file publicly.\n".to_string()
    } else {
        // The originals, for the terminal only: still never a repository
        // URL's password (ext-audit 006).
        load::plan::text_repo_redacted(&r.summary(true)).into_owned() + &left_line(&text)
    };
    Bundle {
        text,
        terminal,
        notes,
    }
}

fn text_part(title: impl Into<String>, text: String) -> Part {
    Part {
        title: title.into(),
        body: Body::Text(text),
    }
}

/// ARGS as words of a shell command line.
fn shell_words(args: &[String]) -> String {
    let words: Vec<String> = args.iter().map(|a| load::shell_quote(a)).collect();
    words.join(" ")
}

/// What is known of RUN, its arguments as SHOWN and its error output without
/// the KNOWN passwords.  SAID gets the free text in it.
fn run_described(run: &Run, shown: &[String], known: &Known, said: &mut Vec<String>) -> String {
    // autorewritten
    let when = run.time.as_ref().map(|time| format!(", {time}"));
    let command = shell_words(shown);
    let mut t = format!("from {}{}\n", run.source, when.unwrap_or_default());
    t += &format!("command: bko-holt load {command}\n");
    said.push(command);
    if let Some(cwd) = &run.cwd {
        t += &format!("in: {cwd}\n");
        said.push(cwd.clone());
    }
    if let Some(cap) = run.env_cap {
        t += &format!("environment: {}={cap}\n", load::archcap::ENV);
    }
    if let Some(exit) = run.exit {
        t += &format!("exit status: {exit}\n");
    }
    if let Some(stderr) = &run.stderr {
        let stderr = known.hide(stderr);
        t += "---- its error output\n";
        t += if stderr.is_empty() {
            "(none)\n"
        } else {
            stderr.as_str()
        };
        said.push(stderr);
    }
    t
}

/// A load run to make here: its options, and the layout's text.
struct RunHere {
    opts: Options,
    text: String,
}

impl RunHere {
    /// Its exit status, standard output and error output.
    fn plan(&self, sys: &Sys) -> (u8, String, String) {
        load::run_or_panicked(&self.opts, &self.text, sys)
    }

    /// The exit status and all the output of `--only status` for it.
    fn status(&self, sys: &Sys) -> (u8, String) {
        let mut opts = self.opts.clone();
        opts.only = Some(load::Stage::Status);
        opts.through = None;
        let (code, out, err) = load::run_or_panicked(&opts, &self.text, sys);
        (code, out + &err)
    }
}

/// RUN, its arguments as SHOWN, to plan again here, and its layout.  None for
/// a run that asked for load's help.  SAID gets the layout's path.
///
/// # Errors
///
/// Why it can't be planned again.
fn run_to_make_again(
    sys: &Sys,
    run: &Run,
    shown: &[String],
    said: &mut Vec<String>,
) -> Result<Option<(RunHere, Value)>, String> {
    // autorewritten
    if is_refused(&run.args) {
        return Err("load refuses that run's arguments".into());
    }
    let mut opts = match load::parse_args(&plan_args(shown)) {
        Ok(Parsed::Run(opts)) => opts,
        Ok(Parsed::Help) => return Ok(None),
        Err(e) => return Err(format!("the load run's arguments don't parse ({e})")),
    };
    // The report's plan and status read as text mode's, whatever the run was.
    opts.json = false;
    // The run's thread cap from its own environment, not report-bug's
    // (parse_args reads none).
    if !opts.archiver_threads_given {
        opts.archiver_threads = run.env_cap;
    }
    if !opts.layout.starts_with('/')
        && let Some(cwd) = &run.cwd
    {
        opts.layout = format!("{}/{}", cwd.trim_end_matches('/'), opts.layout);
    }
    let path = &opts.layout;
    said.push(path.clone());
    let text = read_any(sys, path).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidData => format!(
            "{path}: bigger than load reads ({} bytes)",
            crate::LAYOUT_MAX
        ),
        _ => format!("{path}: can't read it"),
    })?;
    let layout =
        crate::json::parse(&text).map_err(|e| format!("{path}: not JSON ({})", e.message))?;
    Ok(Some((RunHere { opts, text }, layout)))
}

/// Learns a run's own ARGS, whether load takes them or not: each
/// `FLAG=VALUE`, and each other argument as the flag of the one after it.
fn learn_run_args(c: &mut Collector, args: &[String]) {
    for (i, arg) in args.iter().enumerate() {
        let next = args.get(i + 1).map(|next| (arg.as_str(), next.as_str()));
        if let Some((flag, value)) = arg.split_once('=').or(next) {
            learn_flag(c, flag, value);
        }
    }
}

/// A section for each of bko-holt's logs, its names learned, or one that says
/// there are none: load's own in `RUN_DIR`, then those that load left on this
/// system when it restored it (Haiku's under /system).
fn log_parts(sys: &Sys, known: &Known, c: &mut Collector) -> Vec<Part> {
    // autorewritten
    let mut paths = vec![format!("{RUN_DIR}/log/load.log")];
    for dir in ["/var/log/bko-holt", "/system/var/log/bko-holt"] {
        let mut names = sys.list(dir);
        names.sort();
        paths.extend(names.iter().map(|name| format!("{dir}/{name}")));
    }
    let mut logs = Vec::new();
    for path in paths {
        if let Some(text) = sys.read(&path) {
            let kept = learn_kept(c, &known.hide(&text));
            logs.push(text_part(format!("log: {path}"), kept));
        }
    }
    if logs.is_empty() {
        let none = format!("none: no {RUN_DIR}/log/load.log or /var/log/bko-holt/\n");
        logs.push(text_part("logs", none));
    }
    logs
}

/// The end of the file at PATH, given with FLAG, without the KNOWN passwords;
/// None, and a note, when it can't be read.
fn given_file(flag: &str, path: &str, known: &Known, notes: &mut Vec<String>) -> Option<String> {
    match read_tail_lines(path) {
        Ok(bytes) => Some(known.hide(&String::from_utf8_lossy(&bytes))),
        Err(e) => {
            notes.push(format!("{flag} {path}: {e}"));
            None
        }
    }
}

/// Learns the strings to strip in the files at PATHS.  A note never has the
/// file's text: only how many strings are left, or why it couldn't be read.
fn learn_strip_files(c: &mut Collector, paths: &[String], notes: &mut Vec<String>) {
    // autorewritten
    for path in paths {
        let bytes = match crate::bytes::read_bounded(std::path::Path::new(path), STRIP_FILE_MAX) {
            Ok(bytes) => bytes,
            Err(e) => {
                notes.push(format!("--strip-file {path}: {e}"));
                continue;
            }
        };
        let mut short = 0;
        for string in strip_lines(&String::from_utf8_lossy(&bytes)) {
            if !c.learn_strip(&string) {
                short += 1;
            }
        }
        if short > 0 {
            notes.push(format!(
                "--strip-file {path}: {short} line(s) under {} characters left as they are",
                crate::redact::STRIP_MIN
            ));
        }
    }
}

/// The run on the layout as R redacts it: what a developer can make of the
/// report.
struct RedactedRun<'a> {
    run: RunHere,
    r: &'a Redactor,
    /// R replaces no name, only passwords: RUN's plan is given as the
    /// original's.
    no_redact: bool,
    /// The disk pairs load found by WWID or serial, which it can't by the
    /// redacted layout's pseudonyms: given to RUN as --map instead.
    matched: Vec<(String, String)>,
    /// A target disk holds what load knows by the real identifiers only.
    by_identifiers: bool,
}

impl<'a> RedactedRun<'a> {
    /// REAL, whose layout is LAYOUT, on SYS.
    fn of(real: &RunHere, layout: &Value, r: &'a Redactor, no_redact: bool, sys: &Sys) -> Self {
        // autorewritten
        let (mut matched, by_identifiers) = if no_redact {
            (Vec::new(), false)
        } else {
            // (Where this panics, the plan has too, and says why.)
            load::caught(|| load::disk_pairs(&real.opts, &real.text, sys)).unwrap_or_default()
        };
        matched.retain(|(source, _)| !real.opts.maps.iter().any(|(mapped, _)| mapped == source));
        for (source, _) in &mut matched {
            *source = r.text(source);
        }
        let mut opts = redacted_opts(&real.opts, r);
        opts.maps.extend(matched.iter().cloned());
        let text = r.value(layout).pretty();
        Self {
            run: RunHere { opts, text },
            r,
            no_redact,
            matched,
            by_identifiers,
        }
    }
}

/// The plan of RUN, its arguments as SHOWN, made again now, of the REDACTED
/// layout or REAL's (`compared_plan`).  The exit status is REAL's always: load
/// compares the layout's identifiers with those on the disks here, where no
/// pseudonym is.
fn plan_text(
    sys: &Sys,
    run: &Run,
    shown: &[String],
    real: &RunHere,
    redacted: &RedactedRun<'_>,
    notes: &mut Vec<String>,
) -> String {
    // autorewritten
    let of_redacted = redacted.run.plan(sys);
    let (code, plan) = if redacted.no_redact {
        let (code, out, err) = of_redacted;
        (code, out + &err)
    } else {
        let of_real = real.plan(sys);
        let code = of_real.0;
        (code, compared_plan(redacted, of_redacted, of_real, notes))
    };
    let command = shell_words(&plan_args(shown));
    let mut t = format!("bko-holt load {command} -- exit {code}\n");
    if let Some(exit) = run.exit.filter(|&exit| exit != u64::from(code)) {
        t += &format!(
            "(the run itself ended with exit {exit}; this is its plan made again now, with the disks as they are)\n"
        );
    }
    if !redacted.matched.is_empty() {
        let pairs = redacted.matched.iter();
        let maps: Vec<String> = pairs
            .map(|(source, target)| format!("--map {source}={target}"))
            .collect();
        t += &format!(
            "(the run matched disks by WWID or serial; for the redacted layout, add {})\n",
            maps.join(" ")
        );
    }
    t + &plan
}

/// The plan to show, after a line that says which it is, of the two that load
/// made (exit status, standard output, error output): `OF_REDACTED`, the
/// REDACTED layout's, which is what a developer gets from the report's own
/// layout.  `OF_REAL`, the original's, mapped through the pseudonyms, must be
/// the same; where it isn't, it is the one given, redacted as text.
fn compared_plan(
    redacted: &RedactedRun<'_>,
    of_redacted: (u8, String, String),
    of_real: (u8, String, String),
    notes: &mut Vec<String>,
) -> String {
    // autorewritten
    let r = redacted.r;
    let (red_code, red_out, red_err) = of_redacted;
    let (code, out, err) = of_real;
    let same = code == red_code && r.unredact(&red_out) == out && r.unredact(&red_err) == err;
    let (red_said, said) = (red_out + &red_err, out + &err);
    if same {
        return format!(
            "(checked: the plan of the redacted layout is the original's, pseudonyms aside)\n{red_said}"
        );
    }
    let which = if code == red_code && sorted_lines(&r.unredact(&red_said)) == sorted_lines(&said) {
        // load sorts datasets and mount points by name, and pseudonyms sort
        // differently.
        "(checked: the plan of the redacted layout runs the same commands, in another order because pseudonyms sort\ndifferently; this is the original's, redacted)\n"
    } else if redacted.by_identifiers {
        // Nothing to ask the user to say: no redacted layout can have this
        // plan.
        "(the redacted layout's plan isn't the same: a target disk holds this layout's own partitions, from an earlier\nstage or from the source system, and load knows them only by the real identifiers; this is the original's)\n"
    } else {
        // What a developer reruns from the report won't match it exactly.
        notes.push(
            "the redacted layout's plan differs from the original's: please say so in the issue"
                .into(),
        );
        "(warning: the plan of the redacted layout differs from the original's beyond the pseudonyms; this is the original's)\n"
    };
    format!("{which}{}", r.text_beside(&said, &red_said))
}

/// The status of the target disks: REAL's, for the reason `plan_text`'s exit
/// status is.  The REDACTED layout's only tells load's own words from the
/// names in it (`Redactor::text_beside`).
fn status_text(sys: &Sys, real: &RunHere, redacted: &RedactedRun<'_>) -> String {
    let (code, mut said) = real.status(sys);
    if !redacted.no_redact {
        let (_, red_said) = redacted.run.status(sys);
        said = redacted.r.text_beside(&said, &red_said);
    }
    format!("exit {code}\n{said}")
}

/// The report's file: its head, PARTS as R redacts them, and, unless
/// `NO_REDACT`, what was redacted (never the originals).
fn report_text(parts: &[Part], r: &Redactor, no_redact: bool, now: &str) -> String {
    // autorewritten
    let mut text = format!(
        "BackOtter bug report, made by bko-holt report-bug {} at {now}\n",
        env!("CARGO_PKG_VERSION")
    );
    if no_redact {
        text += &not_redacted_line();
    } else {
        text += "Redacted: identifiers are replaced by pseudonyms (host-1, label2, bc000000-0000-4000-8000-000000000003),\nthe same one everywhere in this file; the last section says what was and wasn't.\n";
    }
    text += "Sections start with \"==== \"; a JSON section is one document, for `bko-holt load` to plan (boot-area and\nESP images over 4 KiB are left out, as KEY_omitted with their size and CRC-32, so it won't write them).\n";
    for part in parts {
        text += &format!("\n==== {}\n", r.text(&part.title));
        match &part.body {
            Body::Text(body) => {
                let body = r.text(body);
                text += &body;
                if !body.ends_with('\n') {
                    text.push('\n');
                }
            }
            Body::Json(v) => text += &slim(&r.value(v)).pretty(),
        }
    }
    if !no_redact {
        text += &format!("\n==== redaction\n{}", r.summary(false));
    }
    text + "\n==== end\n"
}

/// What kind of failure `check_plan` found, for a caller to act on without
/// reading its message (tests/corpus_build.rs: a leak stops a dump).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPlanFailure {
    /// The layout isn't JSON.
    NotJson,
    /// The redacted dump, its pseudonyms mapped back, isn't the original.
    MapBack,
    /// An identifier is left in the redacted dump.
    LeftInDump,
    /// load refused the arguments `check_plan` made for the layout.
    LoadArgs,
    /// load's plan of the redacted dump, mapped back, isn't the original's.
    PlanDiffers,
    /// An identifier is left in the plan of the redacted dump.
    LeftInPlan,
}

impl CheckPlanFailure {
    /// The words each message of this kind starts with.
    pub fn class(self) -> &'static str {
        match self {
            Self::NotJson => "not JSON",
            Self::MapBack => "the redacted dump doesn't map back to the original",
            Self::LeftInDump => "left in the redacted dump",
            Self::LoadArgs => "load's arguments",
            Self::PlanDiffers => "the plan of the redacted dump differs",
            Self::LeftInPlan => "left in the redacted dump's plan",
        }
    }

    /// Whether an identifier got past the redaction.
    pub fn is_leak(self) -> bool {
        matches!(self, Self::LeftInDump | Self::LeftInPlan)
    }

    /// The failure of this kind: its message is the class and then DETAIL,
    /// which starts with what parts the two (`: `).
    fn with_detail(self, detail: &str) -> CheckPlanError {
        CheckPlanError {
            kind: self,
            message: format!("{}{detail}", self.class()),
        }
    }
}

/// `check_plan`'s failure: its kind, and the message, which starts with the
/// kind's class and may quote the dump's identifiers.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckPlanError {
    /// Which check failed.
    pub kind: CheckPlanFailure,
    /// What Display prints: the whole message.
    pub message: String,
}

impl std::fmt::Display for CheckPlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CheckPlanError {}

/// The proof the redaction keeps `load` working: on a fake rescue system
/// with a blank disk of the same size for each of the dump's, `load`'s plan
/// of the redacted dump, with the pseudonyms mapped back, is the plan of the
/// original, byte for byte (but for what `same_line` and `stream_difference`
/// let pass), Problems and exit status too; the redacted dump maps back to the
/// original; and no identifier is left in the redacted dump or its plan, nor
/// anything shaped like an e-mail or IP address, learned or not.  Returns the
/// number of identifiers and plan lines.
///
/// # Errors
///
/// The first check that fails, by its kind (`CheckPlanFailure`), with a
/// message that may quote the dump's identifiers.
#[doc(hidden)]
pub fn check_plan(layout_text: &str) -> Result<(usize, usize), CheckPlanError> {
    // autorewritten
    use CheckPlanFailure as F;
    let dump = crate::json::parse(layout_text)
        .map_err(|e| F::NotJson.with_detail(&format!(": {}", e.message)))?;
    let (redacted, r) = crate::redact::redact(&dump);
    // Passwords (a LILO password=) never map back: the original as a
    // Redactor with nothing to redact gives it.
    let dump = Collector::new().seal().value(&dump);
    let back = r.unredact_value(&redacted);
    if back.compact() != dump.compact() {
        let differs = value_diff(&back, &dump, "").unwrap_or_default();
        return Err(F::MapBack.with_detail(&format!(": {differs}")));
    }
    let redacted_text = redacted.pretty();
    none_left(&r, &redacted_text, F::LeftInDump)?;

    let (rescue, args) = blank_rescue_system(&dump);
    let opts = match load::parse_args(&args) {
        Ok(Parsed::Run(opts)) => opts,
        other => return Err(F::LoadArgs.with_detail(&format!(" {args:?}: {other:?}"))),
    };
    rescue.file("/usr/sbin/rustic-bko", "");
    let run = |opts: &Options, layout: &str| {
        let runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.11.4+backotter.4\n",
        );
        load::run(
            opts,
            layout,
            &Sys::new(rescue.root(), Box::new(runner), true),
        )
    };
    let mut orig = run(&opts, layout_text);
    // Install every tool the plan asks for, as a rescue system would have; with
    // them it may ask for others.
    for _ in 0..4 {
        let missing = tools_asked_for(&orig.1);
        if missing.is_empty() {
            break;
        }
        for tool in missing {
            rescue.file(&format!("/usr/sbin/{tool}"), "");
        }
        orig = run(&opts, layout_text);
    }
    let red = run(&redacted_opts(&opts, &r), &redacted_text);
    if let Some(differs) = run_difference(&r, &red, &orig) {
        return Err(F::PlanDiffers.with_detail(&format!(": {differs}")));
    }
    let mut plan = red.1 + &red.2;
    // The steps that run bko-holt itself name it by its path: a developer's
    // is in their home directory, and their login name may be the dump's.
    if let Ok(exe) = std::env::current_exe() {
        plan = plan.replace(&*exe.to_string_lossy(), "bko-holt");
    }
    none_left(&r, &plan, F::LeftInPlan)?;
    Ok((r.entries.len(), orig.1.lines().count()))
}

/// Fails, as KIND, when TEXT still holds an identifier that R replaces, or
/// anything shaped like an address.
fn none_left(r: &Redactor, text: &str, kind: CheckPlanFailure) -> Result<(), CheckPlanError> {
    let mut left = r.leaks(text);
    left.extend(crate::redact::leftovers(text));
    if left.is_empty() {
        Ok(())
    } else {
        Err(kind.with_detail(&format!(": {left:?}")))
    }
}

/// A rescue system of DUMP's own architecture (`crate::arch`), which load
/// holds it to (`x86_64` for Tiny Hat's 32-bit image), with a blank disk for
/// each of DUMP's (sdq, sdr...) and no programs yet, and load's arguments to
/// restore DUMP, as layout.json, there.
fn blank_rescue_system(dump: &Value) -> (crate::testutil::Tree, Vec<String>) {
    // autorewritten
    let t = crate::testutil::Tree::new("redact-plan");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
        .file(
            "/proc/sys/kernel/arch",
            format!("{}\n", crate::arch::rescue_machine(dump)),
        );
    let mut args = vec!["layout.json".to_string()];
    for (i, disk) in dump.arr_at(&["storage", "disks"]).iter().enumerate() {
        let Some(name) = disk.get_str("name") else {
            continue;
        };
        let target = format!("sd{}", (b'q' + i as u8) as char);
        let size = disk.get_u64("size_bytes").unwrap_or(1 << 34);
        let sector = disk.get_u64("logical_sector_size").unwrap_or(512) as u32;
        t.disk(&target, &format!("8:{}", 16 * i), &[], sector).file(
            &format!("/sys/block/{target}/size"),
            format!("{}\n", size / 512),
        );
        args.extend(["--map".to_string(), format!("{name}={target}")]);
    }
    args.extend(["--repo".to_string(), "/srv/bko-repo".to_string()]);
    (t, args)
}

/// The programs that PLAN's Problems say aren't installed, without their
/// folders.
fn tools_asked_for(plan: &str) -> Vec<&str> {
    plan.lines()
        .filter_map(|l| {
            let problem = l.trim_start_matches("#   - ");
            let (tool, _) = problem.split_once(" isn't installed here")?;
            Some(tool.rsplit_once('/').map_or(tool, |(_, name)| name))
        })
        .collect()
}

/// How RED, load's run of the redacted dump (exit status, standard output and
/// error output), differs from ORIG, the original's, but for R's pseudonyms;
/// None when it doesn't.
fn run_difference(
    r: &Redactor,
    red: &(u8, String, String),
    orig: &(u8, String, String),
) -> Option<String> {
    if red.0 != orig.0 {
        return Some(format!("exit {} vs {}", red.0, orig.0));
    }
    stream_difference(r, &red.1, &orig.1).or_else(|| stream_difference(r, &red.2, &orig.2))
}

/// Where RED, what load printed for the redacted dump, isn't ORIG, what it
/// printed for the original, but for R's pseudonyms; None when it is.  A name's
/// stand-in can change which of two ways load writes a UEFI entry's optional
/// data (`efi_optional_data_as_bytes`): the two are the same when they are with
/// both as bytes.
fn stream_difference(r: &Redactor, red: &str, orig: &str) -> Option<String> {
    // autorewritten
    let back = &r.unredact(red);
    if back == orig || same_lines(r, [red, back, orig]) {
        return None;
    }
    let as_bytes = [red, back, orig].map(efi_optional_data_as_bytes);
    if same_lines(r, as_bytes.each_ref().map(String::as_str)) {
        return None;
    }
    let differs_at = |i: usize, back_line: &str, orig_line: &str| {
        Some(format!(
            "line {}: {back_line:?} (redacted, mapped back) vs {orig_line:?} (original)",
            i + 1
        ))
    };
    for (i, line) in lines_abreast([red, back, orig]).enumerate() {
        if !same_line(r, line) {
            let [_, back_line, orig_line] = line;
            return differs_at(i, back_line, orig_line);
        }
    }
    // Every line is the same, as far as the shortest text goes: the first that
    // differs at all (an escaped name's differs and is the same).
    for (i, (back_line, orig_line)) in back.lines().zip(orig.lines()).enumerate() {
        if back_line != orig_line {
            return differs_at(i, back_line, orig_line);
        }
    }
    Some(format!(
        "{} lines vs {}",
        back.lines().count(),
        orig.lines().count()
    ))
}

/// The lines of three TEXTS side by side, as far as the shortest goes.
fn lines_abreast(texts: [&str; 3]) -> impl Iterator<Item = [&str; 3]> {
    let [first, second, third] = texts.map(str::lines);
    first.zip(second).zip(third).map(|((a, b), c)| [a, b, c])
}

/// Whether TEXTS have as many lines each, and each is a `same_line`.
fn same_lines(r: &Redactor, texts: [&str; 3]) -> bool {
    let [red, back, orig] = texts.map(|text| text.lines().count());
    red == orig && back == orig && lines_abreast(texts).all(|line| same_line(r, line))
}

/// Whether RED, a line of the redacted dump's plan, is ORIG, the original's, but
/// for R's pseudonyms; BACK is RED with them mapped back.
///
/// A pseudonym maps back to the name as it is, so a line that holds a
/// name in an escaped form (sfdisk's name="a \"b\"", a shell-quoted
/// 'it'\''s') maps back to another line: that line is the same when the
/// original's, redacted, is the redacted dump's.  A load option's
/// optional data as load writes it (printf's octal escapes, or bytes as
/// --unicode text) holds a name's stand-in in that form: the line is
/// the same when its stand-ins map back there.
fn same_line(r: &Redactor, [red, back, orig]: [&str; 3]) -> bool {
    back == orig || r.text(orig) == red || r.unredact_optional_data(back) == orig
}

/// Where two JSON values first differ; for a blob, the first byte.
fn value_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    // autorewritten
    // By chars, not bytes: a byte cut can land inside a multi-byte char.
    let clip = |s: &str| s.chars().take(200).collect::<String>();
    match (a, b) {
        (Value::Obj(x), Value::Obj(y)) if x.len() == y.len() => {
            x.iter().zip(y).find_map(|((ka, va), (kb, vb))| {
                if ka == kb {
                    value_diff(va, vb, &format!("{path}/{ka}"))
                } else {
                    Some(format!("{path}: key {ka:?} vs {kb:?}"))
                }
            })
        }
        (Value::Arr(x), Value::Arr(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (va, vb))| value_diff(va, vb, &format!("{path}/{i}"))),
        (Value::Str(x), Value::Str(y)) if x != y => Some(
            blob_difference(x, y, path)
                .unwrap_or_else(|| format!("{path}: {:?} vs {:?}", clip(x), clip(y))),
        ),
        _ if a != b => Some(format!(
            "{path}: {} vs {}",
            clip(&a.compact()),
            clip(&b.compact())
        )),
        _ => None,
    }
}

/// `value_diff` of A and B, two base64 blobs of one size at PATH: the first
/// byte that differs, and in hex the 8 before it and the 24 from it on (nothing
/// when the blobs end before that).  None when they aren't such blobs.
fn blob_difference(a: &str, b: &str, path: &str) -> Option<String> {
    // autorewritten
    let key = path.rsplit('/').next().unwrap_or("");
    if !crate::redact::is_blob_key(key) {
        return None;
    }
    let (a, b) = (crate::bytes::unbase64(a)?, crate::bytes::unbase64(b)?);
    if a.len() != b.len() {
        return None;
    }
    let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(0);
    let around = |blob: &[u8]| {
        let from = at.saturating_sub(8);
        crate::bytes::hex(crate::bytes::sub(blob, from, 32))
    };
    Some(format!(
        "{path}: byte {at} of {}: {} vs {}",
        a.len(),
        around(&a),
        around(&b)
    ))
}

/// The lines of S sorted, to compare texts that have theirs in another order.
fn sorted_lines(s: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = s.lines().collect();
    lines.sort_unstable();
    lines
}

/// PLAN with each UEFI entry's optional data as bytes, whichever way
/// load writes it (`load::commands`, the UEFI entries): efibootmgr's
/// `--unicode TEXT` (TEXT's UTF-16LE), or `--append-binary-args FILE`
/// with the comment and the printf line that write FILE before it, each
/// as `--optional-data 'OCTAL'` on the efibootmgr line (printf's octal
/// escapes, which `Redactor::unredact_optional_data` maps back).
///
/// For `check_plan`: a name's stand-in (ASCII) can make the redacted dump's
/// data UTF-16 text where the original's isn't (an Arabic name's UTF-8
/// puts a lone surrogate in a pair), so load writes it the other way.
fn efi_optional_data_as_bytes(plan: &str) -> String {
    // autorewritten
    let lines: Vec<&str> = plan.lines().collect();
    let written: Vec<_> = lines.iter().map(|l| optional_data_written(l)).collect();
    let bytes_of = |file: &str| {
        let mut files = written.iter().flatten();
        files.find(|(f, _)| f == file).map(|(_, bytes)| bytes)
    };
    let mut out = String::with_capacity(plan.len());
    for (i, line) in lines.iter().enumerate() {
        let comment = line.starts_with("# UEFI entry ");
        if written[i].is_some() || comment && written.get(i + 1).is_some_and(Option::is_some) {
            continue;
        }
        let mut line = (*line).to_string();
        if line.starts_with("efibootmgr ") {
            replace_flag(&mut line, " --unicode ", |text| {
                let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                Some(optional_data_flag(&bytes))
            });
            replace_flag(&mut line, " --append-binary-args ", |file| {
                bytes_of(file).map(|bytes| optional_data_flag(bytes))
            });
        }
        out += &line;
        out.push('\n');
    }
    out
}

/// The file of optional data that LINE, a plan's, writes, and its bytes: `sh
/// -c`'s word is `printf 'OCTAL' > FILE`, each byte an escape (`\162`).
fn optional_data_written(line: &str) -> Option<(String, Vec<u8>)> {
    // autorewritten
    let (script, _) = load::shell_word(line.strip_prefix("sh -c ")?);
    let (octal, file) = script.strip_prefix("printf '")?.split_once("' > ")?;
    if !file.contains("efi-optional-data-") {
        return None;
    }
    let byte = |escape: &[u8]| {
        let digits = escape.strip_prefix(b"\\")?;
        if digits.len() != 3 || !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
            return None;
        }
        u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok()
    };
    let bytes: Option<Vec<u8>> = octal.as_bytes().chunks(4).map(byte).collect();
    Some((file.trim_matches('\'').to_string(), bytes?))
}

/// Replaces FLAG (with the spaces around it) and its value in LINE, a shell
/// command, by what WITH makes of the value; nothing when it makes nothing.
fn replace_flag(line: &mut String, flag: &str, with: impl FnOnce(&str) -> Option<String>) {
    let Some(at) = line.find(flag) else { return };
    let value_at = at + flag.len();
    let (value, len) = load::shell_word(&line[value_at..]);
    if let Some(new) = with(&value) {
        line.replace_range(at..value_at + len, &new);
    }
}

/// BYTES as ` --optional-data 'OCTAL'`, without their trailing NUL pairs:
/// --unicode text has no final NUL.
fn optional_data_flag(bytes: &[u8]) -> String {
    let mut bytes = bytes;
    if bytes.len() % 2 == 0 {
        while let Some(shorter) = bytes.strip_suffix(&[0, 0]) {
            bytes = shorter;
        }
    }
    let octal: Vec<String> = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    format!(" --optional-data '{}'", octal.concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tree;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn arguments() {
        assert_eq!(parse_args(&s(&["--help"])).unwrap(), None);
        let a = parse_args(&s(&[
            "-o",
            "r.txt",
            "--stderr",
            "e1",
            "--stderr",
            "e2",
            "--no-redact",
            "--",
            "l.json",
            "--map",
            "vda=sdb",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(a.output.as_deref(), Some("r.txt"));
        assert_eq!(a.stderr, s(&["e1", "e2"]));
        assert!(a.no_redact);
        assert_eq!(a.load_args, Some(s(&["l.json", "--map", "vda=sdb"])));
        assert!(
            parse_args(&s(&["l.json"]))
                .unwrap_err()
                .contains("after --")
        );
        assert!(
            parse_args(&s(&["--output"]))
                .unwrap_err()
                .contains("needs a value")
        );
        assert_eq!(
            plan_args(&s(&[
                "l",
                "--through",
                "format",
                "--commit",
                "--map",
                "a=b"
            ])),
            s(&["l", "--map", "a=b"])
        );
    }

    #[test]
    fn the_sample_layouts_plan_the_same_redacted() {
        check_plan(&load::layout::sample::bios_mbr()).unwrap();
    }

    /// A rescue system that ran `load` on a layout and failed: the bundle
    /// has every section, redacted, and finds the run by itself.
    #[test]
    fn report_owner_only_for_sudo_and_new_files() {
        assert_eq!(
            report_owner(true, 0, Some("1000"), Some("1000")),
            Some((1000, Some(1000)))
        );
        assert_eq!(
            report_owner(true, 0, Some("1000"), None),
            Some((1000, None))
        );
        assert_eq!(
            report_owner(true, 0, Some("1000"), Some("x")),
            Some((1000, None))
        );
        // Not root, not under sudo, root's own sudo, or a file already there.
        assert_eq!(report_owner(true, 1000, Some("1000"), Some("1000")), None);
        assert_eq!(report_owner(true, 0, None, Some("1000")), None);
        assert_eq!(report_owner(true, 0, Some("0"), Some("0")), None);
        assert_eq!(report_owner(true, 0, Some("alice"), None), None);
        assert_eq!(report_owner(false, 0, Some("1000"), Some("1000")), None);
    }

    #[test]
    fn write_report_is_private() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};
        let t = Tree::new("bugreport-write");
        let new = t.root().join("new.txt");
        write_report(new.to_str().unwrap(), "one", false).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "one");
        assert_eq!(
            std::fs::metadata(&new).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A regular file already there: rewritten and made 0600.
        let old = t.root().join("old.txt");
        std::fs::write(&old, "a much longer old text").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_report(old.to_str().unwrap(), "two", false).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "two");
        assert_eq!(
            std::fs::metadata(&old).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Not a regular file: written to, its mode left alone.
        let before = std::fs::metadata("/dev/null").unwrap().permissions().mode();
        write_report("/dev/null", "three", false).unwrap();
        assert_eq!(
            std::fs::metadata("/dev/null").unwrap().permissions().mode(),
            before
        );
        // A link to a regular file: refused, the file untouched, its mode
        // kept (HD4-03).  A link to a device is written through as before.
        let keep = t.root().join("keep.txt");
        std::fs::write(&keep, "keep").unwrap();
        std::fs::set_permissions(&keep, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = t.root().join("link.txt");
        std::os::unix::fs::symlink(&keep, &link).unwrap();
        let e = write_report(link.to_str().unwrap(), "seven", false).unwrap_err();
        assert!(
            e.to_string().contains("symbolic link to a regular file"),
            "{e}"
        );
        assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
        assert_eq!(
            std::fs::metadata(&keep).unwrap().permissions().mode() & 0o777,
            0o644
        );
        // A regular file with another name too (the user's decision,
        // 2026-12-06): refused, untouched, its mode kept.
        let other = t.root().join("other-name.txt");
        std::fs::hard_link(&keep, &other).unwrap();
        let e = write_report(keep.to_str().unwrap(), "eleven", false).unwrap_err();
        assert_eq!(e.to_string(), crate::snapcore::HARD_LINKED);
        assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
        assert_eq!(
            std::fs::metadata(&keep).unwrap().permissions().mode() & 0o777,
            0o644
        );
        std::fs::remove_file(&other).unwrap();
        let null = t.root().join("null");
        std::os::unix::fs::symlink("/dev/null", &null).unwrap();
        write_report(null.to_str().unwrap(), "eight", false).unwrap();
        assert!(
            std::fs::symlink_metadata(&null)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        // A descriptor of our own (/dev/fd/N, as /dev/stdout is fd 1): on a
        // pipe, written to.  On the BSDs and illumos opening it copies the
        // descriptor, whose (dev, ino) is the pipe's, not the /dev node's,
        // which mustn't refuse it.  On a regular file, refused (on Linux a
        // link to it; elsewhere the opened file isn't the name's own).
        // The pipe is cat's stdin, close-on-exec (std::io::pipe is Rust
        // 1.87's, and libc's pipe() would leak into the other tests'
        // children); cat's output is what came through it.
        let mut cat = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let w = cat.stdin.take().unwrap();
        let fd = format!("/dev/fd/{}", w.as_raw_fd());
        if std::path::Path::new(&fd).exists() {
            write_report(&fd, "nine", false).unwrap();
            drop(w);
            let got = cat.wait_with_output().unwrap();
            assert!(got.status.success());
            assert_eq!(got.stdout, b"nine");
            let held = std::fs::File::open(&keep).unwrap();
            let fd = format!("/dev/fd/{}", held.as_raw_fd());
            assert!(write_report(&fd, "ten", false).is_err());
            assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
        } else {
            drop(w);
            cat.wait().unwrap();
            eprintln!("write_report_is_private: no {fd}, descriptors not tried");
        }
        // A dry run's (BKO_HOLT_NO_COMMIT): a new file only.
        let dry = t.root().join("dry.txt");
        write_report(dry.to_str().unwrap(), "four", true).unwrap();
        assert_eq!(std::fs::read_to_string(&dry).unwrap(), "four");
        let e = write_report(dry.to_str().unwrap(), "five", true).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&dry).unwrap(), "four");
        assert_eq!(
            write_report("/dev/null", "six", true).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn value_flags_table() {
        // Every flag in the table takes a value, and parse_args's own
        // debug_assert holds the other way.
        for f in VALUE_FLAGS {
            assert!(
                parse_args(&[f.to_string()])
                    .unwrap_err()
                    .contains("needs a value"),
                "{f}"
            );
        }
    }

    #[test]
    fn bundle_from_a_failed_run() {
        let t = Tree::new("report-bug");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        let layout = load::layout::sample::bios_mbr().replace("\"deb13\"", "\"alice-pc\"");
        t.file("/srv/alice/layout.json", &layout);
        t.file("/.disk/backotter.json", r#"{"format": "backotter-image", "schema": 1, "image_id": "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10", "built": "2026-10-29T17:12:39Z", "platform": "linux", "base": {"os": "ubuntu", "release": "26.04.1"}, "kernel": "7.0.0-30-generic", "zfs": {"version": "2.4.0", "features": ["a", "b"]}}"#);
        let last = Obj::new()
            .set("time", "2026-11-07T03:40:00Z")
            .set("cwd", "/srv/alice")
            .set("args", Value::Arr(s(&["layout.json", "--map", "vda=vdb", "--through", "format", "--commit"]).into_iter().map(Value::Str).collect()))
            .set("exit", 1u64)
            .set("stderr", "bko-holt load: format: mkfs.btrfs failed (exit status: 1):\n    ERROR: b7b7b7b7-0000-4000-8000-000000000003 on alice-pc\n")
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        t.file(&format!("{RUN_DIR}/log/load.log"), "==== stage format\nmkfs.btrfs -U b7b7b7b7-0000-4000-8000-000000000003 /dev/vdb3\nFAILED\n");
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let a = Args::default();
        let b = build(&sys, &a, "2026-11-07T03:42:00Z");
        let txt = &b.text;
        let log_hdr = format!("==== log: {RUN_DIR}/log/load.log");
        for sect in [
            "==== versions",
            "==== last bko-holt load run",
            "==== plan for that run, of /srv/alice/layout.json",
            "==== status of the target disks",
            "==== layout: /srv/alice/layout.json",
            "==== dump of this system",
            log_hdr.as_str(),
            "==== redaction",
            "==== end",
        ] {
            assert!(txt.contains(sect), "no {sect:?} in:\n{txt}");
        }
        assert!(
            txt.contains("image         {\"image_id\":\"6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10\""),
            "{txt}"
        );
        assert!(
            !txt.lines()
                .find(|l| l.starts_with("image "))
                .unwrap()
                .contains("features"),
            "{txt}"
        );
        assert!(txt.contains("exit status: 1"));
        assert!(
            txt.contains(
                "command: bko-holt load layout.json --map vda=vdb --through format --commit"
            ),
            "{txt}"
        );
        assert!(
            txt.contains("(checked: the plan of the redacted layout is the original's"),
            "{txt}"
        );
        assert!(txt.contains("#   vda (16 GiB) -> /dev/vdb"), "{txt}");
        assert!(txt.contains("# Source: host-1,"), "{txt}");
        for gone in ["alice-pc", "b7b7b7b7", "0b0e2c6e", "1f2e3d4c"] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(txt.contains("Linux 7.0.0-30-generic"));
        assert!(b.terminal.contains("alice-pc -> host-1"), "{}", b.terminal);
        assert!(!txt.contains("alice-pc -> host-1"));
        // Not redacted on request.
        let a = Args {
            no_redact: true,
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-07T03:42:00Z");
        assert!(b.text.contains("alice-pc") && b.text.contains("NOT redacted"));
        assert!(!b.text.contains("==== redaction"));
    }

    /// A run whose plan panics, and panics again here: the report is made
    /// all the same, with the panic's words where the plan would be.
    #[test]
    fn a_plan_that_panics_is_in_the_report() {
        /// Panics at what only a load run asks.
        struct Panics;
        impl crate::sys::Runner for Panics {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                assert!(
                    prog != "zpool" || args != ["list", "-H", "-o", "name,altroot"],
                    "no slot 7 on alice-pc"
                );
                None
            }
        }
        let t = Tree::new("report-bug-panic");
        t.debian13();
        let layout = load::layout::sample::bios_mbr().replace("\"deb13\"", "\"alice-pc\"");
        t.file("/srv/l/layout.json", &layout);
        let v = load_run_record(
            &s(&["layout.json"]),
            load::EXIT_PANIC,
            "bko-holt load: internal error, the run ended here: no slot 7 on alice-pc\n",
            "/srv/l",
            None,
        );
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), v.pretty());
        let sys = Sys::new(t.root(), Box::new(Panics), true);
        let b = build(&sys, &Args::default(), "2026-11-07T03:42:00Z");
        let part = |title: &str| {
            let at = b.text.find(title).unwrap_or_else(|| panic!("no {title:?} in:\n{}", b.text));
            b.text[at..].split("\n==== ").next().unwrap().to_string()
        };
        let why = "bko-holt load: internal error, the run ended here: no slot 7 on host-1\n";
        assert!(part("==== last bko-holt load run").contains(why), "{}", b.text);
        let plan = part("==== plan for that run");
        assert!(plan.contains("-- exit 101\n") && plan.contains(why), "{plan}");
        let status = part("==== status of the target disks");
        assert!(status.contains("exit 101\n") && status.contains(why), "{status}");
        assert!(b.text.contains("==== layout: ") && b.text.ends_with("==== end\n"));
        assert!(!b.text.contains("alice-pc"), "{}", b.text);
    }

    /// The archiver thread cap the last run took from its own environment
    /// (last-load.json's `archiver_threads_env`) is in the report's plan
    /// of it, report-bug's own environment aside; an `--archiver-threads`
    /// in its arguments wins.
    #[test]
    fn the_runs_env_cap_is_in_its_plan() {
        let v = load_run_record(&s(&["l.json"]), 1, "", "/root", Some(2));
        assert_eq!(v.get("archiver_threads_env").and_then(Value::as_u64), Some(2));
        let v = load_run_record(&s(&["l.json"]), 1, "", "/root", None);
        assert!(v.get("archiver_threads_env").is_none());
        for (extra, capped) in [(&[][..], true), (&["--archiver-threads", "0"][..], false)] {
            let t = Tree::new("report-bug-env-cap");
            t.debian13();
            t.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            t.disk("vdb", "253:16", &[], 512)
                .file("/sys/block/vdb/size", "33554432\n");
            t.file("/srv/l/layout.json", load::layout::sample::bios_mbr());
            let mut args = s(&["layout.json", "--map", "vda=vdb", "--repo", "/srv/bko-repo"]);
            args.extend(s(extra));
            let last = Obj::new()
                .set("cwd", "/srv/l")
                .set("args", Value::Arr(args.into_iter().map(Value::Str).collect()))
                .set("exit", 1u64)
                .set("stderr", "")
                .set("archiver_threads_env", 2u64)
                .build();
            t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let txt = build(&sys, &Args::default(), "2026-12-15T12:00:00Z").text;
            assert!(txt.contains("environment: BKO_ARCHIVER_THREADS=2\n"), "{txt}");
            assert!(txt.contains("==== plan for that run"), "{txt}");
            assert_eq!(
                txt.contains("GOMAXPROCS=2 RAYON_NUM_THREADS=2"),
                capped,
                "{extra:?}:\n{txt}"
            );
        }
    }

    /// Free text is scanned as the dump is: a user name, a UUID and a MAC
    /// that are only in load's error output, its log, a --stderr file or
    /// the run's cwd get pseudonyms too (`RustAudit1` H5-01).
    #[test]
    fn identifiers_only_in_free_text() {
        let t = Tree::new("report-bug-text");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/home/bob/layout.json", load::layout::sample::bios_mbr());
        let last = Obj::new()
            .set("cwd", "/home/bob")
            .set(
                "args",
                Value::Arr(
                    s(&["layout.json", "--map", "vda=vdb"])
                        .into_iter()
                        .map(Value::Str)
                        .collect(),
                ),
            )
            .set("exit", 1u64)
            .set(
                "stderr",
                "bko-holt load: 5d1c0e9a-7b3f-4c2e-9a1d-0e4f3b2a1c9d is busy\n",
            )
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        t.file(
            &format!("{RUN_DIR}/log/load.log"),
            "link up on 52:54:00:9c:4e:17\n",
        );
        let errs = t.root().join("backup-errors.txt");
        std::fs::write(
            &errs,
            "error: lstat /home/bob/.cache/x: permission denied\n",
        )
        .unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let a = Args {
            stderr: vec![errs.display().to_string()],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-07T03:42:00Z");
        let txt = &b.text;
        for gone in ["/home/bob", "5d1c0e9a", "52:54:00:9c:4e:17"] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(txt.contains("in: /home/user1\n"), "{txt}");
        assert!(
            txt.contains("==== plan for that run, of /home/user1/layout.json"),
            "{txt}"
        );
        assert!(
            txt.contains("error: lstat /home/user1/.cache/x: permission denied"),
            "{txt}"
        );
        assert!(
            txt.contains("(checked: the plan of the redacted layout is the original's"),
            "{txt}"
        );
        assert!(b.terminal.contains("bob -> user1"), "{}", b.terminal);
    }

    /// `RT10i`: `--attach`, `--strip-file`, the plan document's disks learned,
    /// a recorded --json run re-run in text mode, `ISSUES` and the
    /// `--no-redact` line.
    #[test]
    fn rescue_attachments_and_stripped_strings() {
        let a = parse_args(&s(&[
            "--attach",
            "ev",
            "--attach",
            "plan.json",
            "--strip-file",
            "k/strip",
            "--strip-file",
            "k/more",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            (a.attach.clone(), a.strip_files.clone()),
            (s(&["ev", "plan.json"]), s(&["k/strip", "k/more"]))
        );
        let t = Tree::new("report-bug-attach");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/srv/alice/layout.json", load::layout::sample::bios_mbr());
        // A --json writing run, recorded as load records one.
        let last = Obj::new()
            .set("cwd", "/srv/alice")
            .set(
                "args",
                Value::Arr(
                    s(&[
                        "layout.json",
                        "--map",
                        "vda=vdb",
                        "--through",
                        "close",
                        "--commit",
                        "--json",
                        "--expect-plan",
                        &"a".repeat(64),
                    ])
                    .into_iter()
                    .map(Value::Str)
                    .collect(),
                ),
            )
            .set("exit", 1u64)
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        // This machine's disks as a plan document has them, in no dump.
        let plan = r##"{"format":"bko-holt-plan","schema":1,"candidates":[{"node":"sdc","by_id":"/dev/disk/by-id/usb-SanDisk_Ultra_4C530001150612110384-0:0","serial":"4C530001150612110384","wwid":null,"model":"SanDisk Ultra","contents":[{"dev":"sdc1","type":"ext4","label":"holiday-pics","size_bytes":1,"used_bytes":null}]},{"node":"sdd","by_id":"/dev/disk/by-id/wwn-0x5000c500a1b2c3d4","serial":"ZA1B2C3D","wwid":"naa.5000c500a1b2c3d4","model":"ST4000DM004"}],"text":"# sdd is ZA1B2C3D\n"}"##;
        let plan_path = t.root().join("plan.json");
        std::fs::write(&plan_path, format!("{plan}\n")).unwrap();
        let ev_path = t.root().join("events");
        std::fs::write(&ev_path, "{\"event\":\"start\",\"layout\":{\"hostname\":\"bobs-nas\"}}\n{\"event\":\"progress\",\"bytes\":1}\n{\"event\":\"warning\",\"text\":\"restore /srv/ZA1B2C3D.img: no xattrs\"}\n").unwrap();
        let log_path = t.root().join("rescue.log");
        std::fs::write(
            &log_path,
            "hint shown: Mittens the cat\nlocation: Grandma's attic\n",
        )
        .unwrap();
        let strip = t.root().join("strip");
        std::fs::write(&strip, "Mittens the cat\r\n\nGrandma's attic\nxy\n").unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let path = |p: &std::path::Path| p.display().to_string();
        let a = Args {
            attach: vec![path(&plan_path), path(&ev_path), path(&log_path)],
            strip_files: vec![path(&strip)],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-24T12:00:00Z");
        let txt = &b.text;
        for p in [&plan_path, &ev_path, &log_path] {
            assert!(
                txt.contains(&format!("==== attached: {}", path(p))),
                "{txt}"
            );
        }
        for gone in [
            "4C530001150612110384",
            "holiday-pics",
            "ZA1B2C3D",
            "5000c500a1b2c3d4",
            "bobs-nas",
            "Mittens",
            "Grandma",
        ] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
            assert!(
                !b.terminal.contains(gone) || !["Mittens", "Grandma"].contains(&gone),
                "{gone} on the terminal:\n{}",
                b.terminal
            );
        }
        assert!(
            txt.contains("hint shown: stripped1\n") && txt.contains("location: stripped2\n"),
            "{txt}"
        );
        assert!(
            txt.contains("model\":\"SanDisk Ultra"),
            "models are kept: {txt}"
        );
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains("1 line(s) under 3 characters")),
            "{:?}",
            b.notes
        );
        // The --json run's plan is a text plan: no --json, no --expect-plan.
        assert!(txt.contains("command: bko-holt load layout.json --map vda=vdb --through close --commit --json --expect-plan"), "{txt}");
        assert!(
            txt.contains("bko-holt load layout.json --map vda=vdb -- exit "),
            "{txt}"
        );
        assert!(txt.contains("#   vda (16 GiB) -> /dev/vdb"), "{txt}");
        // --no-redact: the line names every kind; --strip-file is ignored.
        let a = Args {
            no_redact: true,
            strip_files: vec![path(&strip)],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-24T12:00:00Z");
        let first = b.text.lines().nth(1).unwrap();
        assert!(
            first.starts_with(
                "NOT redacted: it holds this machine's hostnames, machine-ids, UUIDs and GUIDs, "
            ),
            "{first}"
        );
        for k in crate::redact::Kind::ALL {
            assert!(
                first.contains(k.plural().split(" (").next().unwrap()),
                "{k:?} not in {first:?}"
            );
        }
        assert!(
            first
                .ends_with("other identifiers, repositories and password-file paths, as they are."),
            "{first}"
        );
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains("--strip-file is ignored with --no-redact")),
            "{:?}",
            b.notes
        );
    }

    /// `RT10i` review: the repository, the password file and the key files
    /// an attached document names are learned from it, with no
    /// last-load.json (a --json plan run records none): a plan's `args`
    /// and its archiver argv, a `cmd` and a `failed` event's argv, a log's
    /// command line.  Help's placeholders ("--password-file FILE") stay.
    #[test]
    fn attached_documents_repository_learned() {
        let t = Tree::new("report-bug-attach-repo");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let repo = "sftp://zelda@zeldas-nas.example.org/srv/bko/zelda";
        let (pw, key) = ("/run/bko-rescue/k/1", "/run/bko-rescue/k/0");
        let args: Vec<Value> = [
            "load",
            "layout.json",
            "--map",
            "vda=vdb",
            "--repo",
            repo,
            "--password-file",
            pw,
            "--key-file",
            &format!("cryptroot={key}"),
            "--json",
        ]
        .iter()
        .map(|x| Value::Str(x.to_string()))
        .collect();
        let argv = |r: &str| -> Value {
            Value::Arr(
                [
                    "rustic-bko",
                    "--repository",
                    r,
                    "--password-file",
                    pw,
                    "restore",
                    "latest",
                    "/mnt/bko-target",
                ]
                .iter()
                .map(|x| Value::Str(x.to_string()))
                .collect(),
            )
        };
        let cmd = Obj::new()
            .set("kind", "run")
            .set("argv", argv(repo))
            .set("archiver", true)
            .build();
        let plan = Obj::new()
            .set("format", "bko-holt-plan")
            .set("schema", 1u64)
            .set("args", Value::Arr(args))
            .set(
                "stages",
                vec![
                    Obj::new()
                        .set("name", "restore")
                        .set("commands", vec![cmd])
                        .build(),
                ],
            )
            .set(
                "problems",
                vec![
                    Obj::new()
                        .set("code", "password_needed")
                        .set(
                            "text",
                            "--repo: give the repository's password with --password-file FILE",
                        )
                        .build(),
                ],
            )
            .set("text", "# --password-file FILE\n")
            .build();
        // Each document on its own: the events name another repository.
        let other = "rest:https://nas.zelda.example.org:8000/zelda";
        let ev = [
            Obj::new()
                .set("event", "cmd")
                .set("stage", "restore")
                .set("argv", argv(other))
                .build(),
            Obj::new()
                .set("event", "failed")
                .set("stage", "restore")
                .set("argv", argv("/media/zelda/bko-repo"))
                .build(),
        ];
        let plan_path = t.root().join("plan.json");
        std::fs::write(&plan_path, plan.pretty()).unwrap();
        let ev_path = t.root().join("events");
        std::fs::write(
            &ev_path,
            ev.iter().map(|v| v.compact() + "\n").collect::<String>(),
        )
        .unwrap();
        let log_path = t.root().join("rescue.log");
        std::fs::write(&log_path, "ran: bko-holt load /run/bko-rescue/layout.json --repo 's3:https://s3.zelda.example.org/bucket' --password-file FILE\n").unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let path = |p: &std::path::Path| p.display().to_string();
        let a = Args {
            attach: vec![path(&plan_path), path(&ev_path), path(&log_path)],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-24T12:00:00Z");
        let txt = &b.text;
        assert!(txt.contains("none recorded"), "{txt}");
        for gone in [
            repo,
            pw,
            key,
            other,
            "/media/zelda/bko-repo",
            "s3:https://s3.zelda.example.org/bucket",
            "zelda",
        ] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(txt.contains("/run/bko-rescue/k/keyfile1"), "{txt}");
        assert!(
            txt.contains("--password-file FILE"),
            "help's placeholder is kept: {txt}"
        );
        assert!(
            txt.contains("REDACTED1") && txt.contains("REDACTED4") && txt.contains("REDACTED6"),
            "{txt}"
        );
    }

    /// An sftp repository (crate::sftp): its server, login name, folder
    /// and key, from --repo and --ssh-key in a plan's `args`, and from the
    /// `OPENDAL_*` variables alone in a log's command line and a `cmd`
    /// event's `env`.
    #[test]
    fn an_sftp_repositorys_parts_are_learned() {
        let t = Tree::new("report-bug-sftp");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let strs = |v: &[&str]| Value::Arr(v.iter().map(|x| Value::Str(x.to_string())).collect());
        let plan = Obj::new()
            .set("format", "bko-holt-plan")
            .set("schema", 1u64)
            .set(
                "args",
                strs(&["load", "l.json", "--repo", "sftp://zelda@zeldas-nas.example.org/srv/bko/zelda", "--ssh-key", "/run/bko-rescue/k/ssh-key", "--json"]),
            )
            .build();
        let ev = Obj::new()
            .set("event", "cmd")
            .set("stage", "restore")
            .set("argv", strs(&["rustic-bko", "--repository", "opendal:sftp", "restore"]))
            .set(
                "env",
                Value::Arr(vec![
                    strs(&["OPENDAL_ENDPOINT", "ssh://[fd00::77]:2222"]),
                    strs(&["OPENDAL_ROOT", "/tank/backups/hyrule"]),
                    strs(&["OPENDAL_USER", "ganon"]),
                    strs(&["OPENDAL_KEY", "/run/bko-rescue/k2/id_hyrule"]),
                ]),
            )
            .build();
        let plan_path = t.root().join("plan.json");
        std::fs::write(&plan_path, plan.pretty()).unwrap();
        let ev_path = t.root().join("events");
        std::fs::write(&ev_path, ev.compact() + "\n").unwrap();
        let log_path = t.root().join("load.log");
        std::fs::write(&log_path, "RUSTIC_STRICT_EXIT=true OPENDAL_ENDPOINT=ssh://linknas.example.org:22 OPENDAL_ROOT=/volume1/bko/link OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=linkbk OPENDAL_KEY=/run/bko-rescue/k3/id_link rustic-bko --repository opendal:sftp restore latest /mnt/bko-target\n").unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let path = |p: &std::path::Path| p.display().to_string();
        let a = Args {
            attach: vec![path(&plan_path), path(&ev_path), path(&log_path)],
            ..Args::default()
        };
        let txt = &build(&sys, &a, "2026-11-24T12:00:00Z").text;
        for gone in [
            "zeldas-nas",
            "zelda",
            "/srv/bko/zelda",
            "/k/ssh-key",
            "fd00::77",
            "/tank/backups/hyrule",
            "ganon",
            "id_hyrule",
            "linknas",
            "/volume1/bko/link",
            "linkbk",
            "id_link",
        ] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(txt.contains("OPENDAL_KNOWN_HOSTS_STRATEGY=strict"), "{txt}");
        assert!(txt.contains("/run/bko-rescue/k/keyfile"), "{txt}");
    }

    /// A short sftp folder (under `SFTP_ROOT_MIN`) is replaced where it is
    /// named as `OPENDAL_ROOT`: a log's `OPENDAL_ROOT=/zelda`, a pretty
    /// plan's and a compact event's env pair; the same letters elsewhere
    /// (bko-holt's own `/bko...` paths) stay.
    #[test]
    fn a_short_sftp_folder_is_replaced_as_opendal_root() {
        let t = Tree::new("report-bug-sftp-short");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let strs = |v: &[&str]| Value::Arr(v.iter().map(|x| Value::Str(x.to_string())).collect());
        let plan = Obj::new()
            .set("format", "bko-holt-plan")
            .set("schema", 1u64)
            .set(
                "env",
                Value::Arr(vec![strs(&["OPENDAL_ROOT", "/epona"]), strs(&["OPENDAL_USER", "root"])]),
            )
            .build();
        let ev = Obj::new()
            .set("event", "cmd")
            .set("stage", "restore")
            .set("env", Value::Arr(vec![strs(&["OPENDAL_ROOT", "/navi"])]))
            .build();
        let plan_path = t.root().join("plan.json");
        std::fs::write(&plan_path, plan.pretty()).unwrap();
        let ev_path = t.root().join("events");
        std::fs::write(&ev_path, ev.compact() + "\n").unwrap();
        let log_path = t.root().join("load.log");
        std::fs::write(&log_path, "OPENDAL_ENDPOINT=ssh://nas.example.org:22 OPENDAL_ROOT=/zelda OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=root rustic-bko --repository opendal:sftp restore latest /mnt/bko-target\nOPENDAL_ROOT=/bko rustic-bko -P /run/bko-holt/archiver-profile.toml snapshots\n").unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let path = |p: &std::path::Path| p.display().to_string();
        let a = Args {
            attach: vec![path(&plan_path), path(&ev_path), path(&log_path)],
            ..Args::default()
        };
        let txt = &build(&sys, &a, "2026-11-24T12:00:00Z").text;
        for gone in ["zelda", "/epona", "/navi", "OPENDAL_ROOT=/bko "] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(txt.contains("OPENDAL_ROOT=REDACTED"), "{txt}");
        assert!(txt.contains("\"OPENDAL_ROOT\", \"REDACTED"), "{txt}");
        assert!(txt.contains("\"OPENDAL_ROOT\",\"REDACTED"), "{txt}");
        for kept in ["/mnt/bko-target", "/run/bko-holt/archiver-profile.toml"] {
            assert!(txt.contains(kept), "{kept} not in:\n{txt}");
        }
    }

    /// The report on a load run of ARGS that said SAID: the recorded run,
    /// or with WORDS one given after `--`, WORDS before its arguments.  A
    /// --stderr file holds SAID too.
    fn report_on(args: &[String], said: &[u8], words: Option<&[&str]>) -> Bundle {
        let load_args = words.map(|w| s(w).into_iter().chain(args.iter().cloned()).collect());
        report_as(
            args,
            said,
            Args {
                load_args,
                ..Args::default()
            },
        )
    }

    /// All that report-bug writes and prints of a load run of ARGS that
    /// said SAID, the recorded one or GIVEN after `--`: its report, which
    /// has SAID in an attached JSON file and in load.log too, its summary
    /// and its notes.
    fn all_said(args: &[String], said: &str, given: bool, no_redact: bool) -> String {
        let b = report_as(
            args,
            said.as_bytes(),
            Args {
                attach: s(&["root/events.json"]),
                load_args: given.then(|| args.to_vec()),
                no_redact,
                ..Args::default()
            },
        );
        [b.text, b.terminal, b.notes.join("\n")].join("\n")
    }

    /// The report A asks for, on a load run of ARGS that said SAID.
    fn report_as(args: &[String], said: &[u8], a: Args) -> Bundle {
        let t = Tree::new("report-bug-run-args");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/srv/l/layout.json", load::layout::sample::bios_mbr());
        t.file("/root/errors.txt", said);
        let refused = load::parse_args(args)
            .err()
            .map(|e| format!("bko-holt load: {e}\n"));
        let err = refused.unwrap_or_default() + &String::from_utf8_lossy(said);
        t.file(
            &format!("{RUN_DIR}/{LAST_RUN}"),
            load_run_record(args, 1, &err, "/srv/l", None).pretty(),
        );
        let log = Known::of(args).hide(&err);
        let log = load::plan::text_repo_redacted(&log);
        t.file(
            &format!("{RUN_DIR}/log/load.log"),
            crate::redact::scrub_passwords(&log).into_owned(),
        );
        t.file(
            "/root/events.json",
            Obj::new().set("stderr", err).build().compact(),
        );
        let at = |p: &str| t.root().join(p).display().to_string();
        let a = Args {
            stderr: vec![at("root/errors.txt")],
            attach: a.attach.iter().map(|p| at(p)).collect(),
            ..a
        };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        build(&sys, &a, "2026-12-23T12:00:00Z")
    }

    /// QA 30: after a run with an sftp repository, the report has none of
    /// its server, login name, folder and ssh key, nor the password file;
    /// a REST server's neither.
    #[test]
    fn a_load_runs_own_arguments_are_learned() {
        for (repo, said, secrets) in [
            (
                "sftp://zelda@hyrule.example.org:2222/srv/bko/castle",
                "zelda@hyrule.example.org: Permission denied (publickey).\n",
                &["zelda", "hyrule", "castle"][..],
            ),
            // Too short to be replaced as words.
            (
                "sftp://zo@nas/navi",
                "zo@nas: Permission denied (publickey).\n",
                &["zo@", "@nas", "=zo", "navi"],
            ),
            // The folder's `@` ends no password.
            (
                "sftp://zelda@hyrule:2222/srv/navi@castle",
                "sftp://zelda@hyrule:2222/srv/navi@castle: no\n",
                &["zelda", "hyrule", "navi", "castle"],
            ),
            (
                "sftp://zelda@[fd00::7]/srv/navi@castle",
                "no config in '/srv/navi@castle'\n",
                &["zelda", "fd00::7", "navi", "castle"],
            ),
            (
                "rest:https://zelda:s3cret@hyrule.lan:8000/castle",
                "error sending request for url (https://hyrule.lan:8000/castle/config)\n",
                &["zelda", "s3cret", "hyrule", "castle"],
            ),
            (
                "rest:https://zelda:s3cret@hyrule.example.org:8000/castle",
                "Head \"https://zelda:***@hyrule.example.org:8000/castle/config\": 401\n",
                &["zelda", "s3cret", "hyrule", "castle"],
            ),
        ] {
            let mut args = s(&["/srv/l/layout.json", "--map", "vda=vdb", "--repo", repo]);
            args.extend(s(&["--password-file", "/root/malon.pw"]));
            if repo.starts_with("sftp") {
                args.extend(s(&["--ssh-key", "/root/.ssh/id_epona"]));
            }
            for words in [None, Some(&[][..])] {
                let txt = report_on(&args, said.as_bytes(), words).text;
                assert!(txt.contains("==== plan for that run"), "{txt}");
                for x in secrets.iter().chain(&["malon", "id_epona"]) {
                    let left = txt.lines().find(|l| l.contains(x));
                    assert_eq!(left, None, "{repo}: {x}");
                }
            }
        }
    }

    /// Of arguments load refuses the record, the report and load's message
    /// have the flags' names and the layout; the report has no name of the
    /// others either.
    #[test]
    fn refused_arguments_are_not_shown() {
        let repo = "sftp://zelda@hyrule/srv/bko/castle";
        for (given, shown) in [
            (&["-p", "Tr1f0rce"][..], "-p REDACTED"),
            (&["-pTr1f0rce"], "REDACTED"),
            (&["--repo-password=Tr1f=0rce"], "--repo-password=REDACTED"),
            (&["Tr1f", "0rce"], "REDACTED REDACTED"),
            (&["Tr1f:0rce@x.json"], "REDACTED"),
            (&["--rep", repo, "b.json"], "--rep REDACTED b.json"),
        ] {
            let mut args = s(&["/srv/l/layout.json", "--repo", repo]);
            args.extend(s(given));
            let said = load::parse_args(&args).unwrap_err();
            assert!(!said.contains("Tr1f") && !said.contains("zelda"), "{said}");
            let line = format!("command: bko-holt load /srv/l/layout.json --repo REDACTED {shown}\n");
            for given in [false, true] {
                for no_redact in [false, true] {
                    let txt = all_said(&args, "", given, no_redact);
                    assert!(txt.contains(&line), "not {line} in:\n{txt}");
                    assert!(!txt.contains("Tr1f") && !txt.contains("0rce"), "{txt}");
                    assert!(!txt.contains("==== plan for that run"), "{txt}");
                }
            }
            let txt = report_on(&args, b"zelda@hyrule: no\n", Some(&[])).text;
            for x in ["zelda", "hyrule", "castle"] {
                assert!(!txt.contains(x), "{x}: {args:?}:\n{txt}");
            }
        }
    }

    /// A password that is the login name, the folder and a word of the
    /// report too: only the address loses it, or a gap would name it.
    #[test]
    fn a_password_is_no_word_to_replace() {
        let repo = "rest:https://backup:backup@nas/backup";
        let args = &ways_to_give(repo)[0];
        let said = "no backup in this backup: https://backup:backup@nas/backup\n";
        let v = load_run_record(args, 1, said, "/", None);
        let want = "no backup in this backup: https://backup:REDACTED@nas/backup\n";
        assert_eq!(v.get_str("stderr"), Some(want));
        assert!(all_said(args, said, false, true).contains(want));
        // Nor is a key file's name one.
        let args = s(&["l.json", "--key-file", "secret=/k/epona"]);
        assert_eq!(shown_args(&args), args);
        assert_eq!(Known::of(&args).hide("secret=/k/epona"), "secret=/k/epona");
    }

    /// Each address below with no password and with each a person may have
    /// (second review of QA 30): its two words are `Tr1f` and `0rce`.
    fn addresses_with_passwords() -> Vec<String> {
        let mut all = Vec::new();
        for address in [
            "rest:https://zelda:PW@hyrule.example.org:8000/castle",
            "rest:http://zelda:PW@hyrule/castle/backup",
            "rest:zelda:PW@hyrule:8000/castle",
            "https://zelda:PW@hyrule:8000/castle",
            "sftp://zelda:PW@hyrule/srv/castle",
            "sftp:zelda:PW@hyrule:srv/castle",
            "s3:https://zelda:PW@hyrule/castle",
            "REST:HTTPS://zelda:PW@HYRULE.example.org/castle",
            "ftp://zelda:PW@hyrule/castle",
            "res:https://zelda:PW@hyrule/castle",
            "restic:https://zelda:PW@hyrule/castle",
            "rest::https://zelda:PW@hyrule/castle",
            "rest: https://zelda:PW@hyrule/castle",
            "webdav:https://zelda:PW@hyrule/castle",
        ] {
            all.push(address.replace(":PW@", "@"));
            for between in [
                "", " ", "\"", "'", "/", "#", "?", "@", ":", "%2F", "%", "\\", "\n", "\t", "ä",
                "`", "$", ",", "&pass=", " ://", "@x/ ",
            ] {
                all.push(address.replace("PW", &format!("Tr1f{between}0rce")));
            }
        }
        all
    }

    /// Where a run's record hides an address's password, load can tell, so
    /// that no archiver is asked with it (QA 3); not of the address itself.
    #[test]
    fn a_recorded_address_says_its_password_is_hidden() {
        let mut all = addresses_with_passwords();
        all.extend(reviewed_addresses());
        for repo in all {
            let v = load_run_record(&ways_to_give(&repo)[0], 1, "", "/srv/l", None);
            let shown = v.arr_at(&["args"])[4].as_str().unwrap();
            // (The login name goes with it in a kind load doesn't know.)
            let hides = shown != repo;
            assert!(hides || !repo.contains("0rce"), "{shown:?}");
            assert_eq!(address::is_hidden(shown), hides, "{shown:?}");
            assert!(!address::is_hidden(&repo), "{repo:?}");
        }
    }

    /// The ways to give load the repository REPO, three of them mistyped.
    fn ways_to_give(repo: &str) -> [Vec<String>; 4] {
        let args = |given: &[&str]| {
            let mut args = s(&["/srv/l/layout.json", "--map", "vda=vdb"]);
            args.extend(s(given));
            args
        };
        [
            args(&["--repo", repo, "--password-file", "/root/malon.pw"]),
            args(&[&format!("--repo={repo}"), "--password-file=/root/malon.pw"]),
            args(&["--repositry", repo, "--password-file", "/root/malon.pw"]),
            args(&["-r", repo, "--password-file", "/root/malon.pw"]),
        ]
    }

    /// TEXT as it was before QA 30 (a7a891b1d): the password of each URL in
    /// it `REDACTED` from its first `:` to its last `@`, before a `/`, a
    /// line's end or one of CLOSES.
    fn hidden_before(text: &str, closes: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, url)) = rest.split_once("://") {
            let end = url.find(|c| "/\n".contains(c) || closes.contains(c));
            let login = url[..end.unwrap_or(url.len())].rfind('@').unwrap_or(0);
            let from = url[..login].find(':').map_or(login, |k| k + 1);
            let password = if from < login { "REDACTED" } else { "" };
            out += &[before, "://", &url[..from], password].concat();
            rest = &url[login..];
        }
        out + rest
    }

    /// Those of `reviewed_addresses` with `zelda:PW@` in them, by every PW.
    fn reviewed_urls() -> Vec<String> {
        let mut all = Vec::new();
        for address in [
            "rest:https://zelda:PW@hyrule:8000/castle",
            "rest:http://zelda:PW@hyrule:8000/",
            "rest:zelda:PW@hyrule:8000/castle",
            "https://zelda:PW@hyrule/castle",
            "sftp://zelda:PW@hyrule/srv/castle",
        ] {
            for password in [
                "Tr1f 0rce@w1sdom c0urage",
                "Tr1f@0rce w1sdom",
                "Tr1f @ 0rce",
                "Tr1f @0rce w1sdom",
                "Tr1f@ 0rce w1sdom",
                "Tr1f 0rce @w1sdom c0urage",
                "Tr1f@0rce @w1sdom @ c0urage",
                "Tr1f \"0rce@w1sdom\" c0urage",
                "Tr1f's 0rce@w1sdom c0urage",
                "Tr1f/0rce w1sdom@c0urage now",
                "Tr1f 0rce/w1sdom@c0urage now",
                "Tr1f@0rce w1sdom/c0urage",
                "Tr1f@0rce/w1sdom\"",
                "Tr1f@0rce / w1sdom :)",
                "Tr1f@0rce w1sdom #7",
                "Tr1f# 0rce:w1sdom",
                "Tr1f? 0rce w1sdom",
                "Tr1f% 0rce",
                "Tr1f@: 0rce#1",
                "Tr1f, 0rce@w1sdom, c0urage",
                "Tr1f: 0rce@w1sdom: c0urage",
                "Tr1f - 0rce@w1sdom - c0urage",
                "Tr1f & 0rce@w1sdom",
                "Tr1f 0rce ://w1sdom@c0urage",
                "Tr1f pass=0rce w1sdom",
                "Tr1f, 0rce&password=w1sdom",
                "8131 0rce@w1sdom",
            ] {
                all.push(address.replace("PW", password));
            }
        }
        all
    }

    /// The addresses the later reviews of QA 30 had wrong.  The words of a password are `Tr1f`, `0rce`,
    /// `w1sdom` and `c0urage`; without one, all of an address stays.
    fn reviewed_addresses() -> Vec<String> {
        let mut all = reviewed_urls();
        for repo in [
            // Among an rclone remote's options, not obscured.
            "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f@0rce:/srv/castle",
            "rclone::smb,pass=Tr1f@0rce@w1sdom,user=zelda@hyrule.org,host=hyrule:castle",
            "rclone::webdav,url=\"https://hyrule:8000/dav\",user=zelda,pass=Tr1f@0rce:castle",
            "rclone::webdav,url=https://hyrule,user=zelda,pass='Tr1f:0rce,@w1sdom':castle",
            // With a space in it, which ends a value in a text.
            "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f 0rce@w1sdom c0urage:castle",
            "rclone::sftp,key_file_pass=Tr1f: 0rce, w1sdom!,user=zelda,host=hyrule:/castle",
            "rclone::smb,host=hyrule,pass=\"Tr1f 0rce:w1sdom\":castle",
            "rclone::smb,host=hyrule,pass=Tr1f 0rce@w1sdom",
            "rclone::http,url='https://zelda:Tr1f@0rce@hyrule/dav',no_head=true:castle",
            // The same with no `rclone:`.
            ":sftp,host=hyrule,user=zelda,pass=Tr1f@0rce:/srv/castle",
            // In a query after what can't be a port.
            "rest:https://hyrule:80OO/castle?password=Tr1f@0rce",
            "hyrule:castle?password=Tr1f@0rce",
            // An `@` a sign too early, by which `@https` may be the login
            // name, or too late.
            "rest:@https://zelda:Tr1f\"0rce@hyrule:8000/castle",
            // What an archiver takes for a folder has a URL in it.
            "https:/z/elda: @lon ://lon: 0rce@hyrule:8000/castle",
            "rest:https://zelda:@Tr1f 0rce@hyrule:8000/castle",
        ] {
            all.push(repo.into());
        }
        all.extend(PLAIN.map(String::from));
        all
    }

    /// Addresses with no password, which stay as they are.
    const PLAIN: [&str; 14] = [
            "rclone:gdrive:castle/zelda@hyrule",
            "rclone:zelda@hyrule:castle",
            "rclone::local:/srv/zelda@hyrule",
            "RCLONE:gdrive:castle/zelda@hyrule",
            "b2:castle:zelda@hyrule",
            "gs:castle:/zelda@hyrule",
            "azure:castle:/zelda@hyrule",
            "swift:castle:/zelda@hyrule",
            "s3:hyrule/castle/zelda@home",
            "s3:https://hyrule/castle/zelda@home",
            "sftp:hyrule:/srv/castle/zelda@home",
            "/srv/castle/zelda@hyrule",
            "/media/castle:1/zelda@hyrule",
            "rest:https://hyrule:80OO/castle",
    ];

    /// The reviews' addresses (QA 30), as load and the archivers may say
    /// them: no word of a password is in load's output more often than
    /// before QA 30, nor in a run's record or a report at all; the rest of
    /// what was said is.
    #[test]
    fn no_word_of_a_password_is_shown() {
        let mut all = reviewed_addresses();
        all.extend(addresses_with_passwords());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let left = std::sync::Mutex::new(Vec::new());
        let words = ["Tr1f", "0rce", "w1sdom", "c0urage", "8131"];
        let check = |repo: &str| {
            let mut wrong = Vec::new();
            // rustic-bko leaves the kind out.
            let kinds = ["rest:", "rclone:", "RCLONE:"];
            let said = kinds.iter().find_map(|k| repo.strip_prefix(k));
            let said = said.unwrap_or(repo);
            // Go takes a `#` for the end of a URL's server and folder, and
            // what is after the `:` for a port.
            let cut = said.split('#').next().unwrap();
            let port = cut.split('/').find(|p| p.contains("Tr1f")).unwrap_or("");
            let port = port.split_once(':').map_or("", |(_, port)| port);
            let said = format!(
                "Fatal: unable to open repository at {repo}: no such host\n\
                 Could not load the backend `REST Backend` at `{said}`. Please check the backend.\n\
                 Fatal: parse {said:?}: is it there?\n\
                 Fatal: parse {cut:?}: invalid port {:?} after host\n\
                 rustic-bko --repository {} snapshots\n{}\n",
                format!(":{port}"),
                load::shell_quote(repo),
                Value::Str(format!("none at {repo}, nor {said:?}")).compact()
            );
            let mut shown = |what: &str, text: &str| {
                for l in text.lines().filter(|l| words.iter().any(|w| l.contains(w))) {
                    wrong.push(format!("{repo:?}, {what}: {l}"));
                }
            };
            for args in ways_to_give(repo) {
                let v = load_run_record(&args, 1, &said, "/", None);
                shown("the record", &v.pretty());
            }
            let args = &ways_to_give(repo)[0];
            // A recorded run's address is hidden: what it said was, by load.
            let hidden = Known::of(args).hide(&said);
            for (given, said) in [(false, &hidden), (true, &said)] {
                for no_redact in [false, true] {
                    let txt = all_said(args, said, given, no_redact);
                    shown(&format!("given {given}, --no-redact {no_redact}"), &txt);
                    for rest in [" no such host\n", " Please check the backend.\n"] {
                        if !txt.contains(rest) {
                            shown("gone", &format!("Tr1f {rest}"));
                        }
                    }
                }
            }
            // Quotes were seen only at the start of the URL's own word.
            let word = " \t\"";
            let before = repo.split("://").next().unwrap();
            let quoted = if before.contains(' ') { word } else { "" };
            for (t, closes) in [
                (&format!("{repo:?}"), quoted),
                (&load::shell_quote(repo), quoted),
                (&said, word),
            ] {
                let (old, new) = (hidden_before(t, closes), load::plan::text_repo_redacted(t));
                for w in words {
                    if new.matches(w).count() > old.matches(w).count() {
                        shown("load's output", &new);
                    }
                }
            }
            left.lock().unwrap().extend(wrong);
        };
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    while let Some(repo) =
                        all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        check(repo);
                    }
                });
            }
        });
        let left = left.into_inner().unwrap();
        assert!(left.is_empty(), "{}:\n{}", left.len(), left.join("\n"));
        for repo in PLAIN {
            assert_eq!(address::shown(repo), repo);
        }
    }

    /// A text-mode run's record holds no repository URL's password: not in
    /// its args, not in its error output, even where the 64 KiB cut falls
    /// inside the URL (ext-audit 006).
    #[test]
    fn a_load_run_record_redacts_url_passwords() {
        let repo = "rest:https://zelda:s3cret@nas.example.org:8000/zelda";
        let args = s(&["l.json", "--repo", repo, "--commit"]);
        let said = format!("bko-holt load: restore: rustic-bko failed (exit status: 1):\n    error: {repo} said 401\n");
        let v = load_run_record(&args, 1, &said, "/root", None);
        let text = v.pretty();
        assert!(!text.contains("s3cret"), "{text}");
        assert_eq!(
            v.arr_at(&["args"])[2].as_str(),
            Some("rest:https://zelda:REDACTED@nas.example.org:8000/zelda")
        );
        assert!(v.get("stderr").and_then(Value::as_str).unwrap().contains("zelda:REDACTED@nas"));
        // The cut 64 KiB before the end falls inside the URL's user name.
        let at = "error: rest:https://ze".len();
        let long = format!("x\nerror: {repo}\n{}", "y".repeat(65536 - (repo.len() + "error: \n".len() - at)));
        assert!(tail_bytes(&long, 65536).starts_with("lda:s3cret@"), "the case is the cut's");
        let v = load_run_record(&args, 1, &long, "/root", None);
        let err = v.get("stderr").and_then(Value::as_str).unwrap();
        assert!(!err.contains("s3cret") && err.len() <= 65536, "{}", &err[..80]);
    }

    /// A password typed with a space or a `"` in it: the argument still
    /// recorded with it `REDACTED` (as before ext-audit 006's redaction of
    /// text mode's record, --json's was `repo_redacted`), and the plan's
    /// shell-quoted command and Go's quoting of the URL in the error output
    /// alike.
    #[test]
    fn a_load_run_record_redacts_passwords_with_spaces_and_quotes() {
        for pw in ["s3 cret", "s3\"cret", "s3'cret x"] {
            let repo = format!("rest:https://zelda:{pw}@nas/r");
            let args = s(&["l.json", "--repo", &repo, "--json"]);
            let said = format!(
                "rustic-bko --repository {} restore latest /mnt/bko-target\nFatal: parse {:?}: net/url: invalid userinfo\n",
                load::shell_quote(&repo),
                repo.strip_prefix("rest:").unwrap()
            );
            let v = load_run_record(&args, 1, &said, "/root", None);
            let text = v.pretty();
            assert!(!text.contains("cret"), "{pw:?}: {text}");
            assert_eq!(v.arr_at(&["args"])[2].as_str(), Some("rest:https://zelda:REDACTED@nas/r"));
            assert_eq!(text.matches("zelda:REDACTED@nas").count(), 3, "{text}");
        }
    }

    #[test]
    fn plan_args_are_a_text_runs() {
        let sha = "b".repeat(64);
        assert_eq!(
            plan_args(&s(&[
                "l",
                "--json",
                "--through",
                "close",
                "--commit",
                "--expect-plan",
                &sha,
                "--map",
                "a=b"
            ])),
            s(&["l", "--map", "a=b"])
        );
        assert_eq!(
            plan_args(&s(&["l", "--json=1", "--only", "status"])),
            s(&["l"])
        );
        // A value is kept whatever it reads.
        assert_eq!(
            plan_args(&s(&[
                "l",
                "--repo",
                "/r",
                "--snapshot",
                "--json",
                "--key-file",
                "--commit"
            ])),
            s(&[
                "l",
                "--repo",
                "/r",
                "--snapshot",
                "--json",
                "--key-file",
                "--commit"
            ])
        );
    }

    #[test]
    fn issues_and_the_help() {
        assert_eq!(ISSUES, "https://github.com/mchobbit/backotter/issues");
        assert!(
            USAGE.contains(&format!("an issue at {ISSUES} :")) && !USAGE.contains("/new/choose"),
            "{USAGE}"
        );
        for f in ["--attach FILE", "--strip-file FILE"] {
            assert!(USAGE.contains(f), "{f} not in the help");
        }
    }

    #[test]
    fn stderr_tail_cuts_at_a_character() {
        let t = "é".repeat(40);
        let cut = tail_bytes(&t, 11);
        assert_eq!(cut, "é".repeat(5));
        assert_eq!(tail_bytes("abc", 10), "abc");
    }

    #[test]
    fn linux_image_marker_on_cdrom() {
        let t = Tree::new("report-bug-cdrom");
        t.debian13();
        t.file(
            "/cdrom/.disk/backotter.json",
            r#"{"image_id": "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10", "platform": "linux"}"#,
        );
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-43-generic #43 SMP x86_64\n",
            )),
            true,
        );
        let (v, _) = versions(&sys);
        assert!(
            v.contains("\"platform\":\"linux\"") && v.contains("(/cdrom/.disk/backotter.json)"),
            "{v}"
        );
    }

    #[test]
    fn status_of_disks_matched_by_serial() {
        let t = Tree::new("report-bug-serial");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/sys/block/vdb/device/model", "QEMU HARDDISK\n")
            .file("/sys/block/vdb/device/serial", "ALICE-SER-77\n");
        let layout = load::layout::sample::bios_mbr()
            .replace("\"deb13\"", "\"alice-pc\"")
            .replacen(
                "\"model\": null, \"serial\": null",
                "\"model\": \"QEMU HARDDISK\", \"serial\": \"ALICE-SER-77\"",
                1,
            );
        assert!(layout.contains("ALICE-SER-77"));
        t.file("/srv/alice/layout.json", &layout);
        let last = Obj::new()
            .set("cwd", "/srv/alice")
            .set(
                "args",
                Value::Arr(
                    s(&["layout.json", "--through", "format", "--commit"])
                        .into_iter()
                        .map(Value::Str)
                        .collect(),
                ),
            )
            .set("exit", 1u64)
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let b = build(&sys, &Args::default(), "2026-11-07T03:42:00Z");
        let st = b
            .text
            .split("==== status of the target disks")
            .nth(1)
            .unwrap()
            .split("\n==== ")
            .next()
            .unwrap();
        assert!(!st.contains("has no target"), "{st}");
        assert!(b.text.contains("for the redacted layout, add --map vda=vdb)"), "{}", b.text);
        assert!(!b.text.contains("ALICE-SER-77"), "{}", b.text);
    }

    /// Alice's computer: the sample's disk and a data disk, vdx, each with its
    /// names, serial and WWID; `abc` is a label too short to be replaced
    /// wherever it stands, and `disk` a serial that is a word of the dump's.
    fn alices_layout() -> String {
        let (disk, rest) = load::layout::sample::bios_mbr()
            .replace("\"deb13\"", "\"alice-pc\"")
            .replacen("\"label\": null", "\"label\": \"abc\"", 1)
            .replace(
                "0003\", \"label\": null",
                "0003\", \"label\": \"alices-files\"",
            )
            .replacen(
                "\"model\": null, \"serial\": null, \"wwid\": null",
                "\"model\": \"QEMU HARDDISK\", \"serial\": \"ALICE-SER-77\", \"wwid\": \"naa.5000c500a1b2c3d4\"",
                1,
            )
            .split_once("    \"md_arrays\"")
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap();
        let disk = disk.trim_end().strip_suffix("],").unwrap().to_string();
        let mut data = load::layout::sample::bios_mbr();
        let (a, b) = (data.find("\"content\": {\"type\": \"ext4\"").unwrap(), data.find("}},").unwrap() + 1);
        data = data[a..b]
            .replace("0b0e2c6e-1111-4222-8333-444455556666", "0b0e2c6e-1111-4222-8333-444455557777")
            .replace("9a6c1c0e-aaaa", "9a6c1c0e-bbbb")
            .replacen("\"label\": null", "\"label\": \"bobs-photos\"", 1);
        format!(
            r#"{disk}, {{"name": "vdx", "kind": "disk", "size_bytes": 4294967296, "logical_sector_size": 512,
              "model": "QEMU HARDDISK", "serial": "disk", "wwid": "naa.5000c500a1b2c3d5",
              "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4d"}},
              "partitions": [{{"name": "vdx1", "number": 1, "start_lba": 2048, "sectors": 8386560, "type": "0x83", "bootable": false, {data}}}],
              "content": null, "boot_code": null}}],
    "md_arrays"{rest}"#
        )
        .replace(
            "\"resolves_to\": \"vda2\"}",
            r#""resolves_to": "vda2"},
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455557777", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vdx1"}"#,
        )
    }

    /// Every name and identifier in the layout V.
    fn identifiers(v: &Value, out: &mut Vec<String>) {
        const KEYS: [&str; 7] = ["hostname", "serial", "wwid", "label", "uuid", "hash_seed", "disk_signature"];
        match v {
            Value::Arr(a) => a.iter().for_each(|x| identifiers(x, out)),
            Value::Obj(kv) => {
                for (k, x) in kv {
                    match x {
                        Value::Str(s) if KEYS.contains(&k.as_str()) => out.push(s.clone()),
                        _ => identifiers(x, out),
                    }
                }
            }
            _ => {}
        }
    }

    /// Load's answers for real disks, vdb and vdy, are in the report as they
    /// are (the run's exit status, the stages done), and the names and
    /// identifiers that load knows the disks by aren't: matched by WWID or
    /// serial, named with --map while a disk holds what was restored, one of
    /// each, and after a restore that stopped once it had formatted.
    #[test]
    fn the_real_exit_and_status_without_the_names() {
        let layout = alices_layout();
        let v = crate::json::parse(&layout).unwrap();
        let mut ids = Vec::new();
        identifiers(&v, &mut ids);
        assert!(ids.len() > 14 && ids.iter().any(|i| i == "bobs-photos"), "{ids:?}");
        let both = ["--map", "vda=vdb", "--map", "vdx=vdy"];
        // What it is, the run's arguments, whether the disks here are Alice's
        // own by what they say of themselves, whether vdb and vdy were
        // partitioned, and formatted too.
        for (what, args, own, partitioned, formatted) in [
            ("no --map", &[][..], true, false, false),
            ("holds the partitions", &both, false, true, false),
            ("one --map", &both[..2], true, false, false),
            ("stopped after format", &both, false, true, true),
        ] {
            let t = Tree::new("report-bug-real-disks");
            t.debian13();
            t.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            for p in [
                "wipefs", "dd", "sfdisk", "udevadm", "mke2fs", "tune2fs", "mkswap", "mkfs.btrfs",
                "btrfs", "mkdir", "mount", "umount", "chroot", "cp", "sh", "bash", "grub-install",
                "update-grub",
            ] {
                t.file(&format!("/usr/sbin/{p}"), "");
            }
            t.bko_holt();
            let table = |id: u32, parts: &[(u32, u32)]| {
                let mut b = vec![0u8; 512];
                b[440..444].copy_from_slice(&id.to_le_bytes());
                for (i, (start, n)) in parts.iter().enumerate() {
                    crate::parttable::build::mbr_entry(&mut b, i, 0, 0x83, *start, *n);
                }
                b
            };
            let vda = table(0x1f2e_3d4c, &[(2048, 1_953_792), (1_955_840, 3_905_536), (5_861_376, 27_693_056)]);
            let vdx = table(0x1f2e_3d4d, &[(2048, 8_386_560)]);
            for (n, no, size, image, serial, wwid) in [
                ("vdb", "253:16", 33_554_432, vda, "ALICE-SER-77", "naa.5000c500a1b2c3d4"),
                ("vdy", "253:32", 8_388_608, vdx, "disk", "naa.5000c500a1b2c3d5"),
            ] {
                t.disk(n, no, if partitioned { &image } else { &[] }, 512)
                    .file(&format!("/sys/block/{n}/size"), format!("{size}\n"));
                if own {
                    t.file(&format!("/sys/block/{n}/device/model"), "QEMU HARDDISK\n")
                        .file(&format!("/sys/block/{n}/device/serial"), format!("{serial}\n"))
                        .file(&format!("/sys/block/{n}/device/wwid"), format!("{wwid}\n"));
                }
            }
            if formatted {
                let made = |dev: &str, mut img: Vec<u8>, at: usize, uuid: &str| {
                    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
                    for i in 0..16 {
                        img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
                    }
                    t.file(dev, img);
                };
                let ext = || crate::probe::ext::sample::image(0, 0, 0, "");
                made("/dev/vdb1", ext(), 1024 + 104, "0b0e2c6e-1111-4222-8333-444455556666");
                made("/dev/vdb2", crate::probe::misc::sample::swap(16, ""), 1036, "5e5e5e5e-0000-4000-8000-000000000002");
                made("/dev/vdb3", crate::probe::btrfs::sample::image("", 0), 0x10020, "b7b7b7b7-0000-4000-8000-000000000003");
                made("/dev/vdy1", ext(), 1024 + 104, "0b0e2c6e-1111-4222-8333-444455557777");
            }
            t.file("/srv/l/layout.json", &layout);
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let run_args = [&s(&["/srv/l/layout.json"])[..], &s(args)].concat();
            let Ok(Parsed::Run(mut o)) = load::parse_args(&run_args) else {
                unreachable!()
            };
            if partitioned {
                // The partition stage's own record of each disk, of this session.
                let l = load::layout::Layout::from_json(v.clone()).unwrap();
                let records = load::target::prepare(&l, &o, &sys).mapping.records;
                assert_eq!(records.len(), 2, "{what}");
                for (path, text) in &records {
                    t.file(path, text.as_str());
                }
            }
            let (code, out, err) = load::run(&o, &layout, &sys);
            assert_eq!(code, 0, "{what}: {out}{err}");
            o.only = Some(load::Stage::Status);
            let (code, status, err) = load::run(&o, &layout, &sys);
            assert_eq!(code, 0, "{what}: {status}{err}");
            let exit = u8::from(formatted);
            let last = load_run_record(&run_args, exit, "", "/srv/l", None);
            t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());

            let b = build(&sys, &Args::default(), "2026-12-28T12:00:00Z");
            let part = |title: &str| {
                let (_, x) = b.text.split_once(title).unwrap_or_else(|| panic!("{what}: no {title}"));
                x.split("\n==== ").next().unwrap().to_string()
            };
            let plan = part("==== plan for that run");
            assert!(plan.contains("-- exit 0\n"), "{what}: {plan}");
            assert_eq!(plan.contains("(the run itself ended with exit 1;"), formatted, "{what}: {plan}");
            assert!(!plan.contains("(warning") && !plan.contains("# Problems"), "{what}: {plan}");
            assert!(!b.notes.iter().any(|n| n.contains("say so")), "{what}: {:?}", b.notes);
            let said = part("==== status of the target disks (--only status)\n");
            assert!(said.starts_with("exit 0\n"), "{what}: {said}");
            assert_eq!(said.trim_end(), format!("exit 0\n{status}").trim_end(), "{what}");
            if formatted {
                for stage in ["partition", "format"] {
                    let row = said.lines().find(|l| l.starts_with(stage)).unwrap();
                    assert_eq!(row.split_whitespace().nth(1), Some("done"), "{what}: {said}");
                }
            }
            // `disk` is the report's own word too: as a serial it isn't there.
            let low = b.text.to_ascii_lowercase();
            for id in &ids {
                let id = id.to_ascii_lowercase();
                if id == "disk" {
                    assert!(!low.contains("serial disk") && !low.contains("\"serial\": \"disk\""), "{what}");
                    continue;
                }
                let bare = id.replace('-', "");
                let whole = |x: &str| {
                    low.match_indices(x).any(|(i, _)| {
                        let edge = |c: Option<&u8>| !c.is_some_and(u8::is_ascii_alphanumeric);
                        edge(i.checked_sub(1).map(|j| &low.as_bytes()[j])) && edge(low.as_bytes().get(i + x.len()))
                    })
                };
                assert!(!whole(&id) && !whole(&bare), "{what}: {id} in:\n{}", b.text);
            }
        }
    }

    /// The status of disks that load can't match names them in a sentence: a
    /// name that is replaced elsewhere only as a value (a serial that is a word
    /// of the dump's, a short one) isn't shown there either.
    #[test]
    fn a_refused_status_shows_no_name_either() {
        let t = Tree::new("report-bug-refused-status");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.file("/srv/l/layout.json", alices_layout().replace("\"serial\": \"disk\"", "\"serial\": \"label\""));
        let last = load_run_record(&s(&["/srv/l/layout.json"]), 4, "", "/srv/l", None);
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let b = build(&sys, &Args::default(), "2026-12-28T12:00:00Z");
        let (_, said) = b.text.split_once("==== status of the target disks").unwrap();
        let said = said.split("\n==== ").next().unwrap();
        assert!(said.contains("exit 4\n") && said.contains("source disk vdx (4 GiB, QEMU HARDDISK, serial serial"), "{said}");
        assert!(!b.text.contains("serial label") && !b.text.contains("ALICE"), "{}", b.text);
    }

    /// Home directories under /var/home (ostree) and /usr/home (FreeBSD
    /// 13): the names in them are learned from the error output and the
    /// run's cwd, though the dump has them nowhere (`RustAudit1` HD4-01).
    #[test]
    fn homes_under_var_and_usr_in_free_text() {
        let t = Tree::new("report-bug-var-home");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file(
            "/usr/home/carol/layout.json",
            load::layout::sample::bios_mbr(),
        );
        let last = Obj::new()
            .set("cwd", "/usr/home/carol")
            .set(
                "args",
                Value::Arr(
                    s(&["layout.json", "--map", "vda=vdb"])
                        .into_iter()
                        .map(Value::Str)
                        .collect(),
                ),
            )
            .set("exit", 1u64)
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        let errs = t.root().join("backup-errors.txt");
        std::fs::write(
            &errs,
            "error: lstat /var/home/bob/.cache/x: permission denied\n",
        )
        .unwrap();
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        let a = Args {
            stderr: vec![errs.display().to_string()],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-11-07T03:42:00Z");
        let txt = &b.text;
        for gone in ["/var/home/bob", "/usr/home/carol", "bob/", "carol/"] {
            assert!(!txt.contains(gone), "{gone} in:\n{txt}");
        }
        assert!(
            txt.contains("error: lstat /var/home/user")
                && txt.contains("/.cache/x: permission denied"),
            "{txt}"
        );
        assert!(txt.contains("in: /usr/home/user"), "{txt}");
    }

    /// slackware15's dump (holt/tests/corpus) with a password= in its
    /// lilo.conf's global items and another in its image's.
    fn lilo_password_layout() -> String {
        let l = include_str!("../tests/corpus/slackware15/src.json");
        let l = l
            .replacen(
                "\"disk=/dev/vda\",",
                "\"password=s3cret\", \"disk=/dev/vda\",",
                1,
            )
            .replacen(
                "\"label=Linux\",",
                "\"label=Linux\", \"password=my img pass\",",
                1,
            );
        assert!(l.contains("s3cret") && l.contains("my img pass"));
        l
    }

    /// A repository URL's password reaches no report, --no-redact or not:
    /// in a record written before load redacted its own (its args), and in
    /// the archiver's words in a form that isn't the repository learned
    /// whole (no `rest:`), as the error output and a --stderr file hold
    /// them (ext-audit 006).
    #[test]
    fn url_passwords_reach_no_report() {
        let t = Tree::new("report-bug-url-password");
        t.debian13();
        let repo = "rest:https://zelda:s3cret@nas.example.org:8000/zelda";
        let said = "error: https://zelda:s3cret@nas.example.org:8000/zelda/config: 401 Unauthorized\n";
        let last = Obj::new()
            .set("cwd", "/root")
            .set(
                "args",
                Value::Arr(s(&["layout.json", "--repo", repo]).into_iter().map(Value::Str).collect()),
            )
            .set("exit", 1u64)
            .set("stderr", said)
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        t.file("/root/err.txt", said);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        for no_redact in [false, true] {
            let b = build(
                &sys,
                &Args {
                    no_redact,
                    stderr: vec![t.root().join("root/err.txt").display().to_string()],
                    ..Args::default()
                },
                "2026-12-14T12:00:00Z",
            );
            assert!(!b.text.contains("s3cret"), "--no-redact {no_redact}:\n{}", b.text);
            assert!(!b.terminal.contains("s3cret"), "{}", b.terminal);
            if no_redact {
                assert!(b.text.contains("https://zelda:REDACTED@nas.example.org:8000/zelda/config"), "{}", b.text);
            } else {
                // The login name and the server, which only this text names.
                assert!(
                    !b.text.contains("zelda") && !b.text.contains("nas.example.org"),
                    "{}",
                    b.text
                );
            }
        }
    }

    /// r2bugreport-3 (audit 2026-12-14): the secrets of fstab's mount
    /// options reach no redacted report: CIFS's pass= and password2=, Ceph's
    /// secret=, and the whole of a password= value that has a quote or a
    /// backslash in it.  A network mount's line (cifs, ceph, ...) keeps its
    /// type, source and mount point, its options field `<mount-options>`;
    /// another mount's options lose only the values of pass=, secret= and
    /// the like, each to its `,`.  The same in mountinfo, and in an attached
    /// file's fstab and mountinfo lines, --no-redact or not.
    #[test]
    fn r2bugreport_3_mount_option_secrets_reach_no_report() {
        let t = Tree::new("report-bug-mount-secrets");
        t.debian13();
        let fstab = "//nas/s0 /mnt/a cifs username=alice,password=PlainControl0,uid=1000 0 0\n\
                 //nas/s1 /mnt/b cifs username=alice,pass=SecretOfPass1,uid=1000 0 0\n\
                 //nas/s2 /mnt/c cifs username=alice,password2=SecretOfPassTwo2,uid=1000 0 0\n\
                 10.0.0.5:6789:/ /mnt/d ceph name=admin,secret=AQBsecretOfCeph3==,noatime 0 0\n\
                 //nas/s4 /mnt/e cifs username=alice,password=Ab'TailAfterQuote4,uid=1000 0 0\n\
                 //nas/s5 /mnt/f cifs username=alice,password=Cd\\TailAfterBackslash5,uid=1000 0 0\n\
                 /srv/enc /mnt/g fuse.gocryptfs pass=Ef'TailInFuse6,secret=GhFuse7\\x,,y,allow_other 0 0\n\
                 #//nas/s8 /mnt/h cifs pass2=CommentedOut8 0 0\n";
        let mountinfo = "40 1 0:50 / /mnt/a rw,relatime - cifs //nas/s0 rw,vers=3.1.1,username=alice,password=MountinfoPw9,uid=1000\n\
                 41 1 0:51 / /mnt/d rw,relatime shared:9 - ceph 10.0.0.5:6789:/ rw,name=admin,secret=MountinfoCeph10==\n";
        t.file("/proc/self/mountinfo", mountinfo)
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file("/etc/fstab", fstab)
            .file("/root/fstab.txt", format!("{fstab}{mountinfo}"));
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let secrets = [
            "PlainControl0",
            "SecretOfPass1",
            "SecretOfPassTwo2",
            "AQBsecretOfCeph3",
            "TailAfterQuote4",
            "TailAfterBackslash5",
            "TailInFuse6",
            "GhFuse7",
            "CommentedOut8",
            "MountinfoPw9",
            "MountinfoCeph10",
        ];
        for no_redact in [false, true] {
            let a = Args {
                no_redact,
                attach: vec![t.root().join("root/fstab.txt").display().to_string()],
                ..Args::default()
            };
            let b = build(&sys, &a, "2026-12-14T12:00:00Z");
            // The control: fstab's lines are in the report, a network mount's
            // type, source and mount point kept, its options left out.  The
            // source's server is a pseudonym in a redacted one.
            assert_eq!(b.text.contains("//nas/"), no_redact, "{}", b.text);
            assert_eq!(b.text.contains("10.0.0.5"), no_redact, "{}", b.text);
            let server = |s: &str| {
                if no_redact {
                    s.to_string()
                } else {
                    s.replace("//nas/", "//host1/")
                        .replace("10.0.0.5", "address1")
                }
            };
            for (spec, file, ty) in [
                ("//nas/s0", "/mnt/a", "cifs"),
                ("10.0.0.5:6789:/", "/mnt/d", "ceph"),
            ] {
                let spec = server(spec);
                let entry = format!(
                    "\"spec\": \"{spec}\",\n        \"file\": \"{file}\",\n        \"type\": \"{ty}\",\n        \"options\": \"<mount-options>\""
                );
                assert!(
                    b.text.contains(&entry),
                    "--no-redact {no_redact}: {entry}\n{}",
                    b.text
                );
            }
            // fstab's six network lines (the commented-out one isn't an
            // entry) and mountinfo's two, whose super_options go too.
            assert_eq!(
                b.text
                    .matches("\"super_options\": \"<mount-options>\"")
                    .count(),
                2,
                "--no-redact {no_redact}:\n{}",
                b.text
            );
            assert_eq!(
                b.text.matches("\"options\": \"<mount-options>\"").count(),
                8,
                "--no-redact {no_redact}:\n{}",
                b.text
            );
            // Another mount's options: only the values go, each to its `,`.
            assert!(
                b.text
                    .contains("\"options\": \"pass=<password>,secret=<password>,allow_other\""),
                "--no-redact {no_redact}:\n{}",
                b.text
            );
            // The attached file's lines, as text.
            for line in [
                "//nas/s0 /mnt/a cifs <mount-options> 0 0\n",
                "10.0.0.5:6789:/ /mnt/d ceph <mount-options> 0 0\n",
                "#//nas/s8 /mnt/h cifs <mount-options> 0 0\n",
                "40 1 0:50 / /mnt/a <mount-options> - cifs //nas/s0 <mount-options>\n",
                "41 1 0:51 / /mnt/d <mount-options> shared:9 - ceph 10.0.0.5:6789:/ <mount-options>\n",
                "/srv/enc /mnt/g fuse.gocryptfs pass=<password>,secret=<password>,allow_other 0 0\n",
            ] {
                let line = server(line);
                assert!(
                    b.text.contains(&line),
                    "--no-redact {no_redact}: {line}\n{}",
                    b.text
                );
            }
            let leaked: Vec<&str> = secrets
                .into_iter()
                .filter(|x| b.text.contains(x) || b.terminal.contains(x))
                .collect();
            let lines: Vec<&str> = b
                .text
                .lines()
                .filter(|l| leaked.iter().any(|x| l.contains(x)))
                .collect();
            assert!(
                leaked.is_empty(),
                "--no-redact {no_redact}: in the report: {leaked:?}\n{}",
                lines.join("\n")
            );
        }
    }

    /// An e-mail address, an IP address and a server that no field of the
    /// dump names go from every part of the report: mdadm.conf's MAILADDR,
    /// load's log, --stderr's text (restic's lock message) and --attach's.
    /// The repository's server goes without its `rest:` too, as restic's
    /// errors name it.  Nothing is said to be left; --no-redact says
    /// nothing of it either.
    #[test]
    fn addresses_and_servers_reach_no_report() {
        let t = Tree::new("report-bug-addresses");
        t.debian13();
        let said = "Fatal: Head \"http://tower:8000/config\": dial tcp 203.0.113.9:8000: refused\n\
                    dial tcp: lookup tower on 198.51.100.7:53: no such host\n\
                    repository is already locked by PID 4711 on oldbox by ganon (UID 1000, GID 1000)\n";
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file("/etc/mdadm/mdadm.conf", "MAILADDR zelda@example.org\n")
            .file("/root/err.txt", said)
            .file(
                "/root/notes.txt",
                "To: link@example.net\nssh ganon@198.51.100.7\n",
            );
        let last = Obj::new()
            .set(
                "args",
                Value::Arr(
                    s(&["l.json", "--repo", "rest:http://tower:8000/"])
                        .into_iter()
                        .map(Value::Str)
                        .collect(),
                ),
            )
            .set("exit", 1u64)
            .set(
                "stderr",
                "rustic: http://tower:8000/keys: 401, ask zelda@example.org\n",
            )
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let names = [
            "zelda",
            "example.org",
            "example.net",
            "link@",
            "tower",
            "oldbox",
            "ganon",
            "203.0.113.9",
            "198.51.100.7",
        ];
        for no_redact in [false, true] {
            let path = |f: &str| vec![t.root().join(f).display().to_string()];
            let b = build(
                &sys,
                &Args {
                    no_redact,
                    stderr: path("root/err.txt"),
                    attach: path("root/notes.txt"),
                    ..Args::default()
                },
                "2026-12-22T12:00:00Z",
            );
            let left: Vec<_> = names.iter().filter(|n| b.text.contains(**n)).collect();
            assert_eq!(
                left.len(),
                if no_redact { names.len() } else { 0 },
                "{left:?} in:\n{}",
                b.text
            );
            assert!(!b.terminal.contains("Still in the file"), "{}", b.terminal);
            assert_eq!(
                b.terminal.contains("zelda@example.org -> address"),
                !no_redact,
                "{}",
                b.terminal
            );
        }
    }

    /// A password with an '@' in it (a URL's, a mount option's, LILO's) is
    /// no address or login name to name on the terminal; nor is what
    /// stands in its place.
    #[test]
    fn passwords_are_no_names() {
        let d = crate::json::parse(
            r#"{"os": {"id": "debian"}, "boot": {"lilo": {"options": ["password=my ab@cd.example"]}},
                "storage": {"fstab": [{"spec": "//nas/a", "file": "/mnt/a", "type": "cifs", "options": "username=u,password=ef@gh.example"}]}}"#,
        )
        .unwrap();
        let mut c = Collector::new();
        c.learn(&d);
        for repo in [
            "rest:https://zelda:s3cret@nas.example.org/x",
            "sftp://ganon:pwpw@tower:/r",
            "rest:https://zelda:pa ss@nas.example.org/r",
        ] {
            learn_flag(&mut c, "--repo", repo);
        }
        c.learn_text(
            "get https://zelda:t0ken@github.com/x\n{\"password\": \"ij\\\"kl@mn.example\"}\n",
        );
        let r = c.seal();
        let shown: Vec<&str> = r
            .entries
            .iter()
            .filter(|e| !matches!(e.kind, crate::redact::Kind::Secret))
            .map(|e| e.original.as_str())
            .collect();
        for name in ["zelda", "ganon", "tower", "nas.example.org"] {
            assert!(shown.contains(&name), "{name}: {shown:?}");
        }
        for part in [
            "ab@", "cd.ex", "ef@", "gh.ex", "s3cret", "pwpw", "ss@", "t0ken", "kl@", "mn.ex",
            "REDACTED",
        ] {
            assert!(!shown.iter().any(|x| x.contains(part)), "{part}: {shown:?}");
        }
        // The terminal's list (`build`) has the repositories, no password.
        let shown = load::plan::text_repo_redacted(&r.summary(true)).into_owned();
        for part in ["s3cret", "pwpw", "pa ss"] {
            assert!(!shown.contains(part), "{part} in:\n{shown}");
        }
        assert!(
            shown.contains("rest:https://zelda:REDACTED@nas.example.org/r -> "),
            "{shown}"
        );
        assert_eq!(
            r.text("sftp://ganon:pwpw@tower:/r https://zelda:x@github.com/y")
                .matches("REDACTED")
                .count(),
            2
        );
    }

    /// Of a long log only what the report keeps is searched for addresses;
    /// a name its start alone says to be one is still replaced in the rest,
    /// as is the server of a --repo there.
    #[test]
    fn a_long_logs_start_still_says_names() {
        let t = Tree::new("report-bug-long-log");
        t.debian13();
        let start = "lstat /home/zelda/x: denied, client 203.0.113.9\nrustic-bko --repo rest:http://tower:8000/ check\n";
        let end = "user zelda is unknown to http://tower:8000/keys, client 198.51.100.7\n";
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file(
                "/root/long.txt",
                [start, &"line\n".repeat(LOG_LINES), end].concat(),
            );
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let a = Args {
            stderr: vec![t.root().join("root/long.txt").display().to_string()],
            ..Args::default()
        };
        let b = build(&sys, &a, "2026-12-22T12:00:00Z");
        assert!(b.text.contains("earlier lines left out") && b.text.contains("is unknown to"));
        for gone in ["zelda", "tower", "198.51.100.7"] {
            assert!(!b.text.contains(gone), "{gone} in:\n{}", b.text);
        }
        assert!(
            b.terminal.contains("198.51.100.7 -> ") && !b.terminal.contains("203.0.113.9"),
            "{}",
            b.terminal
        );
    }

    /// An address still in the finished text is named on the terminal, each
    /// once and no more than eight.
    #[test]
    fn what_is_left_is_named_on_the_terminal() {
        assert_eq!(
            left_line("host-1 address1 getty@tty1.service 2.8.6.2\n"),
            ""
        );
        let l = left_line("a zelda@example.org b\nzelda@example.org 203.0.113.9:22\n");
        assert!(
            l.starts_with("Still in the file: zelda@example.org, 203.0.113.9\n"),
            "{l}"
        );
        let many: String = (0..9).map(|i| format!("u{i}@example.org\n")).collect();
        let l = left_line(&many);
        assert!(
            l.contains("u7@example.org, ...\n") && !l.contains("u8@"),
            "{l}"
        );
    }

    /// `check_plan` refuses a dump whose redaction leaves an address: here
    /// in a field of os-release, which are kept as they are.
    #[test]
    fn an_address_left_in_a_dump_is_a_failure() {
        let mut d = crate::json::parse(&load::layout::sample::bios_mbr()).unwrap();
        let Value::Obj(kv) = &mut d else { panic!() };
        for (k, v) in kv.iter_mut() {
            if let (true, Value::Obj(os)) = (k == "os", v) {
                os.push((
                    "support".to_string(),
                    Value::Str("zelda@example.org".to_string()),
                ));
            }
        }
        let e = check_plan(&d.pretty()).unwrap_err();
        assert!(matches!(e.kind, CheckPlanFailure::LeftInDump), "{e}");
        assert!(e.to_string().contains("zelda@example.org"), "{e}");
    }

    /// A --stderr or --attach file over `STDERR_TAIL_MAX`: the line its cut
    /// split is left out (its rest, `lda:s3cret@nas/r`, has no `://`), a
    /// line the cut didn't split kept.
    #[test]
    fn a_long_file_s_split_line_is_left_out() {
        let t = Tree::new("report-bug-tail-lines");
        let max = usize::try_from(STDERR_TAIL_MAX).unwrap();
        let line = "error: rest:https://zelda:s3cret@nas/r\n";
        let k = line.find("lda:").unwrap();
        let rest = max - (line.len() - k);
        let body = [vec![b'x'; 10], line.as_bytes().to_vec(), vec![b'\n'; rest]].concat();
        t.file("/split", String::from_utf8(body).unwrap());
        let p = t.root().join("split").display().to_string();
        let b = read_tail_lines(&p).unwrap();
        assert!(b.len() == rest && b.iter().all(|&x| x == b'\n'));
        // The cut right after a newline: the line after it is whole.
        let body = [vec![b'x'; 9], b"\n".to_vec(), vec![b'y'; max - 1], b"\n".to_vec()].concat();
        t.file("/whole", String::from_utf8(body).unwrap());
        let b = read_tail_lines(&t.root().join("whole").display().to_string()).unwrap();
        assert_eq!(b.len(), max);
    }

    /// A LILO password reaches no report: not by the layout's boot.lilo
    /// options, the plan's copy of lilo.conf, nor a log that holds the
    /// copy (one an older bko-holt wrote), --no-redact or not
    /// (`RustAudit1` HD1-01).
    #[test]
    fn lilo_passwords_reach_no_report() {
        let t = Tree::new("report-bug-lilo-password");
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "41943040\n");
        t.file("/root/layout.json", lilo_password_layout());
        let last = Obj::new()
            .set("cwd", "/root")
            .set(
                "args",
                Value::Arr(
                    s(&["layout.json", "--map", "vda=vdb"])
                        .into_iter()
                        .map(Value::Str)
                        .collect(),
                ),
            )
            .set("exit", 1u64)
            .build();
        t.file(&format!("{RUN_DIR}/{LAST_RUN}"), last.pretty());
        let copy = "cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\npassword=\"s3cret\"\nimage=\"/boot/vmlinuz\"\n  password=\"my img pass\"\nEOF\n";
        t.file(&format!("{RUN_DIR}/log/load.log"), copy);
        t.file("/var/log/bko-holt/load.log", copy);
        let sys = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "uname -s -r -v -m",
                "Linux 7.0.0-30-generic #30 SMP x86_64\n",
            )),
            true,
        );
        for no_redact in [false, true] {
            let b = build(
                &sys,
                &Args {
                    no_redact,
                    ..Args::default()
                },
                "2026-11-07T03:42:00Z",
            );
            for gone in ["s3cret", "img pass"] {
                assert!(
                    !b.text.contains(gone),
                    "--no-redact {no_redact}: {gone} in:\n{}",
                    b.text
                );
                assert!(!b.terminal.contains(gone), "{}", b.terminal);
            }
            let plan = b
                .text
                .split("==== plan for that run")
                .nth(1)
                .unwrap()
                .split("\n==== ")
                .next()
                .unwrap();
            assert!(
                plan.contains("lilo.conf.bko-holt <<'EOF'\n")
                    && plan.contains("password=\"<password>\"\n"),
                "{plan}"
            );
            assert!(b.text.contains("\"password=<password>\""), "{}", b.text);
            let log = b
                .text
                .split("==== log: /var/log/bko-holt/load.log")
                .nth(1)
                .unwrap();
            assert!(log.starts_with("\ncat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\npassword=\"<password>\"\n"), "{log}");
        }
    }

    #[test]
    fn big_images_are_left_out() {
        let big = crate::bytes::base64(&vec![7u8; 6000]);
        let v = crate::json::parse(&format!(r#"{{"p": {{"esp_image": [{{"offset": 0, "b64": "{big}"}}], "boot_code": {{"code_b64": "QlRY"}}}}}}"#)).unwrap();
        let s = slim(&v);
        let c = s.at(&["p", "esp_image", "0", "b64_omitted"]).unwrap();
        assert_eq!(c.get("bytes").and_then(Value::as_u64), Some(6000));
        assert!(s.at(&["p", "esp_image", "0", "b64"]).is_none());
        assert_eq!(
            s.at(&["p", "boot_code", "code_b64"])
                .and_then(Value::as_str),
            Some("QlRY")
        );
        assert!(load::has_omitted(&s) && !load::has_omitted(&v));
    }

    #[test]
    fn value_diff_clips_a_long_string_by_chars() {
        // Byte 200 falls inside the é and inside the crab.
        let a = Value::from("a".repeat(199) + "é-alpha");
        let b = Value::from("b".repeat(198) + "🦀-beta");
        let want = format!(
            "/label: {:?} vs {:?}",
            "a".repeat(199) + "é",
            "b".repeat(198) + "🦀-"
        );
        assert_eq!(value_diff(&a, &b, "/label").as_deref(), Some(want.as_str()));
        assert_eq!(
            value_diff(&Value::from("é1"), &Value::from("é2"), "/x").as_deref(),
            Some(r#"/x: "é1" vs "é2""#)
        );
        assert_eq!(value_diff(&a, &a, "/label"), None);
    }
}
