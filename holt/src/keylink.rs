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
//! other than a file at plan time (`link_problem`), before any container is
//! made with a temporary key.

use crate::json::{Obj, Value};
use crate::sys::Sys;
use std::path::{Path, PathBuf};

/// The trees the restore doesn't bring back: boot fills them at run time.
const UNRESTORED: [&str; 4] = ["/dev", "/proc", "/sys", "/run"];

/// The most symbolic links followed for one path (Linux's own limit), so a
/// loop ends: as load's `rewrite::resolve_in_target`.
const MAX_LINKS: u32 = 40;

/// Whether the absolute path P is /dev, /proc, /sys or /run, or under one.
pub(crate) fn under_unrestored(p: &str) -> bool {
    UNRESTORED
        .iter()
        .any(|d| p == *d || p.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// Whether the absolute path P is below /dev, /proc, /sys or /run (not one
/// of them: a link's `..` may climb out of /dev, which boot has too).
fn strictly_under_unrestored(p: &str) -> bool {
    UNRESTORED
        .iter()
        .any(|d| p.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// What the dump found of a key file with a link on its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The path it leads to in the source's tree, followed as a chroot at
    /// its root would (absolute links from the root, relative ones from
    /// their directory, `..` at the root staying there); for a dangling
    /// link, the path that isn't there; for one through /dev, /proc, /sys
    /// or /run, the path below it; in both, the rest after it as the link
    /// wrote it, `..` included, unfollowed (`walk`).  None: a loop.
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
    /// A link led below /dev, /proc, /sys or /run: the path there, the
    /// rest of the path after it as it was (`..` included), unfollowed.
    Through(String),
    /// Not there, or a part on the way isn't a directory: that part's
    /// path, the rest after it as it was (`..` included).
    Missing(String),
    /// More than `MAX_LINKS` links.
    Loop,
}

/// K's path (absolute, no `..`: `restorable_key_file`) followed as a
/// chroot at the root follows it: an absolute link from the root, a
/// relative one from its directory, `..` at the root staying there.  Each
/// absolute path on the way is asked of the tree in turn: READLINK (a
/// link's target, None for anything else), EXISTS and IS_DIR (of a path
/// that isn't a link).  A link that leads below /dev, /proc, /sys or /run,
/// even one that ends elsewhere, stops the walk there: the restore doesn't
/// bring back what is below them (boot mounts its own), so the restored
/// boot finds nothing there, whatever the tree asked has.  A trailing `/`
/// (or `/.`), on K or on a link's target, names a directory, as the
/// kernel's open() takes it: the part before it must be one, so a key
/// file written `/etc/k/` is missing, not `/etc/k`.  The dump's side
/// (`of`) and the boot stage's (`resolve`) walk alike.  The links
/// followed, and where it ends.
fn walk(
    k: &str,
    readlink: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&str) -> bool,
    is_dir: impl Fn(&str) -> bool,
) -> (u32, End) {
    // The parts of P, last first; a trailing `/` kept as an empty last
    // part, so the part before it is asked to be a directory (it isn't
    // the last) and the path is written with it.
    let parts = |p: &str| -> Vec<String> {
        let mut v: Vec<String> = p
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .map(str::to_string)
            .collect();
        if !v.is_empty() && (p.ends_with('/') || p.ends_with("/.")) {
            v.push(String::new());
        }
        v.reverse();
        v
    };
    let mut todo = parts(k);
    let mut cur: Vec<String> = Vec::new();
    let mut links = 0;
    let at = |cur: &[String]| format!("/{}", cur.join("/"));
    // NEXT, then what is still to walk as it is (`..` kept: unfollowed, it
    // names no other path than the one the link wrote).
    // A link's trailing `/` with more path after it is only a separator
    // there: an empty part is written only last (the path's own trailing
    // `/`), so `/etc/k -> /a/` with K `/etc/k/x` is `/a/x`, not `/a//x`.
    let rest = |mut next: Vec<String>, todo: Vec<String>| {
        let slash = todo.first().is_some_and(String::is_empty);
        next.extend(todo.into_iter().rev().filter(|c| !c.is_empty()));
        if slash {
            next.push(String::new());
        }
        at(&next)
    };
    while let Some(c) = todo.pop() {
        // A trailing `/`: the part before it was a directory.
        if c.is_empty() {
            continue;
        }
        if c == ".." {
            cur.pop();
            continue;
        }
        let mut next = cur.clone();
        next.push(c);
        let here = at(&next);
        // Never read on the tree asked, whose /run (the dump's live one,
        // say) has what the restored boot's won't.
        if links > 0 && strictly_under_unrestored(&here) {
            return (links, End::Through(rest(next, todo)));
        }
        if let Some(to) = readlink(&here) {
            links += 1;
            if links > MAX_LINKS {
                return (links, End::Loop);
            }
            if to.starts_with('/') {
                cur.clear();
            }
            todo.extend(parts(&to));
            continue;
        }
        if !exists(&here) || (!todo.is_empty() && !is_dir(&here)) {
            return (links, End::Missing(rest(next, todo)));
        }
        cur = next;
    }
    (links, End::At(at(&cur)))
}

/// K's link, in SYS's tree (the running system's, or --sysroot's, /etc
/// read through its overlay as `Sys::readlink` reads it): None when K isn't
/// a file the restore brings back (`restorable_key_file`) or no link is on
/// its path, so a dump without one is as before.
pub fn of(sys: &Sys, k: &str) -> Option<Link> {
    if !crate::load::commands::restorable_key_file(k) {
        return None;
    }
    of_path(sys, k)
}

/// Whether K is a path the restore brings back and `resolve` takes: an
/// absolute path in the restored tree, no `..`, not under /dev, /proc,
/// /sys or /run.  Unlike crypttab's `restorable_key_file`, a `:` is only a
/// name's (GELI's key files, ZFS's keylocation have no `path:device`
/// form): crypttab's are filtered by that before they reach `resolve`.
pub(crate) fn in_restored_tree(k: &str) -> bool {
    crate::load::commands::safe_target_subpath(k) && !under_unrestored(k)
}

/// `of` for a key file K that isn't crypttab's (GELI's): None when K isn't
/// `in_restored_tree` or no link is on its path.
pub fn of_path(sys: &Sys, k: &str) -> Option<Link> {
    if !in_restored_tree(k) {
        return None;
    }
    let (links, end) = walk(k, |p| sys.readlink(p), |p| sys.exists(p), |p| sys.is_dir(p));
    if links == 0 {
        return None;
    }
    Some(match end {
        End::Loop => Link {
            resolved: None,
            regular: false,
        },
        // Recorded as the path under /dev, /proc, /sys or /run, which
        // `Link::refusal` refuses; a dangling one as the path that isn't
        // there.
        End::Through(p) | End::Missing(p) => Link {
            resolved: Some(p),
            regular: false,
        },
        End::At(p) => Link {
            regular: sys.is_file(&p),
            resolved: Some(p),
        },
    })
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
        let regular = e.get(REGULAR).and_then(Value::as_bool)?;
        Some(Self {
            resolved: e.get(RESOLVED).and_then(Value::as_str).map(str::to_string),
            regular,
        })
    }

    /// Why the restore can't make a keyslot of K through it, or None: it
    /// leads to a regular file the restore brings back.  (A link into /dev
    /// the restored boot may read as the source's did, a raw key device:
    /// still nothing in the restored tree, as a key file under /dev is
    /// not, `restorable_key_file`.)
    pub(crate) fn refusal(&self, k: &str) -> Option<String> {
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
/// inside TARGET, as the dump follows them in the source's (`walk`).
/// Refused: K not a path the restore brings back, a loop, a target that
/// isn't there, isn't a regular file (a directory, FIFO, device), lies
/// under /dev, /proc, /sys or /run or is reached through one of them, one
/// other than EXPECT (the path on the restored system, when given), and a
/// name with a newline (the shell's `$(...)` would cut it).
pub(crate) fn resolve(target: &str, k: &str, expect: Option<&str>) -> Result<PathBuf, Refused> {
    use std::os::unix::ffi::OsStrExt;
    if !in_restored_tree(k) {
        return Err(Refused {
            text: format!(
                "{k}: not a file in the restored tree (under /dev, /proc, /sys or /run, or not an absolute path without `..`)"
            ),
            linked: false,
        });
    }
    let root = Path::new(target);
    let inside = |p: &str| root.join(p.trim_start_matches('/'));
    let (links, end) = walk(
        k,
        |p| {
            let f = inside(p);
            std::fs::symlink_metadata(&f)
                .is_ok_and(|m| m.file_type().is_symlink())
                .then(|| std::fs::read_link(&f).ok())
                .flatten()
                .map(|to| to.to_string_lossy().into_owned())
        },
        |p| std::fs::symlink_metadata(inside(p)).is_ok(),
        |p| std::fs::metadata(inside(p)).is_ok_and(|m| m.is_dir()),
    );
    let refused = |text: String| Refused {
        text,
        linked: links > 0,
    };
    let on = match end {
        End::At(p) => p,
        End::Loop => {
            return Err(refused(format!(
                "{k}: a symbolic link that loops (too many symlinks)"
            )));
        }
        End::Through(p) => {
            return Err(refused(format!(
                "{k}: a symbolic link on its path leads through {p}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
            )));
        }
        End::Missing(p) if links > 0 => {
            return Err(refused(format!(
                "{k}: leads to {p}, not in the restored tree {target} (a dangling link, or a link through something that isn't a directory)"
            )));
        }
        End::Missing(_) => {
            return Err(refused(format!(
                "{k}: not in the restored tree {target} (missing, or a part of its path isn't a directory)"
            )));
        }
    };
    if under_unrestored(&on) {
        return Err(refused(format!(
            "{k}: leads to {on}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
        )));
    }
    let real = inside(&on);
    match std::fs::symlink_metadata(&real) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(m) => {
            let what = if m.is_dir() {
                "a directory"
            } else {
                "not a regular file (a FIFO, socket or device)"
            };
            return Err(refused(format!("{k}: leads to {on}, {what}")));
        }
        Err(e) => return Err(refused(format!("{k}: {}: {e}", real.display()))),
    }
    // EXPECT as `walk` writes a path (`//` and `.` left out).
    let plain = |e: &str| {
        let v: Vec<&str> = e
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        format!("/{}", v.join("/"))
    };
    if let Some(e) = expect.filter(|e| plain(e) != on) {
        return Err(refused(format!(
            "{k}: leads to {on}, not {e} (a symbolic link on its path)"
        )));
    }
    if real.as_os_str().as_bytes().contains(&b'\n') {
        return Err(refused(format!(
            "{k}: leads to a name with a newline in it"
        )));
    }
    Ok(real)
}

const USAGE: &str =
    "usage: bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn | --why-on-stdout]\n";

/// `bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn |
/// --why-on-stdout]`: the boot stage's key steps (load's
/// `restored_key_files`).  Prints `KEY_FILE` as the restored system in
/// TARGET reads it (`resolve`), else says why not on standard error
/// (`warning: ` first with --warn; on standard output instead with
/// --why-on-stdout, for a caller that only then knows whether it is a
/// warning: `or_fail`'s `Kept::Given`) and exits `REFUSED`, or
/// `REFUSED_LINK` when a symbolic link is on its path in TARGET.  Reads
/// only; writes nothing.
pub fn main(args: &[String]) -> u8 {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut pos: Vec<&str> = Vec::new();
    let mut expect: Option<&str> = None;
    let mut why = Why::Stderr;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--expect" => {
                let Some(e) = it.next() else {
                    eprint!("{USAGE}");
                    return 2;
                };
                expect = Some(e);
            }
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
        eprint!("{USAGE}");
        return 2;
    };
    match resolve(target, k, expect) {
        Ok(p) => {
            let full = Path::new(target).join(k.trim_start_matches('/'));
            if p != full {
                eprintln!(
                    "bko-holt key-path: {k} is {} in the restored tree",
                    p.display()
                );
            }
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(p.as_os_str().as_bytes());
            let _ = out.write_all(b"\n");
            0
        }
        Err(e) => {
            match why {
                Why::Stderr => eprintln!("bko-holt key-path: {}", e.text),
                Why::Warn => eprintln!("warning: bko-holt key-path: {}", e.text),
                Why::Stdout => println!("bko-holt key-path: {}", e.text),
            }
            if e.linked { REFUSED_LINK } else { REFUSED }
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

/// The shell words of the boot stage's call: `"${BKO_HOLT:-bko-holt}"
/// key-path T K` (exec gives a key step `BKO_HOLT`, the bko-holt that runs
/// the plan, so the plan names no machine's path; typed by hand, the
/// bko-holt on PATH), with `--expect K` when EXPECT (a recorded key file:
/// no link on its path), and WHY's flag.
pub(crate) fn call(t: &str, k: &str, expect: bool, why: Why) -> String {
    use crate::load::shell_quote;
    let mut s = format!(
        "\"${{BKO_HOLT:-bko-holt}}\" key-path {} {}",
        shell_quote(t),
        shell_quote(k)
    );
    if expect {
        s.push_str(" --expect ");
        s.push_str(&shell_quote(k));
    }
    match why {
        Why::Stderr => {}
        Why::Warn => s += " --warn",
        Why::Stdout => s += " --why-on-stdout",
    }
    s
}

/// The variable a key step's script holds the resolved key file in, quoted
/// for the cryptsetup words after it.
pub(crate) const VAR: &str = "\"$k\"";

/// What still opens the container when a key step refuses its key file,
/// and how to go on (`or_fail`'s text).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kept<'a> {
    /// Made with a temporary key, which only the step after this one
    /// removes.  The keyslot crypttab's `key-slot=N` names, if any (as
    /// with `Given`).
    Temp(Option<u64>),
    /// Made with a temporary key and, beside it, the passphrase named
    /// (the new one asked for, or GRUB's): this step removes the temporary
    /// key after adding the key file's keyslot, and a run of it again may
    /// find the temporary key gone already (a reboot cleared `RUN_DIR`).
    /// The keyslot crypttab's `key-slot=N` names, if any (as with
    /// `Given`).
    TempOr(&'a str, Option<u64>),
    /// --key-file was given to this stage (the file, shell-quoted): the
    /// container may have been made with it, or (at the format stage,
    /// without it) with a temporary key, which nothing removes after a
    /// failed step, and with GRUB's cryptodisk or mkinitcpio's encrypt hook
    /// the new passphrase beside it.  A key file refused with a symbolic
    /// link on its path (`REFUSED_LINK`) gets no keyslot, and the step a
    /// warning, once --key-file's key is shown to open the container: as
    /// the plan does for such a link the dump found (luks's note), the link
    /// left as restored.  The keyslot crypttab's `key-slot=N` names, if
    /// any: then --key-file's key must open that keyslot, the only one the
    /// restored boot tries (the format stage, which saw no link, left it
    /// free for the key file and put --key-file's key in another).  Last,
    /// the temporary key's file (`RUN_DIR/keys/NAME`; None when OPEN_AS
    /// can't name one, so no format stage made one): once --key-file's
    /// key is shown to open the container there, the temporary key's
    /// keyslot is removed while the run has it
    /// (`commands::given_temp_key_removal`), as the step's body does after
    /// the key file's keyslot.
    Given(&'a str, Option<u64>, Option<&'a str>),
}

/// The text of `or_fail`'s refusal for OPEN_AS's key file K on UNDER;
/// LINKED: refused with a symbolic link on its path (`REFUSED_LINK`; with
/// `Kept::Given`, --key-file's key opening nothing either, or not the
/// keyslot crypttab's `key-slot=` names).
fn refused_text(k: &str, open_as: &str, under: &str, kept: Kept<'_>, linked: bool) -> String {
    let start = format!(
        "{open_as}: no keyslot of the restored key file {k}: bko-holt key-path refused it (above)."
    );
    let also =
        "beside the passphrase asked for with GRUB's cryptodisk or mkinitcpio's encrypt hook";
    let opens = match kept {
        Kept::Temp(_) => format!("The temporary key is kept, and {under} still opens with it."),
        Kept::TempOr(beside, _) => format!(
            "No keyslot was changed: {under} still opens with the temporary key while this run has it, else with {beside}."
        ),
        Kept::Given(_, Some(n), _) if linked => format!(
            "Nor does --key-file's key open keyslot {n} of {under}, the only keyslot the restored boot tries (crypttab's key-slot={n}): the format stage left it free for {k} and made {under} with another key in another keyslot, its own --key-file's, else a temporary key (kept, {also}). No keyslot was changed."
        ),
        Kept::Given(_, None, _) if linked => format!(
            "Nor does --key-file's key open {under}: the format stage made it with another key, its own --key-file's, else a temporary key (kept, {also}). No keyslot was changed."
        ),
        Kept::Given(..) => format!(
            "No keyslot was changed: {under} opens as it did, with --key-file's key if the format stage was given it, else with the temporary key (kept, {also})."
        ),
    };
    // With crypttab's key-slot=N, the key the restored boot opens UNDER
    // with must be in keyslot N, and a format stage that sees no link
    // leaves N free for K again (`file_added`), whatever its --key-file:
    // starting again from there can't help, so the key goes in N by hand,
    // with a key that opens UNDER now (OLD).
    let pin = match kept {
        Kept::Temp(p) | Kept::TempOr(_, p) | Kept::Given(_, p, _) => p,
    };
    let go_on = match pin {
        Some(n) if linked => {
            let old = match kept {
                Kept::Given(..) => {
                    "the format stage's --key-file, else the temporary key".to_string()
                }
                Kept::Temp(_) => "the temporary key".to_string(),
                Kept::TempOr(beside, _) => format!(
                    "the temporary key while this run has it, else leave --key-file=OLD out and type {beside}"
                ),
            };
            // The format stage's key is in the first other keyslot M
            // (luks's `format_slot`, `other_keyslots`; the plan-level test
            // `a_key_slot_refusal_names_the_format_stage_keyslot` ties the
            // two).  That boot stage, with --key-file, removes a
            // temporary key there once FILE's key is shown to open keyslot
            // N, but only while the run still has the key's file
            // (`Kept::Given`'s last field: a reboot clears it).  Else the
            // key stays, and is removed by number with FILE's key, which
            // luksKillSlot asks for and the boot stage has just shown
            // opens keyslot N, so M is never the last keyslot that opens
            // UNDER.  A format stage's own --key-file in M stays, as it
            // does after any boot stage: the stages are run apart, and a
            // boot stage without --key-file (`Kept::Temp`, `Kept::TempOr`)
            // may follow a format stage with one, whose key M then holds.
            // So the advice holds for each kind alike only if the format
            // stage had no --key-file.
            let m = crate::load::commands::other_keyslots(n).next().unwrap_or_default();
            let left = format!(
                "; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {m} while this run still has the key, else (a reboot since) the key stays in keyslot {m}: remove it then (cryptsetup luksKillSlot --key-file=FILE {under} {m})"
            );
            format!(
                "To go on, if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again; else put a key you have in keyslot {n} (cryptsetup luksAddKey --key-slot={n} --key-file=OLD {under} FILE, OLD: {old}; starting again from the format stage leaves keyslot {n} free for {k} again) and run the boot stage again with --key-file {open_as}=FILE: it then adds no keyslot of {k}, which stays as restored, and the restored boot opens {under} with FILE's key in keyslot {n}{left}"
            )
        }
        None if linked => {
            let again = match kept {
                Kept::Given(..) => {
                    "run the boot stage again with the format stage's --key-file, if it had one; else "
                }
                _ => "",
            };
            format!(
                "To go on, {again}start again from the format stage with --key-file {open_as}=FILE, and the same at the boot stage (FILE: the key the source read at boot, or a passphrase): that boot stage adds no keyslot of {k}, which stays as restored, and {open_as} opens with FILE's key; or, if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again"
            )
        }
        _ => format!(
            "To go on, put {k} back in the restored tree as the source had it (the backup may not hold it), and run the boot stage again"
        ),
    };
    format!("{start} {opens} {go_on}")
}

/// The text a key step prints when its `key-path` call fails other than by
/// refusing (exit status after it): no bko-holt found, most likely.
fn call_failed(open_as: &str) -> String {
    format!(
        "{open_as}: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so no keyslot was changed; exit status"
    )
}

/// A key step's script whose key file must get its keyslot (the temporary
/// key goes after it, or no other keyslot may open the container): K
/// resolved in T into `$k`, else the step fails there, before any keyslot
/// is added or the temporary key removed (it stays, so the boot stage can
/// run again), saying (KEPT) what still opens UNDER and how to go on, or,
/// when `key-path` itself couldn't run, that.  With --key-file
/// (`Kept::Given`), a key file refused with a link on its path instead
/// gets no keyslot and a `warning:` (the step `warns`), once --key-file's
/// key opens UNDER (`luks_key_test`; with crypttab's `key-slot=N`, opens
/// keyslot N: `luks_key_test_slot`): nothing then is locked out, and no
/// keyslot is changed but the temporary key's, which a format stage
/// without --key-file made and which then goes, while the run has it
/// (`commands::given_temp_key_removal`, after which --key-file's key
/// must still open UNDER, keyslot N with a pin).  `key-path` gives its
/// reason on standard output there (`Why::Stdout`), which the script
/// prints as a warning only on that path, so a refusal that fails the
/// step is never labelled one.  Then BODY.
pub(crate) fn or_fail(
    t: &str,
    k: &str,
    open_as: &str,
    under: &str,
    kept: Kept<'_>,
    body: &str,
) -> String {
    use crate::load::commands::{luks_key_test, luks_key_test_slot};
    use crate::load::shell_quote;
    let say = |linked| shell_quote(&refused_text(k, open_as, under, kept, linked));
    let failed = shell_quote(&call_failed(open_as));
    let Kept::Given(given, pin, tmp) = kept else {
        return format!(
            "k=$({}) || {{ s=$?; case $s in {REFUSED}) echo {} >&2; exit $s ;; {REFUSED_LINK}) echo {} >&2; exit {REFUSED_LINK} ;; *) echo {failed} \"$s\" >&2; exit $s ;; esac; }}; {body}",
            call(t, k, false, Why::Stderr),
            say(false),
            say(true),
        );
    };
    let in_slot = pin
        .map(|n| format!(" in keyslot {n}, as crypttab's key-slot={n} asks"))
        .unwrap_or_default();
    let skipped = shell_quote(&format!(
        "warning: {open_as}: the restored key file {k} has a symbolic link on its path that bko-holt key-path refused (the warning above): no keyslot of it is added, and it stays as restored; {open_as} opens with --key-file's key{in_slot}, as the plan does for such a link the dump found"
    ));
    // --key-file's key tried in a subshell: 0 opens, 2 doesn't, anything
    // else cryptsetup's own failure (said, its status kept).  With a pin,
    // keyslot N is asked only once the key opens some keyslot: the test of
    // keyslot N alone exits 1 both when N is empty and when --key-file
    // can't be read (or another bad parameter), which the first test tells
    // apart, so only the key in another keyslot, or N empty, gets the text
    // that it doesn't open N.
    let dev = shell_quote(under);
    let test = match pin {
        Some(n) => luks_key_test(
            given,
            &dev,
            &luks_key_test_slot(given, n, &dev, "exit 0", "exit 2"),
            "exit 2",
        ),
        None => luks_key_test(given, &dev, "exit 0", "exit 2"),
    };
    // Then the temporary key, if the format stage made one.
    let drop_temp = tmp
        .map(|x| {
            let slot = pin.map(|n| format!(" --key-slot={n}")).unwrap_or_default();
            let keep_test = format!("cryptsetup open --test-passphrase{slot} --key-file={given} {dev}");
            format!(
                "{}; ",
                crate::load::commands::given_temp_key_removal(x, given, under, open_as, "--key-file's key", &keep_test, false, true)
            )
        })
        .unwrap_or_default();
    let why = "printf '%s\\n' \"$k\" >&2";
    format!(
        "k=$({}) || {{ s=$?; case $s in {REFUSED}) {why}; echo {} >&2; exit $s ;; {REFUSED_LINK}) ( {test} ); o=$?; case $o in 0) printf 'warning: %s\\n' \"$k\" >&2; echo {skipped} >&2; {drop_temp}exit 0 ;; 2) {why}; echo {} >&2; exit {REFUSED_LINK} ;; *) {why}; exit $o ;; esac ;; *) echo {failed} \"$s\" >&2; exit $s ;; esac; }}; {body}",
        call(t, k, false, Why::Stdout),
        say(false),
        say(true),
    )
}

/// A key step's script whose keyslot can be left out (a recorded key file
/// crypttab doesn't name: another keyslot opens the container): K resolved
/// in T into `$k`, then BODY; else a `warning:` (the step `warns`, so the
/// terminal has it), and no keyslot of K.  Any other failure of the call
/// (bko-holt not found) fails the step.  EXPECT: K's path must have no
/// link (`call`).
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

/// `or_warn`, with REFUSED run after the warning when K is refused (none
/// when empty: `or_warn`'s script).  The --key-file key step's: the
/// temporary key a format stage without --key-file left goes then, once
/// --key-file's key opens the container (`commands::given_temp_key_removal`).
pub(crate) fn or_warn_else(
    t: &str,
    k: &str,
    open_as: &str,
    expect: bool,
    warning: &str,
    body: &str,
    refused: &str,
) -> String {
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
    use crate::testutil::{TempDir, Tree};
    use std::os::unix::fs::symlink;

    fn dir(tag: &str) -> (TempDir, String) {
        let d = TempDir::new(tag);
        let t = d.path().to_string_lossy().into_owned();
        (d, t)
    }

    fn write(t: &str, rel: &str, data: &[u8]) {
        let p = Path::new(t).join(rel.trim_start_matches('/'));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn link(t: &str, rel: &str, to: &str) {
        let p = Path::new(t).join(rel.trim_start_matches('/'));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        symlink(to, p).unwrap();
    }

    fn on(t: &str, r: &Result<PathBuf, Refused>) -> String {
        format!(
            "/{}",
            r.as_ref().unwrap().strip_prefix(t).unwrap().display()
        )
    }

    #[test]
    fn under_unrestored_paths() {
        for p in ["/dev", "/run/keys/k", "/proc/1/fd/3", "/sys/x"] {
            assert!(under_unrestored(p), "{p}");
        }
        for p in ["/devices/k", "/runner", "/etc/run/k", "/"] {
            assert!(!under_unrestored(p), "{p}");
        }
    }

    /// A plain file is itself; links are followed inside the tree as a
    /// chroot would follow them.
    #[test]
    fn resolve_follows_links_inside_the_tree() {
        let (_d, t) = dir("keylink-follow");
        write(&t, "/crypto_keyfile.bin", b"k1");
        write(&t, "/root/k", b"k2");
        write(&t, "/var/keys/home.key", b"k3");
        write(&t, "/k", b"k4");
        // Plain.
        let r = resolve(&t, "/crypto_keyfile.bin", None);
        assert_eq!(
            r.as_ref().unwrap(),
            &Path::new(&t).join("crypto_keyfile.bin")
        );
        assert_eq!(
            resolve(&t, "/crypto_keyfile.bin", Some("/crypto_keyfile.bin")),
            r
        );
        // Absolute: from the tree's root, never the rescue system's.
        link(&t, "/etc/keys/root.key", "/root/k");
        assert_eq!(on(&t, &resolve(&t, "/etc/keys/root.key", None)), "/root/k");
        // Relative, its `..` clamped at the tree's root.
        link(&t, "/etc/keys/up.key", "../../../../../k");
        assert_eq!(on(&t, &resolve(&t, "/etc/keys/up.key", None)), "/k");
        // A directory link on the way.
        link(&t, "/etc/hk", "/var/keys");
        assert_eq!(
            on(&t, &resolve(&t, "/etc/hk/home.key", None)),
            "/var/keys/home.key"
        );
        // --expect: the path must be the one given (a recorded key file:
        // no link on its way).
        let e = resolve(&t, "/etc/keys/root.key", Some("/etc/keys/root.key")).unwrap_err();
        assert!(
            e.linked && e.text.contains("leads to /root/k, not /etc/keys/root.key"),
            "{e:?}"
        );
        let e = resolve(&t, "/etc/hk/home.key", Some("/etc/hk/home.key")).unwrap_err();
        assert!(e.linked && e.text.contains("not /etc/hk/home.key"), "{e:?}");
        // EXPECT as written in crypttab, `//` or `.` in it: the same path.
        assert_eq!(
            resolve(&t, "/crypto_keyfile.bin", Some("//./crypto_keyfile.bin")),
            r
        );
    }

    #[test]
    fn resolve_refuses() {
        let (_d, t) = dir("keylink-refuse");
        let refused = |k: &str| resolve(&t, k, None).unwrap_err();
        // Missing (no link on its path: `REFUSED`), and dangling (`REFUSED_LINK`).
        let e = refused("/crypto_keyfile.bin");
        assert!(
            !e.linked && e.text.contains("not in the restored tree"),
            "{e:?}"
        );
        link(&t, "/etc/keys/gone.key", "/root/gone");
        let e = refused("/etc/keys/gone.key");
        assert!(
            e.linked && e.text.contains("leads to /root/gone") && e.text.contains("dangling"),
            "{e:?}"
        );
        // A `..` after the part that isn't there is named as the link wrote it.
        link(&t, "/etc/keys/up-gone.key", "../nowhere/../k");
        let e = refused("/etc/keys/up-gone.key");
        assert!(e.text.contains("leads to /etc/nowhere/../k,"), "{e:?}");
        // A loop.
        link(&t, "/etc/keys/a", "b");
        link(&t, "/etc/keys/b", "a");
        let e = refused("/etc/keys/a");
        assert!(e.linked && e.text.contains("too many symlinks"), "{e:?}");
        // A directory, and a FIFO; a plain directory where the file was.
        std::fs::create_dir_all(Path::new(&t).join("var/keydir")).unwrap();
        link(&t, "/etc/keys/dir.key", "/var/keydir");
        let e = refused("/etc/keys/dir.key");
        assert!(
            e.linked && e.text.contains("leads to /var/keydir, a directory"),
            "{e:?}"
        );
        let e = refused("/var/keydir");
        assert!(!e.linked && e.text.contains("a directory"), "{e:?}");
        let fifo = Path::new(&t).join("var/fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        link(&t, "/etc/keys/fifo.key", "../../var/fifo");
        let e = refused("/etc/keys/fifo.key");
        assert!(
            e.text.contains("leads to /var/fifo, not a regular file"),
            "{e:?}"
        );
        // Into /run or /dev (empty in the tree at that point, or not).
        write(&t, "/run/keys/k", b"x");
        link(&t, "/etc/keys/run.key", "/run/keys/k");
        let e = refused("/etc/keys/run.key");
        assert!(
            e.linked && e.text.contains("leads through /run/keys/k, under /dev"),
            "{e:?}"
        );
        write(&t, "/dev/sdz", b"x");
        link(&t, "/etc/keys/dev.key", "../../dev/sdz");
        let e = refused("/etc/keys/dev.key");
        assert!(e.text.contains("leads through /dev/sdz"), "{e:?}");
        link(&t, "/etc/keys/devdir.key", "/dev");
        let e = refused("/etc/keys/devdir.key");
        assert!(e.text.contains("leads to /dev, under /dev"), "{e:?}");
        // Through /run on the way, though it ends in a regular file the
        // tree has (a /run the backup kept, or one still bound into it):
        // the restored boot's /run has nothing there, as the dump refuses
        // it (`of`).  Its rest named as written, `..` and all.
        write(&t, "/root/k", b"x");
        link(&t, "/run/x", "/root/k");
        link(&t, "/etc/keys/via-run.key", "/run/x");
        let e = refused("/etc/keys/via-run.key");
        assert!(
            e.linked && e.text.contains("leads through /run/x, under /dev"),
            "{e:?}"
        );
        std::fs::create_dir_all(Path::new(&t).join("run/a")).unwrap();
        link(&t, "/etc/keys/run-up.key", "/run/a/../../root/k");
        let e = refused("/etc/keys/run-up.key");
        assert!(
            e.text.contains("leads through /run/a/../../root/k,"),
            "{e:?}"
        );
        // `..` out of /dev itself is followed (boot has /dev too).
        link(&t, "/etc/keys/devup.key", "/dev/../root/k");
        assert_eq!(on(&t, &resolve(&t, "/etc/keys/devup.key", None)), "/root/k");
        // A trailing `/` names a directory, as open() takes it: a regular
        // file written so is missing (no link: 3), and so is one a link
        // names so; a directory link written so is followed.
        write(&t, "/etc/plain.key", b"x");
        for k in ["/etc/plain.key/", "/etc/plain.key/.", "/etc/plain.key//"] {
            let e = refused(k);
            assert!(
                !e.linked && e.text.contains("not in the restored tree"),
                "{k}: {e:?}"
            );
        }
        link(&t, "/etc/keys/slash.key", "/root/k/");
        let e = refused("/etc/keys/slash.key");
        assert!(e.linked && e.text.contains("leads to /root/k/,"), "{e:?}");
        let e = refused("/etc/keys/devup.key/");
        assert!(e.linked && e.text.contains("leads to /root/k/,"), "{e:?}");
        write(&t, "/var/keys2/home.key", b"x");
        link(&t, "/etc/hk2", "/var/keys2/");
        assert_eq!(
            on(&t, &resolve(&t, "/etc/hk2/home.key", None)),
            "/var/keys2/home.key"
        );
        let e = refused("/etc/hk2/");
        assert!(e.text.contains("leads to /var/keys2, a directory"), "{e:?}");
        // A link's trailing `/` with more path after it is a separator in
        // the path written: one slash, the path's own trailing `/` kept.
        link(&t, "/etc/hk3", "/gone3/");
        for (k, at) in [
            ("/etc/hk3/x", "leads to /gone3/x,"),
            ("/etc/hk3/", "leads to /gone3/,"),
        ] {
            let e = refused(k);
            assert!(
                e.linked && e.text.contains(at) && !e.text.contains("//"),
                "{k}: {e:?}"
            );
        }
        link(&t, "/etc/hk4", "/run/z/");
        let e = refused("/etc/hk4/y");
        assert!(
            e.linked && e.text.contains("leads through /run/z/y,") && !e.text.contains("//"),
            "{e:?}"
        );
        // Not a path the restore brings back at all.
        for k in ["/run/k", "/a/../k", "k", "/k:LABEL=X"] {
            assert!(!refused(k).linked, "{k}");
        }
    }

    #[test]
    fn main_prints_or_refuses() {
        let (_d, t) = dir("keylink-main");
        write(&t, "/k", b"x");
        link(&t, "/l", "/gone");
        let a = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(main(&a(&[&t, "/k"])), 0);
        assert_eq!(main(&a(&[&t, "/nope", "--warn"])), REFUSED);
        assert_eq!(main(&a(&[&t, "/l"])), REFUSED_LINK);
        assert_eq!(main(&a(&[&t])), 2);
        assert_eq!(main(&a(&[&t, "/k", "--expect"])), 2);
    }

    #[test]
    fn scripts() {
        assert_eq!(
            call("/mnt/bko-target", "/etc/k", true, Why::Warn),
            "\"${BKO_HOLT:-bko-holt}\" key-path /mnt/bko-target /etc/k --expect /etc/k --warn"
        );
        assert_eq!(
            call("/t", "/k", false, Why::Stdout),
            "\"${BKO_HOLT:-bko-holt}\" key-path /t /k --why-on-stdout"
        );
        let s = or_fail("/t", "/k", "root", "/dev/vdb3", Kept::Temp(None), "B");
        assert!(
            s.starts_with(
                "k=$(\"${BKO_HOLT:-bko-holt}\" key-path /t /k) || { s=$?; case $s in 3) echo 'root: no keyslot"
            ),
            "{s}"
        );
        assert!(
            s.contains("The temporary key is kept, and /dev/vdb3 still opens with it. To go on, put /k back in the restored tree as the source had it")
                && s.contains("with --key-file root=FILE, and the same at the boot stage"),
            "{s}"
        );
        assert!(s.ends_with("exit $s ;; esac; }; B"), "{s}");
        let s = or_fail(
            "/t",
            "/k",
            "root",
            "/dev/vdb3",
            Kept::TempOr("the new passphrase", None),
            "B",
        );
        assert!(s.contains("/dev/vdb3 still opens with the temporary key while this run has it, else with the new passphrase."), "{s}");
        // --key-file: the call's reason comes on stdout, for the script to
        // label a warning only when the step goes on; the link's case
        // tests --key-file's key (keyslot N alone with crypttab's
        // key-slot=N).
        let s = or_fail("/t", "/k", "root", "/dev/vdb3", Kept::Given("/g", None, None), "B");
        assert!(
            s.starts_with("k=$(\"${BKO_HOLT:-bko-holt}\" key-path /t /k --why-on-stdout) || {")
                && s.contains("4) ( cryptsetup open --test-passphrase --key-file=/g /dev/vdb3 2>/dev/null;")
                && s.contains("beside the passphrase asked for with GRUB'\\''s cryptodisk or mkinitcpio'\\''s encrypt hook")
                && !s.contains("regular file holding")
                && !s.contains("The temporary key is kept"),
            "{s}"
        );
        let s = or_fail("/t", "/k", "root", "/dev/vdb3", Kept::Given("/g", Some(2), None), "B");
        assert!(
            s.contains("4) ( cryptsetup open --test-passphrase --key-file=/g /dev/vdb3 2>/dev/null; s=$?; case $s in 0) cryptsetup open --test-passphrase --key-slot=2 --key-file=/g /dev/vdb3 2>/dev/null;")
                && s.contains("Nor does --key-file'\\''s key open keyslot 2 of /dev/vdb3")
                && s.contains("cryptsetup luksAddKey --key-slot=2 --key-file=OLD /dev/vdb3 FILE")
                && s.contains("opens with --key-file'\\''s key in keyslot 2, as crypttab'\\''s key-slot=2 asks"),
            "{s}"
        );
        // The temporary key's keyslot: the format stage's, the first one
        // key-slot= doesn't name, which a boot stage with --key-file
        // removes while the run has the key, else it stays; only with
        // key-slot= (the by-hand keyslot), never without.
        assert!(s.contains("if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot 0 while this run still has the key, else (a reboot since) the key stays in keyslot 0: remove it then (cryptsetup luksKillSlot --key-file=FILE /dev/vdb3 0)"), "{s}");
        // Only if the format stage had no --key-file, with each kind:
        // a boot stage without --key-file may follow one with it, whose
        // key keyslot 1 then holds, not a temporary key.
        for kept in [Kept::Temp(Some(0)), Kept::TempOr("GRUB's", Some(0)), Kept::Given("/g", Some(0), None)] {
            let s = or_fail("/t", "/k", "root", "/dev/vdb3", kept, "B");
            assert!(s.contains("; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot 1 while this run still has the key, else (a reboot since) the key stays in keyslot 1: remove it then (cryptsetup luksKillSlot --key-file=FILE /dev/vdb3 1)"), "{s}");
            assert_eq!(s.matches("luksKillSlot").count(), 1, "{s}");
        }
        for kept in [Kept::Temp(None), Kept::TempOr("GRUB's", None), Kept::Given("/g", None, None)] {
            let s = or_fail("/t", "/k", "root", "/dev/vdb3", kept, "B");
            assert!(!s.contains("luksKillSlot"), "{s}");
        }
        let s = or_warn("/t", "/k", "root", false, "root: w", "B");
        assert_eq!(
            s,
            "if k=$(\"${BKO_HOLT:-bko-holt}\" key-path /t /k --warn); then B; else s=$?; case $s in 3|4) ;; *) echo 'root: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so no keyslot was changed; exit status' \"$s\" >&2; exit $s ;; esac; echo 'warning: root: w' >&2; fi"
        );
    }

    /// The scripts under sh: a refusal says why and how to go on, by
    /// whether a link was on the key file's path (3 or 4); any other
    /// failure of the call (127: no bko-holt) says that instead, never
    /// that the key file was refused.  With --key-file, a link's refusal
    /// warns and goes on, BODY not run, once --key-file's key opens the
    /// container (keyslot N alone, with crypttab's key-slot=N), and fails
    /// the step when it doesn't; a refusal that fails is never labelled a
    /// warning.  `or_warn`'s refusal
    /// warns, whichever it was.
    #[test]
    fn scripts_under_sh() {
        let (_d, t) = dir("keylink-sh");
        let fake = |name: &str, body: &str| {
            use std::os::unix::fs::PermissionsExt;
            let f = Path::new(&t).join(name);
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
            f
        };
        // cryptsetup: logs its words; exits $OPENS (0: opens, 2: no key),
        // or, OPENS being A:B, A, and B when asked one keyslot alone.
        let bin = Path::new(&t).join("bin");
        let log = Path::new(&t).join("log");
        std::fs::create_dir_all(&bin).unwrap();
        fake(
            "bin/cryptsetup",
            &format!(
                "echo \"cryptsetup $*\" >> {}; case \"$*\" in *--key-slot=*) exit \"${{OPENS#*:}}\" ;; esac; exit \"${{OPENS%%:*}}\"",
                log.display()
            ),
        );
        let sh = |script: &str, holt: &Path, opens: &str| {
            let _ = std::fs::remove_file(&log);
            let o = std::process::Command::new("sh")
                .args(["-c", script])
                .env("BKO_HOLT", holt)
                .env("OPENS", opens)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .output()
                .unwrap();
            let ran = std::fs::read_to_string(&log).unwrap_or_default();
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                format!("{}{ran}", String::from_utf8_lossy(&o.stderr)),
            )
        };
        // key-path refusing as `main` does: the reason on stderr, after
        // `warning: ` with --warn, or on stdout with --why-on-stdout.
        let refusing = |name: &str, why: &str, code: u8| {
            fake(
                name,
                &format!(
                    "o=2; p=; for a; do case $a in --warn) p='warning: ' ;; --why-on-stdout) o=1 ;; esac; done; echo \"${{p}}bko-holt key-path: {why}\" >&$o; exit {code}"
                ),
            )
        };
        let refuse = refusing("refuses", "/k: not in the restored tree", REFUSED);
        let refuse_link = refusing("refuses-link", "/k: leads to /gone, dangling", REFUSED_LINK);
        let gone = Path::new(&t).join("no-such-bko-holt");
        let ok = fake("resolves", "echo /t/root/k");
        let body = "echo \"body $k\"";
        let f = or_fail(
            "/t",
            "/k",
            "root",
            "/dev/vdb3",
            Kept::TempOr("GRUB's", None),
            body,
        );
        let (code, out, err) = sh(&f, &refuse, "0");
        assert_eq!(code, Some(3));
        assert!(
            out.is_empty()
                && err.contains("not in the restored tree")
                && err.contains("else with GRUB's")
                && err.contains("To go on, put /k back")
                && !err.contains("--key-file root=FILE")
                && !err.contains("cryptsetup"),
            "{err}"
        );
        let (code, out, err) = sh(&f, &refuse_link, "0");
        assert_eq!(code, Some(4));
        assert!(
            out.is_empty()
                && err.contains("dangling")
                && err.contains("else with GRUB's")
                && err.contains("start again from the format stage with --key-file root=FILE")
                && !err.contains("cryptsetup"),
            "{err}"
        );
        let (code, out, err) = sh(&f, &gone, "0");
        assert_eq!(code, Some(127));
        assert!(
            out.is_empty()
                && err.contains("could not be run, so no keyslot was changed; exit status 127")
                && !err.contains("refused"),
            "{err}"
        );
        let (code, out, _) = sh(&f, &ok, "0");
        assert_eq!((code, out.as_str()), (Some(0), "body /t/root/k\n"));
        // --key-file.
        let g = or_fail("/t", "/k", "root", "/dev/vdb3", Kept::Given("/g", None, None), body);
        // No link: fails as a missing key file did, no key tested, the
        // refusal never labelled a warning.
        let (code, out, err) = sh(&g, &refuse, "0");
        assert_eq!(code, Some(3));
        assert!(
            out.is_empty()
                && err.starts_with("bko-holt key-path: /k: not in the restored tree\n")
                && err.contains("opens as it did")
                && !err.contains("warning")
                && !err.contains("cryptsetup"),
            "{err}"
        );
        // A link, --key-file's key opening it: a warning (key-path's
        // reason labelled one, then the step's), BODY not run.
        let (code, out, err) = sh(&g, &refuse_link, "0");
        assert_eq!(code, Some(0));
        assert!(
            out.is_empty()
                && err.starts_with("warning: bko-holt key-path: /k: leads to /gone, dangling\n")
                && err.contains("cryptsetup open --test-passphrase --key-file=/g /dev/vdb3")
                && err.contains(
                    "warning: root: the restored key file /k has a symbolic link on its path"
                )
                && !err.contains("luksAddKey"),
            "{err}"
        );
        // ... not opening it: the step fails, saying so, no `warning:`.
        let (code, out, err) = sh(&g, &refuse_link, "2");
        assert_eq!(code, Some(4));
        assert!(
            out.is_empty()
                && err.starts_with("bko-holt key-path: /k: leads to /gone, dangling\n")
                && err.contains("Nor does --key-file's key open /dev/vdb3")
                && err.contains("run the boot stage again with the format stage's --key-file")
                && !err.contains("warning"),
            "{err}"
        );
        // ... cryptsetup failing otherwise: its exit, and the reason.
        let (code, _, err) = sh(&g, &refuse_link, "5");
        assert_eq!(code, Some(5));
        assert!(
            err.contains("exit 5")
                && err.contains("bko-holt key-path: /k: leads to /gone")
                && !err.contains("warning"),
            "{err}"
        );
        let (code, out, _) = sh(&g, &ok, "0");
        assert_eq!((code, out.as_str()), (Some(0), "body /t/root/k\n"));
        let (code, _, err) = sh(&g, &gone, "0");
        assert_eq!(code, Some(127));
        assert!(err.contains("could not be run") && !err.contains("warning"), "{err}");
        // crypttab's key-slot=1: --key-file's key must open keyslot 1, the
        // only one the restored boot tries.  It opening another keyslot,
        // keyslot 1 being empty (exit 1, the format stage left it for the
        // key file) or holding another key (2), or it opening none, fails
        // the step, nothing changed; opening it, a warning.
        let p = or_fail("/t", "/k", "root", "/dev/vdb3", Kept::Given("/g", Some(1), None), body);
        for opens in ["0:1", "0:2", "2"] {
            let (code, out, err) = sh(&p, &refuse_link, opens);
            assert_eq!(code, Some(4), "{err}");
            assert!(
                out.is_empty()
                    && err.contains("cryptsetup open --test-passphrase --key-file=/g /dev/vdb3")
                    && err.contains("cryptsetup open --test-passphrase --key-slot=1 --key-file=/g /dev/vdb3") == (opens != "2")
                    && err.contains("Nor does --key-file's key open keyslot 1 of /dev/vdb3")
                    && err.contains("luksAddKey --key-slot=1")
                    && err.contains("if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot 0 while this run still has the key, else (a reboot since) the key stays in keyslot 0: remove it then (cryptsetup luksKillSlot --key-file=FILE /dev/vdb3 0)")
                    && !err.contains("warning"),
                "{opens}: {err}"
            );
        }
        // ... cryptsetup failing otherwise (exit 1 there: --key-file can't
        // be read): its exit, not that the key doesn't open keyslot 1,
        // which is never asked.
        let (code, out, err) = sh(&p, &refuse_link, "1");
        assert_eq!(code, Some(1), "{err}");
        assert!(
            out.is_empty()
                && err.contains("cryptsetup open --test-passphrase on /dev/vdb3: exit 1")
                && err.contains("bko-holt key-path: /k: leads to /gone")
                && !err.contains("--key-slot=1 --key-file")
                && !err.contains("Nor does")
                && !err.contains("warning"),
            "{err}"
        );
        let (code, out, err) = sh(&p, &refuse_link, "0");
        assert_eq!(code, Some(0), "{err}");
        assert!(
            out.is_empty()
                && err.contains("--key-slot=1 --key-file=/g")
                && err.contains("opens with --key-file's key in keyslot 1")
                && !err.contains("luksAddKey"),
            "{err}"
        );
        // The temporary key's steps with crypttab's key-slot=1: a link's
        // refusal says to put the target back or a key in keyslot 1 by
        // hand (with the temporary key, or GRUB's passphrase), never to
        // start again from the format stage, which leaves keyslot 1 free
        // for the key file again.
        for kept in [Kept::Temp(Some(1)), Kept::TempOr("GRUB's", Some(1))] {
            let f = or_fail("/t", "/k", "root", "/dev/vdb3", kept, body);
            let (code, out, err) = sh(&f, &refuse_link, "0");
            assert_eq!(code, Some(4), "{err}");
            assert!(
                out.is_empty()
                    && err.contains("put a key you have in keyslot 1 (cryptsetup luksAddKey --key-slot=1 --key-file=OLD /dev/vdb3 FILE, OLD: the temporary key")
                    && err.contains("starting again from the format stage leaves keyslot 1 free for /k again")
                    && err.contains("run the boot stage again with --key-file root=FILE")
                    && err.ends_with("in keyslot 1; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot 0 while this run still has the key, else (a reboot since) the key stays in keyslot 0: remove it then (cryptsetup luksKillSlot --key-file=FILE /dev/vdb3 0)\n")
                    && !err.contains("start again from the format stage with")
                    && !err.contains("cryptsetup open"),
                "{err}"
            );
            assert_eq!(
                err.contains("else leave --key-file=OLD out and type GRUB's"),
                matches!(kept, Kept::TempOr(..)),
                "{err}"
            );
            // No link: put the file back, as without key-slot=.
            let (code, _, err) = sh(&f, &refuse, "0");
            assert_eq!(code, Some(3), "{err}");
            assert!(err.contains("To go on, put /k back") && !err.contains("keyslot 1") && !err.contains("luksKillSlot"), "{err}");
        }
        // or_warn: refused either way: a warning, exit 0; no bko-holt: 127.
        let w = or_warn("/t", "/k", "root", true, "root: skipped", body);
        for holt in [&refuse, &refuse_link] {
            let (code, out, err) = sh(&w, holt, "0");
            assert_eq!(code, Some(0));
            assert!(
                out.is_empty() && err.contains("warning: root: skipped"),
                "{err}"
            );
        }
        let (code, _, err) = sh(&w, &gone, "0");
        assert_eq!(code, Some(127));
        assert!(!err.contains("warning:"), "{err}");
        let (code, out, _) = sh(&w, &ok, "0");
        assert_eq!((code, out.as_str()), (Some(0), "body /t/root/k\n"));
    }

    /// The dump's record: only with a link on the path, followed in the
    /// dump's tree (a --sysroot's absolute link from its own root).
    #[test]
    fn dump_records_links_only() {
        let t = Tree::new("keylink-dump");
        let sys = Sys::sysroot(t.root(), true);
        t.file("/crypto_keyfile.bin", b"k");
        t.file("/root/k", b"k");
        assert_eq!(of(&sys, "/crypto_keyfile.bin"), None);
        assert_eq!(of(&sys, "/nope"), None);
        assert_eq!(of(&sys, "/dev/sdz"), None);
        assert_eq!(of(&sys, "none"), None);
        std::fs::create_dir_all(t.p("/etc/keys")).unwrap();
        symlink("/root/k", t.p("/etc/root.key")).unwrap();
        let l = |r: &str, regular| {
            Some(Link {
                resolved: Some(r.into()),
                regular,
            })
        };
        assert_eq!(of(&sys, "/etc/root.key"), l("/root/k", true));
        symlink("../../../root/k", t.p("/etc/keys/rel.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/rel.key"), l("/root/k", true));
        symlink("/root", t.p("/rootlink")).unwrap();
        assert_eq!(of(&sys, "/rootlink/k"), l("/root/k", true));
        symlink("/run/keys/k", t.p("/etc/keys/run.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/run.key"), l("/run/keys/k", false));
        // Through /run on the way, though it ends in a regular file: the
        // restored boot's /run has nothing the restore put there.
        std::fs::create_dir_all(t.p("/run")).unwrap();
        symlink("/root/k", t.p("/run/x")).unwrap();
        symlink("/run/x", t.p("/etc/keys/via-run.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/via-run.key"), l("/run/x", false));
        symlink("/run/d", t.p("/etc/keys/rd")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/rd/k"), l("/run/d/k", false));
        // The rest after it as the link wrote it, `..` and all: the path
        // the restored boot would look for, not one it never names.
        symlink("/run/a/../../root/k", t.p("/etc/keys/run-up.key")).unwrap();
        assert_eq!(
            of(&sys, "/etc/keys/run-up.key"),
            l("/run/a/../../root/k", false)
        );
        // `..` out of /dev itself is followed (boot has /dev too).
        std::fs::create_dir_all(t.p("/dev")).unwrap();
        symlink("/dev/../root/k", t.p("/etc/keys/devup.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/devup.key"), l("/root/k", true));
        symlink("/root/gone/x", t.p("/etc/keys/gone.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/gone.key"), l("/root/gone/x", false));
        symlink("/root/gone/../k", t.p("/etc/keys/gone-up.key")).unwrap();
        assert_eq!(
            of(&sys, "/etc/keys/gone-up.key"),
            l("/root/gone/../k", false)
        );
        symlink("/root", t.p("/etc/keys/dir.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/dir.key"), l("/root", false));
        // A trailing `/` names a directory: none on a regular file.
        assert_eq!(of(&sys, "/root/k/"), None);
        assert_eq!(of(&sys, "/etc/root.key/"), l("/root/k/", false));
        symlink("/root/k/", t.p("/etc/keys/slash.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/slash.key"), l("/root/k/", false));
        symlink("b", t.p("/etc/keys/a")).unwrap();
        symlink("a", t.p("/etc/keys/b")).unwrap();
        assert_eq!(
            of(&sys, "/etc/keys/a"),
            Some(Link {
                resolved: None,
                regular: false
            })
        );
        // The fields, and back.
        let e = l("/root/k", true)
            .unwrap()
            .into_entry(Obj::new().set("key_file", "/etc/root.key").into());
        assert_eq!(e.get(RESOLVED).and_then(Value::as_str), Some("/root/k"));
        assert_eq!(Link::recorded(&e), l("/root/k", true));
        assert_eq!(
            Link::recorded(&Obj::new().set("key_file", "/k").into()),
            None
        );
    }

    /// /etc read through an overlay (ABRoot's, `SourceChroot::etc_upper`):
    /// `of` asks each part of the path in turn, so a directory link the
    /// upper has above the key file is the last part of one question
    /// (`Sys::readlink` sees it there) and is followed from its place in
    /// /etc, never passed through unseen; a link to a key file in the
    /// upper, or in the lower showing through, the same.
    #[test]
    fn dump_records_links_through_the_etc_overlay() {
        use crate::sys::{FakeRunner, SourceChroot};
        let t = Tree::new("keylink-dump-ovl");
        let up = "/var/lib/abroot/etc/vos-b";
        t.file("/root/k", b"k")
            .file("/var/keys/home.key", b"h")
            .file("/etc/lower.key", b"l")
            .file(&format!("{up}/upper.key"), b"u")
            .symlink(&format!("{up}/keys"), "../var/keys")
            .symlink(&format!("{up}/run.key"), "/run/keys/k")
            .symlink(&format!("{up}/root.key"), "/root/k")
            .symlink(&format!("{up}/up.key"), "upper.key")
            .symlink("/etc/to-lower.key", "lower.key");
        let off = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_source(Some(
            SourceChroot {
                altroot: "/mnt/bko-src".into(),
                etc_upper: Some(up.trim_start_matches('/').into()),
                ..Default::default()
            },
        ));
        let l = |r: &str, regular| {
            Some(Link {
                resolved: Some(r.into()),
                regular,
            })
        };
        assert_eq!(of(&off, "/etc/upper.key"), None);
        assert_eq!(of(&off, "/etc/lower.key"), None);
        assert_eq!(
            of(&off, "/etc/keys/home.key"),
            l("/var/keys/home.key", true)
        );
        assert_eq!(
            of(&off, "/etc/keys/gone.key"),
            l("/var/keys/gone.key", false)
        );
        assert_eq!(of(&off, "/etc/root.key"), l("/root/k", true));
        assert_eq!(of(&off, "/etc/run.key"), l("/run/keys/k", false));
        assert_eq!(of(&off, "/etc/up.key"), l("/etc/upper.key", true));
        assert_eq!(of(&off, "/etc/to-lower.key"), l("/etc/lower.key", true));
    }

    #[test]
    fn refusals() {
        let l = |r: Option<&str>, regular| Link {
            resolved: r.map(Into::into),
            regular,
        };
        assert_eq!(l(Some("/root/k"), true).refusal("/etc/k"), None);
        assert!(
            l(Some("/run/keys/k"), true)
                .refusal("/etc/k")
                .unwrap()
                .contains("/run/keys/k, under /dev")
        );
        assert!(
            l(Some("/root/gone"), false)
                .refusal("/etc/k")
                .unwrap()
                .contains("dangling")
        );
        assert!(l(None, false).refusal("/etc/k").unwrap().contains("loops"));
    }
}
