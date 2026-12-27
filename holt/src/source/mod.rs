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
//!
//! On the FreeBSD rescue stick the opener is `freebsd`; closing, the state
//! file and the document are the same.

pub mod close;
pub mod freebsd;
pub mod host;
pub mod open;
pub mod parse;
pub mod state;
mod systemid;
#[cfg(test)]
mod tests;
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
/// or not.
pub fn chrooted_source() -> Option<crate::sys::SourceChroot> {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &str| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let text = std::fs::read_to_string(STATE).ok()?;
    let (altroot, etc_upper) = state_source(&text)?;
    let parsed = crate::json::parse(&text).ok();
    let tree_esps = parsed.as_ref().map(state::tree_esps_of).unwrap_or_default();
    let tree_bes = parsed.as_ref().map(state::tree_bes_of).unwrap_or_default();
    chroot_source_of(
        id("/")?,
        id("/proc/1/root"),
        id(&format!("/proc/1/root{altroot}")),
        altroot,
        etc_upper,
    )
    .map(|s| crate::sys::SourceChroot {
        tree_esps,
        tree_bes,
        ..s
    })
}

/// What the installed system mounts over its own root (`state::View`: deepin
/// 25's layers), mounted for this process alone, which runs in the source
/// `source open` mounted (`chrooted_source` is Some): before anything of the
/// system is read.  Nothing on every other system.
///
/// # Errors
///
/// Why it can't be mounted.
pub fn enter_source_view() -> Result<(), String> {
    let view = std::fs::read_to_string(STATE)
        .ok()
        .and_then(|t| crate::json::parse(&t).ok())
        .map(|v| state::view_of(&v))
        .unwrap_or_default();
    view::enter(&view)
}

/// The state file TEXT's altroot and /etc overlay upper, when it is one
/// with an absolute altroot other than `/` and an upper that is a plain
/// relative path.
fn state_source(text: &str) -> Option<(String, Option<String>)> {
    let v = crate::json::parse(text).ok()?;
    if v.get_str("format") != Some(state::FORMAT) {
        return None;
    }
    let altroot = v.get_str("altroot")?.trim_end_matches('/').to_string();
    if !altroot.starts_with('/') || altroot.split('/').any(|c| c == "..") {
        return None;
    }
    let etc_upper = v.get_str("etc_upper").filter(|u| {
        !u.is_empty()
            && !u.starts_with('/')
            && u.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
    });
    Some((altroot, etc_upper.map(str::to_string)))
}

/// The source, from the (device, inode) of `/` (ME), of init's root
/// (INIT) and of the altroot as init sees it (ALT): the dump runs in the
/// source when ME is ALT and isn't INIT.
fn chroot_source_of(
    me: (u64, u64),
    init: Option<(u64, u64)>,
    alt: Option<(u64, u64)>,
    altroot: String,
    etc_upper: Option<String>,
) -> Option<crate::sys::SourceChroot> {
    (!altroot.is_empty() && init != Some(me) && alt == Some(me))
        .then_some(crate::sys::SourceChroot {
            altroot,
            etc_upper,
            tree_esps: Vec::new(),
            tree_bes: Vec::new(),
        })
}

/// ARGV as one line for people (the log, the documents): a word with
/// anything but safe bytes in single quotes.
pub fn shell_words(argv: &[&str]) -> String {
    argv.iter()
        .map(|a| {
            if !a.is_empty()
                && a.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./=:,@+%".contains(&b))
            {
                (*a).to_string()
            } else {
                format!("'{}'", a.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The lock beside the state file that one open or close holds at a time.
fn lock_path(state_path: &str) -> String {
    format!("{state_path}.lock")
}

fn problems_json(p: &[(String, String)]) -> Vec<Value> {
    p.iter()
        .map(|(s, w)| {
            Obj::new()
                .set("step", s.as_str())
                .set("why", w.as_str())
                .build()
        })
        .collect()
}

/// `source open`: the exit status and the document.
#[allow(clippy::many_single_char_names)]
pub fn open(h: &dyn Host, o: &Opts) -> (u8, Value) {
    let mut op = Opener::new(h, o);
    // Held until this open's document is made: a close started meanwhile
    // (a screen's Cancel) can't lift the guard under it.
    let (_lock, r) = match h.lock(&lock_path(&o.state_path)) {
        Ok(Some(l)) => (Some(l), op.run()),
        Ok(None) => (
            None,
            Err(Refusal {
                code: "busy",
                text: "another bko-holt source open or close is running".into(),
                dev: None,
            }),
        ),
        Err(e) => (
            None,
            Err(Refusal {
                code: "state_unwritable",
                text: format!("the lock can't be taken: {e}"),
                dev: None,
            }),
        ),
    };
    let (code, refused, closed) = match r {
        Ok(()) => (0u8, Vec::new(), close::Closed::default()),
        Err(f) => {
            h.log(&format!("refused ({}): {}", f.code, f.text));
            // Only what this open recorded: a refusal before its state
            // file was made (another open's) closes nothing.
            let c = if op.created {
                close::close_steps(h, &mut op.state, false)
            } else {
                close::Closed::default()
            };
            let r = Obj::new()
                .set("code", f.code)
                .set("text", f.text.as_str())
                .set("dev", f.dev.clone())
                .build();
            (1, vec![r], c)
        }
    };
    let doc = jsonout::header(DOC)
        .set("action", "open")
        .set("ok", code == 0)
        .set("altroot", o.altroot.as_str())
        .set("state_file", o.state_path.as_str())
        .set("disks", op.disk_info.clone())
        .set("opened", op.opened.clone())
        .set("root", op.root.clone())
        .set("mounts", op.mounts.clone())
        .set("extra", op.extra.clone())
        .set("degraded", op.degraded.clone())
        .set("unmounted", op.unmounted.clone())
        .set("notes", op.notes.clone())
        .set("refused", refused)
        .set("closed", closed.undone.clone())
        .set("close_problems", problems_json(&closed.problems))
        .build();
    (code, doc)
}

/// `source close`: the exit status and the document.
pub fn close(h: &dyn Host, state_path: &str) -> (u8, Value) {
    let base = jsonout::header(DOC)
        .set("action", "close")
        .set("state_file", state_path);
    // No lock file (no run directory): no open made a state file either.
    let lock = h.lock(&lock_path(state_path));
    if matches!(lock, Ok(None)) {
        let r = Obj::new()
            .set("code", "busy")
            .set(
                "text",
                "a bko-holt source open or close is running: wait for it, then close",
            )
            .set("dev", Value::Null)
            .build();
        return (
            1,
            base.set("ok", false)
                .set("nothing_open", false)
                .set("refused", vec![r])
                .set("closed", Vec::<String>::new())
                .set("close_problems", Vec::<Value>::new())
                .set("left", Vec::<Value>::new())
                .build(),
        );
    }
    match State::load(h, state_path) {
        Err(e) => {
            let r = Obj::new()
                .set("code", "state_unreadable")
                .set("text", e.as_str())
                .set("dev", Value::Null)
                .build();
            (
                1,
                base.set("ok", false)
                    .set("nothing_open", false)
                    .set("refused", vec![r])
                    .set("closed", Vec::<String>::new())
                    .set("close_problems", Vec::<Value>::new())
                    .set("left", Vec::<Value>::new())
                    .build(),
            )
        }
        Ok(None) => (
            0,
            base.set("ok", true)
                .set("nothing_open", true)
                .set("refused", Vec::<Value>::new())
                .set("closed", Vec::<String>::new())
                .set("close_problems", Vec::<Value>::new())
                .set("left", Vec::<Value>::new())
                .build(),
        ),
        Ok(Some(mut st)) => {
            let c = close::close_steps(h, &mut st, false);
            let ok = c.problems.is_empty();
            h.log(&format!(
                "close: {} undone, {} couldn't be",
                c.undone.len(),
                c.problems.len()
            ));
            (
                u8::from(!ok),
                base.set("ok", ok)
                    .set("nothing_open", false)
                    .set("refused", Vec::<Value>::new())
                    .set("closed", c.undone.clone())
                    .set("close_problems", problems_json(&c.problems))
                    .set(
                        "left",
                        st.steps
                            .iter()
                            .map(state::Step::to_json)
                            .collect::<Vec<_>>(),
                    )
                    .build(),
            )
        }
    }
}

/// Text mode's lines for DOC (standard output) and a refusal's
/// (standard error).
fn text_of(doc: &Value) -> (String, String) {
    let mut out = String::new();
    let mut err = String::new();
    let action = doc.get_str("action").unwrap_or("");
    for r in doc
        .get_arr("refused")
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let _ = writeln!(
            err,
            "bko-holt source {action}: {}",
            r.get_str("text").unwrap_or("")
        );
    }
    for p in doc
        .get_arr("close_problems")
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let _ = writeln!(
            err,
            "bko-holt source {action}: couldn't undo `{}`: {}",
            p.get_str("step").unwrap_or(""),
            p.get_str("why").unwrap_or("")
        );
    }
    let list = |k: &str| doc.get_arr(k).map(Vec::as_slice).unwrap_or_default();
    if action == "open" && doc.get_bool("ok") == Some(true) {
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
        for d in list("left_out") {
            let _ = writeln!(
                out,
                "  left out: {} ({})",
                d.get_str("dev").unwrap_or(""),
                d.get_str("why").unwrap_or("")
            );
        }
        for u in list("unmounted") {
            // (An empty dataset, which FreeBSD's open lists too.)
            if u.get_bool("holds_files") == Some(false) {
                continue;
            }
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
    } else if action == "close" && doc.get_bool("ok") == Some(true) {
        if doc.get_bool("nothing_open") == Some(true) {
            out.push_str("bko-holt source: nothing is open\n");
        } else {
            out.push_str("bko-holt source: closed\n");
        }
    } else {
        for c in list("closed") {
            let _ = writeln!(
                err,
                "bko-holt source {action}: undid `{}`",
                c.as_str().unwrap_or("")
            );
        }
    }
    (out, err)
}

/// `bko-holt source ARGS`: the exit status.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
pub fn main(args: &[String]) -> u8 {
    const VALUE_FLAGS: &[&str] = &["--disk", "--key-file", "--altroot"];
    let bsd = cfg!(target_os = "freebsd");
    let usage = if bsd { freebsd::USAGE } else { USAGE };
    if jsonout::asks_for_help(args, VALUE_FLAGS) {
        print!("{usage}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, VALUE_FLAGS).is_some();
    let refuse = |exit: u8, code: E, line: String| -> u8 {
        if json {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        if code == E::BadArgs {
            eprintln!("{line}\n\n{usage}");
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
        state_path: if bsd { freebsd::STATE } else { STATE }.into(),
        work: if bsd { freebsd::WORK } else { WORK }.into(),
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
        if bsd && a != "--altroot" {
            // (The disks are found; nothing is opened with a key yet.)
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
    if action == "open" && o.disks.is_empty() && !bsd {
        return refuse(2, E::BadArgs, say("name the internal disks with --disk"));
    }
    if !cfg!(target_os = "linux") && !bsd {
        return refuse(2, E::BadArgs, say("this runs on Linux and FreeBSD only"));
    }
    if crate::sys::euid() != 0 {
        return refuse(2, E::NotRoot, say("run it as root"));
    }
    let h = host::RealHost {
        log_path: if bsd { freebsd::LOG } else { LOG }.into(),
    };
    // The log's directory (open makes its own beneath it too).
    let _ = h.mkdir(if bsd { freebsd::RUN_DIR } else { crate::sys::RUN_DIR });
    if bsd {
        // Stopped between two commands, and everything is closed again; a
        // close goes on to its end.
        crate::sys::catch_stop_signals();
    }
    h.log(&format!(
        "bko-holt source {}",
        shell_words(&args.iter().map(String::as_str).collect::<Vec<_>>())
    ));
    let (code, doc) = if action == "open" && bsd {
        freebsd::open(&h, &o, &|dir: &str| match dir {
            "" => crate::sys::Sys::host(),
            d => crate::sys::Sys::host().with_tree(d),
        })
    } else if action == "open" {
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
