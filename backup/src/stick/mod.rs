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
//! - image.rs: `bko-backup stick write`, which erases a stick and puts the
//!   rescue image on it; raw.rs, the writing and comparing; kept.rs, a
//!   `BackOtter` stick's own files, saved before and put back after.
//! - renew.rs: `bko-backup stick update`, which replaces a stick's rescue
//!   system and keeps its settings and backups; gpt.rs, its partition tables;
//!   carry.rs, its writes and their guard; pending.rs, what is kept here until
//!   it is finished; proof.rs, the backups opened; iso.rs, the image's marker.
//! - live.rs: the machine's `Media` (mount, umount, statvfs, fsck.vfat,
//!   mkfs.vfat, the terminal, a whole disk taken).  fixture.rs: a test's.

pub mod carry;
pub mod cmd;
pub mod find;
#[doc(hidden)]
pub mod fixture;
pub mod good;
pub mod gpt;
pub mod image;
pub mod iso;
pub mod kept;
#[cfg(target_os = "linux")]
pub mod live;
pub mod pending;
pub mod proof;
pub mod raw;
pub mod renew;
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

/// What a `Media` says that has no such call.
const CANT: &str = "this host can't do that";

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
    /// Asks PROMPT at the terminal: whether WORD was typed after it, exactly.
    /// No terminal: no.
    fn confirm(&mut self, prompt: &str, word: &str) -> bool;
    /// Whether a person sees what is asked, and can answer: standard error and
    /// standard input are both a terminal.
    fn at_terminal(&self) -> bool {
        false
    }
    /// Unmounts what is mounted at AT, in the system's namespace and in the
    /// tool's.  Never by force, never lazily.
    ///
    /// # Errors
    ///
    /// It is in use, or `umount` failed.
    fn unmount_for_all(&mut self, _at: &str) -> Result<(), String> {
        Err(CANT.into())
    }
    /// Takes the whole disk D for this program alone, to write it.
    ///
    /// # Errors
    ///
    /// Why not, in words to go after the disk's ("is in use ...").
    fn take(&mut self, _d: &find::Disk) -> Result<raw::Taken, String> {
        Err(CANT.into())
    }
    /// Has the kernel read D's partition table again.  PARTS: waits until
    /// partitions show, too.
    ///
    /// # Errors
    ///
    /// It couldn't, or none showed.
    fn reread(&mut self, _d: &find::Disk, _parts: bool) -> Result<(), String> {
        Err(CANT.into())
    }
    /// What writes the disk T that `take` gave, for `stick update`: T itself.
    fn writer<'a>(&self, t: &'a mut raw::Taken) -> Box<dyn raw::Raw + 'a> {
        Box::new(t)
    }
    /// Mounts the FAT in the ordinary file FILE, to write it, and says where;
    /// `unmount` takes it away.
    ///
    /// # Errors
    ///
    /// The mount failed.
    fn mount_file(&mut self, _file: &Path) -> Result<PathBuf, String> {
        Err(CANT.into())
    }
    /// Whether this kernel can read btrfs.
    fn btrfs(&mut self) -> bool {
        false
    }
    /// Mounts the btrfs in the BYTES bytes at START of D, read-only and
    /// without replaying its log, and says where.
    ///
    /// # Errors
    ///
    /// The mount failed.
    fn mount_backups(
        &mut self,
        _d: &find::Disk,
        _start: u64,
        _bytes: u64,
    ) -> Result<PathBuf, String> {
        Err(CANT.into())
    }
    /// Takes away the mount that `mount_backups` made.
    ///
    /// # Errors
    ///
    /// The umount failed (the mount is then detached lazily).
    fn unmount_backups(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// A password typed at the terminal after PROMPT, unseen; None: Enter
    /// alone.
    ///
    /// # Errors
    ///
    /// The terminal gave no answer.
    fn password(&mut self, _prompt: &str) -> Result<Option<crate::setup::ask::Pw>, String> {
        Err(CANT.into())
    }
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
    /// The system.json without its layout, for want of room
    /// (`StickWrite::WithoutLayout`).
    WithoutLayout,
    /// Nothing fits: the machine's older copies removed
    /// (`StickWrite::RemoveOld`).
    RemoveOld,
    /// Nothing: the stick held this backup's system.json already.
    UpToDate,
}

impl Answer {
    /// Its name in the run document.
    pub fn as_str(&self) -> &'static str {
        match self {
            Answer::Whole => "whole",
            Answer::WithoutLayout => "without_layout",
            Answer::RemoveOld => "removed_old",
            Answer::UpToDate => "up_to_date",
        }
    }

    /// Whether the stick now holds this backup's system.json.
    pub fn holds_it(&self) -> bool {
        !matches!(self, Answer::RemoveOld)
    }
}

/// One stick update's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The stick in words (`find::Stick::words`).
    pub stick: String,
    pub stick_id: String,
    pub answer: Answer,
    /// The system.json's `sequence`.
    pub sequence: Option<u64>,
    /// What to say: bko-holt's words for the answer, if it has any, then each
    /// warning.
    pub lines: Vec<String>,
    /// The warnings' codes.
    pub warnings: Vec<String>,
}

impl Outcome {
    /// The run document's `stick` member.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .set("stick", &self.stick)
            .set("stick_id", &self.stick_id)
            .set("answer", self.answer.as_str())
            .set("sequence", self.sequence)
            .set("warnings", self.warnings.clone())
            .build()
    }

    /// The line a run or `bko-backup stick` ends with.
    pub fn line(&self) -> String {
        // autorewritten
        let result = match self.answer {
            Answer::Whole => "system.json written",
            Answer::WithoutLayout => "system.json written without its disk layout",
            Answer::RemoveOld => "nothing fits; this machine's older copies were removed",
            Answer::UpToDate => "it holds this backup's system.json already",
        };
        let sequence = match self.sequence {
            Some(n) if self.answer.holds_it() => format!(" (sequence {n})"),
            _ => String::new(),
        };
        format!("stick {}: {result}{sequence}", self.stick)
    }
}

/// `sticks.json`'s LIST after the update O, made at NOW: its stick's entry
/// replaced, or added at the end.  When the stick holds no copy after it
/// (`RemoveOld`), the list stays as it was, so `status` goes on saying that
/// the stick is behind.  It stays so too when the copy has no `sequence`.
pub fn recorded(
    list: &[crate::state::StickWrite],
    o: &Outcome,
    now: &str,
) -> Vec<crate::state::StickWrite> {
    // autorewritten
    let mut list = list.to_vec();
    if o.answer.holds_it()
        && let Some(sequence) = o.sequence
    {
        let entry = crate::state::StickWrite {
            stick_id: o.stick_id.clone(),
            written: now.to_string(),
            sequence,
        };
        let listed = list
            .iter_mut()
            .find(|e| e.stick_id.eq_ignore_ascii_case(&o.stick_id));
        match listed {
            Some(old) => *old = entry,
            None => list.push(entry),
        }
    }
    list
}

/// What `update` writes: a machine's system.json, as the backup holds it.
pub struct ToWrite<'a> {
    /// Its very text.
    pub text: &'a str,
    /// TEXT, parsed.
    pub doc: &'a Value,
    /// The machine's folder under `MACHINES`: its `machine.install_id`.
    pub folder: &'a str,
}

/// A stop with exit status 1.
fn failed(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, why.to_string())
}

/// A stop with exit status 3.
fn refused(code: &'static str, why: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Refused, code, why.to_string())
}

/// Writes W to the stick S (`find`'s, passed), as stick-config.md's "How it
/// writes" says:
///
/// 1. S is looked for again (`find::again`): the same disk, partition and
///    marker, every condition passed again, the partition free in any
///    namespace.
/// 2. Its config partition is mounted with `flush`, written (`write::write`)
///    and unmounted.
/// 3. It is mounted again read-only, what was written is checked
///    (`write::check`: the bytes, the sha256, the `stick_id`), and it is
///    unmounted.
///
/// STOP set before the first write stops it, nothing written.  Once the
/// steps begin they run to their end: each is short, and their order is what
/// makes a cut-off write safe (bko-holt's `write_steps`).
///
/// # Errors
///
/// Refused (3), nothing written, whoever asks (a run, `bko-backup stick`):
/// the stick isn't S now (`stick_changed`) or no longer passes (`in_use`,
/// say), or its folder for this machine holds another machine's system.json,
/// or one of this repository with a later `sequence`.  Failed (1): stopped,
/// or a mount, a write, the check or an unmount failed.
pub fn update(
    m: &mut dyn Media,
    s: &find::Stick,
    w: &ToWrite<'_>,
    stop: Option<&AtomicBool>,
) -> Result<Outcome, Stop> {
    // autorewritten
    find::again(m, s, find::Level::Write)?;
    let words = s.words();
    let fail = |code, why: String| failed(code, format!("{words}: {why}"));

    let at = m
        .mount(&s.config_dev, true)
        .map_err(|e| fail("stick_mount_failed", e))?;
    // Unmounted whatever became of the write, whose own error comes first.
    let written = write::write(m, &at, s, w, stop);
    let unmounted = m.unmount();
    let (outcome, expect) = written?;
    unmounted.map_err(|e| {
        fail(
            "stick_write_failed",
            format!("written, but the partition couldn't be unmounted to check it ({e}); `bko-backup stick` again"),
        )
    })?;

    // Mounted again, it shows what the stick holds, not what was cached.
    let at = m.mount(&s.config_dev, false).map_err(|e| {
        fail(
            "stick_check_failed",
            format!("written, but not mounted again to check it: {e}"),
        )
    })?;
    let checked = write::check(&at, w.folder, &expect, &outcome.stick_id);
    let unmounted = m.unmount();
    checked.map_err(|e| {
        fail(
            "stick_check_failed",
            format!("what was written doesn't read back: {e}"),
        )
    })?;
    unmounted.map_err(|e| {
        fail(
            "stick_write_failed",
            format!("checked, but not unmounted: {e}"),
        )
    })?;
    Ok(outcome)
}

/// The bytes in a cluster of the FAT on DEV, from its boot sector: each file
/// takes whole clusters.  None when DEV can't be read, or gives fewer than
/// 512 (it isn't a FAT).
pub fn cluster(sys: &Sys, dev: &str) -> Option<u64> {
    let boot = sys.open_dev(dev)?.read_exact_at(0, 512)?;
    let sector_bytes = u16::from_le_bytes([boot[11], boot[12]]);
    let cluster_sectors = boot[13];
    let bytes = u64::from(sector_bytes) * u64::from(cluster_sectors);
    (bytes >= 512).then_some(bytes)
}

/// S's copy of FOLDER's system.json, parsed, when its `.sha256` matches: for
/// the run's step 8 (`layouts_since` and `sequence`), and for what `stick
/// repair` says of it.
pub fn copy_of(sys: &Sys, s: &find::Stick, folder: &str) -> Option<Value> {
    let copy = held(sys, s, folder).filter(|copy| copy.sum_ok)?;
    bko_holt::json::parse(std::str::from_utf8(&copy.body).ok()?).ok()
}

/// A machine's system.json as a stick holds it.
pub struct Held {
    pub body: Vec<u8>,
    /// Its `.sha256` is there and matches.
    pub sum_ok: bool,
}

/// S's copy of FOLDER's system.json, whether its `.sha256` matches or not
/// (`stick_newer` goes by either): read off the config partition's device by
/// bko-holt's FAT reader, nothing mounted.  None when there is no copy that
/// can be read.
pub fn held(sys: &Sys, s: &find::Stick, folder: &str) -> Option<Held> {
    // autorewritten
    let device = sys.open_dev(&s.config_dev)?;
    let volume = bko_holt::fatfs::Volume::open(&device).ok()?;
    let read = |name: &str, max: u64| {
        let path = format!("{MACHINES}/{folder}/{name}");
        let file = volume.find(&path).ok()??;
        volume.read_file(&file, max).ok()
    };
    let body = read(write::SYSTEM, bko_holt::stick::SYSTEM_MAX)?;
    let sum_ok = read(write::SUM, SMALL_MAX)
        .is_some_and(|sum| bko_holt::stick::checksum_ok(&sum, &body) == Ok(true));
    Some(Held { body, sum_ok })
}

/// Whether S has a folder for the machine FOLDER, read off its device as
/// `held` reads.
pub fn has_folder(sys: &Sys, s: &find::Stick, folder: &str) -> bool {
    let entry = || {
        let device = sys.open_dev(&s.config_dev)?;
        let volume = bko_holt::fatfs::Volume::open(&device).ok()?;
        volume.find(&format!("{MACHINES}/{folder}")).ok()?
    };
    entry().is_some()
}

#[cfg(test)]
mod tests {
    use super::fixture::{self, BABBAGE, BadFat, Fixture, LOVELACE, NEW_ID, STICK_B, StickKind};
    use super::*;
    use crate::state::StickWrite;
    use bko_holt::json::parse;
    use bko_holt::testutil::Tree;

    #[test]
    fn the_paths_on_a_stick() {
        // autorewritten
        assert_eq!(
            [DIR, MACHINES, STICK_JSON, REPORTS],
            [
                "backotter",
                "backotter/machines",
                "backotter/stick.json",
                "backotter/reports",
            ]
        );
    }

    #[test]
    fn a_disks_path_is_taken_as_given() {
        let dev = "/dev/disk/by-id/usb-A";
        assert_eq!(Watched::new(None).resolve(dev), dev);
    }

    // ---- What was written, said and recorded

    const ANSWERS: [Answer; 4] = [
        Answer::Whole,
        Answer::WithoutLayout,
        Answer::RemoveOld,
        Answer::UpToDate,
    ];

    fn outcome(answer: Answer, stick_id: &str, sequence: Option<u64>) -> Outcome {
        Outcome {
            stick: "/dev/sdc".into(),
            stick_id: stick_id.into(),
            answer,
            sequence,
            lines: vec!["said".into()],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn only_a_stick_without_room_lacks_this_backup() {
        // autorewritten
        assert_eq!(
            ANSWERS.map(|a| (a.as_str(), a.holds_it())),
            [
                ("whole", true),
                ("without_layout", true),
                ("removed_old", false),
                ("up_to_date", true),
            ]
        );
    }

    #[test]
    fn the_line_of_each_answer() {
        // autorewritten
        let lines = |sequence| ANSWERS.map(|a| outcome(a, "aa", sequence).line());
        assert_eq!(
            lines(Some(4)),
            [
                "stick /dev/sdc: system.json written (sequence 4)",
                "stick /dev/sdc: system.json written without its disk layout (sequence 4)",
                "stick /dev/sdc: nothing fits; this machine's older copies were removed",
                "stick /dev/sdc: it holds this backup's system.json already (sequence 4)",
            ]
        );
        assert_eq!(
            lines(None),
            [
                "stick /dev/sdc: system.json written",
                "stick /dev/sdc: system.json written without its disk layout",
                "stick /dev/sdc: nothing fits; this machine's older copies were removed",
                "stick /dev/sdc: it holds this backup's system.json already",
            ]
        );
    }

    #[test]
    fn the_run_documents_member() {
        // autorewritten
        let mut o = outcome(Answer::WithoutLayout, "aa", Some(4));
        o.warnings = vec!["one".into(), "two".into()];
        let expected = r#"{"stick": "/dev/sdc", "stick_id": "aa", "answer": "without_layout",
            "sequence": 4, "warnings": ["one", "two"]}"#;
        // Compared as text: the members' order counts.
        let text = |json: &str| parse(json).unwrap().pretty();
        assert_eq!(o.to_json().pretty(), text(expected));

        let expected = r#"{"stick": "/dev/sdc", "stick_id": "aa", "answer": "removed_old",
            "sequence": null, "warnings": []}"#;
        let o = outcome(Answer::RemoveOld, "aa", None);
        assert_eq!(o.to_json().pretty(), text(expected));
    }

    #[test]
    fn sticks_json_has_each_stick_once() {
        // autorewritten
        // B and C each differ from A in one digit, the first or the last.
        const A: &str = "a1111111-2222-4333-8444-555555555555";
        const B: &str = "b1111111-2222-4333-8444-555555555555";
        const C: &str = "a1111111-2222-4333-8444-555555555556";
        const THEN: &str = "2026-12-01T00:00:00Z";
        const NOW: &str = "2026-12-21T10:20:30Z";
        let entry = |id: &str, written: &str, sequence| StickWrite {
            stick_id: id.into(),
            written: written.into(),
            sequence,
        };
        let [a, b] = [entry(A, THEN, 3), entry(B, THEN, 4)];
        let was = [a.clone(), b.clone()];
        let after = |answer, id, sequence| recorded(&was, &outcome(answer, id, sequence), NOW);

        for answer in [Answer::Whole, Answer::WithoutLayout, Answer::UpToDate] {
            // Known: replaced where it was, by a lower number too.
            let b_now = entry(B, NOW, 1);
            assert_eq!(after(answer.clone(), B, Some(1)), [a.clone(), b_now]);
            // New: added at the end.
            let c_now = entry(C, NOW, 1);
            assert_eq!(after(answer, C, Some(1)), [a.clone(), b.clone(), c_now]);
        }
        // Known by its ID in any case, which is recorded as the stick has it.
        let capitals = A.to_uppercase();
        for (listed, id) in [(A, capitals.as_str()), (&capitals, A)] {
            let list = [entry(listed, THEN, 3), b.clone()];
            let now = recorded(&list, &outcome(Answer::Whole, id, Some(7)), NOW);
            assert_eq!(now, [entry(id, NOW, 7), b.clone()]);
        }
        // Listed twice: the first is replaced.
        let twice = recorded(
            &[b.clone(), b.clone()],
            &outcome(Answer::Whole, B, Some(7)),
            NOW,
        );
        assert_eq!(twice, [entry(B, NOW, 7), b.clone()]);
        // No copy on the stick, or one without a number: nothing recorded.
        for id in [A, C] {
            assert_eq!(after(Answer::RemoveOld, id, Some(7)), was);
            assert_eq!(after(Answer::Whole, id, None), was);
        }
    }

    // ---- The update

    /// The calls a whole update makes to the machine, but for those of
    /// `write::write` (its own tests have them).
    const CALLS: [&str; 6] = [
        "marker /dev/sdc1",
        "claim /dev/sdc3 8:35",
        "mount /dev/sdc3 rw",
        "unmount",
        "mount /dev/sdc3 ro",
        "unmount",
    ];
    // Some of them, by their place there.
    const CLAIM: usize = 1;
    const MOUNT_RW: usize = 2;
    const UNMOUNT_RW: usize = 3;
    const MOUNT_RO: usize = 4;
    const UNMOUNT_RO: usize = 5;

    /// A machine with one USB stick, never written, that writes down the
    /// calls made to it; the one at the place FAILS fails.  What it mounts is
    /// at `mounted_at` until the unmount.
    struct Watched {
        fx: Fixture,
        calls: Vec<String>,
        fails: Option<usize>,
    }

    impl Watched {
        fn new(fails: Option<usize>) -> Self {
            Watched {
                fx: Fixture::with_stick("sdc", StickKind::Usb),
                calls: Vec::new(),
                fails,
            }
        }

        fn mounted_at(&self) -> PathBuf {
            self.fx.tree.p("/mounted")
        }

        fn called(&mut self, call: String) -> Result<(), String> {
            let place = self.calls.len();
            self.calls.push(call);
            if self.fails == Some(place) {
                return Err("no luck".into());
            }
            Ok(())
        }

        /// `update` of the stick S with TEXT, lovelace's system.json.
        fn update(&mut self, s: &find::Stick, text: &str, stop: bool) -> Result<Outcome, Stop> {
            let w = ToWrite {
                text,
                doc: &parse(text).unwrap(),
                folder: LOVELACE,
            };
            update(self, s, &w, Some(&AtomicBool::new(stop)))
        }
    }

    impl Media for Watched {
        fn sys(&self) -> &Sys {
            self.fx.sys()
        }
        fn marker(&mut self, dev: &str) -> Result<Option<String>, String> {
            self.called(format!("marker {dev}"))?;
            self.fx.marker(dev)
        }
        fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String> {
            self.called(format!("claim {dev} {devno}"))
        }
        fn mount(&mut self, dev: &str, rw: bool) -> Result<PathBuf, String> {
            self.called(format!("mount {dev} {}", if rw { "rw" } else { "ro" }))?;
            let at = self.mounted_at();
            std::os::unix::fs::symlink(self.fx.mount(dev, rw)?, &at).unwrap();
            Ok(at)
        }
        fn unmount(&mut self) -> Result<(), String> {
            // One that fails is detached all the same.
            std::fs::remove_file(self.mounted_at()).unwrap();
            self.fx.unmount()?;
            self.called("unmount".into())
        }
        fn free(&self, at: &Path) -> Option<u64> {
            self.fx.free(at)
        }
        fn new_uuid(&mut self) -> Result<String, String> {
            self.fx.new_uuid()
        }
        fn fsck(&mut self, _: &str, _: bool) -> Result<i32, String> {
            unreachable!("not update's")
        }
        fn mkfs(&mut self, _: &str, _: &str, _: &str) -> Result<(), String> {
            unreachable!("not update's")
        }
        fn confirm(&mut self, _: &str, _: &str) -> bool {
            unreachable!("not update's")
        }
    }

    /// The path of lovelace's file NAME on the config partition.
    fn ours(name: &str) -> String {
        format!("backotter/machines/{LOVELACE}/{name}")
    }

    /// `sha256sum`'s line for a system.json that holds BODY.
    fn sum(body: &[u8]) -> String {
        format!("{}  system.json\n", bko_holt::bytes::sha256_hex(body))
    }

    #[test]
    fn a_stop_has_its_exit_status_code_and_words() {
        assert_eq!(failed("c", 7), Stop::new(Exit::Failed, "c", "7"));
        assert_eq!(refused("c", "why"), Stop::new(Exit::Refused, "c", "why"));
    }

    #[test]
    fn a_stick_is_written_then_checked_read_only() {
        // autorewritten
        let mut m = Watched::new(None);
        let s = m.fx.the_stick();
        let text = fixture::system(7, "");
        let o = m.update(&s, &text, false).unwrap();
        assert_eq!(
            o,
            Outcome {
                stick: s.words(),
                stick_id: NEW_ID.into(),
                answer: Answer::Whole,
                sequence: Some(7),
                lines: Vec::new(),
                warnings: Vec::new(),
            }
        );
        assert_eq!(m.calls, CALLS);
        let files = m.fx.files("sdc");
        assert_eq!(files[&ours("system.json")], text.as_bytes());
        assert_eq!(
            files[&ours("system.json.sha256")],
            sum(text.as_bytes()).as_bytes()
        );
    }

    #[test]
    fn a_stick_that_changed_is_not_mounted() {
        // autorewritten
        let text = fixture::system(7, "");
        // Another stick of the same image in its place.
        let mut m = Watched::new(None);
        let s = m.fx.the_stick();
        m.fx.set_stick_id("sdc", Some(STICK_B));
        let e = m.update(&s, &text, false).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"));
        assert_eq!(m.calls, CALLS[..CLAIM]);

        let mut m = Watched::new(Some(CLAIM));
        let s = m.fx.the_stick();
        let e = m.update(&s, &text, false).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "in_use"));
        assert_eq!(m.calls, CALLS[..=CLAIM]);

        // It no longer passes, though `stick repair` would take it.
        let mut m = Watched::new(None);
        let s = m.fx.the_stick();
        m.fx.bad_fat("sdc", BadFat::NoStickJson);
        let e = m.update(&s, &text, false).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "reformatted"));
        assert_eq!(m.calls, CALLS[..CLAIM]);
    }

    #[test]
    fn a_mount_or_unmount_that_fails_is_the_last_call() {
        // autorewritten
        let cases = [
            (MOUNT_RW, "stick_mount_failed", "no luck"),
            (
                UNMOUNT_RW,
                "stick_write_failed",
                "written, but the partition couldn't be unmounted to check it (no luck); `bko-backup stick` again",
            ),
            (
                MOUNT_RO,
                "stick_check_failed",
                "written, but not mounted again to check it: no luck",
            ),
            (
                UNMOUNT_RO,
                "stick_write_failed",
                "checked, but not unmounted: no luck",
            ),
        ];
        for (place, code, why) in cases {
            let mut m = Watched::new(Some(place));
            let s = m.fx.the_stick();
            let e = m.update(&s, &fixture::system(7, ""), false).unwrap_err();
            assert_eq!(e, failed(code, format!("{}: {why}", s.words())));
            assert_eq!(m.calls, CALLS[..=place]);
        }
    }

    #[test]
    fn a_failed_write_is_unmounted_and_not_checked() {
        // autorewritten
        let theirs = fixture::system(5, "").replace(LOVELACE, BABBAGE);
        let later = fixture::system(8, "");
        // The system.json there, STOP, and how the write of backup 7 ends.
        let cases = [
            (None, true, (Exit::Failed, "interrupted")),
            (Some(theirs), false, (Exit::Refused, "stick_other_machine")),
            (Some(later), false, (Exit::Refused, "stick_newer")),
        ];
        for (there, stop, ends) in cases {
            // The write's own error is given, whatever the unmount says.
            for fails in [None, Some(UNMOUNT_RW)] {
                let mut m = Watched::new(fails);
                if let Some(text) = &there {
                    m.fx.put("sdc", &ours("system.json"), text.as_bytes());
                }
                let s = m.fx.the_stick();
                let before = m.fx.files("sdc");
                let e = m.update(&s, &fixture::system(7, ""), stop).unwrap_err();
                assert_eq!((e.exit, e.code), ends);
                assert_eq!(m.calls, CALLS[..=UNMOUNT_RW]);
                assert_eq!(m.fx.files("sdc"), before);
            }
        }
    }

    #[test]
    fn every_answer_is_checked() {
        // autorewritten
        let text = fixture::system(7, &fixture::layout_of(200_000));
        // Whether the stick holds TEXT already, its free bytes, the answer,
        // and what the check says of another system.json there.
        let differs = "isn't what was written";
        let cases = [
            (false, 200 << 20, Answer::Whole, differs),
            (false, 120_000, Answer::WithoutLayout, differs),
            (true, 200 << 20, Answer::UpToDate, differs),
            (false, 0, Answer::RemoveOld, "is still there"),
        ];
        for (there, free, answer, why) in cases {
            let machine = |fails| {
                let mut m = Watched::new(fails);
                m.fx.free = free;
                if there {
                    let sum = sum(text.as_bytes());
                    m.fx.put("sdc", &ours("system.json"), text.as_bytes());
                    m.fx.put("sdc", &ours("system.json.sha256"), sum.as_bytes());
                }
                m
            };
            let mut m = machine(None);
            let s = m.fx.the_stick();
            assert_eq!(m.update(&s, &text, false).unwrap().answer, answer);
            assert_eq!(m.calls, CALLS);

            // The stick doesn't keep what was written to it.  The check's own
            // error is given, whatever the unmount says.
            let mut m = machine(Some(UNMOUNT_RO));
            let s = m.fx.the_stick();
            m.fx.after_unmount = Some(Box::new(|fx| fx.put("sdc", &ours("system.json"), b"{}")));
            let e = m.update(&s, &text, false).unwrap_err();
            let why = format!(
                "{}: what was written doesn't read back: {} {why}",
                s.words(),
                ours("system.json")
            );
            assert_eq!(e, failed("stick_check_failed", why));
            assert_eq!(m.calls, CALLS);
        }
    }

    // ---- What a stick holds, nothing mounted

    #[test]
    fn a_cluster_is_its_sectors_bytes() {
        // autorewritten
        let tree = Tree::new("bko-backup-cluster");
        let sys = Sys::sysroot(tree.root(), true);
        let of = |sector_bytes: u16, cluster_sectors: u8| {
            let mut boot = [0xff; 512];
            boot[11..13].copy_from_slice(&sector_bytes.to_le_bytes());
            boot[13] = cluster_sectors;
            tree.file("/dev/sdc3", boot);
            cluster(&sys, "/dev/sdc3")
        };
        assert_eq!(of(512, 1), Some(512));
        assert_eq!(of(512, 4), Some(2048));
        assert_eq!(of(4096, 128), Some(512 << 10));
        assert_eq!(of(520, 1), Some(520), "both bytes of the sector's size");
        // No FAT's: too small.
        assert_eq!(of(511, 1), None);
        assert_eq!(of(512, 0), None);
        // Half a boot sector, or no device.
        tree.file("/dev/sdc3", [2; 511]);
        assert_eq!(cluster(&sys, "/dev/sdc3"), None);
        assert_eq!(cluster(&sys, "/dev/sdd3"), None);
    }

    #[test]
    fn a_copy_counts_only_with_its_sum() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        let s = fx.the_stick();
        // `held`'s body and whether its sum matches, then `copy_of`'s document.
        let read = |fx: &Fixture| {
            let copy = held(fx.sys(), &s, LOVELACE).map(|copy| (copy.body, copy.sum_ok));
            (copy, copy_of(fx.sys(), &s, LOVELACE))
        };
        assert_eq!(read(&fx), (None, None));

        // Bigger than a small file may be.
        let text = fixture::system(7, &fixture::layout_of(100_000));
        let body = text.as_bytes().to_vec();
        let unproven = (Some((body.clone(), false)), None);
        let proven = (Some((body.clone(), true)), parse(&text).ok());
        fx.put("sdc", &ours("system.json"), &body);
        assert!(read(&fx) == unproven, "no sum");
        let padded = |bytes: usize| {
            let line = sum(&body);
            let spaces = " ".repeat(bytes - line.len());
            line + &spaces
        };
        for (sum, expected) in [
            (sum(b"{}"), &unproven),
            ("no sum's line".into(), &unproven),
            (sum(&body), &proven),
            // The biggest sum that is read, and a byte more.
            (padded(64 << 10), &proven),
            (padded((64 << 10) + 1), &unproven),
        ] {
            fx.put("sdc", &ours("system.json.sha256"), sum.as_bytes());
            assert!(read(&fx) == *expected, "{} bytes", sum.len());
        }

        // Its sum matches, and it is no JSON, or no UTF-8 (JSON but for that).
        for body in [b"{".as_slice(), b"\"\xff\""] {
            fx.put("sdc", &ours("system.json"), body);
            fx.put("sdc", &ours("system.json.sha256"), sum(body).as_bytes());
            assert_eq!(read(&fx), (Some((body.to_vec(), true)), None));
        }
        fx.remove("sdc", &ours("system.json"));
        assert_eq!(read(&fx), (None, None), "a sum alone");
        // Listed, but a folder: it can't be read.
        fx.put("sdc", &ours("system.json/x"), b"");
        assert_eq!(read(&fx), (None, None), "a folder");
    }

    #[test]
    fn a_machines_folder_on_a_stick() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
        let mut s = fx.the_stick();
        // Which of the two machines have a folder, and which a copy.
        let machines = |fx: &Fixture, s: &find::Stick| {
            [LOVELACE, BABBAGE].map(|id| {
                let copy = held(fx.sys(), s, id);
                (has_folder(fx.sys(), s, id), copy.is_some())
            })
        };
        let none = [(false, false); 2];
        assert_eq!(machines(&fx, &s), none);
        fx.put("sdc", &ours("system.json"), b"{}");
        assert_eq!(machines(&fx, &s), [(true, true), (false, false)]);
        assert!(fx.mounts().is_empty());

        // Another partition, one that isn't there, then no FAT.
        fx.add_stick("sdd", StickKind::Usb, Some(STICK_B));
        for dev in ["/dev/sdd3", "/dev/sdx3"] {
            s.config_dev = dev.into();
            assert_eq!(machines(&fx, &s), none, "{dev}");
        }
        s.config_dev = "/dev/sdc3".into();
        fx.bad_fat("sdc", BadFat::NotFat);
        assert_eq!(machines(&fx, &s), none);

        // An empty folder is one too.
        fx.put("sdd", &ours("system.json"), b"{}");
        fx.remove("sdd", &ours("system.json"));
        s.config_dev = "/dev/sdd3".into();
        assert_eq!(machines(&fx, &s), [(true, false), (false, false)]);
    }
}
