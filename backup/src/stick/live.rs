//! The machine's `Media`, as root in the tool's own mount namespace:
//! - `/sys`, `/dev` and `/proc` as bko-holt reads them (a partition is read
//!   as a device), and statvfs for the free space;
//! - `mount` and `umount`, at the tool's own folders only: `ISO_DIR` for
//!   partition 1's ISO 9660, `CONFIG_DIR` for the config partition;
//! - `fsck.vfat` and `mkfs.vfat` (dosfstools);
//! - the terminal, for `stick repair`'s YES.

use super::{Media, SMALL_MAX};
use bko_holt::sys::Sys;
use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

// A unit test never starts a real tool or makes a real folder.
#[cfg(not(test))]
use crate::{
    state::ensure_dir,
    tool::{system, which},
};
#[cfg(test)]
use tests::fake::{ensure_dir, system, which};

/// Where partition 1's ISO 9660 is mounted to read the marker.
pub const ISO_DIR: &str = "/run/bko-backup/stick-iso";
/// Where the config partition is mounted.
pub const CONFIG_DIR: &str = "/run/bko-backup/stick";
/// The marker's path on the ISO 9660.
pub const MARKER: &str = ".disk/backotter.json";

/// bko-holt's options to write the config partition (holt/src/stick/boot.rs).
pub const RW_OPTIONS: &str = "flush,nosuid,nodev,noexec";
/// The options to read it, and for the ISO 9660.
pub const RO_OPTIONS: &str = "ro,nosuid,nodev,noexec";

/// The longest a `mount` or `umount` may take.
const MOUNT_TIME: Duration = Duration::from_secs(60);
/// The longest an `fsck.vfat` or `mkfs.vfat` may take.
const FSCK_TIME: Duration = Duration::from_secs(600);

pub struct Live {
    sys: Sys,
    /// Where the config partition is mounted, while it is.
    mounted: Option<PathBuf>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            sys: Sys::host(),
            mounted: None,
        }
    }
}

/// Whether DEV may be given to a tool: `/dev/` and a kernel name, no more.
fn dev_ok(dev: &str) -> Result<(), String> {
    let in_name = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    match dev.strip_prefix("/dev/") {
        Some(name) if !name.is_empty() && name.bytes().all(in_name) => Ok(()),
        _ => Err(format!("{dev:?} isn't a device's path")),
    }
}

/// DEV mounted at AT, a folder of the tool's own (made when missing).
fn mount(dev: &str, fstype: &str, opts: &str, at: &str) -> Result<(), String> {
    // autorewritten
    dev_ok(dev)?;
    ensure_dir(Path::new(at))?;
    let args = ["-t", fstype, "-o", opts, "--", dev, at];
    let o = system("mount", &args, MOUNT_TIME)?;
    if o.ok() {
        Ok(())
    } else {
        Err(o.why(&crate::tool::shown("mount", &args)))
    }
}

/// The mount at AT taken away. When `umount` ran and failed, the mount is
/// detached lazily, and the error still given.
fn umount(at: &str) -> Result<(), String> {
    // autorewritten
    let args = ["--", at];
    let o = system("umount", &args, MOUNT_TIME)?;
    if o.ok() {
        return Ok(());
    }
    // Detached, so that the folder is free for the next: the mount is in
    // the tool's namespace and goes with it.
    let _ = system("umount", &["-l", "--", at], MOUNT_TIME);
    Err(o.why(&crate::tool::shown("umount", &args)))
}

/// The first of NAMES installed.
fn first_of(names: &[&'static str]) -> Result<&'static str, String> {
    names
        .iter()
        .copied()
        .find(|name| which(name).is_some())
        .ok_or_else(|| format!("{} isn't installed (dosfstools)", names.join(" or ")))
}

/// The marker on the ISO 9660 mounted at ISO; None when it can't be looked
/// at, whatever the error: as a rule there is no such file.
fn read_marker(iso: &Path) -> Result<Option<String>, String> {
    // autorewritten
    let path = iso.join(MARKER);
    let Ok(md) = std::fs::metadata(&path) else {
        return Ok(None);
    };
    if md.len() > SMALL_MAX {
        return Err(format!("/{MARKER} is {} bytes", md.len()));
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("/{MARKER}: {e}"))
}

/// A device number as sysfs writes it (`M:N`), from Linux's `dev_t`: the
/// low 12 bits of M from bit 8 on, the low 8 of N from bit 0 on, and the
/// rest of each higher up.
fn devno_text(d: u64) -> String {
    let major = ((d >> 8) & 0xfff) | ((d >> 32) & !0xfff);
    let minor = (d & 0xff) | ((d >> 12) & !0xff);
    format!("{major}:{minor}")
}

/// Whether MD is a block device's, with the number DEVNO (`M:N`).
fn same_device(md: &std::fs::Metadata, devno: &str) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    if !md.file_type().is_block_device() {
        return Err("isn't a block device".into());
    }
    let now = devno_text(md.rdev());
    if now == devno {
        Ok(())
    } else {
        Err(format!("is now the device {now}, not {devno}"))
    }
}

/// Whether nothing else has DEV: opened exclusively and closed again.
fn open_alone(dev: &str) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt as _;
    // Linux's O_EXCL on a block device: fails (EBUSY) while a mount or
    // a holder has it, whichever namespace mounted it.
    const O_EXCL: i32 = 0o200;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_EXCL)
        .open(dev);
    match opened {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::ResourceBusy => Err(
            "is in use: mounted or held, maybe by the desktop or another program's namespace"
                .into(),
        ),
        Err(e) => Err(format!("can't be opened: {e}")),
    }
}

/// Writes PROMPT to OUT: whether the line then read from INPUT is `YES`.
fn ask_yes(prompt: &str, input: &mut impl BufRead, out: &mut impl Write) -> bool {
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut line = String::new();
    input.read_line(&mut line).is_ok() && line.trim_end() == "YES"
}

impl Media for Live {
    fn sys(&self) -> &Sys {
        &self.sys
    }

    fn marker(&mut self, dev: &str) -> Result<Option<String>, String> {
        mount(dev, "iso9660", RO_OPTIONS, ISO_DIR)?;
        let read = read_marker(Path::new(ISO_DIR));
        // Taken away whatever the read gave. When both fail, the read's error
        // is the one to tell.
        let off = umount(ISO_DIR);
        let text = read?;
        off?;
        Ok(text)
    }

    fn mount(&mut self, dev: &str, rw: bool) -> Result<PathBuf, String> {
        // autorewritten
        if let Some(at) = &self.mounted {
            return Err(format!("{} is mounted already", at.display()));
        }
        let opts = if rw { RW_OPTIONS } else { RO_OPTIONS };
        mount(dev, "vfat", opts, CONFIG_DIR)?;
        let at = PathBuf::from(CONFIG_DIR);
        self.mounted = Some(at.clone());
        Ok(at)
    }

    fn unmount(&mut self) -> Result<(), String> {
        // Forgotten whatever `umount` gives, so tried once only. One that ran
        // and failed has detached it; one that couldn't be started has not.
        match self.mounted.take() {
            Some(_) => umount(CONFIG_DIR),
            None => Ok(()),
        }
    }

    fn free(&self, at: &Path) -> Option<u64> {
        let (_total, _free, avail) = self.sys.statvfs(&at.to_string_lossy())?;
        Some(avail)
    }

    fn resolve(&self, dev: &str) -> String {
        match std::fs::canonicalize(dev) {
            Ok(path) => path.display().to_string(),
            Err(_) => dev.to_string(),
        }
    }

    fn fsck(&mut self, dev: &str, fix: bool) -> Result<i32, String> {
        // autorewritten
        dev_ok(dev)?;
        let exe = first_of(&["fsck.vfat", "fsck.fat", "dosfsck"])?;
        let how = if fix { "-a" } else { "-n" };
        let o = system(exe, &[how, dev], FSCK_TIME)?;
        match o.end {
            crate::rustic::exec::End::Exit(status) => Ok(status),
            _ => Err(o.why(&format!("{exe} {dev}"))),
        }
    }

    fn mkfs(&mut self, dev: &str, label: &str, serial: &str) -> Result<(), String> {
        // autorewritten
        dev_ok(dev)?;
        let exe = first_of(&["mkfs.vfat", "mkfs.fat", "mkdosfs"])?;
        let args = ["-F", "16", "-n", label, "-i", serial, dev];
        let o = system(exe, &args, FSCK_TIME)?;
        if o.ok() {
            Ok(())
        } else {
            Err(o.why(&crate::tool::shown(exe, &args)))
        }
    }

    fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String> {
        dev_ok(dev)?;
        let md = std::fs::metadata(dev).map_err(|e| format!("can't be looked at: {e}"))?;
        same_device(&md, devno)?;
        open_alone(dev)
    }

    fn confirm(&mut self, prompt: &str) -> bool {
        if !std::io::stdin().is_terminal() {
            return false;
        }
        // Ctrl-C at it ends the program, as at setup's prompts (nothing is
        // written while it waits).
        let _at = crate::setup::ask::at_prompt();
        ask_yes(prompt, &mut std::io::stdin().lock(), &mut std::io::stderr())
    }

    fn new_uuid(&mut self) -> Result<String, String> {
        crate::installid::InstallId::new_random().map(|id| id.to_string())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.unmount();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rustic::exec::End;
    use bko_holt::testutil::TempDir;
    use fake::{ANSWERS, Answer, CALLS};

    /// Stand-ins: each call is written down, nothing is run or made.
    pub(super) mod fake {
        use super::*;
        use crate::tool::Out;
        use std::{cell::RefCell, collections::VecDeque};

        /// A tool's end and standard error, or why it didn't start.
        pub(crate) type Answer = Result<(End, &'static str), &'static str>;

        thread_local! {
            /// The calls in order: `ensure_dir /x`, `which mkfs.vfat`,
            /// `60s umount|--|/x`.
            pub(crate) static CALLS: RefCell<Vec<String>> = RefCell::default();
            /// One for each call to come, then `OK`: an `Err` fails an
            /// `ensure_dir`, and is a tool that `which` doesn't find.
            pub(crate) static ANSWERS: RefCell<VecDeque<Answer>> = RefCell::default();
        }

        fn answer(call: String) -> Answer {
            CALLS.with_borrow_mut(|calls| calls.push(call));
            ANSWERS.with_borrow_mut(VecDeque::pop_front).unwrap_or(OK)
        }

        pub(crate) fn ensure_dir(dir: &Path) -> Result<(), String> {
            answer(format!("ensure_dir {}", dir.display()))?;
            Ok(())
        }

        pub(crate) fn system(name: &str, args: &[&str], timeout: Duration) -> Result<Out, String> {
            let (end, stderr) = answer(format!("{timeout:?} {name}|{}", args.join("|")))?;
            Ok(Out {
                end,
                stdout: String::new(),
                stderr: stderr.into(),
            })
        }

        pub(crate) fn which(name: &str) -> Option<PathBuf> {
            answer(format!("which {name}")).ok().map(|_| name.into())
        }
    }

    const OK: Answer = Ok((End::Exit(0), "a warning"));
    const BUSY: Answer = Ok((End::Exit(32), "busy"));
    const NONE: Answer = Err("none");

    const DEV: &str = "/dev/sdz3";
    const NO_DEV: &str = "/dev/../sdz3";
    const NOT_A_PATH: &str = r#""/dev/../sdz3" isn't a device's path"#;

    /// ACT on a new `Live` gives WANT, and it and the drop after it make
    /// CALLS, when these get ANSWERS.
    #[track_caller]
    fn check<T: PartialEq + std::fmt::Debug>(
        answers: &[Answer],
        act: impl FnOnce(&mut Live) -> Result<T, String>,
        want: Result<T, &str>,
        calls: &[&str],
    ) {
        // autorewritten
        ANSWERS.set(answers.to_vec().into());
        let gave = act(&mut Live::default());
        let called = CALLS.take();
        let want = want.map_err(String::from);
        assert_eq!(gave, want, "what it gave, answered {answers:?}");
        assert_eq!(called, calls, "what it called, answered {answers:?}");
    }

    #[test]
    fn device_paths() {
        for ok in "sdc3 nvme1n1p3 mmcblk0p3 loop7p3 dm-0 A_z".split(' ') {
            assert_eq!(dev_ok(&format!("/dev/{ok}")), Ok(()), "{ok}");
        }
        let others = "|sdc3|/dev/|/dev//sdc|/dev/../sda|/dev/sd c|/dev/sdc\n|/dev/sd.c|/dev/\u{e9}|/DEV/sdc|-o/dev/sdc";
        for no in others.split('|') {
            assert_eq!(dev_ok(no), Err(format!("{no:?} isn't a device's path")));
        }
    }

    #[test]
    fn device_numbers() {
        assert_eq!(devno_text(0x0823), "8:35");
        assert_eq!(devno_text(0x1_fff1_0301), "259:2096897", "both parts of N");
        assert!(devno_text(1 << 44).starts_with("4096:"), "both parts of M");
    }

    #[test]
    fn the_config_partition_mounted_and_taken_away() {
        // autorewritten
        let make = "ensure_dir /run/bko-backup/stick";
        let write =
            "60s mount|-t|vfat|-o|flush,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick";
        let read = "60s mount|-t|vfat|-o|ro,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick";
        let off = "60s umount|--|/run/bko-backup/stick";
        let detach = "60s umount|-l|--|/run/bko-backup/stick";
        let at = Ok(PathBuf::from("/run/bko-backup/stick"));
        check(&[], |l| l.mount(DEV, false), at, &[make, read, off]);
        let mount = |live: &mut Live| live.mount(DEV, true);
        let twice = |l: &mut Live| mount(l).and_then(|_| mount(l));
        let why = "/run/bko-backup/stick is mounted already";
        check(&[], twice, Err(why), &[make, write, off]);

        let why = "`mount -t vfat -o flush,nosuid,nodev,noexec -- /dev/sdz3 /run/bko-backup/stick` exited 32: busy";
        check(&[OK, BUSY], mount, Err(why), &[make, write]);
        check(&[NONE], mount, Err("none"), &[make]);
        check(&[], |l| l.mount(NO_DEV, true), Err(NOT_A_PATH), &[]);

        // Tried once, failed or not: the drop finds nothing mounted.
        let unmount = |l: &mut Live| mount(l).and_then(|_| l.unmount());
        check(&[], Live::unmount, Ok(()), &[]);
        check(&[], unmount, Ok(()), &[make, write, off]);
        check(&[OK, OK, NONE], unmount, Err("none"), &[make, write, off]);
        let why = "`umount -- /run/bko-backup/stick` exited 32: busy";
        let all = [make, write, off, detach];
        check(&[OK, OK, BUSY], unmount, Err(why), &all);
        check(&[OK, OK, BUSY, NONE], unmount, Err(why), &all);
    }

    /// What `marker` calls when no call fails.
    const ISO: [&str; 3] = [
        "ensure_dir /run/bko-backup/stick-iso",
        "60s mount|-t|iso9660|-o|ro,nosuid,nodev,noexec|--|/dev/sdz3|/run/bko-backup/stick-iso",
        "60s umount|--|/run/bko-backup/stick-iso",
    ];

    /// Nothing is mounted over the fakes, so there is no marker to read.
    #[test]
    fn the_iso_mounted_only_to_read_the_marker() {
        let marker = |live: &mut Live| live.marker(DEV);
        check(&[], marker, Ok(None), &ISO);
        check(&[OK, OK, NONE], marker, Err("none"), &ISO);
        // The mount fails: no umount.
        check(&[OK, NONE], marker, Err("none"), &ISO[..2]);
    }

    #[test]
    fn fsck_gives_the_exit_status() {
        // autorewritten
        let fsck = |live: &mut Live| live.fsck(DEV, true);
        let [vfat, fat, dos] = ["which fsck.vfat", "which fsck.fat", "which dosfsck"];
        let fix = [vfat, "600s fsck.vfat|-a|/dev/sdz3"];
        check(&[OK, BUSY], fsck, Ok(32), &fix);
        check(&[OK, NONE], fsck, Err("none"), &fix);
        let look = [vfat, "600s fsck.vfat|-n|/dev/sdz3"];
        check(&[], |l| l.fsck(DEV, false), Ok(0), &look);
        check(&[], |l| l.fsck(NO_DEV, true), Err(NOT_A_PATH), &[]);

        let why = "fsck.vfat or fsck.fat or dosfsck isn't installed (dosfstools)";
        check(&[NONE; 3], fsck, Err(why), &[vfat, fat, dos]);
        let killed = Ok((End::Signal(9), "oops"));
        let why = "`fsck.vfat /dev/sdz3` was killed by signal 9: oops";
        check(&[OK, killed], fsck, Err(why), &fix);
    }

    #[test]
    fn mkfs_with_the_first_tool_there() {
        // autorewritten
        let mkfs = |live: &mut Live| live.mkfs(DEV, "BKO CONF", "1234abcd");
        let [vfat, fat, dos] = ["which mkfs.vfat", "which mkfs.fat", "which mkdosfs"];
        let run = "600s mkfs.fat|-F|16|-n|BKO CONF|-i|1234abcd|/dev/sdz3";
        check(&[NONE], mkfs, Ok(()), &[vfat, fat, run]);
        check(&[NONE, OK, NONE], mkfs, Err("none"), &[vfat, fat, run]);
        let why = "`mkfs.fat -F 16 -n BKO CONF -i 1234abcd /dev/sdz3` exited 32: busy";
        check(&[NONE, OK, BUSY], mkfs, Err(why), &[vfat, fat, run]);
        let why = "mkfs.vfat or mkfs.fat or mkdosfs isn't installed (dosfstools)";
        check(&[NONE; 3], mkfs, Err(why), &[vfat, fat, dos]);
        check(&[], |l| l.mkfs(NO_DEV, "", ""), Err(NOT_A_PATH), &[]);
    }

    #[test]
    fn a_marker_is_a_small_text() {
        // autorewritten
        let iso = TempDir::new("bko-backup-live");
        assert_eq!(read_marker(iso.path()), Ok(None), "no file");
        std::fs::create_dir(iso.path().join(".disk")).unwrap();
        let read = |bytes: &[u8]| {
            std::fs::write(iso.path().join(".disk/backotter.json"), bytes).unwrap();
            read_marker(iso.path())
        };
        assert_eq!(read(b" {}\n"), Ok(Some(" {}\n".into())));
        let most = " ".repeat(65536);
        assert!(read(most.as_bytes()) == Ok(Some(most)), "65536 bytes");
        let why = "/.disk/backotter.json is 65537 bytes";
        assert_eq!(read(" ".repeat(65537).as_bytes()), Err(why.into()));
        let why = read(b"\xff").unwrap_err();
        assert!(why.starts_with("/.disk/backotter.json: "), "{why}");
    }

    #[test]
    fn only_a_block_device_is_claimed() {
        // autorewritten
        check(&[], |l| l.claim(NO_DEV, "1:3"), Err(NOT_A_PATH), &[]);
        // /dev/null has this number, as a character device.
        let why = Err("isn't a block device");
        check(&[], |l| l.claim("/dev/null", "1:3"), why, &[]);
        let why = Live::default().claim("/dev/bko-none", "1:3").unwrap_err();
        assert!(why.starts_with("can't be looked at: "), "{why}");
        let why = open_alone("/none/such").unwrap_err();
        assert!(why.starts_with("can't be opened: "), "{why}");
        // A folder opens to be read, not to be written or made.
        assert_eq!(open_alone("/"), Ok(()));
    }

    #[test]
    fn only_yes_is_yes() {
        let said = |mut typed: &[u8]| ask_yes("Sure? ", &mut typed, &mut Vec::new());
        for yes in [&b"YES\n"[..], b"YES \r\n", b"YES", b"YES\nno\n"] {
            assert!(said(yes), "{:?}", yes.escape_ascii().to_string());
        }
        for no in [&b"yes\n"[..], b"YES!", b" YES", b"\nYES\n", b"YES\xff\n"] {
            assert!(!said(no), "{:?}", no.escape_ascii().to_string());
        }
    }

    /// The prompt itself comes back as the line typed, but only when all of
    /// it is out before the line is read.
    #[test]
    fn the_prompt_is_out_before_the_answer_is_read() {
        let (out, back) = std::os::unix::net::UnixStream::pair().unwrap();
        // Nothing there yet is an error, not a wait.
        back.set_nonblocking(true).unwrap();
        let mut out = std::io::BufWriter::new(out);
        let yes = ask_yes("YES\n", &mut std::io::BufReader::new(back), &mut out);
        assert!(yes, "read before the prompt was out");
    }

    #[test]
    fn small_answers() {
        // autorewritten
        let mut live = Live::default();
        assert_eq!(live.resolve("/proc/self/root/usr"), "/usr", "a link");
        assert_eq!(live.resolve("/none/../usr"), "/none/../usr", "as given");
        // Others write there: asked until two answers agree.
        let avail = || live.sys().statvfs("/usr").unwrap().2;
        let agree = (0..1000).any(|_| live.free(Path::new("/usr")) == Some(avail()));
        assert!(agree, "not the bytes available");
        assert_eq!(live.free(Path::new("/none")), None);
        let [a, b] = [live.new_uuid().unwrap(), live.new_uuid().unwrap()];
        assert!(crate::installid::is_uuid(&a) && a != b, "{a} {b}");
        assert_eq!(a, a.to_lowercase());
    }

    /// A marker's file under `/run`, and `confirm` with no terminal: this
    /// test runs itself again, as `/live-test`, in a box with an empty root,
    /// no devices and nothing of the machine's but its programs.
    #[test]
    fn in_a_box() {
        // autorewritten
        if std::env::args().next().as_deref() == Some("/live-test") {
            return boxed();
        }
        let test = std::env::current_exe().unwrap();
        let bwrap = |run: &str| {
            let options = "--unshare-all --dir /run/bko-backup/stick-iso/.disk --ro-bind /usr /usr \
                --ro-bind-try /lib /lib --ro-bind-try /lib64 /lib64 --ro-bind";
            let mut bwrap = std::process::Command::new("bwrap");
            bwrap.args(options.split(' ')).arg(&test).arg("/live-test");
            bwrap.args(run.split(' ')).output()
        };
        let empty = bwrap("/usr/bin/true");
        if !empty.as_ref().is_ok_and(|o| o.status.success()) {
            return eprintln!("no box here, so not tested in one: {empty:?}");
        }
        let said = format!("{:?}", bwrap("/live-test stick::live::tests::in_a_box"));
        assert!(said.contains(" 1 passed"), "failed, or no test: {said}");
        assert!(!said.contains("Sure?"), "asked without a terminal: {said}");
    }

    /// `in_a_box`'s part in the box: an ordinary file is the marker.
    fn boxed() {
        // autorewritten
        assert!(!Live::default().confirm("Sure? "), "yes without a terminal");
        let marker = |live: &mut Live| live.marker(DEV);
        let file = "/run/bko-backup/stick-iso/.disk/backotter.json";
        std::fs::write(file, "{}").unwrap();
        check(&[], marker, Ok(Some("{}".into())), &ISO);
        // The read's error is said, not the umount's.
        std::fs::write(file, " ".repeat(65537)).unwrap();
        let why = "/.disk/backotter.json is 65537 bytes";
        check(&[OK, OK, NONE], marker, Err(why), &ISO);
    }
}
