//! `Plan::carry_out`: every write to the stick, in the order that a stop or a
//! power cut at any moment leaves something the next run knows
//! (docs/design/freebsd-stick-backup.md, section 3).

use super::{
    ALIGN, AT, BootStick, ENTRY4, Held, KEEP, KEEP_FORMAT, MARK, MARK_FORMAT, NAME, Plan, Refusal,
    SAVED_DIR, SECTOR, START, State, T_FREEBSD, conftxt, disks_under, entry4, held, kernel_slice,
    mounts, open, read_sector0, ufs_of,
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
            Self::Mount => format!("mount -t ufs -o rw,noatime,nosuid {s4} {AT}"),
        };
        line.split(' ').map(str::to_string).collect()
    }

    fn limit(self) -> Duration {
        match self {
            Self::Newfs | Self::Fsck => LONG,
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

/// What a run of this program that was killed left mounted or made: slice 4,
/// the stick's config partition, the device of `look_at_backups`.  Only for a
/// caller that knows no other run is alive.  What was put away, a line each.
///
/// # Errors
///
/// It stays mounted.
pub fn put_away(sys: &Sys) -> Result<Vec<String>, String> {
    let config = format!("{RUN_DIR}/stick-config-");
    let all = mounts(sys).ok_or("`mount -p` gives no answer")?;
    let mut said = Vec::new();
    for m in all.iter().rev() {
        if m.file == AT || m.file.starts_with(&config) {
            umount(sys, &m.file)?;
            said.push(format!("{} was still mounted: unmounted", m.file));
        }
    }
    for d in sys.list("/dev").iter().filter(|d| d.ends_with(".nop")) {
        if sys.run("gnop", &["destroy", d]).is_some() {
            said.push(format!("/dev/{d} was still there: taken away"));
        }
    }
    Ok(said)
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

    /// Unmounted, until `put_on`: what is read then comes from the stick, not
    /// from memory.
    ///
    /// # Errors
    ///
    /// When it stays mounted.
    pub fn take_off(&self, sys: &Sys) -> Result<(), Failed> {
        umount(sys, AT).or_else(failed)
    }

    /// Mounted again.
    ///
    /// # Errors
    ///
    /// When it can't be checked or mounted.
    pub fn put_on(&self, sys: &Sys) -> Result<(), Failed> {
        self.stick.mount(sys, &self.sector0)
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

/// Slice 4 of DISK mounted again after `Store::close`, read-only, to read from
/// the stick what was written to it, until `read_ends`.
///
/// # Errors
///
/// When it can't be mounted.
pub fn read_again(sys: &Sys, disk: &str) -> Result<(), Failed> {
    let dev = format!("/dev/{disk}s4");
    match sys.run_said("mount", &["-t", "ufs", "-o", "ro,noatime", &dev, AT], LONG) {
        Some((0, _)) => Ok(()),
        said => {
            let why = said.map_or("no answer".into(), |(_, e)| last_words(&e));
            failed(format!("its partition 4 can't be mounted: {why}"))
        }
    }
}

/// Ends `read_again`.
///
/// # Errors
///
/// When it stays mounted.
pub fn read_ends(sys: &Sys) -> Result<(), Failed> {
    umount(sys, AT).or_else(failed)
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
/// closed.  `carry_out` stops between two steps when one comes; F asks
/// `Sys::stopped` for its own.  The commands that write don't get the
/// terminal's Ctrl-C.  A second Ctrl-C ends the program at once, and slice 4
/// may then stay mounted: the next run says so.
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

    /// `fsck_ffs -p`, before every mount.  Damage is spoken of only when it
    /// ran, on this stick, and gave up; nothing more is tried then (D9).
    fn check(&self, sys: &Sys, sector0: &[u8]) -> Result<(), Failed> {
        let said = match self.attempt(sys, Write::Fsck, sector0) {
            Ran::Ended(n, said) if n != 0 => format!("exit status {n}: {}", last_words(&said)),
            ran => return self.wrote(sys, Write::Fsck, ran).map(drop),
        };
        self.still_here(sys, sector0)?;
        failed(format!(
            "the stick's partition 4 is damaged, and BackOtter can't repair it.  The older backups on it may not be readable.  (`fsck_ffs -p` gave up, {said})"
        ))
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
        for n in [0, sectors / ALIGN - 1] {
            self.write(sys, Write::Zero(n), sector0)?;
            go_on(sys)?;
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

    /// `fsck_ffs -p`, and slice 4 mounted for writing at `AT`.
    fn mount(&self, sys: &Sys, sector0: &[u8]) -> Result<(), Failed> {
        self.check(sys, sector0)?;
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
    /// this stick's, checked, and mounted at `AT`.  SAY gets a line a step.
    ///
    /// # Errors
    ///
    /// Why not, and what state the stick is in.  Slice 4 isn't left mounted.
    pub fn carry_out(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Store, Failed> {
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
        let r = again.run(sys, say);
        if r.is_err() {
            if let Err(e) = umount(sys, AT) {
                say(&e);
            }
        }
        r
    }

    fn run(self, sys: &Sys, say: &mut dyn FnMut(&str)) -> Result<Store, Failed> {
        let s = &self.stick;
        let id = match &s.stick_id {
            Some(i) => i.clone(),
            None => new_id().or_else(failed)?,
        };
        let older = self.state == State::Older;
        if s.stick_id.is_none() || !s.json_whole || !self.entry {
            say("Saving the stick's partition table");
            s.save(sys, &id, !self.entry, older)?;
            go_on(sys)?;
        }
        let sector0 = if self.entry {
            s.sector0.clone()
        } else {
            say("Adding partition 4");
            s.add(sys, self.sectors)?
        };
        let mut new = self.wipes() || matches!(self.state, State::None | State::Stopped);
        if older && !self.entry {
            // Only now can it be looked into.
            new = s.older_or_empty(sys, &sector0)?;
        }
        if new {
            say("Formatting partition 4");
            s.format(sys, self.sectors, &sector0)?;
        }
        go_on(sys)?;
        say("Checking and mounting partition 4");
        if self.soft && !new {
            // tunefs takes only a file system that is clean.
            s.check(sys, &sector0)?;
            s.soft_updates_off(sys, self.sectors, &sector0)?;
        }
        let src = open(sys, &s.disk)?;
        match held(&BootStick::place(&src, self.sectors)) {
            Held::Backups(u) if !u.soft_updates && !u.journal => {}
            _ => {
                return failed(format!(
                    "partition 4 isn't a {NAME} with soft updates off: the stick may be failing"
                ));
            }
        }
        drop(src);
        s.mount(sys, &sector0)?;
        if new || older {
            s.mark(sys, &id).or_else(failed)?;
        }
        if older || s.keeping.is_some() {
            // The new marker is on the stick for certain before the note that
            // stands in for it goes.
            umount(sys, AT).or_else(failed)?;
            s.on_config(sys, &sector0, |at| {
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
            s.mount(sys, &sector0)?;
        }
        go_on(sys)?;
        Ok(Store {
            stick: self.stick.clone(),
            stick_id: id,
            sector0,
        })
    }
}

impl Plan {
    /// Whether there are backups to look at before anything is written.
    pub fn has_backups(&self) -> bool {
        matches!(self.state, State::Ours | State::Older)
    }

    /// Slice 4's length in bytes, less what UFS needs for itself and keeps
    /// back, for one that will be formatted.
    pub fn new_free(&self) -> Free {
        let bytes = self.slice_bytes();
        Free {
            bytes: bytes / 100 * 91,
            inodes: new_inodes(bytes),
        }
    }

    /// The backups that are there, mounted read-only at `AT`, before the YES:
    /// to see whose they are, try the password, and count the room.  The room
    /// there is now.  Older backups that no table entry names are read
    /// through a gnop(4) device of their place, which can't be written: only
    /// this rescue system's memory knows of it.  End it with `look_ends`.
    ///
    /// # Errors
    ///
    /// They can't be mounted; nothing is left mounted then.
    pub fn look_at_backups(&self, sys: &Sys) -> Result<Option<Free>, Failed> {
        let dev = if self.entry {
            format!("/dev/{}", self.stick.slice(4))
        } else {
            // (There already, or built in: `gnop create` says when not.)
            let _ = sys.run_said("kldload", &["-n", "geom_nop"], SHORT);
            let (from, size) = (START * SECTOR, self.slice_bytes());
            let (from, size) = (from.to_string(), size.to_string());
            let argv = ["create", "-o", &from, "-s", &size, &self.stick.disk.name];
            match sys.run_said("gnop", &argv, SHORT) {
                Some((0, _)) => {}
                said => {
                    let why = said.map_or("no answer".into(), |(_, e)| last_words(&e));
                    return failed(format!(
                        "the older backups on the stick can't be looked at: gnop: {why}"
                    ));
                }
            }
            format!("/dev/{}.nop", self.stick.disk.name)
        };
        let made = std::fs::create_dir_all(sys.p(AT)).map_err(|e| format!("{AT}: {e}"));
        let mounted = made.and_then(|()| {
            match sys.run_said("mount", &["-t", "ufs", "-o", "ro,noatime", &dev, AT], SHORT) {
                Some((0, _)) => Ok(()),
                Some((_, e)) => Err(last_words(&e)),
                None => Err("no answer".into()),
            }
        });
        if let Err(e) = mounted {
            let _ = self.look_ends(sys);
            return failed(format!(
                "the stick's partition 4 can't be mounted read-only: {e}"
            ));
        }
        Ok(parse_df(&sys.run("df", &["-ki", AT]).unwrap_or_default()))
    }

    /// Ends `look_at_backups`.
    ///
    /// # Errors
    ///
    /// Something stays mounted, or the gnop device stays.
    pub fn look_ends(&self, sys: &Sys) -> Result<(), Failed> {
        umount(sys, AT).or_else(failed)?;
        if self.entry {
            return Ok(());
        }
        let nop = format!("{}.nop", self.stick.disk.name);
        match sys.run_said("gnop", &["destroy", &nop], SHORT) {
            Some((0, _)) => Ok(()),
            said => {
                let why = said.map_or("no answer".into(), |(_, e)| last_words(&e));
                failed(format!("the device {nop} can't be taken away: {why}"))
            }
        }
    }
}

impl BootStick {
    /// What the `BKOBACKUP` whose entry was just put back holds: true when
    /// nothing at all (a first run stopped before its marker, and then a new
    /// image), so that it is formatted.  Files without a marker aren't
    /// `BackOtter`'s: the entry is taken out again, as it was.
    fn older_or_empty(&self, sys: &Sys, sector0: &[u8]) -> Result<bool, Failed> {
        let seen = self.look_inside(sys, |top| Ok((names(top)?, marker_of(top)?)));
        let why = match seen {
            Ok((_, Some(_))) => return Ok(false),
            Ok((n, None)) if n.is_empty() => return Ok(true),
            Ok(_) => format!(
                "the {NAME} found on the stick has files but no /{MARK}, so it isn't provably BackOtter's"
            ),
            Err(r) => r.why,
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
