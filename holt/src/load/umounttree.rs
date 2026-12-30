//! `bko-holt umount-tree T` unmounts every mount at or under T that
//! /proc/self/mountinfo lists, each before the one it's on, and stops at the
//! first umount that fails (busy and the like).
//!
//! Load's close stage runs it where nothing is mounted at T itself:
//! `umount --recursive T` fails there with "not mounted".  Ubuntu Core's tree
//! is always so, as its four partitions are at snap-bootstrap's mount points
//! under T/run/mnt (load/snapcore.rs).  Any other tree is so when close runs
//! again, or after a stop before the mount stage: there may be nothing under T
//! either then, and that is success.
//!
//! mountinfo has each path without `//`, `.`, `..` or symbolic links, so T is
//! made one like that first (`leads_to`): compared as it was given, `/mnt//x`
//! or a link to the tree had "nothing mounted", with all of it still there.

use crate::mounts::{Mount, parse_mountinfo};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// The most symbolic links followed for T, so a loop ends: Linux's own limit.
const MAX_LINKS: u32 = 40;

/// Where the absolute path T leads, as mountinfo names it.  A link at its end
/// is followed too: umount does, and what it leads to is what T names.
/// `READ_LINK` is `std::fs::read_link`, which a mount whose server is gone
/// can answer as well.
///
/// From the first part that can't be looked at the rest stays as it's written.
/// It may be gone, and then nothing is mounted there; or dead, and then what
/// mountinfo has there is to come off all the same.
///
/// # Errors
///
/// When it can't be told: a `..` after such a part or after a file, or too
/// many links.  And when T leads to /.  (A T that is / or not absolute is
/// given back as it is, for `run` to refuse.)
fn leads_to(
    t: &str,
    read_link: impl Fn(&Path) -> std::io::Result<PathBuf>,
) -> Result<String, String> {
    if !t.starts_with('/') || t.trim_matches('/').is_empty() {
        return Ok(t.to_string());
    }
    // `/` is a part too: it leads back to the root.
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev().filter(|c| *c != Component::CurDir);
        parts.map(|c| c.as_os_str().to_owned()).collect()
    };
    // The parts still to follow, the next one last.
    let mut todo = parts(Path::new(t));
    let mut at = PathBuf::new();
    let mut links = 0;
    let mut unseen = None;
    while let Some(part) = todo.pop() {
        let up = part == "..";
        let here = at.join(part);
        if unseen.is_none() {
            match read_link(&here) {
                Ok(to) if links < MAX_LINKS => {
                    links += 1;
                    todo.extend(parts(&to));
                    continue;
                }
                Ok(_) => return Err(format!("{t} has too many symbolic links")),
                // EINVAL: it's there, and no link.
                Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
                Err(e) => unseen = Some(format!("{}: {e}", here.display())),
            }
        }
        match &unseen {
            Some(why) if up => return Err(format!("where {t} leads isn't known: {why}")),
            None if up => {
                at.pop();
            }
            _ => at = here,
        }
    }
    if at == Path::new("/") {
        return Err(format!("{t} leads to /, which isn't unmounted"));
    }
    // (As `parse_mountinfo` has a name that isn't UTF-8.)
    Ok(at.to_string_lossy().into_owned())
}

/// Those of MOUNTS at or under T, in the order they come off: the deepest in
/// the tree of mounts first, so each before the mount it's on, and of two
/// stacked at one path the top one.  Of two at the same depth the one listed
/// later is first.
///
/// T is compared as it's written, so it should have no end slash.
pub fn order<'a>(mounts: &'a [Mount], t: &str) -> Vec<&'a Mount> {
    // autorewritten
    let parent: HashMap<u32, u32> = mounts.iter().map(|m| (m.id, m.parent)).collect();
    // The length of the way up from M.  The longest there can be has every
    // mount and a parent that isn't listed; a cycle is cut off there.
    let depth = |m: &Mount| {
        std::iter::successors(Some(m.id), |id| {
            parent.get(id).copied().filter(|up| up != id)
        })
        .take(mounts.len() + 1)
        .count()
    };
    let at_or_under = |m: &&Mount| {
        m.target
            .strip_prefix(t)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut found: Vec<&Mount> = mounts.iter().rev().filter(at_or_under).collect();
    // A stable sort: those at the same depth stay as they are, last listed first.
    found.sort_by_cached_key(|m| Reverse(depth(m)));
    found
}

/// Unmounts what's at or under T, a path as mountinfo has it, and gives back
/// the paths in the order they were unmounted.  READ gives mountinfo's text,
/// UMOUNT unmounts what is at a path.  The mounts are read again before each
/// umount, as the one before may have taken others with it (propagation).
///
/// # Errors
///
/// When T is / or not an absolute path, and at the first READ or UMOUNT that
/// fails.  Also when a mount is still there after its umount: without that,
/// it would be tried forever.
pub fn run(
    t: &str,
    mut read: impl FnMut() -> Result<String, String>,
    mut umount: impl FnMut(&str) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    // autorewritten
    // Nothing is left of /, so it's refused too.
    let t = t.trim_end_matches('/');
    if !t.starts_with('/') {
        return Err("umount-tree: the target is an absolute path other than /".into());
    }
    let mut done = Vec::new();
    let mut last = None;
    loop {
        let mounts = parse_mountinfo(&read()?);
        let Some(&next) = order(&mounts, t).first() else {
            return Ok(done);
        };
        // By its ID: another mount may have been under it at the same path.
        if last == Some(next.id) {
            return Err(format!(
                "{} is still mounted (mount {}) after umount said it wasn't",
                next.target, next.id
            ));
        }
        umount(&next.target)?;
        done.push(next.target.clone());
        last = Some(next.id);
    }
}

/// `bko-holt umount-tree T`, with ARGS what follows the subcommand's name.
/// Gives back the exit status: 0 also when nothing was mounted, 1 for a
/// failure, 2 for wrong usage.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let [t] = args else {
        eprintln!("usage: bko-holt umount-tree TARGET");
        return 2;
    };
    // Once, before the first umount: after it a path may lead elsewhere.
    let at = leads_to(t, |p| std::fs::read_link(p));
    match at.and_then(|at| run(&at, mountinfo, umount)) {
        Ok(done) => {
            if done.is_empty() {
                println!("umount-tree: nothing is mounted at or under {t}");
            }
            0
        }
        Err(e) => {
            eprintln!("bko-holt umount-tree: {e}");
            1
        }
    }
}

/// The text of this process's mountinfo.
fn mountinfo() -> Result<String, String> {
    const MOUNTINFO: &str = "/proc/self/mountinfo";
    crate::bytes::read_to_string_bounded(Path::new(MOUNTINFO), 16 << 20)
        .map_err(|e| format!("{MOUNTINFO}: {e}"))
}

/// Prints `umount P`, then runs it.  An error has what umount said on stderr, in
/// English whatever the locale.
fn umount(p: &str) -> Result<(), String> {
    // autorewritten
    println!("umount {}", super::shell_quote(p));
    let out = std::process::Command::new("umount")
        .arg(p)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("umount: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let failed = format!("umount {p} failed ({})", out.status);
    Err(match String::from_utf8_lossy(&out.stderr).trim() {
        "" => failed,
        why => format!("{failed}: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::{leads_to, order, run};
    use crate::mounts::parse_mountinfo;
    use std::cell::RefCell;
    use std::io::{Error, ErrorKind};

    /// A mount: its ID, its parent's and where it is.
    type Row = (u32, u32, &'static str);

    /// The mountinfo of ROWS.
    fn list(rows: &[Row]) -> String {
        let line = |(id, on, at): &Row| format!("{id} {on} 0:9 / {at} rw - tmpfs tmpfs rw\n");
        rows.iter().map(line).collect::<Vec<_>>().concat()
    }

    /// The IDs of what `order` gives.
    fn ids(t: &str, rows: &[Row]) -> Vec<u32> {
        let mounts = parse_mountinfo(&list(rows));
        order(&mounts, t).iter().map(|m| m.id).collect()
    }

    #[test]
    fn each_mount_comes_before_the_one_it_is_on() {
        // autorewritten
        // Ubuntu Core's: nothing at T, and a mount on one of the partitions.
        let core = [
            (22, 1, "/"),
            (40, 22, "/t/run/mnt/data"),
            (44, 40, "/t/run/mnt/data/system-data/dev"),
            (41, 22, "/t/run/mnt/ubuntu-boot"),
        ];
        assert_eq!(ids("/t", &core), [44, 41, 40]);
        // Two stacked at /t/home, one on the top one.  Neither the list's
        // order nor the length of a path counts.
        let stacked = [
            (34, 33, "/t/home/x"),
            (33, 31, "/t/home"),
            (31, 30, "/t/home"),
            (30, 22, "/t"),
            (35, 22, "/t/a/b/c/d/e/f"),
        ];
        assert_eq!(ids("/t", &stacked), [34, 33, 31, 35, 30]);
    }

    #[test]
    fn only_what_is_at_or_under_the_target() {
        // autorewritten
        let rows = [
            (22, 1, "/"),
            (30, 22, "/t"),
            (31, 22, "/t2"),
            (32, 22, "/t/a"),
            (33, 22, "/mnt/t/a"),
            (34, 22, "/t//b"),
        ];
        assert_eq!(ids("/t", &rows), [34, 32, 30]);
        assert_eq!(ids("/t/a", &rows), [32]);
        // An end slash counts.
        assert_eq!(ids("/t/", &rows), [34]);
        assert_eq!(ids("/", &rows), [22]);
        assert_eq!(ids("", &rows), [34, 33, 32, 31, 30, 22]);
    }

    #[test]
    fn lists_that_are_no_tree() {
        assert_eq!(ids("/t", &[(31, 30, "/t"), (30, 99, "/t")]), [31, 30]);
        // One that is its own parent is less deep than one whose parent isn't
        // listed.
        assert_eq!(ids("/t", &[(30, 99, "/t"), (31, 31, "/t")]), [30, 31]);
        // Of two with one ID the later one's parent counts, for both.
        let twice = [(3, 9, "/t/a"), (3, 2, "/t/b"), (2, 9, "/t")];
        assert_eq!(ids("/t", &twice), [3, 3, 2]);
    }

    /// In a thread of its own, so that a way up without an end is a failure here,
    /// not a test that hangs.
    #[test]
    fn a_circle_counts_as_the_deepest() {
        let circle = [(4, 3, "/t"), (3, 2, "/t"), (2, 3, "/t"), (1, 9, "/t")];
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(ids("/t", &circle)));
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(got, Ok(vec![2, 3, 4, 1]));
    }

    /// What `run` gives back for T, and its calls: `read`, and the path of each
    /// umount.  READ gives one of LISTS after the other and then an error, and
    /// UMOUNT fails at the path BUSY.
    fn calls(t: &str, lists: &[&[Row]], busy: &str) -> (Result<Vec<String>, String>, String) {
        // autorewritten
        let calls = RefCell::new(Vec::new());
        let mut lists = lists.iter();
        let read = || {
            calls.borrow_mut().push("read".to_string());
            lists.next().map(|l| list(l)).ok_or("no list".to_string())
        };
        let umount = |p: &str| {
            calls.borrow_mut().push(p.to_string());
            if p == busy {
                return Err(format!("{p} is busy"));
            }
            Ok(())
        };
        let result = run(t, read, umount);
        (result, calls.into_inner().join(", "))
    }

    fn done(paths: &[&str]) -> Vec<String> {
        paths.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_mounts_are_read_again_before_each_umount() {
        // autorewritten
        let (t, a, b) = ((30, 22, "/t"), (31, 30, "/t/a"), (32, 31, "/t/my\\040dir"));
        let (other, new) = ((23, 22, "/t2"), (33, 30, "/t/new"));
        // /t/a goes with the first umount, and /t/new comes after it.
        let lists: [&[Row]; 4] = [&[other, t, a, b], &[other, t, new], &[other, t], &[other]];
        let (result, log) = calls("/t//", &lists, "");
        assert_eq!(result, Ok(done(&["/t/my dir", "/t/new", "/t"])));
        assert_eq!(log, "read, /t/my dir, read, /t/new, read, /t, read");
        let nothing_left = calls("/t", &[&[other]], "");
        assert_eq!(nothing_left, (Ok(done(&[])), "read".into()));
    }

    #[test]
    fn the_first_error_ends_it() {
        let rows: &[Row] = &[(30, 22, "/t"), (31, 30, "/t/a"), (32, 31, "/t/b")];
        let (result, log) = calls("/t", &[rows, &rows[..2], &rows[..1]], "/t/a");
        assert_eq!(result, Err("/t/a is busy".into()));
        assert_eq!(log, "read, /t/b, read, /t/a");
        let (result, log) = calls("/t", &[rows], "");
        assert_eq!(result, Err("no list".into()));
        assert_eq!(log, "read, /t/b, read");
    }

    #[test]
    fn a_umount_that_did_nothing_is_an_error() {
        // autorewritten
        let (lower, upper) = ((30, 22, "/t/a"), (31, 30, "/t/a"));
        let (result, log) = calls("/t", &[&[lower, upper], &[lower, upper]], "");
        let still = "/t/a is still mounted (mount 31) after umount said it wasn't";
        assert_eq!(result, Err(still.into()));
        assert_eq!(log, "read, /t/a, read");
        // Another mount at the same path is no error, nor is a new one with the
        // ID of one that went before the last.
        let (result, _) = calls("/t", &[&[lower, upper], &[lower], &[upper], &[]], "");
        assert_eq!(result, Ok(done(&["/t/a", "/t/a", "/t/a"])));
    }

    #[test]
    fn a_target_that_is_refused() {
        let refused = "umount-tree: the target is an absolute path other than /";
        for t in ["", "/", "//", "t", "t/", "./t", " /t"] {
            let (result, log) = calls(t, &[], "");
            assert_eq!((result, &*log), (Err(refused.into()), ""), "{t:?}");
        }
    }

    /// What `leads_to` gives for T, where these are directories, a file, links,
    /// and mounts whose server is gone.
    fn led(t: &str) -> Result<String, String> {
        leads_to(t, |path| {
            let path = path.to_str().unwrap();
            if let Some(dir) = path.strip_suffix("/file/..") {
                return Err(Error::new(ErrorKind::NotADirectory, format!("{dir}: no")));
            }
            match path.strip_suffix("/..").unwrap_or(path) {
                "/" | "" | "/mnt" | "/mnt/t" | "/mnt/t/a" | "/mnt/a b" | "/mnt/file" => {
                    Err(ErrorKind::InvalidInput.into())
                }
                "/mnt/dead" | "/mnt/dead/x" => Err(ErrorKind::NotConnected.into()),
                "/mnt/stale" => Err(ErrorKind::StaleNetworkFileHandle.into()),
                "/mnt/link" => Ok("t".into()),
                "/mnt/t/up" => Ok("../../mnt/./t//a/".into()),
                "/mnt/abs" => Ok("/mnt/link/a".into()),
                "/mnt/todead" => Ok("dead".into()),
                "/mnt/togone" => Ok("/mnt/gone/y".into()),
                "/mnt/top" => Ok("/".into()),
                "/mnt/loop" => Ok("loop".into()),
                _ => Err(ErrorKind::NotFound.into()),
            }
        })
    }

    #[test]
    fn where_a_target_leads() {
        for (t, at) in [
            ("/mnt/t", "/mnt/t"),
            ("//mnt/./t//", "/mnt/t"),
            ("/mnt/t/..", "/mnt"),
            ("/../mnt/t/a/../../t", "/mnt/t"),
            ("/mnt/a b", "/mnt/a b"),
            ("/mnt/link", "/mnt/t"),
            ("/mnt/link/", "/mnt/t"),
            // `..` is what is above the link's directory, not above the link.
            ("/mnt/abs/..", "/mnt/t"),
            ("/mnt/t/up", "/mnt/t/a"),
            ("/mnt/top/mnt/t", "/mnt/t"),
            // Not there, or below a file.
            ("/mnt/gone//x/.", "/mnt/gone/x"),
            ("/mnt/togone", "/mnt/gone/y"),
            ("/mnt/file/x", "/mnt/file/x"),
            // Dead, and to be unmounted all the same.
            ("/mnt/dead/", "/mnt/dead"),
            ("/mnt/todead//x", "/mnt/dead/x"),
            ("/mnt/stale/y", "/mnt/stale/y"),
            // `run` refuses these.
            ("/", "/"),
            ("//", "//"),
            ("", ""),
            ("mnt/t", "mnt/t"),
        ] {
            assert_eq!(led(t), Ok(at.into()), "{t}");
        }
        for (t, why) in [
            ("/mnt/gone/../t", " leads isn't known: /mnt/gone: "),
            ("/mnt/link/gone/x/..", " leads isn't known: /mnt/t/gone: "),
            ("/mnt/dead/../t", " leads isn't known: /mnt/dead: "),
            ("/mnt/file/../t", " leads isn't known: /mnt/file/..: "),
            ("/mnt/loop", "/mnt/loop has too many symbolic links"),
            ("/mnt/top", "/mnt/top leads to /, which isn't unmounted"),
            ("/mnt/..", "/mnt/.. leads to /, which isn't unmounted"),
            ("/.", "/. leads to /, which isn't unmounted"),
        ] {
            let e = led(t).unwrap_err();
            assert!(e.contains(why) && e.contains(t), "{t}: {e}");
        }
    }

    /// `main` in a process of its own, whose /proc/self/mountinfo is a file and
    /// whose PATH holds no program but a stand-in for umount.  It has its own
    /// mount namespace too: nothing it does could unmount anything outside.
    #[cfg(target_os = "linux")]
    mod the_command {
        use super::super::main;
        use super::list;
        use crate::testutil::{TempDir, executable};
        use std::process::Command;

        const ARGS: &str = "BKO_UMOUNT_TREE_ARGS";
        const START: &str = "main starts\n";
        const SETUP: &str = r#"mount -n --bind "$LIST" /proc/$$/mountinfo && echo bound &&
            PATH=$BIN exec "$0" "$@""#;

        /// A umount that takes the last line out of the list.  First it writes
        /// how it was started to main's own stdout, so after what main has
        /// printed by then.  Its own stdout and stderr are not to be seen.
        const WORKS: &str = r#"
{ echo "($#: $1, LC_ALL=$LC_ALL)"; read -r x && echo "(stdin: $x)"; } >/proc/$PPID/fd/1
echo out; echo err >&2
left= last=
while IFS= read -r line; do left=$left$last last="$line
"; done <"$LIST"
printf %s "$left" >"$LIST"
"#;

        /// The process that `check` starts; in any other it does nothing.
        #[test]
        fn child() {
            if let Ok(args) = std::env::var(ARGS) {
                let args: Vec<String> = args.lines().map(Into::into).collect();
                print!("{START}");
                std::process::exit(main(&args).into());
            }
        }

        /// Checks the exit status, stdout and stderr of `main` with ARGS, where
        /// MOUNTINFO is the list and UMOUNT the script that is umount (none:
        /// there is no such program).
        #[track_caller]
        fn check(args: &[&str], mountinfo: &str, umount: Option<&str>, want: (i32, &str, &str)) {
            // autorewritten
            let dir = TempDir::new("umount-tree");
            let (list, bin) = (dir.path().join("list"), dir.path().join("bin"));
            std::fs::write(&list, mountinfo).unwrap();
            std::fs::create_dir(&bin).unwrap();
            if let Some(script) = umount {
                std::fs::write(bin.join("umount"), format!("#!/bin/sh\n{script}")).unwrap();
                executable(bin.join("umount"));
            }
            let ran = Command::new("unshare")
                .args(["-rm", "sh", "-c", SETUP])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "load::umounttree::tests::the_command::child"])
                .arg("--nocapture")
                .env("LIST", &list)
                .env("BIN", &bin)
                .env(ARGS, args.join("\n"))
                // main has a locale and a stdin that umount isn't to get.
                .env("LC_ALL", "POSIX")
                .stdin(std::fs::File::open(&list).unwrap())
                .output();
            let Some(out) = ran.ok().filter(|o| o.stdout.starts_with(b"bound\n")) else {
                crate::skip::skip("no user namespace with a mountinfo of its own (unshare -rm)");
                return;
            };
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let (_, stdout) = stdout.split_once(START).expect("main was started");
            assert_eq!((out.status.code().unwrap(), stdout, &*stderr), want);
        }

        #[test]
        fn unmounts_and_says_so_first() {
            let mounts = list(&[(22, 1, "/"), (30, 22, "/t"), (31, 30, "/t/my\\040dir")]);
            let said =
                "umount '/t/my dir'\n(1: /t/my dir, LC_ALL=C)\numount /t\n(1: /t, LC_ALL=C)\n";
            check(&["/t"], &mounts, Some(WORKS), (0, said, ""));
        }

        #[test]
        fn nothing_to_do_and_wrong_arguments() {
            let other = list(&[(22, 1, "/"), (30, 22, "/t2")]);
            let nothing = "umount-tree: nothing is mounted at or under /t/\n";
            check(&["/t/"], &other, Some(WORKS), (0, nothing, ""));
            let usage = "usage: bko-holt umount-tree TARGET\n";
            check(&[], &other, Some(WORKS), (2, "", usage));
            check(&["/t2", "/t2"], &other, Some(WORKS), (2, "", usage));
        }

        /// Mountinfo has the path without links: T said "nothing is mounted"
        /// where it was written in another way.
        #[test]
        fn a_target_written_in_another_way() {
            let dir = TempDir::new("umount-tree-at");
            let real = dir.path().canonicalize().unwrap();
            std::fs::create_dir_all(real.join("tree/a")).unwrap();
            std::fs::create_dir(real.join("other")).unwrap();
            for (to, link) in [
                ("tree", "link"),
                ("../other/../link", "other/up"),
                ("/", "top"),
            ] {
                std::os::unix::fs::symlink(to, real.join(link)).unwrap();
            }
            std::os::unix::fs::symlink(&real, real.join("abs")).unwrap();
            let real = real.to_str().unwrap();
            let line =
                |id: u32, at: &str| format!("{id} 22 0:9 / {real}/{at} rw - tmpfs tmpfs rw\n");
            let mounts = &[line(31, "other"), line(30, "tree/a")].concat();
            let said = format!("umount {real}/tree/a\n(1: {real}/tree/a, LC_ALL=C)\n");
            for t in [
                "/tree",
                "//tree/",
                "/./tree/.",
                "/other/../tree",
                "/link",
                "/link/",
                "/other/up",
                "/abs/link/a",
                "/tree/a/..",
            ] {
                check(
                    &[&format!("{real}{t}")],
                    mounts,
                    Some(WORKS),
                    (0, &said, ""),
                );
            }
            // What isn't there has nothing on it.
            for t in ["/gone", "/gone/x", "/link/gone"] {
                let t = format!("{real}{t}");
                let nothing = format!("umount-tree: nothing is mounted at or under {t}\n");
                check(&[&t], mounts, Some(WORKS), (0, &nothing, ""));
            }
            // Where it leads can't be told, or it's all there is.
            let gone = format!("{real}/gone/../tree");
            let why = format!(
                "bko-holt umount-tree: where {gone} leads isn't known: {real}/gone: No such file or directory (os error 2)\n"
            );
            check(&[&gone], mounts, Some(WORKS), (1, "", &why));
            let top = format!("{real}/top");
            let why = format!("bko-holt umount-tree: {top} leads to /, which isn't unmounted\n");
            check(&[&top], mounts, Some(WORKS), (1, "", &why));
        }

        #[test]
        fn what_it_says_when_it_fails() {
            // autorewritten
            let mounts = list(&[(30, 22, "/t"), (31, 30, "/t/a\\040b")]);
            let fails = |umount: Option<&str>, why: &str| {
                let stderr = format!("bko-holt umount-tree: {why}\n");
                check(&["/t"], &mounts, umount, (1, "umount '/t/a b'\n", &stderr));
            };
            let busy = "umount /t/a b failed (exit status: 32): b\u{fffd}sy";
            fails(Some("printf ' b\\377sy\\n\\n' >&2; exit 32"), busy);
            let silent = "umount /t/a b failed (exit status: 1)";
            fails(Some("echo out; echo >&2; exit 1"), silent);
            let killed = "umount /t/a b failed (signal: 9 (SIGKILL))";
            fails(Some("kill -9 $$"), killed);
            fails(None, "umount: No such file or directory (os error 2)");
        }

        #[test]
        fn a_list_of_16_mib_is_the_longest() {
            let mut list = "-".repeat(16 << 20);
            let nothing = "umount-tree: nothing is mounted at or under /t\n";
            check(&["/t"], &list, None, (0, nothing, ""));
            list.push('-');
            let stderr = "bko-holt umount-tree: /proc/self/mountinfo: \
                          /proc/self/mountinfo exceeds 16777216 byte limit\n";
            check(&["/t"], &list, None, (1, "", stderr));
        }
    }
}
