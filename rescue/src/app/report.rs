//! The bug report (rescue-screens.md, "The bug report"): `r` or
//! < Report > on any help screen runs `bko-holt report-bug`, and "Report
//! saved" says where the report is.
//!
//! - It is redacted.  What bko-holt can't know to take out (the password
//!   hint, the address and the key file's path the user typed) goes to it
//!   in a `--strip-file`, never on its command line; without that file no
//!   report is made.
//! - < Advanced > makes a second one that isn't redacted, only after a
//!   typed YES, beside the first as `...-UNREDACTED.txt`.
//! - A report is made in RAM (`/run/bko-rescue/reports/`, a 0700
//!   directory of ours), then copied to the stick's BACKOTTER partition as
//!   `backotter/reports/bko-report-YYYYMMDD-HHMMSS.txt` (UTC).  That is
//!   mounted read-write for this only, at a new directory in the
//!   session's, synced, and unmounted.  With no partition, a mount that
//!   fails, too little room there, or a dry run (`DRY_RUN_TO_STICK`) it
//!   stays in RAM, and the screen says it's lost at power off.  With the
//!   stick gone, a copy waits for it (docs/design/rescue-ram.md, R5c;
//!   pending.rs).
//! - The stick keeps the REPORTS_KEPT newest reports, each with its
//!   `-UNREDACTED` twin as one pair; older ones go after a new one is
//!   written, as the restore logs do.  A save that would leave the
//!   partition under REPORT_ROOM_MIN free is refused (holt-json.md's open
//!   question 17): the report stays in RAM, and the screen says to copy
//!   the other reports off.
//! - A report whose stamp isn't later than every other pair on the stick
//!   removes nothing (open question 20): a clock is wrong, this computer's
//!   or the one that saved the later pair, and "newest" can't be told.
//!   "Report saved" says so.  The floor still holds, so a pair stamped in
//!   the future stops the removal until it is copied off.  Restore logs
//!   keep the same rule (open question 26: restore.rs's `logs_to_remove`).
//! - The QR code of the mock (open question 4: version 2's quiet zone and
//!   GitHub's upper-case path untested) isn't drawn: the text is shown
//!   full width, as the mock does where there are no half-blocks.
//! - Nothing is sent from the stick: it only saves files.

use std::ffi::OsString;
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::term::profile::Os;
use crate::text::{cap, Clean};
use crate::ui::{Answer, Button, Chrome, Input, Message, TextView};

use super::holt_args::HoltCmd;
use super::restore::{LOGS_KEPT, LOG_GZ_MAX};
use super::strings as s;
use super::sys::{self, Cmd};
use super::{time, wait, App, Go};

/// Whether a dry run writes its reports to the stick's partition: no, so
/// a dry run writes nothing at all but RAM (a default taken: the dry
/// run's "nothing will be written" is about disks, but the stick is one).
pub const DRY_RUN_TO_STICK: bool = false;

/// Where on the partition reports go (stick-config.md's layout gains it:
/// rescue-screens.md's open question 9).
pub const REPORTS: &str = "backotter/reports";

/// How many reports the stick keeps, each with its `-UNREDACTED` twin as
/// one pair (holt-json.md's open question 17; bko-holt's stick.rs has the
/// same, for room_check's words).
pub const REPORTS_KEPT: usize = 5;

/// The most of one file copied to the stick (a report, its twin or a
/// restore log): a bigger one isn't copied, and stays in RAM.
pub const REPORT_MAX: u64 = 64 * 1024 * 1024;

/// The room a report's save must leave free on the partition: a machine's
/// restore logs, LOGS_KEPT of LOG_GZ_MAX and the one being written
/// (bko-holt's LOG_MAX x (LOGS_KEPT + 1), as stick.rs's room_check keeps for
/// each machine): 22 MiB.
pub const REPORT_ROOM_MIN: u64 = LOG_GZ_MAX * (LOGS_KEPT as u64 + 1);

/// How long report-bug may take: it runs `bko-holt dump` and plans.  On a
/// machine with imported ZFS pools the dump goes through every dataset up to
/// five times, each with 10 minutes (holt's report/zfs.rs, WALK_LIMIT), and
/// a report that says zfs hangs is wanted, not one killed first: those five,
/// and 10 minutes for the rest.
pub const REPORT_MS: u64 = (ZFS_WALKS * 600 + 600) * 1000;

/// The most zfs commands of WALK_LIMIT one dump runs one after another:
/// report/zfs.rs's zfs_list (three where zfs lacks a column) and
/// zfs_datasets' two.
const ZFS_WALKS: u64 = 5;

/// The most of a report the View it screen reads.
pub const VIEW_MAX: usize = 4 * 1024 * 1024;

/// Each platform's mount of the FAT partition DEV at DIR, and its unmount
/// (*Check* each on the images: RT13's boot-test runs a report).
pub fn mount_argv(os: Os, dev: &str, dir: &Path) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let mount: &[&str] = match os {
        Os::Linux => &["mount", "-t", "vfat", "-o", "rw,nosuid,nodev,noexec"],
        Os::FreeBsd | Os::DragonFly => &["mount_msdosfs"],
        Os::NetBsd | Os::OpenBsd => &["mount_msdos"],
        Os::Illumos => &["mount", "-F", "pcfs"],
        Os::Haiku => &["mount", "-t", "fat"],
        Os::MacOs => &["mount", "-t", "msdos"],
    };
    let umount = if os == Os::Haiku { "unmount" } else { "umount" };
    let dir = dir.display().to_string();
    let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect();
    (argv(&[mount, &[dev, &dir]].concat()), argv(&[umount, &dir]))
}

/// Whether D, a device path bko-holt named, is plain enough to mount.
pub(crate) fn plain_dev(d: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/_-.,".contains(&b);
    d.starts_with("/dev/") && !d.contains("..") && d.bytes().all(plain)
}

/// Run ARGV (a mount or an unmount), at most a minute: its first line of
/// standard error when it fails.
pub(crate) fn run_argv(app: &mut App, argv: &[String]) -> Result<(), String> {
    // autorewritten
    let Some(prog) = app.sys.which(&argv[0]) else { return Err(format!("{} isn't here", argv[0])) };
    let mut cmd = Cmd::new(&prog, argv[1..].iter().map(OsString::from).collect());
    cmd.timeout_ms = 60_000;
    let out = wait(app.sys.start(cmd), &mut *app.sys);
    if out.code == Some(0) {
        return Ok(());
    }
    let said = out.stderr_text();
    Err(Clean::line(said.lines().next().unwrap_or("it failed"), cap::LOG_LINE).as_str().to_string())
}

impl App {
    /// Copy the report FILE into `backotter/reports` on the config
    /// partition, if the room it leaves allows, then remove the reports
    /// beyond the newest REPORTS_KEPT (`save_report`): its path there and
    /// what went, or why it isn't there.
    pub(crate) fn save_to_stick(&mut self, file: &Path) -> Result<(String, Pruned), String> {
        self.save_with(file, REPORTS, |sys, mnt, name| save_report(file, &mnt.join(REPORTS), name, sys.room(mnt)))
    }

    /// Copy FILE into REL on the config partition; with KEEP, then remove
    /// the restore logs there beyond the newest KEEP (stick-config.md,
    /// "Restore logs"), unless a clock looks wrong (holt-json.md's open
    /// question 26).  Its path there and what went, or why it isn't there.
    pub(crate) fn save_to_stick_dir(&mut self, file: &Path, rel: &str, keep: Option<usize>) -> Result<(String, Pruned), String> {
        self.save_with(file, rel, |_, mnt, name| {
            let dir = mnt.join(rel);
            copy_in(file, &dir, name).map_err(|e| e.to_string())?;
            Ok(keep.map(|k| super::restore::prune(&dir, k, name)).unwrap_or_default())
        })
    }

    /// Run WRITE, which puts FILE into REL, with the config partition
    /// mounted read-write for this only: it is given the mount point and
    /// FILE's name.  FILE's path on the partition and what WRITE removed,
    /// or why it isn't there.  A dry run mounts nothing; nor does a save
    /// with the stick gone, whose copy waits in RAM (`keep_pending`).
    fn save_with<W>(&mut self, file: &Path, rel: &str, write: W) -> Result<(String, Pruned), String>
    where
        W: FnOnce(&dyn sys::Sys, &Path, &str) -> Result<Pruned, String>,
    {
        // autorewritten
        if self.opts.dry_run && !DRY_RUN_TO_STICK {
            return Err(s::REPORT_DRY_RUN.to_string());
        }
        if self.stick_gone() {
            return Err(self.keep_pending(file, rel));
        }
        let dev = self.stick.as_ref().and_then(|st| st.dev.clone()).filter(|d| plain_dev(d)).ok_or("this stick has no BACKOTTER partition here")?;
        let name = file.file_name().and_then(|n| n.to_str()).ok_or("no name")?;
        let mnt = self.session.path("mnt");
        sys::own_dir(&mnt, None).map_err(|e| e.to_string())?;
        let (mount, umount) = mount_argv(self.wh.os, &dev, &mnt);
        run_argv(self, &mount)?;
        // Unmounted however the write went; the write's failure is the one
        // to tell when both fail.
        let written = write(&*self.sys, &mnt, name);
        let unmounted = run_argv(self, &umount);
        let _ = fs::remove_dir(&mnt);
        let pruned = written?;
        unmounted?;
        Ok((format!("{rel}/{name}"), pruned))
    }

    /// Whether the stick this system was started from is gone, so nothing
    /// can be saved to it (docs/design/rescue-ram.md, R5c).  Any of:
    ///
    /// - Its config was read from the copy made at boot.
    /// - It was read from the stick when bko-rescue started (it starts at
    ///   boot, the stick in), and the stick's partition is gone since, on
    ///   the Linux image that made that copy: run from RAM, the stick
    ///   pulled.
    /// - On Linux, copy or not, the partition now at its device isn't the
    ///   one read at start (L4): the stick was pulled and another disk took
    ///   its name, which is never written.
    fn stick_gone(&self) -> bool {
        // autorewritten
        let Some(st) = &self.stick else { return false };
        if st.from_ram_copy {
            return true;
        }
        let Some(dev) = st.dev.as_deref().map(Path::new).filter(|_| self.wh.os == Os::Linux) else { return false };
        if !self.sys.exists(dev) {
            return self.sys.exists(Path::new(sys::RAM_COPY_SOURCE));
        }
        // With no identity read at start (`Stick::fat_id`), nothing to check.
        st.fat_id.as_ref().is_some_and(|at_start| !self.is_still(dev, at_start))
    }

    /// Whether the partition at DEV has the FAT serial and a label of
    /// AT_START, or its serial alone where that has no label.  False when
    /// it can't be read now.
    fn is_still(&self, dev: &Path, at_start: &super::pending::FatId) -> bool {
        self.sys.fat_id(dev).is_some_and(|now| {
            now.serial.eq_ignore_ascii_case(&at_start.serial) && (at_start.labels.is_empty() || at_start.labels.iter().any(|l| now.has_label(l)))
        })
    }

    /// The stick is gone (`stick_gone`): a copy of FILE waits in RAM until
    /// the stick is back and the user saves it there (pending.rs, L2), or
    /// copies it.  Why FILE isn't on the stick, and where the copy is.
    fn keep_pending(&mut self, file: &Path, rel: &str) -> String {
        // The stick is looked for again before the next screen (pending.rs).
        self.watch.last = None;
        match copy_to_pending(file, &self.sys.pending_base(), rel) {
            Ok(copy) => s::stick_gone_pending(&copy.display().to_string()),
            Err(_) => s::STICK_GONE.to_string(),
        }
    }
}

/// Copy FILE under BASE (`pending_base`) at REL, its folder on the
/// partition, each folder made ours: the copy's path.
fn copy_to_pending(file: &Path, base: &Path, rel: &str) -> std::io::Result<PathBuf> {
    // autorewritten
    use std::io::Error;
    let name = file.file_name().and_then(|n| n.to_str()).ok_or_else(|| Error::other("no name"))?;
    sys::own_dir(base, None)?;
    let mut dir = base.to_path_buf();
    for part in rel.split('/') {
        if matches!(part, "" | "." | "..") {
            return Err(Error::other("not a plain path"));
        }
        dir.push(part);
        sys::own_dir(&dir, None)?;
    }
    // One of that name already waiting is kept: this one gets a -N name
    // beside it (rescue-ram.md, L2), as on the stick.
    let name = super::pending::free_name(&dir, name).ok_or_else(|| Error::other("every free name is taken"))?;
    copy_in(file, &dir, &name)?;
    Ok(dir.join(name))
}

impl App {
    /// `r` or < Report >: make a redacted report, save it, and say where it
    /// is.  From there < View it > shows it, and < Advanced > makes and
    /// saves its unredacted twin, once.  None to go back to the screen that
    /// asked, else where to.
    pub(crate) fn report(&mut self, ui: &mut dyn crate::ui::Ui) -> Option<Go> {
        // autorewritten
        const B_VIEW: usize = 1;
        const B_ADVANCED: usize = 2;
        let dir = match self.reports_dir() {
            Ok(d) => d,
            Err(e) => {
                return match ui.message(&report_failed(Clean::line(&e.to_string(), cap::LOG_LINE))) {
                    Answer::Ok(()) => None,
                    a => Some(Go::of(a)),
                }
            }
        };
        let stamp = time::stamp(self.sys.now());
        let path = dir.join(format!("bko-report-{stamp}.txt"));
        if let Err(g) = self.make_report(ui, &path, false) {
            return (g != Go::Stay).then_some(g);
        }
        let mut pruned = Pruned::default();
        let first = self.save_made(&path, &mut pruned);
        // The UNREDACTED one, once it is made: where in RAM, and its save.
        let mut twin: Option<(PathBuf, Result<String, String>)> = None;
        loop {
            let second = twin.as_ref().map(|(p, saved)| (p.as_path(), saved));
            let text = saved_text(&path, &first, second, &pruned);
            let mut m = Message::new(Chrome::ours(s::SCR_REPORT, s::REPORT_TITLE), Clean::text(&text, cap::PROBLEM));
            m.buttons.push(Button::other(s::BTN_VIEW, Some('v'), B_VIEW));
            if twin.is_none() {
                // No letter: never pressed by a stray key.
                m.buttons.push(Button::other(s::BTN_ADVANCED, None, B_ADVANCED));
            }
            if first.is_err() || second.is_some_and(|(_, saved)| saved.is_err()) {
                // To copy what is in RAM only.
                m.buttons.push(Button::shell());
            }
            match ui.message(&m) {
                Answer::Ok(()) | Answer::Back => return None,
                Answer::Button(B_VIEW) => {
                    if let Some(g) = self.view_report(ui, &path) {
                        return Some(g);
                    }
                }
                Answer::Button(B_ADVANCED) => {
                    match confirm_unredacted(ui) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(g) => return Some(g),
                    }
                    let twin_path = dir.join(format!("bko-report-{stamp}-UNREDACTED.txt"));
                    match self.make_report(ui, &twin_path, true) {
                        Ok(()) => {
                            let saved = self.save_made(&twin_path, &mut pruned);
                            twin = Some((twin_path, saved));
                        }
                        Err(Go::Stay) => {}
                        Err(g) => return Some(g),
                    }
                }
                a => return Some(Go::of(a)),
            }
        }
    }

    /// The reports' directory in RAM, outside the session's (which is
    /// wiped): a report that couldn't go to the stick stays there.
    fn reports_dir(&self) -> std::io::Result<PathBuf> {
        let d = self.sys.run_base().join("reports");
        sys::own_dir(&d, None)?;
        Ok(d)
    }

    /// Have bko-holt write one report at PATH, redacted or not.  Err when
    /// none was made: where to go, Stay for the screen before.
    fn make_report(&mut self, ui: &mut dyn crate::ui::Ui, path: &Path, no_redact: bool) -> Result<(), Go> {
        // autorewritten
        const B_RAW: usize = 9;
        let strip = if no_redact { None } else { self.strip_file(ui)? };
        let cmd = self.holt_cmd(&HoltCmd::ReportBug { out: path, no_redact, strip: strip.as_deref(), attach: &self.attach });
        let ran = cmd.map(|mut cmd| {
            cmd.timeout_ms = REPORT_MS;
            self.run_job(ui, s::SCR_REPORT, s::MAKING_REPORT_TITLE, Clean::ours(s::MAKING_REPORT), cmd)
        });
        // However the run ended, or with none, before anything else.
        if let Some(p) = &strip {
            sys::wipe_file(p);
        }
        // No bko-holt to run.
        let Some(ran) = ran else { return Err(Go::Stay) };
        if ran?.code == Some(0) && path.is_file() {
            return Ok(());
        }
        let mut m = report_failed(Clean::ours(s::REPORT_FAILED));
        m.buttons.push(Button::other(s::BTN_RAW, Some('o'), B_RAW));
        loop {
            match ui.message(&m) {
                // Raw output: there is no other button but OK.
                Answer::Button(_) => {
                    if let Some(g) = self.raw_view(ui) {
                        return Err(g);
                    }
                }
                Answer::Ok(()) | Answer::Back => return Err(Go::Stay),
                a => return Err(Go::of(a)),
            }
        }
    }

    /// The session's file of what bko-holt can't know to take out of a
    /// redacted report: the password hint, the address typed, and the path
    /// of the key file typed on Log in (never its bytes).  None when there is
    /// none of them.  When it can't be written, the user is told and no
    /// report is made: it would keep them.
    fn strip_file(&self, ui: &mut dyn crate::ui::Ui) -> Result<Option<PathBuf>, Go> {
        // autorewritten
        let hint = self.chosen().and_then(|m| m.hint.as_deref());
        let typed = [self.typed.as_str(), self.ssh_key_typed.as_str()].into_iter().filter(|t| !t.is_empty());
        let lines: Vec<String> = hint.into_iter().chain(typed).map(str::to_string).collect();
        if lines.is_empty() {
            return Ok(None);
        }
        let e = match self.session.strip_file(&lines) {
            Ok(p) => return Ok(Some(p)),
            Err(e) => e,
        };
        let text = format!("{}  {}", s::REPORT_NO_STRIP, Clean::line(&e.to_string(), cap::LOG_LINE).as_str());
        Err(match ui.message(&report_failed(Clean::text(&text, cap::PROBLEM))) {
            Answer::Ok(()) | Answer::Back => Go::Stay,
            a => Go::of(a),
        })
    }

    /// Save the report FILE to the stick: its path there, or why not.  What
    /// went to make way is added to PRUNED, which "Report saved" says once
    /// for the report and its twin.
    fn save_made(&mut self, file: &Path, pruned: &mut Pruned) -> Result<String, String> {
        let (on_stick, went) = self.save_to_stick(file)?;
        pruned.removed += went.removed;
        pruned.clock = pruned.clock.take().or(went.clock);
        Ok(on_stick)
    }

    /// < View it >: the report at PATH (nothing when it can't be read, or is
    /// over VIEW_MAX).  None to go back to "Report saved", else where to.
    fn view_report(&self, ui: &mut dyn crate::ui::Ui, path: &Path) -> Option<Go> {
        // autorewritten
        const LINES_MAX: usize = 20_000;
        let bytes = self.sys.read(path, VIEW_MAX).unwrap_or_default();
        let lines = String::from_utf8_lossy(&bytes).lines().take(LINES_MAX).map(|l| Clean::line(l, cap::LOG_LINE)).collect();
        let mut v = TextView::new(Chrome::ours(s::SCR_REPORT, s::VIEW_TITLE), lines);
        v.buttons.push(Button::back());
        match ui.view(&v) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }
}

/// The Advanced screen: true once YES is typed and Make it pressed, false on
/// Back.
fn confirm_unredacted(ui: &mut dyn crate::ui::Ui) -> Result<bool, Go> {
    // autorewritten
    let mut text = format!("{}\n\n{}", s::ADVANCED_TEXT, s::ADVANCED_WARN);
    if !ui.full_screen() {
        text.push_str("\n\n");
        text.push_str(s::ADVANCED_PLAIN);
    }
    let mut d = Input::new(Chrome::ours(s::SCR_REPORT, s::ADVANCED_TITLE), Clean::text(&text, cap::PROBLEM));
    d.label = Some((Clean::ours(s::TYPE_YES), 5));
    d.max = 3;
    d.buttons = vec![Button::new(s::BTN_MAKE_IT, None, crate::ui::Act::Ok), Button::back()];
    loop {
        match ui.input(&d) {
            // DECISION(bug-report-redacted): a bug report is redacted unless YES is typed on
            // Advanced. Alternative: ask each time. User, 2026-11-24.
            Answer::Ok(t) if t.trim().eq_ignore_ascii_case(s::YES) => return Ok(true),
            Answer::Ok(t) => {
                d.value = t;
                d.notice = Some(Clean::ours(s::TYPE_YES_FIRST));
            }
            Answer::Back => return Ok(false),
            a => return Err(Go::of(a)),
        }
    }
}

/// The message that no report was made, and why.
fn report_failed(why: Clean) -> Message {
    Message::new(Chrome::ours(s::SCR_REPORT, s::REPORT_FAILED_TITLE), why)
}

/// "Report saved"'s text: where each is, and what to do with it; PRUNED
/// says how many older reports went to make way, or that none did as a
/// clock looks wrong.  FIRST and SECOND: each one's path on the stick, or
/// why it is only at its path in RAM.
fn saved_text(path: &Path, first: &Result<String, String>, second: Option<(&Path, &Result<String, String>)>, pruned: &Pruned) -> String {
    // autorewritten
    let in_ram = |p: &Path| p.display().to_string();
    let mut lines = Vec::new();
    match (first, second) {
        (Ok(on_stick), None) => lines.push(s::report_on_stick(on_stick)),
        (Err(why), None) => lines.extend([s::report_in_ram(&in_ram(path)), s::report_why_ram(why)]),
        (_, Some((path2, second))) => {
            let place = |p: &Path, saved: &Result<String, String>| saved.clone().unwrap_or_else(|_| in_ram(p));
            lines.push(s::report_both(&place(path, first), &place(path2, second)));
            // Why: the room words say what to copy off.  Both, when the
            // two failed for different reasons.
            let why = match (first, second) {
                (Ok(_), Ok(_)) => None,
                (Err(a), Err(b)) if a != b => Some(s::report_why_ram_each(a, b)),
                (Err(why), _) | (_, Err(why)) => Some(s::report_why_ram(why)),
            };
            if let Some(why) = why {
                lines.extend([s::report_in_ram(&in_ram(path.parent().unwrap_or(path))), why]);
            }
        }
    }
    if let Some((new, latest)) = &pruned.clock {
        lines.push(s::reports_clock(&stamp_words(new), &stamp_words(latest)));
    }
    if pruned.removed > 0 {
        lines.push(s::reports_removed(pruned.removed));
    }
    let what_to_do = if second.is_some() { s::REPORT_PRIVATE.to_string() } else { format!("{}\n\n{}", s::REPORT_GITHUB, s::REPORT_REDACTED) };
    format!("{}\n\n{what_to_do}", lines.join("\n"))
}

/// What a report's or a restore log's save did after its copy.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Pruned {
    /// How many older pairs (or logs) went.
    pub removed: usize,
    /// When the new stamp isn't later than every other pair's
    /// (holt-json.md's open question 20) or log's (open question 26): the
    /// new stamp and the latest other, and nothing went.
    pub clock: Option<(String, String)>,
}

/// The stamp (`YYYYMMDD-HHMMSS`) in NAME when it is one of our reports':
/// `bko-report-STAMP.txt` or `bko-report-STAMP-UNREDACTED.txt`.
fn report_stamp(name: &str) -> Option<&str> {
    let (stamp, end) = name.strip_prefix("bko-report-")?.split_at_checked(15)?;
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let is_stamp = stamp.split_once('-').is_some_and(|(day, time)| day.len() == 8 && digits(day) && digits(time));
    (is_stamp && matches!(end, ".txt" | "-UNREDACTED.txt")).then_some(stamp)
}

/// Which of FILES (each name and size in `backotter/reports`) go once the
/// report NAME is written: every one whose stamp isn't among the newest
/// REPORTS_KEPT.  NAME's own stamp is one of those (when NAME is a
/// report's name), so its pair always stays.  A pair stays or goes as one.
/// Files that aren't reports stay.
///
/// When another pair's stamp is later than NAME's, none go, and the latest
/// other stamp comes back (holt-json.md's open question 20): a clock is
/// wrong, this computer's or the one that saved that pair, so "newest"
/// can't be told.  Stamps come from the clocks alone (FAT's file times
/// too), so no other order is safe.  A default taken: this holds however
/// few pairs there are, so "Report saved" says the clock looks wrong even
/// when nothing would have gone.
fn reports_to_remove(files: &[(String, u64)], name: &str) -> (Vec<String>, Option<String>) {
    // autorewritten
    let new = report_stamp(name);
    // In order: a stamp's digits are of fixed width, so by name is by time.
    let others: std::collections::BTreeSet<&str> = files.iter().filter_map(|(n, _)| report_stamp(n)).filter(|st| Some(*st) != new).collect();
    if let (Some(new), Some(latest)) = (new, others.last()) {
        if *latest > new {
            return (Vec::new(), Some(latest.to_string()));
        }
    }
    let others_kept = REPORTS_KEPT - usize::from(new.is_some());
    let too_old: Vec<&str> = others.into_iter().rev().skip(others_kept).collect();
    let gone = files.iter().map(|(n, _)| n).filter(|n| report_stamp(n).is_some_and(|st| too_old.contains(&st)));
    (gone.cloned().collect(), None)
}

/// A stamp (`YYYYMMDD-HHMMSS`, checked by report_stamp, or a restore
/// log's `YYYYMMDDTHHMMSSZ`) as the screen says it: `YYYY-MM-DD HH:MM:SS`.
pub(crate) fn stamp_words(st: &str) -> String {
    match (st.get(..4), st.get(4..6), st.get(6..8), st.get(9..11), st.get(11..13), st.get(13..15)) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) => format!("{y}-{mo}-{d} {h}:{mi}:{se}"),
        _ => st.to_string(),
    }
}

/// N bytes in MiB to a tenth, rounded up (UP) or down, as bko-holt's
/// room_check prints them: need up and room down, so the two never print
/// equal.
fn mib(n: u128, up: bool) -> String {
    const MIB: u128 = 1 << 20;
    let tenths = if up { (n * 10).div_ceil(MIB) } else { n * 10 / MIB };
    format!("{}.{} MiB", tenths / 10, tenths % 10)
}

/// Whether a report of LEN bytes may be saved beside FILES (None: no
/// `backotter/reports` yet, so that is made too) on a partition with FREE
/// bytes free, in clusters of CLUSTER; if not, why, in words.  It must fit
/// beside them first; then, REMOVE of them gone after it, it must leave
/// REPORT_ROOM_MIN free.  Each file and folder takes whole clusters.  The
/// words name the other reports as what to copy off only when there are
/// some (OTHERS).
fn report_room(files: Option<&[(String, u64)]>, remove: &[String], len: u64, free: u64, cluster: u64, others: bool) -> Result<(), String> {
    // autorewritten
    if len > REPORT_MAX {
        return Err(s::report_too_big(&mib(len.into(), true), &mib(REPORT_MAX.into(), false)));
    }
    // u128: no sum of sizes a damaged FAT gives overflows it.
    let cluster = u128::from(cluster.max(1));
    let on_disk = |len: u64| u128::from(len).next_multiple_of(cluster);
    let folder = if files.is_none() { cluster } else { 0 };
    let need = on_disk(len) + folder;
    let free = u128::from(free);
    if free < need {
        return Err(s::report_no_room(&mib(need, true), &mib(free, false), others));
    }
    let freed: u128 = files.unwrap_or_default().iter().filter(|(n, _)| remove.contains(n)).map(|(_, len)| on_disk(*len)).sum();
    let left = free - need + freed;
    let min = u128::from(REPORT_ROOM_MIN);
    if left < min {
        return Err(s::report_short(&mib(left, false), &mib(min, true), others));
    }
    Ok(())
}

/// What is in DIR, each name and size (a folder's: 0); None when DIR isn't
/// there.  An entry that can't be read (a damaged FAT entry) is left out:
/// it isn't counted, and it isn't removed.
fn list_files(dir: &Path) -> std::io::Result<Option<Vec<(String, u64)>>> {
    // autorewritten
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let name_and_size = |e: fs::DirEntry| {
        let m = e.metadata().ok()?;
        let name = e.file_name().into_string().ok()?;
        Some((name, if m.is_dir() { 0 } else { m.len() }))
    };
    Ok(Some(entries.flatten().filter_map(name_and_size).collect()))
}

/// Save the report FILE as NAME in DIR (the partition's
/// `backotter/reports`, mounted), with ROOM the partition's (free, cluster)
/// as statvfs gives it: refused when its room is short, then copied, then
/// the older reports removed and DIR synced.  What went: how many older
/// pairs, or none when the stamps say a clock is wrong (reports_to_remove).
///
/// When the room can't be read, the copy goes ahead unchecked (a default
/// taken: refusing would keep every report off the stick where statvfs
/// fails); a copy the partition can't take still fails.  When DIR can't be
/// listed, too, the copy goes ahead unchecked, and nothing is removed.
fn save_report(file: &Path, dir: &Path, name: &str, room: Option<(u64, u64)>) -> Result<Pruned, String> {
    // autorewritten
    let len = fs::metadata(file).map_err(|e| e.to_string())?.len();
    let (files, room) = match list_files(dir) {
        Ok(files) => (files, room),
        Err(_) => (Some(Vec::new()), None),
    };
    let there = files.as_deref().unwrap_or_default();
    let new = report_stamp(name);
    // Under a wrong clock nothing goes, so the room counts nothing freed.
    let (remove, latest) = reports_to_remove(there, name);
    if let Some((free, cluster)) = room {
        let others = there.iter().filter_map(|(n, _)| report_stamp(n)).any(|st| Some(st) != new);
        report_room(files.as_deref(), &remove, len, free, cluster, others)?;
    }
    copy_in(file, dir, name).map_err(|e| e.to_string())?;
    for n in &remove {
        let _ = fs::remove_file(dir.join(n));
    }
    if !remove.is_empty() {
        sync_dir(dir);
    }
    let pairs: std::collections::BTreeSet<&str> = remove.iter().filter_map(|n| report_stamp(n)).collect();
    let clock = latest.map(|st| (new.unwrap_or_default().to_string(), st));
    Ok(Pruned { removed: pairs.len(), clock })
}

/// Copy SRC into DIR (made if missing) as the new file NAME, 0600, it and
/// DIR synced.  One over REPORT_MAX isn't copied: the words give its size
/// as the file system says it (only REPORT_MAX + 1 bytes are read).
fn copy_in(src: &Path, dir: &Path, name: &str) -> std::io::Result<()> {
    // autorewritten
    let from = fs::File::open(src)?;
    let size = from.metadata().map_or(0, |m| m.len());
    let mut bytes = Vec::new();
    from.take(REPORT_MAX + 1).read_to_end(&mut bytes)?;
    let read = bytes.len() as u64;
    if read > REPORT_MAX {
        return Err(std::io::Error::other(s::report_too_big(&mib(size.max(read).into(), true), &mib(REPORT_MAX.into(), false))));
    }
    fs::create_dir_all(dir)?;
    let mut to = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(name))?;
    to.write_all(&bytes)?;
    to.sync_all()?;
    sync_dir(dir);
    Ok(())
}

/// DIR's entries put on the disk, where its file system can: a failure is
/// passed over, as the files in it are synced.
fn sync_dir(dir: &Path) {
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    const NEW: &str = "bko-report-20261123-142630.txt";
    const NEW_TWIN: &str = "bko-report-20261123-142630-UNREDACTED.txt";

    /// The report of 9:00 on November DAY, and its twin.
    fn old(day: u32) -> String {
        format!("bko-report-202611{day:02}-090000.txt")
    }
    fn old_twin(day: u32) -> String {
        format!("bko-report-202611{day:02}-090000-UNREDACTED.txt")
    }

    /// A folder of the test's own, removed when it ends: `new.txt`, the
    /// report to save, and `reports`, with these files in it.
    struct Folder {
        top: PathBuf,
        src: PathBuf,
        reports: PathBuf,
    }

    impl Folder {
        fn new(test: &str, files: &[String]) -> Folder {
            let top = std::env::temp_dir().join(format!("bko-rescue-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&top);
            let f = Folder { src: top.join("new.txt"), reports: top.join("reports"), top };
            fs::create_dir_all(&f.reports).unwrap();
            fs::write(&f.src, b"new\n").unwrap();
            files.iter().for_each(|n| f.add(n));
            f
        }
        fn add(&self, name: &str) {
            fs::write(self.reports.join(name), b"old\n").unwrap();
        }
        fn save(&self, name: &str, room: Option<(u64, u64)>) -> Result<Pruned, String> {
            save_report(&self.src, &self.reports, name, room)
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(&self.reports).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.top);
        }
    }

    #[test]
    fn each_platforms_mount_and_unmount() {
        // autorewritten
        for (os, mount, umount) in [
            (Os::Linux, "mount -t vfat -o rw,nosuid,nodev,noexec DEV DIR", "umount DIR"),
            (Os::FreeBsd, "mount_msdosfs DEV DIR", "umount DIR"),
            (Os::DragonFly, "mount_msdosfs DEV DIR", "umount DIR"),
            (Os::NetBsd, "mount_msdos DEV DIR", "umount DIR"),
            (Os::OpenBsd, "mount_msdos DEV DIR", "umount DIR"),
            (Os::Illumos, "mount -F pcfs DEV DIR", "umount DIR"),
            (Os::Haiku, "mount -t fat DEV DIR", "unmount DIR"),
            (Os::MacOs, "mount -t msdos DEV DIR", "umount DIR"),
        ] {
            let argv = |line: &str| line.split(' ').map(|w| w.replace("DEV", "/dev/sdc3").replace("DIR", "/run/s 1/mnt")).collect::<Vec<_>>();
            assert_eq!(mount_argv(os, "/dev/sdc3", Path::new("/run/s 1/mnt")), (argv(mount), argv(umount)), "{os:?}");
        }
    }

    #[test]
    fn only_a_plain_device_path_is_mounted() {
        for d in ["/dev/sdc3", "/dev/dsk/c2t0d0s3", "/dev/disk/usb/0/0/2", "/dev/mapper/a_b-c.d,e"] {
            assert!(plain_dev(d), "{d}");
        }
        for d in ["", "sdc3", "/etc/x", "/dev/../etc/x", "/dev/sd c", "/dev/sdc3\n", "/dev/sd$(x)", "/dev/sdé", "LABEL=X", " /dev/sdc3"] {
            assert!(!plain_dev(d), "{d}");
        }
    }

    /// The text of bko-holt's source file REL; None, and it says so, where
    /// this crate is built without it.
    fn holt_source(rel: &str) -> Option<String> {
        let path = format!("{}/../holt/src/{rel}", env!("CARGO_MANIFEST_DIR"));
        let text = fs::read_to_string(&path);
        if let Err(e) = &text {
            eprintln!("{path}: {e}: its numbers aren't compared (build from a repo-shaped tree with holt/src to)");
        }
        text.ok()
    }

    #[test]
    fn bko_holt_has_the_same_numbers() {
        // autorewritten
        assert_eq!(REPORT_ROOM_MIN, 22 * MIB);
        let Some(text) = holt_source("stick.rs") else { return };
        // `pub const NAME: u64 = N;` or `= N << BITS;`.
        let holt = |name: &str| {
            let (_, rest) = text.split_once(&format!("pub const {name}: u64 = ")).unwrap_or_else(|| panic!("no {name} in holt's stick.rs"));
            let value = rest.split_once(';').unwrap().0;
            let (n, bits) = value.split_once(" << ").unwrap_or((value, "0"));
            n.parse::<u64>().unwrap() << bits.parse::<u32>().unwrap()
        };
        assert_eq!(REPORTS_KEPT as u64, holt("REPORTS_KEPT"));
        assert_eq!(REPORT_MAX, holt("REPORT_MAX"));
        assert_eq!(REPORT_ROOM_MIN, holt("LOG_MAX") * (holt("LOGS_KEPT") + 1));
    }

    /// report-bug's dump isn't killed while a zfs that hangs, or is slow, is
    /// still within its own limits (review of 47a9a72b5, Z2).
    #[test]
    fn a_report_outlives_the_dumps_zfs_walks() {
        // autorewritten
        let Some(text) = holt_source("report/zfs.rs") else { return };
        let limit = text
            .split_once("const WALK_LIMIT: Duration = Duration::from_secs(")
            .and_then(|(_, r)| r.split_once(')')?.0.parse::<u64>().ok())
            .expect("holt's WALK_LIMIT, in seconds");
        // Named where it is made and by the three walks: get (run twice),
        // list (twice at most) and the columns' (once).
        let code = text.lines().filter(|l| !l.trim_start().starts_with("//"));
        assert_eq!(code.filter(|l| l.contains("WALK_LIMIT")).count(), 4, "holt's report/zfs.rs: count ZFS_WALKS again");
        assert!(REPORT_MS >= (ZFS_WALKS * limit + 600) * 1000, "{REPORT_MS} ms, {ZFS_WALKS} walks of {limit} s");
    }

    #[test]
    fn a_reports_name_has_its_stamp() {
        // autorewritten
        assert_eq!((report_stamp(NEW), report_stamp(NEW_TWIN)), (Some("20261123-142630"), Some("20261123-142630")));
        for n in [
            "",
            "notes.txt",
            "bko-report-.txt",
            "bko-report-20261123-142630",
            "bko-report-20261123-142630.txt.gz",
            "bko-report-20261123-142630-1.txt",
            "bko-report-20261123-142630-unredacted.txt",
            "bko-report-2026112-142630.txt",
            "bko-report-2026112-1426300.txt",
            "bko-report-202611231-42630.txt",
            "bko-report-20261123T142630.txt",
            "bko-report-2026x123-142630.txt",
            "bko-report-20261123-14263x.txt",
            "bko-report-20261123-1-2630.txt",
            "bko-report-2026112é-142630.txt",
            "bko-report-20261123-14263é.txt",
            "old-bko-report-20261123-142630.txt",
        ] {
            assert_eq!(report_stamp(n), None, "{n}");
        }
    }

    #[test]
    fn stamps_as_words() {
        assert_eq!(stamp_words("20990101-090000"), "2099-01-01 09:00:00");
        assert_eq!(stamp_words("20261110T120000Z"), "2026-11-10 12:00:00");
        for odd in ["", "2026", "20261110-1200", "202é1110-120000"] {
            assert_eq!(stamp_words(odd), odd);
        }
    }

    #[test]
    fn mib_rounds_room_down_and_need_up() {
        // autorewritten
        const DOWN: bool = false;
        const UP: bool = true;
        let at = u128::from(22 * MIB);
        for (n, up, words) in [
            (at - 1, DOWN, "21.9 MiB"),
            (at, DOWN, "22.0 MiB"),
            (at, UP, "22.0 MiB"),
            (at + 1, UP, "22.1 MiB"),
            (0, UP, "0.0 MiB"),
            (1, DOWN, "0.0 MiB"),
            (1, UP, "0.1 MiB"),
        ] {
            assert_eq!(mib(n, up), words, "{n} up: {up}");
        }
    }

    /// `reports_to_remove` of these names.
    fn removed(names: &[String], new: &str) -> (Vec<String>, Option<String>) {
        reports_to_remove(&names.iter().map(|n| (n.clone(), 10)).collect::<Vec<_>>(), new)
    }

    fn pairs(days: std::ops::RangeInclusive<u32>) -> Vec<String> {
        days.flat_map(|d| [old(d), old_twin(d)]).collect()
    }

    #[test]
    fn the_five_newest_pairs_stay() {
        // autorewritten
        for new in [NEW, NEW_TWIN] {
            // The new one and four others are five: none go.  Beyond them
            // the oldest go, each with its twin.
            assert_eq!(removed(&[], new), (vec![], None));
            assert_eq!(removed(&pairs(1..=4), new), (vec![], None));
            assert_eq!(removed(&pairs(1..=5), new), (pairs(1..=1), None));
            assert_eq!(removed(&pairs(1..=9), new), (pairs(1..=5), None));
        }
        // Its own pair, there already, is one of the five and stays; so do
        // files that aren't reports, whatever their names sort as.
        let mut there = pairs(1..=5);
        there.extend([NEW, "bko-report-20000101-000000.txt.bak", "README.txt"].map(String::from));
        assert_eq!(removed(&there, NEW_TWIN), (pairs(1..=1), None));
        // A pair counts once, a lone twin or first as much, in any order.
        let lone = [old(4), old_twin(1), old(5), old(3), old_twin(2), old(2)];
        assert_eq!(removed(&lone, NEW), (vec![old_twin(1)], None));
        // Not a report's name: it is none of the five.
        assert_eq!(removed(&pairs(1..=5), "notes.txt"), (vec![], None));
        assert_eq!(removed(&pairs(1..=6), "notes.txt"), (pairs(1..=1), None));
    }

    #[test]
    fn under_a_wrong_clock_none_go() {
        // autorewritten
        let latest = |st: &str| (Vec::new(), Some(st.to_string()));
        let v = pairs(1..=6);
        // The new one the oldest (a dead clock), between the others, a
        // second older than the latest, or the twin of an old one.
        for new in ["bko-report-20000101-000000.txt", "bko-report-20261103-120000.txt", "bko-report-20261106-085959.txt", &old_twin(1)] {
            assert_eq!(removed(&v, new), latest("20261106-090000"), "{new}");
        }
        // Said however few there are.
        assert_eq!(removed(&v[..1], "bko-report-20000101-000000.txt"), latest("20261101-090000"));
        // The latest's own twin, and a second later: the plain rule.
        assert_eq!(removed(&v, &old_twin(6)), (pairs(1..=1), None));
        assert_eq!(removed(&v, "bko-report-20261106-090001.txt"), (pairs(1..=2), None));
        // One pair from the future stops every later save's removal.
        let future = [v, vec!["bko-report-20990101-000000.txt".into()]].concat();
        assert_eq!(removed(&future, NEW), latest("20990101-000000"));
    }

    #[test]
    fn the_room_a_save_leaves() {
        // autorewritten
        const K4: u64 = 4096;
        let min = REPORT_ROOM_MIN;
        let there = [(old(1), 3 * MIB), (old_twin(1), K4 + 1)];
        let gone = there.clone().map(|(n, _)| n);
        // (There, removed, length, cluster; the least room that will do.)
        type Case<'a> = (Option<&'a [(String, u64)]>, &'a [String], u64, u64, u64);
        let cases: [Case; 7] = [
            // Whole clusters, and one for the folder it makes.
            (None, &[], K4 + 1, K4, min + 3 * K4),
            (Some(&[]), &[], K4 + 1, K4, min + 2 * K4),
            (Some(&there), &[], K4, K4, min + K4),
            (Some(&there), &[], 0, K4, min),
            // What goes after it counts, in clusters too.
            (Some(&there), &gone, MIB, K4, min - 2 * MIB - 2 * K4),
            (Some(&there), &gone[..1], MIB, K4, min - 2 * MIB),
            // No cluster size told: bytes.
            (Some(&there), &[], 10, 0, min + 10),
        ];
        for (files, remove, len, cluster, least) in cases {
            assert_eq!(report_room(files, remove, len, least, cluster, true), Ok(()), "{len} {least}");
            assert_eq!(report_room(files, remove, len, least - 1, cluster, true), Err(s::report_short("21.9 MiB", "22.0 MiB", true)), "{len} {least}");
        }
        // It must fit beside those first, however much they free.
        let big = [(old(1), 40 * MIB)];
        assert_eq!(report_room(Some(&big), &[old(1)], MIB, MIB, K4, true), Ok(()));
        for others in [true, false] {
            assert_eq!(report_room(Some(&big), &[old(1)], MIB, MIB - 1, K4, others), Err(s::report_no_room("1.0 MiB", "0.9 MiB", others)));
            assert_eq!(report_room(Some(&[]), &[], K4, min, K4, others), Err(s::report_short("21.9 MiB", "22.0 MiB", others)));
        }
        // The cap, whatever the room.
        assert_eq!(report_room(Some(&[]), &[], REPORT_MAX, u64::MAX, K4, true), Ok(()));
        assert_eq!(report_room(Some(&[]), &[], REPORT_MAX + 1, u64::MAX, K4, true), Err(s::report_too_big("64.1 MiB", "64.0 MiB")));
    }

    #[test]
    fn a_report_is_saved_then_the_oldest_pairs_go() {
        // autorewritten
        let there: Vec<String> = pairs(1..=6).into_iter().chain(["notes.txt".into()]).collect();
        let f = Folder::new("report-prune", &there);
        // Refused: nothing written, nothing removed.  The room counts what
        // would go: four files of a cluster each.
        let least = REPORT_ROOM_MIN - 3 * 4096;
        assert!(f.save(NEW, Some((least - 1, 4096))).is_err());
        assert_eq!(f.names().len(), 13);
        // Two pairs are two, not four.
        assert_eq!(f.save(NEW, Some((least, 4096))), Ok(Pruned { removed: 2, clock: None }));
        let mut left = [pairs(3..=6), vec![NEW.into(), "notes.txt".into()]].concat();
        left.sort();
        assert_eq!(f.names(), left);
        assert_eq!(fs::read(f.reports.join(NEW)).unwrap(), b"new\n");
        // Its twin joins its pair: nothing more goes.  With no room to be
        // read, it is copied all the same.
        assert_eq!(f.save(NEW_TWIN, None), Ok(Pruned::default()));
        // A name that is taken: refused, and nothing goes.
        f.add(&old(1));
        assert!(f.save(NEW, None).is_err());
        assert!(f.reports.join(old(1)).exists());
    }

    #[test]
    fn a_wrong_clock_keeps_every_report_and_the_floor() {
        // autorewritten
        let future = "bko-report-20990101-000000.txt";
        let f = Folder::new("report-clock", &(1..=5).map(old).chain([future.into()]).collect::<Vec<_>>());
        let clock = Ok(Pruned { removed: 0, clock: Some(("20261123-142630".into(), "20990101-000000".into())) });
        // Nothing goes, so nothing is counted as freed.
        assert!(f.save(NEW, Some((REPORT_ROOM_MIN + 4095, 4096))).is_err());
        assert_eq!(f.save(NEW, Some((REPORT_ROOM_MIN + 4096, 4096))), clock);
        assert_eq!(f.save(NEW_TWIN, None), clock);
        assert_eq!(f.names().len(), 8);
        // The future one copied off: the oldest go again.
        fs::remove_file(f.reports.join(future)).unwrap();
        assert_eq!(f.save("bko-report-20261124-080000.txt", None), Ok(Pruned { removed: 2, clock: None }));
        assert!(!f.reports.join(old(2)).exists());
        assert!(f.reports.join(old(3)).exists());
    }

    #[test]
    fn a_folder_with_a_reports_name_doesnt_stop_the_save() {
        // autorewritten
        let f = Folder::new("report-folder", &(2..=6).map(old).collect::<Vec<_>>());
        let folder = f.reports.join(old(1));
        fs::create_dir(&folder).unwrap();
        // Two are too old, but the folder frees nothing: the other's
        // cluster is what the new one takes.
        assert!(f.save(NEW, Some((REPORT_ROOM_MIN - 1, 4096))).is_err());
        assert_eq!(f.save(NEW, Some((REPORT_ROOM_MIN, 4096))), Ok(Pruned { removed: 2, clock: None }));
        assert!(folder.is_dir(), "no report: it isn't removed");
        assert!(!f.reports.join(old(2)).exists());
        assert!(f.reports.join(NEW).is_file());
    }

    #[test]
    fn the_first_report_makes_the_folder() {
        let f = Folder::new("report-first", &[]);
        fs::remove_dir(&f.reports).unwrap();
        // The folder takes a cluster too.
        let least = REPORT_ROOM_MIN + 2 * 4096;
        assert!(f.save(NEW, Some((least - 1, 4096))).is_err());
        assert!(!f.reports.exists());
        assert_eq!(f.save(NEW, Some((least, 4096))), Ok(Pruned::default()));
        assert_eq!(f.names(), [NEW]);
    }

    #[test]
    fn the_room_words_name_other_reports_only_when_there_are_some() {
        let f = Folder::new("report-words", &["notes.txt".into(), NEW.into()]);
        let short = |others| Err(s::report_short("21.9 MiB", "22.0 MiB", others));
        // Notes, and the report's own twin, are no other reports.
        assert_eq!(f.save(NEW_TWIN, Some((REPORT_ROOM_MIN, 4096))), short(false));
        f.add(&old(1));
        assert_eq!(f.save(NEW_TWIN, Some((REPORT_ROOM_MIN, 4096))), short(true));
        assert_eq!(f.save(NEW_TWIN, Some((1, 4096))), Err(s::report_no_room("0.1 MiB", "0.0 MiB", true)));
    }

    #[test]
    fn a_folder_that_cant_be_listed_doesnt_stop_the_save() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt as _;
        let f = Folder::new("report-unlisted", &(1..=6).map(old).collect::<Vec<_>>());
        // Written and searched, not read: as a folder whose listing fails.
        fs::set_permissions(&f.reports, fs::Permissions::from_mode(0o300)).unwrap();
        let unlisted = fs::read_dir(&f.reports).is_err();
        // Too little room, but what is there isn't known: the copy goes
        // ahead, and nothing is removed.
        let r = f.save(NEW, Some((1, 4096)));
        fs::set_permissions(&f.reports, fs::Permissions::from_mode(0o700)).unwrap();
        // Root lists it all the same.
        if unlisted {
            assert_eq!(r, Ok(Pruned::default()));
            assert_eq!(f.names().len(), 7);
        }
    }

    #[test]
    fn a_copy_is_a_new_private_file() {
        // autorewritten
        use std::os::unix::fs::PermissionsExt as _;
        let f = Folder::new("report-copy", &[]);
        let dir = f.top.join("a/b");
        copy_in(&f.src, &dir, "x.txt").unwrap();
        assert_eq!(fs::read(dir.join("x.txt")).unwrap(), b"new\n");
        assert_eq!(fs::metadata(dir.join("x.txt")).unwrap().permissions().mode() & 0o777, 0o600);
        // Never over another.
        fs::write(&f.src, b"newer\n").unwrap();
        assert_eq!(copy_in(&f.src, &dir, "x.txt").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(dir.join("x.txt")).unwrap(), b"new\n");
        // None to copy: no folder is made for it.
        assert!(copy_in(&f.top.join("none"), &f.top.join("c"), "x.txt").is_err());
        assert!(save_report(&f.top.join("none"), &f.top.join("c"), NEW, None).is_err());
        assert!(!f.top.join("c").exists());
    }

    #[test]
    fn a_file_over_the_cap_is_refused_with_its_size() {
        // autorewritten
        let f = Folder::new("report-big", &[]);
        for (len, size) in [(REPORT_MAX + 1, "64.1 MiB"), (70 * MIB, "70.0 MiB")] {
            // Sparse.
            fs::File::create(&f.src).unwrap().set_len(len).unwrap();
            let why = s::report_too_big(size, "64.0 MiB");
            assert_eq!(copy_in(&f.src, &f.top.join("out"), "big.txt").unwrap_err().to_string(), why);
            assert_eq!(f.save(NEW, None), Err(why.clone()));
            assert_eq!(f.save(NEW, Some((u64::MAX, 4096))), Err(why));
        }
        assert!(!f.top.join("out").exists());
        assert!(f.names().is_empty());
    }

    #[test]
    fn report_saved_in_words() {
        // autorewritten
        let ram = Path::new("/run/bko-rescue/reports");
        let (p, p2) = (ram.join(NEW), ram.join(NEW_TWIN));
        let (on, on2) = (format!("{REPORTS}/{NEW}"), format!("{REPORTS}/{NEW_TWIN}"));
        let (in_ram, in_ram2) = (p.display().to_string(), p2.display().to_string());
        let ok = |on: &str| Ok::<String, String>(on.to_string());
        let no = |why: &str| Err::<String, String>(why.to_string());
        let none = Pruned::default();
        // One report.
        let public = format!("{}\n\n{}", s::REPORT_GITHUB, s::REPORT_REDACTED);
        assert_eq!(saved_text(&p, &ok(&on), None, &none), format!("{}\n\n{public}", s::report_on_stick(&on)));
        assert_eq!(saved_text(&p, &no("no room"), None, &none), format!("{}\n{}\n\n{public}", s::report_in_ram(&in_ram), s::report_why_ram("no room")));
        // Both: each where it is, then why, once when it is one reason.
        let both = |a: Result<String, String>, b: Result<String, String>| saved_text(&p, &a, Some((&p2, &b)), &none);
        let dir = s::report_in_ram("/run/bko-rescue/reports");
        let private = s::REPORT_PRIVATE;
        assert_eq!(both(ok(&on), ok(&on2)), format!("{}\n\n{private}", s::report_both(&on, &on2)));
        assert_eq!(both(ok(&on), no("too big")), format!("{}\n{dir}\n{}\n\n{private}", s::report_both(&on, &in_ram2), s::report_why_ram("too big")));
        assert_eq!(both(no("no room"), ok(&on2)), format!("{}\n{dir}\n{}\n\n{private}", s::report_both(&in_ram, &on2), s::report_why_ram("no room")));
        assert_eq!(both(no("no room"), no("no room")), format!("{}\n{dir}\n{}\n\n{private}", s::report_both(&in_ram, &in_ram2), s::report_why_ram("no room")));
        assert_eq!(both(no("no room"), no("too big")), format!("{}\n{dir}\n{}\n\n{private}", s::report_both(&in_ram, &in_ram2), s::report_why_ram_each("no room", "too big")));
        // What the saves did to the others: a clock's stamps as times, and
        // how many went.
        let pruned = Pruned { removed: 2, clock: Some(("20000101-001000".into(), "20261123-142630".into())) };
        let did = format!("{}\n{}", s::reports_clock("2000-01-01 00:10:00", "2026-11-23 14:26:30"), s::reports_removed(2));
        assert_eq!(saved_text(&p, &ok(&on), None, &pruned), format!("{}\n{did}\n\n{public}", s::report_on_stick(&on)));
        assert_eq!(saved_text(&p, &ok(&on), Some((&p2, &ok(&on2))), &pruned), format!("{}\n{did}\n\n{private}", s::report_both(&on, &on2)));
    }
}
