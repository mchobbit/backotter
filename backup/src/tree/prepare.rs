//! Before the dump (docs/design/bko-backup.md, Run step 4; bs1-backup's
//! preflight): the ESPs a system mounts on demand are mounted, so the dump
//! and the tree have them.
//!
//! - Automounts: `/boot`, `/efi`, `/boot/efi`, and fstab's entries with
//!   `x-systemd.automount` of a local disk file system.  Never a network
//!   one, nor `_netdev`: the tree leaves those out anyway, and their server
//!   could hang the walk.  They are walked into *before* the tool's
//!   namespace is entered: an automount's daemon mounts in the system's
//!   namespace, and a private one made before that never sees the mount (a
//!   walk from inside it waits, then finds nothing).  The copy the namespace
//!   takes keeps the mount even when the system's expires.  Each walk is a
//!   child (`ls`), stopped after `AUTOMOUNT_TIMEOUT`: a device that never
//!   comes doesn't hold the run.
//! - Solus's ESP (docs/design/solus.md): out of fstab, mounted at `/boot`
//!   only while clr-boot-manager works.  `clr-boot-manager mount-boot`, the
//!   user's own step, is run *in* the namespace, so the system never sees
//!   the mount and nothing has to undo it; then the mount is made read-only
//!   (`read_only_boot` says when).

use crate::exit::{Exit, Stop};
use crate::tool::shown;
use bko_holt::mounts::{FstabEntry, Mount, parse_mountinfo};
use std::path::Path;
use std::time::Duration;

// This file's tests never look at the machine or run a real tool.
#[cfg(not(test))]
use super::facts::fstab;
#[cfg(not(test))]
use crate::{
    ns::read_lossy,
    tool::{system, which},
};
#[cfg(test)]
use tests::fake::{fstab, read_lossy, system, which};

/// The automount points always walked into.
pub const AUTOMOUNTS: &[&str] = &["/boot", "/efi", "/boot/efi"];

/// The file system types of fstab's other automounts that are walked into:
/// local disk ones.
pub const LOCAL_TYPES: &[&str] = &[
    "vfat", "msdos", "exfat", "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "jfs",
];

/// How long one walk into an automount may take.
pub const AUTOMOUNT_TIMEOUT: Duration = Duration::from_secs(120);

/// The mounts this thread sees now; none when they can't be read.
fn table() -> Vec<Mount> {
    let text = read_lossy("/proc/thread-self/mountinfo").unwrap_or_default();
    parse_mountinfo(&text)
}

/// The last mount at AT in TABLE; None when that is an autofs (an automount
/// that waits), or when there is none.
fn mounted<'a>(table: &'a [Mount], at: &str) -> Option<&'a Mount> {
    let last = table.iter().rfind(|m| m.target == at)?;
    (last.fstype != "autofs").then_some(last)
}

/// Runs the system's tool NAME with ARGS, for LIMIT at most; an error when
/// it can't be started, or ends other than with exit 0.
fn run(name: &str, args: &[&str], limit: Duration) -> Result<(), String> {
    let out = system(name, args, limit)?;
    if out.ok() {
        Ok(())
    } else {
        Err(out.why(&shown(name, args)))
    }
}

/// The automount points: `AUTOMOUNTS`, then those of fstab's automounts of
/// local disks, each once, and only where TABLE has an autofs (what it
/// mounted may be there too).
pub fn automount_points(table: &[Mount], fstab: &[FstabEntry]) -> Vec<String> {
    // autorewritten
    let known = AUTOMOUNTS.iter().copied();
    let of_fstab = fstab.iter().filter(|e| is_local_automount(e));
    let mut points: Vec<String> = Vec::new();
    for at in known.chain(of_fstab.map(|e| e.file.as_str())) {
        let is_automount = table.iter().any(|m| m.target == at && m.fstype == "autofs");
        if is_automount && !points.iter().any(|p| p == at) {
            points.push(at.to_string());
        }
    }
    points
}

/// Whether fstab's ENTRY is an `x-systemd.automount` of one of `LOCAL_TYPES`,
/// at a path (not `none`), and not `_netdev`.
fn is_local_automount(entry: &FstabEntry) -> bool {
    let has = |option: &str| entry.options.split(',').any(|o| o == option);
    entry.file.starts_with('/')
        && LOCAL_TYPES.contains(&entry.vfstype.as_str())
        && has("x-systemd.automount")
        && !has("_netdev")
}

/// Walks into each automount point, so its file system is mounted when
/// the namespace is entered; says each, and each that stayed empty.  Call
/// it before `ns::enter`: the threads it starts (a child's output read) are
/// gone when it returns.
pub fn walk_automounts(say: &mut dyn FnMut(&str)) {
    // autorewritten
    let entries = fstab(Path::new("/etc/fstab")).unwrap_or_else(|e| {
        say(&e);
        Vec::new()
    });
    for at in automount_points(&table(), &entries) {
        // Opening the directory crosses the automount; a child does it, so
        // that one that never answers can be stopped.
        let args = ["-a", "--", &format!("{at}/")];
        if let Err(why) = run("ls", &args, AUTOMOUNT_TIMEOUT) {
            say(&format!("{at}: {why}"));
        }
        // Whatever ls said, the mount table tells.
        say(&match mounted(&table(), &at) {
            Some(m) => format!("{at}: an automount, mounted ({} {})", m.fstype, m.source),
            None => format!("{at}: an automount that mounted nothing when walked into"),
        });
    }
}

/// Solus's ESP at `/boot`, by `clr-boot-manager mount-boot`, in this
/// process's namespace (call `ns::enter` first): what was mounted, or
/// None where there is no clr-boot-manager or `/boot` is mounted already.
///
/// # Errors
///
/// mount-boot failed, or mounted nothing at `/boot` (exit 1).
pub fn solus_esp(say: &mut dyn FnMut(&str)) -> Result<Option<String>, Stop> {
    // autorewritten
    if which("clr-boot-manager").is_none() || mounted(&table(), "/boot").is_some() {
        return Ok(None);
    }
    let failed = |why: &str| Stop::new(Exit::Failed, "solus_esp", format!("Solus's ESP: {why}"));
    let limit = Duration::from_secs(120);
    run("clr-boot-manager", &["mount-boot"], limit).map_err(|why| failed(&why))?;
    let esp = mounted(&table(), "/boot")
        .map(|m| format!("{} {}", m.fstype, m.source))
        .ok_or_else(|| failed("clr-boot-manager mount-boot left nothing mounted at /boot"))?;
    say(&format!(
        "Solus's ESP, out of fstab: mounted at /boot by clr-boot-manager mount-boot, in the tool's own namespace ({esp})"
    ));
    read_only_boot(say);
    Ok(Some(esp))
}

/// mount-boot mounts the ESP read-write, and a FAT mounted read-write is
/// marked dirty on disk until it is unmounted: so the mount at `/boot` is
/// made read-only (which clears the mark), when it is that file system's
/// only one here (one the system has mounted elsewhere is read-write
/// there, and stays so).  Said when the remount fails.
fn read_only_boot(say: &mut dyn FnMut(&str)) {
    // autorewritten
    let table = table();
    // Not `mounted`: whatever is last at /boot now, an autofs too.
    let Some(boot) = table.iter().rfind(|m| m.target == "/boot") else {
        return;
    };
    let read_only = boot.options.split(',').any(|o| o == "ro");
    let mounts = table.iter().filter(|m| m.devno == boot.devno).count();
    if read_only || mounts > 1 {
        return;
    }
    let args = ["-o", "remount,ro", "--", "/boot"];
    if let Err(why) = run("mount", &args, Duration::from_secs(60)) {
        say(&format!("Solus's ESP stays read-write for the run: {why}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::exec::End;
    use bko_holt::mounts::{parse_fstab, parse_mountinfo};
    use fake::{ANSWERS, Answer, LOG};

    /// Stand-ins: each call is written down and answered from `ANSWERS`;
    /// nothing is read or run.  Outside `check` the real function is called:
    /// run/live.rs's tests run this file's code in a box of their own.
    pub(super) mod fake {
        use super::*;
        use crate::tool::{self, Out};
        use bko_holt::mounts::FstabEntry;
        use std::{cell::RefCell, collections::VecDeque, io, path::PathBuf};

        /// A tool's end and standard error, or `DONE` and a file's text; or
        /// why there is none.
        pub(crate) type Answer = Result<(End, &'static str), &'static str>;

        thread_local! {
            /// The calls and what is said, in order: `which mount`,
            /// `60s mount|--|/x`, `say: TEXT`.
            pub(crate) static LOG: RefCell<Vec<String>> = RefCell::default();
            /// One for each call to come; None outside `check`.
            pub(crate) static ANSWERS: RefCell<Option<VecDeque<Answer>>> = RefCell::default();
        }

        /// None outside `check`.
        fn answer(call: String) -> Option<Answer> {
            let mut answers = ANSWERS.take()?;
            let Some(next) = answers.pop_front() else {
                panic!("one call too many: {call}, after {:?}", LOG.take());
            };
            ANSWERS.set(Some(answers));
            LOG.with_borrow_mut(|log| log.push(call));
            Some(next)
        }

        pub(crate) fn fstab(p: &Path) -> Result<Vec<FstabEntry>, String> {
            match answer(format!("fstab {}", p.display())) {
                Some(answer) => Ok(parse_fstab(answer?.1)),
                None => crate::tree::facts::fstab(p),
            }
        }

        pub(crate) fn read_lossy(p: impl AsRef<Path>) -> io::Result<String> {
            match answer(format!("read {}", p.as_ref().display())) {
                Some(Ok((_, text))) => Ok(text.into()),
                Some(Err(why)) => Err(io::Error::other(why)),
                None => crate::ns::read_lossy(p),
            }
        }

        pub(crate) fn which(name: &str) -> Option<PathBuf> {
            match answer(format!("which {name}")) {
                Some(answer) => answer.ok().map(|_| name.into()),
                None => tool::which(name),
            }
        }

        pub(crate) fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
            // autorewritten
            let Some(answer) = answer(format!("{timeout:?} {name}|{}", args.join("|"))) else {
                return tool::system(name, args, timeout);
            };
            let (end, stderr) = answer?;
            Ok(Out {
                end,
                stdout: String::new(),
                stderr: stderr.into(),
            })
        }
    }

    const DONE: End = End::Exit(0);
    const OK: Answer = Ok((DONE, "a warning"));
    const TABLE: &str = "read /proc/thread-self/mountinfo";

    /// ACT, its calls given ANSWERS, gives WANT, and calls and says LOG.
    #[track_caller]
    fn check<T: PartialEq + std::fmt::Debug>(
        answers: &[Answer],
        act: impl FnOnce(&mut dyn FnMut(&str)) -> T,
        want: &T,
        log: &[&str],
    ) {
        // autorewritten
        ANSWERS.set(Some(answers.to_vec().into()));
        let gave = act(&mut |s| LOG.with_borrow_mut(|log| log.push(format!("say: {s}"))));
        ANSWERS.set(None);
        assert_eq!(LOG.take(), log, "answered {answers:?}");
        assert_eq!(gave, *want, "answered {answers:?}");
    }

    #[test]
    fn points() {
        // autorewritten
        // An autofs at each, and at /boot what it mounted too.
        let at = "none /z /near /old /net /nfs /a /efi /boot/efi /b /boot".split(' ');
        let t = at.map(|at| format!("30 1 0:40 / {at} rw - autofs systemd-1 rw\n"));
        let t = t.collect::<String>() + "40 30 8:1 / /boot rw - vfat /dev/sda1 rw\n";
        let f = parse_fstab(
            "a /z xfs defaults,x-systemd.automount\na /efi vfat x-systemd.automount\n\
             a /near ext4 nox-systemd.automount,x-systemd.automount=1\n\
             a /old ext4dev x-systemd.automount\n\
             a /net ext4 x-systemd.automount,_netdev\na:/ /nfs nfs4 x-systemd.automount\n\
             a none ext4 x-systemd.automount\na /a vfat x-systemd.automount,x_netdev\n\
             a /z xfs x-systemd.automount\na /b xfs x-systemd.automount\n",
        );
        let want = ["/boot", "/efi", "/boot/efi", "/z", "/a", "/b"];
        assert_eq!(automount_points(&parse_mountinfo(&t), &f), want);

        // No autofs at a place itself.
        let t = parse_mountinfo(
            "30 1 8:1 / /boot rw - ext4 /dev/sda1 rw\n\
             31 1 0:41 / /boot/efi/x rw - autofs systemd-1 rw\n",
        );
        assert_eq!(automount_points(&t, &f), [""; 0]);

        let local = "vfat msdos exfat ext2 ext3 ext4 xfs btrfs f2fs bcachefs jfs";
        assert_eq!(LOCAL_TYPES.join(" "), local);
    }

    #[test]
    fn walks() {
        // autorewritten
        let fstab = Ok((DONE, "UUID=a /data ext4 x-systemd.automount 0 2\n"));
        let waiting = Ok((
            DONE,
            "30 1 0:40 / /efi rw - autofs systemd-1 rw\n\
             31 1 0:41 / /data rw - autofs systemd-1 rw\n",
        ));
        // At /efi the file system is the last, at /data the autofs.
        let walked = Ok((
            DONE,
            "30 1 0:40 / /efi rw - autofs systemd-1 rw\n\
             31 1 8:9 / /data rw - ext4 /dev/sda9 rw\n\
             32 31 0:41 / /data rw - autofs systemd-1 rw\n\
             33 30 8:1 / /efi rw - vfat /dev/sda1 rw\n\
             34 33 8:2 / /efi/x rw - ext4 /dev/sda2 rw\n",
        ));
        let failed = Ok((End::Exit(2), "ls: no\nsuch device"));
        let log = [
            "fstab /etc/fstab",
            TABLE,
            "120s ls|-a|--|/efi/",
            TABLE,
            "say: /efi: an automount, mounted (vfat /dev/sda1)",
            "120s ls|-a|--|/data/",
            "say: /data: `ls -a -- /data/` exited 2: ls: no / such device",
            TABLE,
            "say: /data: an automount that mounted nothing when walked into",
        ];
        let answers = [fstab, waiting, OK, walked, failed, walked];
        check(&answers, walk_automounts, &(), &log);

        // Without fstab, without ls, and then without a mount table.
        let answers = [Err("fstab: denied"), waiting, Err("no ls"), Err("no table")];
        let (denied, no_ls) = ("say: fstab: denied", "say: /efi: no ls");
        let empty = "say: /efi: an automount that mounted nothing when walked into";
        let log = [log[0], denied, TABLE, log[2], no_ls, TABLE, empty];
        check(&answers, walk_automounts, &(), &log);
    }

    /// The calls of `solus_esp` up to its end.
    const CALLS: [&str; 6] = [
        "which clr-boot-manager",
        TABLE,
        "120s clr-boot-manager|mount-boot",
        TABLE,
        "say: Solus's ESP, out of fstab: mounted at /boot by clr-boot-manager mount-boot, in the tool's own namespace (vfat /dev/sda1)",
        TABLE,
    ];
    /// An automount that waits, over an older mount.
    const WAITS: Answer = Ok((
        DONE,
        "29 1 8:9 / /boot rw - ext4 /dev/sda9 rw\n\
         30 29 0:40 / /boot rw - autofs systemd-1 rw\n",
    ));
    /// Mounted read-write, though each line has a `ro`.
    const ESP: Answer = Ok((
        DONE,
        "30 1 0:40 / /boot ro - autofs systemd-1 rw\n\
         31 30 8:1 / /boot rw,errors=remount-ro - vfat /dev/sda1 ro\n\
         32 31 8:3 / /boot/x ro - vfat /dev/sda3 rw\n",
    ));

    #[test]
    fn solus_esp_not_mounted() {
        // autorewritten
        check(&[Err("")], solus_esp, &Ok(None), &CALLS[..1]);
        check(&[OK, ESP], solus_esp, &Ok(None), &CALLS[..2]);

        let fails = |answers: &[Answer], why: &str| {
            let stop = Stop::new(Exit::Failed, "solus_esp", format!("Solus's ESP: {why}"));
            check(answers, solus_esp, &Err(stop), &CALLS[..answers.len()]);
        };
        fails(&[OK, WAITS, Err("no start")], "no start");
        let late = Ok((End::TimedOut, "no ESP"));
        let why = "`clr-boot-manager mount-boot` took too long and was stopped: no ESP";
        fails(&[OK, Err("no table"), late], why);
        let why = "clr-boot-manager mount-boot left nothing mounted at /boot";
        let root = Ok((DONE, "1 0 8:9 / / rw - ext4 /dev/sda9 rw\n"));
        fails(&[OK, WAITS, OK, root], why);
    }

    #[test]
    fn solus_esp_mounted_and_made_read_only() {
        // autorewritten
        // The mount table is THEN once the ESP is mounted.
        let mounts = |then: Answer, answers: &[Answer], log: &[&str]| {
            let answers = [&[OK, WAITS, OK, ESP, then], answers].concat();
            let esp = Ok(Some("vfat /dev/sda1".to_string()));
            check(&answers, solus_esp, &esp, &[&CALLS, log].concat());
        };
        let remount = "60s mount|-o|remount,ro|--|/boot";
        mounts(ESP, &[OK], &[remount]);
        let why = "say: Solus's ESP stays read-write for the run: `mount -o remount,ro -- /boot` exited 32: busy";
        mounts(ESP, &[Ok((End::Exit(32), "busy"))], &[remount, why]);
        let why = "say: Solus's ESP stays read-write for the run: no mount";
        mounts(ESP, &[Err("no mount")], &[remount, why]);

        // Left alone: read-only already, mounted elsewhere or at /boot twice, gone.
        let read_only = "30 1 8:9 / /boot rw - ext4 /dev/sda9 rw\n\
             31 30 8:1 / /boot nosuid,ro - vfat /dev/sda1 rw\n";
        let elsewhere = "30 1 8:1 / /mnt rw - vfat /dev/disk/by-label/ESP rw\n\
             31 1 8:1 / /boot rw - vfat /dev/sda1 rw\n";
        let twice = "30 1 8:1 / /boot rw - vfat /dev/sda1 rw\n\
             31 30 8:1 / /boot rw - vfat /dev/sda1 rw\n";
        for then in [read_only, elsewhere, twice, ""] {
            mounts(Ok((DONE, then)), &[], &[]);
        }
    }
}
