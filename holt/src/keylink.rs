//! A LUKS key file the restored system reads through a symbolic link
//! (docs/design/crypttab-key-link.md).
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

/// What the dump found of a key file with a link on its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The path it leads to in the source's tree, followed as a chroot at
    /// its root would (absolute links from the root, relative ones from
    /// their directory, `..` at the root staying there); for a dangling
    /// link, the path that isn't there.  None: a loop.
    pub resolved: Option<String>,
    /// Whether that is a regular file.
    pub regular: bool,
}

/// The JSON names of `Link`'s fields in a crypttab entry.
pub const RESOLVED: &str = "key_file_resolved";
pub const REGULAR: &str = "key_file_regular";

/// K's link, in SYS's tree (the running system's, or --sysroot's, /etc
/// read through its overlay as `Sys::readlink` reads it): None when K isn't
/// a file the restore brings back (`restorable_key_file`) or no link is on
/// its path, so a dump without one is as before.
pub fn of(sys: &Sys, k: &str) -> Option<Link> {
    if !crate::load::commands::restorable_key_file(k) {
        return None;
    }
    let mut todo: Vec<String> = k
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .rev()
        .map(str::to_string)
        .collect();
    let mut cur: Vec<String> = Vec::new();
    let mut links = 0;
    let at = |cur: &[String]| format!("/{}", cur.join("/"));
    while let Some(c) = todo.pop() {
        if c == ".." {
            cur.pop();
            continue;
        }
        let mut next = cur.clone();
        next.push(c);
        let here = at(&next);
        if let Some(to) = sys.readlink(&here) {
            links += 1;
            if links > MAX_LINKS {
                return Some(Link {
                    resolved: None,
                    regular: false,
                });
            }
            if to.starts_with('/') {
                cur.clear();
            }
            todo.extend(
                to.split('/')
                    .filter(|c| !c.is_empty() && *c != ".")
                    .rev()
                    .map(str::to_string),
            );
            continue;
        }
        if !sys.exists(&here) || (!todo.is_empty() && !sys.is_dir(&here)) {
            if links == 0 {
                return None;
            }
            // Dangling: the path it names, the rest unfollowed.
            next.extend(todo.into_iter().rev().filter(|c| c != ".."));
            return Some(Link {
                resolved: Some(at(&next)),
                regular: false,
            });
        }
        cur = next;
    }
    if links == 0 {
        return None;
    }
    let p = at(&cur);
    Some(Link {
        regular: sys.is_file(&p),
        resolved: Some(p),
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

    /// Why the restored system's boot can't read K through it, or None: it
    /// leads to a regular file the restore brings back.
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

/// The exit status of `key-path`'s refusal (2 is bad usage).
pub const REFUSED: u8 = 3;

/// K (a key file's absolute path on the restored system) as the restored
/// system reads it from the restored tree TARGET: every link followed
/// inside TARGET (`rewrite::resolve_in_target`).  Refused: K not a path the
/// restore brings back, a loop, a target that isn't there, isn't a regular
/// file (a directory, FIFO, device) or lies under /dev, /proc, /sys or
/// /run, one other than EXPECT (the path on the restored system, when
/// given), and a name with a newline (the shell's `$(...)` would cut it).
pub(crate) fn resolve(target: &str, k: &str, expect: Option<&str>) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStrExt;
    if !crate::load::commands::restorable_key_file(k) {
        return Err(format!(
            "{k}: not a file in the restored tree (on another device, under /dev, /proc, /sys or /run, or not an absolute path without `..`)"
        ));
    }
    let root = Path::new(target);
    let full = root.join(k.trim_start_matches('/'));
    let real = match crate::load::rewrite::resolve_in_target(target, &full) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return Err(format!(
                "{k}: not in the restored tree {target} (missing, a dangling link, or a link through something that isn't a directory)"
            ));
        }
        Err(e) => return Err(format!("{k}: {e}")),
    };
    let rel = real.strip_prefix(root).unwrap_or(&real);
    let on = format!("/{}", rel.to_string_lossy());
    if under_unrestored(&on) {
        return Err(format!(
            "{k}: leads to {on}, under /dev, /proc, /sys or /run, which the restore doesn't bring back"
        ));
    }
    match std::fs::symlink_metadata(&real) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(m) => {
            let what = if m.is_dir() {
                "a directory"
            } else {
                "not a regular file (a FIFO, socket or device)"
            };
            return Err(format!("{k}: leads to {on}, {what}"));
        }
        Err(e) => return Err(format!("{k}: {}: {e}", real.display())),
    }
    if let Some(e) = expect.filter(|e| *e != on) {
        return Err(format!(
            "{k}: leads to {on}, not {e} (a symbolic link on its path)"
        ));
    }
    if real.as_os_str().as_bytes().contains(&b'\n') {
        return Err(format!("{k}: leads to a name with a newline in it"));
    }
    Ok(real)
}

const USAGE: &str = "usage: bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn]\n";

/// `bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn]`: the boot
/// stage's key steps (load's `restored_key_files`).  Prints `KEY_FILE` as
/// the restored system in TARGET reads it (`resolve`), else says why not
/// on standard error (`warning: ` first with --warn) and exits `REFUSED`.
/// Reads only; writes nothing.
pub fn main(args: &[String]) -> u8 {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut pos: Vec<&str> = Vec::new();
    let mut expect: Option<&str> = None;
    let mut warn = false;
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
            "--warn" => warn = true,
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
            eprintln!(
                "{}bko-holt key-path: {e}",
                if warn { "warning: " } else { "" }
            );
            REFUSED
        }
    }
}

/// The shell words of the boot stage's call: `"${BKO_HOLT:-bko-holt}"
/// key-path T K` (exec gives a key step `BKO_HOLT`, the bko-holt that runs
/// the plan, so the plan names no machine's path; typed by hand, the
/// bko-holt on PATH), with `--expect K` when EXPECT (a recorded key file:
/// no link on its path).
pub(crate) fn call(t: &str, k: &str, expect: bool, warn: bool) -> String {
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
    if warn {
        s += " --warn";
    }
    s
}

/// The variable a key step's script holds the resolved key file in, quoted
/// for the cryptsetup words after it.
pub(crate) const VAR: &str = "\"$k\"";

/// A key step's script whose temporary key would go after it (or no other
/// keyslot opens it): K resolved in T into `$k`, else the step fails there,
/// before any keyslot is added or the temporary key removed (it stays, so
/// the boot stage can run again), saying how to go on.  Then BODY.
pub(crate) fn or_fail(t: &str, k: &str, open_as: &str, under: &str, body: &str) -> String {
    use crate::load::shell_quote;
    let why = format!(
        "{open_as}: no keyslot of the restored key file {k} (above): the restored system would not read it at boot either. The temporary key is kept, and {under} still opens with it. To go on, start again from the format stage with --key-file {open_as}=FILE (FILE: the key the source read at boot); --key-file given to the boot stage alone cannot add it"
    );
    format!(
        "k=$({}) || {{ s=$?; echo {} >&2; exit $s; }}; {body}",
        call(t, k, false, false),
        shell_quote(&why)
    )
}

/// A key step's script whose keyslot can be left out (another keyslot
/// opens the container: --key-file's, or a recorded key file crypttab
/// doesn't name): K resolved in T into `$k`, then BODY; else a `warning:`
/// (the step `warns`, so the terminal has it) and no keyslot of K.  Any
/// other failure of the call (bko-holt not found) fails the step.  EXPECT:
/// K's path must have no link (`call`).
pub(crate) fn or_warn(t: &str, k: &str, expect: bool, warning: &str, body: &str) -> String {
    use crate::load::shell_quote;
    format!(
        "if k=$({}); then {body}; else s=$?; [ $s = {REFUSED} ] || exit $s; echo {} >&2; fi",
        call(t, k, expect, true),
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

    fn on(t: &str, r: &Result<PathBuf, String>) -> String {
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
            e.contains("leads to /root/k, not /etc/keys/root.key"),
            "{e}"
        );
        let e = resolve(&t, "/etc/hk/home.key", Some("/etc/hk/home.key")).unwrap_err();
        assert!(e.contains("not /etc/hk/home.key"), "{e}");
    }

    #[test]
    fn resolve_refuses() {
        let (_d, t) = dir("keylink-refuse");
        // Missing, and dangling.
        let e = resolve(&t, "/crypto_keyfile.bin", None).unwrap_err();
        assert!(e.contains("not in the restored tree"), "{e}");
        link(&t, "/etc/keys/gone.key", "/root/gone");
        let e = resolve(&t, "/etc/keys/gone.key", None).unwrap_err();
        assert!(e.contains("dangling"), "{e}");
        // A loop.
        link(&t, "/etc/keys/a", "b");
        link(&t, "/etc/keys/b", "a");
        let e = resolve(&t, "/etc/keys/a", None).unwrap_err();
        assert!(e.contains("too many symlinks"), "{e}");
        // A directory, and a FIFO.
        std::fs::create_dir_all(Path::new(&t).join("var/keydir")).unwrap();
        link(&t, "/etc/keys/dir.key", "/var/keydir");
        let e = resolve(&t, "/etc/keys/dir.key", None).unwrap_err();
        assert!(e.contains("leads to /var/keydir, a directory"), "{e}");
        let fifo = Path::new(&t).join("var/fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        link(&t, "/etc/keys/fifo.key", "../../var/fifo");
        let e = resolve(&t, "/etc/keys/fifo.key", None).unwrap_err();
        assert!(e.contains("leads to /var/fifo, not a regular file"), "{e}");
        // Into /run or /dev (empty in the tree at that point, or not).
        write(&t, "/run/keys/k", b"x");
        link(&t, "/etc/keys/run.key", "/run/keys/k");
        let e = resolve(&t, "/etc/keys/run.key", None).unwrap_err();
        assert!(e.contains("leads to /run/keys/k, under /dev"), "{e}");
        write(&t, "/dev/sdz", b"x");
        link(&t, "/etc/keys/dev.key", "../../dev/sdz");
        let e = resolve(&t, "/etc/keys/dev.key", None).unwrap_err();
        assert!(e.contains("leads to /dev/sdz"), "{e}");
        // Not a path the restore brings back at all.
        for k in ["/run/k", "/a/../k", "k", "/k:LABEL=X"] {
            assert!(resolve(&t, k, None).is_err(), "{k}");
        }
    }

    #[test]
    fn main_prints_or_refuses() {
        let (_d, t) = dir("keylink-main");
        write(&t, "/k", b"x");
        let a = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(main(&a(&[&t, "/k"])), 0);
        assert_eq!(main(&a(&[&t, "/nope", "--warn"])), REFUSED);
        assert_eq!(main(&a(&[&t])), 2);
        assert_eq!(main(&a(&[&t, "/k", "--expect"])), 2);
    }

    #[test]
    fn scripts() {
        assert_eq!(
            call("/mnt/bko-target", "/etc/k", true, true),
            "\"${BKO_HOLT:-bko-holt}\" key-path /mnt/bko-target /etc/k --expect /etc/k --warn"
        );
        let s = or_fail("/t", "/k", "root", "/dev/vdb3", "B");
        assert!(
            s.starts_with(
                "k=$(\"${BKO_HOLT:-bko-holt}\" key-path /t /k) || { s=$?; echo 'root: no keyslot"
            ),
            "{s}"
        );
        assert!(s.contains("--key-file root=FILE"), "{s}");
        assert!(s.ends_with("exit $s; }; B"), "{s}");
        let s = or_warn("/t", "/k", false, "root: w", "B");
        assert_eq!(
            s,
            "if k=$(\"${BKO_HOLT:-bko-holt}\" key-path /t /k --warn); then B; else s=$?; [ $s = 3 ] || exit $s; echo 'warning: root: w' >&2; fi"
        );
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
        symlink("/root/gone/x", t.p("/etc/keys/gone.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/gone.key"), l("/root/gone/x", false));
        symlink("/root", t.p("/etc/keys/dir.key")).unwrap();
        assert_eq!(of(&sys, "/etc/keys/dir.key"), l("/root", false));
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
