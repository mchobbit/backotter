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
        Err(e) => {
            eprintln!("bko-holt report-bug: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let sys = match &a.sysroot {
        Some(d) if !std::path::Path::new(d).is_dir() => {
            eprintln!("bko-holt report-bug: --sysroot {d}: not a directory");
            return ExitCode::from(2);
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
    } else if link_to_file(&path) {
        // What `write_report` would refuse is refused before the report is
        // built, as far as a look at PATH tells; it looks again, and at the
        // descriptor it opened.
        eprintln!("bko-holt report-bug: {path}: {}", link_refusal());
        return ExitCode::from(1);
    } else if has_other_names(&path) {
        eprintln!(
            "bko-holt report-bug: {path}: {}",
            crate::snapcore::HARD_LINKED
        );
        return ExitCode::from(1);
    }
    let report = build(&sys, &a, &now);
    // 0600, and under sudo the invoking user's: they can attach it, no one
    // else can read it (a --no-redact one holds what redaction would hide).
    if let Err(e) = write_report(&path, &report.text, new_only) {
        eprintln!("bko-holt report-bug: {path}: {e}");
        return ExitCode::from(1);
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

/// ARGS with FLAG, a `--json`, in them: the help when they ask for it too, else
/// a refusal, as a document as well (holt-json.md, "Commands and flags"), as
/// the report is text for people.
fn answer_json_flag(args: &[String], flag: &str) -> ExitCode {
    use load::jsonout::{ErrorCode, asks_for_help, error_doc, write_stdout};
    if asks_for_help(args, VALUE_FLAGS) {
        return print_help();
    }
    let line = format!(
        "bko-holt report-bug: {flag}: the report is text for people; run it without --json"
    );
    write_stdout(&error_doc(2, ErrorCode::JsonNotHere, &line));
    eprintln!("{line}");
    ExitCode::from(2)
}

/// The report's name when none is given, made at NOW (`2026-11-07T03:42:00Z`):
/// `bko-report-20261107-034200.txt`.
fn dated_name(now: &str) -> String {
    let digits = now.replace(['-', ':'], "").replace('T', "-");
    format!("bko-report-{}.txt", digits.trim_end_matches('Z'))
}

/// PATH is a regular file with other hard links.
fn has_other_names(path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).is_ok_and(|file| file.is_file() && file.nlink() > 1)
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
    use crate::redact::Kind;
    use crate::testutil::Tree;
    use std::path::Path;
    use std::process::{Command, Stdio};

    // ---- what the tests share ------------------------------------------------

    const NOW: &str = "2026-11-07T03:42:00Z";

    fn s(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    /// A rescue system, here Debian 13, with nothing mounted and no disk.
    fn rescue(tag: &str) -> Tree {
        let t = Tree::new(tag);
        t.debian13();
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t
    }

    /// `rescue` with a blank 16 GiB disk, vdb.
    fn rescue_with_vdb(tag: &str) -> Tree {
        let t = rescue(tag);
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t
    }

    /// The system of the tree T, whose uname answers.
    fn system(t: &Tree) -> Sys {
        let uname = "Linux 7.0.0-30-generic #30 SMP x86_64\n";
        let runner = FakeRunner::default().with("uname -s -r -v -m", uname);
        Sys::new(t.root(), Box::new(runner), true)
    }

    fn report(t: &Tree, a: &Args) -> Bundle {
        build(&system(t), a, NOW)
    }

    /// What a record of a failed run of ARGS in CWD has at least.
    fn failed_run(cwd: &str, args: &[&str]) -> Obj {
        Obj::new()
            .set("cwd", cwd)
            .set("args", s(args))
            .set("exit", 1u64)
    }

    /// LAST as T's last load run.
    fn record(t: &Tree, last: impl Into<Value>) {
        record_text(t, &last.into().pretty());
    }

    fn record_text(t: &Tree, text: &str) {
        t.file(&format!("{RUN_DIR}/last-load.json"), text);
    }

    /// The path, here, of T's file ABS.
    fn here(t: &Tree, abs: &str) -> String {
        t.p(abs).display().to_string()
    }

    /// TEXT as T's file ABS, and its path here.
    fn given(t: &Tree, abs: &str, text: impl AsRef<[u8]>) -> String {
        t.file(abs, text);
        here(t, abs)
    }

    /// The report TEXT's section whose title starts with TITLE: the title's
    /// line, then the body.
    fn section<'a>(text: &'a str, title: &str) -> &'a str {
        let found = text
            .split("\n==== ")
            .skip(1)
            .find(|part| part.starts_with(title));
        found.unwrap_or_else(|| panic!("no {title:?} in:\n{text}"))
    }

    /// `section`'s body.
    fn body<'a>(text: &'a str, title: &str) -> &'a str {
        section(text, title).split_once('\n').unwrap().1
    }

    /// The titles of the report TEXT's sections.
    fn titles(text: &str) -> Vec<&str> {
        let parts = text.split("\n==== ").skip(1);
        parts.map(|part| part.lines().next().unwrap()).collect()
    }

    #[track_caller]
    fn assert_has(text: &str, all: &[&str]) {
        for x in all {
            assert!(text.contains(x), "no {x:?} in:\n{text}");
        }
    }

    #[track_caller]
    fn assert_gone(text: &str, all: &[&str]) {
        for x in all {
            assert!(!text.contains(x), "{x:?} in:\n{text}");
        }
    }

    // ---- the arguments, and the command itself -------------------------------

    #[test]
    fn arguments() {
        for help in ["-h", "--help"] {
            assert_eq!(parse_args(&s(&["--no-redact", help, "x"])).unwrap(), None);
        }
        assert_eq!(parse_args(&[]).unwrap(), Some(Args::default()));
        let a = parse_args(&s(&[
            "-o",
            "r.txt",
            "--stderr",
            "e1",
            "--stderr",
            "e2",
            "--attach",
            "ev",
            "--attach",
            "plan.json",
            "--strip-file",
            "k/strip",
            "--strip-file",
            "k/more",
            "--no-redact",
            "--sysroot",
            "/t",
            "--",
            "l.json",
            "--map",
            "vda=sdb",
            "--help",
            "--",
        ]));
        let want = Args {
            output: Some("r.txt".into()),
            stderr: s(&["e1", "e2"]),
            attach: s(&["ev", "plan.json"]),
            strip_files: s(&["k/strip", "k/more"]),
            no_redact: true,
            load_args: Some(s(&["l.json", "--map", "vda=sdb", "--help", "--"])),
            sysroot: Some("/t".into()),
        };
        assert_eq!(a, Ok(Some(want)));
        // The last --output counts; a value may look like a flag.
        let a = parse_args(&s(&["-o", "a", "--output", "--no-redact"]));
        let a = a.unwrap().unwrap();
        assert_eq!(a.output.as_deref(), Some("--no-redact"));
        assert!(!a.no_redact && a.load_args.is_none());
        // `--` alone: a run without arguments, not the recorded one.
        let a = parse_args(&s(&["--"])).unwrap().unwrap();
        assert_eq!(a.load_args, Some(vec![]));
        assert_eq!(
            parse_args(&s(&["l.json"])),
            Err("unknown argument \"l.json\" (load's arguments go after --)".into())
        );
    }

    #[test]
    fn value_flags_table() {
        // Every flag in the table takes a value; parse_args's own debug_assert
        // holds the other way.
        for flag in VALUE_FLAGS {
            let e = parse_args(&s(&[flag])).unwrap_err();
            assert_eq!(e, format!("{flag} needs a value"));
        }
    }

    #[test]
    fn issues_and_the_help() {
        assert_eq!(ISSUES, "https://github.com/mchobbit/backotter/issues");
        assert_has(USAGE, &[&format!("an issue at {ISSUES} :")]);
        assert!(!USAGE.contains("/new/choose"));
        assert!(USAGE.starts_with("Usage: bko-holt report-bug [--output FILE] [--stderr FILE]..."));
        assert!(
            USAGE.ends_with(
                "\nExit status: 0 written, 1 it couldn't be written, 2 bad arguments.\n"
            )
        );
        for flag in [
            "--output FILE   ",
            "--stderr FILE   ",
            "--attach FILE   ",
            "--strip-file FILE\n",
            "--no-redact     ",
            "-- LOAD-ARGUMENTS\n",
            "-h, --help      ",
        ] {
            assert_has(USAGE, &[&format!("\n  {flag}")]);
        }
    }

    /// Set for `the_program`: the arguments of `main`, one a line.
    const PROGRAM_ARGS: &str = "BKO_TEST_REPORT_BUG_ARGS";
    /// Printed before `main` runs, after the test harness's own words.
    const PROGRAM_STARTS: &str = "---- report-bug starts ----\n";

    /// Not a test of its own: with `PROGRAM_ARGS` it is `bko-holt report-bug`,
    /// for `run_program`, which starts this test binary again.
    #[test]
    fn the_program() {
        let Ok(args) = std::env::var(PROGRAM_ARGS) else {
            return;
        };
        print!("{PROGRAM_STARTS}");
        let args: Vec<String> = args.lines().map(str::to_string).collect();
        let code = format!("{:?}", main(&args));
        let status = (0..=2).find(|&n| code == format!("{:?}", ExitCode::from(n)));
        std::process::exit(status.map_or(99, i32::from));
    }

    /// `bko-holt report-bug ARGS`, to be run in DIR at `NOW`, a dry run or not.
    fn program(dir: &Path, args: &[&str], dry: bool) -> Command {
        let (_, tests) = module_path!().split_once("::").unwrap();
        let mut program = Command::new(std::env::current_exe().unwrap());
        program
            .args(["--exact", &format!("{tests}::the_program")])
            .args(["--nocapture", "--test-threads=1"])
            .env(PROGRAM_ARGS, args.join("\n"))
            .env("SOURCE_DATE_EPOCH", "1794022920")
            .env_remove(load::jsonout::NO_COMMIT_VAR)
            .env_remove("SUDO_UID")
            .current_dir(dir);
        if dry {
            program.env(load::jsonout::NO_COMMIT_VAR, "1");
        }
        program
    }

    /// The exit status, standard output and error output of a `program`.
    fn run_program(mut program: Command) -> (Option<i32>, String, String) {
        let run = program.output().unwrap();
        let out = String::from_utf8(run.stdout).unwrap();
        let err = String::from_utf8(run.stderr).unwrap();
        let (_, out) = out
            .split_once(PROGRAM_STARTS)
            .unwrap_or_else(|| panic!("{out}{err}"));
        (run.status.code(), out.to_string(), err)
    }

    /// The help is for standard output; bad arguments, and `--json` for a
    /// report that is text, exit 2.
    #[test]
    fn the_programs_refusals_and_help() {
        let t = Tree::new("report-bug-main-args");
        let run = |args: &[&str]| run_program(program(t.root(), args, false));
        for args in [&["--help"][..], &["--json", "-h"]] {
            assert_eq!(
                run(args),
                (Some(0), USAGE.into(), String::new()),
                "{args:?}"
            );
        }
        assert_eq!(
            run(&["--stderr"]),
            (
                Some(2),
                String::new(),
                format!("bko-holt report-bug: --stderr needs a value\n\n{USAGE}\n")
            )
        );
        for no_folder in ["/nowhere/at/all", "/dev/null"] {
            let why = format!("bko-holt report-bug: --sysroot {no_folder}: not a directory\n");
            assert_eq!(
                run(&["--sysroot", no_folder]),
                (Some(2), String::new(), why)
            );
        }
        let (code, out, err) = run(&["--no-redact", "--json=1"]);
        let line =
            "bko-holt report-bug: --json=1: the report is text for people; run it without --json";
        assert_eq!((code, err), (Some(2), format!("{line}\n")));
        let doc = crate::json::parse(&out).unwrap();
        assert_eq!(doc.get_str("format"), Some("bko-holt-error"));
        assert_eq!(doc.get_u64("exit"), Some(2));
        assert_eq!(doc.get_str("code"), Some("json_not_here"));
        assert_eq!(doc.get_str("text"), Some(line));
        assert_eq!(std::fs::read_dir(t.root()).unwrap().count(), 0);
    }

    /// The report in the file asked for, or in one with the date in its name,
    /// and what the terminal is told.  A `--json` after `--` is load's.
    #[test]
    fn the_program_writes_the_report() {
        let t = rescue("report-bug-main");
        t.file("/proc/sys/kernel/hostname", "alice-pc\n")
            .dir("/out");
        let (root, out_dir) = (here(&t, ""), t.p("/out"));
        let args = [
            "--sysroot",
            &root,
            "--stderr",
            "/nowhere/e",
            "--",
            "l.json",
            "--json",
        ];
        let (code, out, err) = run_program(program(&out_dir, &args, false));
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            err,
            "bko-holt report-bug: uname -srvm failed; the kernel isn't in the report\n\
             bko-holt report-bug: l.json: can't read it; its plan isn't in the report\n\
             bko-holt report-bug: --stderr /nowhere/e: No such file or directory (os error 2)\n"
        );
        let file = out_dir.join("bko-report-20261107-034200.txt");
        let text = std::fs::read_to_string(&file).unwrap();
        assert_has(
            &text,
            &[
                " at 2026-11-07T03:42:00Z\n",
                "command: bko-holt load l.json --json\n",
            ],
        );
        assert_gone(&text, &["alice-pc"]);
        assert!(out.starts_with("Redacted (each replaced by"), "{out}");
        assert_has(&out, &["alice-pc -> host-1"]);
        let file = std::fs::canonicalize(&file).unwrap();
        let end = format!(
            "\n\nWrote {} ({} KiB).\nRead it, then attach it to a new issue at {ISSUES}\n",
            file.display(),
            text.len().div_ceil(1024)
        );
        assert!(out.ends_with(&end), "{out}");
        // --output, over a file that is there, or one named like a flag; a dry
        // run makes a new file too.  A layout's relative path is from the
        // directory it runs in, not from the --sysroot.
        std::fs::write(out_dir.join("l.json"), load::layout::sample::bios_mbr()).unwrap();
        std::fs::write(out_dir.join("r.txt"), "old").unwrap();
        for (name, dry) in [("r.txt", false), ("--json", false), ("dry.txt", true)] {
            let args = [
                "--no-redact",
                "--sysroot",
                &root,
                "-o",
                name,
                "--",
                "l.json",
            ];
            let (code, out, _) = run_program(program(&out_dir, &args, dry));
            assert_eq!(code, Some(0));
            assert!(
                out.starts_with("Not redacted (--no-redact): don't post this file publicly.\n")
            );
            let text = std::fs::read_to_string(out_dir.join(name)).unwrap();
            assert!(text.starts_with("BackOtter bug report, "), "{name}");
            assert_has(
                &text,
                &["alice-pc", "\n==== layout: l.json (the dump that "],
            );
        }
    }

    /// Where the report can't go: exit 1, and 2 for a dry run's file that is
    /// there already; nothing is written.  A file that is refused is refused
    /// before anything is gathered: what --strip-file would read is still there.
    #[test]
    fn the_program_refuses_the_file() {
        use std::io::{Read, Write};
        let t = rescue("report-bug-main-file");
        let root = here(&t, "");
        let file = given(&t, "/out/keep.txt", "keep");
        t.symlink("/out/link.txt", &file);
        std::fs::hard_link(&file, t.p("/out/other.txt")).unwrap();
        t.symlink("/out/dangling", "nowhere/at/all");
        for (name, dry, status, why) in [
            (
                "link.txt",
                false,
                1,
                "link.txt: a symbolic link to a regular file: not written through (give the file itself, or a new name)",
            ),
            (
                "keep.txt",
                false,
                1,
                "keep.txt: a regular file with more than one name (hard links): not written, as another name could be anyone's (give a new name)",
            ),
            (
                "no/dir",
                false,
                1,
                "no/dir: No such file or directory (os error 2)",
            ),
            (
                "keep.txt",
                true,
                2,
                "keep.txt: BKO_HOLT_NO_COMMIT is set (a dry run), so only a new file is written, and this one is there already",
            ),
            (
                "dangling",
                true,
                2,
                "dangling: BKO_HOLT_NO_COMMIT is set (a dry run), so only a new file is written, and this one is there already",
            ),
        ] {
            let args = [
                "--sysroot",
                &root,
                "--strip-file",
                "/dev/stdin",
                "--output",
                name,
            ];
            let mut program = program(&t.p("/out"), &args, dry);
            // The pipe is the program's standard input and this test's too.
            let (mut strings, mut to_strings) = std::io::pipe().unwrap();
            to_strings.write_all(b"ganon\n").unwrap();
            drop(to_strings);
            program.stdin(strings.try_clone().unwrap());
            let (code, out, err) = run_program(program);
            assert_eq!((code, out.as_str()), (Some(status), ""), "{name}: {err}");
            assert_eq!(err, format!("bko-holt report-bug: {why}\n"));
            let mut left = String::new();
            strings.read_to_string(&mut left).unwrap();
            // Only opening it says that a folder isn't there.
            let gathered = name == "no/dir";
            assert_eq!(left, if gathered { "" } else { "ganon\n" }, "{name}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
        assert_eq!(std::fs::read_dir(t.p("/out")).unwrap().count(), 4);
    }

    // ---- the files written ---------------------------------------------------

    #[test]
    fn report_owner_only_for_sudo_and_new_files() {
        let owner = |uid, gid| report_owner(true, 0, uid, gid);
        assert_eq!(owner(Some("1000"), Some("1001")), Some((1000, Some(1001))));
        assert_eq!(owner(Some(" 1000\n"), Some(" 7 ")), Some((1000, Some(7))));
        // A user of an older system, whose numbers start at 500.
        assert_eq!(owner(Some("500"), Some("500")), Some((500, Some(500))));
        assert_eq!(owner(Some("1000"), None), Some((1000, None)));
        assert_eq!(owner(Some("1000"), Some("x")), Some((1000, None)));
        // Not under sudo, root's own sudo, no uid.
        assert_eq!(owner(None, Some("1000")), None);
        assert_eq!(owner(Some("0"), Some("0")), None);
        assert_eq!(owner(Some("alice"), None), None);
        // Not root; a file already there.
        assert_eq!(report_owner(true, 1000, Some("1000"), Some("1000")), None);
        assert_eq!(report_owner(false, 0, Some("1000"), Some("1000")), None);
    }

    fn mode(path: impl AsRef<Path>) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(path: impl AsRef<Path>, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The file of load's record: the text and no more, its owner's alone.
    #[test]
    fn write_private_file_leaves_nothing_of_the_old() {
        let t = Tree::new("bugreport-private");
        let path = here(&t, "last-load.json");
        for text in ["the first run's, a long one\n", "the next\n"] {
            write_private_file(&path, text).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            assert_eq!(mode(&path), 0o600);
            // As another program may have made it.
            set_mode(&path, 0o644);
        }
    }

    #[test]
    fn write_report_is_private() {
        let t = Tree::new("bugreport-write");
        let read = |path: &str| std::fs::read_to_string(path).unwrap();
        let new = here(&t, "new.txt");
        write_report(&new, "one\n\n", false).unwrap();
        assert_eq!((read(&new).as_str(), mode(&new)), ("one\n\n", 0o600));
        // A regular file already there: rewritten and made 0600.
        let old = given(&t, "old.txt", "a much longer old text");
        set_mode(&old, 0o644);
        write_report(&old, "two", false).unwrap();
        assert_eq!((read(&old).as_str(), mode(&old)), ("two", 0o600));
        // Not a regular file, or a link to one: written to, its mode and the
        // link left alone.
        let before = mode("/dev/null");
        write_report("/dev/null", "three", false).unwrap();
        t.symlink("null", "/dev/null");
        write_report(&here(&t, "null"), "three", false).unwrap();
        assert_eq!(mode("/dev/null"), before);
        assert!(t.p("null").is_symlink());
        // No folder for it, a link to nothing, and a folder.
        t.symlink("dangling", "nowhere");
        for path in ["no/dir", "dangling"] {
            let e = write_report(&here(&t, path), "four", false).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{path}");
        }
        assert!(!t.p("nowhere").exists());
        assert!(write_report(&here(&t, ""), "four", false).is_err());
        // A dry run's (BKO_HOLT_NO_COMMIT): a new file only, not a device.
        let dry = here(&t, "dry.txt");
        write_report(&dry, "five", true).unwrap();
        assert_eq!((read(&dry).as_str(), mode(&dry)), ("five", 0o600));
        for path in [&dry, "/dev/null"] {
            let e = write_report(path, "six", true).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{path}");
        }
        assert_eq!(read(&dry), "five");
    }

    /// Refused, the file untouched and its mode kept: a link to a regular file
    /// (HD4-03), and a regular file with another name (the user's decision,
    /// 2026-12-06).
    #[test]
    fn write_report_refuses_files_with_other_names() {
        let t = Tree::new("bugreport-refused");
        let keep = given(&t, "keep.txt", "keep");
        set_mode(&keep, 0o644);
        t.symlink("link.txt", "keep.txt");
        let refused = |path: &str| {
            let e = write_report(&here(&t, path), "report", false).unwrap_err();
            assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
            assert_eq!(mode(&keep), 0o644);
            e.to_string()
        };
        let link = "a symbolic link to a regular file: not written through (give the file itself, or a new name)";
        assert_eq!(refused("link.txt"), link);
        assert_eq!(link_refusal().to_string(), link);
        std::fs::hard_link(&keep, t.p("other-name.txt")).unwrap();
        assert_eq!(refused("keep.txt"), crate::snapcore::HARD_LINKED);

        t.symlink("null", "/dev/null")
            .symlink("dangling", "nowhere")
            .symlink("folder", ".");
        let links = ["link.txt", "keep.txt", "null", "dangling", "folder", "none"];
        let to_file = links.map(|name| link_to_file(&here(&t, name)));
        assert_eq!(to_file, [true, false, false, false, false, false]);
    }

    /// A descriptor of our own (/dev/fd/N, as /dev/stdout is fd 1): on a pipe,
    /// written to.  On the BSDs and illumos opening it copies the descriptor,
    /// whose (dev, ino) is the pipe's, not the /dev node's, which mustn't
    /// refuse it.  On a regular file, refused (on Linux a link to it; elsewhere
    /// the opened file isn't the name's own).
    #[test]
    fn write_report_to_a_descriptor() {
        use std::os::fd::AsRawFd;
        let t = Tree::new("bugreport-descriptor");
        // The pipe is cat's stdin, close-on-exec, so that it doesn't leak into
        // the other tests' children; cat's output is what came through it.
        let mut cat = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pipe = cat.stdin.take().unwrap();
        let fd = format!("/dev/fd/{}", pipe.as_raw_fd());
        let tried = Path::new(&fd).exists();
        if tried {
            write_report(&fd, "through the pipe", false).unwrap();
        }
        drop(pipe);
        let got = cat.wait_with_output().unwrap();
        assert!(got.status.success());
        if !tried {
            eprintln!("write_report_to_a_descriptor: no {fd}, descriptors not tried");
            return;
        }
        assert_eq!(got.stdout, b"through the pipe");
        let keep = given(&t, "keep.txt", "keep");
        let held = std::fs::File::open(&keep).unwrap();
        let fd = format!("/dev/fd/{}", held.as_raw_fd());
        assert!(write_report(&fd, "not this", false).is_err());
        assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
    }

    // ---- the files read ------------------------------------------------------

    /// A --stderr or --attach file over `STDERR_TAIL_MAX`: the line its cut
    /// split is left out (its rest, `lda:s3cret@nas/r`, has no `://`), a
    /// line the cut didn't split kept.
    #[test]
    fn a_long_file_s_split_line_is_left_out() {
        let t = Tree::new("report-bug-tail-lines");
        let max = usize::try_from(STDERR_TAIL_MAX).unwrap();
        assert_eq!(max, 16 * 1024 * 1024);
        let path = here(&t, "f");
        // What is read of a file of LEN bytes: START, then LAST, up to a newline.
        let tail_of = |start: &str, last: u8, len: usize| {
            let mut all = start.as_bytes().to_vec();
            all.resize(len - 1, last);
            all.push(b'\n');
            t.file("f", all);
            read_tail_lines(&path).unwrap()
        };
        let start = "0123456789error: rest:https://zelda:s3cret@nas/r\n";
        let cut = start.find("lda:").unwrap();
        let end = tail_of(start, b'\n', cut + max);
        assert_eq!(end.len(), max - "lda:s3cret@nas/r\n".len());
        assert!(end.iter().all(|&b| b == b'\n'));
        // The cut right after a newline: the line after it is whole.
        assert_eq!(tail_of("123456789\n", b'y', 10 + max).len(), max);
        // One byte into it: it goes, and it is all there is.
        assert_eq!(tail_of("123456789\n", b'y', 11 + max).len(), 0);
        // A line longer than what is read: none of it.
        assert_eq!(tail_of("", b'y', max + 1).len(), 0);
        // Nor of one that is still being written.
        t.file("f", vec![b'y'; max + 1]);
        assert_eq!(read_tail_lines(&path).unwrap(), b"");
        // No cut, up to the last byte.
        assert_eq!(tail_of("123\n", b'y', max).len(), max);
        let e = read_tail_lines(&here(&t, "none")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn the_last_lines_and_how_many_are_left_out() {
        assert_eq!(LOG_LINES, 3000);
        assert_eq!(tail("a\nb\n\nc", 4), "a\nb\n\nc");
        assert_eq!(tail("a\r\nb\n", 2), "a\r\nb\n");
        for (text, left_out) in [("b\nc\nd\n", 1), ("a\nb\nc\nd", 2)] {
            assert_eq!(
                tail(text, 2),
                format!("[... {left_out} earlier lines left out ...]\nc\nd\n")
            );
        }
        assert_eq!(tail("", 0), "");
    }

    #[test]
    fn stderr_tail_cuts_at_a_character() {
        assert_eq!(tail_bytes(&"é".repeat(40), 11), "é".repeat(5));
        assert_eq!(tail_bytes("abc", 10), "abc");
        assert_eq!(tail_bytes("abc", 3), "abc");
        assert_eq!(tail_bytes("abc", 2), "bc");
    }

    /// (`the_program_writes_the_report` reads one by a relative path.)
    #[test]
    fn layouts_are_read_under_the_systems_root() {
        let t = Tree::new("report-bug-read-any");
        t.file("/srv/l.json", b"{\xff}");
        let sys = system(&t);
        assert_eq!(read_any(&sys, "/srv/l.json").unwrap(), "{\u{fffd}}");
        assert!(read_any(&sys, "/srv/none.json").is_err());
    }

    // ---- the run's record ----------------------------------------------------

    #[test]
    fn the_last_run_is_the_one_given_or_the_recorded_one() {
        let t = Tree::new("report-bug-last-run");
        let sys = system(&t);
        let last = || last_run(&sys, &Args::default());
        assert!(last().is_none());
        for unusable in ["{", "[]", "{\"exit\": 1}", "{\"args\": \"l.json\"}"] {
            record_text(&t, unusable);
            assert!(last().is_none(), "{unusable}");
        }
        let all = r#"{"args": ["l.json", 7, "--commit"], "cwd": "/srv", "exit": 3, "stderr": "no\n", "time": "then", "archiver_threads_env": 2}"#;
        record_text(&t, all);
        let run = last().unwrap();
        assert_eq!(run.source, format!("{RUN_DIR}/last-load.json"));
        assert_eq!(run.args, s(&["l.json", "--commit"]));
        assert_eq!(run.cwd.as_deref(), Some("/srv"));
        assert_eq!((run.exit, run.env_cap), (Some(3), Some(2)));
        assert_eq!(run.stderr.as_deref(), Some("no\n"));
        assert_eq!(run.time.as_deref(), Some("then"));
        // The caps that BKO_ARCHIVER_THREADS can name.
        for (cap, taken) in [
            ("0", None),
            ("1", Some(1)),
            ("1024", Some(1024)),
            ("1025", None),
            // 2 in its low 32 bits.
            ("4294967298", None),
        ] {
            let one = format!("{{\"args\": [], \"archiver_threads_env\": {cap}}}");
            record_text(&t, &one);
            assert_eq!(last().unwrap().env_cap, taken, "{cap}");
        }
        // A run that went well, one of its arguments empty.
        record_text(&t, r#"{"args": ["--repo", ""], "exit": 0}"#);
        let run = last().unwrap();
        assert_eq!((run.args, run.exit), (s(&["--repo", ""]), Some(0)));
        // The given one, though it has no arguments.
        for given in [&["given.json"][..], &[]] {
            let a = Args {
                load_args: Some(s(given)),
                ..Args::default()
            };
            let run = last_run(&sys, &a).unwrap();
            assert_eq!(
                (run.source.as_str(), run.args),
                ("given after --", s(given))
            );
            assert!(run.cwd.is_none() && run.exit.is_none() && run.stderr.is_none());
            assert!(run.time.is_none() && run.env_cap.is_none());
        }
    }

    /// Every member of a record, in its order.
    #[test]
    fn a_load_runs_record() {
        let v = load_run_record(&s(&["l.json", "--commit"]), 4, "no\n", "/root", Some(2));
        let time = v.get_str("time").unwrap();
        assert!(time.len() == NOW.len() && time.ends_with('Z'), "{time}");
        let want = format!(
            r#"{{"format":"bko-holt-last-load","time":"{time}","version":"{}","cwd":"/root","args":["l.json","--commit"],"exit":4,"stderr":"no\n","archiver_threads_env":2}}"#,
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(v.compact(), want);
        let v = load_run_record(&[], 0, &"x".repeat(65_537), "", None);
        assert_eq!(v.get_str("stderr").unwrap().len(), 65_536);
        assert!(v.get("archiver_threads_env").is_none());
    }

    /// A text-mode run's record holds no URL's password: not in its args, not
    /// in its error output, even where the 64 KiB cut falls inside the URL
    /// (ext-audit 006).
    #[test]
    fn a_load_run_record_redacts_url_passwords() {
        let repo = "rest:https://zelda:s3cret@nas.example.org:8000/zelda";
        let hidden = "rest:https://zelda:REDACTED@nas.example.org:8000/zelda";
        let key = ["root=https://zelda:", "@nas.example.org/key"];
        let args = |repo: &str, password: &str| {
            let key = key.join(password);
            s(&["l.json", "--repo", repo, "--commit", "--key-file", &key])
        };
        let shown = args(hidden, "REDACTED");
        let args = args(repo, "s3cret");
        let said = |repo: &str| {
            format!(
                "bko-holt load: restore: rustic-bko failed (exit status: 1):\n    error: {repo} said 401\n"
            )
        };
        let v = load_run_record(&args, 1, &said(repo), "/root", None);
        assert_eq!(v.get("args"), Some(&Value::from(shown)));
        assert_eq!(v.get_str("stderr"), Some(said(hidden).as_str()));
        // The cut 64 KiB before the end falls inside the URL's user name, then
        // inside its password.
        for cut in ["lda:s3cret@", "3cret@", "ret@"] {
            let after = &repo[repo.find(cut).unwrap()..];
            let long = format!("x\nerror: {repo}\n{}", "y".repeat(65_535 - after.len()));
            assert!(
                tail_bytes(&long, 65_536).starts_with(cut),
                "the case is the cut's"
            );
            let v = load_run_record(&args, 1, &long, "/root", None);
            let err = v.get_str("stderr").unwrap();
            assert!(
                !err.contains("ret@") && err.len() == 65_536,
                "{}",
                &err[..80]
            );
        }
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
            assert_eq!(
                v.str_at(&["args", "2"]),
                Some("rest:https://zelda:REDACTED@nas/r")
            );
            assert_eq!(text.matches("zelda:REDACTED@nas").count(), 3, "{text}");
        }
    }

    // ---- the versions, and what is left out of a dump ------------------------

    /// Each archiver installed, failing or not there; no rescue image, no
    /// os-release, no uname.
    #[test]
    fn versions_of_what_is_here() {
        let t = Tree::new("report-bug-versions");
        let runner = || {
            FakeRunner::default()
                .with("/usr/bin/restic-bko version", "restic 0.18.1+backotter.2\n")
                .with("/usr/local/bin/rustic-bko --version", " rustic 0.11.4\n")
        };
        let said = |runner: FakeRunner| versions(&Sys::new(t.root(), Box::new(runner), true));
        let no_image = "image         none: not running from a BackOtter rescue image (no .disk/backotter.json)\n";
        let holt = format!("bko-holt      {}\n", env!("CARGO_PKG_VERSION"));
        if crate::other::Family::current().is_none() {
            let (text, notes) = said(runner());
            assert_eq!(
                text,
                format!(
                    "{holt}restic-bko    not installed here\nrustic-bko    not installed here\n{no_image}\
                     os            no os-release\nkernel        ?\n"
                )
            );
            assert_eq!(
                notes,
                ["uname -srvm failed; the kernel isn't in the report"]
            );
        }
        t.file("/usr/bin/restic-bko", "")
            .file("/usr/local/bin/rustic-bko", "")
            .file("/etc/os-release", "PRETTY_NAME=\"Hyrule 1\"\nID=hyrule\n");
        let (text, notes) = said(runner().with("uname -s -r -v -m", "Linux 7.0.0 #1 x86_64\n"));
        assert_eq!(
            text,
            format!(
                "{holt}restic-bko    restic 0.18.1+backotter.2 (/usr/bin/restic-bko)\n\
                 rustic-bko    rustic 0.11.4 (/usr/local/bin/rustic-bko)\n{no_image}\
                 os            Hyrule 1 (hyrule ?)\nkernel        Linux 7.0.0 #1 x86_64\n"
            )
        );
        assert!(notes.is_empty(), "{notes:?}");
        let (text, _) = said(FakeRunner::default());
        assert_has(
            &text,
            &[
                "\nrestic-bko    /usr/bin/restic-bko version failed\n",
                "\nrustic-bko    /usr/local/bin/rustic-bko --version failed\n",
            ],
        );
    }

    /// `EasyOS` and Puppy by their own files, before the os-release of the
    /// system they are made of.
    #[test]
    fn versions_know_easyos_and_puppy() {
        if crate::other::Family::current().is_some() {
            return;
        }
        for (specs, id) in [
            (
                "DISTRO_NAME='Easy X'\nDISTRO_NAME_NORMAL='EasyOS'\nDISTRO_VERSION=7.5.3\n",
                "(easyos 7.5.3)",
            ),
            (
                "DISTRO_NAME='TrixiePup64'\nDISTRO_VERSION='2606'\n",
                "(puppy 2606)",
            ),
        ] {
            let t = rescue("report-bug-puppy");
            t.file("/etc/DISTRO_SPECS", specs)
                .file("/etc/rc.d/PUPSTATE", "PUPMODE=12\n");
            let (text, _) = versions(&system(&t));
            let os = text.lines().find(|l| l.starts_with("os ")).unwrap();
            assert!(os.ends_with(id), "{os}");
        }
    }

    /// The rescue image's marker where each platform's image has it (the
    /// Linux image's medium is mounted on /cdrom), the first there is.
    #[test]
    fn linux_image_marker_on_cdrom() {
        let t = rescue("report-bug-cdrom");
        let image = || {
            let (text, _) = versions(&system(&t));
            let line = text.lines().find_map(|l| l.strip_prefix("image         "));
            line.unwrap().to_string()
        };
        t.file(
            "/cdrom/.disk/backotter.json",
            r#"{"format": "backotter-image", "schema": 1, "image_id": "6f1c2c1e", "built": "2026-10-29T17:12:39Z", "platform": "linux", "base": {"os": "ubuntu"}, "kernel": "7.0.0-43", "zfs": {"version": "2.4.0", "features": ["a", "b"]}}"#,
        );
        assert_eq!(
            image(),
            r#"{"image_id":"6f1c2c1e","built":"2026-10-29T17:12:39Z","platform":"linux","base":{"os":"ubuntu"},"kernel":"7.0.0-43","zfs":"2.4.0"} (/cdrom/.disk/backotter.json)"#
        );
        t.file("/boot/.disk/backotter.json", r#"{"platform": "haiku"}"#);
        assert_eq!(
            image(),
            r#"{"image_id":null,"built":null,"platform":"haiku","base":null,"kernel":null,"zfs":null} (/boot/.disk/backotter.json)"#
        );
        t.file("/.disk/backotter.json", "{");
        assert_eq!(image(), "/.disk/backotter.json isn't JSON");
    }

    #[test]
    fn big_images_are_left_out() {
        // 3072 bytes are 4096 characters of base64, the most that stay.
        let image = |len: usize| crate::bytes::base64(&vec![7u8; len]);
        let v = Obj::new()
            .set(
                "esp",
                vec![Obj::new().set("offset", 0u64).set("b64", image(3075))],
            )
            .set("small", Obj::new().set("code_b64", image(3072)))
            .set("text", image(3075))
            .build();
        let crc = format!("{:08x}", crate::bytes::crc32(&[7u8; 3075]));
        let left_out = Obj::new().set("bytes", 3075u64).set("crc32", crc);
        let want = Obj::new()
            .set(
                "esp",
                vec![Obj::new().set("offset", 0u64).set("b64_omitted", left_out)],
            )
            .set("small", Obj::new().set("code_b64", image(3072)))
            .set("text", image(3075))
            .build();
        assert_eq!(slim(&v).compact(), want.compact());
        assert!(load::has_omitted(&want) && !load::has_omitted(&v));
        // No base64: nothing in it.
        let v = Obj::new().set("x_b64", "?".repeat(4097)).build();
        assert_eq!(
            slim(&v).compact(),
            r#"{"x_b64_omitted":{"bytes":0,"crc32":"00000000"}}"#
        );
    }

    // ---- what the arguments and texts teach the Collector --------------------

    #[test]
    fn plan_args_are_a_text_runs() {
        let sha = "b".repeat(64);
        for args in [
            &["l", "--through", "format", "--commit", "--map", "a=b"][..],
            &[
                "l",
                "--json",
                "--expect-plan",
                &sha,
                "--map",
                "a=b",
                "--only",
            ],
            &[
                "--commit", "l", "--json=1", "--only", "status", "--map", "a=b",
            ],
        ] {
            assert_eq!(plan_args(&s(args)), s(&["l", "--map", "a=b"]), "{args:?}");
        }
        // A value is kept whatever it reads, and a flag without one.
        let kept = s(&[
            "l",
            "--snapshot",
            "--json",
            "--key-file",
            "--commit",
            "--repo",
            "--only",
        ]);
        assert_eq!(plan_args(&kept), kept);
        let kept = s(&["l", "--fit", "--commit", "--no-such", "-x", "--repo"]);
        assert_eq!(plan_args(&kept), kept);
        assert_eq!(plan_args(&s(&["--no-such", "--commit"])), s(&["--no-such"]));
    }

    #[test]
    fn strip_files_lines() {
        assert_eq!(STRIP_FILE_MAX, 1024 * 1024);
        assert_eq!(
            strip_lines("a b\r\n\n \t\n c \n# no comment\nd\r"),
            s(&["a b", " c ", "# no comment", "d"])
        );
    }

    /// The Redactor of what LEARN teaches.
    fn learned(learn: impl FnOnce(&mut Collector)) -> Redactor {
        let mut c = Collector::new();
        learn(&mut c);
        c.seal()
    }

    /// The names R replaces, each with its kind.
    fn names(r: &Redactor) -> Vec<(Kind, &str)> {
        r.entries
            .iter()
            .map(|e| (e.kind, e.original.as_str()))
            .collect()
    }

    #[test]
    fn a_flags_value_is_learned_as_what_it_is() {
        let path = "/k/hyrule";
        for (flag, kind) in [
            ("--repo", Some(Kind::Secret)),
            ("--repository", Some(Kind::Secret)),
            ("--password-file", Some(Kind::Secret)),
            ("--repo-file", Some(Kind::Secret)),
            (crate::repofile::ENV, Some(Kind::Secret)),
            ("--key-file", Some(Kind::KeyFile)),
            ("--wipe-secret", Some(Kind::KeyFile)),
            ("--ssh-key", Some(Kind::KeyFile)),
            ("OPENDAL_KEY", Some(Kind::KeyFile)),
            ("OPENDAL_KNOWN_HOSTS_STRATEGY", None),
            ("--map", None),
        ] {
            let r = learned(|c| learn_flag(c, flag, path));
            let want: Vec<_> = kind.map(|kind| (kind, path)).into_iter().collect();
            assert_eq!(names(&r), want, "{flag}");
            // The value missing, or hidden already.
            for none in ["--password-file", "REDACTED"] {
                assert!(learned(|c| learn_flag(c, flag, none)).is_empty(), "{flag}");
            }
        }
        // One dash is a file's name.
        let r = learned(|c| learn_flag(c, "--repo", "-/srv/x"));
        assert_eq!(names(&r), [(Kind::Secret, "-/srv/x")]);
        // --key-file NAME=FILE: the file's, up to the first `=`.
        let r = learned(|c| learn_flag(c, "--key-file", "crypt=/k/a=b"));
        assert_eq!(names(&r), [(Kind::KeyFile, "/k/a=b")]);
        let r = learned(|c| learn_flag(c, "--ssh-key", "/k/a=b"));
        assert_eq!(names(&r), [(Kind::KeyFile, "/k/a=b")]);
    }

    /// The server and login name of an sftp repository, from the variables
    /// opendal takes them in.
    #[test]
    fn opendals_variables_say_the_server_and_the_login() {
        let endpoint = |value: &str| learned(|c| learn_flag(c, "OPENDAL_ENDPOINT", value));
        assert_eq!(
            names(&endpoint("ssh://[fd00::77]:2222")),
            [(Kind::Address, "fd00::77")]
        );
        let server = [(Kind::Hostname, "nas.hyrule.org"), (Kind::Hostname, "nas")];
        for value in [
            "ssh://nas.hyrule.org:22",
            "nas.hyrule.org:22",
            "nas.hyrule.org",
        ] {
            assert_eq!(names(&endpoint(value)), server, "{value}");
        }
        let r = learned(|c| learn_flag(c, "OPENDAL_USER", "ganon"));
        assert_eq!(names(&r), [(Kind::User, "ganon")]);
    }

    /// A folder of `SFTP_ROOT_MIN` characters is replaced anywhere, a shorter
    /// one only where it is `OPENDAL_ROOT`'s value.
    #[test]
    fn an_sftp_folder_by_its_length() {
        assert_eq!(SFTP_ROOT_MIN, 8);
        let r = learned(|c| learn_flag(c, "OPENDAL_ROOT", "/navis12"));
        assert_eq!(r.text("in /navis12 now"), "in REDACTED1 now");
        let r = learned(|c| learn_flag(c, "OPENDAL_ROOT", "/navi's"));
        assert_eq!(
            r.text(r#"/navi's OPENDAL_ROOT='/navi'\''s' x ["OPENDAL_ROOT","/navi's"] ["OPENDAL_ROOT", "/navi's"]"#),
            r#"/navi's OPENDAL_ROOT=REDACTED1 x ["OPENDAL_ROOT","REDACTED1"] ["OPENDAL_ROOT", "REDACTED1"]"#
        );
        let r = learned(|c| learn_flag(c, "OPENDAL_ROOT", "/a\"b"));
        assert_eq!(
            r.text(r#"["OPENDAL_ROOT","/a\"b"]"#),
            r#"["OPENDAL_ROOT","REDACTED1"]"#
        );
    }

    /// A repository, and each part of it that an archiver names alone.
    #[test]
    fn a_repository_is_learned_in_all_its_forms() {
        let r = learned(|c| {
            learn_flag(
                c,
                "--repo",
                "rest:https://zelda:s3cret@tower.lan:8000/castle/",
            );
        });
        assert_eq!(
            names(&r),
            [
                (Kind::Hostname, "tower.lan"),
                (
                    Kind::Secret,
                    "rest:https://zelda:REDACTED@tower.lan:8000/castle/"
                ),
                (Kind::User, "zelda"),
                (Kind::Secret, "https://zelda:REDACTED@tower.lan:8000/castle"),
                (Kind::Secret, "https://tower.lan:8000/castle"),
            ]
        );
        assert_eq!(
            r.text("GET https://tower.lan:8000/castle/keys: 401"),
            "GET REDACTED3/keys: 401"
        );
        let r = learned(|c| learn_flag(c, "--repo", "sftp://zelda@tower.lan:22/castle"));
        let found = names(&r);
        for part in [
            (Kind::Secret, "sftp://zelda@tower.lan:22/castle"),
            (Kind::Hostname, "tower.lan"),
            (Kind::Hostname, "tower"),
            (Kind::User, "zelda"),
        ] {
            assert!(found.contains(&part), "no {part:?} in {found:?}");
        }
        assert_eq!(
            r.text("OPENDAL_ROOT=/castle /castle"),
            "OPENDAL_ROOT=REDACTED2 /castle"
        );
        let r = learned(|c| learn_flag(c, "--repo", "sftp://zelda@tower.lan/srv/castle"));
        assert!(names(&r).contains(&(Kind::Secret, "/srv/castle")));
    }

    /// The flags and variables in a text's command lines, however they are
    /// quoted; not help's placeholders.
    #[test]
    fn flags_in_free_text() {
        let key = [(Kind::KeyFile, "/k/epona")];
        let secret = [(Kind::Secret, "/k/epona")];
        for (text, want) in [
            ("load --ssh-key /k/epona --json", &key[..]),
            ("('--ssh-key /k/epona')", &[]),
            ("'--ssh-key '/k/epona', x", &key),
            ("\"--wipe-secret \"/k/epona\\nmore\"", &key),
            ("--key-file crypt=/k/epona;", &key),
            ("--key-file FILE=/k/epona", &key),
            ("--password-file `/k/epona`)", &secret),
            ("OPENDAL_KEY=/k/epona rustic-bko", &key),
            ("\"OPENDAL_KEY='/k/epona',", &key),
            ("sh -c 'BKO_REPO_FILE=/k/epona rustic-bko'", &secret),
            ("--repo /EPONA", &[(Kind::Secret, "/EPONA")]),
            ("OPENDAL_ENDPOINT=epona:22", &[(Kind::Hostname, "epona")]),
            ("OPENDAL_USER=epona", &[(Kind::User, "epona")]),
            ("--repo MY-REPO_2.X", &[]),
            ("--key-file /k=FILE", &[]),
            (
                "OPENDAL_ENDPOINT=HOST OPENDAL_USER=USER BKO_REPO_FILE=FILE",
                &[],
            ),
            ("--ssh-key FILE", &[]),
            ("--key-file NAME=FILE", &[]),
            ("--key-file crypt=KEY-FILE_1.X", &[]),
            (
                "--ssh-key '' OPENDAL_KEY= OPENDAL_KEY=FILE OPENDAL_KEYS=/k/epona",
                &[],
            ),
            ("--ssh-keys /k/epona --ssh-key", &[]),
        ] {
            let r = learned(|c| {
                learn_kept(c, text);
            });
            assert_eq!(names(&r), want, "{text}");
        }
        let text = "OPENDAL_ENDPOINT=ssh://nas:22 OPENDAL_USER=ganon OPENDAL_ROOT=/srv/castle";
        let r = learned(|c| {
            learn_kept(c, text);
        });
        assert_eq!(
            r.text(text),
            "OPENDAL_ENDPOINT=ssh://host1:22 OPENDAL_USER=user1 OPENDAL_ROOT=REDACTED1"
        );
    }

    /// Of an attached file, a bko-holt document and each event but the
    /// progress ones are learned as a dump is; another JSON file is text.
    #[test]
    fn documents_and_events_in_an_attached_file() {
        let serials = |text: &str| {
            let r = learned(|c| learn_attachment(c, text));
            let names = names(&r).into_iter();
            names.map(|(_, name)| name.to_string()).collect::<Vec<_>>()
        };
        let (a, b) = ("SER-8877", "SER-9988");
        let one = format!("{{\"serial\": \"{a}\"}}");
        assert_eq!(serials(&one), s(&[]));
        assert_eq!(
            serials(&one.replace('{', "{\"format\": \"other\", ")),
            s(&[])
        );
        let doc = one.replace('{', "{\"format\": \"bko-holt-status\",\n");
        assert_eq!(serials(&doc), s(&[a]));
        let event = |name: &str, serial: &str| {
            format!("{{\"event\":\"{name}\",\"serial\":\"{serial}\"}}\n")
        };
        assert_eq!(serials(&event("cmd", a)), s(&[a]));
        // Each line by itself: a broken one, and another program's.
        let other = one.clone() + "\n{\"x\": [\"--ssh-key\", \"/k/one\"]}\n";
        let events = "{oops\n".to_string() + &event("cmd", a) + "log\n  " + &event("end", b);
        assert_eq!(serials(&(events + &other)), s(&[a, b]));
        let events = event("progress", a) + &event("end", b) + "log " + &event("end", a);
        assert_eq!(serials(&events), s(&[b]));
        // The flags in its lists, at any depth, their values in the next
        // place.
        let list = r#"{"event":"x","y":{"z":[7,["a","--ssh-key","/k/one"],"--ssh-key",7,"--wipe-secret"]},"env":[["OPENDAL_USER","ganon"]]}"#;
        assert_eq!(serials(list), s(&["/k/one", "ganon"]));
    }

    /// The `--no-redact` report's line names every kind that redaction
    /// replaces.
    #[test]
    fn what_is_not_redacted() {
        let line = not_redacted_line();
        for kind in Kind::ALL {
            assert_has(&line, &[kind.plural().split(" (").next().unwrap()]);
        }
        assert_eq!(
            line,
            "NOT redacted: it holds this machine's hostnames, machine-ids, UUIDs and GUIDs, serial numbers and WWIDs, labels, user names, key-file paths, MAC addresses, e-mail and IP addresses, other identifiers, repositories and password-file paths, as they are.\n"
        );
    }

    /// An address still in the finished text is named on the terminal, each
    /// once and no more than eight.
    #[test]
    fn what_is_left_is_named_on_the_terminal() {
        let none = "host-1 address1 getty@tty1.service 2.8.6.2\n";
        assert_eq!(left_line(none), "");
        let look = "\n  These look like e-mail or IP addresses: look at them before you post it.\n";
        assert_eq!(
            left_line("a zelda@example.org b\nzelda@example.org 203.0.113.9:22\n"),
            format!("Still in the file: zelda@example.org, 203.0.113.9{look}")
        );
        let users: Vec<String> = (0..9).map(|i| format!("u{i}@example.org")).collect();
        let eight = users[..8].join(", ");
        assert_eq!(
            left_line(&users[..8].join("\n")),
            format!("Still in the file: {eight}{look}")
        );
        assert_eq!(
            left_line(&users.join("\n")),
            format!("Still in the file: {eight}, ...{look}")
        );
    }

    /// --key-file's names, which a redacted layout has as pseudonyms; the rest
    /// stays.
    #[test]
    fn key_file_names_are_redacted_in_the_options() {
        let uuid = "a3a3a3a3-0000-4000-8000-000000000003";
        let args = [
            "l.json",
            "--key-file",
            &format!("luks-{uuid}=/k/{uuid}"),
            "--map",
            "vda=vdb",
        ];
        let Ok(Parsed::Run(o)) = load::parse_args(&s(&args)) else {
            panic!("load refuses {args:?}")
        };
        let r = learned(|c| c.learn_text(uuid));
        let mut want = o.clone();
        want.key_files = vec![(format!("luks-{}", r.text(uuid)), format!("/k/{uuid}"))];
        assert_ne!(want, o);
        assert_eq!(redacted_opts(&o, &r), want);
    }

    // ---- the whole report ----------------------------------------------------

    /// All of a report but the plan, the layouts and a real dump, which the
    /// tests below look into: each section, its title and its place, and the
    /// notes.  The users' pseudonyms have their numbers from the order in which
    /// the texts are learned.
    #[test]
    fn the_report_word_for_word() {
        // No os-release: the dump fails, and its section is short.
        let t = Tree::new("report-bug-whole");
        let run = failed_run(
            "/home/bea",
            &["/home/cyd/l.json", "--wipe-secret", "/k/ada"],
        )
        .set("exit", 3u64)
        .set("time", "2026-11-07T03:40:00Z")
        .set("stderr", "lstat /home/dot/x: no\n")
        .set("archiver_threads_env", 2u64);
        record(&t, run);
        t.file(&format!("{RUN_DIR}/log/load.log"), "/home/eve/x\n")
            .file("/var/log/bko-holt/load.log.9", "/home/gus/x")
            .file("/var/log/bko-holt/load.log.10", "/home/fay/x\n\n")
            .file("/system/var/log/bko-holt/c.log", "/home/hal/x\n");
        // The titles have the paths, here under the tree.
        let root = here(&t, "");
        let err = given(&t, "/ivy@example.org/err.txt", "/home/jon/x\n");
        let ev = given(&t, "/kim@example.org/ev.txt", "/home/lea/x\n");
        let none = here(&t, "/none");
        let strip = given(&t, "/strip", "Hyrule field\nab\nx\n");
        // One blank line each: as much as is read, and a byte more.
        let max = usize::try_from(STRIP_FILE_MAX).unwrap();
        let most = given(&t, "/most", " ".repeat(max));
        let more = given(&t, "/more", " ".repeat(max + 1));
        let a = Args {
            stderr: vec![none.clone(), err],
            attach: vec![ev, none.clone()],
            strip_files: vec![strip.clone(), none.clone(), most, more.clone()],
            ..Args::default()
        };
        let sys = system(&t);
        let why = crate::dump(&sys).unwrap_err();
        let b = build(&sys, &a, NOW);
        let version = env!("CARGO_PKG_VERSION");
        let (text, redaction) = b.text.split_once("\n==== redaction\n").unwrap();
        let want = format!(
            r#"BackOtter bug report, made by bko-holt report-bug {version} at 2026-11-07T03:42:00Z
Redacted: identifiers are replaced by pseudonyms (host-1, label2, bc000000-0000-4000-8000-000000000003),
the same one everywhere in this file; the last section says what was and wasn't.
Sections start with "==== "; a JSON section is one document, for `bko-holt load` to plan (boot-area and
ESP images over 4 KiB are left out, as KEY_omitted with their size and CRC-32, so it won't write them).

==== versions
{versions}
==== last bko-holt load run
from {RUN_DIR}/last-load.json, 2026-11-07T03:40:00Z
command: bko-holt load /home/user1/l.json --wipe-secret /k/keyfile1
in: /home/user2
environment: BKO_ARCHIVER_THREADS=2
exit status: 3
---- its error output
lstat /home/user3/x: no

==== dump of this system (bko-holt dump)
failed: {why}

==== log: {RUN_DIR}/log/load.log
/home/user4/x

==== log: /var/log/bko-holt/load.log.10
/home/user5/x


==== log: /var/log/bko-holt/load.log.9
/home/user6/x

==== log: /system/var/log/bko-holt/c.log
/home/user7/x

==== saved error output: {root}address1/err.txt
/home/user8/x

==== attached: {root}address2/ev.txt
/home/user9/x
"#,
            versions = versions(&sys).0,
        );
        assert_eq!(text, want);
        assert!(redaction.starts_with("Redacted (each replaced by the same pseudonym"));
        assert!(redaction.ends_with("may still hold a filesystem UUID\n\n==== end\n"));
        assert_has(
            redaction,
            &["\n  9 user names", "\n  1 strings given to strip"],
        );
        assert_has(&b.terminal, &["\n  9 user names"]);
        assert_eq!(
            b.notes,
            [
                "/home/cyd/l.json: can't read it; its plan isn't in the report".to_string(),
                format!("bko-holt dump of this system failed: {why}"),
                format!("--stderr {none}: No such file or directory (os error 2)"),
                format!("--attach {none}: No such file or directory (os error 2)"),
                format!("--strip-file {strip}: 2 line(s) under 3 characters left as they are"),
                format!("--strip-file {none}: No such file or directory (os error 2)"),
                format!("--strip-file {more}: {more} exceeds 1048576 byte limit"),
            ]
        );

        // As it is: the same, but for the names, the line about them and the
        // section about the redaction.
        let b = build(
            &sys,
            &Args {
                no_redact: true,
                ..a
            },
            NOW,
        );
        let line = not_redacted_line();
        assert_eq!(b.text.lines().nth(1), line.strip_suffix('\n'));
        assert!(
            b.text
                .lines()
                .nth(2)
                .unwrap()
                .starts_with("Sections start with")
        );
        assert_has(
            &b.text,
            &[
                "command: bko-holt load /home/cyd/l.json --wipe-secret /k/ada\n",
                "\n==== saved error output: ",
                "/ivy@example.org/err.txt\n/home/jon/x\n",
            ],
        );
        assert!(b.text.ends_with("/home/lea/x\n\n==== end\n"), "{}", b.text);
        assert_gone(&b.text, &["==== redaction"]);
        assert_eq!(
            b.terminal,
            "Not redacted (--no-redact): don't post this file publicly.\n"
        );
        assert_eq!(b.notes.len(), 5);
        assert_eq!(
            b.notes[4],
            "--strip-file is ignored with --no-redact: nothing is replaced"
        );
    }

    /// A run that went well, of a layout whose path has a space in it; load's
    /// own log, longer than what a report keeps; two files in the order given.
    #[test]
    fn a_report_of_a_run_that_went_well() {
        let t = rescue("report-bug-well");
        t.file("/srv/my layout.json", load::layout::sample::bios_mbr())
            .file(
                &format!("{RUN_DIR}/log/load.log"),
                "first\n".to_string() + &"line\n".repeat(LOG_LINES),
            );
        record(
            &t,
            failed_run("/srv", &["my layout.json"]).set("exit", 0u64),
        );
        let a = Args {
            attach: vec![given(&t, "/x/b", "bb"), given(&t, "/x/a", "aa")],
            ..Args::default()
        };
        let text = report(&t, &a).text;
        assert_has(
            body(&text, "last bko-holt load run"),
            &[
                "command: bko-holt load 'my layout.json'\n",
                "exit status: 0\n",
            ],
        );
        let log = body(&text, "log: ");
        assert!(log.starts_with("[... 1 earlier lines left out ...]\nline\n"));
        let mut attached = titles(&text);
        attached.retain(|title| title.starts_with("attached: "));
        assert!(
            attached.len() == 2 && attached[0].ends_with("/x/b"),
            "{attached:?}"
        );
    }

    /// The order of the learning, which the numbers show: this system's dump, the
    /// run's layout, its arguments, its free text.
    #[test]
    fn the_dumps_are_learned_before_the_run() {
        let t = rescue_with_vdb("report-bug-order");
        let layout = load::layout::sample::bios_mbr();
        assert!(layout.contains("\"/boot\""));
        t.file("/etc/fstab", "/dev/vdz1 /home/ada ext4 defaults 0 0\n")
            .file(
                "/home/dot/l.json",
                layout.replace("\"/boot\"", "\"/home/bea\""),
            );
        let args = ["l.json", "--map", "vda=vdb", "--repo", "/home/cyd/r"];
        record(&t, failed_run("/home/dot", &args));
        let b = report(&t, &Args::default());
        assert_has(
            &b.terminal,
            &[
                "ada -> user1",
                "bea -> user2",
                "cyd -> user3",
                "dot -> user4",
            ],
        );
    }

    /// Nothing recorded, no log, and an address in what stays as it is (the
    /// dump's os-release), which the terminal names.
    #[test]
    fn a_report_with_nothing_to_report() {
        let t = rescue("report-bug-nothing");
        t.file(
            "/etc/os-release",
            "PRETTY_NAME=\"Hyrule zelda@example.org\"\nID=debian\nVERSION_ID=13\n",
        );
        let b = report(&t, &Args::default());
        assert_eq!(
            titles(&b.text),
            [
                "versions",
                "last bko-holt load run",
                "dump of this system (bko-holt dump)",
                "logs",
                "redaction",
                "end"
            ]
        );
        assert_eq!(
            body(&b.text, "last bko-holt load run"),
            format!(
                "none recorded ({RUN_DIR}/last-load.json isn't there); give load's arguments after -- to report one\n"
            )
        );
        assert_eq!(
            body(&b.text, "logs"),
            format!("none: no {RUN_DIR}/log/load.log or /var/log/bko-holt/\n")
        );
        let dump = crate::json::parse(body(&b.text, "dump of this system")).unwrap();
        assert_eq!(
            dump.str_at(&["os", "pretty_name"]),
            Some("Hyrule zelda@example.org")
        );
        assert_has(&b.terminal, &["\nStill in the file: zelda@example.org\n"]);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        let b = report(
            &t,
            &Args {
                no_redact: true,
                ..Args::default()
            },
        );
        assert_gone(&b.terminal, &["Still in the file"]);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
    }

    /// Why a run's plan isn't in the report, in a note.
    #[test]
    fn a_run_that_cant_be_planned_again() {
        let t = rescue_with_vdb("report-bug-no-plan");
        t.file("/srv/bad.json", "{\n").dir("/srv/dir.json");
        let not_json = crate::json::parse("{\n").unwrap_err().message;
        for (args, why) in [
            (
                &["/srv/bad.json"][..],
                format!("/srv/bad.json: not JSON ({not_json})"),
            ),
            (&["/srv/none.json"], "/srv/none.json: can't read it".into()),
            (&["/srv/dir.json"], "/srv/dir.json: can't read it".into()),
            (
                &["/srv/l.json", "--no-such"],
                "load refuses that run's arguments".into(),
            ),
            (
                &["/srv/l.json", "REDACTED"],
                "load refuses that run's arguments".into(),
            ),
            (&["--help"], String::new()),
        ] {
            let load_args = Some(s(args));
            let b = report(
                &t,
                &Args {
                    load_args,
                    ..Args::default()
                },
            );
            let notes = match why.as_str() {
                "" => vec![],
                why => vec![format!("{why}; its plan isn't in the report")],
            };
            assert_eq!(b.notes, notes, "{args:?}");
            assert_gone(&b.text, &["==== plan", "==== status", "==== layout"]);
            let line = format!(
                "from given after --\ncommand: bko-holt load {}\n",
                args.join(" ")
            );
            assert_eq!(body(&b.text, "last bko-holt load run"), line);
        }
        // Said nothing: not the same as a run whose words aren't known.
        record(&t, failed_run("/", &["--help"]).set("stderr", ""));
        let b = report(&t, &Args::default());
        let run = body(&b.text, "last bko-holt load run");
        assert!(
            run.ends_with("exit status: 1\n---- its error output\n(none)\n"),
            "{run}"
        );
    }

    /// What the report B says above load's own text of the plan: the command
    /// with its exit status, and how the redacted layout's plan compares.
    fn plan_head(b: &Bundle) -> String {
        let plan = body(&b.text, "plan for that run, of ");
        let (head, _) = plan.split_once("# bko-holt load plan for ").unwrap();
        head.to_string()
    }

    const SAME: &str =
        "(checked: the plan of the redacted layout is the original's, pseudonyms aside)\n";
    const ANOTHER_ORDER: &str = "(checked: the plan of the redacted layout runs the same commands, in another order because pseudonyms sort\ndifferently; this is the original's, redacted)\n";
    const HELD_HERE: &str = "(the redacted layout's plan isn't the same: a target disk holds this layout's own partitions, from an earlier\nstage or from the source system, and load knows them only by the real identifiers; this is the original's)\n";
    const DIFFERS: &str = "(warning: the plan of the redacted layout differs from the original's beyond the pseudonyms; this is the original's)\n";
    const DIFFERS_NOTE: &str =
        "the redacted layout's plan differs from the original's: please say so in the issue";

    /// ubuntu26-zfs's dump, its datasets those of two users whose names sort
    /// in another order than their pseudonyms.
    fn two_users_datasets() -> String {
        let dump = include_str!("../tests/corpus/ubuntu26-zfs/src.json")
            .replace("USERDATA/home_", "USERDATA/zelda_")
            .replace("USERDATA/root_", "USERDATA/alice_");
        assert!(dump.contains("USERDATA/zelda_") && dump.contains("USERDATA/alice_"));
        dump
    }

    /// What the report says of the redacted layout's plan: the same, the same
    /// lines in another order (two users' datasets, sorted by their names), or
    /// another (a label with a newline in it, half of it no comment).
    #[test]
    fn the_plan_of_the_redacted_layout_is_checked() {
        let sample = load::layout::sample::bios_mbr();
        let newline = sample.replace("0003\", \"label\": null", "0003\", \"label\": \"x\\ny\"");
        let datasets = two_users_datasets();
        assert_ne!(newline, sample);
        for (layout, head, noted) in [
            (&sample, SAME, false),
            (&datasets, ANOTHER_ORDER, false),
            (&newline, DIFFERS, true),
        ] {
            let t = rescue_with_vdb("report-bug-checked");
            let size = crate::json::parse(layout).unwrap();
            let size = size
                .u64_at(&["storage", "disks", "0", "size_bytes"])
                .unwrap();
            t.file("/sys/block/vdb/size", format!("{}\n", size / 512))
                .file("/srv/l.json", layout);
            // The exit status of a plan with Problems: the tools aren't here.
            let run = failed_run("/", &["/srv/l.json", "--map", "vda=vdb", "--commit"]);
            record(&t, run.set("exit", 4u64));
            let first = "bko-holt load /srv/l.json --map vda=vdb -- exit 4\n";
            let b = report(&t, &Args::default());
            assert_eq!(plan_head(&b), format!("{first}{head}"));
            let notes: &[&str] = if noted { &[DIFFERS_NOTE] } else { &[] };
            assert_eq!(b.notes, notes, "{head}");
            assert_gone(&b.text, &["zelda", "alice"]);
            let plan = section(&b.text, "plan for that run, of ");
            assert_has(plan, &["\n# Problems (", "\nbko-holt load: plan found "]);
            let b = report(
                &t,
                &Args {
                    no_redact: true,
                    ..Args::default()
                },
            );
            assert_eq!(plan_head(&b), first);
            assert!(b.notes.is_empty(), "{:?}", b.notes);
        }
    }

    /// A rescue system that ran `load` on a layout and failed: the report has
    /// every section, redacted, and finds the run by itself.
    #[test]
    fn bundle_from_a_failed_run() {
        let t = rescue_with_vdb("report-bug");
        let layout = load::layout::sample::bios_mbr().replace("\"deb13\"", "\"alice-pc\"");
        t.file("/srv/alice/layout.json", &layout);
        let run = failed_run(
            "/srv/alice/",
            &[
                "layout.json",
                "--map",
                "vda=vdb",
                "--through",
                "format",
                "--commit",
            ],
        );
        record(&t, run.set("stderr", "bko-holt load: format: mkfs.btrfs failed (exit status: 1):\n    ERROR: b7b7b7b7-0000-4000-8000-000000000003 on alice-pc\n"));
        t.file(
            &format!("{RUN_DIR}/log/load.log"),
            "==== stage format\nmkfs.btrfs -U b7b7b7b7-0000-4000-8000-000000000003 /dev/vdb3\nFAILED\n",
        );
        let b = report(&t, &Args::default());
        let log = format!("log: {RUN_DIR}/log/load.log");
        let sections = [
            "versions",
            "last bko-holt load run",
            "plan for that run, of /srv/alice/layout.json",
            "status of the target disks (--only status)",
            "layout: /srv/alice/layout.json (the dump that run loaded)",
            "dump of this system (bko-holt dump)",
            &log,
            // The log's own.
            "stage format",
            "redaction",
            "end",
        ];
        assert_eq!(titles(&b.text), sections);
        assert_has(
            &b.text,
            &[
                "\ncommand: bko-holt load layout.json --map vda=vdb --through format --commit\n",
                "\nexit status: 1\n",
                "\n#   vda (16 GiB) -> /dev/vdb\n",
                "\n# Source: host-1,",
                "\nkernel        Linux 7.0.0-30-generic #30 SMP x86_64\n",
            ],
        );
        assert_gone(&b.text, &["alice-pc", "b7b7b7b7", "0b0e2c6e", "1f2e3d4c"]);
        assert_has(&b.terminal, &["alice-pc -> host-1"]);
        // Another exit status than the run's: the plan's is another stage's.
        assert_eq!(
            plan_head(&b),
            format!(
                "bko-holt load layout.json --map vda=vdb -- exit 4\n\
                 (the run itself ended with exit 1; this is its plan made again now, with the disks as they are)\n{SAME}"
            )
        );
        let status = body(&b.text, "status of the target disks");
        assert!(
            status.starts_with("exit 0\n# bko-holt load status for "),
            "{status}"
        );
        // The layout is one that load can plan.
        let part = crate::json::parse(body(&b.text, "layout: ")).unwrap();
        assert_eq!(part.str_at(&["host", "hostname"]), Some("host-1"));
        // Not redacted on request.
        let b = report(
            &t,
            &Args {
                no_redact: true,
                ..Args::default()
            },
        );
        assert_eq!(titles(&b.text), [&sections[..8], &["end"]].concat());
        assert_has(
            &b.text,
            &["\n# Source: alice-pc,", "\nNOT redacted: ", "1f2e3d4c"],
        );
        let part = crate::json::parse(body(&b.text, "layout: ")).unwrap();
        assert_eq!(
            part.compact(),
            crate::json::parse(&layout).unwrap().compact()
        );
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
        let words = "bko-holt load: internal error, the run ended here: no slot 7 on alice-pc\n";
        record(
            &t,
            load_run_record(
                &s(&["layout.json"]),
                load::EXIT_PANIC,
                words,
                "/srv/l",
                None,
            ),
        );
        let sys = Sys::new(t.root(), Box::new(Panics), true);
        let b = build(&sys, &Args::default(), NOW);
        let words = words.replace("alice-pc", "host-1");
        assert_has(body(&b.text, "last bko-holt load run"), &[&words]);
        let plan = format!("bko-holt load layout.json -- exit 101\n{SAME}{words}");
        assert_eq!(body(&b.text, "plan for that run"), plan);
        assert_eq!(
            body(&b.text, "status of the target disks"),
            format!("exit 101\n{words}")
        );
        assert_has(&b.text, &["\n==== layout: "]);
        assert!(b.text.ends_with("\n==== end\n"));
        assert_gone(&b.text, &["alice-pc"]);
        let a = Args {
            no_redact: true,
            ..Args::default()
        };
        let b = build(&sys, &a, NOW);
        assert_has(
            body(&b.text, "plan for that run"),
            &["no slot 7 on alice-pc\n"],
        );
    }

    /// The archiver thread cap the last run took from its own environment
    /// (last-load.json's `archiver_threads_env`) is in the report's plan
    /// of it, report-bug's own environment aside; an `--archiver-threads`
    /// in its arguments wins.
    #[test]
    fn the_runs_env_cap_is_in_its_plan() {
        for (extra, capped) in [(&[][..], true), (&["--archiver-threads", "0"], false)] {
            let t = rescue_with_vdb("report-bug-env-cap");
            t.file("/srv/l/layout.json", load::layout::sample::bios_mbr());
            let args = ["layout.json", "--map", "vda=vdb", "--repo", "/srv/bko-repo"];
            let run = failed_run("/srv/l", &[&args, extra].concat());
            record(&t, run.set("archiver_threads_env", 2u64));
            let txt = report(&t, &Args::default()).text;
            assert_has(&txt, &["\nenvironment: BKO_ARCHIVER_THREADS=2\n"]);
            let plan = body(&txt, "plan for that run");
            assert_eq!(
                plan.contains("GOMAXPROCS=2 RAYON_NUM_THREADS=2"),
                capped,
                "{extra:?}:\n{plan}"
            );
        }
    }

    /// Of a long log only what the report keeps is searched for addresses;
    /// a name its start alone says to be one is still replaced in the rest,
    /// as is the server of a --repo there.
    #[test]
    fn a_long_logs_start_still_says_names() {
        let t = rescue("report-bug-long-log");
        let start = "lstat /home/zelda/x: denied, client 203.0.113.9\nrustic-bko --repo rest:http://tower:8000/ check\n";
        let end = "user zelda is unknown to http://tower:8000/keys, client 198.51.100.7\n";
        let long = [start, &"line\n".repeat(LOG_LINES), end].concat();
        let paths = vec![given(&t, "/root/long.txt", long)];
        let saved = Args {
            stderr: paths.clone(),
            ..Args::default()
        };
        let attached = Args {
            attach: paths,
            ..Args::default()
        };
        for (a, title) in [(saved, "saved error output: "), (attached, "attached: ")] {
            let b = report(&t, &a);
            let kept = body(&b.text, title);
            assert!(
                kept.starts_with("[... 3 earlier lines left out ...]\nline\n"),
                "{kept}"
            );
            assert!(
                kept.ends_with("line\nuser user1 is unknown to REDACTED2/keys, client address1\n"),
                "{kept}"
            );
            assert_gone(&b.text, &["zelda", "tower", "198.51.100.7"]);
            assert_has(&b.terminal, &["198.51.100.7 -> "]);
            assert_gone(&b.terminal, &["203.0.113.9"]);
        }
    }

    // ---- names and passwords in a report -------------------------------------

    /// Free text is scanned as the dump is: a user name, a UUID and a MAC
    /// that are only in load's error output, its log, a --stderr file or
    /// the run's cwd get pseudonyms too (`RustAudit1` H5-01).
    #[test]
    fn identifiers_only_in_free_text() {
        let t = rescue_with_vdb("report-bug-text");
        t.file("/home/bob/layout.json", load::layout::sample::bios_mbr());
        let run = failed_run("/home/bob", &["layout.json", "--map", "vda=vdb"]);
        let busy = "bko-holt load: 5d1c0e9a-7b3f-4c2e-9a1d-0e4f3b2a1c9d is busy\n";
        record(&t, run.set("stderr", busy));
        t.file(
            &format!("{RUN_DIR}/log/load.log"),
            "link up on 52:54:00:9c:4e:17\n",
        );
        let errors = "error: lstat /home/bob/.cache/x: permission denied\n";
        let stderr = vec![given(&t, "/backup-errors.txt", errors)];
        let b = report(
            &t,
            &Args {
                stderr,
                ..Args::default()
            },
        );
        assert_gone(&b.text, &["/home/bob", "5d1c0e9a", "52:54:00:9c:4e:17"]);
        assert_has(
            &b.text,
            &[
                "\nin: /home/user1\n",
                "\n==== plan for that run, of /home/user1/layout.json\n",
                "\nerror: lstat /home/user1/.cache/x: permission denied\n",
                SAME,
            ],
        );
        assert_has(&b.terminal, &["bob -> user1"]);
    }

    /// Home directories under /var/home (ostree) and /usr/home (FreeBSD
    /// 13): the names in them are learned from the error output and the
    /// layout's whole path, though the dump has them nowhere (`RustAudit1`
    /// HD4-01).
    #[test]
    fn homes_under_var_and_usr_in_free_text() {
        let t = rescue("report-bug-var-home");
        t.file(
            "/usr/home/carol/layout.json",
            load::layout::sample::bios_mbr(),
        );
        record(
            &t,
            failed_run("/usr/home", &["carol/layout.json", "--map", "vda=vdb"]),
        );
        let errors = "error: lstat /var/home/bob/.cache/x: permission denied\n";
        let stderr = vec![given(&t, "/backup-errors.txt", errors)];
        let b = report(
            &t,
            &Args {
                stderr,
                ..Args::default()
            },
        );
        assert_gone(&b.text, &["bob", "carol"]);
        assert_has(
            &b.text,
            &[
                "\ncommand: bko-holt load user1/layout.json --map vda=vdb\nin: /usr/home\n",
                "\nerror: lstat /var/home/user2/.cache/x: permission denied\n",
            ],
        );
    }

    /// What only the value in a `--FLAG=VALUE` that load refuses says, or a
    /// given file's own name.
    #[test]
    fn names_in_the_arguments_themselves() {
        let t = rescue("report-bug-argument-names");
        let err = "/5d1c0e9a-7b3f-4c2e-9a1d-0e4f3b2a1c9d.err";
        let log = "/6e2d1fab-8c40-4d3f-8b2e-1f504c3b2dae.log";
        let a = Args {
            load_args: Some(s(&["/l.json", "--password-file=/k/epona"])),
            stderr: vec![given(&t, err, "can't read /k/epona\n")],
            attach: vec![given(&t, log, "x\n")],
            ..Args::default()
        };
        let text = report(&t, &a).text;
        assert_gone(&text, &["/k/epona", "5d1c0e9a", "6e2d1fab"]);
        assert_has(&text, &["can't read REDACTED1\n", ".err\n", ".log\n"]);
    }

    /// A password that only the run's arguments tell from the text around it
    /// is hidden in all that quotes it, --no-redact or not.
    #[test]
    fn the_runs_password_is_hidden_wherever_it_is_quoted() {
        let t = rescue("report-bug-known-password");
        let repo = "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f 0rce@w1sdom c0urage:castle";
        let said = format!("unable to open {repo}: no such host\n");
        let run = failed_run("/", &["l.json", "--repo", repo]);
        record(&t, run.set("stderr", said.as_str()));
        t.file(&format!("{RUN_DIR}/log/load.log"), &said);
        let file = given(&t, "/said.txt", &said);
        let a = Args {
            stderr: vec![file.clone()],
            attach: vec![file],
            ..Args::default()
        };
        for (_, b) in both_reports(&t, a) {
            assert_eq!(b.text.matches(" no such host\n").count(), 4, "{}", b.text);
            assert_gone(&b.text, &["Tr1f", "0rce", "w1sdom", "c0urage"]);
        }
    }

    /// The layout is in the report without its big images, and a crypttab
    /// name's stand-in names the key file for the redacted plan too.
    #[test]
    fn a_layout_with_a_big_image_and_a_key_file() {
        let t = rescue("report-bug-luks");
        let dump = include_str!("../tests/corpus/pearos2611/src.json");
        let name = &dump[dump.find("luks-").unwrap()..][.."luks-".len() + 36];
        let mut layout = crate::json::parse(dump).unwrap();
        let image = crate::bytes::base64(&[7; 6000]);
        layout.get_mut("boot").unwrap().put("x_b64", &image);
        let disk = layout.at(&["storage", "disks", "0"]).unwrap();
        let sectors = disk.get_u64("size_bytes").unwrap() / 512;
        t.file("/l.json", layout.pretty())
            .file("/k/key", "k")
            .disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", format!("{sectors}\n"));
        let map = format!("{}=vdb", disk.get_str("name").unwrap());
        let key = format!("{name}=/k/key");
        let a = Args {
            load_args: Some(s(&["/l.json", "--map", &map, "--key-file", &key])),
            ..Args::default()
        };
        let b = report(&t, &a);
        assert!(plan_head(&b).ends_with(SAME), "{}", plan_head(&b));
        assert_gone(&b.text, &[name, &image[..64]]);
        let shown = crate::json::parse(body(&b.text, "layout: /l.json (")).unwrap();
        let left_out = shown.u64_at(&["boot", "x_b64_omitted", "bytes"]);
        assert_eq!(left_out, Some(6000));
    }

    /// `RT10i`: `--attach`, `--strip-file`, the plan document's disks learned,
    /// and a recorded --json run planned again in text mode.
    #[test]
    fn rescue_attachments_and_stripped_strings() {
        let t = rescue_with_vdb("report-bug-attach");
        t.file("/srv/alice/layout.json", load::layout::sample::bios_mbr());
        // A --json writing run, recorded as load records one.
        let sha = "a".repeat(64);
        let args = [
            "layout.json",
            "--map",
            "vda=vdb",
            "--through",
            "close",
            "--commit",
            "--json",
        ];
        record(
            &t,
            failed_run(
                "/srv/alice",
                &[&args[..], &["--expect-plan", &sha]].concat(),
            ),
        );
        // This machine's disks as a plan document has them, in no dump.
        let plan = r##"{"format":"bko-holt-plan","schema":1,"candidates":[{"node":"sdc","by_id":"/dev/disk/by-id/usb-SanDisk_Ultra_4C530001150612110384-0:0","serial":"4C530001150612110384","wwid":null,"model":"SanDisk Ultra","contents":[{"dev":"sdc1","type":"ext4","label":"holiday-pics","size_bytes":1,"used_bytes":null}]},{"node":"sdd","by_id":"/dev/disk/by-id/wwn-0x5000c500a1b2c3d4","serial":"ZA1B2C3D","wwid":"naa.5000c500a1b2c3d4","model":"ST4000DM004"}],"text":"# sdd is ZA1B2C3D\n"}
"##;
        let events = r#"{"event":"start","layout":{"hostname":"bobs-nas"}}
{"event":"progress","bytes":1}
{"event":"warning","text":"restore /srv/ZA1B2C3D.img: no xattrs"}
"#;
        let log = "hint shown: Mittens the cat\nlocation: Grandma's attic\n";
        let attach = vec![
            given(&t, "/plan.json", plan),
            given(&t, "/events", events),
            given(&t, "/rescue.log", log),
        ];
        let strip_files = vec![given(
            &t,
            "/strip",
            "Mittens the cat\r\n\nGrandma's attic\nxy\n",
        )];
        let b = report(
            &t,
            &Args {
                attach: attach.clone(),
                strip_files,
                ..Args::default()
            },
        );
        for path in attach {
            section(&b.text, &format!("attached: {path}\n"));
        }
        let stripped = ["Mittens", "Grandma"];
        assert_gone(&b.text, &stripped);
        assert_gone(&b.terminal, &stripped);
        assert_gone(
            &b.text,
            &[
                "4C530001150612110384",
                "holiday-pics",
                "ZA1B2C3D",
                "5000c500a1b2c3d4",
                "bobs-nas",
            ],
        );
        // Models are kept.
        assert_has(
            &b.text,
            &[
                "\nhint shown: stripped1\nlocation: stripped2\n",
                "\"model\":\"SanDisk Ultra\"",
                "\ncommand: bko-holt load layout.json --map vda=vdb --through close --commit --json --expect-plan ",
                // The --json run's plan is a text plan.
                "\nbko-holt load layout.json --map vda=vdb -- exit 4\n",
                "\n#   vda (16 GiB) -> /dev/vdb\n",
            ],
        );
        let [note] = &b.notes[..] else {
            panic!("{:?}", b.notes)
        };
        assert!(
            note.ends_with("/strip: 1 line(s) under 3 characters left as they are"),
            "{note}"
        );
    }

    /// `RT10i` review: the repository, the password file and the key files
    /// an attached document names are learned from it, with no
    /// last-load.json (a --json plan run records none): a plan's `args`
    /// and its archiver argv, a `cmd` and a `failed` event's argv, a log's
    /// command line.  Help's placeholders ("--password-file FILE") stay.
    #[test]
    fn attached_documents_repository_learned() {
        let t = rescue("report-bug-attach-repo");
        let (pw, key) = ("/run/bko-rescue/k/1", "/run/bko-rescue/k/0");
        let argv = |repo: &str| {
            Value::from(s(&[
                "rustic-bko",
                "--repository",
                repo,
                "--password-file",
                pw,
                "restore",
                "latest",
                "/mnt/bko-target",
            ]))
        };
        // Each document names a repository of its own.
        let repos = [
            "sftp://zelda@zeldas-nas.example.org/srv/bko/zelda",
            "rest:https://nas.zelda.example.org:8000/zelda",
            "/media/zelda/bko-repo",
            "s3:https://s3.zelda.example.org/bucket",
        ];
        let args = s(&[
            "load",
            "layout.json",
            "--map",
            "vda=vdb",
            "--repo",
            repos[0],
            "--password-file",
            pw,
            "--key-file",
            &format!("cryptroot={key}"),
            "--json",
        ]);
        let command = Obj::new().set("kind", "run").set("argv", argv(repos[0]));
        let stage = Obj::new()
            .set("name", "restore")
            .set("commands", vec![command]);
        let needed = Obj::new().set("code", "password_needed").set(
            "text",
            "--repo: give the repository's password with --password-file FILE",
        );
        let plan = Obj::new()
            .set("format", "bko-holt-plan")
            .set("schema", 1u64)
            .set("args", args)
            .set("stages", vec![stage])
            .set("problems", vec![needed])
            .set("text", "# --password-file FILE\n")
            .build();
        let event = |name: &str, repo: &str| {
            let event = Obj::new().set("event", name).set("argv", argv(repo));
            event.build().compact() + "\n"
        };
        let events = event("cmd", repos[1]) + &event("failed", repos[2]);
        let log = format!(
            "ran: bko-holt load /run/bko-rescue/layout.json --repo '{}' --password-file FILE\n",
            repos[3]
        );
        let attach = vec![
            given(&t, "/plan.json", plan.pretty()),
            given(&t, "/events", events),
            given(&t, "/rescue.log", log),
        ];
        let txt = report(
            &t,
            &Args {
                attach,
                ..Args::default()
            },
        )
        .text;
        assert_gone(&txt, &repos);
        assert_gone(&txt, &[pw, key, "zelda"]);
        assert_has(
            &txt,
            &[
                "none recorded",
                "/run/bko-rescue/k/keyfile1",
                "\"# --password-file FILE\\n\"",
                "--password-file FILE\n",
                "REDACTED1",
                "REDACTED4",
                "REDACTED6",
            ],
        );
    }

    /// An event with an archiver step's variables ENV.
    fn step_event(env: &[[&str; 2]]) -> String {
        let env: Vec<Vec<String>> = env.iter().map(|pair| s(pair)).collect();
        let event = Obj::new()
            .set("event", "cmd")
            .set("stage", "restore")
            .set(
                "argv",
                s(&["rustic-bko", "--repository", "opendal:sftp", "restore"]),
            )
            .set("env", env);
        event.build().compact() + "\n"
    }

    /// An sftp repository (`crate::sftp`): its server, login name, folder
    /// and key, from --repo and --ssh-key in a plan's `args`, and from the
    /// `OPENDAL_*` variables alone in a log's command line and a `cmd`
    /// event's `env`.
    #[test]
    fn an_sftp_repositorys_parts_are_learned() {
        let t = rescue("report-bug-sftp");
        let repo = "sftp://zelda@zeldas-nas.example.org/srv/bko/zelda";
        let args = [
            "load",
            "l.json",
            "--repo",
            repo,
            "--ssh-key",
            "/run/bko-rescue/k/ssh-key",
        ];
        let plan = Obj::new()
            .set("format", "bko-holt-plan")
            .set("args", s(&args));
        let event = step_event(&[
            ["OPENDAL_ENDPOINT", "ssh://[fd00::77]:2222"],
            ["OPENDAL_ROOT", "/tank/backups/hyrule"],
            ["OPENDAL_USER", "ganon"],
            ["OPENDAL_KEY", "/run/bko-rescue/k2/id_hyrule"],
        ]);
        let log = "RUSTIC_STRICT_EXIT=true OPENDAL_ENDPOINT=ssh://linknas.example.org:22 OPENDAL_ROOT=/volume1/bko/link OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=linkbk OPENDAL_KEY=/run/bko-rescue/k3/id_link rustic-bko --repository opendal:sftp restore latest /mnt/bko-target\n";
        let attach = vec![
            given(&t, "/plan.json", plan.build().pretty()),
            given(&t, "/events", event),
            given(&t, "/load.log", log),
        ];
        let txt = report(
            &t,
            &Args {
                attach,
                ..Args::default()
            },
        )
        .text;
        assert_gone(
            &txt,
            &[
                "zelda",
                "/k/ssh-key",
                "fd00::77",
                "/tank/backups/hyrule",
                "ganon",
                "id_hyrule",
                "linknas",
                "/volume1/bko/link",
                "linkbk",
                "id_link",
            ],
        );
        assert_has(
            &txt,
            &[
                "OPENDAL_KNOWN_HOSTS_STRATEGY=strict",
                "/run/bko-rescue/k/keyfile",
            ],
        );
    }

    /// A short sftp folder (under `SFTP_ROOT_MIN`) is replaced where it is
    /// named as `OPENDAL_ROOT`: a log's `OPENDAL_ROOT=/zelda`, a pretty
    /// plan's and a compact event's env pair; the same letters elsewhere
    /// (bko-holt's own `/bko...` paths) stay.
    #[test]
    fn a_short_sftp_folder_is_replaced_as_opendal_root() {
        let t = rescue("report-bug-sftp-short");
        let env = vec![s(&["OPENDAL_ROOT", "/epona"]), s(&["OPENDAL_USER", "root"])];
        let plan = Obj::new().set("format", "bko-holt-plan").set("env", env);
        let log = "OPENDAL_ENDPOINT=ssh://nas.example.org:22 OPENDAL_ROOT=/zelda OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=root rustic-bko --repository opendal:sftp restore latest /mnt/bko-target\nOPENDAL_ROOT=/bko rustic-bko -P /run/bko-holt/archiver-profile.toml snapshots\n";
        let attach = vec![
            given(&t, "/plan.json", plan.build().pretty()),
            given(&t, "/events", step_event(&[["OPENDAL_ROOT", "/navi"]])),
            given(&t, "/load.log", log),
        ];
        let txt = report(
            &t,
            &Args {
                attach,
                ..Args::default()
            },
        )
        .text;
        assert_gone(&txt, &["zelda", "/epona", "/navi", "OPENDAL_ROOT=/bko "]);
        assert_has(
            &txt,
            &[
                "OPENDAL_ROOT=REDACTED",
                "\"OPENDAL_ROOT\", \"REDACTED",
                "\"OPENDAL_ROOT\",\"REDACTED",
                "/mnt/bko-target",
                "/run/bko-holt/archiver-profile.toml",
            ],
        );
    }

    /// The report A asks for, on a load run of ARGS that said SAID: the
    /// recorded one, unless A gives another.  load.log and a --stderr file hold
    /// SAID too, and so does /root/events.json, for A to attach.
    fn report_as(args: &[String], said: &[u8], a: Args) -> Bundle {
        let t = rescue_with_vdb("report-bug-run-args");
        t.file("/srv/l/layout.json", load::layout::sample::bios_mbr());
        let refused = load::parse_args(args).err();
        let refused = refused.map(|e| format!("bko-holt load: {e}\n"));
        let err = refused.unwrap_or_default() + &String::from_utf8_lossy(said);
        record(&t, load_run_record(args, 1, &err, "/srv/l", None));
        let log = Known::of(args).hide(&err);
        let log = load::plan::text_repo_redacted(&log);
        t.file(
            &format!("{RUN_DIR}/log/load.log"),
            crate::redact::scrub_passwords(&log).into_owned(),
        );
        let event = Obj::new().set("stderr", err).build();
        t.file("/root/events.json", event.compact());
        let a = Args {
            stderr: vec![given(&t, "/root/errors.txt", said)],
            attach: a.attach.iter().map(|path| here(&t, path)).collect(),
            ..a
        };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let b = build(&sys, &a, NOW);
        // Without the tree's own path: the number in it could be a password.
        let root = here(&t, "");
        Bundle {
            text: b.text.replace(&root, "/"),
            terminal: b.terminal.replace(&root, "/"),
            notes: b.notes,
        }
    }

    /// All that report-bug writes and prints of a load run of ARGS that
    /// said SAID, the recorded one or GIVEN after `--`: its report, its summary
    /// and its notes.
    fn all_said(args: &[String], said: &str, given: bool, no_redact: bool) -> String {
        let a = Args {
            attach: s(&["/root/events.json"]),
            load_args: given.then(|| args.to_vec()),
            no_redact,
            ..Args::default()
        };
        let b = report_as(args, said.as_bytes(), a);
        [b.text, b.terminal, b.notes.join("\n")].join("\n")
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
            for load_args in [None, Some(args.clone())] {
                let a = Args {
                    load_args,
                    ..Args::default()
                };
                let txt = report_as(&args, said.as_bytes(), a).text;
                assert_has(&txt, &["==== plan for that run"]);
                for x in secrets.iter().chain(&["malon", "id_epona"]) {
                    let left = txt.lines().find(|l| l.contains(x));
                    assert_eq!(left, None, "{repo}: {x}");
                }
            }
        }
    }

    /// The user whose home a key file is in, whom nothing else names: in the
    /// run's arguments, and in what it said, as text and as an argument list.
    #[test]
    fn a_key_files_home_does_not_say_whose_it_is() {
        for file in ["key`,", "key", ".ssh/id_x"] {
            let path = format!("/home/zelda/{file}");
            for flag in ["--wipe-secret", "--ssh-key", "--key-file", "OPENDAL_KEY"] {
                let value = match flag {
                    "--key-file" => format!("crypt={path}"),
                    _ => path.clone(),
                };
                let args = s(&["/srv/l/layout.json", flag, &value]);
                let list = Value::from(args.clone()).compact();
                for (args, said) in [
                    (&args[..], String::new()),
                    (&args[..1], format!("{}\n", shell_words(&args))),
                    (&args[..1], format!("{flag}=\"{path}\"; {flag} `{path}`.\n")),
                    (&args[..1], list + "\n"),
                ] {
                    let a = Args {
                        attach: s(&["/root/events.json"]),
                        ..Args::default()
                    };
                    let text = report_as(args, said.as_bytes(), a).text;
                    assert_gone(&text, &["zelda"]);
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
        for (more, shown) in [
            (&["-p", "Tr1f0rce"][..], "-p REDACTED"),
            (&["-pTr1f0rce"], "REDACTED"),
            (&["--repo-password=Tr1f=0rce"], "--repo-password=REDACTED"),
            (&["Tr1f", "0rce"], "REDACTED REDACTED"),
            (&["Tr1f:0rce@x.json"], "REDACTED"),
            (&["--rep", repo, "b.json"], "--rep REDACTED b.json"),
            (&["--commit", "--no-such"], "--commit --no-such"),
        ] {
            let args = s(&[&["/srv/l/layout.json", "--repo", repo], more].concat());
            assert!(is_refused(&args));
            let said = load::parse_args(&args).unwrap_err();
            assert_gone(&said, &["Tr1f", "zelda"]);
            let shown = format!("/srv/l/layout.json --repo REDACTED {shown}");
            assert_eq!(shown_args(&args).join(" "), shown);
            let line = format!("command: bko-holt load {shown}\n");
            for given in [false, true] {
                for no_redact in [false, true] {
                    let txt = all_said(&args, "", given, no_redact);
                    assert_has(&txt, &[&line]);
                    assert_gone(&txt, &["Tr1f", "0rce", "==== plan for that run"]);
                }
            }
            let a = Args {
                load_args: Some(args.clone()),
                ..Args::default()
            };
            let txt = report_as(&args, b"zelda@hyrule: no\n", a).text;
            assert_gone(&txt, &["zelda", "hyrule", "castle"]);
        }
        // A record of refused arguments has no values: refused again.
        let args = s(&["l.json", "--map", "vda=vdb", "--repo", "REDACTED"]);
        assert!(is_refused(&args));
        assert_eq!(
            shown_args(&args).join(" "),
            "l.json --map REDACTED --repo REDACTED"
        );
        // What the report's plan leaves out is no reason.
        assert!(!is_refused(&s(&[
            "l.json",
            "--through",
            "nowhere",
            "--json=9"
        ])));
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
        assert_has(&all_said(args, said, false, true), &[want]);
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
            let shown = v.str_at(&["args", "4"]).unwrap();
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

    /// The addresses the later reviews of QA 30 had wrong.  The words of a
    /// password are `Tr1f`, `0rce`, `w1sdom` and `c0urage`; without one, all
    /// of an address stays.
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
        let (a, b) = (
            data.find("\"content\": {\"type\": \"ext4\"").unwrap(),
            data.find("}},").unwrap() + 1,
        );
        data = data[a..b]
            .replace(
                "0b0e2c6e-1111-4222-8333-444455556666",
                "0b0e2c6e-1111-4222-8333-444455557777",
            )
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
        const KEYS: [&str; 7] = [
            "hostname",
            "serial",
            "wwid",
            "label",
            "uuid",
            "hash_seed",
            "disk_signature",
        ];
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

    /// The tools of the plan of `alices_layout`.
    const TOOLS: &str = "wipefs dd sfdisk udevadm mke2fs tune2fs mkswap mkfs.btrfs btrfs mkdir mount umount chroot cp sh bash grub-install update-grub";

    /// T's vdb and vdy, as large as Alice's vda and vdx: OWN, they say the
    /// model, serial and WWID of hers; PARTITIONED, they have her partitions.
    fn real_disks(t: &Tree, own: bool, partitioned: bool) {
        let table = |id: u32, parts: &[(u32, u32)]| {
            let mut sector = vec![0u8; 512];
            sector[440..444].copy_from_slice(&id.to_le_bytes());
            for (i, (start, sectors)) in parts.iter().enumerate() {
                crate::parttable::build::mbr_entry(&mut sector, i, 0, 0x83, *start, *sectors);
            }
            sector
        };
        let vda = [
            (2048, 1_953_792),
            (1_955_840, 3_905_536),
            (5_861_376, 27_693_056),
        ];
        let vda = table(0x1f2e_3d4c, &vda);
        let vdx = table(0x1f2e_3d4d, &[(2048, 8_386_560)]);
        for (name, number, sectors, image, serial, wwid) in [
            (
                "vdb",
                "253:16",
                33_554_432,
                vda,
                "ALICE-SER-77",
                "naa.5000c500a1b2c3d4",
            ),
            (
                "vdy",
                "253:32",
                8_388_608,
                vdx,
                "disk",
                "naa.5000c500a1b2c3d5",
            ),
        ] {
            let sys = format!("/sys/block/{name}");
            t.disk(name, number, if partitioned { &image } else { &[] }, 512)
                .file(&format!("{sys}/size"), format!("{sectors}\n"));
            if own {
                t.file(&format!("{sys}/device/model"), "QEMU HARDDISK\n")
                    .file(&format!("{sys}/device/serial"), format!("{serial}\n"))
                    .file(&format!("{sys}/device/wwid"), format!("{wwid}\n"));
            }
        }
    }

    /// The filesystems of `alices_layout` on T's `real_disks`, by their UUIDs.
    fn format_real_disks(t: &Tree) {
        use crate::probe::{btrfs, ext, misc};
        let ext4 = || ext::sample::image(0, 0, 0, "");
        for (dev, mut image, at, uuid) in [
            (
                "vdb1",
                ext4(),
                1024 + 104,
                "0b0e2c6e-1111-4222-8333-444455556666",
            ),
            (
                "vdb2",
                misc::sample::swap(16, ""),
                1036,
                "5e5e5e5e-0000-4000-8000-000000000002",
            ),
            (
                "vdb3",
                btrfs::sample::image("", 0),
                0x10020,
                "b7b7b7b7-0000-4000-8000-000000000003",
            ),
            (
                "vdy1",
                ext4(),
                1024 + 104,
                "0b0e2c6e-1111-4222-8333-444455557777",
            ),
        ] {
            let uuid = u128::from_str_radix(&uuid.replace('-', ""), 16).unwrap();
            image[at..at + 16].copy_from_slice(&uuid.to_be_bytes());
            t.file(&format!("/dev/{dev}"), image);
        }
    }

    /// Whether TEXT has X with no letter or digit next to it.
    fn has_whole(text: &str, x: &str) -> bool {
        let edge = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric());
        text.match_indices(x).any(|(at, _)| {
            edge(text[..at].chars().next_back()) && edge(text[at + x.len()..].chars().next())
        })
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
        assert!(
            ids.len() > 14 && ids.iter().any(|i| i == "bobs-photos"),
            "{ids:?}"
        );
        let both = ["--map", "vda=vdb", "--map", "vdx=vdy"];
        let add = |maps: &str| {
            format!(
                "(the run matched disks by WWID or serial; for the redacted layout, add {maps})\n{SAME}"
            )
        };
        let add_both = add("--map vda=vdb --map vdx=vdy");
        let add_one = add("--map vdx=vdy");
        // What it is, the run's arguments, what the report says of the plan,
        // whether the disks here are Alice's own by what they say of
        // themselves, whether vdb and vdy were partitioned, and formatted too.
        for (what, args, checked_by, own, partitioned, formatted) in [
            ("no --map", &[][..], add_both.as_str(), true, false, false),
            ("holds the partitions", &both, HELD_HERE, false, true, false),
            ("one --map", &both[..2], &add_one, true, false, false),
            ("stopped after format", &both, HELD_HERE, false, true, true),
        ] {
            let t = rescue("report-bug-real-disks");
            for tool in TOOLS.split(' ') {
                t.file(&format!("/usr/sbin/{tool}"), "");
            }
            t.bko_holt();
            real_disks(&t, own, partitioned);
            if formatted {
                format_real_disks(&t);
            }
            t.file("/srv/l/layout.json", &layout);
            let sys = system(&t);
            let run_args = s(&[&["/srv/l/layout.json"], args].concat());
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
            record(&t, load_run_record(&run_args, exit, "", "/srv/l", None));

            let b = report(&t, &Args::default());
            // The disks that load matches here, but a pseudonym doesn't.
            let head = plan_head(&b);
            let (first, checked) = head.split_once('\n').unwrap();
            assert_eq!(
                first,
                format!("bko-holt load {} -- exit 0", run_args.join(" "))
            );
            let checked = checked.replace("(the run itself ended with exit 1; this is its plan made again now, with the disks as they are)\n", "");
            assert_eq!(checked, checked_by, "{what}");
            assert_eq!(
                head.contains("(the run itself ended with exit 1;"),
                formatted,
                "{what}"
            );
            assert_gone(body(&b.text, "plan for that run"), &["# Problems"]);
            assert!(b.notes.is_empty(), "{what}: {:?}", b.notes);
            let said = body(&b.text, "status of the target disks (--only status)");
            assert!(said.starts_with("exit 0\n"), "{what}: {said}");
            assert_eq!(
                said.trim_end(),
                format!("exit 0\n{status}").trim_end(),
                "{what}"
            );
            if formatted {
                for stage in ["partition", "format"] {
                    let row = said.lines().find(|l| l.starts_with(stage)).unwrap();
                    assert_eq!(
                        row.split_whitespace().nth(1),
                        Some("done"),
                        "{what}: {said}"
                    );
                }
            }
            // `disk` is the report's own word too: as a serial it isn't there.
            let low = b.text.to_ascii_lowercase();
            for id in &ids {
                let id = id.to_ascii_lowercase();
                if id == "disk" {
                    assert!(
                        !low.contains("serial disk") && !low.contains("\"serial\": \"disk\""),
                        "{what}"
                    );
                    continue;
                }
                let bare = id.replace('-', "");
                assert!(
                    !has_whole(&low, &id) && !has_whole(&low, &bare),
                    "{what}: {id} in:\n{low}"
                );
            }
        }
    }

    /// The status of disks that load can't match names them in a sentence: a
    /// name that is replaced elsewhere only as a value (a serial that is a word
    /// of the dump's, a short one) isn't shown there either.
    #[test]
    fn a_refused_status_shows_no_name_either() {
        let t = rescue("report-bug-refused-status");
        let layout = alices_layout().replace("\"serial\": \"disk\"", "\"serial\": \"label\"");
        t.file("/srv/l/layout.json", layout);
        record(
            &t,
            load_run_record(&s(&["/srv/l/layout.json"]), 4, "", "/srv/l", None),
        );
        let b = report(&t, &Args::default());
        let said = body(&b.text, "status of the target disks");
        assert!(said.starts_with("exit 4\n"), "{said}");
        assert_has(
            said,
            &["source disk vdx (4 GiB, QEMU HARDDISK, serial serial"],
        );
        assert_gone(&b.text, &["serial label", "ALICE"]);
    }

    #[test]
    fn status_of_disks_matched_by_serial() {
        let t = rescue_with_vdb("report-bug-serial");
        t.file("/sys/block/vdb/device/model", "QEMU HARDDISK\n")
            .file("/sys/block/vdb/device/serial", "ALICE-SER-77\n");
        let layout = load::layout::sample::bios_mbr().replacen(
            "\"model\": null, \"serial\": null",
            "\"model\": \"QEMU HARDDISK\", \"serial\": \"ALICE-SER-77\"",
            1,
        );
        assert!(layout.contains("ALICE-SER-77"));
        t.file("/srv/alice/layout.json", layout);
        record(
            &t,
            failed_run(
                "/srv/alice",
                &["layout.json", "--through", "format", "--commit"],
            ),
        );
        let b = report(&t, &Args::default());
        assert_gone(
            body(&b.text, "status of the target disks"),
            &["has no target"],
        );
        assert_has(
            &plan_head(&b),
            &[" for the redacted layout, add --map vda=vdb)\n"],
        );
        assert_gone(&b.text, &["ALICE-SER-77"]);
        // With the names as they are, nothing is to be added.
        let b = report(
            &t,
            &Args {
                no_redact: true,
                ..Args::default()
            },
        );
        assert_gone(&plan_head(&b), &["for the redacted layout"]);
        assert_has(&b.text, &["ALICE-SER-77"]);
    }

    /// Each report that A asks for on T, redacted and not.
    fn both_reports(t: &Tree, a: Args) -> [(bool, Bundle); 2] {
        let redacted = report(t, &a);
        let a = Args {
            no_redact: true,
            ..a
        };
        [(false, redacted), (true, report(t, &a))]
    }

    /// A repository URL's password reaches no report, --no-redact or not:
    /// in a record written before load redacted its own (its args), and in
    /// the archiver's words in a form that isn't the repository learned
    /// whole (no `rest:`), as the error output and a --stderr file hold
    /// them (ext-audit 006).
    #[test]
    fn url_passwords_reach_no_report() {
        let t = rescue("report-bug-url-password");
        let repo = "rest:https://zelda:s3cret@nas.example.org:8000/zelda";
        let said =
            "error: https://zelda:s3cret@nas.example.org:8000/zelda/config: 401 Unauthorized\n";
        record(
            &t,
            failed_run("/root", &["layout.json", "--repo", repo]).set("stderr", said),
        );
        let stderr = vec![given(&t, "/root/err.txt", said)];
        for (no_redact, b) in both_reports(
            &t,
            Args {
                stderr,
                ..Args::default()
            },
        ) {
            assert_gone(&b.text, &["s3cret"]);
            assert_gone(&b.terminal, &["s3cret"]);
            if no_redact {
                let hidden = "https://zelda:REDACTED@nas.example.org:8000/zelda/config";
                assert_eq!(b.text.matches(hidden).count(), 2, "{}", b.text);
            } else {
                // The login name and the server, which only this text names.
                assert_gone(&b.text, &["zelda", "nas.example.org"]);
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
        let t = rescue("report-bug-mount-secrets");
        let fstab = r"//nas/s0 /mnt/a cifs username=alice,password=PlainControl0,uid=1000 0 0
//nas/s1 /mnt/b cifs username=alice,pass=SecretOfPass1,uid=1000 0 0
//nas/s2 /mnt/c cifs username=alice,password2=SecretOfPassTwo2,uid=1000 0 0
10.0.0.5:6789:/ /mnt/d ceph name=admin,secret=AQBsecretOfCeph3==,noatime 0 0
//nas/s4 /mnt/e cifs username=alice,password=Ab'TailAfterQuote4,uid=1000 0 0
//nas/s5 /mnt/f cifs username=alice,password=Cd\TailAfterBackslash5,uid=1000 0 0
/srv/enc /mnt/g fuse.gocryptfs pass=Ef'TailInFuse6,secret=GhFuse7\x,,y,allow_other 0 0
#//nas/s8 /mnt/h cifs pass2=CommentedOut8 0 0
";
        let mountinfo = "40 1 0:50 / /mnt/a rw,relatime - cifs //nas/s0 rw,vers=3.1.1,username=alice,password=MountinfoPw9,uid=1000\n\
                 41 1 0:51 / /mnt/d rw,relatime shared:9 - ceph 10.0.0.5:6789:/ rw,name=admin,secret=MountinfoCeph10==\n";
        t.file("/proc/self/mountinfo", mountinfo)
            .file("/etc/fstab", fstab);
        let attach = vec![given(&t, "/root/fstab.txt", format!("{fstab}{mountinfo}"))];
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
        for (no_redact, b) in both_reports(
            &t,
            Args {
                attach,
                ..Args::default()
            },
        ) {
            assert_gone(&b.text, &secrets);
            assert_gone(&b.terminal, &secrets);
            // The control: fstab's lines are in the report, a network mount's
            // type, source and mount point kept, its options left out.  The
            // source's server is a pseudonym in a redacted one.
            assert_eq!(b.text.contains("//nas/"), no_redact, "{}", b.text);
            assert_eq!(b.text.contains("10.0.0.5"), no_redact, "{}", b.text);
            let (nas, ceph) = if no_redact {
                ("nas", "10.0.0.5")
            } else {
                ("host1", "address1")
            };
            let entry = |spec: &str, file: &str, ty: &str| {
                format!(
                    "\"spec\": \"{spec}\",\n        \"file\": \"{file}\",\n        \"type\": \"{ty}\",\n        \"options\": \"<mount-options>\""
                )
            };
            assert_has(
                &b.text,
                &[
                    &entry(&format!("//{nas}/s0"), "/mnt/a", "cifs"),
                    &entry(&format!("{ceph}:6789:/"), "/mnt/d", "ceph"),
                    // Another mount's options: only the values go, each to its
                    // `,`.
                    "\"options\": \"pass=<password>,secret=<password>,allow_other\"",
                    // The attached file's lines, as text.
                    &format!("//{nas}/s0 /mnt/a cifs <mount-options> 0 0\n"),
                    &format!("{ceph}:6789:/ /mnt/d ceph <mount-options> 0 0\n"),
                    &format!("#//{nas}/s8 /mnt/h cifs <mount-options> 0 0\n"),
                    &format!(
                        "40 1 0:50 / /mnt/a <mount-options> - cifs //{nas}/s0 <mount-options>\n"
                    ),
                    &format!(
                        "41 1 0:51 / /mnt/d <mount-options> shared:9 - ceph {ceph}:6789:/ <mount-options>\n"
                    ),
                    "/srv/enc /mnt/g fuse.gocryptfs pass=<password>,secret=<password>,allow_other 0 0\n",
                ],
            );
            // fstab's six network lines (the commented-out one isn't an
            // entry) and mountinfo's two, whose super_options go too.
            for (key, count) in [("super_options", 2), ("options", 8)] {
                let hidden = format!("\"{key}\": \"<mount-options>\"");
                assert_eq!(b.text.matches(&hidden).count(), count, "{key}:\n{}", b.text);
            }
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
        let t = rescue("report-bug-addresses");
        t.file("/etc/mdadm/mdadm.conf", "MAILADDR zelda@example.org\n");
        let said = "Fatal: Head \"http://tower:8000/config\": dial tcp 203.0.113.9:8000: refused\n\
                    dial tcp: lookup tower on 198.51.100.7:53: no such host\n\
                    repository is already locked by PID 4711 on oldbox by ganon (UID 1000, GID 1000)\n";
        let run = failed_run("/", &["l.json", "--repo", "rest:http://tower:8000/"]);
        let denied = "rustic: http://tower:8000/keys: 401, ask zelda@example.org\n";
        record(&t, run.set("stderr", denied));
        let a = Args {
            stderr: vec![given(&t, "/root/err.txt", said)],
            attach: vec![given(
                &t,
                "/root/notes.txt",
                "To: link@example.net\nssh ganon@198.51.100.7\n",
            )],
            ..Args::default()
        };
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
        for (no_redact, b) in both_reports(&t, a) {
            if no_redact {
                assert_has(&b.text, &names);
            } else {
                assert_gone(&b.text, &names);
                assert_has(&b.terminal, &["zelda@example.org -> address"]);
            }
            assert_gone(&b.terminal, &["Still in the file"]);
        }
    }

    /// A password with an '@' in it (a URL's, a mount option's, LILO's) is
    /// no address or login name to name on the terminal; nor is what
    /// stands in its place.
    #[test]
    fn passwords_are_no_names() {
        let dump = crate::json::parse(
            r#"{"os": {"id": "debian"}, "boot": {"lilo": {"options": ["password=my ab@cd.example"]}},
                "storage": {"fstab": [{"spec": "//nas/a", "file": "/mnt/a", "type": "cifs", "options": "username=u,password=ef@gh.example"}]}}"#,
        )
        .unwrap();
        let r = learned(|c| {
            c.learn(&dump);
            for repo in [
                "rest:https://zelda:s3cret@nas.example.org/x",
                "sftp://ganon:pwpw@tower:/r",
                "rest:https://zelda:pa ss@nas.example.org/r",
            ] {
                learn_flag(c, "--repo", repo);
            }
            c.learn_text(
                "get https://zelda:t0ken@github.com/x\n{\"password\": \"ij\\\"kl@mn.example\"}\n",
            );
        });
        let shown: Vec<&str> = names(&r)
            .into_iter()
            .filter(|(kind, _)| *kind != Kind::Secret)
            .map(|(_, name)| name)
            .collect();
        for name in ["zelda", "ganon", "tower", "nas.example.org"] {
            assert!(shown.contains(&name), "{name}: {shown:?}");
        }
        assert_gone(
            &shown.join("\n"),
            &[
                "ab@", "cd.ex", "ef@", "gh.ex", "s3cret", "pwpw", "ss@", "t0ken", "kl@", "mn.ex",
                "REDACTED",
            ],
        );
        // The terminal's list (`build`) has the repositories, no password.
        let shown = load::plan::text_repo_redacted(&r.summary(true)).into_owned();
        assert_gone(&shown, &["s3cret", "pwpw", "pa ss"]);
        assert_has(
            &shown,
            &["rest:https://zelda:REDACTED@nas.example.org/r -> "],
        );
        let text = r.text("sftp://ganon:pwpw@tower:/r https://zelda:x@github.com/y");
        assert_eq!(text.matches("REDACTED").count(), 2, "{text}");
    }

    /// slackware15's dump, with a password in lilo.conf's global items and one in
    /// its image's.
    fn lilo_password_layout() -> String {
        let mut layout = include_str!("../tests/corpus/slackware15/src.json").to_string();
        for (item, with_password) in [
            (
                "\"disk=/dev/vda\",",
                "\"password=s3cret\", \"disk=/dev/vda\",",
            ),
            (
                "\"label=Linux\",",
                "\"label=Linux\", \"password=my img pass\",",
            ),
        ] {
            assert!(layout.contains(item));
            layout = layout.replacen(item, with_password, 1);
        }
        layout
    }

    /// A LILO password reaches no report: not by the layout's boot.lilo
    /// options (`lilo_password_layout`), the plan's copy of lilo.conf, nor a
    /// log that holds the copy (one an older bko-holt wrote), --no-redact or not
    /// (`RustAudit1` HD1-01).
    #[test]
    fn lilo_passwords_reach_no_report() {
        let t = rescue("report-bug-lilo-password");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "41943040\n")
            .file("/root/layout.json", lilo_password_layout());
        record(
            &t,
            failed_run("/root", &["layout.json", "--map", "vda=vdb"]),
        );
        let copy = "cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\npassword=\"s3cret\"\nimage=\"/boot/vmlinuz\"\n  password=\"my img pass\"\nEOF\n";
        t.file(&format!("{RUN_DIR}/log/load.log"), copy)
            .file("/var/log/bko-holt/load.log", copy);
        for (_, b) in both_reports(&t, Args::default()) {
            assert_gone(&b.text, &["s3cret", "img pass"]);
            assert_gone(&b.terminal, &["s3cret", "img pass"]);
            let hidden = "\npassword=\"<password>\"\n";
            let plan = body(&b.text, "plan for that run");
            assert_has(plan, &["lilo.conf.bko-holt <<'EOF'\n", hidden]);
            assert_has(&b.text, &["\"password=<password>\""]);
            let log = body(&b.text, "log: /var/log/bko-holt/load.log");
            let start = "cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'";
            assert!(log.starts_with(&format!("{start}{hidden}")), "{log}");
        }
    }

    // ---- the proof -----------------------------------------------------------

    #[test]
    fn the_sample_layouts_plan_the_same_redacted() {
        let sample = load::layout::sample::bios_mbr();
        let (identifiers, lines) = check_plan(&sample).unwrap();
        let (_, r) = crate::redact::redact(&crate::json::parse(&sample).unwrap());
        assert_eq!(identifiers, r.entries.len());
        assert!(lines > 100, "{lines}");
        // Names that the plan quotes, for the shell or sfdisk; one with a line's
        // end in it.
        for (from, to) in [
            ("\"label\": null", r#""label": "a b\"c'd""#),
            ("\"deb13\"", r#""zelda\nnavi""#),
        ] {
            assert!(sample.contains(from));
            check_plan(&sample.replace(from, to)).unwrap();
        }
        // LILO's passwords, which never map back.
        check_plan(&lilo_password_layout()).unwrap();
    }

    /// Load's plan of DUMP on a rescue system of the architecture MACHINE with
    /// rustic-bko, a blank disk of SIZE bytes in sectors of SECTOR for each of
    /// DUMP's that has a name, and the tools the plan asks for.
    fn plan_of(dump: &Value, machine: &str, size: u64, sector: u32) -> String {
        let t = Tree::new("report-bug-plan-lines");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file("/proc/sys/kernel/arch", format!("{machine}\n"))
            .file("/usr/sbin/rustic-bko", "");
        let mut args = s(&["layout.json", "--repo", "/srv/bko-repo"]);
        let disks = dump.arr_at(&["storage", "disks"]).iter();
        let named = disks.filter_map(|disk| disk.get_str("name"));
        for (name, (target, number)) in named.zip([("sdq", "8:0"), ("sdr", "8:16")]) {
            t.disk(target, number, &[], sector).file(
                &format!("/sys/block/{target}/size"),
                format!("{}\n", size / 512),
            );
            args.extend(["--map".to_string(), format!("{name}={target}")]);
        }
        let Ok(Parsed::Run(o)) = load::parse_args(&args) else {
            panic!("load refuses {args:?}")
        };
        let plan = || {
            let version = ("/usr/sbin/rustic-bko --version", "rustic 1+backotter.1\n");
            let runner = FakeRunner::default().with(version.0, version.1);
            let sys = Sys::new(t.root(), Box::new(runner), true);
            load::run(&o, &dump.pretty(), &sys).1
        };
        for line in plan().lines() {
            if let Some((tool, _)) = line.split_once(" isn't installed here") {
                let name = tool.rsplit([' ', '/']).next().unwrap();
                t.file(&format!("/usr/sbin/{name}"), "");
            }
        }
        plan()
    }

    /// The proof's rescue system is one the dump can be restored on, so that the
    /// plan has no Problem for want of it: the dump's own architecture, a disk
    /// of its size with its sectors for each that has a name, and the tools.
    #[test]
    fn the_proofs_rescue_system_suits_the_dump() {
        let sample = crate::json::parse(&load::layout::sample::bios_mbr()).unwrap();
        let with = |key: &str, value: u64| {
            let mut dump = sample.clone();
            let disk = dump.at_mut(&["storage", "disks", "0"]).unwrap();
            disk.put(key, value);
            dump
        };
        // Two more disks with nothing on them, the first without a name.
        let mut more = sample.clone();
        let disks = more.at_mut(&["storage", "disks"]).unwrap();
        let Value::Arr(disks) = disks else {
            unreachable!()
        };
        let mut blank = disks[0].clone();
        blank.put("partitions", Vec::<Value>::new());
        for name in [Value::Null, "vdc".into()] {
            blank.put("name", name);
            disks.push(blank.clone());
        }
        // Tiny Hat's 32-bit image, which the 64-bit rescue image restores.
        let tiny_hat = include_str!("../tests/corpus/tinyhat64/src.json");
        let mut tiny_hat = crate::json::parse(tiny_hat).unwrap();
        for (path, value) in [
            (&["os", "machine"][..], "i686".into()),
            (
                &["boot", "tinyhat", "boot", "arch_cfg", "arch"],
                "i686".into(),
            ),
            (&["boot", "tinyhat", "live"], false.into()),
        ] {
            *tiny_hat.at_mut(path).unwrap() = value;
        }
        let arm64 = include_str!("../tests/corpus/debian13-arm64/src.json");
        let arm64 = crate::json::parse(arm64).unwrap();
        for (what, dump, machine, sector) in [
            ("the sample", sample.clone(), "x86_64", 512),
            ("a larger disk", with("size_bytes", 1 << 35), "x86_64", 512),
            (
                "4 KiB sectors",
                with("logical_sector_size", 4096),
                "x86_64",
                4096,
            ),
            ("three disks", more, "x86_64", 512),
            ("ARM64", arm64, "aarch64", 512),
            ("32-bit", tiny_hat, "x86_64", 512),
        ] {
            let (_, lines) = check_plan(&dump.pretty()).unwrap_or_else(|e| panic!("{what}: {e}"));
            let size = dump.u64_at(&["storage", "disks", "0", "size_bytes"]);
            let size = size.unwrap();
            let count = |machine, size, sector| {
                let plan = plan_of(&dump, machine, size, sector);
                plan.lines().count()
            };
            assert_eq!(lines, count(machine, size, sector), "{what}");
            // The plan says what doesn't suit it.
            let other = if machine == "x86_64" {
                "aarch64"
            } else {
                "x86_64"
            };
            for (machine, size, sector) in [
                (other, size, sector),
                (machine, size / 2, sector),
                (machine, size, 4608 - sector),
            ] {
                assert_ne!(lines, count(machine, size, sector), "{what}");
            }
        }
        // A dump that doesn't say them: 16 GiB, in sectors of 512 bytes.
        for key in ["size_bytes", "logical_sector_size"] {
            let mut dump = sample.clone();
            let disk = dump.at_mut(&["storage", "disks", "0"]).unwrap();
            disk.put(key, Value::Null);
            let (_, lines) = check_plan(&dump.pretty()).unwrap_or_else(|e| panic!("{key}: {e}"));
            let plan = plan_of(&dump, "x86_64", 1 << 34, 512);
            assert_eq!(lines, plan.lines().count(), "{key}");
        }
    }

    /// A developer's machine: the path of the program itself, which the plan
    /// names, has the dump's hostname in it.
    #[test]
    fn the_programs_own_path_is_no_leak() {
        let exe = std::env::current_exe().unwrap();
        // One long enough to be replaced wherever it stands.
        let mut names = exe.iter().rev().filter_map(|name| name.to_str());
        let name = names.find(|name| name.len() > 6).unwrap();
        let sample = load::layout::sample::bios_mbr();
        check_plan(&sample.replace("\"deb13\"", &format!("{name:?}"))).unwrap();
    }

    /// debian13-arm64's dump, with VALUE put at PATH.
    fn arm64_dump(path: &[&str], value: impl Into<Value>) -> Value {
        let dump = include_str!("../tests/corpus/debian13-arm64/src.json");
        let mut dump = crate::json::parse(dump).unwrap();
        *dump.at_mut(path).unwrap() = value.into();
        dump
    }

    /// Lines that hold a name's stand-in in another form are the same: a
    /// load option's optional data as printf's octal escapes (an odd length)
    /// or --unicode text (an even one), which of them it is changed by the
    /// stand-in (an Arabic name), and NULs at its end, which --unicode drops.
    #[test]
    fn names_in_efi_optional_data_pass_the_proof() {
        let label_at = [
            "storage",
            "disks",
            "0",
            "partitions",
            "3",
            "content",
            "label",
        ];
        for (label, data, printf) in [
            ("Fotos", "root=LABEL=Fotos ro", true),
            ("Fotos", "root=LABEL=Fotos rw ", false),
            ("Holidays2026", "root=LABEL=Holidays2026\0", false),
            ("بيانات", "hostname=بيانات ro", true),
            ("بيانات", "hostname=بيانات ro\0\0", true),
        ] {
            let mut dump = arm64_dump(&label_at, label);
            let entry = dump.at_mut(&["boot", "efi", "entries", "3"]).unwrap();
            let option = entry.get_str("load_option_hex").unwrap().to_string();
            let option = option + &crate::bytes::hex(data.as_bytes());
            entry.put("load_option_hex", option);
            entry.put("optional_data_bytes", data.len());
            let text = dump.pretty();
            let (_, lines) = check_plan(&text).unwrap_or_else(|e| panic!("{data:?}: {e}"));
            assert!(lines > 100, "{data:?}: {lines}");
            // The case is what it says.
            let Ok(Parsed::Run(o)) = load::parse_args(&s(&["l.json", "--map", "vda=vdb"])) else {
                unreachable!()
            };
            let t = rescue_with_vdb("report-bug-optional-data");
            t.file("/proc/sys/kernel/arch", "aarch64\n");
            let (_, plan, _) = load::run(&o, &text, &system(&t));
            assert_eq!(plan.contains(" --append-binary-args "), printf, "{data:?}");
            assert_eq!(plan.contains(" --unicode "), !printf, "{data:?}");
        }
    }

    /// The two ways load gives efibootmgr a UEFI entry's optional data, each as
    /// its bytes, with nothing left of the file that one of them writes first.
    #[test]
    fn optional_data_as_bytes_whichever_way_it_is_given() {
        let write = |octal: &str, file: &str| {
            let script = format!("printf '{octal}' > {file}");
            format!("sh -c {}\n", load::shell_quote(&script))
        };
        let entry = |given: &str| format!("efibootmgr -L x {given} -l y\n");
        let from = |file: &str| entry(&format!("--append-binary-args {file}"));
        let bytes = |octal: &str| entry(&format!("--optional-data '{octal}'"));
        let (one, two) = ("/run/efi-optional-data-1", "/run/efi-optional-data-2");
        let quoted = "'/run/a b/efi-optional-data-1'";
        for (what, plan, want) in [
            (
                "text",
                entry("--unicode 'a b'"),
                bytes(r"\141\000\040\000\142\000"),
            ),
            (
                "a file, with the comment before it",
                ["a\n# UEFI entry 1\n", &write(r"\101", one), &from(one)].concat(),
                "a\n".to_string() + &bytes(r"\101"),
            ),
            (
                "two entries, each with its own file",
                [
                    write(r"\101", one),
                    write(r"\102", two),
                    from(two),
                    from(one),
                ]
                .concat(),
                bytes(r"\102") + &bytes(r"\101"),
            ),
            (
                "a file's name in quotes",
                write(r"\101", quoted) + &from(quoted),
                bytes(r"\101"),
            ),
            (
                "NUL pairs at the end",
                write(r"\141\142\000\000\000\000", one) + &from(one),
                bytes(r"\141\142"),
            ),
            (
                "an odd length, which is no text",
                write(r"\162\000\000", one) + &from(one),
                bytes(r"\162\000\000"),
            ),
            ("NULs only", write(r"\000\000", one) + &from(one), bytes("")),
        ] {
            assert_eq!(efi_optional_data_as_bytes(&plan), want, "{what}");
        }
        // Left as they are: other commands and comments, another file, and what
        // isn't three octal digits a byte.
        for plan in [
            "echo efibootmgr --unicode x\n".to_string(),
            "# UEFI entry 1\nx\n".into(),
            write(r"\101", "/run/other"),
            write(r"\101\14", one),
            write(r"\101x102", one),
            write(r"\+14", one),
            write(r"\189", one),
            write(r"\777", one) + &from(one),
        ] {
            assert_eq!(efi_optional_data_as_bytes(&plan), plan);
        }
    }

    #[test]
    fn what_check_plan_refuses() {
        use CheckPlanFailure as F;
        let sample = |at: &[&str], value: &str| {
            let mut dump = crate::json::parse(&load::layout::sample::bios_mbr()).unwrap();
            *dump.at_mut(at).unwrap() = value.into();
            dump.pretty()
        };
        let label = [
            "storage",
            "disks",
            "0",
            "partitions",
            "2",
            "content",
            "label",
        ];
        let not_json = crate::json::parse("{").unwrap_err().message;
        // Half of a comment's line isn't one: that line is named, not the ones
        // before it where the first label is quoted, which are the same.
        let newline =
            sample(&label, "x\ny").replacen("\"label\": null", r#""label": "zelda's""#, 1);
        // A name that is a pseudonym's too, in an entry with optional data.
        let path = ["boot", "efi", "entries", "2", "device_path", "0"];
        let mut user1 = arm64_dump(&path, "user1");
        let entry = user1.at_mut(&path[..4]).unwrap();
        let option = entry.get_str("load_option_hex").unwrap().to_string() + &"41".repeat(40);
        entry.put("load_option_hex", option.as_str());
        entry.put("optional_data_bytes", 40u64);
        for (dump, kind, class, detail) in [
            ("{".into(), F::NotJson, "not JSON", format!(": {not_json}")),
            (
                user1.pretty(),
                F::MapBack,
                "the redacted dump doesn't map back to the original",
                ": /boot/efi/entries/2/load_option_hex: byte ".into(),
            ),
            (
                sample(&["os", "version_id"], "/home/zelda/x"),
                F::LeftInDump,
                "left in the redacted dump",
                ": [\"/home/zelda\"]".into(),
            ),
            (
                sample(&["storage", "disks", "0", "name"], ""),
                F::LoadArgs,
                "load's arguments",
                " [\"layout.json\", \"--map\", \"=sdq\", \"--repo\", \"/srv/bko-repo\"]: Err(\""
                    .into(),
            ),
            (
                newline.clone(),
                F::PlanDiffers,
                "the plan of the redacted dump differs",
                ": line ".into(),
            ),
            // A server's name that is a device of the plan's.
            (
                sample(&["host", "hostname"], "/dev/sdq"),
                F::LeftInPlan,
                "left in the redacted dump's plan",
                ": [\"/dev/sdq\"]".into(),
            ),
        ] {
            let e = check_plan(&dump).unwrap_err();
            assert_eq!((e.kind, kind.class()), (kind, class));
            assert_eq!(
                kind.is_leak(),
                [F::LeftInDump, F::LeftInPlan].contains(&kind)
            );
            assert_eq!(e.to_string(), e.message);
            // The rest of these three is the dump's or load's.
            let rest = e.message.strip_prefix(&format!("{class}{detail}"));
            let rest = rest.unwrap_or_else(|| panic!("{e}"));
            match kind {
                F::MapBack => {
                    // The original's bytes come second (of the hexadecimal text
                    // read as base64, like any blob).
                    let blob = crate::bytes::unbase64(&option).unwrap();
                    let blob = crate::bytes::hex(&blob);
                    let (back, orig) = rest.rsplit_once(" vs ").unwrap();
                    let back = back.rsplit(' ').next().unwrap();
                    assert!(blob.contains(orig) && !blob.contains(back), "{e}");
                }
                F::LoadArgs => assert!(rest.ends_with("\")"), "{e}"),
                F::PlanDiffers => {
                    let plan = plan_of(
                        &crate::json::parse(&newline).unwrap(),
                        "x86_64",
                        1 << 34,
                        512,
                    );
                    let at = plan.lines().position(|line| line == "# y\"").unwrap() + 1;
                    let lines =
                        format!(r##"{at}: "y\"" (redacted, mapped back) vs "# y\"" (original)"##);
                    assert_eq!(rest, lines);
                }
                _ => assert_eq!(rest, ""),
            }
        }
    }

    /// As many lines, in another order: the first that differs is named.
    #[test]
    fn a_plan_in_another_order_is_a_failure() {
        let e = check_plan(&two_users_datasets()).unwrap_err();
        assert_eq!(e.kind, CheckPlanFailure::PlanDiffers);
        let (back, orig) = e
            .message
            .split_once(" (redacted, mapped back) vs ")
            .unwrap();
        assert!(orig.ends_with("\" (original)"), "{e}");
        assert!(
            back.contains("USERDATA/zelda_") && orig.contains("USERDATA/alice_"),
            "{e}"
        );
    }

    /// `check_plan` refuses a dump whose redaction leaves an address: here
    /// in a field of os-release, which are kept as they are.
    #[test]
    fn an_address_left_in_a_dump_is_a_failure() {
        let mut dump = crate::json::parse(&load::layout::sample::bios_mbr()).unwrap();
        dump.get_mut("os")
            .unwrap()
            .put("id_like", "zelda@example.org");
        let e = check_plan(&dump.pretty()).unwrap_err();
        assert_eq!(e.kind, CheckPlanFailure::LeftInDump);
        assert_eq!(
            e.message,
            "left in the redacted dump: [\"zelda@example.org\", \"zelda@example.org\"]"
        );
    }

    #[test]
    fn value_diff_names_the_first_difference() {
        let blob = |at: usize| {
            let mut bytes: Vec<u8> = (0..60).collect();
            bytes[at] = 0xff;
            crate::bytes::base64(&bytes)
        };
        let diff = |a: &str, b: &str| {
            let parse = |text: &str| crate::json::parse(text).unwrap();
            value_diff(&parse(a), &parse(b), "")
        };
        for (a, b, want) in [
            (
                r#"{"a": [1, {"b": 2}]}"#,
                r#"{"a": [1, {"b": 3}]}"#,
                "/a/1/b: 2 vs 3",
            ),
            (
                r#"{"a": 1, "b": 1}"#,
                r#"{"a": 1, "c": 2}"#,
                ": key \"b\" vs \"c\"",
            ),
            (r#"{"a": [1, 2]}"#, r#"{"a": [1]}"#, "/a: [1,2] vs [1]"),
            (
                r#"{"a": {}}"#,
                r#"{"a": {"b": null}}"#,
                "/a: {} vs {\"b\":null}",
            ),
            (r#"["x", "y"]"#, r#"["x", null]"#, "/1: \"y\" vs null"),
            ("1", "2", ": 1 vs 2"),
            // Base64 of one length, but no blob by its key.
            (
                r#"{"a": "QUJD"}"#,
                r#"{"a": "QUJE"}"#,
                "/a: \"QUJD\" vs \"QUJE\"",
            ),
            // Blobs of two lengths.
            (
                r#"{"b64": "QUJD"}"#,
                r#"{"b64": "QUI="}"#,
                "/b64: \"QUJD\" vs \"QUI=\"",
            ),
        ] {
            assert_eq!(diff(a, b).as_deref(), Some(want));
            assert_eq!(diff(a, a), None);
        }
        // A blob's bytes, from 8 before the first that differs.
        let (a, b) = (Value::from(blob(20)), Value::from(blob(30)));
        let near = "0c0d0e0f10111213ff15161718191a1b1c1d1e1f202122232425262728292a2b";
        assert_eq!(
            value_diff(&a, &b, "/x/esp_b64"),
            Some(format!(
                "/x/esp_b64: byte 20 of 60: {near} vs {}",
                near.replace("ff", "14").replace("1e", "ff")
            ))
        );
        // Fewer than 8 before it: from the start.
        let start = value_diff(&Value::from(blob(3)), &a, "/x/esp_b64").unwrap();
        assert!(
            start.starts_with("/x/esp_b64: byte 3 of 60: 000102ff0405"),
            "{start}"
        );
    }

    #[test]
    fn value_diff_clips_a_long_string_by_chars() {
        // Byte 200 falls inside the é and inside the crab.
        let a = Value::from("a".repeat(199) + "é-alpha");
        let b = Value::from("b".repeat(198) + "🦀-beta");
        let (a200, b200) = ("a".repeat(199) + "é", "b".repeat(198) + "🦀-");
        assert_eq!(
            value_diff(&a, &b, "/label"),
            Some(format!("/label: {a200:?} vs {b200:?}"))
        );
        assert_eq!(value_diff(&a, &a, "/label"), None);
        // Another value, as JSON.
        let list = Value::from(vec![a]);
        assert_eq!(
            value_diff(&list, &Value::Null, "/label"),
            Some(format!("/label: [\"{} vs null", "a".repeat(198)))
        );
    }

    #[test]
    fn lines_are_sorted_for_comparing() {
        assert_eq!(sorted_lines("b\na\n\nb"), ["", "a", "b", "b"]);
    }
}
