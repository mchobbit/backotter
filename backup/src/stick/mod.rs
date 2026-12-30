//! The rescue stick's config partition: found, written and repaired
//! (docs/design/bko-backup.md, "Stick update", build step BB10;
//! stick-config.md, "Finding the stick at backup time", "How it writes",
//! "Room on the partition", "Is this stick good enough?", "Repairing the
//! config partition").
//!
//! `update`, here, writes one machine's system.json to a stick and checks
//! it.  The parts:
//!
//! - find.rs: the sticks plugged in, by stick-config.md's five conditions:
//!   the marker on partition 1's ISO 9660 (mounted read-only, in the run's
//!   namespace); the config partition's number, size, FAT label and serial,
//!   and its `stick.json`'s `image_id` (read off the partition's device by
//!   bko-holt's FAT reader, nothing mounted); nothing on the disk in use;
//!   removable or USB (else `--allow-fixed-disk /dev/X`); exactly one (else
//!   listed, `--stick ID`).  Never by a device name alone.
//! - write.rs: on the mounted partition, its `Room` measured, bko-holt's
//!   `stick_write` and `write_steps` carried out in order, `stick.json`'s
//!   `stick_id` set, and the read-only check after.
//! - good.rs: the write-time warnings (the ZFS features against the marker,
//!   a newer kernel series, bcachefs with Secure Boot on), beside bko-holt's
//!   `schema_warnings`: said, and the stick still written.
//! - cmd.rs: `bko-backup stick`, `stick repair`, and the run's steps 8 (the
//!   sticks' copies read, before the backup) and 16 (the stick written).
//! - live.rs: the machine's `Media` (mount, umount, statvfs, fsck.vfat,
//!   mkfs.vfat, the terminal).  fixture.rs: a test's.

pub mod cmd;
pub mod find;
#[doc(hidden)]
pub mod fixture;
pub mod good;
#[cfg(target_os = "linux")]
pub mod live;
pub mod write;

use crate::exit::{Exit, Stop};
use bko_holt::bytes::ByteSource as _;
use bko_holt::json::{Obj, Value};
use bko_holt::sys::Sys;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

// The paths on the config partition (stick-config.md, "Layout of the config
// partition").

/// `BackOtter`'s own folder.
pub const DIR: &str = "backotter";
/// A folder for each machine, named by its `install_id`.
pub const MACHINES: &str = "backotter/machines";
/// The stick's own document: its `image_id` and `stick_id`.
pub const STICK_JSON: &str = "backotter/stick.json";
/// bko-rescue's bug reports.
pub const REPORTS: &str = "backotter/reports";

/// The biggest `stick.json`, marker or `.sha256` read, in bytes (bko-holt's
/// `SMALL_MAX`).
pub const SMALL_MAX: u64 = 64 << 10;

/// What the stick code asks of the machine: its sysfs, `/dev` and `/proc` as
/// bko-holt reads them, and the mounts and tools it needs.  Every mount is
/// the tool's own, in its namespace, at a folder of its own; one is made at
/// a time.
pub trait Media {
    /// The system as bko-holt reads it (sysfs, `/dev`, mountinfo, swaps,
    /// udev's records).
    fn sys(&self) -> &Sys;
    /// The text of `/.disk/backotter.json` on the ISO 9660 of DEV (a
    /// stick's partition 1), mounted read-only, `nosuid,nodev,noexec`, and
    /// unmounted again; None when it has no such file.
    ///
    /// # Errors
    ///
    /// The mount, the read or the umount failed.
    fn marker(&mut self, dev: &str) -> Result<Option<String>, String>;
    /// Mounts the config partition DEV (`vfat`, `nosuid,nodev,noexec`, with
    /// `flush` when RW, else read-only), and says where.
    ///
    /// # Errors
    ///
    /// The mount failed.
    fn mount(&mut self, dev: &str, rw: bool) -> Result<PathBuf, String>;
    /// Takes away the mount that `mount` made.
    ///
    /// # Errors
    ///
    /// The umount failed (the mount is then detached lazily).
    fn unmount(&mut self) -> Result<(), String>;
    /// The bytes free on the file system mounted at AT, statvfs's
    /// (`f_bavail` times `f_frsize`).
    fn free(&self, at: &Path) -> Option<u64>;
    /// A whole disk's path as given on the command line
    /// (`--allow-fixed-disk`), its links followed.
    fn resolve(&self, dev: &str) -> String {
        dev.to_string()
    }
    /// The exit status of `fsck.vfat -a DEV` (FIX) or `fsck.vfat -n DEV`.
    ///
    /// # Errors
    ///
    /// It isn't installed or couldn't run.
    fn fsck(&mut self, dev: &str, fix: bool) -> Result<i32, String>;
    /// Runs `mkfs.vfat -F 16 -n LABEL -i SERIAL DEV` (SERIAL eight hex
    /// digits).
    ///
    /// # Errors
    ///
    /// It isn't installed or failed.
    fn mkfs(&mut self, dev: &str, label: &str, serial: &str) -> Result<(), String>;
    /// Asks PROMPT at the terminal: whether `YES` was typed.  No terminal:
    /// no.
    fn confirm(&mut self, prompt: &str) -> bool;
    /// Makes sure that DEV (a partition) is still the block device DEVNO
    /// (`M:N`), and free: opened exclusively (`O_EXCL`) and closed again,
    /// which fails while any mount or holder has it, in any mount namespace.
    ///
    /// # Errors
    ///
    /// Why not, in words ("is in use ...", "is now ...").
    fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String>;
    /// A new random UUID (`stick_id`).
    ///
    /// # Errors
    ///
    /// The random source can't be read.
    fn new_uuid(&mut self) -> Result<String, String>;
    /// Called before each STEP of a `stick.json` write: a test's place to
    /// fail one, or to look at what a power cut there leaves.
    ///
    /// # Errors
    ///
    /// A test's: the write fails there.
    fn stick_json_step(&mut self, _step: StickJsonStep) -> std::io::Result<()> {
        Ok(())
    }
}

/// The steps of a `stick.json` write (`write::put_stick_json`), in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickJsonStep {
    /// `stick.json.new` written and fsynced.
    New,
    /// It renamed over `stick.json`, and fsynced.
    Rename,
    /// The folder fsynced.
    SyncDir,
}

/// What was written to a stick for one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The whole system.json (`StickWrite::Whole`).
    Whole,
    /// The layout left out for room (`StickWrite::WithoutLayout`).
    WithoutLayout,
    /// Nothing fits: the machine's older copies removed
    /// (`StickWrite::RemoveOld`).
    RemoveOld,
    /// The stick held this very file already: nothing written.
    UpToDate,
}

impl Answer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Answer::Whole => "whole",
            Answer::WithoutLayout => "without_layout",
            Answer::RemoveOld => "removed_old",
            Answer::UpToDate => "up_to_date",
        }
    }

    /// Whether the stick holds this backup's system.json after it.
    pub fn holds_it(&self) -> bool {
        !matches!(self, Answer::RemoveOld)
    }
}

/// One stick update's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The stick as said (`find::Stick::words`).
    pub stick: String,
    pub stick_id: String,
    pub answer: Answer,
    /// The system.json's `sequence`.
    pub sequence: Option<u64>,
    /// What to say: bko-holt's words for the answer, then each warning.
    pub lines: Vec<String>,
    /// The warnings' codes.
    pub warnings: Vec<String>,
}

impl Outcome {
    /// The run document's `stick` member.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .set("stick", self.stick.as_str())
            .set("stick_id", self.stick_id.as_str())
            .set("answer", self.answer.as_str())
            .set("sequence", self.sequence)
            .set(
                "warnings",
                Value::Arr(
                    self.warnings
                        .iter()
                        .map(|w| Value::from(w.as_str()))
                        .collect(),
                ),
            )
            .build()
    }

    /// The line a run or `bko-backup stick` ends with.
    pub fn line(&self) -> String {
        let seq = self
            .sequence
            .map_or_else(String::new, |n| format!(" (sequence {n})"));
        match self.answer {
            Answer::Whole => format!("stick {}: system.json written{seq}", self.stick),
            Answer::WithoutLayout => format!(
                "stick {}: system.json written without its disk layout{seq}",
                self.stick
            ),
            Answer::RemoveOld => format!(
                "stick {}: nothing fits; this machine's older copies were removed",
                self.stick
            ),
            Answer::UpToDate => format!(
                "stick {}: it holds this backup's system.json already{seq}",
                self.stick
            ),
        }
    }
}

/// `sticks.json`'s list once O was written at NOW: its stick's entry
/// replaced (or added), the others kept.  A stick that holds no copy
/// after it (`RemoveOld`) keeps its entry as it was.
pub fn recorded(
    list: &[crate::state::StickWrite],
    o: &Outcome,
    now: &str,
) -> Vec<crate::state::StickWrite> {
    let mut out: Vec<crate::state::StickWrite> = list.to_vec();
    let (true, Some(seq)) = (o.answer.holds_it(), o.sequence) else {
        return out;
    };
    let entry = crate::state::StickWrite {
        stick_id: o.stick_id.clone(),
        written: now.to_string(),
        sequence: seq,
    };
    match out
        .iter_mut()
        .find(|x| x.stick_id.eq_ignore_ascii_case(&o.stick_id))
    {
        Some(x) => *x = entry,
        None => out.push(entry),
    }
    out
}

/// What `update` writes: the machine's system.json as the backup holds
/// it (TEXT, its bytes, and DOC, parsed), and the folder it goes in (its
/// `machine.install_id`).
pub struct ToWrite<'a> {
    pub text: &'a str,
    pub doc: &'a Value,
    pub folder: &'a str,
}

fn failed(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, why.to_string())
}

fn refused(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Refused, code, why.to_string())
}

/// Writes W to the stick S (`find`'s, passed), as "How it writes" says:
/// S looked for again first (`find::again`: the same disk, partition and
/// marker, every condition passed again, the partition free in any
/// namespace), its config partition mounted with `flush`, its
/// `stick.json` S's (the marker's `image_id`, S's `stick_id`), a leftover
/// `system.json.new` and `stick.json.new` removed, `stick.json`'s
/// `stick_id` set on the first write, `Room` filled, bko-holt's `stick_write` and its `write_steps`
/// carried out in order, then unmounted, mounted again read-only and what
/// was written checked (the bytes and the sha256), and unmounted.
///
/// A stick whose folder for this machine holds another machine's
/// system.json, or one of this repository with a later `sequence`, is
/// refused (exit 3), nothing written, whoever asks (a run, `bko-backup
/// stick`).  STOP set before the first write
/// stops it, nothing written; once the steps begin they run to their end
/// (each is short, and their order is what makes a cut-off write safe:
/// bko-holt's `write_steps`).
///
/// # Errors
///
/// Refused (3) as above, or the stick isn't S now (`stick_changed`,
/// `in_use`); failed (1): a mount, a write or the check.
pub fn update(
    m: &mut dyn Media,
    s: &find::Stick,
    w: &ToWrite<'_>,
    stop: Option<&AtomicBool>,
) -> Result<Outcome, Stop> {
    find::again(m, s, find::Level::Write)?;
    let at = m
        .mount(&s.config_dev, true)
        .map_err(|e| failed("stick_mount_failed", format!("{}: {e}", s.words())))?;
    let done = write::write(m, &at, s, w, stop);
    let off = m.unmount();
    let (outcome, expect) = done?;
    if let Err(e) = off {
        return Err(failed(
            "stick_write_failed",
            format!(
                "{}: written, but the partition couldn't be unmounted to check it ({e}); `bko-backup stick` again",
                s.words()
            ),
        ));
    }
    // Mounted again read-only: what the stick will read.
    let at = m.mount(&s.config_dev, false).map_err(|e| {
        failed(
            "stick_check_failed",
            format!(
                "{}: written, but not mounted again to check it: {e}",
                s.words()
            ),
        )
    })?;
    let checked = write::check(&at, w.folder, &expect, &outcome.stick_id);
    let off = m.unmount();
    checked.map_err(|e| {
        failed(
            "stick_check_failed",
            format!("{}: what was written doesn't read back: {e}", s.words()),
        )
    })?;
    if let Err(e) = off {
        return Err(failed(
            "stick_write_failed",
            format!("{}: checked, but not unmounted: {e}", s.words()),
        ));
    }
    Ok(outcome)
}

/// The cluster of the FAT on DEV, from its boot sector (bytes per sector
/// times sectors per cluster): each file takes whole clusters.
pub fn cluster(sys: &Sys, dev: &str) -> Option<u64> {
    let b = sys.open_dev(dev)?.read_exact_at(0, 512)?;
    let n = u64::from(u16::from_le_bytes([b[11], b[12]])) * u64::from(b[13]);
    (n >= 512).then_some(n)
}

/// The stick's copy of FOLDER's system.json, when its `.sha256` matches:
/// read off the config partition's device by bko-holt's FAT reader,
/// nothing mounted (for the run's `layouts_since`, before its backup).
pub fn copy_of(sys: &Sys, s: &find::Stick, folder: &str) -> Option<Value> {
    let c = held(sys, s, folder)?;
    if !c.sum_ok {
        return None;
    }
    bko_holt::json::parse(std::str::from_utf8(&c.body).ok()?).ok()
}

/// A machine's system.json as a stick holds it.
pub struct Held {
    pub body: Vec<u8>,
    /// Its `.sha256` is there and matches.
    pub sum_ok: bool,
}

/// The stick's copy of FOLDER's system.json, its `.sha256` matching or not
/// (what `stick_newer` goes by), read as `copy_of` reads it.
pub fn held(sys: &Sys, s: &find::Stick, folder: &str) -> Option<Held> {
    let src = sys.open_dev(&s.config_dev)?;
    let vol = bko_holt::fatfs::Volume::open(&src).ok()?;
    let dir = format!("{MACHINES}/{folder}");
    let body = vol.find(&format!("{dir}/system.json")).ok()??;
    let body = vol.read_file(&body, bko_holt::stick::SYSTEM_MAX).ok()?;
    let sum_ok = vol
        .find(&format!("{dir}/system.json.sha256"))
        .ok()
        .flatten()
        .and_then(|e| vol.read_file(&e, SMALL_MAX).ok())
        .is_some_and(|sum| bko_holt::stick::checksum_ok(&sum, &body) == Ok(true));
    Some(Held { body, sum_ok })
}

/// Whether the config partition of S holds a folder for FOLDER (read off
/// its device, nothing mounted).
pub fn has_folder(sys: &Sys, s: &find::Stick, folder: &str) -> bool {
    sys.open_dev(&s.config_dev).is_some_and(|src| {
        bko_holt::fatfs::Volume::open(&src)
            .ok()
            .and_then(|vol| vol.find(&format!("{MACHINES}/{folder}")).ok().flatten())
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::StickWrite;

    fn outcome(answer: Answer, id: &str, seq: u64) -> Outcome {
        Outcome {
            stick: "sdc".into(),
            stick_id: id.into(),
            answer,
            sequence: Some(seq),
            lines: Vec::new(),
            warnings: Vec::new(),
        }
    }

    const A: &str = "11111111-2222-4333-8444-555555555555";
    const B: &str = "21111111-2222-4333-8444-555555555555";

    #[test]
    fn sticks_json_takes_each_stick_once() {
        let was = vec![StickWrite {
            stick_id: A.into(),
            written: "2026-12-01T00:00:00Z".into(),
            sequence: 3,
        }];
        let now = "2026-12-21T10:00:00Z";
        let r = recorded(&was, &outcome(Answer::Whole, A, 7), now);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].sequence, r[0].written.as_str()), (7, now));
        let r = recorded(&r, &outcome(Answer::WithoutLayout, B, 8), now);
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].stick_id, B);
        let r2 = recorded(&r, &outcome(Answer::UpToDate, B, 8), now);
        assert_eq!(r2, r);
        // Nothing on the stick after it: the entry stays as it was, so
        // status keeps saying the stick is behind.
        let r3 = recorded(&r, &outcome(Answer::RemoveOld, A, 9), now);
        assert_eq!(r3, r);
    }

    #[test]
    fn outcome_words() {
        let o = outcome(Answer::WithoutLayout, A, 4);
        assert!(o.line().contains("without its disk layout (sequence 4)"));
        let v = o.to_json();
        assert_eq!(v.get_str("answer"), Some("without_layout"));
        assert_eq!(v.get_u64("sequence"), Some(4));
        assert!(!Answer::RemoveOld.holds_it() && Answer::UpToDate.holds_it());
    }
}
