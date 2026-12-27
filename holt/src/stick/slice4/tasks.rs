//! `Plan::carry_out`: every write to the stick, in the order that a stop or a
//! power cut at any moment leaves something the next run knows
//! (docs/design/freebsd-stick-backup.md, section 3).

use super::{
    ALIGN, AT, BootStick, Damage, ENTRY4, Held, KEEP, KEEP_FORMAT, MARK, MARK_FORMAT, NAME, Plan,
    Refusal, SAVED_DIR, SECTOR, START, State, T_FREEBSD, conftxt, disks_under, entry4, held,
    kernel_slice, mounts, open, read_sector0, ufs_of,
};
use crate::bytes::OffsetSource;
use crate::fatfs::Volume;
use crate::json::Obj;
use crate::load::RUN_DIR;
use crate::sys::{RoMountWords, Sys};
use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

/// How long `newfs` and `fsck_ffs` may take on a slow stick: a limit against
/// one that hangs, not a time to expect.
const LONG: Duration = Duration::from_secs(2 * 3600);
/// The other tools' limit: a stick that stalls for a minute is still alive.
const SHORT: Duration = Duration::from_secs(300);

/// newfs's `-c` and `-i`: groups of 32768 fragments (128 MiB) with 256
/// inodes each, one for 512 KiB.  They are few on purpose.  newfs prepares
/// a group's first 256 inodes, and the kernel the others as they are needed;
/// how far it got is in the group's own block, which without soft updates is
/// written late.  After a power cut `fsck_ffs` takes every inode past the
/// mark as unused: with newfs's own choice `fsck_ffs -p` gave up in 16 of 24
/// cuts, and the repair deleted files that had been synced
/// (docs/design/freebsd-stick-backup.md, "Power cuts").  With 256 there is
/// no such inode.  4 GiB have 8192, and a backup needs a few.
const GROUP: u32 = 32768;
const PER_INODE: u32 = 524_288;

/// The inodes newfs makes in a slice of BYTES, rounded down.
pub(super) fn new_inodes(bytes: u64) -> u64 {
    bytes / u64::from(PER_INODE)
}

/// How often `fsck_ffs -y` runs: it can ask to be run again.
const REPAIRS: u32 = 3;

/// Why the stick's partition 4 isn't ready.  What was written is in `why`.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub why: String,
}

/// How a command that writes went.
enum Ran {
    /// It wasn't run: the stick isn't what it was.
    Not(String),
    /// It ended with this status, and said this.
    Ended(i32, String),
    /// It ran, and gave no answer in time or was killed.
    NoAnswer,
}

/// What `fsck_ffs -p` found.
enum Checked {
    Good,
    /// It gives up, with these words: `Repair` is for that.
    GaveUp(String),
}

/// What the `BKOBACKUP` whose entry was just put back holds.
enum Inside {
    Backups,
    Nothing,
    Unread(String),
}

impl From<Refusal> for Failed {
    fn from(r: Refusal) -> Self {
        Self { why: r.why }
    }
}

fn failed<T>(why: impl Into<String>) -> Result<T, Failed> {
    Err(Failed { why: why.into() })
}

/// Every command that writes to the stick.  None names a device: `argv`
/// takes them from the stick `find` found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Write {
    /// Entry 4, SECTORS long.
    Add(u64),
    /// Entry 4 taken out again.
    Delete,
    /// Slice 4's MiB number N zeroed: a file system there before has its
    /// signatures in the first or the last one, and newfs leaves the first
    /// 64 KiB as they are.
    Zero(u64),
    Newfs,
    /// `tunefs -j disable`, then (another command) `-n disable`.
    JournalOff,
    SoftUpdatesOff,
    Fsck,
    /// The same of a file system that is marked clean.
    FsckAll,
    /// `fsck_ffs -y`: only `Repair::run` runs it.  With a sector, from the
    /// copy of the superblock there.
    Repair(Option<u64>),
    Mount,
}

impl Write {
    pub(super) fn argv(self, disk: &str) -> Vec<String> {
        let s4 = format!("/dev/{disk}s4");
        let line = match self {
            Self::Add(n) => format!("gpart add -t freebsd -a 1m -b {START} -s {n} -i 4 {disk}"),
            Self::Delete => format!("gpart delete -i 4 {disk}"),
            Self::Zero(n) => format!("dd if=/dev/zero of={s4} bs=1m count=1 oseek={n}"),
            Self::Newfs => {
                format!("newfs -O 2 -c {GROUP} -i {PER_INODE} -L {NAME} {s4}")
            }
            Self::JournalOff => format!("tunefs -j disable {s4}"),
            Self::SoftUpdatesOff => format!("tunefs -n disable {s4}"),
            Self::Fsck => format!("fsck_ffs -p {s4}"),
            Self::FsckAll => format!("fsck_ffs -f -p {s4}"),
            Self::Repair(None) => format!("fsck_ffs -y {s4}"),
            Self::Repair(Some(at)) => format!("fsck_ffs -y -b {at} {s4}"),
            Self::Mount => format!("mount -t ufs -o rw,noatime,nosuid {s4} {AT}"),
        };
        line.split(' ').map(str::to_string).collect()
    }

    fn limit(self) -> Duration {
        match self {
            Self::Newfs | Self::Fsck | Self::FsckAll | Self::Repair(_) => LONG,
            _ => SHORT,
        }
    }
}

/// The names at the top of a UFS, but newfs's and the journal's own, and a
/// marker a power cut stopped half-way (before its rename, so before any
/// other file of ours).
pub(super) fn names(top: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(top).map_err(|e| e.to_string())? {
        let n = e
            .map_err(|e| e.to_string())?
            .file_name()
            .to_string_lossy()
            .into_owned();
        if ![".snap", ".sujournal"].contains(&n.as_str()) && n != format!("{MARK}.new") {
            out.push(n);
        }
    }
    Ok(out)
}

/// The `stick_id` of the marker in the folder TOP; None without a marker.
pub(super) fn marker_of(top: &Path) -> Result<Option<String>, String> {
    let path = top.join(MARK);
    let text = match crate::bytes::read_bounded(&path, super::SMALL_MAX) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("/{MARK} can't be read: {e}")),
    };
    super::json_of(&text)
        .filter(|v| v.get_str("format") == Some(MARK_FORMAT))
        .and_then(|v| v.get_str("stick_id").map(str::to_string))
        .map(Some)
        .ok_or_else(|| format!("/{MARK} isn't a BackOtter marker"))
}

/// BYTES at DIR/NAME, whole or not at all: written beside it, synced, and
/// renamed over it, and the folder synced.
fn put(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let new = dir.join(format!("{name}.new"));
    let r = std::fs::File::create(&new)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&new, dir.join(name)))
        .and_then(|()| std::fs::File::open(dir)?.sync_all());
    r.map_err(|e| format!("{name} can't be written: {e}"))
}

/// BYTES at DIR/NAME, where NAME is missing or no good and NAME.new is the
/// good one: that goes only once NAME is on the disk.
fn put_over(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let synced = || std::fs::File::open(dir)?.sync_all();
    let r = std::fs::File::create(dir.join(name))
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| synced())
        .and_then(|()| std::fs::remove_file(dir.join(format!("{name}.new"))))
        .and_then(|()| synced());
    r.map_err(|e| format!("{name} can't be written: {e}"))
}

/// Unmounts what is at AT, trying again for a moment while it is busy.
pub(super) fn umount(sys: &Sys, at: &str) -> Result<(), String> {
    let mut said = String::new();
    for wait in [100, 400, 1500, 3000, 0] {
        let there = mounts(sys).ok_or("`mount -p` gives no answer")?;
        if !there.iter().any(|m| m.file == at) {
            return Ok(());
        }
        match sys.run_said("umount", &[at], LONG) {
            Some((0, _)) => return Ok(()),
            Some((_, e)) => said = e.trim().to_string(),
            None => said = "no answer".into(),
        }
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { wait }));
    }
    Err(format!(
        "{at} is still mounted ({said}): run `umount {at}` before the stick is taken out"
    ))
}

/// Slice 4's file system, mounted for writing at `AT`.
#[derive(Debug)]
pub struct Store {
    stick: BootStick,
    stick_id: String,
    /// Sector 0 as it is now.
    sector0: Vec<u8>,
}

impl Store {
    /// Where it is mounted.
    pub fn at(&self) -> &'static str {
        AT
    }

    pub fn stick_id(&self) -> &str {
        &self.stick_id
    }

    pub fn stick(&self) -> &BootStick {
        &self.stick
    }

    /// Unmounted, and mounted again: what is read then comes from the stick,
    /// not from memory.
    ///
    /// # Errors
    ///
    /// When it can't be unmounted, checked or mounted.
    pub fn reopen(&self, sys: &Sys) -> Result<(), Failed> {
        umount(sys, AT).or_else(failed)?;
        match self.stick.check(sys, Write::Fsck, &self.sector0)? {
            Checked::Good => self.stick.mount(sys, &self.sector0),
            Checked::GaveUp(said) => failed(format!(
                "the file system on the stick's partition 4 is damaged now ({said}).  Don't rely on what was just written.  The next run offers a repair"
            )),
        }
    }

    /// What there is room for now; None when `df` doesn't say.
    pub fn free(&self, sys: &Sys) -> Option<Free> {
        parse_df(&sys.run("df", &["-ki", AT])?)
    }

    /// Unmounted, for good.
    ///
    /// # Errors
    ///
    /// When it stays mounted.
    pub fn close(self, sys: &Sys) -> Result<(), Failed> {
        umount(sys, AT).or_else(failed)
    }
}

/// The room on slice 4.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Free {
    /// Bytes, without what UFS keeps back.
    pub bytes: u64,
    /// How many more files, whatever their size: without a free inode no
    /// file can be made, however much room is left.
    pub inodes: u64,
}

/// `df -ki`'s last line: name, size, used, free, %, inodes used, free, %,
/// and where.
fn parse_df(out: &str) -> Option<Free> {
    let w: Vec<&str> = out.lines().last()?.split_whitespace().collect();
    let [_, _, _, free, _, _, inodes, _, at] = w[..] else {
        return None;
    };
    (at == AT).then_some(())?;
    // (Below zero once the part that is kept back is used.)
    let free: i64 = free.parse().ok()?;
    Some(Free {
        bytes: u64::try_from(free).unwrap_or(0).checked_mul(1024)?,
        inodes: inodes.parse().ok()?,
    })
}

/// F with SIGINT, SIGTERM and SIGHUP held back, and slice 4 unmounted after
/// it however it went: what F gave, and the signal that came, if one did,
/// for the caller to end by (`sys::end_if_stopped`) once everything else is
/// closed.  `carry_out` and `Repair::run` stop between two steps when one
/// comes; F asks `Sys::stopped` for its own.  The commands that write don't
/// get the terminal's Ctrl-C.  A second Ctrl-C ends the program at once, and
/// slice 4 may then stay mounted: the next run says so.
///
/// # Errors
///
/// When slice 4 stays mounted: beside what F gave.
pub fn guarded<R>(sys: &Sys, f: impl FnOnce() -> R) -> (R, Option<i32>, Result<(), Failed>) {
    let held = sys.hold_signals();
    let r = f();
    let closed = umount(sys, AT).or_else(failed);
    let sig = sys.stopped();
    drop(held);
    (r, sig, closed)
}

fn gone(what: &str) -> String {
    format!("the stick changed while this ran ({what}): nothing more was written to it")
}

/// The end of what a long check said, on one line.
fn last_words(said: &str) -> String {
    let lines: Vec<&str> = said
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(4)..].join("; ")
}

/// Stops between two steps when a stop signal has come.
fn go_on(sys: &Sys) -> Result<(), Failed> {
    match sys.stopped() {
        Some(sig) => failed(format!(
            "stopped by {}: the next run goes on from here",
            crate::sys::signal_name(sig)
        )),
        None => Ok(()),
    }
}

impl BootStick {
    /// Runs W on this stick, whose sector 0 is SECTOR0 now: what it said.
    ///
    /// The messages name a device only while it is known to be the stick's:
    /// the name of one that was pulled out can be another disk's by the time
    /// the person reads it.
    fn write(&self, sys: &Sys, w: Write, sector0: &[u8]) -> Result<String, Failed> {
        self.wrote(sys, w, self.attempt(sys, w, sector0))
    }

    fn wrote(&self, sys: &Sys, w: Write, ran: Ran) -> Result<String, Failed> {
        let argv = w.argv(&self.disk.name);
        let prog = argv.first().map_or("", String::as_str);
        match ran {
            Ran::Not(why) => failed(why),
            Ran::Ended(0, said) => Ok(said),
            Ran::Ended(n, said) => match self.same_disk(sys) {
                Ok(()) => failed(format!(
                    "`{}` failed (exit status {n}): {}",
                    argv.join(" "),
                    said.trim()
                )),
                Err(gone) => failed(format!("{prog} failed (exit status {n}), and {gone}")),
            },
            Ran::NoAnswer => failed(format!(
                "{prog} gave no answer in time, or was killed: the stick may be failing, or have been pulled out"
            )),
        }
    }

    /// Before it, / must still be on this disk and this disk still the same,
    /// so that a stick that was pulled out and another disk that took its
    /// name can't get the write.
    fn attempt(&self, sys: &Sys, w: Write, sector0: &[u8]) -> Ran {
        if let Err(e) = self.still_here(sys, sector0) {
            return Ran::Not(e.why);
        }
        let argv = w.argv(&self.disk.name);
        let Some((prog, args)) = argv.split_first() else {
            return Ran::Not("no command".into());
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match sys.run_said(prog, &args, w.limit()) {
            Some((n, said)) => Ran::Ended(n, said),
            None => Ran::NoAnswer,
        }
    }

    /// `fsck_ffs -p` (W): whether it was enough.  Damage is spoken of only
    /// when it ran, on this stick, and gave up.
    fn check(&self, sys: &Sys, w: Write, sector0: &[u8]) -> Result<Checked, Failed> {
        let (n, said) = match self.attempt(sys, w, sector0) {
            Ran::Ended(0, _) => return Ok(Checked::Good),
            Ran::Ended(n, said) => (n, said),
            ran => return self.wrote(sys, w, ran).map(|_| Checked::Good),
        };
        self.still_here(sys, sector0)?;
        let said = last_words(&said);
        if said.contains("CANNOT READ") || said.contains("CANNOT WRITE") {
            return failed(format!(
                "the stick can't be read or written in full: it may be failing, and a repair could then make it worse.  Copy its backups to another disk first.  fsck_ffs said: {said}"
            ));
        }
        Ok(Checked::GaveUp(format!("exit status {n}: {said}")))
    }

    fn still_here(&self, sys: &Sys, sector0: &[u8]) -> Result<(), Failed> {
        let why = match self.same_disk(sys) {
            Err(e) => e,
            Ok(()) => match self.sector0_now(sys) {
                Ok(s) if s == sector0 => return Ok(()),
                Ok(_) => gone("its partition table isn't as it was"),
                Err(e) => gone(&e),
            },
        };
        failed(why)
    }

    /// Whether / is still on this disk, and the disk of that name still has
    /// this one's whole record (serial, model and size); else what changed.
    fn same_disk(&self, sys: &Sys) -> Result<(), String> {
        let root = mounts(sys)
            .unwrap_or_default()
            .into_iter()
            .find(|m| m.file == "/");
        if root.is_none_or(|m| m.spec != format!("/dev/{}", self.root)) {
            return Err(gone("/ isn't on it any more"));
        }
        let geom = conftxt(sys).unwrap_or_default();
        if disks_under(&geom, &self.root) != [self.disk.name.clone()] {
            return Err(gone("its root is on another disk"));
        }
        let now = crate::other::freebsd::disks(sys)
            .into_iter()
            .find(|d| d.name == self.disk.name);
        if now.as_ref() != Some(&self.disk) {
            return Err(gone("its name now belongs to another disk"));
        }
        Ok(())
    }

    fn sector0_now(&self, sys: &Sys) -> Result<Vec<u8>, String> {
        read_sector0(&open(sys, &self.disk).map_err(|r| r.why)?)
    }

    /// F on the folder of slice 3's file system, mounted for writing for it,
    /// and unmounted after it.
    fn on_config(
        &self,
        sys: &Sys,
        sector0: &[u8],
        f: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), Failed> {
        self.still_here(sys, sector0)?;
        let dev = format!("/dev/{}", self.slice(3));
        let at = format!("{RUN_DIR}/stick-config-{}", std::process::id());
        let words = RoMountWords {
            cant_make: format!("{at} can't be made"),
            mount_failed: "the stick's BACKOTTER partition can't be mounted for writing".into(),
            still_mounted: format!("{dev} is still mounted at {at}: run `umount {at}`"),
        };
        let before = sys.warnings().len();
        let r = sys.with_mount(
            "msdosfs",
            "rw,noatime,nosuid,noexec",
            &dev,
            &at,
            &words,
            |a| f(&sys.p(a)),
        );
        let said = sys.warnings().get(before..).unwrap_or_default().join("; ");
        match r {
            Some(Ok(())) if said.is_empty() => Ok(()),
            Some(Err(e)) => failed(format!("the stick's BACKOTTER partition: {e}")),
            _ => failed(said),
        }
    }

    /// PATH on slice 3 as the stick has it, read past the file system.
    fn config_now(&self, sys: &Sys, path: &str) -> Option<Vec<u8>> {
        let src = open(sys, &self.disk).ok()?;
        let part = OffsetSource {
            inner: &src,
            start: self.config.0 * SECTOR,
            len: self.config.1 * SECTOR,
        };
        super::config_file(&Volume::open(&part).ok()?, path).ok()?
    }

    /// What was there before, in RAM and on slice 3, and this stick's ID.
    /// KEEPS: older backups are about to be given the ID, which `KEEP` says
    /// until their marker has it.
    fn save(&self, sys: &Sys, id: &str, table: bool, keeps: bool) -> Result<(), Failed> {
        let known = self.json_whole && self.stick_id.as_deref() == Some(id);
        let backup = if table {
            sys.run("gpart", &["backup", &self.disk.name])
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut json = self.stick_json.clone();
        json.put("stick_id", id);
        let json = json.pretty();
        let stamp: String = crate::timestamp()
            .chars()
            .filter(|c| !matches!(c, '-' | ':'))
            .collect();
        let saved = format!("{SAVED_DIR}/{stamp}");
        let readme = readme(&self.disk.name, &stamp);
        let files: [(&str, &[u8]); 3] = [
            ("sector0", &self.sector0),
            ("table-before.txt", backup.as_bytes()),
            ("README.txt", readme.as_bytes()),
        ];
        if table {
            let ram = sys.p(&format!("{RUN_DIR}/stick-slice"));
            std::fs::create_dir_all(&ram).map_err(|e| Failed {
                why: format!("{RUN_DIR}/stick-slice: {e}"),
            })?;
            files
                .iter()
                .try_for_each(|(n, b)| put(&ram, n, b))
                .or_else(failed)?;
        }
        self.on_config(sys, &self.sector0, |at| {
            if table {
                let dir = at.join(&saved);
                std::fs::create_dir_all(&dir).map_err(|e| format!("{saved}: {e}"))?;
                files.iter().try_for_each(|(n, b)| put(&dir, n, b))?;
            }
            if keeps {
                let k = Obj::new()
                    .set("format", KEEP_FORMAT)
                    .set("schema", 1)
                    .set("stick_id", id)
                    .build()
                    .pretty();
                put(&at.join(SAVED_DIR), KEEP, k.as_bytes())?;
            }
            let dir = at.join(super::super::DIR);
            if self.json_whole && !known {
                put(&dir, "stick.json", json.as_bytes())?;
            } else if !known {
                // stick.json.new is the only good one, so `put`, which starts
                // by writing that, won't do: a cut would leave none.
                put_over(&dir, "stick.json", json.as_bytes())?;
            }
            Ok(())
        })?;
        // Read back off the device before anything rests on it.
        let has = |path: &str, want: &[u8]| self.config_now(sys, path).is_some_and(|b| b == want);
        let kept = !table || files.iter().all(|(n, b)| has(&format!("{saved}/{n}"), b));
        let known = known || has("backotter/stick.json", json.as_bytes());
        if !(kept && known) {
            return failed(
                "what was written on the stick's BACKOTTER partition doesn't read back: the stick may be failing.  Partition 4 wasn't touched",
            );
        }
        Ok(())
    }

    /// Entry 4, SECTORS long, added to the table: sector 0 as it is then.
    /// Only that entry's 16 bytes may differ; else the table is put back.
    fn add(&self, sys: &Sys, sectors: u64) -> Result<Vec<u8>, Failed> {
        // Nothing may stop this between the write and the check.
        let held = sys.hold_signals();
        let w = Write::Add(sectors);
        let ran = self.attempt(sys, w, &self.sector0);
        if let Ran::Not(why) = ran {
            return failed(why);
        }
        let done = self.wrote(sys, w, ran);
        let now = self.sector0_now(sys);
        let only_ours = |now: &[u8]| {
            now[..ENTRY4.start] == self.sector0[..ENTRY4.start]
                && now[ENTRY4.end..] == self.sector0[ENTRY4.end..]
                && entry4(now) == Some((0, T_FREEBSD, START, sectors))
        };
        let r = match (done, now) {
            (Ok(_), Ok(now)) if only_ours(&now) => {
                let seen = kernel_slice(
                    &conftxt(sys).unwrap_or_default(),
                    &self.disk.name,
                    &self.slice(4),
                );
                if seen == Some((START, sectors)) {
                    Ok(now)
                } else {
                    failed(
                        "the stick's partition 4 is in its table, but FreeBSD doesn't show it: reboot from the stick and try again",
                    )
                }
            }
            (Err(e), Ok(now)) if now == self.sector0 => failed(format!(
                "partition 4 can't be added: {}.  The stick's partition table is as it was",
                e.why
            )),
            (done, _) => {
                let why = done.err().map_or_else(
                    || {
                        "the stick's first sector isn't as it should be after partition 4 was added"
                            .into()
                    },
                    |e| e.why,
                );
                failed(format!("{why}.  {}", self.put_back(sys)))
            }
        };
        drop(held);
        if let (Ok(_), Some(sig)) = (&r, sys.stopped()) {
            return failed(format!(
                "stopped by {}, after partition 4 was added: the next run finishes it",
                crate::sys::signal_name(sig)
            ));
        }
        r
    }

    /// Takes entry 4 out again, and says how that went.  Never by a write to
    /// the disk's own device: see the top of slice4.rs.
    fn put_back(&self, sys: &Sys) -> String {
        let argv = Write::Delete.argv(&self.disk.name);
        // Not `write`: sector 0 isn't as it was, which is why this is here.
        // All else must be, or this is another stick's table.
        if let Err(gone) = self.same_disk(sys) {
            return format!(
                "It couldn't be looked at again: {gone}.  If the stick doesn't start any more, its first sector as it was is on its BACKOTTER partition, in {SAVED_DIR}/, and README.txt there says how to put it back on another computer"
            );
        }
        let args: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
        let _ = sys.run_said("gpart", &args, SHORT);
        match self.sector0_now(sys) {
            Ok(s) if s == self.sector0 && self.same_disk(sys).is_ok() => {
                "It was put back as it was".into()
            }
            _ => format!(
                "It couldn't be put back as it was.  The first sector as it was is on the stick's BACKOTTER partition, in {SAVED_DIR}/, and README.txt there says how to put it back on another computer.  Do that before you start from this stick again"
            ),
        }
    }

    /// A new, empty file system in slice 4 (SECTORS long), soft updates off.
    fn format(&self, sys: &Sys, sectors: u64, sector0: &[u8]) -> Result<(), Failed> {
        let src = open(sys, &self.disk)?;
        // An empty `BKOBACKUP` is alone in its place, and newfs marks its
        // superblock as unfinished first of all.  Zeroing that instead would
        // leave, after a power cut, only the copies: what damaged backups
        // look like.
        if !matches!(held(&Self::place(&src, sectors)), Held::Backups(_)) {
            for n in [0, sectors / ALIGN - 1] {
                self.write(sys, Write::Zero(n), sector0)?;
                go_on(sys)?;
            }
        }
        self.write(sys, Write::Newfs, sector0)?;
        let src = open(sys, &self.disk)?;
        let made = ufs_of(&Self::place(&src, sectors));
        if !made.is_some_and(|u| u.inodes_ready) {
            return failed(format!(
                "newfs didn't make the {NAME} as asked: a power cut could damage it, so this doesn't use it"
            ));
        }
        self.soft_updates_off(sys, sectors, sector0)
    }

    /// Soft updates and the journal off, and read back as off, in what
    /// `tunefs` says and in the superblock on the stick.
    fn soft_updates_off(&self, sys: &Sys, sectors: u64, sector0: &[u8]) -> Result<(), Failed> {
        let now = || -> Result<(bool, bool), Failed> {
            let dev = format!("/dev/{}", self.slice(4));
            self.still_here(sys, sector0)?;
            let (out, err) = sys.run_both("tunefs", &["-p", &dev]).unwrap_or_default();
            let flags = crate::other::freebsd::parse_tunefs_p(&(out + &err));
            let off = |f: &str| flags.iter().any(|(k, v)| k == f && v == "disabled");
            let src = open(sys, &self.disk)?;
            let Some(u) = ufs_of(&Self::place(&src, sectors)) else {
                return failed(
                    "the file system on the stick's partition 4 can't be read back: the stick may be failing",
                );
            };
            Ok((
                u.soft_updates || !off("-n"),
                u.journal || !off("-j") || !off("-J"),
            ))
        };
        let (soft, journal) = now()?;
        if journal {
            self.write(sys, Write::JournalOff, sector0)?;
        }
        if soft || journal {
            self.write(sys, Write::SoftUpdatesOff, sector0)?;
        }
        if now()? != (false, false) {
            return failed(format!(
                "soft updates or a journal stay on in the stick's {NAME}: a power cut could then lose files that were already saved, so this doesn't use it"
            ));
        }
        Ok(())
    }

    /// Slice 4, just checked, mounted for writing at `AT`.
    fn mount(&self, sys: &Sys, sector0: &[u8]) -> Result<(), Failed> {
        let dev = format!("/dev/{}", self.slice(4));
        std::fs::create_dir_all(sys.p(AT)).map_err(|e| Failed {
            why: format!("{AT}: {e}"),
        })?;
        self.write(sys, Write::Mount, sector0)?;
        let there = mounts(sys)
            .unwrap_or_default()
            .into_iter()
            .find(|m| m.file == AT);
        if there.is_none_or(|m| m.spec != dev || !m.options.split(',').any(|o| o == "rw")) {
            return failed(format!(
                "the stick's partition 4 isn't mounted for writing at {AT}"
            ));
        }
        Ok(())
    }

    /// The marker on the mounted slice 4: a new one, or the older one with
    /// this stick's ID and image.
    fn mark(&self, sys: &Sys, id: &str) -> Result<(), String> {
        let top = sys.p(AT);
        let old = crate::bytes::read_bounded(&top.join(MARK), super::SMALL_MAX)
            .ok()
            .and_then(|b| super::json_of(&b));
        let mut m = old.unwrap_or_else(|| {
            Obj::new()
                .set("format", MARK_FORMAT)
                .set("schema", 1)
                .set("stick_id", id)
                .set("image_id", "")
                .set("created", crate::timestamp())
                .build()
        });
        m.put("stick_id", id);
        m.put("image_id", self.marker.image_id.as_str());
        put(&top, MARK, m.pretty().as_bytes())?;
        match marker_of(&top)? {
            Some(i) if i == id => Ok(()),
            _ => Err(format!(
                "/{MARK} doesn't read back: the stick may be failing"
            )),
        }
    }
}

/// The text beside the saved sector 0.
fn readme(disk: &str, stamp: &str) -> String {
    format!(
        "BackOtter: this stick's partition table, before partition 4 was added.

sector0           the stick's first 512 bytes: its start-up code and table
table-before.txt  the same table as `gpart backup` prints it

You need these only if the stick no longer starts.  Plug the stick into
another computer that runs FreeBSD or Linux, find its device name, and put
the old first sector back, as root, from this folder:

  FreeBSD:  dd if=sector0 of=/dev/daN bs=512 count=1
  Linux:    dd if=sector0 of=/dev/sdX bs=512 count=1 conv=notrunc,fsync

Check the name twice: the wrong one damages another disk.  (The stick was
{disk} when this was written, {stamp}.)

This takes partition 4 out of the table.  The backups on it stay where they
are, and BackOtter finds them again the next time it runs from this stick.
"
    )
}

impl Plan {
    /// Does what `says` said, once the person has typed YES: slice 4 is then
    /// this stick's, checked, and mounted at `AT`; or it needs a repair, for
    /// which the person is asked again.  SAY gets a line a step.
    ///
    /// # Errors
    ///
    /// Why not, and what state the stick is in.  Slice 4 isn't left mounted.
    pub fn carry_out(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Opened, Failed> {
        if let Some(v) = crate::load::jsonout::no_commit() {
            return failed(format!(
                "{}={v} is set (a dry run): nothing was written",
                crate::load::jsonout::NO_COMMIT_VAR
            ));
        }
        // The person took their time: the stick must still be as it was.
        let again = BootStick::find(sys)?.look(sys, self.wipe)?;
        let same = |a: &Self, b: &Self| {
            a.stick.disk == b.stick.disk
                && a.stick.sector0 == b.stick.sector0
                && a.stick.stick_id == b.stick.stick_id
                && a.state == b.state
                && a.sectors == b.sectors
        };
        if !same(&self, &again) {
            return failed(
                "the stick isn't as it was when this looked at it: nothing was written.  Start again",
            );
        }
        closed_on_error(sys, again.run(sys, say), say)
    }

    fn run(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Opened, Failed> {
        let s = &self.stick;
        let id = match &s.stick_id {
            Some(i) => i.clone(),
            None => new_id().or_else(failed)?,
        };
        let wipes = self.wipes();
        // Found under a new image, or being taken over since: whatever
        // stick's marker they have, they are this one's now.
        let takes_over = matches!(
            self.state,
            State::Older | State::Damaged(_) | State::Unread(_)
        ) && !wipes
            && (!self.entry || (s.stick_id.is_some() && s.keeping == s.stick_id));
        if s.stick_id.is_none() || !s.json_whole || !self.entry {
            say("Saving the stick's partition table");
            s.save(sys, &id, !self.entry, takes_over)?;
            go_on(sys)?;
        }
        let sector0 = if self.entry {
            s.sector0.clone()
        } else {
            say("Adding partition 4");
            s.add(sys, self.sectors)?
        };
        let new = wipes || matches!(self.state, State::None | State::Stopped);
        let job = Job {
            stick: self.stick.clone(),
            id,
            sectors: self.sectors,
            sector0,
            takes_over,
        };
        let s = &job.stick;
        let mut why = match &self.state {
            State::Damaged(d) if !wipes => {
                return Ok(job.needs_repair(d.clone()));
            }
            State::Unread(w) => Some(w.clone()),
            _ => None,
        };
        let mut empty = false;
        if self.state == State::Older && !self.entry {
            // Only now can it be looked into.
            match s.older_or_empty(sys, &job.sector0)? {
                Inside::Backups => {}
                Inside::Nothing => empty = true,
                Inside::Unread(w) => why = Some(w),
            }
        }
        if let Some(why) = why {
            say("Checking partition 4");
            if let Checked::GaveUp(said) = s.check(sys, Write::FsckAll, &job.sector0)? {
                return Ok(job.needs_repair(Damage {
                    what: format!("{why}, and the quick repair gave up ({said})"),
                    copy: None,
                }));
            }
            let mark = job.whose(sys)?;
            return job.finish(sys, say, mark);
        }
        if new || empty {
            say("Formatting partition 4");
            s.format(sys, self.sectors, &job.sector0)?;
        }
        go_on(sys)?;
        let mark = new || empty || self.state == State::Older;
        job.finish(sys, say, mark)
    }
}

fn closed_on_error<T>(
    sys: &Sys,
    r: Result<T, Failed>,
    say: &mut dyn FnMut(&str),
) -> Result<T, Failed> {
    if r.is_err() {
        if let Err(e) = umount(sys, AT) {
            say(&e);
        }
    }
    r
}

/// The stick with entry 4 in its table, and what is known of it.
#[derive(Debug)]
struct Job {
    stick: BootStick,
    /// The `stick_id` slice 4 has or gets.
    id: String,
    sectors: u64,
    /// Sector 0 as it is now.
    sector0: Vec<u8>,
    /// See `BootStick::owner`.
    takes_over: bool,
}

/// What `Plan::carry_out` came to.
#[derive(Debug)]
pub enum Opened {
    Ready(Store),
    /// Slice 4 isn't mounted.  Drop it, or ask the person and `run` it.
    NeedsRepair(Repair),
}

impl Job {
    fn needs_repair(self, damage: Damage) -> Opened {
        Opened::NeedsRepair(Repair { job: self, damage })
    }

    /// After a check of what couldn't be read before it: whether the marker
    /// is to be written.
    fn whose(&self, sys: &Sys) -> Result<bool, Failed> {
        let s = &self.stick;
        self.not_mounted(sys)?;
        let (names, mark) = s.names_and_mark(sys)?;
        // Nothing in it at all: the marker is written, and no newfs here.
        Ok(s.owner(&names, mark, self.takes_over)? != State::Ours)
    }

    fn not_mounted(&self, sys: &Sys) -> Result<(), Failed> {
        Ok(self
            .stick
            .not_mounted(sys, &conftxt(sys).unwrap_or_default())?)
    }

    /// Checked, soft updates off, mounted and, with MARK, marked.
    fn finish(self, sys: &Sys, say: &mut dyn FnMut(&str), mark: bool) -> Result<Opened, Failed> {
        let s = &self.stick;
        say("Checking and mounting partition 4");
        if let Checked::GaveUp(said) = s.check(sys, Write::Fsck, &self.sector0)? {
            return Ok(self.needs_repair(Damage {
                what: format!("the quick repair gave up ({said})"),
                copy: None,
            }));
        }
        let now = || -> Result<Held, Failed> {
            let src = open(sys, &s.disk)?;
            Ok(held(&BootStick::place(&src, self.sectors)))
        };
        // Read after the check: one that used a copy of the superblock has
        // brought newfs's soft updates back (seen on 15.1).
        if matches!(now()?, Held::Backups(u) if u.soft_updates || u.journal) {
            // tunefs takes only a file system that is clean.
            s.soft_updates_off(sys, self.sectors, &self.sector0)?;
        }
        if !matches!(now()?, Held::Backups(u) if !u.soft_updates && !u.journal) {
            return failed(format!(
                "partition 4 isn't a {NAME} with soft updates off: the stick may be failing"
            ));
        }
        go_on(sys)?;
        s.mount(sys, &self.sector0)?;
        if mark {
            s.mark(sys, &self.id).or_else(failed)?;
        }
        if self.takes_over || s.keeping.is_some() {
            // The new marker is on the stick for certain before the note that
            // stands in for it goes.
            umount(sys, AT).or_else(failed)?;
            s.on_config(sys, &self.sector0, |at| {
                let k = at.join(SAVED_DIR).join(KEEP);
                match std::fs::remove_file(&k) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        Err(format!("{KEEP}: {e}"))
                    }
                    _ => std::fs::File::open(at.join(SAVED_DIR))
                        .and_then(|d| d.sync_all())
                        .map_err(|e| e.to_string()),
                }
            })?;
            if let Checked::GaveUp(said) = s.check(sys, Write::Fsck, &self.sector0)? {
                return failed(format!(
                    "partition 4 was in order and isn't now ({said}): the stick may be failing"
                ));
            }
            s.mount(sys, &self.sector0)?;
        }
        go_on(sys)?;
        Ok(Opened::Ready(Store {
            stick: self.stick,
            stick_id: self.id,
            sector0: self.sector0,
        }))
    }
}

/// Slice 4 needs `fsck_ffs -y`, which can delete files it can't make sense
/// of: the person decides (D7 of the design).
#[derive(Debug)]
pub struct Repair {
    job: Job,
    damage: Damage,
}

impl Repair {
    /// What is wrong and what a YES does, for the screen that asks for it.
    pub fn says(&self) -> Vec<String> {
        vec![
            format!("The stick: {}.", super::disk_words(&self.job.stick.disk)),
            format!(
                "The file system on its partition 4, where the backups are, is damaged: {}.",
                self.damage.what
            ),
            "A power cut, or a stick pulled out too early, can do that.".into(),
            "The deeper repair (`fsck_ffs -y`) can put it right.  It writes to partition 4 of this stick only.  A file that it can't make sense of is deleted, or loses its name and goes to the folder lost+found, so an older backup can lose data.".into(),
            "After it, the older backups are checked, and each one that can't be read is named, before a new backup starts.".into(),
            "To keep the damaged state, copy the whole stick to another disk first.".into(),
        ]
    }

    /// What to say when the person doesn't want it, or can't be asked.
    pub fn declined(&self) -> String {
        "partition 4 of the stick is damaged, and the deeper repair wasn't done: no backup was made.  Run this again to be asked again".into()
    }

    /// The repair, once the person has typed YES to `says`, and slice 4
    /// mounted.  SAY gets a line a step.
    ///
    /// # Errors
    ///
    /// When it doesn't help, or what is left isn't provably this stick's
    /// backups.  Slice 4 isn't left mounted.
    pub fn run(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Repaired, Failed> {
        let r = self.repair(sys, say);
        closed_on_error(sys, r, say)
    }

    fn repair(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Repaired, Failed> {
        let job = self.job;
        let s = &job.stick;
        let mut copy = self.damage.copy;
        let mut output = String::new();
        let mut last = String::new();
        let mut good = false;
        for _ in 0..REPAIRS {
            go_on(sys)?;
            job.not_mounted(sys)?;
            say("Repairing partition 4");
            let w = Write::Repair(copy.take());
            match s.attempt(sys, w, &job.sector0) {
                // Its status doesn't say whether all is well: the check does.
                Ran::Ended(_, said) => output += &said,
                ran => return s.wrote(sys, w, ran).and_then(|_| failed("")),
            }
            match s.check(sys, Write::Fsck, &job.sector0)? {
                Checked::Good => {
                    good = true;
                    break;
                }
                Checked::GaveUp(said) => last = said,
            }
        }
        if !good {
            return failed(format!(
                "the repair ran {REPAIRS} times and partition 4 is still damaged ({last}): no backup was made"
            ));
        }
        let mark = job.whose(sys).map_err(|e| Failed {
            why: format!(
                "partition 4 was repaired, but {}.  Look in its folder lost+found.  No backup was made",
                e.why
            ),
        })?;
        match job.finish(sys, say, mark)? {
            Opened::Ready(store) => {
                let found = std::fs::read_dir(sys.p(AT).join("lost+found"))
                    .map_or(0, |d| d.flatten().count());
                Ok(Repaired {
                    store,
                    output,
                    lost_found: found as u64,
                })
            }
            Opened::NeedsRepair(r) => failed(format!(
                "the repair didn't last ({}): the stick may be failing.  No backup was made",
                r.damage.what
            )),
        }
    }
}

/// Slice 4 after `Repair::run`, mounted.  The `Store`, and with it a new
/// backup, comes only through `check`.
#[derive(Debug)]
pub struct Repaired {
    store: Store,
    output: String,
    lost_found: u64,
}

impl Repaired {
    /// How it went, for the person.
    pub fn says(&self) -> Vec<String> {
        let mut out = vec!["Partition 4 was repaired.".to_string()];
        if self.lost_found != 0 {
            out.push(format!(
                "{} files or folders without a name are in its folder lost+found: they may be parts of older backups.",
                self.lost_found
            ));
        }
        out
    }

    /// How many entries lost+found has.
    pub fn lost_found(&self) -> u64 {
        self.lost_found
    }

    /// All that `fsck_ffs -y` said, for the log.
    pub fn output(&self) -> &str {
        &self.output
    }

    /// The store, once F has looked at the backups in the folder it gets, and
    /// the names it gave of those that can't be read.
    ///
    /// # Errors
    ///
    /// When F can't tell: slice 4 is unmounted then.
    pub fn check(
        self,
        sys: &Sys,
        f: impl FnOnce(&Path) -> Result<Vec<String>, String>,
    ) -> Result<(Store, Vec<String>), Failed> {
        match f(&sys.p(AT)) {
            Ok(bad) => Ok((self.store, bad)),
            Err(e) => closed_on_error(
                sys,
                failed(format!(
                    "partition 4 was repaired, but its older backups can't be checked: {e}.  No new backup was made"
                )),
                &mut |_| {},
            ),
        }
    }
}

/// The files under TOP that can't be read to their end: `Repaired::check`'s
/// for the hidden command.  The backup command asks the repository.
pub(super) fn unreadable(top: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut dirs = vec![top.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            out.push(d.display().to_string());
            continue;
        };
        for e in entries {
            let Ok(e) = e else {
                out.push(d.display().to_string());
                break;
            };
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(p),
                Ok(t) if t.is_file() => {
                    let read = std::fs::File::open(&p)
                        .and_then(|mut f| std::io::copy(&mut f, &mut std::io::sink()));
                    if read.is_err() {
                        out.push(p.display().to_string());
                    }
                }
                _ => {}
            }
        }
    }
    out
}

impl BootStick {
    /// What the `BKOBACKUP` whose entry was just put back holds.  Nothing at
    /// all (a first run stopped before its marker, and then a new image) is
    /// formatted.  Files without a marker aren't `BackOtter`'s: the entry is
    /// taken out again, as it was.
    fn older_or_empty(&self, sys: &Sys, sector0: &[u8]) -> Result<Inside, Failed> {
        let why = match self.names_and_mark(sys) {
            Ok((_, Some(_))) => return Ok(Inside::Backups),
            Ok((n, None)) if n.is_empty() => return Ok(Inside::Nothing),
            Ok(_) => format!(
                "the {NAME} found on the stick has files but no /{MARK}, so it isn't provably BackOtter's"
            ),
            Err(r) => return Ok(Inside::Unread(r.why)),
        };
        let back = match self.write(sys, Write::Delete, sector0) {
            Ok(_) if self.sector0_now(sys).is_ok_and(|s| s == self.sector0) => {
                "The stick's partition table is as it was"
            }
            _ => "Partition 4 is in the stick's table now",
        };
        failed(format!("{why}.  Its files are as they were.  {back}"))
    }
}

/// A random UUID (version 4).
fn new_id() -> Result<String, String> {
    let mut b = crate::recovery::random_bytes(crate::recovery::RANDOM_DEVICE)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(crate::bytes::uuid(&b))
}
