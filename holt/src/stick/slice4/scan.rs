//! The backups on slice 4 for bko-rescue's list: `bko-holt store scan` and
//! `release` on the FreeBSD stick (docs/design/freebsd-stick-backup.md,
//! section 1, "Restoring").  The list's own part is `crate::backupstore`'s;
//! this finds slice 4 with `BootStick`, by its place on the disk the stick
//! was started from and never by its name, and mounts it.
//!
//! Nothing here writes to a disk: every mount is read-only, and no `fsck` runs
//! first (UFS mounts read-only as a power cut left it, and rustic-bko checks
//! what it reads by its hashes).  Backups from before a new image was written
//! over the stick have no table entry until the next backup: they are read
//! through a gnop(4) device of their place, which only this system's memory
//! knows.
//!
//! The screen and the serial port each run a bko-rescue, and FreeBSD mounts a
//! device once only: a second scan gets a nullfs mount of the first one's.
//! The backup needs slice 4 for itself.  A scan refuses while one runs, and
//! `release --all` puts the scans' mounts away before one, but not those that
//! a restore reads (`backupstore::scan::KEPT`).

use super::{BootStick, NAME, Refusal, SECTOR, START, State, mounts};
use crate::backupstore::scan::{Disk, FileSystem, Host, Mount};
use crate::other::Family;
use crate::source::freebsd;
use crate::source::host::{Host as _, RealHost};
use crate::sys::{self, Sys};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where scans mount: /var is in memory on the stick.
pub const ROOT: &str = "/var/run/bko-store";
/// The lock a backup holds from its start to its end (`super::super::backup`).
const BACKUP_LOCK: &str = "/var/run/bko-holt/stick-backup.lock";
const LIMIT: Duration = Duration::from_secs(120);

/// The lock is held: by a backup, or by the other console's look, which can
/// take a while on a slow stick.
pub(super) const BUSY: &str = "a backup to this stick, or another look for backups, is running on another console: look again when it has ended";
/// Partition 4 is in the table, and nothing in it can be recognised: a run
/// that was stopped before it made the file system, or damaged backups.
const UNREADABLE: &str = "bko-holt can't tell what is on partition 4 of this stick\npartition 4 can't be read; it may hold backups: if this stick had backups, don't type YES";

/// The stick, for `backupstore::scan`.
pub struct StickHost {
    sys: Sys,
    root: PathBuf,
}

/// Why slice 4 can't be read, for the person who wants to restore: the
/// backup's words speak of writing.  The last line is what bko-rescue shows,
/// cut at 120 characters.
pub(super) fn words(r: &Refusal) -> String {
    let short = match r.code {
        "two_sticks" => {
            "two BackOtter sticks are plugged in: take the other one out, and look again"
        }
        "damaged" | "unreadable" => {
            "partition 4 of this stick is damaged or can't be read, and BackOtter can't repair it"
        }
        "foreign" if r.why.contains(super::LINUX_BACKUPS) => {
            "the backups on this stick are a Linux BackOtter stick's: the FreeBSD stick can't read them"
        }
        "foreign" => "what is in partition 4's place on this stick isn't BackOtter's backups",
        "other_stick" => "partition 4 of this stick belongs to another stick",
        _ => return r.why.clone(),
    };
    format!("{}\n{short}", r.why)
}

fn last_line(s: &str) -> String {
    let l = s.lines().map(str::trim).rfind(|l| !l.is_empty());
    l.unwrap_or("it failed without a word").to_string()
}

impl StickHost {
    /// Its scans mount under ROOT (`ROOT`, but for tests).
    pub fn new(sys: Sys, root: &Path) -> Self {
        let root = root.to_path_buf();
        Self { sys, root }
    }

    fn all(&self) -> Result<Vec<crate::mounts::FstabEntry>, String> {
        mounts(&self.sys).ok_or_else(|| "`mount -p` gives no answer".into())
    }

    fn command(&self, prog: &str, args: &[&str]) -> Result<(), String> {
        match self.sys.run_said(prog, args, LIMIT) {
            Some((0, _)) => Ok(()),
            Some((_, e)) => Err(format!("{prog}: {}", last_line(&e))),
            None => Err(format!("{prog} gave no answer")),
        }
    }

    /// The mounts of DEVICE that scans made: its own, and the nullfs ones of
    /// it.
    fn scans(&self, device: &str) -> Result<Vec<Mount>, String> {
        let all = self.all()?;
        let ours = |at: &str| Path::new(at).starts_with(&self.root);
        let first: Vec<&str> = all
            .iter()
            .filter(|m| m.spec == device && ours(&m.file))
            .map(|m| m.file.as_str())
            .collect();
        Ok(all
            .iter()
            .filter(|m| ours(&m.file) && (m.spec == device || first.contains(&m.spec.as_str())))
            .map(mount_of)
            .collect())
    }

    /// The device of slice 4's place, made where the table doesn't name it.
    fn device(&self, device: &str) -> Result<(), String> {
        let Some(disk) = nop_disk(device) else {
            return Ok(());
        };
        if self.sys.exists(device) {
            return Ok(());
        }
        // (There already, or built in: `gnop create` says when not.)
        let _ = self.sys.run_said("kldload", &["-n", "geom_nop"], LIMIT);
        let stick = BootStick::find(&self.sys).map_err(|r| words(&r))?;
        if stick.node() != disk {
            return Err(format!("the stick is {} now", stick.node()));
        }
        let plan = stick.look(&self.sys, false).map_err(|r| words(&r))?;
        let (from, size) = (START * SECTOR, plan.slice_bytes());
        self.command(
            "gnop",
            &[
                "create",
                "-o",
                &from.to_string(),
                "-s",
                &size.to_string(),
                disk,
            ],
        )
    }
}

/// The disk of a gnop device: da0 of /dev/da0.nop.
fn nop_disk(device: &str) -> Option<&str> {
    device.strip_prefix("/dev/")?.strip_suffix(".nop")
}

fn mount_of(m: &crate::mounts::FstabEntry) -> Mount {
    Mount {
        at: m.file.as_str().into(),
        read_only: Some(m.options.split(',').any(|o| o == "ro")),
    }
}

impl Host for StickHost {
    fn scan_root(&self) -> PathBuf {
        self.root.clone()
    }

    fn file_systems(&mut self) -> Result<Vec<FileSystem>, String> {
        let sys = &self.sys;
        let stick = match BootStick::find(sys) {
            Ok(s) => s,
            // Not a system started from the stick: it has no slice 4.
            Err(r) if matches!(r.code, "no_stick" | "not_root") => return Ok(Vec::new()),
            Err(r) => return Err(words(&r)),
        };
        let disk = Disk {
            name: format!("/dev/{}", stick.node()),
            model: stick.disk.model.clone(),
            serial: stick.disk.serial.clone(),
            size_bytes: Some(stick.disk.size),
            tran: Some("usb".into()),
        };
        let here = |device: String, mounts: Vec<Mount>| {
            vec![FileSystem {
                device,
                fstype: "ufs".into(),
                label: Some(NAME.into()),
                uuid: None,
                mounts,
                disk,
            }]
        };
        let (entry, nop) = (
            format!("/dev/{}", stick.slice(4)),
            format!("/dev/{}.nop", stick.node()),
        );
        // Mounted by a scan already: that one has looked at it, and `look`
        // refuses what is mounted.
        for d in [&entry, &nop] {
            let there = self.scans(d)?;
            if !there.is_empty() {
                return Ok(here(d.clone(), there));
            }
        }
        let plan = match stick.look(sys, false) {
            Ok(p) => p,
            // It can't have backups.
            Err(r) if r.code == "too_small" => return Ok(Vec::new()),
            Err(r) => return Err(words(&r)),
        };
        Ok(match plan.state() {
            State::Ours => here(entry, Vec::new()),
            State::Older => here(if plan.entry { entry } else { nop }, Vec::new()),
            // Its file system can't be recognised: never "no backups" (N13).
            State::Stopped if plan.inodes.is_none() => return Err(UNREADABLE.into()),
            // An empty file system; or no partition 4, and nothing in its
            // place that is known (damaged backups under a new image are
            // taken for that too: stick-promises.md, N11).
            State::None | State::Stopped => Vec::new(),
            State::Damaged(_) | State::Foreign(_) => Vec::new(),
        })
    }

    fn mount_ro(&mut self, fs: &FileSystem, at: &Path) -> Result<(), String> {
        let at = at.to_str().ok_or("its folder's name isn't text")?;
        let first = self
            .all()?
            .into_iter()
            .find(|m| m.spec == fs.device && Path::new(&m.file).starts_with(&self.root));
        if let Some(m) = first {
            return self.command("mount", &["-t", "nullfs", "-o", "ro", &m.file, at]);
        }
        self.device(&fs.device)?;
        self.command(
            "mount",
            &["-t", "ufs", "-o", "ro,noatime,nosuid", &fs.device, at],
        )
    }

    fn unmount(&mut self, at: &Path) -> Result<(), String> {
        let at = at.to_str().ok_or("its folder's name isn't text")?;
        let all = self.all()?;
        if all.iter().any(|m| m.vfstype == "nullfs" && m.spec == at) {
            return Err("another console's bko-rescue reads it too".into());
        }
        super::tasks::umount(&self.sys, at)?;
        let was = all.iter().rfind(|m| m.file == at).map(|m| m.spec.clone());
        let Some(disk) = was.as_deref().and_then(nop_disk) else {
            return Ok(());
        };
        let left = self.all()?;
        if !left.iter().any(|m| Some(&m.spec) == was.as_ref()) {
            // (Left behind it does no harm: the next one uses it, and a
            // backup takes it away.)
            let _ = self.command("gnop", &["destroy", &format!("{disk}.nop")]);
        }
        Ok(())
    }

    fn mounts(&mut self) -> Result<Vec<Mount>, String> {
        Ok(self.all()?.iter().map(mount_of).collect())
    }
}

/// `bko-holt store ARGS` on `FreeBSD`: its exit status.
pub fn main(args: &[String]) -> u8 {
    use crate::backupstore::cmd::run;
    let is = |w: &str| args.first().is_some_and(|a| a == w);
    if Family::current() != Some(Family::FreeBsd)
        || !(is("scan") || is("release"))
        || args.iter().any(|a| a == "--file-systems")
    {
        return run(args, None);
    }
    let no = |why: &str| {
        eprintln!("bko-holt store: {why}");
        1
    };
    let mut stick = StickHost::new(Sys::host(), Path::new(ROOT));
    // A backup writes slice 4, and a look at it in the middle would get in its
    // way.  (`release` unmounts what is there already: no need to wait.)
    let lock = if is("scan") && sys::euid() == 0 {
        let host = RealHost {
            log_path: freebsd::LOG.into(),
        };
        match host
            .mkdir(freebsd::RUN_DIR)
            .and_then(|()| host.lock(BACKUP_LOCK))
        {
            Ok(Some(l)) => Some(l),
            Ok(None) => {
                return no(BUSY);
            }
            Err(e) => return no(&e),
        }
    } else {
        None
    };
    let code = run(args, Some(&mut stick));
    drop(lock);
    code
}
