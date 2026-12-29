//! A LUKS key file the restored system reads through a symbolic link
//! (docs/design/crypttab-key-link.md); GELI's key files and ZFS's
//! `keylocation=file://` go through the same `key-path`
//! (docs/design/geli-zfs-key-link.md).
//!
//! The boot stage's key steps run in the rescue system, before /dev, /proc,
//! /sys and /run are bound into the restored tree T: given `T/K`,
//! cryptsetup would follow a link on K's path in the rescue system's
//! namespace (an absolute link to the rescue system's own file, a relative
//! one whose `..` climbs above T), and make a keyslot of a file the source's
//! boot never reads.  The source's boot reads K as a chroot at its root
//! does: systemd-cryptsetup in the real root, the initramfs builders in
//! `chroot T`.  So K is resolved here the same way, inside T, and
//! cryptsetup is given the file that names (`bko-holt key-path`), or the
//! step refuses.
//!
//! The dump records, for a crypttab key file with a link on its path, where
//! it leads and whether that is a regular file (`of`), so load can refuse a
//! link into /dev, /proc, /sys or /run, a dangling one or one to something
//! other than a file at plan time (`commands::key_file_link_refusal`), before
//! any container is made with a temporary key.

use crate::json::{Obj, Value};
use crate::sys::Sys;
use std::path::{Path, PathBuf};

/// The trees the restore doesn't bring back: boot fills them at run time.
const UNRESTORED: [&str; 4] = ["/dev", "/proc", "/sys", "/run"];

/// The most symbolic links followed for one path, so a loop ends: Linux's
/// own limit, as load's `rewrite::resolve_in_target` has it.
const MAX_LINKS: u32 = 40;

/// Whether the absolute path P is /dev, /proc, /sys or /run, or below one.
pub(crate) fn under_unrestored(p: &str) -> bool {
    UNRESTORED.contains(&p) || strictly_under_unrestored(p)
}

/// Whether the absolute path P is below /dev, /proc, /sys or /run.  Not one
/// of them itself: a link's `..` may climb out of /dev, which boot has too.
fn strictly_under_unrestored(p: &str) -> bool {
    UNRESTORED
        .iter()
        .any(|d| p.strip_prefix(d).is_some_and(|rest| rest.starts_with('/')))
}

/// What the dump found of a key file with a link on its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The path it leads to in the source's tree, as `walk` follows it.  For
    /// a dangling link, the path that isn't there; for one through /dev,
    /// /proc, /sys or /run, the path below it; in both, what comes after as
    /// the link wrote it, `..` included, unfollowed.  None: a loop.
    pub resolved: Option<String>,
    /// Whether that is a regular file.
    pub regular: bool,
}

/// The JSON names of `Link`'s fields in a crypttab entry.
pub const RESOLVED: &str = "key_file_resolved";
pub const REGULAR: &str = "key_file_regular";

/// Where `walk` of a key file's path ends.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    /// The path it names, every link on the way followed.
    At(String),
    /// A link led below /dev, /proc, /sys or /run: the path there, then the
    /// rest of the path as it was (`..` included), unfollowed.
    Through(String),
    /// A part isn't there, or more path or a trailing `/` follows one that
    /// isn't a directory: that part's path, then the rest as it was (`..`
    /// included).
    Missing(String),
    /// More than `MAX_LINKS` links.
    Loop,
}

/// The parts of the path P, without the empty ones and `.`.
fn parts(p: &str) -> impl DoubleEndedIterator<Item = &str> {
    p.split('/').filter(|part| !matches!(*part, "" | "."))
}

/// Whether P is written as a directory's path, as the kernel's `open()`
/// takes a trailing `/` (or `/.`).
fn names_dir(p: &str) -> bool {
    p.ends_with('/') || p.ends_with("/.")
}

/// Follows K (a key file's absolute path without `..`, `in_restored_tree`)
/// as a chroot at the tree's root does: an absolute link from the root, a
/// relative one from its directory, `..` at the root staying there.
/// Returns how many links it followed, and where it ended.
///
/// The tree is asked about one absolute path at a time, in the path's
/// order: READLINK (a link's target, None for anything else), then, of a
/// path that isn't a link, EXISTS, and `IS_DIR` when more path follows or a
/// trailing `/` does.  The dump (`of`) and the boot stage (`resolve`) walk
/// alike.
///
/// A link that leads below /dev, /proc, /sys or /run stops the walk there,
/// even if the path would end elsewhere: boot mounts its own over them, so
/// the restored boot finds nothing there, whatever the tree asked has.
///
/// A trailing `/`, on K or on the target of a link that ends the path, asks
/// for a directory: a key file written `/etc/k/` is missing, not `/etc/k`.
fn walk(
    k: &str,
    readlink: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&str) -> bool,
    is_dir: impl Fn(&str) -> bool,
) -> (u32, End) {
    // autorewritten
    // The parts still to follow, the next one last.
    let mut todo: Vec<String> = parts(k).rev().map(str::to_string).collect();
    let mut wants_dir = names_dir(k);
    // The directory reached; the root is "".
    let mut cur = String::new();
    let mut links = 0;
    while let Some(part) = todo.pop() {
        if part == ".." {
            cur.truncate(cur.rfind('/').unwrap_or(0));
            continue;
        }
        let here = format!("{cur}/{part}");
        // HERE and what is still to follow, its `..` kept: resolved unseen,
        // they could name another path than the one the link wrote.
        let unfollowed = || {
            let mut path = here.clone();
            for part in todo.iter().rev() {
                path.push('/');
                path.push_str(part);
            }
            if wants_dir {
                path.push('/');
            }
            path
        };
        // Before the tree is asked: its /run (the dump's live one, say) has
        // what the restored boot's won't.
        if links > 0 && strictly_under_unrestored(&here) {
            return (links, End::Through(unfollowed()));
        }
        if let Some(to) = readlink(&here) {
            links += 1;
            if links > MAX_LINKS {
                return (links, End::Loop);
            }
            if to.starts_with('/') {
                cur.clear();
            }
            // With more path after the link, its target's trailing `/` is
            // only a separator.
            wants_dir |= todo.is_empty() && names_dir(&to);
            todo.extend(parts(&to).rev().map(str::to_string));
            continue;
        }
        let more = wants_dir || !todo.is_empty();
        if !exists(&here) || (more && !is_dir(&here)) {
            return (links, End::Missing(unfollowed()));
        }
        cur = here;
    }
    if cur.is_empty() {
        cur.push('/');
    }
    (links, End::At(cur))
}

/// The link on the path of crypttab's key file K in SYS's tree (the running
/// system's, or --sysroot's, /etc read through its overlay as
/// `Sys::readlink` reads it).  None when K isn't a file the restore brings
/// back (`restorable_key_file`) or no link is on its path, so a dump without
/// one is as before.
pub fn of(sys: &Sys, k: &str) -> Option<Link> {
    if !crate::load::commands::restorable_key_file(k) {
        return None;
    }
    of_path(sys, k)
}

/// Whether K is a path the restore brings back and `resolve` takes: an
/// absolute path in the restored tree, no `..`, not /dev, /proc, /sys or
/// /run or under one.  A `:` is only a name's here: crypttab alone has the
/// `path:device` form, and `restorable_key_file` drops that before a key
/// file reaches `resolve`; GELI's key files and ZFS's keylocation have none.
pub(crate) fn in_restored_tree(k: &str) -> bool {
    crate::load::commands::safe_target_subpath(k) && !under_unrestored(k)
}

/// `of` for a key file K that isn't crypttab's (GELI's): None when K isn't
/// `in_restored_tree` or no link is on its path.
pub fn of_path(sys: &Sys, k: &str) -> Option<Link> {
    // autorewritten
    if !in_restored_tree(k) {
        return None;
    }
    let (links, end) = walk(k, |p| sys.readlink(p), |p| sys.exists(p), |p| sys.is_dir(p));
    if links == 0 {
        return None;
    }
    let (regular, resolved) = match end {
        End::At(p) => (sys.is_file(&p), Some(p)),
        // `Link::refusal` refuses each of these.
        End::Through(p) | End::Missing(p) => (false, Some(p)),
        End::Loop => (false, None),
    };
    Some(Link { resolved, regular })
}

impl Link {
    /// ENTRY (a crypttab entry's JSON) with this link's two fields.
    pub fn into_entry(self, entry: Value) -> Value {
        match entry {
            Value::Obj(o) => Obj(o)
                .set(RESOLVED, self.resolved)
                .set(REGULAR, self.regular)
                .into(),
            other => other,
        }
    }

    /// The link the dump recorded in the crypttab entry E, if any.
    pub(crate) fn recorded(e: &Value) -> Option<Self> {
        Some(Self {
            regular: e.get_bool(REGULAR)?,
            resolved: e.get_str(RESOLVED).map(str::to_string),
        })
    }

    /// Why the restore can't make a keyslot of K through this link, or None:
    /// it leads to a regular file the restore brings back.  (Through a link
    /// into /dev the restored boot may read a raw key device as the source's
    /// did, but the restored tree holds no such file, as with a key file
    /// under /dev itself: `restorable_key_file`.)
    pub(crate) fn refusal(&self, k: &str) -> Option<String> {
        // autorewritten
        match &self.resolved {
            None => Some(format!("{k} is a symbolic link that loops")),
            Some(r) if under_unrestored(r) => Some(format!(
                "{k} is a symbolic link to {r}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
            )),
            Some(r) if !self.regular => Some(format!(
                "{k} is a symbolic link to {r}, which wasn't a regular file when the dump was made (a dangling link, or a directory, FIFO or device)"
            )),
            Some(_) => None,
        }
    }
}

/// The exit status of `key-path`'s refusal of a key file with no symbolic
/// link on its path in the restored tree (2 is bad usage): missing there,
/// most likely, as a missing key file always failed the key step.
pub const REFUSED: u8 = 3;

/// The exit status of `key-path`'s refusal of a key file with a symbolic
/// link on its path in the restored tree (`--expect`'s refusal is one): the
/// key step with --key-file goes on without its keyslot, as the plan does
/// for a link the dump found (`or_fail`, `Kept::Given`).
pub const REFUSED_LINK: u8 = 4;

/// Why `resolve` refused a key file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub text: String,
    /// A symbolic link is on its path in the restored tree.
    pub linked: bool,
}

/// K (a key file's absolute path on the restored system) as the restored
/// system reads it from the restored tree TARGET: every link followed
/// inside TARGET, as the dump follows them in the source's tree (`walk`).
/// Refused: K not a path the restore brings back, a loop, a target that
/// isn't there, isn't a regular file, lies under /dev, /proc, /sys or /run
/// or is reached through one of them, one other than EXPECT (the path on the
/// restored system, when given), and a name with a newline (the shell's
/// `$(...)` could cut it).
pub(crate) fn resolve(target: &str, k: &str, expect: Option<&str>) -> Result<PathBuf, Refused> {
    // autorewritten
    if !in_restored_tree(k) {
        return Err(Refused {
            text: format!(
                "{k}: not a file in the restored tree (under /dev, /proc, /sys or /run, or not an absolute path without `..`)"
            ),
            linked: false,
        });
    }
    let inside = |p: &str| Path::new(target).join(p.trim_start_matches('/'));
    let (links, end) = walk(
        k,
        |p| {
            let to = std::fs::read_link(inside(p)).ok()?;
            Some(to.to_string_lossy().into_owned())
        },
        |p| inside(p).symlink_metadata().is_ok(),
        |p| inside(p).is_dir(),
    );
    let refused = |why: String| {
        Err(Refused {
            text: format!("{k}: {why}"),
            linked: links > 0,
        })
    };
    let on = match end {
        End::At(p) => p,
        End::Loop => {
            return refused("a symbolic link that loops (too many symlinks)".to_string());
        }
        End::Through(p) => {
            return refused(format!(
                "a symbolic link on its path leads through {p}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
            ));
        }
        End::Missing(p) if links > 0 => {
            return refused(format!(
                "leads to {p}, not in the restored tree {target} (a dangling link, or a link through something that isn't a directory)"
            ));
        }
        End::Missing(_) => {
            return refused(format!(
                "not in the restored tree {target} (missing, or a part of its path isn't a directory)"
            ));
        }
    };
    // A link to /dev itself, or K written `//dev/x`.
    if under_unrestored(&on) {
        return refused(format!(
            "leads to {on}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
        ));
    }
    let real = inside(&on);
    match real.symlink_metadata() {
        Ok(m) if m.is_file() => {}
        Ok(m) if m.is_dir() => return refused(format!("leads to {on}, a directory")),
        Ok(_) => {
            return refused(format!(
                "leads to {on}, not a regular file (a FIFO, socket or device)"
            ));
        }
        Err(e) => return refused(format!("{}: {e}", real.display())),
    }
    // Compared as paths, from the root: `//`, `.` and a trailing `/` in
    // EXPECT don't count.
    if let Some(e) = expect
        && Path::new("/").join(e) != Path::new(&on)
    {
        return refused(format!(
            "leads to {on}, not {e} (a symbolic link on its path)"
        ));
    }
    if target.contains('\n') || on.contains('\n') {
        return refused("leads to a name with a newline in it".to_string());
    }
    Ok(real)
}

const USAGE: &str =
    "usage: bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn | --why-on-stdout]\n";

/// `bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn |
/// --why-on-stdout]`: the boot stage's key steps (load's
/// `restored_key_files`).  Prints `KEY_FILE` as the restored system in
/// TARGET reads it (`resolve`); else says why not, where the flag asks for
/// it (`Why`), and exits `REFUSED`, or `REFUSED_LINK` when a symbolic link
/// is on its path in TARGET.  Reads only; writes nothing.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    let bad_usage = || {
        eprint!("{USAGE}");
        2
    };
    let mut pos: Vec<&str> = Vec::new();
    let mut expect: Option<&str> = None;
    let mut why = Why::Stderr;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--expect" => match it.next() {
                Some(e) => expect = Some(e),
                None => return bad_usage(),
            },
            "--warn" => why = Why::Warn,
            "--why-on-stdout" => why = Why::Stdout,
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            s => pos.push(s),
        }
    }
    let [target, k] = pos[..] else {
        return bad_usage();
    };
    match resolve(target, k, expect) {
        Ok(p) => {
            if p != Path::new(target).join(k.trim_start_matches('/')) {
                eprintln!(
                    "bko-holt key-path: {k} is {} in the restored tree",
                    p.display()
                );
            }
            let mut out = std::io::stdout().lock();
            // Two writes: a path that can't go out then stays buffered, and
            // `print::lost` tells it at the end.  In one, std drops it.
            let _ = out.write_all(p.as_os_str().as_bytes());
            let _ = out.write_all(b"\n");
            0
        }
        Err(Refused { text, linked }) => {
            match why {
                Why::Stderr => eprintln!("bko-holt key-path: {text}"),
                Why::Warn => eprintln!("warning: bko-holt key-path: {text}"),
                Why::Stdout => println!("bko-holt key-path: {text}"),
            }
            if linked { REFUSED_LINK } else { REFUSED }
        }
    }
}

/// Where `key-path` says why it refused a key file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// Standard error: the step fails on it.
    Stderr,
    /// Standard error, `warning: ` first (--warn): the step goes on.
    Warn,
    /// Standard output (--why-on-stdout), for the script to print as a
    /// warning or not, once it knows which.
    Stdout,
}

/// The shell words of the boot stage's call, `"${BKO_HOLT:-bko-holt}"
/// key-path T K`, with `--expect K` when EXPECT (a recorded key file: no link
/// on its path) and WHY's flag.  exec gives a key step `BKO_HOLT`, the
/// bko-holt that runs the plan, so the plan names no machine's path; typed by
/// hand, the call finds the bko-holt on PATH.
pub(crate) fn call(t: &str, k: &str, expect: bool, why: Why) -> String {
    // autorewritten
    use crate::load::shell_quote;
    let (t, k) = (shell_quote(t), shell_quote(k));
    let expect = if expect {
        format!(" --expect {k}")
    } else {
        String::new()
    };
    let flag = match why {
        Why::Stderr => "",
        Why::Warn => " --warn",
        Why::Stdout => " --why-on-stdout",
    };
    format!("\"${{BKO_HOLT:-bko-holt}}\" key-path {t} {k}{expect}{flag}")
}

/// The variable a key step's script holds the resolved key file in, quoted
/// for the cryptsetup words after it.
pub(crate) const VAR: &str = "\"$k\"";

/// What still opens the container when a key step refuses its key file, and
/// so how to go on (`refused_text`).  Each kind has the keyslot that
/// crypttab's `key-slot=N` names, if any: the only one the restored boot
/// tries.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kept<'a> {
    /// The temporary key it was made with, which only the step after this
    /// one removes.
    Temp(Option<u64>),
    /// The temporary key it was made with and, beside it, the passphrase
    /// named here (the new one asked for, or GRUB's).  This step removes the
    /// temporary key after adding the key file's keyslot, so a second run of
    /// it may find that key gone, as it may after a reboot, which clears
    /// `RUN_DIR`.
    TempOr(&'a str, Option<u64>),
    /// This stage was given --key-file (first field, shell-quoted).  The
    /// container may have been made with that key, or with another key of
    /// the format stage: its own --key-file or, without one, a temporary
    /// key, which nothing removes after a failed step (beside it, with
    /// GRUB's cryptodisk or mkinitcpio's encrypt hook, the new passphrase).
    ///
    /// A key file refused with a symbolic link on its path (`REFUSED_LINK`)
    /// gets a warning and no keyslot, once --key-file's key is shown to open
    /// the container: as the plan does for such a link the dump found
    /// (luks's note), the link left as restored.  With `key-slot=N` the key
    /// must open keyslot N: the format stage, which saw no link, left N free
    /// for the key file and put its own key in another.
    ///
    /// The last field is the temporary key's file (`RUN_DIR/keys/NAME`; None
    /// when `OPEN_AS` can't name one, so no format stage made one).  Once
    /// --key-file's key is shown to open the container, that key's keyslot
    /// is removed while the run has the file
    /// (`commands::given_temp_key_removal`), as the step's body does after
    /// adding the key file's keyslot.
    Given(&'a str, Option<u64>, Option<&'a str>),
}

/// `or_fail`'s text when `key-path` refuses `OPEN_AS`'s key file K on UNDER.
/// LINKED: with a symbolic link on its path (`REFUSED_LINK`); with
/// `Kept::Given`, --key-file's key then didn't open UNDER either, or not the
/// keyslot crypttab's `key-slot=` names.
fn refused_text(k: &str, open_as: &str, under: &str, kept: Kept<'_>, linked: bool) -> String {
    // autorewritten
    let also =
        "beside the passphrase asked for with GRUB's cryptodisk or mkinitcpio's encrypt hook";
    let opens = match kept {
        Kept::Temp(_) => format!("The temporary key is kept, and {under} still opens with it."),
        Kept::TempOr(beside, _) => format!(
            "No keyslot was changed: {under} still opens with the temporary key while this run has it, else with {beside}."
        ),
        Kept::Given(..) if !linked => format!(
            "No keyslot was changed: {under} opens as it did, with --key-file's key if the format stage was given it, else with the temporary key (kept, {also})."
        ),
        Kept::Given(_, Some(n), _) => format!(
            "Nor does --key-file's key open keyslot {n} of {under}, the only keyslot the restored boot tries (crypttab's key-slot={n}): the format stage left it free for {k} and made {under} with another key in another keyslot, its own --key-file's, else a temporary key (kept, {also}). No keyslot was changed."
        ),
        Kept::Given(_, None, _) => format!(
            "Nor does --key-file's key open {under}: the format stage made it with another key, its own --key-file's, else a temporary key (kept, {also}). No keyslot was changed."
        ),
    };
    let (Kept::Temp(pin) | Kept::TempOr(_, pin) | Kept::Given(_, pin, _)) = kept;
    let go_on = match pin {
        _ if !linked => format!(
            "put {k} back in the restored tree as the source had it (the backup may not hold it), and run the boot stage again"
        ),
        Some(n) => key_in_keyslot(n, k, open_as, under, kept),
        None => {
            let again = if matches!(kept, Kept::Given(..)) {
                "run the boot stage again with the format stage's --key-file, if it had one; else "
            } else {
                ""
            };
            format!(
                "{again}start again from the format stage with --key-file {open_as}=FILE, and the same at the boot stage (FILE: the key the source read at boot, or a passphrase): that boot stage adds no keyslot of {k}, which stays as restored, and {open_as} opens with FILE's key; or, if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again"
            )
        }
    };
    format!(
        "{open_as}: no keyslot of the restored key file {k}: bko-holt key-path refused it (above). {opens} To go on, {go_on}"
    )
}

/// How to go on after a link's refusal when crypttab's `key-slot=` names
/// keyslot N: the key the restored boot opens UNDER with must be in N, and a
/// format stage, which sees no link, leaves N free for K again
/// (`file_added`) whatever its --key-file.  Starting again from there can't
/// help, so the key goes in N by hand, with a key that opens UNDER now (OLD).
fn key_in_keyslot(n: u64, k: &str, open_as: &str, under: &str, kept: Kept<'_>) -> String {
    // autorewritten
    let old = match kept {
        Kept::Given(..) => "the format stage's --key-file, else the temporary key".to_string(),
        Kept::Temp(_) => "the temporary key".to_string(),
        Kept::TempOr(beside, _) => format!(
            "the temporary key while this run has it, else leave --key-file=OLD out and type {beside}"
        ),
    };
    // The format stage's key is in the first other keyslot M (luks's
    // `format_slot`, `other_keyslots`; the plan-level test
    // `a_key_slot_refusal_names_the_format_stage_keyslot` ties the two).
    // If that is a temporary key, the boot stage with --key-file removes it
    // once FILE's key is shown to open keyslot N, but only while the run
    // still has the key's file (`Kept::Given`'s last field), which a reboot
    // clears.  After one it is removed by number: luksKillSlot asks for
    // another key, FILE's, which the boot stage has just shown opens N, so M
    // is never the last keyslot that opens UNDER.
    // If it is the format stage's own --key-file, it stays, as after any
    // boot stage.  The stages are run apart, so a boot stage without
    // --key-file (`Kept::Temp`, `Kept::TempOr`) may follow such a format
    // stage too: hence the "if", whatever is KEPT.
    let m = crate::load::commands::other_keyslots(n)
        .next()
        .unwrap_or_default();
    format!(
        "if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again; else put a key you have in keyslot {n} (cryptsetup luksAddKey --key-slot={n} --key-file=OLD {under} FILE, OLD: {old}; starting again from the format stage leaves keyslot {n} free for {k} again) and run the boot stage again with --key-file {open_as}=FILE: it then adds no keyslot of {k}, which stays as restored, and the restored boot opens {under} with FILE's key in keyslot {n}; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {m} while this run still has the key, else (a reboot since) the key stays in keyslot {m}: remove it then (cryptsetup luksKillSlot --key-file=FILE {under} {m})"
    )
}

/// The text a key step prints, its exit status after it, when its `key-path`
/// call fails other than by refusing: no bko-holt found, most likely.
fn call_failed(open_as: &str) -> String {
    format!(
        "{open_as}: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so no keyslot was changed; exit status"
    )
}

/// The script's words that print `key-path`'s reason (`Why::Stdout`, in `$k`).
const PRINT_WHY: &str = "printf '%s\\n' \"$k\" >&2";

/// A key step's script whose key file must get its keyslot (the temporary key
/// goes after it, or no other keyslot may open the container): K resolved in
/// T into `$k`, then BODY.
///
/// When `key-path` refuses K, the step fails there, before any keyslot is
/// added or the temporary key removed, so the boot stage can run again.  It
/// says what still opens UNDER (KEPT) and how to go on, or, when `key-path`
/// itself couldn't run, that.  Only with --key-file (`Kept::Given`) may a
/// link's refusal be no failure: `given_despite_link`.
pub(crate) fn or_fail(
    t: &str,
    k: &str,
    open_as: &str,
    under: &str,
    kept: Kept<'_>,
    body: &str,
) -> String {
    // autorewritten
    use crate::load::shell_quote;
    let say = |linked| shell_quote(&refused_text(k, open_as, under, kept, linked));
    let no_link = format!("echo {} >&2; exit $s", say(false));
    let link = format!("echo {} >&2; exit {REFUSED_LINK}", say(true));
    let (why, no_link, link) = match kept {
        Kept::Temp(_) | Kept::TempOr(..) => (Why::Stderr, no_link, link),
        // The reason comes on standard output, into `$k`: the script prints
        // it, as a warning only where the step goes on, so a refusal that
        // fails the step is never labelled one.
        Kept::Given(given, pin, tmp) => (
            Why::Stdout,
            format!("{PRINT_WHY}; {no_link}"),
            given_despite_link(k, open_as, under, given, pin, tmp, &link),
        ),
    };
    format!(
        "k=$({}) || {{ s=$?; case $s in {REFUSED}) {no_link} ;; {REFUSED_LINK}) {link} ;; *) echo {} \"$s\" >&2; exit $s ;; esac; }}; {body}",
        call(t, k, false, why),
        shell_quote(&call_failed(open_as)),
    )
}

/// What `or_fail`'s script does with --key-file (`Kept::Given`'s fields:
/// GIVEN, PIN, TMP) when K is refused with a link on its path.
///
/// If --key-file's key opens UNDER (with crypttab's `key-slot=N`, PIN, opens
/// keyslot N), nothing is locked out: K gets no keyslot, the step a `warning:`
/// (it `warns`), and the only keyslot changed is that of the temporary key a
/// format stage without --key-file made.  That one goes, while the run has
/// the key (`commands::given_temp_key_removal`, after which --key-file's key
/// must still open UNDER, keyslot N with a pin).  If the key doesn't open it,
/// FAIL.  Any other failure of cryptsetup is the step's.
fn given_despite_link(
    k: &str,
    open_as: &str,
    under: &str,
    given: &str,
    pin: Option<u64>,
    tmp: Option<&str>,
    fail: &str,
) -> String {
    // autorewritten
    use crate::load::commands::{given_temp_key_removal, luks_key_test, luks_key_test_slot};
    use crate::load::shell_quote;
    let dev = shell_quote(under);
    let (opens, in_slot, slot) = match pin {
        // Keyslot N is asked only once the key opens some keyslot.  Alone,
        // its test exits 1 both when N is empty and when --key-file can't be
        // read (or another bad parameter); the first test tells these apart,
        // so the text that the key doesn't open N comes only when N is empty
        // or holds another key.
        Some(n) => (
            luks_key_test_slot(given, n, &dev, "exit 0", "exit 2"),
            format!(" in keyslot {n}, as crypttab's key-slot={n} asks"),
            format!(" --key-slot={n}"),
        ),
        None => ("exit 0".to_string(), String::new(), String::new()),
    };
    // Run in a subshell: 0 opens, 2 doesn't, anything else is cryptsetup's
    // own failure (said, its status kept).
    let test = luks_key_test(given, &dev, &opens, "exit 2");
    let skipped = shell_quote(&format!(
        "warning: {open_as}: the restored key file {k} has a symbolic link on its path that bko-holt key-path refused (the warning above): no keyslot of it is added, and it stays as restored; {open_as} opens with --key-file's key{in_slot}, as the plan does for such a link the dump found"
    ));
    let drop_temp = tmp.map_or_else(String::new, |tmp| {
        let keep_test = format!("cryptsetup open --test-passphrase{slot} --key-file={given} {dev}");
        let removal = given_temp_key_removal(
            tmp,
            given,
            under,
            open_as,
            "--key-file's key",
            &keep_test,
            false,
            true,
        );
        format!("{removal}; ")
    });
    format!(
        "( {test} ); o=$?; case $o in 0) printf 'warning: %s\\n' \"$k\" >&2; echo {skipped} >&2; {drop_temp}exit 0 ;; 2) {PRINT_WHY}; {fail} ;; *) {PRINT_WHY}; exit $o ;; esac"
    )
}

/// A key step's script whose keyslot can be left out (a recorded key file
/// crypttab doesn't name: another keyslot opens the container): K resolved in
/// T into `$k`, then BODY.  When `key-path` refuses K: a `warning:` (the step
/// `warns`, so the terminal has it), and no keyslot of K.  Any other failure
/// of the call (bko-holt not found) fails the step.  EXPECT: K's path must
/// have no link (`call`).
pub(crate) fn or_warn(
    t: &str,
    k: &str,
    open_as: &str,
    expect: bool,
    warning: &str,
    body: &str,
) -> String {
    or_warn_else(t, k, open_as, expect, warning, body, "")
}

/// `or_warn`, with the commands REFUSED (none when empty) run after the
/// warning.  The --key-file key step's: the temporary key a format stage
/// without --key-file left goes then, once --key-file's key opens the
/// container (`commands::given_temp_key_removal`).
pub(crate) fn or_warn_else(
    t: &str,
    k: &str,
    open_as: &str,
    expect: bool,
    warning: &str,
    body: &str,
    refused: &str,
) -> String {
    // autorewritten
    use crate::load::shell_quote;
    let refused = if refused.is_empty() {
        String::new()
    } else {
        format!(" {refused};")
    };
    format!(
        "if k=$({}); then {body}; else s=$?; case $s in {REFUSED}|{REFUSED_LINK}) ;; *) echo {} \"$s\" >&2; exit $s ;; esac; echo {} >&2;{refused} fi",
        call(t, k, expect, Why::Warn),
        shell_quote(&call_failed(open_as)),
        shell_quote(&format!("warning: {warning}"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::shell_quote;
    use crate::testutil::{TempDir, Tree};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::process::Command;

    #[test]
    fn under_unrestored_paths() {
        // autorewritten
        for d in ["/dev", "/proc", "/sys", "/run"] {
            let below = format!("{d}/keys/k");
            assert!(under_unrestored(d) && !strictly_under_unrestored(d), "{d}");
            assert!(under_unrestored(&below), "{below}");
            assert!(strictly_under_unrestored(&below), "{below}");
        }
        for p in ["/devices/k", "/runner", "/etc/run", "dev/k", "/", ""] {
            assert!(!under_unrestored(p) && !strictly_under_unrestored(p), "{p}");
        }
        assert_eq!(UNRESTORED.len(), 4);
    }

    /// What a made-up tree has at a path.
    #[derive(Clone)]
    enum Node {
        Dir,
        File,
        To(String),
    }

    /// `walk` of K over TREE: the links followed and where it ends, then what
    /// it asked, in order: L (a link?), E (there?) or D (a directory?) before
    /// each path.
    fn walked(tree: &HashMap<String, Node>, k: &str) -> String {
        // autorewritten
        let asked = RefCell::new(String::new());
        let ask = |what: &str, p: &str| {
            asked.borrow_mut().extend([" ", what, p]);
            tree.get(p).cloned()
        };
        let (links, end) = walk(
            k,
            |p| match ask("L", p) {
                Some(Node::To(to)) => Some(to),
                _ => None,
            },
            |p| ask("E", p).is_some(),
            |p| matches!(ask("D", p), Some(Node::Dir)),
        );
        let end = match end {
            End::At(p) => format!("at {p}"),
            End::Through(p) => format!("through {p}"),
            End::Missing(p) => format!("missing {p}"),
            End::Loop => "loop".to_string(),
        };
        format!("{k} -> {links} {end}:{}", asked.into_inner())
    }

    /// Where a path ends and every question asked on the way: below /dev,
    /// /proc, /sys and /run nothing is asked once a link was followed, and a
    /// directory is asked for only when more path or a trailing `/` follows.
    #[test]
    fn walk_asks_the_tree_in_order() {
        // autorewritten
        let mut tree = HashMap::new();
        for d in ["/etc", "/root", "/dev", "/run"] {
            tree.insert(d.to_string(), Node::Dir);
        }
        for f in ["/etc/k", "/etc/k.", "/root/k", "/run/k", "/k"] {
            tree.insert(f.to_string(), Node::File);
        }
        for (l, to) in [
            ("/etc/abs", "/root/k"),
            ("/etc/rel", "k"),
            ("/etc/up", ".././../../root//k"),
            ("/etc/root", "/root/"),
            ("/etc/top", "/"),
            ("/etc/slash", "/root/k/"),
            ("/etc/dot", "/root/k/."),
            ("/etc/two", "abs"),
            ("/etc/run", "/run/x/../y/"),
            ("/etc/devup", "/dev/../root/k"),
            ("/etc/gone", "no/../k"),
            ("/etc/file", "k/../x"),
        ] {
            tree.insert(l.to_string(), Node::To(to.to_string()));
        }
        for row in [
            // No link.
            "/ -> 0 at /:",
            "/k -> 0 at /k: L/k E/k",
            "/etc/k -> 0 at /etc/k: L/etc E/etc D/etc L/etc/k E/etc/k",
            "/etc/k. -> 0 at /etc/k.: L/etc E/etc D/etc L/etc/k. E/etc/k.",
            "//etc/.//k -> 0 at /etc/k: L/etc E/etc D/etc L/etc/k E/etc/k",
            "/etc/ -> 0 at /etc: L/etc E/etc D/etc",
            "/run/k -> 0 at /run/k: L/run E/run D/run L/run/k E/run/k",
            "/no -> 0 missing /no: L/no E/no",
            "/no/x//y/ -> 0 missing /no/x/y/: L/no E/no",
            "/k/ -> 0 missing /k/: L/k E/k D/k",
            "/k/. -> 0 missing /k/: L/k E/k D/k",
            "/k/x -> 0 missing /k/x: L/k E/k D/k",
            // A link: from the root, from its directory, `..` staying at
            // the root.
            "/etc/abs -> 1 at /root/k: L/etc E/etc D/etc L/etc/abs L/root E/root D/root L/root/k E/root/k",
            "/etc/rel -> 1 at /etc/k: L/etc E/etc D/etc L/etc/rel L/etc/k E/etc/k",
            "/etc/up -> 1 at /root/k: L/etc E/etc D/etc L/etc/up L/root E/root D/root L/root/k E/root/k",
            "/etc/two -> 2 at /root/k: L/etc E/etc D/etc L/etc/two L/etc/abs L/root E/root D/root L/root/k E/root/k",
            "/etc/top -> 1 at /: L/etc E/etc D/etc L/etc/top",
            "/etc/top/k -> 1 at /k: L/etc E/etc D/etc L/etc/top L/k E/k",
            // A trailing `/` on its target: a directory at the path's end, a
            // separator before more of it.
            "/etc/root -> 1 at /root: L/etc E/etc D/etc L/etc/root L/root E/root D/root",
            "/etc/root/k -> 1 at /root/k: L/etc E/etc D/etc L/etc/root L/root E/root D/root L/root/k E/root/k",
            "/etc/slash -> 1 missing /root/k/: L/etc E/etc D/etc L/etc/slash L/root E/root D/root L/root/k E/root/k D/root/k",
            "/etc/dot -> 1 missing /root/k/: L/etc E/etc D/etc L/etc/dot L/root E/root D/root L/root/k E/root/k D/root/k",
            "/etc/abs/ -> 1 missing /root/k/: L/etc E/etc D/etc L/etc/abs L/root E/root D/root L/root/k E/root/k D/root/k",
            // Not below /run, but out of /dev itself.
            "/etc/run -> 1 through /run/x/../y/: L/etc E/etc D/etc L/etc/run L/run E/run D/run",
            "/etc/run/z -> 1 through /run/x/../y/z: L/etc E/etc D/etc L/etc/run L/run E/run D/run",
            "/etc/run/z/ -> 1 through /run/x/../y/z/: L/etc E/etc D/etc L/etc/run L/run E/run D/run",
            "/etc/devup -> 1 at /root/k: L/etc E/etc D/etc L/etc/devup L/dev E/dev D/dev L/root E/root D/root L/root/k E/root/k",
            // The rest as the link wrote it.
            "/etc/gone -> 1 missing /etc/no/../k: L/etc E/etc D/etc L/etc/gone L/etc/no E/etc/no",
            "/etc/file -> 1 missing /etc/k/../x: L/etc E/etc D/etc L/etc/file L/etc/k E/etc/k D/etc/k",
        ] {
            let (k, _) = row.split_once(" -> ").unwrap();
            assert_eq!(walked(&tree, k), row);
        }
    }

    /// As many links as Linux follows, and no more.
    #[test]
    fn walk_ends_a_loop() {
        // autorewritten
        assert_eq!(MAX_LINKS, 40);
        let mut tree = HashMap::from([("/0".to_string(), Node::File)]);
        for n in 1..=41 {
            tree.insert(format!("/{n}"), Node::To(format!("{}", n - 1)));
        }
        let followed = walked(&tree, "/40");
        assert!(followed.starts_with("/40 -> 40 at /0: L/40 "), "{followed}");
        let looped = walked(&tree, "/41");
        assert!(looped.starts_with("/41 -> 41 loop: L/41 "), "{looped}");
        assert!(looped.ends_with(" L/2 L/1"), "{looped}");
    }

    /// A tree with a regular file at each of FILES and the links LINKS.
    fn tree(tag: &str, files: &[&str], links: &[(&str, &str)]) -> (Tree, String) {
        // autorewritten
        let tree = Tree::new(tag);
        for f in files {
            tree.file(f, b"x");
        }
        for (l, to) in links {
            tree.symlink(l, to);
        }
        let t = tree.root().to_string_lossy().into_owned();
        (tree, t)
    }

    /// A FIFO at P in TREE, in a directory that is there.
    fn mkfifo(tree: &Tree, p: &str) {
        let made = Command::new("mkfifo").arg(tree.p(p)).status();
        assert!(made.unwrap().success());
    }

    /// A plain file is itself; links are followed inside the tree as a
    /// chroot would follow them.
    #[test]
    fn resolve_follows_links_inside_the_tree() {
        // autorewritten
        let (_tree, t) = tree(
            "keylink-follow",
            &[
                "/crypto_keyfile.bin",
                "/root/k",
                "/var/keys/home.key",
                "/k",
                "/a:b",
            ],
            &[
                ("/etc/keys/root.key", "/root/k"),
                ("/etc/keys/up.key", "../../../../../k"),
                ("/etc/hk", "/var/keys"),
                ("/etc/hk2", "/var/keys/"),
                ("/etc/keys/devup.key", "/dev/../root/k"),
            ],
        );
        std::fs::create_dir(Path::new(&t).join("dev")).unwrap();
        let file = |f: &str| Ok(PathBuf::from(format!("{t}{f}")));
        for (k, f) in [
            ("/crypto_keyfile.bin", "/crypto_keyfile.bin"),
            ("//./crypto_keyfile.bin", "/crypto_keyfile.bin"),
            ("/a:b", "/a:b"),
            // From the tree's root, never the rescue system's.
            ("/etc/keys/root.key", "/root/k"),
            ("/etc/keys/up.key", "/k"),
            // A directory link on the way.
            ("/etc/hk/home.key", "/var/keys/home.key"),
            ("/etc/hk2/home.key", "/var/keys/home.key"),
            // `..` out of /dev itself is followed (boot has /dev too).
            ("/etc/keys/devup.key", "/root/k"),
        ] {
            assert_eq!(resolve(&t, k, None), file(f), "{k}");
            assert_eq!(resolve(&format!("{t}/"), k, None), file(f), "{k}");
            // --expect, however it is written.
            for expect in [f, &f[1..], &format!("//.{f}/"), &format!("{f}/.")] {
                assert_eq!(resolve(&t, k, Some(expect)), file(f), "{k} {expect}");
            }
        }
    }

    /// Every refusal's text, and whether a link was on the path.
    #[test]
    fn resolve_refuses() {
        // autorewritten
        use std::os::unix::ffi::OsStrExt;
        let (tree, t) = tree(
            "keylink-refuse",
            // /run and /dev may hold something (a /run the backup kept, or
            // one still bound into the tree): the restored boot's don't.
            &[
                "/root/k",
                "/etc/plain.key",
                "/run/keys/k",
                "/dev/sdz",
                "/new\nline",
            ],
            &[
                ("/etc/keys/root.key", "/root/k"),
                ("/etc/keys/gone.key", "/root/gone"),
                ("/etc/keys/up-gone.key", "../nowhere/../k"),
                ("/etc/keys/a", "b"),
                ("/etc/keys/b", "a"),
                ("/etc/keys/dir.key", "/var/keydir"),
                ("/etc/keys/fifo.key", "../../var/fifo"),
                ("/etc/keys/run.key", "/run/keys/k"),
                ("/etc/keys/dev.key", "../../dev/sdz"),
                ("/etc/keys/devdir.key", "/dev"),
                ("/run/x", "/root/k"),
                ("/etc/keys/via-run.key", "/run/x"),
                ("/etc/keys/run-up.key", "/run/a/../../root/k"),
                ("/etc/keys/slash.key", "/root/k/"),
                ("/etc/keys/newline.key", "/new\nline"),
                ("/etc/hk2", "/var/keydir/"),
                ("/etc/hk3", "/gone3/"),
                ("/etc/hk4", "/run/z/"),
            ],
        );
        tree.dir("/var/keydir").dir("/run/a");
        mkfifo(&tree, "/var/fifo");
        // A target that isn't UTF-8 is looked for with U+FFFD in it.  No file
        // of the target's own name: macOS refuses to make one.
        let bad = std::ffi::OsStr::from_bytes(b"bad\xff");
        std::os::unix::fs::symlink(bad, tree.p("/etc/keys/bad.key")).unwrap();

        let unrestorable = "not a file in the restored tree (under /dev, /proc, /sys or /run, or not an absolute path without `..`)".to_string();
        let missing = format!(
            "not in the restored tree {t} (missing, or a part of its path isn't a directory)"
        );
        let dangling = |to: &str| {
            format!(
                "leads to {to}, not in the restored tree {t} (a dangling link, or a link through something that isn't a directory)"
            )
        };
        let through = |to: &str| {
            format!(
                "a symbolic link on its path leads through {to}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
            )
        };
        let is_dev =
            "leads to /dev, under /dev, /proc, /sys or /run, which the restore doesn't bring back";
        let newline = "leads to a name with a newline in it".to_string();
        let looped = "a symbolic link that loops (too many symlinks)";
        let is = |to: &str, what: &str| format!("leads to {to}, {what}");
        let fifo = "not a regular file (a FIFO, socket or device)";
        for (k, linked, why) in [
            // Not a path the restore brings back at all.
            ("/run/k", false, unrestorable.clone()),
            ("/dev", false, unrestorable.clone()),
            ("/a/../k", false, unrestorable.clone()),
            ("root/k", false, unrestorable),
            ("/crypto_keyfile.bin", false, missing.clone()),
            ("/k:LABEL=X", false, missing.clone()),
            ("/etc/plain.key/x", false, missing.clone()),
            // A trailing `/` names a directory, as open() takes it.
            ("/etc/plain.key/", false, missing.clone()),
            ("/etc/plain.key/.", false, missing.clone()),
            ("/etc/plain.key//", false, missing),
            ("/etc/keys/gone.key", true, dangling("/root/gone")),
            ("/etc/keys/up-gone.key", true, dangling("/etc/nowhere/../k")),
            ("/etc/keys/slash.key", true, dangling("/root/k/")),
            ("/etc/keys/root.key/", true, dangling("/root/k/")),
            ("/etc/hk3/x", true, dangling("/gone3/x")),
            ("/etc/hk3/", true, dangling("/gone3/")),
            ("/etc/keys/bad.key", true, dangling("/etc/keys/bad\u{fffd}")),
            ("/etc/keys/a", true, looped.to_string()),
            ("/var/keydir", false, is("/var/keydir", "a directory")),
            ("/etc/keys/dir.key", true, is("/var/keydir", "a directory")),
            ("/etc/hk2/", true, is("/var/keydir", "a directory")),
            ("/var/fifo", false, is("/var/fifo", fifo)),
            ("/etc/keys/fifo.key", true, is("/var/fifo", fifo)),
            ("/etc/keys/run.key", true, through("/run/keys/k")),
            ("/etc/keys/dev.key", true, through("/dev/sdz")),
            ("/etc/keys/via-run.key", true, through("/run/x")),
            ("/etc/keys/run-up.key", true, through("/run/a/../../root/k")),
            ("/etc/hk4/y", true, through("/run/z/y")),
            ("/etc/keys/devdir.key", true, is_dev.to_string()),
            ("/new\nline", false, newline.clone()),
            ("/etc/keys/newline.key", true, newline),
        ] {
            let text = format!("{k}: {why}");
            assert_eq!(resolve(&t, k, None), Err(Refused { text, linked }), "{k}");
        }

        // --expect: a link on the way, or another path altogether.
        for (k, expect, linked, on) in [
            ("/etc/keys/root.key", "/etc/keys/root.key", true, "/root/k"),
            ("/etc/keys/newline.key", "/x", true, "/new\nline"),
            ("/root/k", "//root/./x", false, "/root/k"),
            ("/root/k", "/root", false, "/root/k"),
        ] {
            let text = format!("{k}: leads to {on}, not {expect} (a symbolic link on its path)");
            let refused = Err(Refused { text, linked });
            assert_eq!(resolve(&t, k, Some(expect)), refused, "{k} {expect}");
        }
        let e = resolve(&t, "/var/keydir", Some("/x")).unwrap_err();
        assert_eq!(e.text, "/var/keydir: leads to /var/keydir, a directory");

        // The tree itself: its name cut by the shell too, or not there.
        tree.file("/t\nree/k", b"x");
        let e = resolve(&format!("{t}/t\nree"), "/k", None).unwrap_err();
        assert_eq!(e.text, "/k: leads to a name with a newline in it");
        let e = resolve(&format!("{t}/none"), "/", None).unwrap_err();
        let gone = format!("/: {t}/none/: No such file or directory (os error 2)");
        assert_eq!((e.text, e.linked), (gone, false));
    }

    /// What `main` prints, and where, and its exit statuses.  `main` writes
    /// to the process's own output, so this test runs itself again as a
    /// child, which calls `main` for each case, MARK before each, and once
    /// more with standard output a pipe nobody reads any more.
    #[test]
    fn main_prints_or_refuses() {
        // autorewritten
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        const CHILD: &str = "BKO_HOLT_TEST_KEYLINK_MAIN";
        const MARK: &str = "=== keylink main ===\n";
        assert_eq!((REFUSED, REFUSED_LINK), (3, 4));
        let usage =
            "usage: bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn | --why-on-stdout]\n";
        assert_eq!(USAGE, usage);
        let cases = |t: &str| {
            let k = format!("{t}/k\n");
            let l_is_k = format!("bko-holt key-path: /l is {t}/k in the restored tree\n");
            let nope = format!(
                "bko-holt key-path: /nope: not in the restored tree {t} (missing, or a part of its path isn't a directory)\n"
            );
            let gone = format!(
                "bko-holt key-path: /gone.key: leads to /gone, not in the restored tree {t} (a dangling link, or a link through something that isn't a directory)\n"
            );
            let warned = |text: &str| format!("warning: {text}");
            let not_l =
                "bko-holt key-path: /l: leads to /k, not /l (a symbolic link on its path)\n";
            let no = String::new;
            // The words, T for the tree; exit status, stdout, stderr.
            vec![
                ("T /k", 0, k.clone(), no()),
                ("T //k", 0, k.clone(), no()),
                ("T /l", 0, k.clone(), l_is_k.clone()),
                ("T /l --warn", 0, k.clone(), l_is_k),
                ("--expect /k T --why-on-stdout /k", 0, k, no()),
                ("T /l --expect /l", 4, no(), not_l.to_string()),
                ("T /nope", 3, no(), nope.clone()),
                ("T /nope --warn", 3, no(), warned(&nope)),
                ("T /nope --why-on-stdout", 3, nope, no()),
                ("T /gone.key", 4, no(), gone.clone()),
                ("T /gone.key --warn", 4, no(), warned(&gone)),
                ("T /gone.key --warn --why-on-stdout", 4, gone.clone(), no()),
                ("T /gone.key --why-on-stdout --warn", 4, no(), warned(&gone)),
                ("", 2, no(), usage.to_string()),
                ("T", 2, no(), usage.to_string()),
                ("T /k /k", 2, no(), usage.to_string()),
                ("T /k --other", 2, no(), usage.to_string()),
                ("T /k --expect /k --expect", 2, no(), usage.to_string()),
                ("-h", 0, usage.to_string(), no()),
                ("T /k /k --help", 0, usage.to_string(), no()),
            ]
        };
        if let Ok(t) = std::env::var(CHILD) {
            for (words, ..) in cases(&t) {
                let args: Vec<String> = words
                    .split_whitespace()
                    .map(|w| if w == "T" { t.clone() } else { w.to_string() })
                    .collect();
                print!("{MARK}");
                eprint!("{MARK}");
                let status = main(&args);
                println!("exit {status}");
            }
            print!("{MARK}");
            eprint!("{MARK}");
            // Standard input ends once nobody reads standard output.
            std::io::stdin().read_line(&mut String::new()).unwrap();
            let status = main(&[t, "/k".to_string()]);
            let lost = crate::print::lost().is_some();
            eprint!("exit {status}, lost: {lost}\n{MARK}");
            return;
        }
        let (_tree, t) = tree(
            "keylink-main",
            &["/k"],
            &[("/l", "/k"), ("/gone.key", "/gone")],
        );
        let cases = cases(&t);
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "keylink::tests::main_prints_or_refuses"])
            .args(["--nocapture", "--test-threads", "1"])
            .env(CHILD, &t)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Read up to the last MARK, then closed; standard input's end after.
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut out = String::new();
        while out.matches(MARK).count() <= cases.len() {
            assert_ne!(stdout.read_line(&mut out).unwrap(), 0, "{out}");
        }
        drop(stdout);
        let err = child.wait_with_output().unwrap().stderr;
        let err = String::from_utf8_lossy(&err);
        // Before the first MARK and after the last, the test harness's own.
        let [out, err] = [&*out, &*err].map(|text| text.split(MARK).collect::<Vec<_>>());
        let n = cases.len();
        assert_eq!([out.len(), err.len()], [n + 2, n + 3], "{out:?} {err:?}");
        assert_eq!(err[n + 1], "exit 0, lost: true\n");
        for (i, (words, status, stdout, stderr)) in cases.iter().enumerate() {
            let stdout = format!("{stdout}exit {status}\n");
            assert_eq!(out[i + 1], stdout, "{words}: stdout");
            assert_eq!(err[i + 1], *stderr, "{words}: stderr");
        }
    }

    /// The whole text of each refusal: what still opens the container, then
    /// how to go on.
    #[test]
    fn refusal_texts() {
        // autorewritten
        let put_back = "put /k back in the restored tree as the source had it (the backup may not hold it), and run the boot stage again";
        let start_again = "start again from the format stage with --key-file root=FILE, and the same at the boot stage (FILE: the key the source read at boot, or a passphrase): that boot stage adds no keyslot of /k, which stays as restored, and root opens with FILE's key; or, if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again";
        let given_again = format!(
            "run the boot stage again with the format stage's --key-file, if it had one; else {start_again}"
        );
        // With crypttab's key-slot=N: never the format stage again, which
        // leaves N free for the key file again.  M is the format stage's
        // keyslot, the first other one; the advice on it holds only if that
        // stage had no --key-file, whatever this one was given.
        let by_hand = |n: u64, m: u64, old: &str| {
            format!(
                "if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again; else put a key you have in keyslot {n} (cryptsetup luksAddKey --key-slot={n} --key-file=OLD /dev/vdb3 FILE, OLD: {old}; starting again from the format stage leaves keyslot {n} free for /k again) and run the boot stage again with --key-file root=FILE: it then adds no keyslot of /k, which stays as restored, and the restored boot opens /dev/vdb3 with FILE's key in keyslot {n}; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {m} while this run still has the key, else (a reboot since) the key stays in keyslot {m}: remove it then (cryptsetup luksKillSlot --key-file=FILE /dev/vdb3 {m})"
            )
        };
        let old_temp = "the temporary key";
        let old_or = "the temporary key while this run has it, else leave --key-file=OLD out and type GRUB's";
        let old_given = "the format stage's --key-file, else the temporary key";
        let temp = "The temporary key is kept, and /dev/vdb3 still opens with it.";
        let or_grub = "No keyslot was changed: /dev/vdb3 still opens with the temporary key while this run has it, else with GRUB's.";
        let as_it_did = "No keyslot was changed: /dev/vdb3 opens as it did, with --key-file's key if the format stage was given it, else with the temporary key (kept, beside the passphrase asked for with GRUB's cryptodisk or mkinitcpio's encrypt hook).";
        let nor_any = "Nor does --key-file's key open /dev/vdb3: the format stage made it with another key, its own --key-file's, else a temporary key (kept, beside the passphrase asked for with GRUB's cryptodisk or mkinitcpio's encrypt hook). No keyslot was changed.";
        let nor_2 = "Nor does --key-file's key open keyslot 2 of /dev/vdb3, the only keyslot the restored boot tries (crypttab's key-slot=2): the format stage left it free for /k and made /dev/vdb3 with another key in another keyslot, its own --key-file's, else a temporary key (kept, beside the passphrase asked for with GRUB's cryptodisk or mkinitcpio's encrypt hook). No keyslot was changed.";
        let (no_link, link) = (false, true);
        let temp_or = |pin| Kept::TempOr("GRUB's", pin);
        let given = |pin| Kept::Given("/g", pin, None);
        for (kept, linked, opens, go_on) in [
            (Kept::Temp(None), no_link, temp, put_back),
            (Kept::Temp(Some(0)), no_link, temp, put_back),
            (Kept::Temp(None), link, temp, start_again),
            (Kept::Temp(Some(0)), link, temp, &by_hand(0, 1, old_temp)),
            (temp_or(None), no_link, or_grub, put_back),
            (temp_or(Some(1)), no_link, or_grub, put_back),
            (temp_or(None), link, or_grub, start_again),
            (temp_or(Some(1)), link, or_grub, &by_hand(1, 0, old_or)),
            (given(None), no_link, as_it_did, put_back),
            (given(Some(2)), no_link, as_it_did, put_back),
            (given(None), link, nor_any, &given_again),
            (given(Some(2)), link, nor_2, &by_hand(2, 0, old_given)),
        ] {
            let text = format!(
                "root: no keyslot of the restored key file /k: bko-holt key-path refused it (above). {opens} To go on, {go_on}"
            );
            let refused = refused_text("/k", "root", "/dev/vdb3", kept, linked);
            assert_eq!(refused, text, "{kept:?} {linked}");
        }
        assert_eq!(
            call_failed("root"),
            "root: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so no keyslot was changed; exit status"
        );
    }

    /// The scripts, word for word, with names the shell needs quoted.
    #[test]
    fn scripts() {
        // autorewritten
        use crate::load::commands::{given_temp_key_removal, luks_key_test, luks_key_test_slot};
        assert_eq!(VAR, "\"$k\"");
        for (t, k, expect, why, words) in [
            ("/t", "/k", false, Why::Stderr, "/t /k"),
            ("/a b", "/k", false, Why::Warn, "'/a b' /k --warn"),
            ("/t", "/k", false, Why::Stdout, "/t /k --why-on-stdout"),
            ("/t", "/k", true, Why::Stderr, "/t /k --expect /k"),
            ("/t", "/k", true, Why::Warn, "/t /k --expect /k --warn"),
            ("/", "/k k", true, Why::Stderr, "/ '/k k' --expect '/k k'"),
        ] {
            let words = format!("\"${{BKO_HOLT:-bko-holt}}\" key-path {words}");
            assert_eq!(call(t, k, expect, why), words);
        }

        let (t, k, name, under) = ("/t t", "/k's", "my root", "/dev/v b");
        let failed = shell_quote(&call_failed(name));
        let script = |kept| or_fail(t, k, name, under, kept, "BODY");
        let say = |kept, linked| shell_quote(&refused_text(k, name, under, kept, linked));
        for kept in [Kept::Temp(Some(1)), Kept::TempOr("GRUB's", None)] {
            let (no_link, link) = (say(kept, false), say(kept, true));
            assert_eq!(
                script(kept),
                format!(
                    "k=$(\"${{BKO_HOLT:-bko-holt}}\" key-path '/t t' '/k'\\''s') || {{ s=$?; case $s in 3) echo {no_link} >&2; exit $s ;; 4) echo {link} >&2; exit 4 ;; *) echo {failed} \"$s\" >&2; exit $s ;; esac; }}; BODY"
                )
            );
        }

        // --key-file: the reason on stdout, for the script to print; with a
        // link, the test of --key-file's key (then of crypttab's keyslot
        // alone), and the temporary key's removal, if one can be there.
        let (given, dev, tmp) = ("'/g g'", "'/dev/v b'", "/run/tmp key");
        let any_slot = luks_key_test(given, dev, "exit 0", "exit 2");
        let in_slot_2 = luks_key_test_slot(given, 2, dev, "exit 0", "exit 2");
        let slot_2 = luks_key_test(given, dev, &in_slot_2, "exit 2");
        let removal = |keep_test: &str| {
            let keep = "--key-file's key";
            given_temp_key_removal(tmp, given, under, name, keep, keep_test, false, true) + "; "
        };
        let removal_any = removal("cryptsetup open --test-passphrase --key-file='/g g' '/dev/v b'");
        let removal_2 =
            removal("cryptsetup open --test-passphrase --key-slot=2 --key-file='/g g' '/dev/v b'");
        let asked = " in keyslot 2, as crypttab's key-slot=2 asks";
        for (pin, tmp, test, in_slot, drop_temp) in [
            (None, None, &any_slot, "", ""),
            (None, Some(tmp), &any_slot, "", &*removal_any),
            (Some(2), None, &slot_2, asked, ""),
            (Some(2), Some(tmp), &slot_2, asked, &*removal_2),
        ] {
            let kept = Kept::Given(given, pin, tmp);
            let (no_link, link) = (say(kept, false), say(kept, true));
            let skipped = shell_quote(&format!(
                "warning: my root: the restored key file /k's has a symbolic link on its path that bko-holt key-path refused (the warning above): no keyslot of it is added, and it stays as restored; my root opens with --key-file's key{in_slot}, as the plan does for such a link the dump found"
            ));
            assert_eq!(
                script(kept),
                format!(
                    "k=$(\"${{BKO_HOLT:-bko-holt}}\" key-path '/t t' '/k'\\''s' --why-on-stdout) || {{ s=$?; case $s in 3) printf '%s\\n' \"$k\" >&2; echo {no_link} >&2; exit $s ;; 4) ( {test} ); o=$?; case $o in 0) printf 'warning: %s\\n' \"$k\" >&2; echo {skipped} >&2; {drop_temp}exit 0 ;; 2) printf '%s\\n' \"$k\" >&2; echo {link} >&2; exit 4 ;; *) printf '%s\\n' \"$k\" >&2; exit $o ;; esac ;; *) echo {failed} \"$s\" >&2; exit $s ;; esac; }}; BODY"
                ),
                "{kept:?}"
            );
        }

        for (expect, refused, flag, then) in [
            (false, "", "", ""),
            (true, "", " --expect '/k'\\''s'", ""),
            (true, "REFUSED", " --expect '/k'\\''s'", " REFUSED;"),
        ] {
            let script = format!(
                "if k=$(\"${{BKO_HOLT:-bko-holt}}\" key-path '/t t' '/k'\\''s'{flag} --warn); then BODY; else s=$?; case $s in 3|4) ;; *) echo {failed} \"$s\" >&2; exit $s ;; esac; echo 'warning: it'\\''s w' >&2;{then} fi"
            );
            let or_else = or_warn_else(t, k, name, expect, "it's w", "BODY", refused);
            assert_eq!(or_else, script);
            if refused.is_empty() {
                assert_eq!(or_warn(t, k, name, expect, "it's w", "BODY"), script);
            }
        }
    }

    /// The scripts under sh, with a key-path that exits HOLT and a
    /// cryptsetup that exits OPENS: exit status, what BODY printed, the whole
    /// of standard error, and the cryptsetup commands run.
    #[test]
    fn scripts_under_sh() {
        // autorewritten
        let d = TempDir::new("keylink-sh");
        let p = |name: &str| d.path().join(name).to_string_lossy().into_owned();
        let program = |name: &str, body: &str| {
            std::fs::write(p(name), format!("#!/bin/sh\n{body}\n")).unwrap();
            crate::testutil::executable(p(name));
        };
        std::fs::create_dir(p("bin")).unwrap();
        // As `main`: the file's path, or for a refusal the reason, after
        // `warning: ` with --warn, on stdout with --why-on-stdout.
        program(
            "holt",
            "o=2; p=; for a; do case $a in --warn) p='warning: ' ;; --why-on-stdout) o=1 ;; esac; done; case $HOLT in 0) echo /t/root/k ;; 3|4) echo \"${p}bko-holt key-path: why $HOLT\" >&$o ;; esac; exit $HOLT",
        );
        // OPENS: 0 opens, 2 no key; A:B is A, and B for one keyslot alone.
        program(
            "bin/cryptsetup",
            &format!(
                "echo \"$*\" >> {}; case \"$*\" in *--key-slot=*) exit \"${{OPENS#*:}}\" ;; esac; exit \"${{OPENS%%:*}}\"",
                shell_quote(&p("log"))
            ),
        );
        // HOLT None: no bko-holt there at all.
        let run = |script: &str, holt: Option<i32>, opens: &str| {
            let _ = std::fs::remove_file(p("log"));
            let o = Command::new("sh")
                .args(["-c", script])
                .env("BKO_HOLT", p(if holt.is_some() { "holt" } else { "none" }))
                .env("HOLT", holt.unwrap_or_default().to_string())
                .env("OPENS", opens)
                .env("PATH", format!("{}:/usr/bin:/bin", p("bin")))
                .output()
                .unwrap();
            let log = std::fs::read_to_string(p("log")).unwrap_or_default();
            (
                o.status.code().unwrap(),
                String::from_utf8(o.stdout).unwrap(),
                String::from_utf8(o.stderr).unwrap(),
                log.lines().map(str::to_string).collect::<Vec<_>>(),
            )
        };
        let body = "echo \"body $k\"";
        let ok = (0, "body /t/root/k\n".to_string(), String::new(), Vec::new());
        let quiet = |status, err: String| (status, String::new(), err, Vec::new());
        let failed = call_failed("root");
        let other = quiet(9, format!("{failed} 9\n"));
        // --key-file's key and the temporary one, two files that differ.
        let (given, tmp) = (p("given"), p("tmp"));
        std::fs::write(&given, b"g").unwrap();
        std::fs::write(&tmp, b"t").unwrap();

        // The file found: BODY.  Refused: why, and how to go on, by whether
        // a link was on the path.  Any other failure of the call says that
        // instead, never that the key file was refused.
        let kinds = [
            Kept::Temp(None),
            Kept::TempOr("GRUB's", Some(1)),
            Kept::Given(&given, Some(1), Some(&tmp)),
        ];
        let or_fail_with = |kept| or_fail("/t", "/k", "root", "/dev/vdb3", kept, body);
        let text = |kept, linked| refused_text("/k", "root", "/dev/vdb3", kept, linked);
        for kept in kinds {
            let s = or_fail_with(kept);
            assert_eq!(run(&s, Some(0), "0"), ok, "{kept:?}");
            let refused = |status, linked| {
                let text = text(kept, linked);
                quiet(status, format!("bko-holt key-path: why {status}\n{text}\n"))
            };
            assert_eq!(run(&s, Some(3), "0"), refused(3, false), "{kept:?}");
            if !matches!(kept, Kept::Given(..)) {
                assert_eq!(run(&s, Some(4), "0"), refused(4, true), "{kept:?}");
            }
            assert_eq!(run(&s, Some(9), "0"), other, "{kept:?}");
        }

        // A link with --key-file: a warning, BODY not run, once its key opens
        // the container (keyslot 1, with crypttab's key-slot=1).  Else the
        // step fails, never labelled a warning: for want of the key (keyslot
        // 1 empty, exit 1, or another key's, 2), or as cryptsetup did (exit 1
        // for any keyslot: --key-file can't be read).
        let opens_with = |slot: &str, key: &str| {
            format!("open --test-passphrase{slot} --key-file={key} /dev/vdb3")
        };
        let old = opens_with("", &tmp);
        let (any, one) = (opens_with("", &given), opens_with(" --key-slot=1", &given));
        let rm = format!("luksRemoveKey /dev/vdb3 {tmp}");
        let why = "bko-holt key-path: why 4\n";
        let failed_on = |status| {
            format!("cryptsetup open --test-passphrase on /dev/vdb3: exit {status}\n{why}")
        };
        let pin1 = Some(1);
        for (pin, with_tmp, opens, status, calls) in [
            (None, false, "0", 0, vec![&any]),
            (None, true, "0", 0, vec![&any, &old, &any, &rm, &any]),
            (None, true, "5", 5, vec![&any]),
            (pin1, true, "0", 0, vec![&any, &one, &old, &one, &rm, &one]),
            (pin1, true, "0:1", 4, vec![&any, &one]),
            (pin1, true, "0:2", 4, vec![&any, &one]),
            (None, false, "2", 4, vec![&any]),
            (pin1, true, "1", 1, vec![&any]),
        ] {
            let kept = Kept::Given(&given, pin, with_tmp.then_some(&*tmp));
            let s = or_fail_with(kept);
            let (code, out, err, ran) = run(&s, Some(4), opens);
            assert_eq!((code, &*out), (status, ""), "{kept:?} {opens}: {err}");
            let ran: Vec<&String> = ran.iter().collect();
            assert_eq!(ran, calls, "{kept:?} {opens}: {err}");
            match status {
                0 => {
                    let warnings = format!(
                        "warning: {why}warning: root: the restored key file /k has a symbolic link on its path"
                    );
                    assert!(err.starts_with(&warnings), "{err}");
                    assert_eq!(err.lines().count(), 2, "{err}");
                }
                4 => assert_eq!(err, format!("{why}{}\n", text(kept, true))),
                _ => assert_eq!(err, failed_on(status)),
            }
        }

        // or_warn: refused either way, a warning; then or_warn_else's words.
        let or_warn_then =
            |then| or_warn_else("/t", "/k", "root", true, "root: skipped", body, then);
        let warn = or_warn("/t", "/k", "root", true, "root: skipped", body);
        for (s, then) in [(&warn, ""), (&or_warn_then("echo then >&2"), "then\n")] {
            for status in [3, 4] {
                let err = format!(
                    "warning: bko-holt key-path: why {status}\nwarning: root: skipped\n{then}"
                );
                assert_eq!(run(s, Some(status), "0"), quiet(0, err));
            }
        }
        assert_eq!(run(&warn, Some(0), "0"), ok);
        assert_eq!(run(&warn, Some(9), "0"), other);

        // No bko-holt there at all: the shell's word on it, then the step's.
        for s in [
            or_fail_with(Kept::Temp(None)),
            or_fail_with(Kept::Given(&given, None, None)),
            warn,
        ] {
            let (code, out, err, ran) = run(&s, None, "0");
            assert_eq!((code, &*out, ran.len()), (127, "", 0), "{err}");
            assert!(err.ends_with(&format!("\n{failed} 127\n")), "{err}");
            assert!(!err.contains("refused"), "{err}");
            assert!(!err.contains("warning:"), "{err}");
        }
    }

    fn link(resolved: &str, regular: bool) -> Link {
        Link {
            resolved: Some(resolved.to_string()),
            regular,
        }
    }

    const LOOP: Link = Link {
        resolved: None,
        regular: false,
    };

    /// The dump's record: only with a link on the path, followed in the
    /// dump's tree (a --sysroot's absolute link from its own root).
    #[test]
    fn dump_records_links_only() {
        // autorewritten
        let (tree, _) = tree(
            "keylink-dump",
            &["/crypto_keyfile.bin", "/root/k"],
            &[
                ("/etc/root.key", "/root/k"),
                ("/etc/keys/rel.key", "../../../root/k"),
                ("/rootlink", "/root"),
                ("/etc/keys/run.key", "/run/keys/k"),
                ("/run/x", "/root/k"),
                ("/etc/keys/via-run.key", "/run/x"),
                ("/etc/keys/rd", "/run/d"),
                ("/etc/keys/run-up.key", "/run/a/../../root/k"),
                ("/etc/keys/devup.key", "/dev/../root/k"),
                ("/etc/keys/gone.key", "/root/gone/x"),
                ("/etc/keys/gone-up.key", "/root/gone/../k"),
                ("/etc/keys/dir.key", "/root"),
                ("/etc/keys/fifo.key", "/root/fifo"),
                ("/etc/keys/dev.key", "/dev"),
                ("/etc/keys/slash.key", "/root/k/"),
                ("/etc/keys/a", "b"),
                ("/etc/keys/b", "a"),
                ("/etc/a:b", "/root/k"),
            ],
        );
        tree.dir("/dev");
        mkfifo(&tree, "/root/fifo");
        let sys = Sys::sysroot(tree.root(), true);
        for k in [
            "/crypto_keyfile.bin",
            "/nope",
            "/root/k/",
            // Not a file the restore brings back, whatever is there.
            "none",
            "/dev/sdz",
            "/dev",
            "/run/x",
            "/etc/../etc/root.key",
        ] {
            assert_eq!(of(&sys, k), None, "{k}");
            assert_eq!(of_path(&sys, k), None, "{k}");
        }
        for (k, resolved, regular) in [
            ("/etc/root.key", "/root/k", true),
            ("/etc/keys/rel.key", "/root/k", true),
            ("/rootlink/k", "/root/k", true),
            // Through /run on the way, though it ends in a regular file: the
            // restored boot's /run has nothing the restore put there.
            ("/etc/keys/run.key", "/run/keys/k", false),
            ("/etc/keys/via-run.key", "/run/x", false),
            ("/etc/keys/rd/k", "/run/d/k", false),
            // The rest as the link wrote it, `..` and all: the path the
            // restored boot would look for, not one it never names.
            ("/etc/keys/run-up.key", "/run/a/../../root/k", false),
            // `..` out of /dev itself is followed (boot has /dev too).
            ("/etc/keys/devup.key", "/root/k", true),
            ("/etc/keys/gone.key", "/root/gone/x", false),
            ("/etc/keys/gone-up.key", "/root/gone/../k", false),
            ("/etc/keys/dir.key", "/root", false),
            ("/etc/keys/fifo.key", "/root/fifo", false),
            ("/etc/keys/dev.key", "/dev", false),
            // A trailing `/` names a directory.
            ("/etc/root.key/", "/root/k/", false),
            ("/etc/keys/slash.key", "/root/k/", false),
        ] {
            let found = Some(link(resolved, regular));
            assert_eq!(of(&sys, k), found, "{k}");
            assert_eq!(of_path(&sys, k), found, "{k}");
        }
        assert_eq!(of(&sys, "/etc/keys/a"), Some(LOOP));
        // crypttab's `path:device` form; elsewhere a `:` is the name's.
        assert_eq!(of(&sys, "/etc/a:b"), None);
        assert_eq!(of_path(&sys, "/etc/a:b"), Some(link("/root/k", true)));
        for (k, restored) in [
            ("/etc/a:b", true),
            ("/runner", true),
            ("/run", false),
            ("/sys/k", false),
            ("etc/k", false),
            ("/etc/../k", false),
        ] {
            assert_eq!(in_restored_tree(k), restored, "{k}");
        }
    }

    /// The record's two fields in a crypttab entry, and back.
    #[test]
    fn records_in_a_crypttab_entry() {
        // autorewritten
        let entry = || Value::from(Obj::new().set("key_file", "/etc/k"));
        assert_eq!(Link::recorded(&entry()), None);
        for (l, resolved) in [
            (link("/root/k", true), Value::from("/root/k")),
            (link("/root", false), Value::from("/root")),
            (LOOP, Value::Null),
        ] {
            let e = l.clone().into_entry(entry());
            let fields = Obj::new()
                .set("key_file", "/etc/k")
                .set("key_file_resolved", resolved)
                .set("key_file_regular", l.regular);
            assert_eq!(e, Value::from(fields));
            assert_eq!(Link::recorded(&e), Some(l));
        }
        // No record without a true or false `key_file_regular`.
        for e in [
            Obj::new().set("key_file_resolved", "/root/k"),
            Obj::new()
                .set("key_file_resolved", "/root/k")
                .set("key_file_regular", "true"),
        ] {
            assert_eq!(Link::recorded(&e.into()), None);
        }
        // Not an entry: left alone.
        assert_eq!(LOOP.into_entry(Value::from("x")), Value::from("x"));
    }

    /// /etc read through an overlay (`ABRoot`'s, `SourceChroot::etc_upper`):
    /// `of` asks each part of the path in turn, so a directory link the
    /// upper has above the key file is the last part of one question
    /// (`Sys::readlink` sees it there) and is followed from its place in
    /// /etc, never passed through unseen; a link to a key file in the
    /// upper, or in the lower showing through, the same.
    #[test]
    fn dump_records_links_through_the_etc_overlay() {
        // autorewritten
        use crate::sys::{FakeRunner, SourceChroot};
        let up = "/var/lib/abroot/etc/vos-b";
        let upper = |name: &str| format!("{up}/{name}");
        let (tree, _) = tree(
            "keylink-dump-ovl",
            &[
                "/root/k",
                "/var/keys/home.key",
                "/etc/lower.key",
                &upper("upper.key"),
            ],
            &[
                (&upper("keys"), "../var/keys"),
                (&upper("run.key"), "/run/keys/k"),
                (&upper("root.key"), "/root/k"),
                (&upper("up.key"), "upper.key"),
                ("/etc/to-lower.key", "lower.key"),
            ],
        );
        let source = SourceChroot {
            altroot: "/mnt/bko-src".into(),
            etc_upper: Some(up.trim_start_matches('/').into()),
            ..Default::default()
        };
        let sys =
            Sys::new(tree.root(), Box::new(FakeRunner::default()), true).with_source(Some(source));
        assert_eq!(of(&sys, "/etc/upper.key"), None);
        assert_eq!(of(&sys, "/etc/lower.key"), None);
        for (k, resolved, regular) in [
            ("/etc/keys/home.key", "/var/keys/home.key", true),
            ("/etc/keys/gone.key", "/var/keys/gone.key", false),
            ("/etc/root.key", "/root/k", true),
            ("/etc/run.key", "/run/keys/k", false),
            ("/etc/up.key", "/etc/upper.key", true),
            ("/etc/to-lower.key", "/etc/lower.key", true),
        ] {
            assert_eq!(of(&sys, k), Some(link(resolved, regular)), "{k}");
        }
    }

    #[test]
    fn refusals() {
        // autorewritten
        let unrestored = "under /dev, /proc, /sys or /run, which the restore doesn't bring back";
        for (l, why) in [
            (link("/root/k", true), None),
            (link("/run/keys/k", true), Some(format!(" to /run/keys/k, {unrestored}"))),
            (link("/dev", false), Some(format!(" to /dev, {unrestored}"))),
            (
                link("/root/gone", false),
                Some(" to /root/gone, which wasn't a regular file when the dump was made (a dangling link, or a directory, FIFO or device)".to_string()),
            ),
            (LOOP, Some(" that loops".to_string())),
        ] {
            let text = why.map(|why| format!("/etc/k is a symbolic link{why}"));
            assert_eq!(l.refusal("/etc/k"), text);
        }
    }
}
