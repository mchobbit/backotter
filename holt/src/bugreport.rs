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
use crate::redact::address::{self, Address, addresses};
use crate::redact::{Collector, Passwords, Redactor};
use crate::sys::{FakeRunner, Sys};
use std::fmt::Write as _;
use std::process::ExitCode;

/// Where issues go: in the help, its last line and the report hint
/// (main.rs) alike.
pub const ISSUES: &str = "https://github.com/mchobbit/backotter/issues";

/// Where `load` records its last run, for this command to find.
pub const LAST_RUN: &str = "last-load.json";

/// Lines kept from each log.
const LOG_LINES: usize = 3000;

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
(its server, with the names in its certificate, its login name and folder
too), password-file and ssh-key path gets a pseudonym (host-1, label2,
bc000000-...-0003), the same one everywhere in the file, so references
still resolve.  So do the server and the login name in a network mount, a
URL, USER@HOST:/PATH and restic's and ssh's messages.  A repository's name
that is one of the report's own words too (a login restic, a folder
partitions) stays where it is that word.  Sizes, offsets, feature flags,
types and the device topology stay as they are.  It prints what it
redacted, what it kept, what still looks like an e-mail or IP address, and
the file's path.  Read the file before you attach it: it is plain text, and
a name with nothing around it to say what it is (a person's in a comment)
stays as it is (--strip-file replaces it).  The value of a
password=, password2=, pass=, pass2=, passwd=, passphrase= or secret=
item (LILO's lilo.conf, a mount's options; also as --KEY VALUE and
\"KEY\": \"VALUE\") and a URL's password are <password> or REDACTED
everywhere in the file, and a network mount's options (cifs, smb3, smbfs,
ceph, davfs, sshfs, curlftpfs, ncpfs) are <mount-options> in fstab's,
mountinfo's and findmnt's lines and a mount command's -o, --no-redact or
not.  load's output and log hide the same.  In the load run's command line
the value of a flag load doesn't know and a second layout file are
REDACTED too: each may be a password.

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

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub output: Option<String>,
    pub stderr: Vec<String>,
    /// --attach FILE: bko-rescue's files (its events, the last plan and
    /// status documents, its log), included as --stderr's are.
    pub attach: Vec<String>,
    /// --strip-file FILE: strings, one a line, to strip wherever they are.
    pub strip_files: Vec<String>,
    pub no_redact: bool,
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

pub fn parse_args(args: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        let mut value = |flag: &str| {
            debug_assert!(
                VALUE_FLAGS.contains(&flag),
                "{flag} takes a value: add it to VALUE_FLAGS"
            );
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match x.as_str() {
            "-h" | "--help" => return Ok(None),
            "--output" | "-o" => a.output = Some(value(x)?),
            "--stderr" => a.stderr.push(value(x)?),
            "--attach" => a.attach.push(value(x)?),
            "--strip-file" => a.strip_files.push(value(x)?),
            "--no-redact" => a.no_redact = true,
            "--sysroot" => a.sysroot = Some(value(x)?),
            "--" => {
                a.load_args = Some(it.cloned().collect());
                break;
            }
            other => {
                return Err(format!(
                    "unknown argument {other:?} (load's arguments go after --)"
                ));
            }
        }
    }
    Ok(Some(a))
}

pub fn main(args: &[String]) -> ExitCode {
    // The report is text for people: --json is refused, as a document
    // (holt-json.md, "Commands and flags"); beside --help, the help.
    if let Some(flag) = load::jsonout::find_json_flag(args, VALUE_FLAGS) {
        if load::jsonout::asks_for_help(args, VALUE_FLAGS) {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        let line = format!(
            "bko-holt report-bug: {flag}: the report is text for people; run it without --json"
        );
        load::jsonout::write_stdout(&load::jsonout::error_doc(
            2,
            load::jsonout::ErrorCode::JsonNotHere,
            &line,
        ));
        eprintln!("{line}");
        return ExitCode::from(2);
    }
    let a = match parse_args(args) {
        Ok(Some(a)) => a,
        Ok(None) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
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
        None => Sys::host(),
    };
    let now = crate::timestamp();
    let path = a.output.clone().unwrap_or_else(|| {
        format!(
            "bko-report-{}.txt",
            now.replace(['-', ':'], "")
                .replace('T', "-")
                .trim_end_matches('Z')
        )
    });
    // A dry run writes only a new file, so a device (or anything else that
    // is there) can't be written over.
    let new_only = load::jsonout::no_commit().is_some();
    if new_only && std::fs::symlink_metadata(&path).is_ok() {
        eprintln!("{}", load::jsonout::exists_refusal("report-bug", &path));
        return ExitCode::from(2);
    }
    // A link to a regular file is refused before the report is built (and
    // again as it is written, `write_report`).
    if !new_only && link_to_file(&path) {
        eprintln!("bko-holt report-bug: {path}: {}", link_refusal());
        return ExitCode::from(1);
    }
    // So is a regular file with other hard links (asked again of the
    // descriptor, `write_report`).
    if !new_only
        && std::fs::symlink_metadata(&path).is_ok_and(|l| {
            use std::os::unix::fs::MetadataExt;
            l.is_file() && l.nlink() > 1
        })
    {
        eprintln!(
            "bko-holt report-bug: {path}: {}",
            crate::snapcore::HARD_LINKED
        );
        return ExitCode::from(1);
    }
    let b = build(&sys, &a, &now);
    // 0600, and under sudo the invoking user's: they can attach it, no one
    // else can read it (a --no-redact one holds what redaction would hide).
    if let Err(e) = write_report(&path, &b.text, new_only) {
        eprintln!("bko-holt report-bug: {path}: {e}");
        return ExitCode::from(1);
    }
    for n in &b.notes {
        eprintln!("bko-holt report-bug: {n}");
    }
    print!("{}", b.terminal);
    let shown = std::fs::canonicalize(&path)
        .map(|p| p.display().to_string())
        .unwrap_or(path);
    println!("\nWrote {shown} ({} KiB).", b.text.len().div_ceil(1024));
    println!("Read it, then attach it to a new issue at {ISSUES}");
    ExitCode::SUCCESS
}

/// The report, and what to print on the terminal.
pub struct Bundle {
    pub text: String,
    /// What was redacted (with originals: the terminal only) and kept.
    pub terminal: String,
    /// Things that went wrong gathering it.
    pub notes: Vec<String>,
}

struct Part {
    title: String,
    body: Body,
}

enum Body {
    Text(String),
    Json(Value),
}

/// The last load run, from load's record or from `--`.
struct Run {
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
    let p = if path.starts_with('/') {
        sys.p(path)
    } else {
        std::path::PathBuf::from(path)
    };
    crate::bytes::read_bounded(&p, crate::LAYOUT_MAX)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// How much of the end of a --stderr file is read: far more than its last
/// `LOG_LINES` lines, which are what the report keeps.
const STDERR_TAIL_MAX: u64 = 16 << 20;

/// The end of the file at PATH, its last `STDERR_TAIL_MAX` bytes at most,
/// whole lines only: a line the cut split is left out, as its rest could
/// be a repository URL's password without the `SCHEME://` the report's
/// redaction looks for (ext-audit 006).
fn read_tail_lines(path: &str) -> std::io::Result<Vec<u8>> {
    let p = std::path::Path::new(path);
    let len = std::fs::metadata(p)?.len();
    // One byte more: the one before the cut, a newline when it split none.
    let mut b = crate::bytes::read_tail(p, STDERR_TAIL_MAX + 1)?;
    if len > STDERR_TAIL_MAX {
        let start = b.iter().position(|&x| x == b'\n').map_or(b.len(), |i| i + 1);
        b.drain(..start);
    }
    Ok(b)
}

fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= n {
        return text.to_string();
    }
    format!(
        "[... {} earlier lines left out ...]\n{}\n",
        lines.len() - n,
        lines[lines.len() - n..].join("\n")
    )
}

fn last_run(sys: &Sys, a: &Args) -> Option<Run> {
    if let Some(args) = &a.load_args {
        return Some(Run {
            source: "given after --".into(),
            args: args.clone(),
            cwd: None,
            exit: None,
            stderr: None,
            time: None,
            env_cap: None,
        });
    }
    let path = format!("{RUN_DIR}/{LAST_RUN}");
    let v = crate::json::parse(&sys.read(&path)?).ok()?;
    let args = v
        .get("args")?
        .as_array()?
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    Some(Run {
        source: path,
        args,
        cwd: v.get("cwd").and_then(Value::as_str).map(str::to_string),
        exit: v.get("exit").and_then(Value::as_u64),
        stderr: v.get("stderr").and_then(Value::as_str).map(str::to_string),
        time: v.get("time").and_then(Value::as_str).map(str::to_string),
        env_cap: v
            .get("archiver_threads_env")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=load::archcap::MAX).contains(n)),
    })
}

/// The last MAX bytes of TEXT at most, starting at a character boundary
/// (error output may hold multibyte UTF-8).
fn tail_bytes(text: &str, max: usize) -> &str {
    let mut i = text.len().saturating_sub(max);
    while !text.is_char_boundary(i) {
        i += 1;
    }
    &text[i..]
}

/// `bko-holt load` records each run (but not --sysroot ones or --help)
/// for `report-bug`.  It's in RAM, and failing to write it changes nothing.
pub fn record_load_run(args: &[String], exit: u8, stderr: &str) {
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
    let v = load_run_record(args, exit, stderr, &cwd, env_cap);
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(RUN_DIR);
        let _ = std::fs::set_permissions(RUN_DIR, std::fs::Permissions::from_mode(0o700));
    }
    let _ = write_private_file(&format!("{RUN_DIR}/{LAST_RUN}"), &v.pretty());
}

/// `record_load_run`'s document for a run of ARGS in CWD that exited EXIT
/// and wrote STDERR: the password of every repository URL in ARGS and
/// STDERR as `REDACTED` (`load::plan::text_repo_redacted`: text mode takes
/// `--repo rest:https://user:pass@host/`, and its failure may quote the
/// archiver's words), an address's in ARGS wherever it is (`Passwords`),
/// over more than one argument too (`joined_addresses`); STDERR's before it
/// is cut to its last 64 KiB, as a cut could leave a password's start the
/// redaction no longer sees.  An argument that is an address is redacted
/// whole first (`passwords_in`), as an unquoted word's redaction would stop
/// at a space or a `"` typed in its password, and to the last `@` that may
/// end that (`https://nas:80/a@b`, `redact::address`).  ENV_CAP: the archiver
/// thread cap `BKO_ARCHIVER_THREADS` named in the run's environment
/// (load/archcap.rs), as `archiver_threads_env`, so that report-bug's plan
/// of the run has it whatever report-bug's own environment says.
pub(crate) fn load_run_record(
    args: &[String],
    exit: u8,
    stderr: &str,
    cwd: &str,
    env_cap: Option<u32>,
) -> Value {
    let known = run_passwords(args);
    let red = |s: &str| known.hide_all(s);
    let red_arg = |a: &String| {
        let mut places = known.places(a);
        places.extend(passwords_in(a));
        red(&address::redacted(a, places))
    };
    let err = hide_refused(&red(stderr));
    let err = tail_bytes(&err, 65536);
    Obj::new()
        .set("format", "bko-holt-last-load")
        .set("time", crate::timestamp())
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("cwd", cwd)
        .set(
            "args",
            Value::Arr(
                joined_addresses(args)
                    .iter()
                    .map(|a| Value::Str(red_arg(a)))
                    .collect(),
            ),
        )
        .set("exit", u64::from(exit))
        .set("stderr", err)
        .set_some("archiver_threads_env", env_cap.map(u64::from))
        .build()
}

/// TEXT in the file at PATH, 0600; a PATH that isn't a regular file (a
/// device) keeps its mode.
fn write_private_file(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    if f.metadata()?.is_file() {
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    f.write_all(text.as_bytes())
}

/// The report's TEXT in the file at PATH.  A file this makes is 0600 and,
/// when root runs it under sudo, the invoking user's (`SUDO_UID` and
/// `SUDO_GID`), so they can attach it and no one else can read it.  A
/// regular file already there is made 0600 but keeps its owner: handing
/// root's existing files to the sudo user (--output /etc/passwd) would be
/// a way past sudo's rules.  A PATH that isn't a regular file (a device,
/// a FIFO, or a link to one) is written to as it is; a symbolic link to a
/// regular file is refused (HD4-03), and so is a descriptor of our own on
/// one (/dev/stdout redirected to a file: on Linux a link to it), and a
/// regular file with other hard links (the user's decision, 2026-12-06:
/// another name for it could be anyone's, and would read the report).
/// `NEW_ONLY` (a dry run): only a file this run makes is written, never one
/// that was there.
fn write_report(path: &str, text: &str, new_only: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    // O_EXCL first, which never follows a link in PATH's last place:
    // whether this run made the file decides whether it may be chowned.
    let (mut f, created) = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(f) => (f, true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !new_only => {
            // Something is there.  A link to a regular file (a name planted
            // in a shared directory, or a link to a shared file) is refused,
            // never truncated or made 0600 (HD4-03); a link to a device or
            // pipe (/dev/stdout -> /proc/self/fd/1, /dev/null) is written to
            // as before.  Opened without O_TRUNC: what was opened is checked
            // first, so a swap between the two looks is refused untouched.
            let l = std::fs::symlink_metadata(path)?;
            if link_to_file(path) {
                return Err(link_refusal());
            }
            let f = std::fs::OpenOptions::new().write(true).open(path)?;
            let m = f.metadata()?;
            // Only a regular file is held to what was looked at: opening
            // /dev/stdout or /dev/fd/N on the BSDs and illumos gives a copy
            // of the descriptor, whose (dev, ino) is the pipe's or the
            // terminal's, never the /dev node's; a device or pipe is
            // written as it is anyway.
            if m.is_file() {
                // A regular file only as PATH itself, never through a link
                // or a name swapped while it was opened.
                if l.file_type().is_symlink() || (m.dev(), m.ino()) != (l.dev(), l.ino()) {
                    return Err(not_itself());
                }
                // Its link count from the descriptor: not truncated, not
                // made 0600.
                if m.nlink() > 1 {
                    return Err(std::io::Error::other(crate::snapcore::HARD_LINKED));
                }
                f.set_len(0)?;
            }
            (f, false)
        }
        Err(e) => return Err(e),
    };
    if f.metadata()?.is_file() {
        // Made by this run or PATH's own regular file: 0600 either way (the
        // report may hold what redaction would hide).  A device keeps its mode.
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        let (uid, gid) = (
            std::env::var("SUDO_UID").ok(),
            std::env::var("SUDO_GID").ok(),
        );
        if let Some((u, g)) =
            report_owner(created, crate::sys::euid(), uid.as_deref(), gid.as_deref())
        {
            if let Err(e) = std::os::unix::fs::fchown(&f, Some(u), g) {
                eprintln!(
                    "bko-holt report-bug: {path}: can't give it to uid {u} ({e}): it stays root's"
                );
            }
        }
    }
    f.write_all(text.as_bytes())
}

/// PATH is a symbolic link to a regular file (HD4-03).
fn link_to_file(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|l| l.file_type().is_symlink())
        && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// `write_report`'s refusal of a symbolic link to a regular file.
fn link_refusal() -> std::io::Error {
    std::io::Error::other(
        "a symbolic link to a regular file: not written through (give the file itself, or a new name)",
    )
}

/// `write_report`'s refusal of a regular file opened that isn't PATH
/// itself: a name swapped between the look and the open, or (on the BSDs
/// and illumos) /dev/stdout or /dev/fd/N with that descriptor on a file.
fn not_itself() -> std::io::Error {
    std::io::Error::other(
        "it opened a regular file that isn't this name's own (a link, a name swapped while being opened, or a descriptor redirected to a file): not written",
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
    if !created || euid != 0 {
        return None;
    }
    let uid: u32 = sudo_uid?.trim().parse().ok().filter(|&u| u != 0)?;
    Some((uid, sudo_gid.and_then(|g| g.trim().parse().ok())))
}

/// Above this many base64 characters, a dump's boot-area or ESP image is
/// left out of the report (its size and CRC-32 stay): such images are
/// almost all of a report's bytes, and the plan and status sections already
/// ran on the whole layout.
const BLOB_MAX: usize = 4096;

/// V with every base64 image longer than `BLOB_MAX` replaced: KEY becomes
/// `KEY_omitted`, {"bytes", "crc32"}.  `load` refuses a layout that has one.
fn slim(v: &Value) -> Value {
    match v {
        Value::Obj(kv) => Value::Obj(
            kv.iter()
                .map(|(k, x)| match x {
                    Value::Str(b) if crate::redact::is_b64_key(k) && b.len() > BLOB_MAX => {
                        let raw = crate::bytes::unbase64(b).unwrap_or_default();
                        let crc = format!("{:08x}", crate::bytes::crc32(&raw));
                        (
                            format!("{k}{}", load::OMITTED),
                            Obj::new()
                                .set("bytes", raw.len() as u64)
                                .set("crc32", crc)
                                .build(),
                        )
                    }
                    _ => (k.clone(), slim(x)),
                })
                .collect(),
        ),
        Value::Arr(a) => Value::Arr(a.iter().map(slim).collect()),
        _ => v.clone(),
    }
}

/// Where a `BackOtter` rescue image keeps its marker (stick/marker.py).
const MARKERS: [&str; 3] = [
    "/.disk/backotter.json",
    "/boot/.disk/backotter.json",
    "/cdrom/.disk/backotter.json",
];

fn versions(sys: &Sys) -> (String, Vec<String>) {
    let mut s = format!("bko-holt      {}\n", env!("CARGO_PKG_VERSION"));
    let mut notes = Vec::new();
    for (prog, arg) in [("restic-bko", "version"), ("rustic-bko", "--version")] {
        let v = match load::plan::find(sys, prog) {
            Some(exe) => sys.run_file(&exe, &[arg]).map_or_else(
                || format!("{exe} {arg} failed"),
                |o| format!("{} ({exe})", o.trim()),
            ),
            None => "not installed here".to_string(),
        };
        s += &format!("{prog:<13} {v}\n");
    }
    // The image's root on the BSDs and illumos; Haiku's boot volume; the
    // Linux image's medium, which casper mounts on /cdrom.
    let marker = MARKERS.iter().find_map(|p| sys.read(p).map(|t| (p, t)));
    match marker {
        Some((p, t)) => match crate::json::parse(&t) {
            Ok(m) => {
                let pick = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
                let zfs = m.at(&["zfs", "version"]).cloned().unwrap_or(Value::Null);
                let short = Obj::new()
                    .set("image_id", pick("image_id"))
                    .set("built", pick("built"))
                    .set("platform", pick("platform"))
                    .set("base", pick("base"))
                    .set("kernel", pick("kernel"))
                    .set("zfs", zfs)
                    .build();
                s += &format!("image         {} ({p})\n", short.compact());
            }
            Err(_) => s += &format!("image         {p} isn't JSON\n"),
        },
        None => {
            s += "image         none: not running from a BackOtter rescue image (no .disk/backotter.json)\n";
        }
    }
    // As dump reads it: NetBSD, OpenBSD and Haiku have no os-release.
    let os = if crate::other::Family::current().is_some() {
        crate::other::os_release(sys)
    } else {
        crate::easyos::live_os(sys)
            .or_else(|| crate::puppy::live_os(sys))
            .or_else(|| crate::osrel::read(sys))
    };
    let osline = os.as_ref().map(|o| {
        format!(
            "{} ({} {})",
            o.get("PRETTY_NAME").unwrap_or("?"),
            o.get("ID").unwrap_or("?"),
            o.get("VERSION_ID").unwrap_or("?")
        )
    });
    s += &format!(
        "os            {}\n",
        osline.unwrap_or_else(|| "no os-release".into())
    );
    let un = sys
        .run("uname", &["-s", "-r", "-v", "-m"])
        .map(|o| o.trim().to_string());
    if un.is_none() {
        notes.push("uname -srvm failed; the kernel isn't in the report".into());
    }
    s += &format!("kernel        {}\n", un.unwrap_or_else(|| "?".into()));
    (s, notes)
}

/// The plan stage of a load run's arguments (whatever stage it ran), in
/// text mode: without `--commit`, `--through`/`--only` and their stage,
/// and a --json run's `--json` and `--expect-plan` (holt-json.md, "Bug
/// reports"), so the report's plan and status read as they do for a text
/// run.  A flag's value is kept as it is (`--snapshot --json` names a
/// snapshot).
fn plan_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--commit" => {}
            j if load::jsonout::is_json_flag(j) => {}
            "--through" | "--only" | "--expect-plan" => {
                it.next();
            }
            f if load::VALUE_FLAGS.contains(&f) => {
                out.push(a.clone());
                if let Some(v) = it.next() {
                    out.push(v.clone());
                }
            }
            _ => out.push(a.clone()),
        }
    }
    out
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

/// What an attached file teaches the Collector beyond its text: a
/// bko-holt document's disks (a plan's candidates and targets, a status's
/// targets: serials, WWIDs, by-id links and labels of this machine's disks,
/// which no dump may hold), and each event of an events file.
fn attached_values(text: &str) -> Vec<Value> {
    let ours = |v: &Value| {
        v.get("format")
            .and_then(Value::as_str)
            .is_some_and(|f| f.starts_with("bko-holt-"))
            || v.get("event").is_some()
    };
    if let Ok(v) = crate::json::parse(text) {
        return if ours(&v) { vec![v] } else { Vec::new() };
    }
    // Progress events hold figures only, and a long copy has thousands.
    text.lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .filter_map(|l| crate::json::parse(l).ok())
        .filter(|v| ours(v) && v.get("event").and_then(Value::as_str) != Some("progress"))
        .collect()
}

/// The flags whose value is a repository or a password file (or the file
/// that holds a rest-server's address, and the variable that names it to an
/// archiver step: crate::repofile): load's own
/// (a plan document's `args`) and the archiver's (its argv in a plan's
/// stages, in `cmd` and `failed` events, in a log's command lines).
const SECRET_FLAGS: [&str; 5] = [
    "--repo",
    "--repository",
    "--password-file",
    "--repo-file",
    crate::repofile::ENV,
];

/// The flags whose value is a key file's path: --wipe-secret's (the
/// caller's own key and password files), --ssh-key's and opendal's
/// `OPENDAL_KEY` (an sftp repository's key, crate::sftp).
const KEY_PATH_FLAGS: [&str; 3] = ["--wipe-secret", "--ssh-key", "OPENDAL_KEY"];

/// The variables an sftp repository's archiver steps run with whose value
/// says where the repository is (crate::sftp, `env`).
const SFTP_VARS: [&str; 3] = ["OPENDAL_ENDPOINT", "OPENDAL_ROOT", "OPENDAL_USER"];

/// A repository's folder on its server, learned as a secret (replaced
/// wherever it appears) when it is this long at least: a shorter one
/// (`/bko`) would take bko-holt's own paths with it, so it is replaced only
/// where it is said to be the folder (`short_root`, `learn_repo`).
const SFTP_ROOT_MIN: usize = 8;

/// A short sftp folder R, replaced only as opendal's `OPENDAL_ROOT`: in a
/// log's command line (`OPENDAL_ROOT=R`, shell-quoted as `Cmd::shell`
/// writes it) and in a plan's or an event's `env` pair (`["OPENDAL_ROOT",
/// "R"]`, compact or pretty, or `"R/"`).  A log line or plan step that
/// names it so would otherwise keep a folder named after a person or a
/// machine.
fn short_root(c: &mut Collector, r: &str) {
    let j = Value::Str(r.to_string()).compact();
    let j = j[1..j.len() - 1].to_string();
    let mut forms = vec![["OPENDAL_ROOT=".to_string(), load::shell_quote(r), String::new()]];
    for sep in [",", ", "] {
        for end in ["\"", "/\""] {
            forms.push([format!("\"OPENDAL_ROOT\"{sep}\""), j.clone(), end.to_string()]);
        }
    }
    c.learn_keyed(r, forms);
}

/// A repository's folder R on its server: whether it is replaced wherever
/// it appears, or is too short for that (`SFTP_ROOT_MIN`) or a word of
/// bko-holt's or the dump's (`partitions`); one with a letter that isn't
/// ASCII, or its %XX, is in no path of bko-holt's.
fn learn_root(c: &mut Collector, r: &str) -> bool {
    let anywhere = (r.len() >= SFTP_ROOT_MIN || !r.is_ascii() || r.contains('%'))
        && !c.own_word(r.trim_matches('/'));
    if anywhere {
        c.learn_secret(r);
    } else {
        short_root(c, r);
    }
    anywhere
}

/// Whether V is an address by its start; one that isn't, but can be read
/// as one, may be a password with a `:` and an `@` in it.
fn is_address(v: &str) -> bool {
    ["rest:", "sftp:", "http://", "https://", "ssh://"]
        .iter()
        .any(|p| v.starts_with(p))
        && !addresses(v).is_empty()
        || address::no_login(v).is_some() && address::option_passwords(v).is_empty()
}

/// A, an argument that is a flag, as its name and the value that is with
/// it, "" for none: `--FLAG=VALUE`, or a short one's `-pVALUE` (`-repo` is
/// load's with a dash too few).
fn flag_parts(a: &str) -> Option<(&str, &str)> {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let end = a.find(|c| !name(c)).unwrap_or(a.len());
    if end < 2 || !a.starts_with('-') {
        return None;
    }
    let short = !a.starts_with("--") && unknown_flag(&format!("-{}", &a[..end]));
    let (flag, value) = a.split_at(if short { 2 } else { end });
    // An address may begin with a `:` of its own.
    let value = value.strip_prefix(':').unwrap_or(value);
    Some((flag, value.trim_start_matches('=')))
}

/// What may be an address in A, an argument: A, or a flag's value in it.
fn value_in(a: &str) -> &str {
    flag_parts(a).map_or(a, |(_, value)| value)
}

/// Where in A, an argument, a password may be: in each way to read its
/// address, and as load's refusal and its rule for any text have it.
fn passwords_in(a: &str) -> Vec<(usize, usize)> {
    let value = value_in(a);
    let at = a.len() - value.len();
    let places = address::passwords(value).into_iter();
    let mut places: Vec<_> = places.map(|(from, to)| (at + from, at + to)).collect();
    let refused = address::refused(a).into_iter().collect();
    load::plan::url_passwords(a, refused, &mut places, Some(false))
}

/// ARGS as a line of the report has them: each with the password in its
/// address hidden by itself (`passwords_in`).
fn args_hidden(args: &[String]) -> Vec<String> {
    let hidden = |a: &String| address::redacted(a, passwords_in(a)).into_owned();
    args.iter().map(hidden).collect()
}

/// The passwords in REPO, an address: read all ways, by its login name and
/// server; a remote's option's, which has neither, by its name; and all that
/// is hidden in REPO (`passwords_in`) where a text has it as it is here.
fn learn_passwords(p: &mut Passwords, repo: &str) {
    for (name, password, after) in address::option_passwords(repo) {
        p.add_given(&format!("{name}="), &url_forms(password), after);
    }
    let places = address::joined(passwords_in(repo));
    let mut before = 0;
    for (i, &(from, to)) in places.iter().enumerate() {
        let next = places.get(i + 1).map_or(repo.len(), |next| next.0);
        p.add_given(
            &repo[before..from],
            &url_forms(&repo[from..to]),
            &repo[to..next],
        );
        before = to;
    }
    let all = addresses(repo);
    for a in all
        .iter()
        .filter(|a| !a.user.is_empty() || !a.server.is_empty())
    {
        if let Some(password) = a.password {
            let mut add = |password: &[String], part| {
                let (users, hosts) = (url_forms(a.user), server_forms(a.server));
                p.add(users, hosts, a.port, password, part);
            };
            add(&url_forms(password), false);
            let hidden = (password == "REDACTED").then_some(password);
            if let Some(part) = hidden.or_else(|| address::taken_for_server(password)) {
                // rustic-bko writes that server in lower case.
                let end = part.find(['/', '?', '#']).unwrap_or(0);
                let low = part[..end].to_lowercase() + &part[end..];
                add(&[url_forms(part), url_forms(&low)].concat(), true);
            }
        }
    }
}

/// The passwords in the addresses of a load run's ARGS.
fn run_passwords(args: &[String]) -> Passwords {
    fn add(p: &mut Passwords, args: &[String]) {
        for a in args {
            match command_words(a) {
                Some(words) => add(p, &words),
                None => learn_passwords(p, value_in(a)),
            }
        }
        for (first, last) in split_addresses(args) {
            let whole = args[first..=last].join(" ");
            learn_passwords(p, value_in(&whole));
        }
    }
    let mut p = Passwords::default();
    add(&mut p, args);
    p
}

/// Where in ARGS an address is that the shell split at the spaces in its
/// password, no quotes around it: its first argument, and its last, which
/// has the last `@`; for a remote's option (`pass=my pw:castle`), the last
/// that is no flag.  One with an `@` in its first (`zelda:p@ss w0rd@hyrule`)
/// may be whole, so only where load refuses ARGS.
fn split_addresses(args: &[String]) -> Vec<(usize, usize)> {
    let flag = |a: &&String| flag_parts(a).is_some_and(|(flag, _)| !unknown_flag(flag));
    (0..args.len())
        .filter(|&i| address::may_go_on(value_in(&args[i])))
        .filter(|&i| !args[i].contains('@') || load::parse_args(args).is_err())
        .filter_map(|i| {
            let rest = args[i + 1..].iter();
            let rest: Vec<_> = rest.take_while(|a| !flag(a) && !is_json(a)).collect();
            let option = !address::option_passwords(value_in(&args[i])).is_empty();
            let last = rest.iter().rposition(|a| option || a.contains('@'))?;
            Some((i, i + 1 + last))
        })
        .collect()
}

/// ARGS with each of those addresses whole in its first argument, its
/// password hidden, and `REDACTED` for the rest.
fn joined_addresses(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    for (first, last) in split_addresses(&args) {
        let whole = args[first..=last].join(" ");
        let places = passwords_in(&whole);
        if places.is_empty() {
            continue;
        }
        args[first] = address::redacted(&whole, places).into_owned();
        args[first + 1..=last].fill("REDACTED".into());
    }
    args
}

/// Whether A names a layout, by its `.json`.
fn is_json(a: &str) -> bool {
    std::path::Path::new(a)
        .extension()
        .is_some_and(|e| e == "json")
}

/// Whether F is a flag, but none of load's.
fn unknown_flag(f: &str) -> bool {
    f.starts_with('-')
        && load::parse_args(&[f.to_string()]).is_err_and(|e| e.starts_with("unknown argument"))
}

/// The words of A, one argument, if it is a whole command line (a shell's
/// `"$args"`): it has one of load's flags in it, and not only its first
/// word with a value (`--password-file=/root/my file`).
fn command_words(a: &str) -> Option<Vec<String>> {
    // `--repo ADDRESS ...`, not an address with a space in it.
    let line = flag_parts(a)
        .is_some_and(|(flag, with)| with.starts_with(char::is_whitespace) && !unknown_flag(flag));
    if !a.contains(char::is_whitespace) || !line && !addresses(value_in(a)).is_empty() {
        return None;
    }
    // A `#` begins no comment: a password may have one after a space.
    let line = a.replace('\n', " ").replace('#', "\0#");
    let words = crate::boot::shell_words(&line).into_iter();
    let words: Vec<String> = words.map(|w| w.replace('\0', "")).collect();
    let flag = |(i, w): (usize, &String)| {
        flag_parts(w).is_some_and(|(flag, with)| (i > 0 || with.is_empty()) && !unknown_flag(flag))
    };
    words.iter().enumerate().any(flag).then_some(words)
}

/// A load run's ARGS as a report shows them: with `REDACTED` for what may
/// be a password, or a part of one, and nothing else says so.  That is a
/// value after a flag load doesn't know (`-p PASSWORD`), a second layout
/// file (LAYOUT: these ARGS come after the first), which load refuses both,
/// and an address over more than one argument (`joined_addresses`).  A
/// dump's name, a device and an address, which the report learns, stay.
fn shown_args(args: &[String], mut layout: bool) -> Vec<String> {
    let mut args = joined_addresses(args);
    let stays = |v: &str| is_json(v) || v.starts_with("/dev/") || is_address(v);
    // What the flag before makes of an argument: its value, or maybe that
    // of a flag load doesn't know.
    let (mut value, mut unknown) = (false, false);
    for a in &mut args {
        let is_value = std::mem::take(&mut value);
        if let Some((flag, with)) = flag_parts(a) {
            if let Some(words) = command_words(a) {
                *a = shown_args(&words, layout).join(" ");
                continue;
            }
            unknown = unknown_flag(flag);
            value = load::VALUE_FLAGS.contains(&a.as_str());
            if unknown && !with.is_empty() && !stays(with) {
                a.truncate(a.len() - with.len());
                a.push_str("REDACTED");
            }
        } else if is_value || stays(a) {
            layout |= !is_value;
        } else if unknown || layout {
            *a = "REDACTED".into();
        } else {
            // `report-bug -- load LAYOUT ...` has a word too many.
            layout = !["bko-holt", "load"].contains(&a.as_str());
            if let Some(words) = command_words(a) {
                *a = shown_args(&words, false).join(" ");
            }
        }
    }
    args
}

/// TEXT, load's error output or a file that may hold it, with an argument
/// that load says it refuses as `shown_args` has it.
fn hide_refused(text: &str) -> String {
    let said = [
        ("unknown argument ", false),
        ("one layout file only, not also ", true),
    ];
    let mut out = String::new();
    let mut rest = text;
    while let Some((i, (words, layout))) = said
        .iter()
        .filter_map(|&w| Some((rest.find(w.0)?, w)))
        .min()
    {
        let (before, after) = rest.split_at(i + words.len());
        out.push_str(before);
        rest = after;
        // `{:?}`, its quotes escaped once more where it is in a JSON string.
        let level = after.len() - after.trim_start_matches('\\').len();
        if !after[level..].starts_with('"') {
            continue;
        }
        let (quote, after) = after.split_at(level + 1);
        let end = after.match_indices(['"', '\n']).map(|(e, _)| e).find(|&e| {
            let b = after[..e].bytes().rev();
            b.take_while(|&c| c == b'\\').count() <= level
        });
        let arg = after[..end.unwrap_or(after.len())].trim_end_matches('\\');
        out.push_str(quote);
        out.push_str(&shown_args(&[arg.to_string()], layout).concat());
        rest = &after[arg.len()..];
    }
    out + rest
}

/// PART of a repository's address in the forms a report may have it in: as
/// the address has it; its %XX decoded, as restic gives it to ssh, their
/// bytes UTF-8 or else Windows-1252; that with U+FFFD for each letter that
/// isn't ASCII, as a log in Windows-1252 is read; and with %XX for what a
/// URL can't hold, as rustic-bko writes it.
fn url_forms(part: &str) -> Vec<String> {
    let b = part.as_bytes();
    let mut bytes = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = part
            .get(i + 1..i + 3)
            .filter(|h| b[i] == b'%' && h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let plain = String::from_utf8(bytes)
        .unwrap_or_else(|e| e.as_bytes().iter().map(|&c| windows_1252(c)).collect());
    let lossy = plain
        .chars()
        .map(|c| if c.is_ascii() { c } else { '\u{fffd}' })
        .collect();
    let encoded = plain
        .bytes()
        .map(|c| {
            if c.is_ascii_graphic() && !b"\"%<>@\\^`{|}".contains(&c) {
                char::from(c).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect();
    let mut forms = vec![part.to_string()];
    for f in [plain, lossy, encoded] {
        if !forms.contains(&f) {
            forms.push(f);
        }
    }
    forms
}

/// The character byte C is in Windows-1252: Latin-1's, but for 0x80 to
/// 0x9F (five of which it leaves undefined).
fn windows_1252(c: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match c {
        0x80..=0x9f => HIGH[usize::from(c - 0x80)],
        _ => char::from(c),
    }
}

/// SERVER, a repository's, in those forms, and as a URL parser writes it:
/// in lower case, an IPv6 address in its shortest form.
fn server_forms(server: &str) -> Vec<String> {
    let low = server.to_ascii_lowercase();
    let low = low
        .parse::<std::net::Ipv6Addr>()
        .map_or(low, |a| a.to_string());
    let mut forms = url_forms(server);
    forms.extend(url_forms(&low));
    forms
}

/// A repository REPO (or a password file, which has no address): itself,
/// and its address's server, login name and folder, which an sftp one's
/// archiver steps (crate::sftp's `OPENDAL_*` variables), ssh and the
/// archivers name apart from it.  Its password only by where it stands
/// (`Passwords`), and one that can be read in more than one way is never
/// listed: what is a folder in one is a part of the password in another.
fn learn_repo(c: &mut Collector, repo: &str) {
    let all = addresses(repo);
    learn_passwords(c.passwords(), repo);
    // As `Redactor::text` leaves it.
    let hidden = c.passwords().hide_all(repo);
    let hidden = crate::redact::scrub_passwords(&hidden);
    if hidden
        .replace("REDACTED", "")
        .contains(char::is_alphanumeric)
    {
        c.learn_secret(&hidden);
    }
    // rustic-bko names a remote without the kind before it.
    let remote = address::no_login(&hidden);
    if let Some(remote) = remote {
        learn_root(c, remote);
    }
    // And what is left of it in a line where all after it, to an `@`, may
    // have been its password, or all before its own `@` another's
    // (`text_repo_redacted`).  A server's address has names for its end.
    let end = hidden.rsplit_once('@').map(|(_, end)| end);
    let end = end.filter(|_| all.iter().all(|a| a.server.is_empty()));
    let mut left = Vec::from_iter(end.map(|end| ["REDACTED@", end, ""].map(str::to_string)));
    for whole in std::iter::once(&*hidden).chain(remote) {
        let line = format!("{whole} x@y");
        let spans = load::plan::url_passwords(&line, Vec::new(), &mut [], Some(true));
        for (from, _) in spans.into_iter().filter(|(_, to)| *to > whole.len()) {
            let start = &whole[..from];
            left.push(["", start, "REDACTED"].map(str::to_string));
            // Both, where a line has it twice.
            let both = end.map(|end| format!("{start}REDACTED@{end}"));
            left.extend(both.map(|both| [String::new(), both, String::new()]));
        }
    }
    for form in left {
        c.learn_unlisted(|c| c.learn_keyed(&form[1].clone(), vec![form]));
    }
    match all.as_slice() {
        // Not where either is hidden as a part of the password (after the
        // `@` in a query's `password=`).
        [a] if hidden.contains(a.server) && hidden.contains(a.folder) => {
            learn_address(c, a, repo);
        }
        _ => {
            for a in &all {
                c.learn_unlisted(|c| learn_address(c, a, repo));
            }
        }
    }
}

/// The names in A, one way to read the address of a repository REPO: those
/// of one crate::sftp reads so are in the plan's and the log's archiver
/// steps too (`learn_login`).
fn learn_address(c: &mut Collector, a: &Address<'_>, repo: &str) {
    let sftp = crate::sftp::parse(repo).and_then(Result::ok);
    let sftp = sftp.is_some_and(|s| s.host == a.server);
    let hosts = server_forms(a.server);
    for h in &hosts {
        for u in url_forms(a.user) {
            if sftp {
                c.learn_login(Some(&u), Some(h));
            } else {
                c.learn_address_login(Some(&u), Some(h));
            }
        }
    }
    for f in url_forms(a.folder).iter().filter(|f| !f.is_empty()) {
        if !learn_root(c, f) {
            // After its server, as an archiver's error names a file there.
            for h in &hosts {
                let h = if h.contains(':') {
                    format!("[{h}]")
                } else {
                    h.clone()
                };
                let at = format!("{h}{}{f}", a.port);
                c.learn_keyed(&at, vec![[String::new(), at.clone(), String::new()]]);
            }
        }
    }
}

/// What FLAG's VALUE teaches the Collector: a repository or a password
/// file (`learn_repo`), one of the `OPENDAL_*` variables that say an sftp
/// repository's parts, or a key file's path: --key-file NAME=FILE's FILE
/// and `KEY_PATH_FLAGS`'.  A value that is itself a flag is a flag with its
/// value missing.
fn learn_flag(c: &mut Collector, flag: &str, value: &str) {
    if value.starts_with("--") {
        return;
    }
    if SECRET_FLAGS.contains(&flag) {
        learn_repo(c, value);
    } else if flag == "--key-file" {
        c.learn_key_file(value.split_once('=').map_or(value, |(_, f)| f));
    } else if KEY_PATH_FLAGS.contains(&flag) {
        c.learn_key_file(value);
    } else if flag == "OPENDAL_ENDPOINT" {
        let hp = value.strip_prefix("ssh://").unwrap_or(value);
        let host = hp.rsplit_once(':').map_or(hp, |(h, _)| h);
        c.learn_login(None, Some(host.trim_start_matches('[').trim_end_matches(']')));
    } else if flag == "OPENDAL_USER" {
        c.learn_login(Some(value), None);
    } else if flag == "OPENDAL_ROOT" {
        learn_root(c, value);
    }
}

/// What a load run's own ARGS teach the Collector, whether load takes them
/// or not: each flag's value, after the flag or after a `=` (which load
/// refuses).  A flag typed wrong doesn't say what its value is: an address
/// is a repository's after any flag or none, and a path is a secret after
/// a flag load doesn't know, but for a device or a value of the dump's (a
/// mount point), and never listed (it may be a password).
fn learn_args(c: &mut Collector, args: &[String]) {
    let split = split_addresses(args);
    for &(first, last) in &split {
        c.learn_unlisted(|c| learn_repo(c, value_in(&args[first..=last].join(" "))));
    }
    let mut before = "";
    for (i, a) in args.iter().enumerate() {
        let flag = std::mem::replace(&mut before, a);
        let part = |&(first, last): &(usize, usize)| {
            (first..=last).contains(&i) && !(i == first && a.contains('@'))
        };
        if split.iter().any(part) {
            continue;
        }
        if let Some(words) = command_words(a) {
            if !unknown_flag(flag) {
                c.learn_unlisted(|c| learn_args(c, &words));
            }
            continue;
        }
        for (f, v) in [(flag, a.as_str())].into_iter().chain(flag_parts(a)) {
            learn_flag(c, f, v);
            if v.starts_with('-') {
                continue;
            }
            if !addresses(v).is_empty() || address::no_login(v).is_some() {
                c.learn_unlisted(|c| learn_repo(c, v));
            } else if f == "--key-file" || KEY_PATH_FLAGS.contains(&f) {
                let file = v.split_once('=').map_or(v, |(_, file)| file);
                if c.own_word(file) {
                    let of = &v[..v.len() - file.len()];
                    let at = |sep: &str| [format!("{f}{sep}{of}"), file.into(), String::new()];
                    c.learn_keyed(file, vec![at(" "), at("=")]);
                } else {
                    c.learn_key_name(file);
                }
            } else if v.starts_with(['/', '~', '.'])
                && v.trim_start_matches('/').contains('/')
                && !v.starts_with("/dev/")
                && !c.dump_value(v)
                && unknown_flag(f)
            {
                c.learn_unlisted(|c| c.learn_secret(v));
            }
        }
    }
}

/// The names a server's certificate has instead of the one asked for, as
/// Go's and rustls' errors in TEXT list them ("certificate is valid for A,
/// B, not HOST", `DnsName("A")`): the server's too.
fn learn_certificates(c: &mut Collector, text: &str) {
    let go = text
        .split("certificate is valid for ")
        .skip(1)
        .filter_map(|t| t.lines().next()?.split_once(", not "))
        .flat_map(|(names, _)| names.split(", "));
    let rustls = text.split("DnsName(").skip(1).filter_map(|t| {
        t.trim_start_matches('\\')
            .strip_prefix('"')?
            .split(['"', '\\'])
            .next()
    });
    for n in go.chain(rustls) {
        let n = n.strip_prefix("*.").unwrap_or(n);
        let loopback = n.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
        if !loopback && !n.contains(char::is_whitespace) {
            c.learn_address_login(None, Some(n));
        }
    }
}

/// The repositories, password files and key files named in a document's
/// or an event's argument lists, at any depth.  Neither the dump nor this
/// machine holds them, and the recorded run (last-load.json) may be none
/// or another's: under --json, plan and status runs record nothing.
fn learn_argv_values(c: &mut Collector, v: &Value) {
    match v {
        Value::Arr(a) => {
            for (i, x) in a.iter().enumerate() {
                match (x.as_str(), a.get(i + 1).and_then(Value::as_str)) {
                    (Some(f), Some(val)) => learn_flag(c, f, val),
                    (None, _) => learn_argv_values(c, x),
                    _ => {}
                }
                if let Some((f, val)) = x.as_str().and_then(|x| x.split_once('=')) {
                    learn_flag(c, f, val);
                }
            }
        }
        Value::Obj(kv) => kv.iter().for_each(|(_, x)| learn_argv_values(c, x)),
        _ => {}
    }
}

/// The same in free text (a log's or error output's command lines): each
/// flag's next word, or the rest of its own after a `=`, shell quotes and a
/// JSON string's escapes taken off.  A word in capitals is help's
/// placeholder ("--password-file FILE", "--key-file NAME=FILE"), not a
/// value.
fn learn_text_flags(c: &mut Collector, text: &str) {
    let placeholder = |v: &str| {
        v.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"_-.=".contains(&b))
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    // A step's variables as `Cmd::shell` writes them: VAR=VALUE.
    for w in &words {
        let w = w.trim_start_matches(['\'', '"']);
        if let Some((k, v)) = w.split_once('=') {
            if k == "OPENDAL_KEY" || k == crate::repofile::ENV || SFTP_VARS.contains(&k) {
                let v = v.trim_matches(['\'', '"', ',', ';', ')', '`']);
                if !v.is_empty() && !placeholder(v) {
                    learn_flag(c, k, v);
                }
            }
        }
    }
    let next = words.windows(2).map(|w| (w[0], w[1]));
    for (f, v) in next.chain(words.iter().filter_map(|w| w.split_once('='))) {
        let f = f.trim_start_matches(['\'', '"']);
        if !(SECRET_FLAGS.contains(&f) || f == "--key-file" || KEY_PATH_FLAGS.contains(&f)) {
            continue;
        }
        let v = v
            .split('\\')
            .next()
            .unwrap_or("")
            .trim_matches(['\'', '"', ',', ';', ')', '`']);
        if !placeholder(v) && !placeholder(v.split_once('=').map_or(v, |(_, x)| x)) {
            learn_flag(c, f, v);
        }
    }
}

/// What report-bug learns from an attached file's TEXT (`--attach`): the
/// text, the flags' values in it, and each bko-holt document or event in
/// it, its argument lists' too.  The end of it that the report keeps.
pub fn learn_attachment(c: &mut Collector, text: &str) -> String {
    let kept = learn_kept(c, text);
    for v in attached_values(text) {
        learn_argv_values(c, &v);
        c.learn(&v);
    }
    kept
}

/// Learns the names in TEXT, a file's, and gives the end of it that the
/// report keeps (`LOG_LINES`).
fn learn_kept(c: &mut Collector, text: &str) -> String {
    learn_text_flags(c, text);
    let kept = tail(text, LOG_LINES);
    if kept != text {
        c.learn_cut(text);
    }
    c.learn_text(&kept);
    learn_certificates(c, text);
    kept
}

/// The `--no-redact` report's first line: every Kind the redaction would
/// have replaced, from `Kind::plural` (its first words, without what a
/// parenthesis adds), so it can't drift.
fn not_redacted_line() -> String {
    let kinds: Vec<&str> = crate::redact::Kind::ALL
        .iter()
        .map(|k| k.plural().split(" (").next().unwrap_or(""))
        .collect();
    format!(
        "NOT redacted: it holds this machine's {}, as they are.\n",
        kinds.join(", ")
    )
}

/// The line for the terminal, never the file, that names the addresses still
/// in the report's TEXT (`redact::leftovers`): none when there are none.
fn left_line(text: &str) -> String {
    let left = crate::redact::leftovers(text);
    if left.is_empty() {
        return String::new();
    }
    format!(
        "Still in the file: {}{}\n  These look like e-mail or IP addresses: look at them before you post it.\n",
        left.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
        if left.len() > 8 { ", ..." } else { "" }
    )
}

/// Options with the names in --key-file NAME=FILE redacted, to run against
/// the redacted layout (a crypttab name such as luks-UUID changes with it).
fn redacted_opts(o: &Options, r: &Redactor) -> Options {
    let mut o = o.clone();
    o.key_files = o
        .key_files
        .iter()
        .map(|(n, f)| (r.text(n), f.clone()))
        .collect();
    o
}

pub fn build(sys: &Sys, a: &Args, now: &str) -> Bundle {
    let mut notes = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut c = Collector::new();
    c.own_words(USAGE);
    c.own_words(load::USAGE);
    let (vers, n) = versions(sys);
    notes.extend(n);
    parts.push(Part {
        title: "versions".into(),
        body: Body::Text(vers),
    });

    // The last load run, its layout, plan and status.
    let mut layout: Option<(String, Value, String)> = None;
    let mut run_opts: Option<Options> = None;
    // The run's free text, learned after the dumps (as its arguments are)
    // so that what they hold keeps the pseudonyms it gets without it
    // (RustAudit1 H5-01).
    let mut run_text: Vec<String> = Vec::new();
    let run = last_run(sys, a);
    let shown = run.as_ref().map(|r| shown_args(&r.args, false));
    let shown = shown.unwrap_or_default();
    match &run {
        None => parts.push(Part {
            title: "last bko-holt load run".into(),
            body: Body::Text(format!("none recorded ({RUN_DIR}/{LAST_RUN} isn't there); give load's arguments after -- to report one\n")),
        }),
        Some(r) => {
            let mut t = format!("from {}{}\n", r.source, r.time.as_ref().map(|t| format!(", {t}")).unwrap_or_default());
            let command = |args: &[String]| args.iter().map(|x| load::shell_quote(x)).collect::<Vec<_>>().join(" ");
            let _ = writeln!(t, "command: bko-holt load {}", command(&args_hidden(&shown)));
            run_text.push(command(&r.args));
            if let Some(cwd) = &r.cwd {
                t += &format!("in: {cwd}\n");
                run_text.push(cwd.clone());
            }
            if let Some(n) = r.env_cap {
                t += &format!("environment: {}={n}\n", load::archcap::ENV);
            }
            if let Some(e) = r.exit {
                t += &format!("exit status: {e}\n");
            }
            if let Some(err) = &r.stderr {
                t += &format!("---- its error output\n{}", if err.is_empty() { "(none)\n".to_string() } else { hide_refused(err) });
                run_text.push(err.clone());
            }
            parts.push(Part { title: "last bko-holt load run".into(), body: Body::Text(t) });
            match load::parse_args(&plan_args(&shown)) {
                Ok(Parsed::Run(mut o)) => {
                    // The report's plan and status read as text mode's,
                    // whatever the run was.
                    o.json = false;
                    // The run's thread cap from its own environment, not
                    // report-bug's (parse_args reads none).
                    if !o.archiver_threads_given {
                        o.archiver_threads = r.env_cap;
                    }
                    if !o.layout.starts_with('/') {
                        if let Some(cwd) = &r.cwd {
                            o.layout = format!("{}/{}", cwd.trim_end_matches('/'), o.layout);
                        }
                    }
                    run_text.push(o.layout.clone());
                    match read_any(sys, &o.layout) {
                        Ok(text) => match crate::json::parse(&text) {
                            Ok(v) => layout = Some((o.layout.clone(), v, text)),
                            Err(e) => notes.push(format!("{}: not JSON ({}); its plan isn't in the report", o.layout, e.message)),
                        },
                        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => notes.push(format!("{}: bigger than load reads ({} bytes); its plan isn't in the report", o.layout, crate::LAYOUT_MAX)),
                        Err(_) => notes.push(format!("{}: can't read it; its plan isn't in the report", o.layout)),
                    }
                    run_opts = Some(o);
                }
                Ok(Parsed::Help) => {}
                Err(e) => notes.push(format!("the load run's arguments don't parse ({e}); its plan isn't in the report")),
            }
        }
    }

    // This system's dump.
    let own = crate::dump(sys);
    match &own {
        Ok(v) => c.learn(v),
        Err(e) => {
            crate::sys::end_if_stopped(&format!("bko-holt report-bug: {e}"));
            notes.push(format!("bko-holt dump of this system failed: {e}"));
        }
    }
    if let Some((_, v, _)) = &layout {
        c.learn(v);
    }
    if let Some(r) = &run {
        if load::parse_args(&r.args).is_ok() {
            learn_args(&mut c, &r.args);
        } else {
            // What load refuses may be a password: never listed.
            c.learn_unlisted(|c| learn_args(c, &r.args));
        }
    }
    for t in &run_text {
        let t = c.passwords().hide_all(t);
        c.learn_text(&t);
        learn_certificates(&mut c, &t);
    }

    // Logs.
    let mut logs: Vec<(String, String)> = Vec::new();
    let mut log_paths = vec![format!("{RUN_DIR}/log/load.log")];
    for d in ["/var/log/bko-holt", "/system/var/log/bko-holt"] {
        let mut names = sys.list(d);
        names.sort();
        log_paths.extend(names.into_iter().map(|n| format!("{d}/{n}")));
    }
    for p in log_paths {
        if let Some(t) = sys.read(&p) {
            let t = c.passwords().hide_all(&t);
            let kept = learn_kept(&mut c, &t);
            logs.push((p, hide_refused(&kept)));
        }
    }
    let mut saved: Vec<(String, String)> = Vec::new();
    for p in &a.stderr {
        match read_tail_lines(p) {
            Ok(b) => {
                let t = c.passwords().hide_all(&String::from_utf8_lossy(&b));
                c.learn_text(p);
                let kept = learn_kept(&mut c, &t);
                saved.push((p.clone(), hide_refused(&kept)));
            }
            Err(e) => notes.push(format!("--stderr {p}: {e}")),
        }
    }
    let mut attached: Vec<(String, String)> = Vec::new();
    for p in &a.attach {
        match read_tail_lines(p) {
            Ok(b) => {
                let t = c.passwords().hide_all(&String::from_utf8_lossy(&b));
                c.learn_text(p);
                let kept = learn_attachment(&mut c, &t);
                attached.push((p.clone(), hide_refused(&kept)));
            }
            Err(e) => notes.push(format!("--attach {p}: {e}")),
        }
    }
    if a.no_redact && !a.strip_files.is_empty() {
        notes.push("--strip-file is ignored with --no-redact: nothing is replaced".into());
    }
    for p in a.strip_files.iter().filter(|_| !a.no_redact) {
        match crate::bytes::read_bounded(std::path::Path::new(p), STRIP_FILE_MAX) {
            Ok(b) => {
                let short = strip_lines(&String::from_utf8_lossy(&b))
                    .iter()
                    .filter(|l| !c.learn_strip(l))
                    .count();
                if short > 0 {
                    notes.push(format!(
                        "--strip-file {p}: {short} line(s) under {} characters left as they are",
                        crate::redact::STRIP_MIN
                    ));
                }
            }
            // Never the file's text: only that it couldn't be read.
            Err(e) => notes.push(format!("--strip-file {p}: {e}")),
        }
    }

    let r = if a.no_redact {
        c.seal_passwords()
    } else {
        c.seal()
    };

    // The plan and status, run against the redacted layout: what a
    // developer gets from the bundle's own layout.  The plan of the
    // original, mapped through the pseudonyms, must be the same.
    if let (Some((path, v, text)), Some(o)) = (&layout, &run_opts) {
        let red = r.value(v);
        let red_text = red.pretty();
        let ro = redacted_opts(o, &r);
        let (code, out, err) = load::run_or_panicked(&ro, &red_text, sys);
        let mut body = format!(
            "bko-holt load {} -- exit {code}\n",
            plan_args(&args_hidden(&shown))
                .iter()
                .map(|x| load::shell_quote(x))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let (code0, out0, err0) = if a.no_redact {
            (code, out.clone(), err.clone())
        } else {
            load::run_or_panicked(o, text, sys)
        };
        if a.no_redact {
            body += &(out + &err);
        } else if code0 == code && r.unredact(&out) == out0 && r.unredact(&err) == err0 {
            body +=
                "(checked: the plan of the redacted layout is the original's, pseudonyms aside)\n";
            body += &(out + &err);
        } else if code0 == code
            && sorted_lines(&r.unredact(&(out.clone() + &err)))
                == sorted_lines(&(out0.clone() + &err0))
        {
            // load sorts datasets and mount points by name, and pseudonyms
            // sort differently.
            body += "(checked: the plan of the redacted layout runs the same commands, in another order because pseudonyms sort\ndifferently; this is the original's, redacted)\n";
            body += &(out0 + &err0);
        } else {
            // The original's plan, redacted as text: what a developer
            // reruns from the bundle won't match it exactly.
            body += "(warning: the plan of the redacted layout differs from the original's beyond the pseudonyms; this is the original's)\n";
            notes.push("the redacted layout's plan differs from the original's: please say so in the issue".into());
            body += &(out0 + &err0);
        }
        parts.push(Part {
            title: format!("plan for that run, of {path}"),
            body: Body::Text(body),
        });
        let mut so = ro.clone();
        so.only = Some(load::Stage::Status);
        so.through = None;
        // With no --map, load matched the disks by WWID or serial, which the
        // redacted layout's pseudonyms match nowhere: the original's pairs
        // as --map instead.
        let mut how = String::new();
        if so.maps.is_empty() && !a.no_redact {
            // (Where this panics, the plan above has, and says why.)
            so.maps = load::caught(|| load::disk_pairs(o, text, sys))
                .unwrap_or_default()
                .into_iter()
                .map(|(src, t)| (r.text(&src), t))
                .collect();
            if !so.maps.is_empty() {
                how = format!(
                    "(the run matched its disks by WWID or serial; given here as {})\n",
                    so.maps
                        .iter()
                        .map(|(s, t)| format!("--map {s}={t}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
            }
        }
        let (code, out, err) = load::run_or_panicked(&so, &red_text, sys);
        parts.push(Part {
            title: "status of the target disks (--only status)".into(),
            body: Body::Text(format!("exit {code}\n{how}{out}{err}")),
        });
        parts.push(Part {
            title: format!("layout: {path} (the dump that run loaded)"),
            body: Body::Json(v.clone()),
        });
    }
    match own {
        Ok(v) => parts.push(Part {
            title: "dump of this system (bko-holt dump)".into(),
            body: Body::Json(v),
        }),
        Err(e) => parts.push(Part {
            title: "dump of this system (bko-holt dump)".into(),
            body: Body::Text(format!("failed: {e}\n")),
        }),
    }
    if logs.is_empty() {
        parts.push(Part {
            title: "logs".into(),
            body: Body::Text(format!(
                "none: no {RUN_DIR}/log/load.log or /var/log/bko-holt/\n"
            )),
        });
    }
    for (p, t) in logs {
        parts.push(Part {
            title: format!("log: {p}"),
            body: Body::Text(t),
        });
    }
    for (p, t) in saved {
        parts.push(Part {
            title: format!("saved error output: {p}"),
            body: Body::Text(t),
        });
    }
    for (p, t) in attached {
        parts.push(Part {
            title: format!("attached: {p}"),
            body: Body::Text(t),
        });
    }

    let mut text = format!(
        "BackOtter bug report, made by bko-holt report-bug {} at {now}\n",
        env!("CARGO_PKG_VERSION")
    );
    if a.no_redact {
        text += &not_redacted_line();
    } else {
        text += "Redacted: identifiers are replaced by pseudonyms (host-1, label2, bc000000-0000-4000-8000-000000000003),\nthe same one everywhere in this file; the last section says what was and wasn't.\n";
    }
    text += "Sections start with \"==== \"; a JSON section is one document, for `bko-holt load` to plan (boot-area and\nESP images over 4 KiB are left out, as KEY_omitted with their size and CRC-32, so it won't write them).\n";
    for p in &parts {
        text += &format!("\n==== {}\n", r.text(&p.title));
        match &p.body {
            Body::Text(t) => {
                let t = r.text(t);
                text += &t;
                if !t.ends_with('\n') {
                    text.push('\n');
                }
            }
            Body::Json(v) => text += &slim(&r.value(v)).pretty(),
        }
    }
    let summary_file = r.summary(false);
    if !a.no_redact {
        text += &format!("\n==== redaction\n{summary_file}");
    }
    text += "\n==== end\n";
    let terminal = if a.no_redact {
        "Not redacted (--no-redact): don't post this file publicly.\n".to_string()
    } else {
        // The originals, for the terminal only: still never a repository
        // URL's password (ext-audit 006).
        r.without_passwords(&(r.summary(true) + &left_line(&text)))
    };
    let notes = notes.iter().map(|n| r.without_passwords(n)).collect();
    Bundle {
        text,
        terminal,
        notes,
    }
}

/// What kind of failure check_plan found, for a caller to act on without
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
}

/// check_plan's failure: its kind, and the message, which starts with the
/// kind's class and may quote the dump's identifiers.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckPlanError {
    /// Which check failed.
    pub kind: CheckPlanFailure,
    /// What Display prints: the whole message.
    pub message: String,
}

impl CheckPlanError {
    fn new(kind: CheckPlanFailure, message: String) -> Self {
        debug_assert!(
            message.starts_with(kind.class()),
            "{message:?} doesn't start with {:?}",
            kind.class()
        );
        Self { kind, message }
    }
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
/// original, byte for byte, Problems and exit status too; the redacted dump
/// maps back to the original; and no identifier is left in the redacted
/// dump or its plan, nor anything shaped like an e-mail or IP address,
/// learned or not.  Returns the number of identifiers and plan lines.
///
/// # Errors
///
/// The first check that fails, by its kind (CheckPlanFailure), with a
/// message that may quote the dump's identifiers.
#[doc(hidden)]
pub fn check_plan(layout_text: &str) -> Result<(usize, usize), CheckPlanError> {
    use CheckPlanFailure as F;
    let fail = |kind, message| Err(CheckPlanError::new(kind, message));
    let v = match crate::json::parse(layout_text) {
        Ok(v) => v,
        Err(e) => return fail(F::NotJson, format!("not JSON: {}", e.message)),
    };
    let (rv, r) = crate::redact::redact(&v);
    let back = r.unredact_value(&rv);
    // Passwords (a LILO password=) never map back: the original as a
    // Redactor with nothing to redact gives it.
    let v = Collector::new().seal().value(&v);
    if back.compact() != v.compact() {
        return fail(
            F::MapBack,
            format!(
                "the redacted dump doesn't map back to the original: {}",
                value_diff(&back, &v, "").unwrap_or_default()
            ),
        );
    }
    let rtext = rv.pretty();
    let mut leaks = r.leaks(&rtext);
    leaks.extend(crate::redact::leftovers(&rtext));
    if !leaks.is_empty() {
        return fail(
            F::LeftInDump,
            format!("left in the redacted dump: {leaks:?}"),
        );
    }
    let t = crate::testutil::Tree::new("redact-plan");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    // A rescue system of the dump's own architecture (crate::arch), which
    // load holds it to (x86_64 for Tiny Hat's 32-bit image).
    t.file(
        "/proc/sys/kernel/arch",
        format!("{}\n", crate::arch::rescue_machine(&v)),
    );
    let mut args = vec!["layout.json".to_string()];
    let disks = v
        .at(&["storage", "disks"])
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (i, d) in disks.iter().enumerate() {
        let Some(name) = d.get("name").and_then(Value::as_str) else {
            continue;
        };
        let tgt = format!("sd{}", (b'q' + i as u8) as char);
        let size = d
            .get("size_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(1 << 34);
        let ss = d
            .get("logical_sector_size")
            .and_then(Value::as_u64)
            .unwrap_or(512) as u32;
        t.disk(&tgt, &format!("8:{}", 16 * i), &[], ss).file(
            &format!("/sys/block/{tgt}/size"),
            format!("{}\n", size / 512),
        );
        args.push("--map".into());
        args.push(format!("{name}={tgt}"));
    }
    args.extend(["--repo".to_string(), "/srv/bko-repo".to_string()]);
    let opts = match load::parse_args(&args) {
        Ok(Parsed::Run(o)) => o,
        other => return fail(F::LoadArgs, format!("load's arguments {args:?}: {other:?}")),
    };
    let sys = || {
        Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.11.4+backotter.4\n",
            )),
            true,
        )
    };
    t.file("/usr/sbin/rustic-bko", "");
    // Install every tool the plan asks for, as a rescue system would have.
    let mut orig = load::run(&opts, layout_text, &sys());
    for _ in 0..4 {
        let missing: Vec<String> = orig
            .1
            .lines()
            .filter_map(|l| {
                l.trim_start_matches("#   - ")
                    .split_once(" isn't installed here")
                    .map(|(p, _)| p.to_string())
            })
            .collect();
        if missing.is_empty() {
            break;
        }
        for m in missing {
            t.file(
                &format!(
                    "/usr/sbin/{}",
                    m.trim_start_matches('/').rsplit('/').next().unwrap_or(&m)
                ),
                "",
            );
        }
        orig = load::run(&opts, layout_text, &sys());
    }
    let ropts = redacted_opts(&opts, &r);
    let red = load::run(&ropts, &rtext, &sys());
    let back = (red.0, r.unredact(&red.1), r.unredact(&red.2));
    // A pseudonym maps back to the name as it is, so a line that holds a
    // name in an escaped form (sfdisk's name="a \"b\"", a shell-quoted
    // 'it'\''s') maps back to another line: that line is the same when the
    // original's, redacted, is the redacted dump's.  A load option's
    // optional data as load writes it (printf's octal escapes, or bytes as
    // --unicode text) holds a name's stand-in in that form: the line is
    // the same when its stand-ins map back there.  A stand-in can change
    // which of the two load writes (`efi_optional_data_as_bytes`): the
    // plans are the same when they are with both as bytes.
    let line_ok =
        |x: &str, b: &str, o: &str| b == o || r.text(o) == x || r.unredact_optional_data(b) == o;
    let lines_ok = |red: &str, back: &str, orig: &str| {
        red.lines().count() == orig.lines().count()
            && back.lines().count() == orig.lines().count()
            && red
                .lines()
                .zip(back.lines())
                .zip(orig.lines())
                .all(|((x, b), o)| line_ok(x, b, o))
    };
    let same = |red: &str, back: &str, orig: &str| {
        back == orig
            || lines_ok(red, back, orig)
            || lines_ok(
                &efi_optional_data_as_bytes(red),
                &efi_optional_data_as_bytes(back),
                &efi_optional_data_as_bytes(orig),
            )
    };
    // The first line none of that makes the same (not the first that
    // differs: an escaped name's line differs and is the same).
    let what = |red: &str, back: &str, orig: &str| {
        red.lines()
            .zip(back.lines())
            .zip(orig.lines())
            .enumerate()
            .find(|(_, ((x, b), o))| !line_ok(x, b, o))
            .map_or_else(
                || first_diff(back, orig),
                |(i, ((_, b), o))| {
                    format!(
                        "line {}: {b:?} (redacted, mapped back) vs {o:?} (original)",
                        i + 1
                    )
                },
            )
    };
    if back.0 != orig.0 || !same(&red.1, &back.1, &orig.1) || !same(&red.2, &back.2, &orig.2) {
        let what = if back.0 != orig.0 {
            format!("exit {} vs {}", back.0, orig.0)
        } else if !same(&red.1, &back.1, &orig.1) {
            what(&red.1, &back.1, &orig.1)
        } else {
            what(&red.2, &back.2, &orig.2)
        };
        return fail(
            F::PlanDiffers,
            format!("the plan of the redacted dump differs: {what}"),
        );
    }
    let mut rplan = red.1.clone() + &red.2;
    // The steps that run bko-holt itself name it by its path: a developer's
    // is in their home directory, and their login name may be the dump's.
    if let Ok(exe) = std::env::current_exe() {
        rplan = rplan.replace(&*exe.to_string_lossy(), "bko-holt");
    }
    let mut leaks = r.leaks(&rplan);
    leaks.extend(crate::redact::leftovers(&rplan));
    if !leaks.is_empty() {
        return fail(
            F::LeftInPlan,
            format!("left in the redacted dump's plan: {leaks:?}"),
        );
    }
    Ok((r.entries.len(), orig.1.lines().count()))
}

/// Where two JSON values first differ; for a blob, the first byte.
fn value_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Obj(x), Value::Obj(y)) if x.len() == y.len() => {
            x.iter().zip(y).find_map(|((ka, va), (kb, vb))| {
                if ka != kb {
                    Some(format!("{path}: key {ka:?} vs {kb:?}"))
                } else {
                    value_diff(va, vb, &format!("{path}/{ka}"))
                }
            })
        }
        (Value::Arr(x), Value::Arr(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (p, q))| value_diff(p, q, &format!("{path}/{i}"))),
        (Value::Str(x), Value::Str(y)) if x != y => {
            if let (Some(p), Some(q)) = (crate::bytes::unbase64(x), crate::bytes::unbase64(y)) {
                if p.len() == q.len()
                    && crate::redact::is_blob_key(path.rsplit('/').next().unwrap_or(""))
                {
                    let i = p.iter().zip(&q).position(|(m, n)| m != n).unwrap_or(0);
                    let w =
                        |b: &[u8]| crate::bytes::hex(crate::bytes::sub(b, i.saturating_sub(8), 32));
                    return Some(format!(
                        "{path}: byte {i} of {}: {} vs {}",
                        p.len(),
                        w(&p),
                        w(&q)
                    ));
                }
            }
            // By chars, not bytes: a byte cut can land inside a multi-byte char.
            let clip = |s: &str| s.chars().take(200).collect::<String>();
            Some(format!("{path}: {:?} vs {:?}", clip(x), clip(y)))
        }
        _ if a != b => Some(format!(
            "{path}: {} vs {}",
            a.compact().chars().take(200).collect::<String>(),
            b.compact().chars().take(200).collect::<String>()
        )),
        _ => None,
    }
}

fn sorted_lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.lines().collect();
    v.sort_unstable();
    v
}

/// PLAN with each UEFI entry's optional data as bytes, whichever way
/// load writes it (`load::commands`, the UEFI entries): efibootmgr's
/// `--unicode TEXT` (TEXT's UTF-16LE), or `--append-binary-args FILE`
/// with the comment and the printf line that write FILE before it, each
/// as `--optional-data 'OCTAL'` on the efibootmgr line (printf's octal
/// escapes, which `Redactor::unredact_optional_data` maps back).  For
/// `check_plan`: a name's stand-in (ASCII) can make the redacted dump's
/// data UTF-16 text where the original's isn't (an Arabic name's UTF-8
/// puts a lone surrogate in a pair), so load writes it the other way.
/// --unicode text has no final NUL, so bytes go without their trailing
/// NUL pairs.
fn efi_optional_data_as_bytes(plan: &str) -> String {
    let octal = |mut b: Vec<u8>| -> String {
        if b.len() % 2 == 0 {
            while b.len() >= 2 && b[b.len() - 2..] == [0, 0] {
                b.truncate(b.len() - 2);
            }
        }
        let o: String = b.iter().map(|c| format!("\\{c:03o}")).collect();
        format!("--optional-data '{o}'")
    };
    let lines: Vec<&str> = plan.lines().collect();
    // (file, its bytes) of each printf line, and the lines to leave out.
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut drop = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        let Some(cmd) = l.strip_prefix("sh -c ") else {
            continue;
        };
        let (cmd, _) = load::shell_word(cmd);
        let Some((data, file)) = cmd
            .strip_prefix("printf '")
            .and_then(|c| c.split_once("' > "))
            .filter(|(_, f)| f.contains("efi-optional-data-"))
        else {
            continue;
        };
        let d = data.as_bytes();
        if d.len() % 4 != 0 {
            continue;
        }
        let byte = |c: &[u8]| {
            if c[0] != b'\\' || !c[1..].iter().all(|x| (b'0'..=b'7').contains(x)) {
                return None;
            }
            u8::try_from(c[1..].iter().fold(0u32, |n, x| n * 8 + u32::from(x - b'0'))).ok()
        };
        let bytes: Option<Vec<u8>> = d.chunks(4).map(byte).collect();
        let Some(bytes) = bytes else {
            continue;
        };
        files.push((file.trim_matches('\'').to_string(), bytes));
        drop[i] = true;
        if i > 0 && lines[i - 1].starts_with("# UEFI entry ") {
            drop[i - 1] = true;
        }
    }
    let mut out = String::with_capacity(plan.len());
    for (i, l) in lines.iter().enumerate() {
        if drop[i] {
            continue;
        }
        let mut line = l.to_string();
        if l.starts_with("efibootmgr ") {
            for flag in [" --unicode ", " --append-binary-args "] {
                let Some(at) = line.find(flag) else {
                    continue;
                };
                let (word, len) = load::shell_word(&line[at + flag.len()..]);
                let bytes = if flag == " --unicode " {
                    Some(word.encode_utf16().flat_map(u16::to_le_bytes).collect())
                } else {
                    files
                        .iter()
                        .find(|(f, _)| *f == word)
                        .map(|(_, b)| b.clone())
                };
                if let Some(b) = bytes {
                    line = format!(
                        "{} {}{}",
                        &line[..at],
                        octal(b),
                        &line[at + flag.len() + len..]
                    );
                }
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn first_diff(a: &str, b: &str) -> String {
    for (i, (x, y)) in a.lines().zip(b.lines()).enumerate() {
        if x != y {
            return format!(
                "line {}: {x:?} (redacted, mapped back) vs {y:?} (original)",
                i + 1
            );
        }
    }
    format!("{} lines vs {}", a.lines().count(), b.lines().count())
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
        let log = load::plan::text_repo_redacted(&err);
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

    /// Nothing of the repository, the password file and the ssh key in a
    /// load run's own arguments is in its report (QA 30), whichever way
    /// they got there (`report_on`), each value after its flag or after a
    /// `=`, which load refuses: not the address, its login name, server or
    /// folder, as they are written or as ssh and the archivers say them.
    #[test]
    fn a_load_runs_own_arguments_are_learned() {
        let cases: [(&str, &[u8], &[&str]); 13] = [
            (
                "sftp://zelda@hyrule.example.org:2222/srv/bko/castle",
                b"zelda@hyrule.example.org: Permission denied (publickey).\n",
                &["zelda", "hyrule", "castle"],
            ),
            // Too short, or a word of the dump's: replaced where they stand.
            (
                "sftp://zoe@[fd00::77]:2222/navi/",
                b"zoe@fd00::77: Permission denied (publickey).\n{\"env\":[[\"OPENDAL_ROOT\",\"/navi/\"],[\"OPENDAL_USER\",\"zoe\"]]}\n",
                &["zoe", "fd00::77", "navi"],
            ),
            (
                "sftp://zoe@storage/navi",
                b"No ED25519 host key is known for storage and you have requested strict checking.\n\
                  The authenticity of host 'storage (192.0.2.7)' can't be established.\n\
                  Warning: Permanently added 'storage' (ED25519) to the list of known hosts.\n\
                  dial tcp: lookup storage on 192.0.2.1:53: no such host\n",
                &["zoe", "//storage", "@storage", "for storage", "'storage", "lookup storage", "navi"],
            ),
            // The names in its certificate, as Go and rustls list them.
            (
                "rest:https://hyrule.example.org:8000/castle",
                b"tls: failed to verify certificate: x509: certificate is valid for zelda.example.com, *.epona.example.net, not hyrule.example.org\n\
                  certificate not valid for name \"hyrule.example.org\"; certificate is only valid for DnsName(\"ganon.example.com\")\n",
                &["hyrule", "zelda", "epona", "ganon", "castle"],
            ),
            (
                "sftp://zelda:s3cret@hyrule/srv/bko/castle",
                b"zelda@hyrule: Permission denied (publickey).\n",
                &["zelda", "s3cret", "hyrule", "castle"],
            ),
            (
                "sftp://m%FCller@hyrule/b%FCro",
                b"m\xfcller@hyrule: Permission denied (publickey).\nno /b\xfcro/config\n",
                &["ller", "hyrule", "ro/config", "%FC"],
            ),
            (
                "rest:https://zelda:s3cret@hyrule.example.org:8000/navi/",
                b"error for url (https://hyrule.example.org:8000/navi/config)\nHead \"https://zelda:***@hyrule.example.org:8000/navi/config\": 401\n",
                &["zelda", "s3cret", "hyrule", "navi"],
            ),
            (
                "rest:http://zoe:s3cret@[FD00:0::77]:8000/castle",
                b"error for url (http://[fd00::77]:8000/castle/config)\nHead \"http://zoe:***@[fd00::77]:8000/castle/config\": 401\n",
                &["zoe", "s3cret", "FD00", "fd00::77", "castle"],
            ),
            (
                "rest:https://m%C3%BCller@hyrule.example.org/b%C3%BCro",
                "müller@hyrule: no /büro/config\n".as_bytes(),
                &["ller", "hyrule", "ro/config", "%C3%BC"],
            ),
            (
                "rest:https://müller@Hyrule.example.org/büro",
                b"error for url (https://m%C3%BCller:***@hyrule.example.org/b%C3%BCro/config)\n",
                &["ller", "yrule", "ro/config", "%C3%BC"],
            ),
            // Quoted another way in a shell's line and in `{:?}`.
            (
                r"rest:https://HYRULE\zelda@lake/srv/ganon's",
                br#"Head https://HYRULE%5Czelda:***@lake/srv/ganon's/config: 401
{"stderr":"Head \"https://HYRULE\\\\zelda:***@lake/\": 401, host HYRULE\\zelda"}"#,
                &["zelda", "HYRULE", "lake", "ganon"],
            ),
            // Its scheme forgotten.
            (
                "zelda:s3cret@hyrule:/srv/castle",
                b"stat zelda:s3cret@hyrule:/srv/castle/config: no such file or directory\nzelda@hyrule: no\n",
                &["zelda", "s3cret", "hyrule", "castle"],
            ),
            (
                "sftp:zelda@hyrule:srv/castle",
                b"subprocess ssh: zelda@hyrule: Permission denied (publickey).\nno srv/castle/config\n",
                &["zelda", "hyrule", "castle"],
            ),
        ];
        let mut left = Vec::new();
        for (repo, said, secrets) in cases {
            for (eq, words) in [
                (false, None),
                (false, Some(&[][..])),
                (false, Some(&["load"][..])),
                (true, None),
                (true, Some(&[][..])),
            ] {
                let mut args = s(&["/srv/l/layout.json", "--map", "vda=vdb"]);
                for (f, v) in [
                    ("--repo", repo),
                    ("--password-file", "/root/malon's triforce.pw"),
                    ("--ssh-key", "/root/.ssh/id_epona"),
                ] {
                    if f == "--ssh-key" && !repo.starts_with("sftp://") {
                        continue;
                    }
                    if eq {
                        args.push(format!("{f}={v}"));
                    } else {
                        args.extend(s(&[f, v]));
                    }
                }
                let taken = crate::sftp::parse(repo).is_none_or(|r| r.is_ok());
                let parsed = taken && !eq && words != Some(&["load"]);
                let b = report_on(&args, said, words);
                let txt = &b.text;
                // The plan of a run load takes is there, with an sftp
                // address's variables.
                assert_eq!(
                    txt.contains("==== plan for that run"),
                    parsed,
                    "{args:?}:\n{txt}"
                );
                assert_eq!(
                    txt.contains("OPENDAL_ENDPOINT=ssh://"),
                    parsed && repo.starts_with("sftp://"),
                    "{args:?}:\n{txt}"
                );
                for x in secrets.iter().chain(&["malon", "triforce", "id_epona"]) {
                    for l in txt.lines().filter(|l| l.contains(x)) {
                        left.push(format!("{repo} {eq} {words:?}: {x:?} in {l}"));
                    }
                }
                assert!(
                    b.notes.iter().all(|n| !n.contains("s3cret")),
                    "{:?}",
                    b.notes
                );
            }
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// Arguments load refuses for another reason than a `=` (QA 30): a key
    /// file that isn't an absolute path, a flag typed wrong before an
    /// address or a file, a flag without its value, all of them as one.
    /// What isn't a repository's or a key's stays.
    #[test]
    fn a_refused_load_runs_arguments_are_learned() {
        let repo = "sftp://zelda@hyrule/srv/bko/castle";
        for args in [
            &["--repo", repo, "--ssh-key", "id_epona"][..],
            &["--repo", repo, "--ssh-key=~/.ssh/id_epona"],
            &["--repo", repo, "--sshkey", "/root/.ssh/id_epona"],
            &["--repositry", repo, "--sshkey=~/.ssh/id_epona"],
            &[
                "--key-file",
                "cryptroot=keys/id_epona",
                "--repo",
                repo,
                "--password-file",
            ],
            &["--key-file", "/root/id_epona", "-r", repo],
            &["--repo sftp://zelda@hyrule/srv/bko/castle --ssh-key /root/.ssh/id_epona"],
        ] {
            let mut all = s(&[
                "/srv/l/layout.json",
                "--map",
                "vda=vdb",
                "--target",
                "/mnt/castle-1",
            ]);
            all.extend(s(args));
            assert!(load::parse_args(&all).is_err(), "{all:?}");
            for words in [None, Some(&[][..])] {
                let txt = report_on(&all, b"", words).text;
                let kept = "command: bko-holt load /srv/l/layout.json --map vda=vdb --target /mnt/castle-1 ";
                assert!(txt.contains(kept), "{txt}");
                for x in ["zelda", "hyrule", "/srv/bko", "epona"] {
                    assert!(!txt.contains(x), "{args:?}: {x} in:\n{txt}");
                }
            }
        }
    }

    /// A remote or a bucket with no `--repo` before it is no part of a
    /// password: the run's record and `--no-redact` have it as it is, and
    /// the report has no name of it.
    #[test]
    fn a_remote_without_its_flag_is_named() {
        for repo in [
            "rclone:gdrive:castle/zelda@hyrule",
            "b2:castle:zelda@hyrule",
        ] {
            let args = s(&["/srv/l/layout.json", repo]);
            let said = format!("bko-holt load: one layout file only, not also {repo:?}\n");
            let record = load_run_record(&args, 1, &said, "/", None);
            assert_eq!(record.get_str("stderr"), Some(&*said));
            for given in [false, true] {
                let own = all_said(&args, &said, given, true);
                assert!(own.contains(&said), "{own}");
                assert!(own.contains(&format!("layout.json {repo}\n")), "{own}");
                let public = report_on(&args, said.as_bytes(), given.then_some(&[])).text;
                assert!(public.contains("not also \"REDACTED1\"\n"), "{public}");
                for x in ["zelda", "hyrule", "castle"] {
                    assert!(!public.contains(x), "{x} in:\n{public}");
                }
            }
        }
    }

    /// No part of a repository's password is in what report-bug writes or
    /// prints, --no-redact or not (review of QA 30): whatever is in it
    /// (white space or a quote ends a word, a `/`, `#` or `?` a URL's
    /// server), whichever way load was given the address, and where Go,
    /// ssh or rustic-bko says what is wrong with a part of it.
    #[test]
    fn no_part_of_a_password_is_in_a_report() {
        let mut left = Vec::new();
        for (n, pw) in [
            "Tr1f 0rce",
            "Tr1f\t0rce",
            "Tr1f\n0rce",
            "Tr1f\"0rce",
            "Tr1f'0rce",
            "Tr1f`0rce",
            r"Tr1f\0rce",
            "Tr1f/0rce",
            "Tr1f#0rce",
            "Tr1f?0rce",
            "Tr1f%0rce",
            "Tr1f@0rce/x",
            "Tr1f@0Rce]/x",
            "Tr1f://0rce",
            "8131/0rce",
            "8131 0rce",
            "73915248?0rce",
            "Tr1f:8131/0rce",
            " Tr1f0rce",
        ]
        .into_iter()
        .enumerate()
        {
            for (m, address) in [
                "rest:https://zelda:PW@hyrule:8000/castle",
                "rest:zelda:PW@hyrule:8000/castle",
                "sftp://zelda:PW@hyrule/srv/castle",
                "sftp:zelda:PW@hyrule:srv/castle",
                "zelda:PW@hyrule:/srv/castle",
            ]
            .into_iter()
            .enumerate()
            {
                let repo = address.replace("PW", pw);
                let url = repo.trim_start_matches("rest:");
                let port = pw.split(['/', '#', '?']).next().unwrap();
                let mut said = format!(
                    "Fatal: parse {url:?}: invalid port {:?} after host\n\
                     Fatal: parse {url:?}: invalid URL escape \"%0r\"\n\
                     Could not load the backend `REST Backend` at `{url}`. Please check the given backend and try again.\n",
                    format!(":{port}")
                );
                // Go before 1.26 has the server up to the last `:`.
                let (host, port) = match port.rsplit_once(':') {
                    Some((of, port)) => (format!("zelda:{of}"), port),
                    None => ("zelda".into(), port),
                };
                if port.bytes().all(|b| b.is_ascii_digit()) {
                    said += &format!(
                        "dial tcp: address {port}: invalid port\ndial tcp 192.0.2.7:{port}: connect: connection refused\n\
                         dial tcp: lookup {host}: no such host\nssh: connect to host {host} port {port}: Connection refused\n\
                         Bad port '{port}'\n"
                    );
                }
                // Up to its `@` it is a password for restic, then a server,
                // which rustic has in lower case.
                if let Some((read, server)) = port.split_once('@') {
                    let left = url.split_once('@').unwrap().1;
                    let left = left.replacen(server, &server.to_lowercase(), 1);
                    let _ = write!(
                        said,
                        "Head \"{}/config\": dial tcp: lookup {server} on 192.0.2.1:53: no such host\n\
                         dial tcp: address {server}:443: unexpected ']' in address\n\
                         Error builder error for url (https://{left}/config) at 1s, retrying\n",
                        url.replacen(read, "***", 1)
                    );
                }
                let mut args = s(&[
                    "/srv/l/layout.json",
                    "--map",
                    "vda=vdb",
                    "--password-file",
                    "/root/pw",
                ]);
                match (n + m) % 4 {
                    0 => args.extend(s(&["--repo", &repo])),
                    1 => args.push(format!("--repo={repo}")),
                    2 => args.extend(s(&["--repositry", &repo])),
                    _ => args.push(format!("-r{repo}")),
                }
                for (given, no_redact) in [(false, n % 2 == 0), (true, n % 2 == 1)] {
                    let txt = all_said(&args, &said, given, no_redact);
                    for l in txt.lines().filter(|l| {
                        ["Tr1f", "0rce", "0Rce", ":8131", " 8131", "73915248", "%0r"]
                            .iter()
                            .any(|x| l.contains(x))
                    }) {
                        left.push(format!(
                            "{args:?} given {given}, --no-redact {no_redact}: {l}"
                        ));
                    }
                }
            }
        }
        // One in a query, which the summary has with the folder.
        let repo = "rest:https://hyrule/castle?user=zelda&password=Tr1f@0rce";
        for given in [false, true] {
            let txt = all_said(&ways_to_give(repo)[0], repo, given, false);
            let has = |l: &&str| l.contains("Tr1f") || l.contains("0rce");
            left.extend(txt.lines().filter(has).map(str::to_string));
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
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
        // Maybe one with none: the record has `nas:REDACTED@b`.
        all.push("rest:https://nas:80/a@b".into());
        all.extend(reviewed_addresses().into_iter().map(|a| a.0));
        for repo in all {
            let v = load_run_record(&ways_to_give(&repo)[0], 1, "", "/srv/l", None);
            let shown = v.arr_at(&["args"])[4].as_str().unwrap();
            let hides = shown != repo;
            assert_eq!(hides, repo.contains("0rce") || repo.contains("80/a"));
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

    /// Load's output and a run's record never show more of an address's
    /// password than before QA 30, nor less of its login name, server, port
    /// and folder; the record shows none of the password.
    #[test]
    fn an_address_is_shown_as_before_or_better() {
        let mut left = Vec::new();
        let mut compare = |what: &str, old: &str, new: &str| {
            let n = |t: &str, x: &str| t.matches(x).count();
            for x in ["Tr1f", "0rce"] {
                if n(new, x) > n(old, x) {
                    left.push(format!("{what}: {x} in {new}"));
                }
            }
            for x in ["zelda", "yrule", "YRULE", "8000", "castle"] {
                if n(new, x) < n(old, x) {
                    left.push(format!("{what}: no {x} in {new}"));
                }
            }
        };
        let word = " \t\"";
        let mut all = addresses_with_passwords();
        // The scheme once more.
        all.push("rest:https://zelda:Tr1f 0rce@https://hyrule/castle".into());
        for repo in all {
            // Quotes were seen only at the start of the URL's own word.
            let quoted = if repo.starts_with("rest: ") { word } else { "" };
            for (t, closes) in [
                (&format!("{repo:?}"), quoted),
                (&load::shell_quote(&repo), quoted),
                (&repo, word),
                (&format!("no config at `{repo}`, is it there?"), word),
            ] {
                let old = hidden_before(t, closes);
                compare("load's output", &old, &load::plan::text_repo_redacted(t));
            }
            for args in ways_to_give(&repo) {
                let said = format!("Fatal: {repo:?}: no\nnone at `{repo}`\n");
                let v = load_run_record(&args, 1, &said, "/", None);
                for (a, new) in args.iter().zip(v.arr_at(&["args"])) {
                    let new = new.as_str().unwrap();
                    compare("the record", &hidden_before(a, ""), new);
                    assert!(!new.contains("Tr1f") && !new.contains("0rce"), "{new}");
                }
                let new = v.get("stderr").and_then(Value::as_str).unwrap();
                compare("the record", &hidden_before(&said, word), new);
                assert!(!new.contains("Tr1f") && !new.contains("0rce"), "{new}");
            }
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
        // An `@` after what may be a port, or before the `://`
        // (`redact::address`).
        for (repo, output, record) in [
            (":Tr1f0rce@hyrule", None, Some(":REDACTED@hyrule")),
            (
                "rest:https://zelda malon:@hyrule/castle",
                None,
                Some("rest:https://zelda malon:REDACTED@hyrule/castle"),
            ),
            (
                "://zelda:Tr1f0rce@hyrule/castle",
                Some("://zelda:REDACTED@hyrule/castle"),
                Some("://zelda:REDACTED@hyrule/castle"),
            ),
            (
                "me@rest:https://zelda:Tr1f@hyrule'0rce@hyrule/castle",
                Some("me@rest:https://zelda:REDACTED@hyrule/castle"),
                Some("me@rest:REDACTED@hyrule/castle"),
            ),
            ("rest:https://nas:80OO/castle", None, None),
            ("sftp:nas:/srv/me@home", None, None),
            ("rest:http://[fd00::7]:80/me@home", None, None),
            (
                "rest:https://nas:80/me@home",
                None,
                Some("rest:https://nas:REDACTED@home"),
            ),
            (
                "rest:https://nas:80OO/me@home",
                Some("rest:https://nas:REDACTED@home"),
                Some("rest:https://nas:REDACTED@home"),
            ),
        ] {
            let shown = load::plan::text_repo_redacted(repo);
            assert_eq!(shown, output.unwrap_or(repo));
            let record = record.unwrap_or(repo);
            let with_flag = |repo: &str| s(&[&format!("--repo={repo}")]);
            for (args, want) in [
                (s(&["--repo", repo]), s(&["--repo", record])),
                (with_flag(repo), with_flag(record)),
            ] {
                let v = load_run_record(&args, 1, repo, "/", None);
                let args = v.arr_at(&["args"]).iter().filter_map(Value::as_str);
                assert_eq!(args.collect::<Vec<_>>(), want);
                assert_eq!(v.get("stderr").and_then(Value::as_str), Some(record));
            }
            let shown = all_said(&s(&["--repo", repo]), "", false, true);
            assert!(shown.contains(record), "{shown}");
        }
    }

    /// Those of `reviewed_addresses` with `zelda:PW@` in them, by every PW.
    fn reviewed_urls() -> Vec<(String, String)> {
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
                let with = |password| address.replace("PW", password);
                all.push((with(password), with("REDACTED")));
            }
        }
        all
    }

    /// The addresses the later reviews of QA 30 had wrong, each with how a
    /// run's record has it.  The words of a password are `Tr1f`, `0rce`,
    /// `w1sdom` and `c0urage`; without one, all of an address stays.
    fn reviewed_addresses() -> Vec<(String, String)> {
        let mut all = reviewed_urls();
        for (repo, record) in [
            // Among an rclone remote's options, not obscured.
            (
                "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f@0rce:/srv/castle",
                "rclone::sftp,host=hyrule,user=zelda,pass=REDACTED:/srv/castle",
            ),
            (
                "rclone::smb,pass=Tr1f@0rce@w1sdom,user=zelda@hyrule.org,host=hyrule:castle",
                "rclone::smb,pass=REDACTED,user=zelda@hyrule.org,host=hyrule:castle",
            ),
            (
                "rclone::webdav,url=\"https://hyrule:8000/dav\",user=zelda,pass=Tr1f@0rce:castle",
                "rclone::webdav,url=\"https://hyrule:8000/dav\",user=zelda,pass=REDACTED:castle",
            ),
            (
                "rclone::webdav,url=https://hyrule,user=zelda,pass='Tr1f:0rce,@w1sdom':castle",
                "rclone::webdav,url=https://hyrule,user=zelda,pass='REDACTED':castle",
            ),
            // With a space in it, which ends a value in a text.
            (
                "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f 0rce@w1sdom c0urage:castle",
                "rclone::sftp,host=hyrule,user=zelda,pass=REDACTED:castle",
            ),
            (
                "rclone::sftp,key_file_pass=Tr1f: 0rce, w1sdom!,user=zelda,host=hyrule:/castle",
                "rclone::sftp,key_file_pass=REDACTED,user=zelda,host=hyrule:/castle",
            ),
            (
                "rclone::smb,host=hyrule,pass=\"Tr1f 0rce:w1sdom\":castle",
                "rclone::smb,host=hyrule,pass=\"REDACTED\":castle",
            ),
            (
                "rclone::smb,host=hyrule,pass=Tr1f 0rce@w1sdom",
                "rclone::smb,host=hyrule,pass=REDACTED",
            ),
            (
                "rclone::http,url='https://zelda:Tr1f@0rce@hyrule/dav',no_head=true:castle",
                "rclone::http,url='https://zelda:REDACTED@hyrule/dav',no_head=true:castle",
            ),
            // The same with no `rclone:`.
            (
                ":sftp,host=hyrule,user=zelda,pass=Tr1f@0rce:/srv/castle",
                ":sftp,host=hyrule,user=zelda,pass=REDACTED:/srv/castle",
            ),
            // In a query after what can't be a port.
            (
                "rest:https://hyrule:80OO/castle?password=Tr1f@0rce",
                "rest:https://hyrule:REDACTED",
            ),
            ("hyrule:castle?password=Tr1f@0rce", "hyrule:REDACTED"),
            // An `@` a sign too early, by which `@https` may be the login
            // name, or too late.
            ("rest:@https://zelda:Tr1f\"0rce@hyrule:8000/castle", ""),
            // What an archiver takes for a folder has a URL in it.
            (
                "https:/z/elda: @lon ://lon: 0rce@hyrule:8000/castle",
                "https:/z/elda: @lon ://lon:REDACTED@hyrule:8000/castle",
            ),
            (
                "rest:https://zelda:@Tr1f 0rce@hyrule:8000/castle",
                "rest:https://zelda:REDACTED@hyrule:8000/castle",
            ),
        ] {
            all.push((repo.into(), record.into()));
        }
        for repo in [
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
        ] {
            all.push((repo.into(), repo.into()));
        }
        all
    }

    /// A line that names an address and has an `@` after it, or an address
    /// before it: either may be about a password with all between in it, and
    /// what isn't hidden of the address for that is no name of it.
    #[test]
    fn what_is_left_of_an_address_has_no_name() {
        for repo in [
            "rclone::http,url=https://hyrule:80OO,no_head=true:castle",
            "rclone::webdav,url=https://hyrule:castle",
            "rclone::webdav,url=https://hyrule,user=zelda:castle",
            "rclone:zelda:castle://hyrule:x",
            "b2:zelda:castle://zelda@hyrule:castle",
            "/media/zelda/castle://hyrule:x/y",
            "sftp:zelda@hyrule:castle://zelda:x",
            "rest:https://hyrule:80OO/castle",
            "rclone:gdrive:castle/zelda@hyrule",
            "rclone::smb,host=hyrule,pass=x,user=zelda@hyrule:castle",
            "/srv/castle/zelda@hyrule",
            // Go names it up to its `#`.
            "sftp://zelda:hyrule:8O#home/castle",
        ] {
            let bare = address::no_login(repo).unwrap_or(repo);
            let cut = repo.split('#').next().unwrap();
            let said = format!(
                "Fatal: unable to open repository at {repo}: no such one, ask me@home\n\
                 opening {repo} failed, ask me@home\nat `{bare}`. Ask me@home\n\
                 it was http://mirror:80OO/x or {repo} or {bare}\n\
                 Fatal: parse {cut:?}: is it there?\n{}\n{}\n",
                Value::Str(format!("not at {repo}\nAsk me@home")).compact(),
                Value::Str(format!("not at {repo}\nnor at {repo}: no")).compact()
            );
            for args in &ways_to_give(repo)[..2] {
                for given in [false, true] {
                    let txt = report_on(args, said.as_bytes(), given.then_some(&[])).text;
                    for x in ["zelda", "hyrule", "castle"] {
                        assert!(!txt.contains(x), "{args:?}, given {given}: {x} in:\n{txt}");
                    }
                }
            }
        }
    }

    /// No word of a password is in a report, `--no-redact` or not, nor in
    /// the run's record, as before QA 30 (a7a891b1d) or better: in none of
    /// load's own lines, whose address is hidden by itself first, nor where
    /// an archiver says it as it is (third review).  With `--no-redact` and
    /// in the record the rest of the address is as it was given.
    #[test]
    fn no_word_of_a_password_is_shown() {
        let mut all = reviewed_addresses();
        let before = addresses_with_passwords().into_iter();
        all.extend(before.map(|repo| (repo, String::new())));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let left = std::sync::Mutex::new(Vec::new());
        let check = |repo: &str, record: &str| {
            let args = &ways_to_give(repo)[0];
            let mut wrong = Vec::new();
            // rustic-bko leaves the kind out.
            let kinds = ["rest:", "rclone:", "RCLONE:"];
            let said = kinds.iter().find_map(|k| repo.strip_prefix(k));
            let said = said.unwrap_or(repo);
            // Go takes a `#` for the end of a URL's server and folder.
            let cut = said.split('#').next().unwrap();
            let said = format!(
                "Fatal: unable to open repository at {repo}: no such host\n\
                 Could not load the backend `REST Backend` at `{said}`. Please check the backend.\n\
                 Fatal: parse {said:?}: is it there?\n\
                 Fatal: parse {cut:?}: invalid character \" \" in host name\n\
                 rustic-bko --repository {} snapshots\n{}\n",
                load::shell_quote(repo),
                Value::Str(format!("none at {repo}, nor {said:?}")).compact()
            );
            let mut shown = |what: &str, text: &str| {
                for w in ["Tr1f", "0rce", "w1sdom", "c0urage", "8131"] {
                    for l in text.lines().filter(|l| l.contains(w)) {
                        wrong.push(format!("{repo:?}, {what}: {w} in {l}"));
                    }
                }
            };
            let v = load_run_record(args, 1, &said, "/", None);
            shown("the record", &v.pretty());
            let as_recorded = v.arr_at(&["args"])[4].as_str().unwrap().to_string();
            if record == repo && v.get_str("stderr") != Some(&said) {
                let has = v.get_str("stderr").unwrap();
                left.lock()
                    .unwrap()
                    .push(format!("{repo:?}: the record has {has}"));
            }
            for given in [false, true] {
                let what = if given { "given" } else { "recorded" };
                let public = all_said(args, &said, given, false);
                let own = all_said(args, &said, given, true);
                shown(&format!("{what}, the report"), &public);
                shown(&format!("{what}, --no-redact"), &own);
                let has = |text: &str, line: &str, times: usize| {
                    let n = text.matches(line).count();
                    if n < times {
                        left.lock()
                            .unwrap()
                            .push(format!("{repo:?}, {what}: {n} times {line}"));
                    }
                };
                // In the output saved, in the log and in the record, but
                // where nothing says any more where the password ended.
                let times = match (given, record.ends_with("REDACTED")) {
                    (_, true) => 1,
                    (true, _) => 2,
                    _ => 3,
                };
                for text in [&public, &own] {
                    has(text, " no such host\n", times);
                    has(text, " Please check the backend.\n", times);
                    has(text, ": is it there?\n", times);
                    has(text, ": invalid character \" \" in host name\n", times);
                }
                if record.is_empty() {
                    continue;
                }
                let bare = |s: &str| s.replace(['\'', '\\'], "");
                let own = bare(&own);
                let word = bare(&crate::redact::scrub_passwords(record));
                has(&own, &format!(" --repo {word}"), 1);
                if load::parse_args(args).is_ok() {
                    has(&own, &format!("# snapshot latest of {word}"), 1);
                    has(&own, &format!(" --repository {word}"), 1);
                }
            }
            let mut left = left.lock().unwrap();
            if !record.is_empty() && as_recorded != record {
                left.push(format!("{repo:?}: the record has {as_recorded}"));
            }
            left.extend(wrong);
        };
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    while let Some((repo, record)) =
                        all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        check(repo, record);
                    }
                });
            }
        });
        let left = left.into_inner().unwrap();
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// The reports on the same addresses, of a recorded run and of one
    /// given: no word of the password, the login name, the server, the
    /// folder and the password file is in them, and all that the run said
    /// besides is, where the login name is the server's too as well.
    #[test]
    fn nothing_but_an_address_is_gone_from_a_report() {
        let mut repos = addresses_with_passwords();
        for server in ["zelda", "zelda:8000", "zelda.example.org:8000"] {
            repos.push(format!("rest:https://zelda:Tr1f0rce@{server}/castle"));
        }
        // An empty one, and a login name in two words.
        repos.push("rest:https://zelda malon:@hyrule.example.org:8000/castle".into());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let left = std::sync::Mutex::new(Vec::new());
        let check = |repo: &str, args: &[String], given: bool| {
            let a = addresses(repo).pop().unwrap();
            let said = format!(
                "Fatal: parse {repo:?}: no such thing\nGet \"https://{0}{1}{2}/config\": refused\n\
                 ssh: connect to host {0} port 22: timed out\nis there a repository at `{repo}`?\n\
                 rustic-bko --repository {3} snapshots\n",
                a.server,
                a.port,
                a.folder.replace(' ', "%20"),
                load::shell_quote(repo)
            );
            let txt = report_on(args, said.as_bytes(), given.then_some(&[])).text;
            let gone = ["Tr1f", "0rce", "zelda", "yrule", "YRULE", "castle", "malon"];
            let status = if given { "" } else { "exit status: 1\n" };
            let kept = [
                "no such thing",
                "refused",
                "timed out",
                "is there a repository at",
                status,
            ];
            let wrong = gone.iter().filter(|x| txt.contains(**x));
            let wrong = wrong.chain(kept.iter().filter(|x| !txt.contains(**x)));
            let wrong = wrong.map(|x| format!("{args:?}, given {given}: {x:?}"));
            left.lock().unwrap().extend(wrong);
        };
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    while let Some(repo) =
                        repos.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        for args in ways_to_give(repo) {
                            check(repo, &args, false);
                            check(repo, &args, true);
                        }
                    }
                });
            }
        });
        let left: Vec<String> = left.into_inner().unwrap();
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// However the address is mistyped, its password is found: a slash, a
    /// colon or the scheme forgotten, or capitals.
    #[test]
    fn a_mistyped_address_is_read() {
        for repo in [
            "REST:HTTPS://zelda:Tr1f/0rce@hyrule/castle",
            "rest:https:/zelda:Tr1f/0rce@hyrule/castle",
            "rest:https:zelda:Tr1f/0rce@hyrule/castle",
            "https:/zelda:Tr1f/0rce@hyrule/castle",
            "https//zelda:Tr1f/0rce@hyrule/castle",
            "sftp:/zelda:Tr1f/0rce@hyrule/castle",
            "sftp:zelda:Tr1f/0rce@hyrule/castle",
            "sftp:zelda:Tr1f/0rce@hyrule",
            "zelda:Tr1f/0rce@hyrule/castle",
            "zelda:Tr1f://0rce@hyrule:castle",
        ] {
            let args = s(&["/srv/l/layout.json", "--map", "vda=vdb", "--repo", repo]);
            let mut said = format!("no repository at {repo}\n");
            // As Go has a URL with no server, up to a `#`.
            if let Some((url, _)) = repo.split_once("/0rce").filter(|_| repo.contains("http")) {
                said += &format!("Head \"{url}/config\": no Host in request URL\n");
            }
            for (given, no_redact) in [(false, false), (true, false), (false, true), (true, true)] {
                let txt = all_said(&args, &said, given, no_redact);
                assert!(
                    !txt.contains("Tr1f") && !txt.contains("0rce"),
                    "{repo}, given {given}, --no-redact {no_redact}:\n{txt}"
                );
            }
        }
    }

    /// An address with spaces in its password and no quotes around it is
    /// several arguments, and one with the whole command line in it is none
    /// load knows (review of QA 30): nothing of it is in the report, nor in
    /// the run's record.
    #[test]
    fn an_address_over_several_arguments_is_learned() {
        for line in [
            "/srv/l/layout.json --repo rest:https://zelda:Tr1f 0rce w1sdom@hyrule/castle --map vda=vdb",
            "--repo=rest:https://zelda:Tr1f/x 0rce@hyrule/castle /srv/l/layout.json --map vda=vdb",
            "--map vda=vdb --repo sftp://zelda:73915248 0rce@hyrule/castle /srv/l/layout.json",
            "/srv/l/layout.json --repo zelda:Tr1f 0rce@hyrule:castle --map vda=vdb",
            // Another `@` in it, or a remote's option.
            "/srv/l/layout.json --repo rest:https://zelda:Tr1f 0rce@w1sdom 73915248@hyrule/castle",
            "/srv/l/layout.json --repo rest:https://zelda:Tr1f@0rce w1sdom@hyrule/castle --map vda=vdb",
            "/srv/l/layout.json --repo rclone::smb,host=hyrule,user=zelda,pass=\"Tr1f 0rce:w1sdom\":castle",
            "--repo rclone::smb,host=hyrule,user=zelda,pass=Tr1f 0rce@w1sdom 73915248:castle --map vda=vdb",
            // What a comment is for a shell.
            "/srv/l/layout.json --map vda=vdb --repo rest:https://zelda:Tr1f@0rce w1sdom #73915248@hyrule/castle",
        ] {
            let split: Vec<String> = line.split(' ').map(str::to_string).collect();
            for args in [split, s(&[line])] {
                let said = format!("$ bko-holt load {line}\n");
                let record = load_run_record(&args, 1, &said, "/", None).pretty();
                let texts = [
                    record,
                    all_said(&args, &said, false, false),
                    all_said(&args, &said, true, false),
                    all_said(&args, &said, false, true),
                    all_said(&args, &said, true, true),
                ];
                for (i, t) in texts.iter().enumerate() {
                    for x in ["Tr1f", "0rce", "w1sdom", "73915248"] {
                        assert!(!t.contains(x), "{args:?}, {i}: {x} in:\n{t}");
                    }
                }
                let txt = report_on(&args, said.as_bytes(), Some(&[])).text;
                for x in ["zelda", "hyrule", "castle"] {
                    assert!(!txt.contains(x), "{args:?}: {x} in:\n{txt}");
                }
            }
        }
        // With a space around each sign its first argument has no name.
        let line = "--repo rest:https://zelda : Tr1f@0rce/w1sdom @ hyrule / castle";
        let args: Vec<String> = line.split(' ').map(str::to_string).collect();
        let said = format!("it was {:?}\n", &line["--repo ".len()..]);
        let txt = report_on(&args, said.as_bytes(), Some(&[])).text;
        assert!(txt.contains(" :REDACTED@ hyrule / castle\"\n"), "{txt}");
        // A folder has the `@`: as given.
        let args = s(&["--repo", "sftp:nas:/srv/my", "dir@home"]);
        let record = load_run_record(&args, 1, "", "/", None);
        let record = record.arr_at(&["args"]).iter().filter_map(Value::as_str);
        assert_eq!(record.collect::<Vec<_>>(), args);
    }

    /// The value of a flag load doesn't know, or a second layout file, may
    /// be a password (review of QA 30): it is in no report, --no-redact or
    /// not, nor in load's refusal of it.  A device's name stays.
    #[test]
    fn a_value_load_has_no_use_for_is_in_no_report() {
        for (given, shown) in [
            (&["-p", "Tr1f0rce"][..], "-p REDACTED"),
            (&["-p", "Tr1f:0rce@x"], "-p REDACTED"),
            (&["-p", "x://Tr1f:0rce@x"], "-p REDACTED"),
            (&["-pTr1f0rce"], "-pREDACTED"),
            (&["--repo-password=Tr1f=0rce"], "--repo-password=REDACTED"),
            (&["--repo-pass", "/Tr1f/0rce"], "--repo-pass REDACTED"),
            (
                &["--ssh-user", "Tr1f", "--ssh-host=0rce"],
                "--ssh-user REDACTED --ssh-host=REDACTED",
            ),
            (&["Tr1f", "0rce"], "REDACTED REDACTED"),
            (
                &["--repo /srv/castle -p Tr1f0rce"],
                "'--repo REDACTED1 -p REDACTED'",
            ),
            (
                &["--disk", "/dev/vdb", "--no-fsck"],
                "--disk /dev/vdb --no-fsck",
            ),
        ] {
            let mut args = s(&[
                "/srv/l/layout.json",
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/castle",
            ]);
            args.extend(s(given));
            let shown = format!(
                "command: bko-holt load /srv/l/layout.json --map vda=vdb --repo REDACTED1 {shown}\n"
            );
            for words in [None, Some(&[][..])] {
                let txt = report_on(&args, b"", words).text;
                assert!(txt.contains(&shown), "not {shown} in:\n{txt}");
            }
            for (given, no_redact) in [(false, false), (true, false), (false, true), (true, true)] {
                let txt = all_said(&args, "", given, no_redact);
                assert!(
                    !txt.contains("Tr1f") && !txt.contains("0rce"),
                    "{args:?}:\n{txt}"
                );
            }
        }
        // `load` before the layout file is one word too many, not the file.
        let args = s(&["load", "/srv/l/layout", "--map", "vda=vdb", "Tr1f0rce"]);
        assert_eq!(
            shown_args(&args, false)[1..],
            ["/srv/l/layout", "--map", "vda=vdb", "REDACTED"]
        );
    }

    /// A repository's login name, server or folder, or a key file, that is
    /// a word of bko-holt's or a dump's is replaced where it is that, and
    /// one in a longer word never (review of QA 30).
    #[test]
    fn the_reports_own_words_stay() {
        for (args, gone) in [
            (
                &["--repo", "sftp://restic@hyrule/srv/castle"][..],
                &["restic@"][..],
            ),
            (
                &["--repo", "rest:https://repo.example.org/castle"],
                &["repo.example"],
            ),
            (
                &["--repo", "sftp:zelda@hyrule:partitions"],
                &[":partitions"],
            ),
            (
                &["--repo", "part", "--password-file", "pass"],
                &["--repo part ", "-file pass "],
            ),
            (
                &[
                    "--repo",
                    "sftp://zelda@hyrule/srv/castle",
                    "--ssh-key",
                    "disk",
                ],
                &["--ssh-key disk"],
            ),
        ] {
            let mut all = s(&["/srv/l/layout.json", "--map", "vda=vdb"]);
            all.extend(s(args));
            let txt = report_on(&all, b"", None).text;
            for x in gone {
                assert!(!txt.contains(x), "{args:?}: {x} in:\n{txt}");
            }
            let words = [
                "\nrestic-bko ",
                "command: bko-holt load /srv/l/layout.json --map vda=vdb --repo REDACTED1",
                ".disk/backotter.json",
                "\"kind\": \"disk\"",
                "\"partition_table\": {",
                "\"partitions\": [",
                "\"passno\": ",
            ];
            // The last three are the layout's: load refuses the ssh key.
            let layout = if args.contains(&"disk") { 4 } else { 7 };
            for x in &words[..layout] {
                assert!(txt.contains(x), "{args:?}: no {x} in:\n{txt}");
            }
        }
    }

    /// An sftp login name of these is still replaced wherever it is a word
    /// by itself, from a log alone (second review of QA 30).
    #[test]
    fn an_sftp_login_that_is_an_own_word_is_replaced() {
        let log = "OPENDAL_USER=restic restic-bko --repo opendal:sftp ls\n\
                   sshd: 3 more authentication failures for restic\n";
        let mut c = Collector::new();
        c.own_words(USAGE);
        c.own_words(load::USAGE);
        learn_text_flags(&mut c, log);
        assert_eq!(
            c.seal().text(log),
            "OPENDAL_USER=user1 restic-bko --repo REDACTED1 ls\n\
             sshd: 3 more authentication failures for user1\n"
        );
    }

    /// `--FLAG=VALUE` in a file's text or its argument lists teaches what
    /// `--FLAG VALUE` does (QA 30); help's placeholders stay.
    #[test]
    fn a_value_after_an_equals_sign_is_learned() {
        let text = "$ rustic-bko --repository=rest:https://zelda@hyrule/castle '--password-file=/root/triforce.pw' ls\n\
                    unknown argument \"--ssh-key=/root/.ssh/id_epona\"\n--key-file=NAME=FILE\n\
                    {\"event\":\"cmd\",\"argv\":[\"rustic-bko\",\"--password-file=/root/bolero.pw\",\"ls\"]}\n";
        let mut c = Collector::new();
        learn_attachment(&mut c, text);
        assert_eq!(
            c.seal().text(text),
            "$ rustic-bko --repository=REDACTED1 '--password-file=REDACTED2' ls\n\
             unknown argument \"--ssh-key=/root/.ssh/keyfile1\"\n--key-file=NAME=FILE\n\
             {\"event\":\"cmd\",\"argv\":[\"rustic-bko\",\"--password-file=REDACTED3\",\"ls\"]}\n"
        );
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
        // A remote's folder is none (third review of QA 30).
        let remote = "rclone::sftp,host=nas,user=zelda:/srv/castle";
        let said = format!("Fatal: unable to open repository at {remote}: no such host\n");
        let v = load_run_record(&s(&["l.json", "--repo", remote]), 1, &said, "/root", None);
        assert_eq!(v.arr_at(&["args"])[2].as_str(), Some(remote));
        assert_eq!(v.get_str("stderr"), Some(&*said));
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
        assert!(st.contains("given here as --map vda=vdb"), "{st}");
        assert!(!st.contains("has no target"), "{st}");
        assert!(!b.text.contains("ALICE-SER-77"), "{}", b.text);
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
