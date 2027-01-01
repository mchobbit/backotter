//! `bko-holt source open` and `bko-holt source close`: a machine's internal
//! disks opened offline, read-only, layer by layer (md, LUKS, LVM, ZFS,
//! btrfs), and its installed system mounted read-only under an altroot by
//! its own fstab and ZFS properties, for the rescue stick's backup to read
//! (docs/design/stick-stacks.md section 1 and step S2; the first part of
//! clonezilla-lessons.md's CL8, shared with the rescue TUI and CL10).
//!
//! Source safety comes first: every internal disk is made read-only
//! (`blockdev --setro`) before any tool reads it, every layer is opened
//! read-only (S1's commands, which left every guest's disks hashing the
//! same), nothing is ever forced, resynced, resilvered or replayed, and a
//! log that needs replaying stops the run (D3).  What was opened is
//! recorded step by step in `STATE` before each step is taken; on any
//! refusal open closes it all again, and `close` does the same from the
//! file, last first, idempotently.  Key files are named by path only;
//! their contents are never read here, logged or printed.

pub mod close;
pub mod host;
pub mod open;
pub mod parse;
pub mod state;
mod systemid;
#[cfg(test)]
pub(crate) mod tests;
pub mod view;

use crate::json::{Obj, Value};
use crate::load::jsonout::{self, ErrorCode as E};
use host::Host;
use open::{Opener, Opts, Refusal};
use state::State;
use std::fmt::Write as _;

/// The state file: what is open, in order.
pub const STATE: &str = "/run/bko-holt/source.json";
/// Our own mount points (btrfs top levels, the probe).
pub const WORK: &str = "/run/bko-holt/source";
/// The run's log: each command, and what failed.
pub const LOG: &str = "/run/bko-holt/source.log";
/// Where the installed system is mounted unless --altroot says.
pub const ALTROOT: &str = "/mnt/bko-src";
/// The document's format.
pub const DOC: &str = "bko-holt-source";

pub const USAGE: &str = "Usage: bko-holt source open --disk DISK... [--key-file NAME=FILE]...
                        [--altroot DIR] [--allow-uncovered] [--json]
       bko-holt source close [--json]

open: opens a machine's internal disks read-only, layer by layer (md RAID,
LUKS, LVM, ZFS, btrfs), finds the one installed system (the filesystem with
/etc/fstab and an os-release) and mounts it read-only at the altroot by its
own fstab and ZFS properties, for a backup or a dump to read.  Nothing is
written to the disks: each is set read-only (blockdev --setro) before any
tool touches it; md arrays are assembled --readonly (a degraded one from the
members there are, never --force); LUKS is opened --readonly; LVs are
activated read-only (thin pools by hand, with the pool's read_only feature);
pools are imported readonly=on; filesystems are mounted ro with no log
replay (ext noload, XFS norecovery, btrfs rescue=nologreplay).  A journal or
log that needs replaying, a LUKS volume only a TPM2, FIDO2 or clevis token
opens, an array that needs --force, a filesystem the installed system
doesn't mount, or its fstab, crypttab or mdadm.conf that can't be read
stops it, and everything opened is closed again.

close: closes what open opened, last first (unmount, export, deactivate,
stop, close), and sets the disks read-write again last; idempotent.

  --disk DISK      an internal disk: a kernel name (nvme0n1), /dev path,
                   /dev/disk/by-* link or serial; repeat for each.  A disk
                   with anything mounted or open on it, or the rescue
                   stick's (a BACKOTTER partition), is refused
  --key-file NAME=FILE
                   a LUKS volume's or ZFS encryption root's key or
                   passphrase (no final newline), in a private file in RAM.
                   NAME: the volume's UUID, luks-UUID, its crypttab name, its
                   device; a ZFS dataset; POOL/keystore for Ubuntu's ZFS
                   keystore.  Each volume tries the files named for it
                   first, then the one that last opened something, then the
                   rest, so one passphrase everywhere needs one file
  --altroot DIR    where the installed system is mounted (default
                   /mnt/bko-src): an empty directory, not a mount point,
                   given by its real path
  --allow-uncovered
                   list a filesystem the installed system doesn't mount
                   instead of stopping (it isn't backed up); go on without
                   an fstab (deepin's aside), crypttab or mdadm.conf that
                   can't be read
  --json           one bko-holt-source document on standard output
                   (docs/design/holt-json.md)
  -h, --help       show this help

What is open is recorded in /run/bko-holt/source.json, each command in
/run/bko-holt/source.log.  Run as root, on Linux.

Exit status: 0 opened (or closed, or nothing was open), 1 refused (with
everything opened closed again) or a step couldn't be undone (the state
file keeps it for another close), 2 bad arguments or not root.
";

/// The source the dump runs in when it runs chrooted into the installed
/// system `source open` mounted (the stick's `chroot_dump`, which binds
/// /run, and so the state file, into the chroot): the state file names the
/// altroot, and `/` is that directory as init sees it (`/proc/1/root`
/// followed by the altroot) but not init's own root.  None on the running
/// system, whose dump this never changes: there `/` is init's root, open
/// or not.  None without a state file, too.
///
/// # Errors
///
/// The state file that is there can't be taken, where `/` isn't init's root:
/// whether the dump runs in a source can't be told (`source_untold`).
pub fn chrooted_source() -> Result<Option<crate::sys::SourceChroot>, String> {
    // autorewritten
    use std::io::ErrorKind::{NotADirectory, NotFound};
    use std::os::unix::fs::MetadataExt;
    let id = |p: &str| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    // (A link to nothing is there.)
    let none = std::fs::symlink_metadata(STATE)
        .is_err_and(|e| matches!(e.kind(), NotFound | NotADirectory));
    let Some(me) = id("/").filter(|_| !none) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(STATE).map_err(|e| e.to_string());
    let esp = text.as_ref().ok().and_then(|text| slashed_esp(text));
    source_of(text, me, id("/proc/1/root"), |altroot| {
        id(&format!("/proc/1/root{altroot}"))
    })
    .map_err(|why| source_untold(&why, esp.as_deref()))
}

/// `chrooted_source` from the state file's TEXT, or why it can't be read, and
/// what `chroot_source_of` goes by; ALT gives the altroot's as init sees it.
fn source_of(
    text: Result<String, String>,
    me: (u64, u64),
    init: Option<(u64, u64)>,
    alt: impl Fn(&str) -> Option<(u64, u64)>,
) -> Result<Option<crate::sys::SourceChroot>, String> {
    // (Without init's root, nor is the altroot as init sees it known.)
    if init.is_none_or(|init| init == me) {
        return Ok(None);
    }
    let text = text?;
    let (altroot, etc_upper) = state_source(&text)?;
    let state = state_in(&text)?;
    let alt = alt(&altroot);
    let source = chroot_source_of(me, init, alt, altroot, etc_upper);
    Ok(source.map(|source| crate::sys::SourceChroot {
        tree_esps: state::tree_esps_of(&state),
        tree_bes: state::tree_bes_of(&state),
        ..source
    }))
}

/// Why the dump is refused where `chrooted_source` can't tell, WHY saying why:
/// without the state file it would take the rescue system's name, firmware
/// entries and ZFS mount points for the machine's, and leave out what is
/// mounted beside the tree (`crate::sys::SourceChroot`).  A close may do with
/// less of the file than the dump; where it can't, only a restart is left, as
/// an open refuses what is open already.  With `slashed_esp`'s ESP every open
/// writes the same again: only one without its disk helps.
fn source_untold(why: &str, esp: Option<&str>) -> String {
    let what = format!(
        "what source open opened can't be told ({STATE}: {why}), and a restore of a backup made now could go wrong"
    );
    if let Some(esp) = esp {
        return format!(
            "{what}: /dev/{esp} is an ESP that the installed system doesn't mount, on a disk with a `/` in its name, and bko-holt can't back up such a disk: run `bko-holt source close`, then `bko-holt source open` without that disk and the dump with --only-disk for each of the others, and copy the files of /dev/{esp} yourself, as they aren't in the backup; if the installed system has more than that ESP on the disk, bko-holt can't back it up whole"
        );
    }
    format!(
        "{what}: run `bko-holt source close`, then `bko-holt source open` and the dump again; if the close is refused too, restart the rescue system (that closes everything; the disks are only open for reading) and begin again"
    )
}

/// The first ESP in the state file TEXT on a disk whose kernel name has a `/`
/// (`etherd/e0.0`), as `state::tree_esps_of` leaves out.
fn slashed_esp(text: &str) -> Option<String> {
    let plain = |part: &str| {
        let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
        !matches!(part, "" | "." | "..") && part.bytes().all(ok)
    };
    let state = crate::json::parse(text).ok()?;
    let mut devs = state
        .get_arr("tree_esps")?
        .iter()
        .filter_map(|esp| esp.get_str("dev"));
    devs.find(|dev| dev.contains('/') && dev.split('/').all(plain))
        .map(str::to_string)
}

/// What the installed system mounts over its own root (`state::View`: deepin
/// 25's layers), mounted for this process alone, which runs in the source
/// `source open` mounted (`chrooted_source` is Some): before anything of the
/// system is read.  Nothing on every other system.
///
/// # Errors
///
/// Why it can't be mounted, or the state file can't say what is.
pub fn enter_source_view() -> Result<(), String> {
    let state = std::fs::read_to_string(STATE)
        .map_err(|e| e.to_string())
        .and_then(|text| state_in(&text))
        .map_err(|e| format!("{STATE}: {e}"))?;
    view::enter(&state::view_of(&state))
}

/// The state file TEXT, when a dump can take all of it: an entry that `state`'s
/// readers leave out, as not a plain one, would be missing without a word.  No
/// open writes one, but for an ESP on a disk whose kernel name has a `/`
/// (`etherd/e0.0`).
fn state_in(text: &str) -> Result<Value, String> {
    let state = crate::json::parse(text).map_err(|e| format!("it isn't JSON: {}", e.message))?;
    if state.get_str("format") != Some(state::FORMAT) || state.get_u64("schema") != Some(1) {
        return Err(format!("it isn't a {} document of schema 1", state::FORMAT));
    }
    for (key, taken) in [
        ("tree_esps", state::tree_esps_of(&state).len()),
        ("tree_bes", state::tree_bes_of(&state).len()),
        ("view", state::view_of(&state).len()),
    ] {
        let all = |v: &Value| v.as_array().is_some_and(|list| list.len() == taken);
        if !state.get(key).is_none_or(all) {
            return Err(format!("its {key} has an entry that can't be taken"));
        }
    }
    Ok(state)
}

/// The state file TEXT's altroot and /etc overlay upper, when it is one
/// with an absolute altroot other than `/` and without `..`, and any upper is
/// a plain relative path.
///
/// # Errors
///
/// Why TEXT isn't a state file that this bko-holt reads.
fn state_source(text: &str) -> Result<(String, Option<String>), String> {
    // autorewritten
    let state = state_in(text)?;
    // (`/` alone is empty by now, and so not absolute.)
    let altroot = state
        .get_str("altroot")
        .map(|altroot| altroot.trim_end_matches('/'))
        .filter(|altroot| altroot.starts_with('/') && altroot.split('/').all(|c| c != ".."))
        .ok_or("it names no altroot")?;
    // (An empty part: an empty path, an absolute one, `//` or a `/` at the end.)
    let plain = |u: &&str| u.split('/').all(|c| !matches!(c, "" | "." | ".."));
    let etc_upper = match state.get("etc_upper") {
        None => None,
        Some(upper) => Some(
            upper
                .as_str()
                .filter(plain)
                .ok_or("its etc_upper isn't a plain path")?
                .to_string(),
        ),
    };
    Ok((altroot.to_string(), etc_upper))
}

/// The source, from the (device, inode) of `/` (ME), of init's root
/// (INIT) and of the altroot as init sees it (ALT): the dump runs in the
/// source when ME is ALT and isn't INIT.  Its ESPs and boot environments are
/// `chrooted_source`'s to add.
fn chroot_source_of(
    me: (u64, u64),
    init: Option<(u64, u64)>,
    alt: Option<(u64, u64)>,
    altroot: String,
    etc_upper: Option<String>,
) -> Option<crate::sys::SourceChroot> {
    // autorewritten
    let in_source = !altroot.is_empty() && alt == Some(me) && init != Some(me);
    in_source.then(|| crate::sys::SourceChroot {
        altroot,
        etc_upper,
        ..Default::default()
    })
}

/// ARGV as one line for people (the log, the documents): a word with
/// anything but safe bytes in single quotes.
pub fn shell_words(argv: &[&str]) -> String {
    // autorewritten
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_./=:,@+%".contains(&b);
    let words: Vec<String> = argv
        .iter()
        .map(|word| {
            if !word.is_empty() && word.bytes().all(safe) {
                (*word).to_string()
            } else {
                format!("'{}'", word.replace('\'', "'\\''"))
            }
        })
        .collect();
    words.join(" ")
}

/// The lock beside the state file that one open or close holds at a time.
fn lock_path(state_path: &str) -> String {
    format!("{state_path}.lock")
}

/// The steps a close couldn't undo, each with why, as the documents have them.
fn problems_json(p: &[(String, String)]) -> Vec<Value> {
    p.iter()
        .map(|(step, why)| Obj::new().set("step", step).set("why", why).build())
        .collect()
}

/// A refusal that names no device.
fn refuse(code: &'static str, text: impl Into<String>) -> Refusal {
    Refusal {
        code,
        text: text.into(),
        dev: None,
    }
}

/// R as an entry of a document's `refused`.
fn refusal_json(r: &Refusal) -> Value {
    Obj::new()
        .set("code", r.code)
        .set("text", r.text.as_str())
        .set("dev", r.dev.clone())
        .build()
}

/// `source open`: the exit status and the document.
pub fn open(h: &dyn Host, o: &Opts) -> (u8, Value) {
    // autorewritten
    let mut op = Opener::new(h, o);
    // Held until this open's document is made: a close started meanwhile
    // (a screen's Cancel) can't lift the guard under it.
    let lock = h.lock(&lock_path(&o.state_path));
    let opened = match &lock {
        Ok(Some(_)) => op.run(),
        Ok(None) => Err(refuse(
            "busy",
            "another bko-holt source open or close is running",
        )),
        Err(e) => Err(refuse(
            "state_unwritable",
            format!("the lock can't be taken: {e}"),
        )),
    };
    let mut refused = Vec::new();
    let mut closed = close::Closed::default();
    if let Err(r) = &opened {
        h.log(&format!("refused ({}): {}", r.code, r.text));
        // Only what this open recorded: a refusal before its state
        // file was made (another open's) closes nothing.
        if op.created {
            closed = close::close_steps(h, &mut op.state, false);
        }
        refused.push(refusal_json(r));
    }
    let doc = jsonout::header(DOC)
        .set("action", "open")
        .set("ok", opened.is_ok())
        .set("altroot", o.altroot.as_str())
        .set("state_file", o.state_path.as_str())
        .set("disks", op.disk_info)
        .set("opened", op.opened)
        .set("root", op.root)
        .set("mounts", op.mounts)
        .set("extra", op.extra)
        .set("degraded", op.degraded)
        .set("unmounted", op.unmounted)
        .set("notes", op.notes)
        .set("refused", refused)
        .set("closed", closed.undone)
        .set("close_problems", problems_json(&closed.problems))
        .build();
    (u8::from(opened.is_err()), doc)
}

/// `source close`: the exit status and the document.
pub fn close(h: &dyn Host, state_path: &str) -> (u8, Value) {
    // autorewritten
    // (Its time is the close's start.)
    let head = jsonout::header(DOC)
        .set("action", "close")
        .set("state_file", state_path);
    let mut nothing_open = false;
    let mut refused = Vec::new();
    let mut closed = close::Closed::default();
    let mut left = Vec::new();
    // Held to the end.
    let lock_file = lock_path(state_path);
    let lock = h.lock(&lock_file);
    let not_locked = match &lock {
        Ok(Some(_)) => None,
        Ok(None) => Some(refuse(
            "busy",
            "a bko-holt source open or close is running: wait for it, then close",
        )),
        // None is there and none can be made (no run directory, or a
        // read-only one): no open runs, as each makes it first.
        Err(_) if !h.lexists(&lock_file) => None,
        Err(e) => Some(refuse(
            "state_unwritable",
            format!(
                "the lock can't be taken: {e}: a bko-holt source open may be running; if none is, remove {lock_file} (or make its file system writable), then close again"
            ),
        )),
    };
    if let Some(r) = not_locked {
        refused.push(refusal_json(&r));
    } else {
        match State::load(h, state_path) {
            Err(e) => refused.push(refusal_json(&refuse("state_unreadable", e))),
            Ok(None) => nothing_open = true,
            Ok(Some(mut state)) => {
                closed = close::close_steps(h, &mut state, false);
                h.log(&format!(
                    "close: {} undone, {} couldn't be",
                    closed.undone.len(),
                    closed.problems.len()
                ));
                left = state.steps.iter().map(state::Step::to_json).collect();
            }
        }
    }
    let ok = refused.is_empty() && closed.problems.is_empty();
    let doc = head
        .set("ok", ok)
        .set("nothing_open", nothing_open)
        .set("refused", refused)
        .set("closed", closed.undone)
        .set("close_problems", problems_json(&closed.problems))
        .set("left", left)
        .build();
    (u8::from(!ok), doc)
}

/// Text mode's lines for DOC (standard output) and a refusal's
/// (standard error).
fn text_of(doc: &Value) -> (String, String) {
    // autorewritten
    let mut out = String::new();
    let mut err = String::new();
    let list = |k: &str| doc.get_arr(k).map(Vec::as_slice).unwrap_or_default();
    let action = doc.get_str("action").unwrap_or("");
    let ok = doc.get_bool("ok") == Some(true);
    for r in list("refused") {
        let text = r.get_str("text").unwrap_or("");
        let _ = writeln!(err, "bko-holt source {action}: {text}");
    }
    for p in list("close_problems") {
        let _ = writeln!(
            err,
            "bko-holt source {action}: couldn't undo `{}`: {}",
            p.get_str("step").unwrap_or(""),
            p.get_str("why").unwrap_or("")
        );
    }
    if action == "open" && ok {
        let _ = writeln!(
            out,
            "bko-holt source: the installed system is open read-only at {}",
            doc.get_str("altroot").unwrap_or("")
        );
        if let Some(r) = doc.get("root") {
            let _ = writeln!(
                out,
                "  root: {} ({})",
                r.get_str("dev")
                    .or_else(|| r.get_str("dataset"))
                    .unwrap_or("?"),
                r.str_at(&["os", "pretty_name"]).unwrap_or("?")
            );
        }
        for m in list("mounts") {
            let _ = writeln!(
                out,
                "  mounted {} from {} ({}, {})",
                m.get_str("target").unwrap_or(""),
                m.get_str("source").unwrap_or(""),
                m.get_str("fstype").unwrap_or(""),
                m.get_str("options").unwrap_or("")
            );
        }
        for d in list("degraded") {
            let _ = writeln!(
                out,
                "  WARNING: degraded {} {}",
                d.get_str("kind").unwrap_or(""),
                d.get_str("name").unwrap_or("")
            );
        }
        for u in list("unmounted") {
            let _ = writeln!(
                out,
                "  not backed up: {} {}: {}",
                u.get_str("kind").unwrap_or(""),
                u.get_str("name").unwrap_or(""),
                u.get_str("why").unwrap_or("")
            );
        }
        for n in list("notes") {
            let _ = writeln!(out, "  note: {}", n.as_str().unwrap_or(""));
        }
    } else if action == "close" && ok {
        out.push_str(if doc.get_bool("nothing_open") == Some(true) {
            "bko-holt source: nothing is open\n"
        } else {
            "bko-holt source: closed\n"
        });
    } else {
        for c in list("closed") {
            let words = c.as_str().unwrap_or("");
            let _ = writeln!(err, "bko-holt source {action}: undid `{words}`");
        }
    }
    (out, err)
}

/// `bko-holt source ARGS`: the exit status.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
pub fn main(args: &[String]) -> u8 {
    const VALUE_FLAGS: &[&str] = &["--disk", "--key-file", "--altroot"];
    if jsonout::asks_for_help(args, VALUE_FLAGS) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, VALUE_FLAGS).is_some();
    let refuse = |exit: u8, code: E, line: String| -> u8 {
        if json {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        if code == E::BadArgs {
            eprintln!("{line}\n\n{USAGE}");
        } else {
            eprintln!("{line}");
        }
        exit
    };
    if let Some(e) = jsonout::schema_error(args, VALUE_FLAGS) {
        return refuse(2, E::SchemaUnknown, format!("bko-holt source: {e}"));
    }
    let Some(action @ ("open" | "close")) = args.first().map(String::as_str) else {
        return refuse(2, E::BadArgs, "bko-holt source: say open or close".into());
    };
    let say = |what: &str| format!("bko-holt source {action}: {what}");
    let mut o = Opts {
        altroot: ALTROOT.into(),
        state_path: STATE.into(),
        work: WORK.into(),
        ..Opts::default()
    };
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if jsonout::is_json_flag(a) {
            continue;
        }
        if action == "close" {
            return refuse(2, E::BadArgs, say(&format!("unknown argument {a:?}")));
        }
        match a {
            "--allow-uncovered" => o.allow_uncovered = true,
            "--disk" | "--key-file" | "--altroot" => {
                let Some(v) = it.next() else {
                    return refuse(2, E::BadArgs, say(&format!("{a} needs a value")));
                };
                match a {
                    "--disk" => o.disks.push(v.clone()),
                    "--altroot" => {
                        let d = crate::mounts::mount_point(v);
                        if !d.starts_with('/') || d == "/" || d.split('/').any(|c| c == "..") {
                            return refuse(
                                2,
                                E::BadArgs,
                                say("--altroot needs an absolute directory, not /"),
                            );
                        }
                        o.altroot = d;
                    }
                    _ => {
                        let Some((n, f)) = v
                            .split_once('=')
                            .filter(|(n, f)| !n.is_empty() && !f.is_empty())
                        else {
                            return refuse(2, E::BadArgs, say("--key-file takes NAME=FILE"));
                        };
                        if !f.starts_with('/') {
                            return refuse(
                                2,
                                E::BadArgs,
                                say(&format!(
                                    "--key-file {n}=...: give the file's absolute path"
                                )),
                            );
                        }
                        match o.keys.iter().find(|(x, _)| x == n) {
                            Some((_, g)) if g == f => {}
                            Some(_) => {
                                return refuse(
                                    2,
                                    E::BadArgs,
                                    say(&format!("--key-file {n}=...: {n} is given twice")),
                                );
                            }
                            None => o.keys.push((n.to_string(), f.to_string())),
                        }
                    }
                }
            }
            _ => return refuse(2, E::BadArgs, say(&format!("unknown argument {a:?}"))),
        }
    }
    if action == "open" && o.disks.is_empty() {
        return refuse(2, E::BadArgs, say("name the internal disks with --disk"));
    }
    if !cfg!(target_os = "linux") {
        return refuse(2, E::BadArgs, say("this runs on Linux only"));
    }
    if crate::sys::euid() != 0 {
        return refuse(2, E::NotRoot, say("run it as root"));
    }
    let h = host::RealHost {
        log_path: LOG.into(),
    };
    // The log's directory (open makes its own beneath it too).
    let _ = h.mkdir(crate::sys::RUN_DIR);
    h.log(&format!(
        "bko-holt source {}",
        shell_words(&args.iter().map(String::as_str).collect::<Vec<_>>())
    ));
    let (code, doc) = if action == "open" {
        open(&h, &o)
    } else {
        close(&h, &o.state_path)
    };
    if json {
        jsonout::write_stdout(&jsonout::line(&doc));
    }
    let (out, err) = text_of(&doc);
    if !json {
        print!("{out}");
    }
    eprint!("{err}");
    code
}

#[cfg(test)]
mod source_mod_tests {
    use super::host::Out;
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Journal = Rc<RefCell<Vec<String>>>;

    /// The lock: its end is in the journal.
    struct Guard(Journal);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.borrow_mut().push("unlock".into());
        }
    }

    /// Two disks: vda is a rescue stick, and no command on vdb succeeds.
    const DISKS: &str = r#"{"blockdevices": [
        {"name": "/dev/vda", "kname": "/dev/vda", "type": "disk", "label": "BACKOTTER"},
        {"name": "/dev/vdb", "kname": "/dev/vdb", "type": "disk", "size": 1048576}]}"#;

    /// A machine with DISKS and one file.
    struct Fake {
        /// Whether the lock is free, or why it can't be taken ("no": there is
        /// no lock file).
        lock: Result<bool, &'static str>,
        /// The state file /s; empty: there, but not to be read.
        state: Option<String>,
        /// What was done, in order.
        journal: Journal,
    }

    #[rustfmt::skip]
    impl Host for Fake {
        fn run(&self, argv: &[&str]) -> Out {
            if argv[0] == "lsblk" { return Out::text(DISKS); }
            self.log(&argv.join(" "));
            if argv.iter().any(|a| a.ends_with("vdb")) { Out::fail(1, "no") } else { Out::text("") }
        }
        fn read(&self, _: &str) -> Option<String> { self.state.clone().filter(|s| !s.is_empty()) }
        fn read_dev(&self, _: &str, _: usize) -> Option<Vec<u8>> { None }
        fn direct(&self, _: &str) -> Option<Box<dyn crate::bytes::ByteSource>> { None }
        fn lexists(&self, path: &str) -> bool {
            match path {
                "/s.lock" => self.lock != Err("no"),
                "/s" => self.state.is_some(),
                _ => path.ends_with("vda") || path.ends_with("vdb"),
            }
        }
        fn is_real_dir(&self, _: &str) -> bool { true }
        fn readlink(&self, _: &str) -> Option<String> { None }
        fn realpath(&self, _: &str) -> Option<String> { None }
        fn list(&self, _: &str) -> Vec<String> { Vec::new() }
        fn mkdir(&self, _: &str) -> Result<(), String> { Ok(()) }
        fn write_private(&self, _: &str, _: &str, _: bool) -> Result<(), String> { Ok(()) }
        fn remove(&self, path: &str) { self.log(&format!("rm {path}")); }
        fn lock(&self, path: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
            self.log(&format!("lock {path}"));
            Ok(self.lock?.then(|| Box::new(Guard(self.journal.clone())) as _))
        }
        fn key_problem(&self, _: &str) -> Option<String> { None }
        fn sleep(&self, _: u64) {}
        fn log(&self, line: &str) { self.journal.borrow_mut().push(line.into()); }
    }

    /// A step that is undone.
    const STEP: &str = r#"{"kind":"set_ro","dev":"vda"}"#;

    /// A good state file with STEPS.
    fn state_file(steps: &str) -> Option<String> {
        let head = r#""format": "bko-holt-source-state", "schema": 1, "altroot": "/a""#;
        Some(format!(r#"{{{head}, "steps": [{steps}]}}"#))
    }

    /// What RUN made of the Fake with LOCK and STATE: its status, its document
    /// from "action" on, and what was done under the lock.
    fn told(
        lock: Result<bool, &'static str>,
        state: Option<String>,
        run: impl Fn(&Fake) -> (u8, Value),
    ) -> (u8, String, String) {
        let journal = Journal::default();
        let h = Fake {
            lock,
            state,
            journal: journal.clone(),
        };
        let (status, doc) = run(&h);
        let text = doc.compact();
        assert!(
            text.starts_with(r#"{"format":"bko-holt-source","#),
            "{text}"
        );
        let from = text.find(r#""action""#).unwrap();
        let mut did = journal.borrow().clone();
        assert_eq!(did.remove(0), "lock /s.lock");
        // Held to the end, where it was got.
        let unlocked = did.pop_if(|last| last == "unlock").is_some();
        assert_eq!(unlocked, lock == Ok(true), "{did:?}");
        (status, text[from..].to_string(), did.join("; "))
    }

    /// Before an open's state file is made, a refusal closes nothing (the
    /// file there is another open's); after it, the close runs, here with no
    /// step left to undo (source/tests.rs has those with some), and the state
    /// file goes.
    #[test]
    fn a_refused_open() {
        let stick = "/dev/vda holds /dev/vda (label BACKOTTER): it is the rescue stick, never an internal disk";
        let busy = "another bko-holt source open or close is running";
        let guard = "blockdev --setro /dev/vdb: exit 1: no; if that disk doesn't answer (dmesg says), leave it out: give --disk for the others only";
        let theirs = state_file(STEP);
        #[rustfmt::skip]
        let cases = [
            (Ok(false), &theirs, "vda", "busy", busy, "null", ""),
            (Err("no"), &theirs, "vda", "state_unwritable", "the lock can't be taken: no", "null", ""),
            (Ok(true), &theirs, "vda", "is_stick", stick, r#""/dev/vda""#, ""),
            (Ok(true), &None, "vdb", "guard_failed", guard, r#""/dev/vdb""#, "; rm /s"),
        ];
        for (lock, state, disk, code, why, dev, then) in cases {
            let o = Opts {
                disks: vec![disk.into()],
                altroot: "/a".into(),
                state_path: "/s".into(),
                ..Opts::default()
            };
            let (status, doc, did) = told(lock, state.clone(), |h| open(h, &o));
            let start = r#""action":"open","ok":false,"altroot":"/a","state_file":"/s","disks":["#;
            let end = format!(
                r#""refused":[{{"code":"{code}","text":"{why}","dev":{dev}}}],"closed":[],"close_problems":[]}}"#
            );
            assert_eq!(status, 1);
            assert!(doc.starts_with(start) && doc.ends_with(&end), "{doc}");
            let last = format!("refused ({code}): {why}{then}");
            assert!(did.ends_with(&last), "{did}");
            assert_eq!(did == last, state.is_some(), "{did}");
        }
    }

    #[test]
    fn every_end_of_a_close() {
        let (state, a) = (state_file, STEP);
        let b = r#"{"kind":"set_ro","dev":"vdb"}"#;
        let gone = r#"{"kind":"set_ro","dev":"vdc"}"#;
        let busy = r#"{"code":"busy","text":"a bko-holt source open or close is running: wait for it, then close","dev":null}"#;
        let unread = r#"{"code":"state_unreadable","text":"/s can't be read","dev":null}"#;
        let held = r#"{"code":"state_unwritable","text":"the lock can't be taken: EIO: a bko-holt source open may be running; if none is, remove /s.lock (or make its file system writable), then close again","dev":null}"#;
        let undid = r#""blockdev --setrw vda""#;
        let problem = r#"{"step":"blockdev --setrw vdb","why":"blockdev --setrw vdb: exit 1: no: if the disk has failed, unplug it, then close again"}"#;
        let done = "blockdev --setrw vda; rm /s; close: 1 undone, 0 couldn't be";
        let half = "blockdev --setrw vdb; blockdev --setrw vda; close: 1 undone, 1 couldn't be";
        let both = format!(r#""blockdev --setrw vdc",{undid}"#);
        let unplugged = format!("vdc has gone: it isn't set read-write again; {done}")
            .replace("1 undone", "2 undone");
        // The last ones: nothing_open, refused, closed, close_problems, left;
        // what was done.
        #[rustfmt::skip]
        let cases = [
            (Ok(false), state(a), 1, (false, busy, "", "", ""), ""),
            (Ok(true), Some(String::new()), 1, (false, unread, "", "", ""), ""),
            (Ok(true), None, 0, (true, "", "", "", ""), ""),
            (Err("no"), state(a), 0, (false, "", undid, "", ""), done),
            (Err("EIO"), state(a), 1, (false, held, "", "", ""), ""),
            (Err("EIO"), None, 1, (false, held, "", "", ""), ""),
            (Ok(true), state(&format!("{a}, {b}")), 1, (false, "", undid, problem, b), half),
            (Ok(true), state(&format!("{a}, {gone}")), 0, (false, "", &both, "", ""), &unplugged),
        ];
        for (lock, file, status, (nothing, refused, closed, problems, left), did) in cases {
            let ok = status == 0;
            let doc = format!(
                r#""action":"close","state_file":"/s","ok":{ok},"nothing_open":{nothing},"refused":[{refused}],"closed":[{closed}],"close_problems":[{problems}],"left":[{left}]}}"#
            );
            let got = told(lock, file, |h| close(h, "/s"));
            assert_eq!(got, (status, doc, did.to_string()));
        }
    }

    #[test]
    fn a_documents_text() {
        const ALL: &str = r#""refused": [{"text": "R"}], "close_problems": [{"step": "S", "why": "W"}],
            "closed": ["C"], "altroot": "/a", "notes": ["n"],
            "mounts": [{"target": "/t", "source": "s", "fstype": "f", "options": "o"}],
            "degraded": [{"kind": "md", "name": "m"}],
            "unmounted": [{"kind": "part", "name": "p", "why": "w"}]"#;
        const REST: &str = "  mounted /t from s (f, o)\n  WARNING: degraded md m\n  not backed up: part p: w\n  note: n\n";
        let opened = |root: &str| {
            let first = "bko-holt source: the installed system is open read-only at /a\n";
            format!("{first}{root}{REST}")
        };
        let device =
            r#""ok": true, "root": {"dev": "D", "dataset": "T", "os": {"pretty_name": "N"}}"#;
        let closed = "bko-holt source: closed\n".to_string();
        let nothing = "bko-holt source: nothing is open\n".to_string();
        #[rustfmt::skip]
        let cases = [
            ("open", device, opened("  root: D (N)\n"), false),
            ("open", r#""ok": true, "root": {"dataset": "T"}"#, opened("  root: T (?)\n"), false),
            ("open", r#""ok": false"#, String::new(), true),
            ("close", r#""no": 1"#, String::new(), true),
            ("close", r#""ok": true"#, closed, false),
            ("close", r#""ok": true, "nothing_open": true"#, nothing, false),
        ];
        for (action, more, out, undid) in cases {
            let doc = format!(r#"{{"action": "{action}", {more}, {ALL}}}"#);
            let who = format!("bko-holt source {action}");
            let undid = format!("{who}: undid `C`\n").repeat(undid.into());
            let err = format!("{who}: R\n{who}: couldn't undo `S`: W\n{undid}");
            let got = text_of(&crate::json::parse(&doc).unwrap());
            assert_eq!(got, (out, err), "{doc}");
        }
    }

    #[test]
    fn the_dumps_source() {
        let state = r#"{"format": "bko-holt-source-state", "schema": 1, "altroot": "AT", "etc_upper": "UP"}"#;
        let of = |at: &str, up: &str| state_source(&state.replace("AT", at).replace("UP", up));
        assert_eq!(of("/a/..b//", "u").unwrap().0, "/a/..b");
        for at in ["/", "", "a", "/a/../b"] {
            assert_eq!(of(at, "u"), Err("it names no altroot".into()), "{at}");
        }
        let none = state.replace("altroot", "root");
        assert_eq!(state_source(&none), Err("it names no altroot".into()));
        for (one, other) in [
            ("-state", ""),
            ("\"schema\": 1", "\"schema\": 2"),
            ("schema", "s"),
        ] {
            let other = state.replace(one, other).replace("AT", "/a");
            let why = "it isn't a bko-holt-source-state document of schema 1";
            assert_eq!(state_source(&other), Err(why.into()));
        }
        let kept = Ok(("/a".to_string(), Some("var/.a/..b".to_string())));
        assert_eq!(of("/a", "var/.a/..b"), kept);
        for up in ["", "/var", "var/", "a//b", "./a", "a/.."] {
            let why = "its etc_upper isn't a plain path";
            assert_eq!(of("/a", up), Err(why.into()), "{up}");
        }

        // `/` is (1, 2).
        let of = |init, alt, at: &str| {
            let source = chroot_source_of((1, 2), init, alt, at.into(), Some("u".into()));
            source.map(|s| (s.altroot, s.etc_upper))
        };
        let (me, other) = (Some((1, 2)), Some((1, 3)));
        let there = Some(("/a".to_string(), Some("u".to_string())));
        assert_eq!(
            [of(other, me, "/a"), of(None, me, "/a")],
            [there.clone(), there]
        );
        for (init, alt, at) in [
            (me, me, "/a"),
            (other, other, "/a"),
            (other, None, "/a"),
            (other, me, ""),
        ] {
            assert_eq!(of(init, alt, at), None, "{init:?} {alt:?} {at:?}");
        }

        // From the state file: never a word on the running system.
        let text = state.replace("AT", "/a").replace("UP", "u");
        let esps = r#""tree_esps": [{"dev": "vda1", "path": "/run/bko-esp/x"}], "etc_upper""#;
        let text = text.replace("\"etc_upper\"", esps);
        let of = |text: Result<&str, &str>, init| {
            let text = text.map(str::to_string).map_err(str::to_string);
            let source = source_of(text, (1, 2), init, |at| me.filter(|_| at == "/a"));
            source.map(|s| s.map(|s| (s.altroot, s.etc_upper, s.tree_esps.len())))
        };
        let there = Some(("/a".to_string(), Some("u".to_string()), 1));
        assert_eq!(of(Ok(&text), other), Ok(there));
        // Another chroot than the source's.
        assert_eq!(of(Ok(&text.replace("/a", "/b")), other), Ok(None));
        for (bad, why) in [
            (Err("denied"), "denied"),
            (Ok(""), "it isn't JSON: "),
            (Ok(&text[..text.len() - 1]), "it isn't JSON: "),
            (Ok("{}"), "it isn't a bko-holt-source-state document"),
        ] {
            let e = of(bad, other).unwrap_err();
            assert!(e.starts_with(why), "{e}");
            assert_eq!([of(bad, me), of(bad, None)], [Ok(None), Ok(None)]);
        }
        assert_eq!(of(Ok(&text), me), Ok(None));

        // Its lists: none is as good as an empty one; one entry of several that
        // can't be taken is one too many.
        let head = r#"{"format": "bko-holt-source-state", "schema": 1"#;
        let of = |key: &str, list: &str| {
            let state = state_in(&format!(r#"{head}, "{key}": {list}}}"#));
            state.map(|_| ())
        };
        assert!(state_in(&format!("{head}}}")).is_ok());
        for (key, good, bad) in [
            (
                "tree_esps",
                // (An older open's: without `at`.)
                r#"{"dev": "vda1", "path": "/run/bko-esp/x"}"#,
                r#"{"dev": "vda1", "path": "/boot/efi"}"#,
            ),
            (
                "tree_bes",
                r#"{"dataset": "p/a", "path": "/run/bko-be/a", "at": "/x/a"}"#,
                r#"{"dataset": "p/a", "path": "/run/bko-be/a"}"#,
            ),
            (
                "view",
                r#"{"at": "usr", "dirs": ["a"]}"#,
                r#"{"at": "../usr", "dirs": ["a"]}"#,
            ),
        ] {
            assert_eq!(of(key, "[]"), Ok(()));
            assert_eq!(of(key, &format!("[{good}, {good}]")), Ok(()));
            let why = format!("its {key} has an entry that can't be taken");
            for list in [format!("[{good}, {bad}]"), format!("[{bad}]"), "7".into()] {
                assert_eq!(of(key, &list), Err(why.clone()), "{list}");
            }
        }

        let words = shell_words(&["a-Z_0./=:,@+%", "", "it's", "é", "*"]);
        assert_eq!(words, r"a-Z_0./=:,@+% '' 'it'\''s' 'é' '*'");
    }

    /// Makes a root of its own at /tmp/src, with the host's libraries, no
    /// device and no /sys, and runs the test program in it by chroot, as the
    /// stick runs the dump: its standard input, which needs no path.
    #[cfg(target_os = "linux")]
    const BOX: &str = r#"
        set -e
        mount -t tmpfs -o mode=755 box /tmp
        mkdir -p /tmp/src/etc /tmp/src/proc /tmp/src/tmp /tmp/src/run/bko-holt
        cd /tmp/src
        echo ID=bko-test >etc/os-release
        for d in /usr/lib /usr/lib[!e]* /lib*; do
            if [ -L "$d" ]; then mkdir -p usr; cp -P "$d" ".$d"
            elif [ -d "$d" ]; then mkdir -p ".$d"; mount --rbind "$d" ".$d"; fi
        done
        mount -t proc proc proc
        PATH=$PATH:/usr/sbin:/sbin chroot . /proc/self/fd/0 "$@"
        exit $?
    "#;

    /// A dump in a chroot with a state file that can't be taken is refused.
    /// (The system there is none that bko-holt knows: refused in any case,
    /// before the dump looks at anything else.)
    #[cfg(target_os = "linux")]
    #[test]
    fn a_dump_that_cant_tell_its_source_is_refused() {
        use std::process::Command;
        const NAME: &str = "a_dump_that_cant_tell_its_source_is_refused";
        if std::env::var_os("BKO_TEST_BOX").is_none() {
            let unshared = |what: &[&str]| {
                let mut c = Command::new("timeout");
                c.args(["-k5", "60", "unshare", "-Urmpf", "--kill-child"]);
                c.args(what);
                c
            };
            let probe = unshared(&["mount", "-t", "proc", "proc", "/proc"]).output();
            if !probe.is_ok_and(|o| o.status.success()) {
                crate::skip::skip("no namespaces (unshare -Urmpf)");
                return;
            }
            let test = format!("{}::{NAME}", module_path!().split_once("::").unwrap().1);
            let ran = unshared(&["sh", "-c", BOX, "sh", &test, "--exact", "--test-threads=1"])
                .env("BKO_TEST_BOX", "1")
                .stdin(std::fs::File::open("/proc/self/exe").unwrap())
                .output()
                .unwrap();
            let [out, err] = [ran.stdout, ran.stderr].map(|b| String::from_utf8(b).unwrap());
            assert!(out.contains("1 passed"), "{}\n{out}\n{err}", ran.status);
            return;
        }
        let refused = || {
            let e = crate::dump_layout(&crate::DumpRequest::default()).unwrap_err();
            assert_eq!((e.code, e.usage), (3, false), "{e:?}");
            e.message
        };
        let state = state_file("").unwrap().replace("/a", "/tmp/src");
        assert_eq!(chrooted_source(), Ok(None));
        assert!(refused().contains("bko-test"));
        std::fs::write(STATE, &state).unwrap();
        let source = chrooted_source().unwrap().unwrap();
        assert_eq!(source.altroot, "/tmp/src");
        assert!(refused().contains("bko-test"));
        // Half of it; then a folder and a link to nothing in its place.
        std::fs::write(STATE, &state[..40]).unwrap();
        let why = chrooted_source().unwrap_err();
        assert!(why.contains("source.json: it isn't JSON"), "{why}");
        assert_eq!(refused(), why);
        assert!(enter_source_view().is_err());
        let esp = r#""tree_esps": [{"dev": "etherd/e0.0p1", "path": "/run/bko-esp/x"}], "steps""#;
        std::fs::write(STATE, state.replace("\"steps\"", esp)).unwrap();
        assert!(refused().contains("without that disk"));
        std::fs::remove_file(STATE).unwrap();
        std::fs::create_dir(STATE).unwrap();
        assert_eq!(
            refused(),
            source_untold("Is a directory (os error 21)", None)
        );
        std::fs::remove_dir(STATE).unwrap();
        std::os::unix::fs::symlink("nothing", STATE).unwrap();
        let why = "No such file or directory (os error 2)";
        assert_eq!(refused(), source_untold(why, None));
    }

    /// On real files: a lock that can't be opened while an open holds it, or
    /// with a folder in its place, leaves the state file alone; without one
    /// there, and with one a crash left, the close goes on.
    ///
    /// In a process of its own, where no other test runs: a program that
    /// another test starts meanwhile has a copy of this process's open files
    /// until its exec closes them, and with it the lock, so the close after
    /// one that has just let it go would be told `busy`.  (bko-holt itself
    /// starts its commands one at a time, and waits for each.)
    #[test]
    fn a_close_without_the_lock() {
        use std::os::unix::fs::PermissionsExt as _;
        const ALONE: &str = "BKO_TEST_SOURCE_LOCK";
        if std::env::var_os(ALONE).is_none() {
            let (_, module) = module_path!().split_once("::").unwrap();
            let ran = std::process::Command::new(std::env::current_exe().unwrap())
                .arg(format!("{module}::a_close_without_the_lock"))
                .args(["--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let [out, err] = [&ran.stdout, &ran.stderr].map(|b| String::from_utf8_lossy(b));
            let passed = ran.status.success() && out.contains(" 1 passed");
            assert!(passed, "{}\n{out}\n{err}", ran.status);
            return;
        }
        let d = crate::testutil::TempDir::new("source-lock");
        let at = |name: &str| d.path().join(name).to_str().unwrap().to_string();
        let (state, lock) = (at("s"), at("s.lock"));
        let h = host::RealHost {
            log_path: at("log"),
        };
        let closed = || {
            std::fs::write(&state, state_file("").unwrap()).unwrap();
            let (status, doc) = close(&h, &state);
            let refused = doc.get_arr("refused").unwrap().first();
            let code = refused.map(|r| r.get_str("code").unwrap().to_string());
            assert_eq!(std::path::Path::new(&state).exists(), status == 1);
            (status, code)
        };
        let open = h.lock(&lock).unwrap().unwrap();
        assert_eq!(closed(), (1, Some("busy".into())));
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000)).unwrap();
        // (Root opens it all the same.)
        let code = ["state_unwritable", "busy"][usize::from(crate::sys::euid() == 0)];
        assert_eq!(closed(), (1, Some(code.into())));
        drop(open);
        std::fs::remove_file(&lock).unwrap();
        std::fs::create_dir(&lock).unwrap();
        assert_eq!(closed(), (1, Some("state_unwritable".into())));
        std::fs::remove_dir(&lock).unwrap();
        assert_eq!(closed(), (0, None));
        // The lock file stays, unlocked.
        assert!(std::path::Path::new(&lock).exists());
        assert_eq!(closed(), (0, None));
    }
}
