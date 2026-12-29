//! Disks (rescue-screens.md, section 5): the overview, a list per old disk, and
//! the size screens: the offer for a disk up to 10 % smaller or bigger,
//! the decision for a bigger shrink whose data fits, the refusal with
//! the figures when it doesn't, and keep-or-grow for a much bigger disk.
//!
//! - Every plan is `plan --json` with the arguments so far (`full_load`,
//!   built in holt_args.rs); the overview runs one on each visit, so
//!   what it shows is bko-holt's for the choices made.
//! - Every figure is bko-holt's (`sizes`, `fit`, the refusals); the 10 %
//!   line is `plan::OFFER_PCT`.  Each fit is one old disk's own (`--fit
//!   SRC=PCT`, RT10n), so no other disk changes; a shrink goes as far as
//!   the data lets it (99 % at most), and a much bigger disk can be grown
//!   to fill (`--fit SRC=fill`) where `sizes[].grow` says it can.  The
//!   BSDs', illumos's and Haiku's layouts (and any pool)
//!   are bko-holt's `cant_resize` for a smaller disk; since RT10m their
//!   `used_bytes` is in the plan, and its row and text say "N GB in use
//!   at the backup" where it is given (holt-json.md's open question 36).
//! - Nothing here writes: a plan never does.

use crate::text::{Clean, cap};
use crate::ui::{Answer, Button, Chrome, Menu, Message, Radio, Ui};

use super::holt_args::{Fit, HoltCmd, Load, Stage};
use super::plan::{self, Disk, Fits, Pair, Plan, Size, fits, gb, pct};
use super::strings as s;
use super::{App, B_RAW, Go, document, same_version};

/// How long a plan may take: it probes every disk.
pub const PLAN_MS: u64 = 300_000;

pub(crate) const B_DONE: usize = 30;
pub(crate) const B_SHRINK: usize = 31;
pub(crate) const B_KEEP: usize = 32;
pub(crate) const B_ANOTHER: usize = 33;

/// A radio row's cells after its `(*) `.
const RADIO_ROW: usize = crate::widgets::list::ROW_W as usize - 4;

/// Words of our own, or cleaned already: a debug build checks that they are.
fn o(s: &str) -> Clean {
    Clean::ours(s)
}

/// Words that came from bko-holt or a disk, cleaned: one line, at most MAX
/// characters.
fn line(words: &str, max: usize) -> String {
    Clean::line(words, max).as_str().to_string()
}

/// A disk's name on screen: its model, else its kernel name.
pub fn disk_name(model: Option<&str>, node: &str) -> String {
    let model = model.filter(|m| !m.trim().is_empty());
    line(model.unwrap_or(node), cap::MODEL)
}

pub fn serial_of(serial: Option<&str>) -> Option<String> {
    serial.map(|x| line(x, cap::SERIAL))
}

/// What an old disk held: the system, or its mount points (the first three).
pub fn role(p: &Pair) -> String {
    // autorewritten
    let mounts = &p.source.mounts;
    if p.source.system || mounts.iter().any(|m| m == "/") {
        return s::ROLE_SYSTEM.to_string();
    }
    if mounts.is_empty() {
        return s::ROLE_NOTHING.to_string();
    }
    let first: Vec<String> = mounts.iter().take(3).map(|m| line(m, 64)).collect();
    first.join(", ")
}

/// `Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system`.
pub fn old_disk(i: usize, p: &Pair) -> String {
    let old = &p.source;
    s::old_disk(
        i + 1,
        &disk_name(old.model.as_deref(), &old.name),
        &gb(old.size_bytes),
        &role(p),
    )
}

/// What is on a disk now, in words: its first two contents.  Never "blank"
/// for one with a read error: it may be the failing disk with the only copy
/// of the files.
pub fn contents(d: &Disk) -> String {
    // autorewritten
    let unread = d.unread.is_some();
    if d.blank || d.contents.is_empty() {
        let what = if unread { s::UNREAD } else { s::BLANK };
        return what.to_string();
    }
    let mut parts: Vec<String> = d.contents.iter().take(2).map(content).collect();
    if d.contents.len() > 2 {
        parts.push("...".to_string());
    }
    if unread {
        parts.push(s::UNREAD.to_string());
    }
    // What is on the whole disk, with no partition table, is no partition.
    let partitions = d.contents.iter().filter(|c| c.dev != d.node).count();
    s::has_data(partitions, &parts.join("; "))
}

/// `ext4 "photos", 312 GB used`.
fn content(c: &plan::Content) -> String {
    let mut words = line(c.kind.as_deref().unwrap_or("unknown"), 16);
    if let Some(label) = c.label.as_deref().filter(|l| !l.is_empty()) {
        words.push_str(&format!(" \"{}\"", line(label, 32)));
    }
    if let Some(used) = c.used_bytes {
        words.push_str(&format!(", {} used", gb(used)));
    }
    words
}

/// A refused disk's reason, in words; bko-holt's text for a code this
/// doesn't know.
pub fn refusal(code: &str, text: &str) -> String {
    // autorewritten
    let ours = match code {
        "boot_disk" => s::REFUSED_STICK,
        "backup_drive" => s::REFUSED_BACKUP,
        "running_root" => s::REFUSED_ROOT,
        "in_use" => s::REFUSED_IN_USE,
        "use_unknown" => s::REFUSED_UNKNOWN,
        "read_only" => s::REFUSED_READ_ONLY,
        "sector_size" => s::REFUSED_SECTOR,
        _ => return line(text, cap::LINE),
    };
    ours.to_string()
}

/// A size on screen; nothing where bko-holt doesn't give it.
fn gb_given(bytes: Option<u64>) -> String {
    bytes.map(gb).unwrap_or_default()
}

/// By how much the partition changes, in percent.
fn change_of(z: &Size) -> String {
    pct(z.change_pct.unwrap_or(0.0))
}

/// The partition a size verdict changes, as the screens name it.
fn mount_of(sz: &Size) -> String {
    match &sz.mount {
        Some(mount) => line(mount, 64),
        None => partition_of(sz),
    }
}

/// The same by its device's name, whatever is mounted from it.
fn partition_of(z: &Size) -> String {
    line(
        z.partition.as_deref().unwrap_or("the largest partition"),
        64,
    )
}

/// What a grow changes, as the screens name it: the mount (`mount_of`),
/// or, where bko-holt says what is mounted keeps its size and only the
/// partition grows (`grow.mount_stays`: an LVM physical volume, a thin
/// pool, a filesystem that didn't fill its partition), the partition, with
/// the sentence that says so.
fn grow_of(z: &Size) -> (String, Option<String>) {
    let Some(why) = &z.grow_stays else {
        return (mount_of(z), None);
    };
    let keeps = z.mount.as_deref().map(|m| line(m, 64));
    let stays = s::stays(keeps.as_deref(), &line(why, cap::LINE));
    (partition_of(z), Some(stays))
}

/// The LV `--fit SRC=fill-lv` would grow with the partition
/// (`grow.lv`, holt-json.md's open question 37), where it can: its mount
/// (its name where it has none), its name, and its new size.
fn lv_grows(z: &Size) -> Option<(String, String, u64)> {
    let lv = z.grow_lv.as_ref().filter(|lv| lv.possible)?;
    let name = line(lv.name.as_deref()?, 64);
    let mount = match &lv.mount {
        Some(mount) => line(mount, 64),
        None => name.clone(),
    };
    Some((mount, name, lv.to_bytes?))
}

/// bko-holt's reason for a refused fit, put short: its leading `--fit
/// SRC=fill-lv: ` goes (the screen names the disk itself).
fn why_short(w: &str) -> String {
    let reason = w
        .strip_prefix("--fit ")
        .and_then(|rest| rest.split_once(": "))
        .filter(|(fit, _)| !fit.contains(' '))
        .map_or(w, |(_, reason)| reason);
    line(reason, cap::LINE)
}

/// A candidate's size line for one old disk, and why it can't be taken
/// when it can't.  FIT: the stick's bko-holt has `--fit SRC=...`
/// (`fit_per_disk`); without it no size changes, so a smaller disk can't
/// be taken and a bigger one offers no grow.
/// FILL_LV: it has `--fit SRC=fill-lv` too (`fit_fill_lv`), so where
/// the LV of what is mounted can grow with the partition, the row names
/// the mount.
fn size_line(src: &Pair, c: &Disk, fit: bool, fill_lv: bool) -> (Option<String>, Option<String>) {
    // autorewritten
    let Some(z) = c.size_for(&src.source.name) else {
        return (None, None);
    };
    let diff = gb(c.size_bytes.abs_diff(src.source.size_bytes));
    let (old, new) = (gb_given(z.old_bytes), gb_given(z.new_bytes));
    let (row, smaller) = match fits(Some(z)) {
        Fits::Same => return (None, None),
        Fits::Refused => {
            let (row, why) = refused_size(z);
            return (Some(row), Some(why));
        }
        Fits::LittleSmaller(_) if z.verdict == "smaller_slack" => (s::row_slack(&diff), true),
        Fits::LittleSmaller(_) => (s::row_smaller(&diff, &mount_of(z), &old, &new), true),
        Fits::MuchSmaller(_) | Fits::BeyondLimit => {
            let row = s::row_much_smaller(&mount_of(z), &old, &new, &change_of(z));
            (row, true)
        }
        Fits::LittleBigger(_) if fit => (s::row_bigger(&diff, &grow_of(z).0, &old, &new), false),
        Fits::MuchBigger if fit && z.grow_to.is_some() => {
            let lv_mount = lv_grows(z).filter(|_| fill_lv).map(|(mount, _, _)| mount);
            let grows = lv_mount.unwrap_or_else(|| grow_of(z).0);
            (s::row_much_bigger_grow(&diff, &grows), false)
        }
        Fits::LittleBigger(_) | Fits::MuchBigger => (s::row_much_bigger(&diff), false),
    };
    let why = (smaller && !fit).then(|| s::NO_FIT_SMALLER.to_string());
    (Some(row), why)
}

/// The size line of a disk that can't be taken for its size, and why.
fn refused_size(z: &Size) -> (String, String) {
    // autorewritten
    let m = mount_of(z);
    match z.verdict.as_str() {
        "data_wont_fit" => {
            let (used, most) = (gb_given(z.used_bytes), gb_given(z.most_bytes));
            let need = gb_given(z.needed_bytes);
            (
                s::row_wont_fit(&m, &used, &most),
                s::wont_fit(&m, &used, &most, &need),
            )
        }
        "cant_resize" => {
            let why = match &z.why {
                Some(why) => line(why, cap::LINE),
                None => s::CANT_RESIZE_WHY.to_string(),
            };
            let used = z.used_bytes.map(gb);
            (
                s::row_cant_resize(&m, used.as_deref()),
                s::cant_resize(&why, &m, used.as_deref()),
            )
        }
        verdict => {
            let verdict = line(verdict, 32);
            (s::row_unknown(&verdict), s::unknown_verdict(&verdict))
        }
    }
}

#[cfg(test)]
pub(crate) fn size_line_for_test(
    src: &Pair,
    c: &Disk,
    fit: bool,
) -> (Option<String>, Option<String>) {
    size_line(src, c, fit, false)
}

/// The body rows an 80x24 screen has above a three-row list, OK and its
/// buttons (tests/screens/app-much-bigger-lv.txt fills them all).
const LV_BODY_ROOM: usize = 11;

/// Whether TEXT, wrapped as a dialog wraps it, fits `LV_BODY_ROOM`.
fn lv_body_fits(text: &str) -> bool {
    crate::text::wrap(
        &Clean::text(text, cap::PROBLEM),
        usize::from(crate::widgets::TEXT_W),
    )
    .len()
        <= LV_BODY_ROOM
}

impl App {
    /// The arguments every plan of this session has, `stage` its stage:
    /// the layout, the repository and its password file, the snapshot,
    /// the key files, every mapping chosen, `--erase` for each mapped
    /// target (a dry run too, J6) unless `erase` is false, the fit and the
    /// filesystems chosen.  The one place they are put together, so
    /// Review's plan and Restore's run are one list.
    pub(crate) fn full_load(&self, stage: Stage, erase: bool) -> Option<Load> {
        // autorewritten
        let mut l = Load::new(self.layout.as_deref()?, stage);
        // Once a run's keys_done wiped the secrets (holt-json.md's open
        // question 25), the runs left (boot, close) read no backup: no
        // repository, password, sftp key or snapshot is passed until the
        // password is typed again.
        if !self.secrets_wiped {
            l.repo = self.target().map(|t| t.place.url);
            l.password_file = self.password.clone();
            l.ssh_key = l.repo.as_deref().and_then(|r| self.ssh_key_for(r));
            l.repo_file = l.repo.as_deref().and_then(|r| self.repo_file_for(r));
            l.snapshot = self.snap_arg();
        }
        // Whatever secret the session holds now (a passphrase typed again
        // after the wipe too): a committing run hands them to bko-holt's
        // boot stage to wipe (holt_args, `--wipe-secret`).
        l.wipe_secrets = super::sys::secret_files(&self.session.dir);
        // Only the headers of the snapshot chosen.
        if let Some((dir, from)) = &self.headers {
            if *from == self.snap {
                l.luks_header_dir = Some(dir.clone());
            }
        }
        // Each NAME once: bko-holt refuses a NAME given again with another
        // file (ext-audit 013).  A name in two groups takes the first
        // group's file, as bko-holt itself did before it refused.
        for (_, names, file) in &self.keys {
            for name in names {
                if !l.key_files.iter().any(|(given, _)| given == name) {
                    l.key_files.push((name.clone(), file.clone()));
                }
            }
        }
        for (old, _, arg) in &self.map {
            if self.leave_out.contains(old) {
                continue;
            }
            l.map.push((old.clone(), arg.clone()));
            if erase {
                l.erase.push(arg.clone());
            }
        }
        l.fit = self
            .fit
            .iter()
            .map(|(old, fit, _)| (old.clone(), *fit))
            .collect();
        l.reformat = self.reformat.clone();
        l.accept_empty = self.accept_empty.clone();
        l.accept_luks_defaults = self.accept_luks_defaults.clone();
        l.leave_out_disk = self.leave_out.clone();
        Some(l)
    }

    /// `full_load` from Review's plan on (Review, Restore's runs, Try
    /// again's status and plan, Install without an entry's plan): each
    /// disk to be confirmed on Review, every mapped target, named with
    /// `--only-disk`, so bko-holt leaves every other disk attached alone
    /// (the stick, a backup drive, an old disk) and refuses a plan that
    /// would touch one (`bystander_touched`, approved 2026-12-09 by the
    /// user).  Disks' plans pass none: every disk there is a candidate.
    pub(crate) fn review_load(&self, stage: Stage, erase: bool) -> Option<Load> {
        let mut l = self.full_load(stage, erase)?;
        for (_, _, arg) in &self.map {
            if !l.only_disk.contains(arg) {
                l.only_disk.push(arg.clone());
            }
        }
        Some(l)
    }

    /// Run a load that writes one document (a plan, a status): its
    /// document, read; else where to go, its problem screen shown.
    pub(crate) fn holt_doc(
        &mut self,
        ui: &mut dyn Ui,
        l: &Load,
        format: &str,
        title: &str,
        text: &str,
    ) -> Result<crate::json::Value, Go> {
        // autorewritten
        let load = HoltCmd::Load(l);
        if let Some(f) = self.holt_lack(&load) {
            return Err(self.problem(ui, super::Problem::holt_lacks(s::SCR_DISKS, f)));
        }
        let mut cmd = self.holt_cmd(&load).ok_or(Go::Back)?;
        // A status is small; a plan carries the stages and the text.
        cmd.stdout_max = if l.stage == Stage::Status {
            plan::STATUS_MAX
        } else {
            plan::PLAN_MAX
        };
        cmd.timeout_ms = PLAN_MS;
        let out = self.run_job(ui, s::SCR_DISKS, title, o(text), cmd)?;
        document(&out, format)
            .and_then(|v| same_version(v, 1, self.version.as_deref()))
            .map_err(|why| self.plan_failed(ui, &why))
    }

    /// A plan, run and read.
    pub(crate) fn plan_run(&mut self, ui: &mut dyn Ui, l: &Load, text: &str) -> Result<Plan, Go> {
        let v = self.holt_doc(ui, l, "bko-holt-plan", s::PLANNING_TITLE, text)?;
        plan::read_plan(&v).map_err(|why| self.plan_failed(ui, &why))
    }

    pub(crate) fn status_run(&mut self, ui: &mut dyn Ui, l: &Load) -> Result<plan::Status, Go> {
        let v = self.holt_doc(ui, l, "bko-holt-status", s::STATUS_TITLE, s::STATUS_TEXT)?;
        plan::read_status(&v).map_err(|why| self.plan_failed(ui, &why))
    }

    /// bko-holt couldn't plan: its words, Try again, Shell, Report, Back.
    fn plan_failed(&mut self, ui: &mut dyn Ui, why: &str) -> Go {
        // autorewritten
        let p = super::Problem {
            code: "plan_failed",
            screen: s::SCR_DISKS,
            title: s::PLAN_FAILED_TITLE.to_string(),
            what: s::plan_failed_what(&line(why, cap::PROBLEM)),
            why: s::PLAN_FAILED_WHY.to_string(),
            todo: s::PLAN_FAILED_TODO.to_string(),
            fixes: Vec::new(),
            again: true,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }

    /// No layout to plan from: why, and the ways on.  A system.json that
    /// carries none (bko-holt's `no_layout`: the backup tool left it out
    /// for the stick's room, holt-json.md's open question 16) has its own:
    /// a newer backup holds it (open question 15), or, from a bko-holt
    /// that can't read a snapshot's own, this bko-rescue can't fetch it.
    fn no_layout(&mut self, ui: &mut dyn Ui, n: &super::layout::NoLayout) -> Go {
        // autorewritten
        let machine = self.chosen();
        let too_big = machine.is_some_and(super::stick::Machine::layout_too_big);
        // The stick's row says why it holds none (open question 18): the
        // advice for that reason alone.  Not said (an older bko-holt): the
        // words that offer room only if bko-holt's say so.
        let advice = machine
            .and_then(super::stick::Machine::no_layout)
            .map(|(_, advice)| advice);
        let todo = |first: &str, first_too_big: &str, not_said: &str| match advice {
            // Too big for any stick: the first words never offer another.
            Some(advice) if too_big => s::no_layout_todo(first_too_big, advice),
            Some(advice) => s::no_layout_todo(first, advice),
            None => not_said.to_string(),
        };
        let (why, todo) = match (n.none_on_stick, n.none_in_backup) {
            // The backup asked first holds none of its own either (open
            // question 15): a newer backup does.
            (true, true) => (
                s::NO_LAYOUT_IN_BACKUP_WHY,
                todo(
                    s::NO_LAYOUT_IN_BACKUP_FIRST,
                    s::NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG,
                    s::NO_LAYOUT_IN_BACKUP_TODO,
                ),
            ),
            (true, false) => (
                s::NO_LAYOUT_ON_STICK_WHY,
                todo(
                    s::NO_LAYOUT_ON_STICK_FIRST,
                    s::NO_LAYOUT_ON_STICK_FIRST_TOO_BIG,
                    s::NO_LAYOUT_ON_STICK_TODO,
                ),
            ),
            (false, _) => (s::NO_LAYOUT_WHY, s::NO_LAYOUT_TODO.to_string()),
        };
        let p = super::Problem {
            code: "no_layout",
            screen: s::SCR_DISKS,
            title: s::NO_LAYOUT_TITLE.to_string(),
            what: line(&n.what, cap::PROBLEM),
            why: why.to_string(),
            todo,
            fixes: Vec::new(),
            again: true,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }

    /// When the chosen backup was made, in full and its date alone, and
    /// its size.
    pub(crate) fn snap_when(&self) -> (String, String, Option<u64>) {
        // autorewritten
        let zone = match self.chosen() {
            Some(m) => self.zone_of(m),
            None => super::time::Zone::Offset,
        };
        let chosen = self.snap.as_ref();
        let Some(snap) = self.snaps.iter().find(|x| Some(&x.id) == chosen) else {
            return (String::new(), String::new(), None);
        };
        let full = zone.show(snap.time, snap.offset);
        // `22 Nov 2026`.
        let date = full.chars().take(11).collect();
        (full, date, snap.bytes)
    }

    /// The machine's name: the one chosen on the stick, else the one whose
    /// backups the repository has.
    pub(crate) fn host_name(&self) -> String {
        match (self.chosen(), &self.host) {
            (Some(m), _) => m.name().as_str().to_string(),
            (None, Some(host)) => line(host, cap::HOSTNAME),
            (None, None) => "this machine".to_string(),
        }
    }

    /// Put old disk SRC on candidate C, with the fit agreed (None: as it
    /// is).
    pub(crate) fn map_to(&mut self, src: &str, c: &Disk, fit: Option<(Fit, bool)>) {
        // autorewritten
        // What is left to do for a boot area names the disk it was to be on:
        // on another one, Review asks again.
        let stays = self
            .map
            .iter()
            .any(|(old, node, _)| old == src && *node == c.node);
        if !stays {
            let boot = std::mem::take(&mut self.accept_empty_boot);
            self.accept_empty
                .retain(|dev| !boot.iter().any(|(b, _)| b == dev));
        }
        // An old disk has one target, and a target one old disk.
        self.map
            .retain(|(old, node, _)| old != src && *node != c.node);
        self.map.push((src.to_string(), c.node.clone(), c.arg()));
        self.fit.retain(|(old, _, _)| old != src);
        if let Some((fit, decided)) = fit {
            self.fit.push((src.to_string(), fit, decided));
            // bko-holt refuses --reformat with --fit (a new type
            // has no figures to resize from): Advanced's choice goes, and
            // Review doesn't offer it again.
            self.reformat.clear();
        }
        // A yes to erase a target was for the disks chosen then.
        self.accept_empty.retain(|dev| !dev.starts_with("/dev/"));
        self.serials.clear();
    }

    // ---- The overview ----

    pub(crate) fn disks(&mut self, ui: &mut dyn Ui) -> Go {
        // autorewritten
        let p = match self.overview_plan(ui) {
            Ok(p) => p,
            Err(g) => return g,
        };
        let m = self.overview(&p, ui.full_screen());
        let g = match ui.menu(&m) {
            Answer::Ok(i) if i < p.disks.len() => {
                if self.leave_out.contains(&p.disks[i].source.name) {
                    self.left_out_again(ui, &p, i)
                } else {
                    self.one_disk(ui, &p, i).unwrap_or(Go::Stay)
                }
            }
            Answer::Button(B_DONE) => self.disks_done(ui, &p),
            // Its own Back goes to Snapshot.
            a => return Go::of(a),
        };
        // Inside Disks (a disk's list, its size screens, OK's plans and
        // what follows them), Back and a problem's Back come back to this
        // overview.
        if g == Go::Back { Go::Stay } else { g }
    }

    /// The plan the overview shows, for the choices made so far, with all
    /// that comes before it; else where to go.
    fn overview_plan(&mut self, ui: &mut dyn Ui) -> Result<Plan, Go> {
        // autorewritten
        // The stores the scan mounted, but the chosen one's, unmounted
        // first: one on a target disk would make its partition in use.
        self.release_stores();
        if let Err(e) = self.layout_file(ui) {
            return Err(match e {
                super::layout::LayoutErr::None(n) => self.no_layout(ui, &n),
                super::layout::LayoutErr::Go(g) => g,
            });
        }
        // The LUKS2 headers the layout kept, from the backup, before the
        // first plan (holt-json.md's open question 12).
        self.header_dir(ui)?;
        let l = self.full_load(Stage::Plan, true).ok_or(Go::Back)?;
        let p = self.plan_run(ui, &l, s::PLANNING)?;
        // The question names the old disks from it.
        self.plan = Some(p.clone());
        if self.leaves_out_more(ui, &p)? {
            // Planned again without them.
            return Err(Go::Stay);
        }
        Ok(p)
    }

    /// The old disks that hold none of the backup (audit 2026-12-14 A6):
    /// asked about once, before a disk is chosen for them, No the default.
    /// True: they are left out, so plan P is out of date.
    fn leaves_out_more(&mut self, ui: &mut dyn Ui, p: &Plan) -> Result<bool, Go> {
        // autorewritten
        let Some(x) = p.not_in_backup() else {
            return Ok(false);
        };
        let mut ask = x.disks.clone();
        ask.retain(|d| !self.leave_out.contains(d) && !self.leave_out_asked.contains(d));
        if ask.is_empty() {
            return Ok(false);
        }
        self.know_images(x);
        self.leave_out_asked.extend(ask.iter().cloned());
        let os = x.os.as_deref().or(p.os_name.as_deref());
        self.leave_out_question(ui, s::SCR_DISKS, os, &ask)
    }

    /// Old disk I, left out, was picked: asked again.  No takes it back in.
    fn left_out_again(&mut self, ui: &mut dyn Ui, p: &Plan, i: usize) -> Go {
        // autorewritten
        let src = &p.disks[i].source.name;
        let os = p.os_name.as_deref();
        match self.leave_out_question(ui, s::SCR_DISKS, os, std::slice::from_ref(src)) {
            Ok(true) => {}
            Ok(false) => {
                self.leave_out.retain(|x| x != src);
                self.serials.clear();
            }
            Err(g) => return g,
        }
        Go::Stay
    }

    /// The first old disk with nowhere to go.
    fn without_target(&self, p: &Plan) -> Option<usize> {
        p.disks
            .iter()
            .position(|d| d.target.is_none() && !self.leave_out.contains(&d.source.name))
    }

    /// The overview of plan P.  `disks_notice` is said on it once.
    fn overview(&mut self, p: &Plan, full_screen: bool) -> Menu {
        // autorewritten
        let host = self.host_name();
        let (_, date, _) = self.snap_when();
        let mut items = Vec::new();
        let mut plain = format!("{}\n", s::had_disks(&host, p.disks.len()));
        // Where the layout came from, first (layout.rs's `layout_note`).
        let mut after: Vec<String> = self.layout_note.iter().cloned().collect();
        let mut plain_after = after.clone();
        for (i, pair) in p.disks.iter().enumerate() {
            let (rows, lines, own) = self.where_it_goes(p, pair, &date);
            let head = old_disk(i, pair);
            items.push((o(&format!("{head}\n{}", rows.join("\n"))), Clean::default()));
            plain.push_str(&format!("{head}.\n"));
            for l in lines {
                plain.push_str(&format!("  {l}\n"));
            }
            if own {
                after.push(s::own_disk(i + 1, &host, &role(pair), &date));
            }
        }
        for c in p.candidates.iter().filter(|c| c.target_of.is_none()) {
            let (row, line) = unused_disk(c);
            after.push(row);
            plain_after.push(line);
        }

        let mut m = Menu::new(
            Chrome::ours(s::SCR_DISKS, s::DISKS_TITLE),
            o(&s::had_disks_choose(&host, p.disks.len())),
            items,
        );
        // Room for every disk's words, however many there are.
        m.after = Clean::text(&after.join("\n"), cap::PROBLEM * (1 + p.candidates.len()));
        m.chrome.keys = Some(o(s::DISKS_KEYS));
        let notice = self.disks_notice.take();
        m.notice = notice.map(|n| Clean::text(&n, cap::PROBLEM));
        // On the first old disk with nowhere to go, else on OK.
        match self.without_target(p) {
            Some(i) => m.start = i,
            None => m.focus_button = Some(0),
        }
        if full_screen {
            m.buttons = vec![Button::other(s::BTN_OK, None, B_DONE), Button::back()];
        } else {
            m.buttons = vec![
                Button::other(s::BTN_THESE_ARE_RIGHT, Some('o'), B_DONE),
                Button::back(),
                Button::shell(),
            ];
            plain.push_str(&plain_after.join("\n"));
            m.plain_text = Some(Clean::text(&plain, cap::PROBLEM * (4 + p.candidates.len())));
            m.plain_items = (1..=p.disks.len())
                .map(|n| o(&s::change_where(n)))
                .collect();
        }
        m
    }

    /// Where PAIR's old disk goes: its rows on the overview, its lines in
    /// plain mode, and whether that is the very same disk, which may have
    /// newer files than the backup of DATE.
    fn where_it_goes(&self, p: &Plan, pair: &Pair, date: &str) -> (Vec<String>, Vec<String>, bool) {
        // autorewritten
        let target = pair.target.as_ref();
        let Some((t, c)) = target.and_then(|t| Some((t, p.candidate(&t.node)?))) else {
            let (row, line) = if self.leave_out.contains(&pair.source.name) {
                (s::LEFT_OUT_ROW, s::PLAIN_LEFT_OUT)
            } else {
                (s::NO_TARGET, s::PLAIN_NO_TARGET)
            };
            return (vec![format!("  -> {row}")], vec![line.to_string()], false);
        };
        let by_you = t.matched_by == "map";
        let same = t.same_identity && !by_you;
        let serial = serial_of(c.serial.as_deref());
        let goes = if same {
            let by = match serial {
                _ if t.matched_by == "wwid" => s::BY_WWID.to_string(),
                Some(serial) => s::by_serial(&serial),
                None => s::BY_IDENTITY.to_string(),
            };
            s::same_disk(&by)
        } else {
            let name = disk_name(c.model.as_deref(), &c.node);
            s::goes_to(&name, &gb(c.size_bytes), serial.as_deref())
        };

        let mut rows = vec![format!("  -> {goes}")];
        let mut lines = Vec::new();
        if c.unread.is_some() {
            rows.push(format!("     {}", s::UNREAD));
            lines.push(format!("{}.", s::it(s::UNREAD)));
        }
        // "chosen by you" at the row's right end.
        let erased = format!("     {}", s::WILL_BE_ERASED);
        let room = 66usize.saturating_sub(erased.len());
        let chosen = if by_you { s::CHOSEN_BY_YOU } else { "" };
        rows.push(format!("{erased}{chosen:>room$}"));
        lines.push(s::plain_goes(&goes, by_you));
        lines.push(if same {
            s::plain_own(date)
        } else {
            s::PLAIN_ERASED.to_string()
        });
        (rows, lines, same)
    }

    /// OK on the overview: every old disk has somewhere to go, the plan
    /// with all of them named has no problem of the disks', and on.
    fn disks_done(&mut self, ui: &mut dyn Ui, p: &Plan) -> Go {
        // autorewritten
        if let Some(i) = self.without_target(p) {
            self.disks_notice = Some(s::missing_target(i + 1));
            return Go::Stay;
        }
        self.name_targets(p);
        match self.check_targets(ui) {
            Ok(true) => self.after_disks(ui),
            Ok(false) => Go::Stay,
            Err(g) => g,
        }
    }

    /// Each mapping of plan P named, so the plan reviewed can't move with
    /// the disks found.  One named so already isn't named again: `map_to`
    /// forgets answers given for the disks chosen.
    fn name_targets(&mut self, p: &Plan) {
        // autorewritten
        for d in &p.disks {
            let src = &d.source.name;
            let Some(c) = p.target_of(src) else {
                continue;
            };
            let named = |(old, node, _): &(String, String, String)| old == src && *node == c.node;
            if !self.map.iter().any(named) {
                let fit = self.fit.iter().find(|(old, _, _)| old == src);
                let fit = fit.map(|(_, fit, decided)| (*fit, *decided));
                self.map_to(src, c, fit);
            }
        }
    }

    /// The plan with every target named, then what is on them already.
    /// False: that plan has a problem of the disks', for the notice.
    fn check_targets(&mut self, ui: &mut dyn Ui) -> Result<bool, Go> {
        // autorewritten
        let l = self.full_load(Stage::Plan, true).ok_or(Go::Back)?;
        let p = self.plan_run(ui, &l, s::PLANNING)?;
        let problem = p
            .problems_in(plan::DISK_CODES)
            .next()
            .map(|x| s::disk_problem(&line(&x.text, cap::PROBLEM)));
        self.plan = Some(p);
        if problem.is_some() {
            self.disks_notice = problem;
            return Ok(false);
        }
        self.status = None;
        self.resume = None;
        // What bko-holt finds on these disks already: a resume's
        // passphrase is the one given then.
        let l = self.full_load(Stage::Status, false).ok_or(Go::Back)?;
        self.status = Some(self.status_run(ui, &l)?);
        Ok(true)
    }
}

/// A disk no old one goes on, below the overview's list, and in plain mode:
/// what is on it, or why it isn't offered.
fn unused_disk(c: &Disk) -> (String, String) {
    // autorewritten
    let name = disk_name(c.model.as_deref(), &c.node);
    let size = gb(c.size_bytes);
    if let Some((code, text)) = &c.refused {
        let why = refusal(code, text);
        return (
            format!("{:<14}{name}, {size}: {why}", s::NOT_OFFERED),
            format!("{} {name}, {size}: {why}.", s::NOT_OFFERED),
        );
    }
    let serial = match serial_of(c.serial.as_deref()) {
        Some(serial) => format!(", serial {serial}"),
        None => String::new(),
    };
    let holds = contents(c);
    (
        format!(
            "{:<14}{name}, {size}{serial}\n{:<14}{holds}",
            s::NOT_USED,
            ""
        ),
        format!(
            "{} {name}, {size}{serial}.\n  {}.",
            s::NOT_USED,
            s::it(&holds)
        ),
    )
}

impl App {
    // ---- One old disk ----

    /// The list for old disk I: None to go back to the overview (which
    /// plans again), else where to.
    fn one_disk(&mut self, ui: &mut dyn Ui, p: &Plan, i: usize) -> Option<Go> {
        let pair = p.disks.get(i)?.clone();
        let src = pair.source.name.clone();
        let offered: Vec<Disk> = p
            .candidates
            .iter()
            .filter(|c| c.refused.is_none() && c.target_of.as_deref().is_none_or(|t| t == src))
            .cloned()
            .collect();
        let host = self.host_name();
        let mut text = format!("{}\n  {}", s::from_backup_of(&host), old_disk(i, &pair));
        if let Some(x) = serial_of(pair.source.serial.as_deref()) {
            text.push_str(&format!("\n  serial {x}"));
        }
        text.push_str("\n\n");
        text.push_str(s::PUT_IT_ON);
        let (items, plain_items, blocked) = self.one_disk_rows(&pair, &offered);
        let mut after = Vec::new();
        for c in p
            .candidates
            .iter()
            .filter(|c| c.refused.is_none() && c.target_of.as_deref().is_some_and(|t| t != src))
        {
            let n = p
                .disks
                .iter()
                .position(|d| Some(d.source.name.as_str()) == c.target_of.as_deref())
                .map_or(0, |k| k + 1);
            after.push(format!(
                "{:<15}{}, {}",
                s::ALREADY_USED,
                disk_name(c.model.as_deref(), &c.node),
                s::for_old_disk(n)
            ));
        }
        for c in p.candidates.iter().filter(|c| c.refused.is_some()) {
            let (code, t) = c.refused.clone().unwrap_or_default();
            after.push(format!(
                "{:<15}{}, {}: {}",
                s::NOT_OFFERED,
                disk_name(c.model.as_deref(), &c.node),
                gb(c.size_bytes),
                refusal(&code, &t)
            ));
        }
        if offered.is_empty() {
            let m = Message::new(
                Chrome::ours(s::SCR_DISKS, &s::one_disk_title(i + 1, p.disks.len())),
                Clean::text(
                    &format!("{text}\n\n{}\n\n{}", s::NO_CANDIDATES, after.join("\n")),
                    cap::PROBLEM * (1 + p.candidates.len()),
                ),
            );
            return match ui.message(&m) {
                Answer::Ok(()) | Answer::Back => None,
                a => Some(Go::of(a)),
            };
        }
        let current = pair
            .target
            .as_ref()
            .and_then(|t| offered.iter().position(|c| c.node == t.node));
        let mut r = Radio::new(
            Chrome::ours(s::SCR_DISKS, &s::one_disk_title(i + 1, p.disks.len())),
            Clean::text(&text, cap::PROBLEM),
            items,
            Some(current.unwrap_or(0)),
        );
        r.after = Clean::text(&after.join("\n"), cap::PROBLEM * (1 + p.candidates.len()));
        r.blocked = blocked;
        r.plain_items = plain_items;
        r.chrome.keys = Some(o(s::ONE_DISK_KEYS));
        loop {
            match ui.radio(&r) {
                Answer::Ok(j) => {
                    let c = offered.get(j)?;
                    r.chosen = Some(j);
                    let refused = self.lv_refused.len();
                    match self.take(ui, p, &pair, c) {
                        Ok(true) => return None,
                        // A third row refused: its row says so now.
                        Ok(false) if self.lv_refused.len() != refused => {
                            (r.items, r.plain_items, r.blocked) =
                                self.one_disk_rows(&pair, &offered);
                        }
                        Ok(false) => continue,
                        Err(g) => return Some(g),
                    }
                }
                Answer::Back => return None,
                a => return Some(Go::of(a)),
            }
        }
    }

    /// The rows of old disk PAIR's list, one per OFFERED disk: its
    /// name, size and serial, what is on it and its size line, the plain
    /// mode's row, and why a row can't be taken.  Built again when the
    /// much bigger screen's third row was refused (`lv_refused`).
    fn one_disk_rows(
        &self,
        pair: &Pair,
        offered: &[Disk],
    ) -> (Vec<Clean>, Vec<Clean>, Vec<(usize, Clean)>) {
        let src = &pair.source.name;
        let mut items = Vec::new();
        let mut plain_items = Vec::new();
        let mut blocked = Vec::new();
        for (j, c) in offered.iter().enumerate() {
            let name = disk_name(c.model.as_deref(), &c.node);
            let serial = serial_of(c.serial.as_deref())
                .map(|x| format!("serial {x}"))
                .unwrap_or_else(|| s::NO_SERIAL.to_string());
            let lv_ok = self.fit_fill_lv
                && !self
                    .lv_refused
                    .iter()
                    .any(|(a, b)| *a == pair.source.name && *b == c.node);
            let (line, why) = size_line(pair, c, self.fit_per_disk, lv_ok);
            // The serial on a row of its own when it doesn't fit beside
            // the name: never cut.
            let first = format!("{name:<24}{:>7}  {serial}", gb(c.size_bytes));
            let mut rows = if first.chars().count() <= RADIO_ROW {
                vec![first]
            } else {
                vec![
                    format!("{name:<24}{:>7}", gb(c.size_bytes)),
                    format!("  {serial}"),
                ]
            };
            // The rest indented, wrapped at the row's end, never cut.
            for l in std::iter::once(contents(c)).chain(line.clone()) {
                for w in crate::text::wrap(&Clean::text(&l, cap::PROBLEM), RADIO_ROW - 2) {
                    rows.push(format!("  {}", w.as_str()));
                }
            }
            items.push(Clean::text(&rows.join("\n"), cap::PROBLEM));
            let short = match fits(c.size_for(src)) {
                Fits::MuchSmaller(_) | Fits::BeyondLimit => format!(": {}", s::MUCH_SMALLER),
                Fits::Refused => format!(": {}", s::TOO_SMALL),
                Fits::LittleSmaller(_) => format!(": {}", s::A_LITTLE_SMALLER),
                Fits::LittleBigger(_) | Fits::MuchBigger => format!(": {}", s::BIGGER),
                Fits::Same => String::new(),
            };
            plain_items.push(o(&format!("{name}, {}, {serial}{short}", gb(c.size_bytes))));
            if let Some(w) = why {
                blocked.push((j, Clean::text(&w, cap::PROBLEM)));
            }
        }
        (items, plain_items, blocked)
    }

    /// Candidate C taken for PAIR: true when it is (back to the
    /// overview), false to choose again, else where to go.
    fn take(&mut self, ui: &mut dyn Ui, p: &Plan, pair: &Pair, c: &Disk) -> Result<bool, Go> {
        let src = pair.source.name.clone();
        let z = c.size_for(&src).cloned().unwrap_or_default();
        match fits(c.size_for(&src)) {
            Fits::Same => {
                self.map_to(&src, c, None);
                Ok(true)
            }
            Fits::MuchBigger => self.much_bigger(ui, p, pair, c, s::MUCH_BIGGER_TITLE),
            // No --fit on this stick (`fit_per_disk`): a bigger disk keeps
            // the old sizes, and the list doesn't take a smaller one.
            Fits::LittleBigger(_) if !self.fit_per_disk => {
                self.much_bigger(ui, p, pair, c, s::LITTLE_BIGGER_TITLE)
            }
            Fits::LittleSmaller(_) | Fits::MuchSmaller(_) | Fits::BeyondLimit
                if !self.fit_per_disk =>
            {
                Ok(false)
            }
            Fits::LittleSmaller(pc) | Fits::LittleBigger(pc) => {
                self.size_offer(ui, p, pair, c, &z, pc)
            }
            Fits::MuchSmaller(f) => self.decide(ui, p, pair, c, &z, Some(f)),
            Fits::BeyondLimit => self.decide(ui, p, pair, c, &z, None),
            // The list doesn't take a refused row; this is the same.
            Fits::Refused => Ok(false),
        }
    }

    /// A second plan with the fit asked for SRC alone (`--fit SRC=...`),
    /// the pair mapped: its plan, or where to go.  Its run's output is Raw
    /// output's.
    fn fit_plan(&mut self, ui: &mut dyn Ui, src: &str, c: &Disk, fit: Fit) -> Result<Plan, Go> {
        let mut l = self.full_load(Stage::Plan, true).ok_or(Go::Back)?;
        l.map.retain(|(s, _)| s != src);
        l.erase.retain(|e| *e != c.arg());
        l.map.push((src.to_string(), c.arg()));
        l.erase.push(c.arg());
        l.fit.retain(|(s, _)| s != src);
        l.fit.push((src.to_string(), fit));
        self.plan_run(ui, &l, s::PLANNING_FIT)
    }

    /// bko-holt's refusal of SRC's fit in the second plan FP, if any: its
    /// text.
    fn fit_refusal(fp: &Plan, src: &str) -> Option<String> {
        fp.problems
            .iter()
            .find(|x| x.disk.as_deref() == Some(src) && plan::DISK_CODES.contains(&x.code.as_str()))
            .map(|x| x.text.clone())
    }

    /// The offer: a disk up to 10 % smaller (or only free space lost),
    /// or up to 10 % bigger.
    fn size_offer(
        &mut self,
        ui: &mut dyn Ui,
        p: &Plan,
        pair: &Pair,
        c: &Disk,
        z: &Size,
        pc: u64,
    ) -> Result<bool, Go> {
        let src = pair.source.name.clone();
        let fp = match self.fit_plan(ui, &src, c, Fit::Pct(pc)) {
            Ok(x) => x,
            Err(Go::Stay) => return Ok(false),
            Err(g) => return Err(g),
        };
        let smaller = c.size_bytes < pair.source.size_bytes;
        let (old_name, new_name) = (
            disk_name(pair.source.model.as_deref(), &src),
            disk_name(c.model.as_deref(), &c.node),
        );
        let n = p
            .disks
            .iter()
            .position(|d| d.source.name == src)
            .map_or(1, |k| k + 1);
        let diff = gb(c.size_bytes.abs_diff(pair.source.size_bytes));
        let mut text = s::was_is(
            n,
            &old_name,
            &gb(pair.source.size_bytes),
            &new_name,
            &gb(c.size_bytes),
            &diff,
            smaller,
        );
        // bko-holt's second plan has the last word: a refusal of this
        // pair there is shown, and nothing can be taken.
        let refused = fp.problems.iter().find(|x| {
            x.disk.as_deref() == Some(src.as_str()) && plan::DISK_CODES.contains(&x.code.as_str())
        });
        let m = mount_of(z);
        let (old, new) = (
            z.old_bytes.map(gb).unwrap_or_default(),
            z.new_bytes.map(gb).unwrap_or_default(),
        );
        let system = z.mount.as_deref() == Some("/");
        if let Some(x) = refused {
            text.push_str("\n\n");
            text.push_str(&s::fit_refused(Clean::line(&x.text, cap::PROBLEM).as_str()));
        } else if smaller && z.verdict == "smaller_slack" {
            text.push_str("\n\n");
            text.push_str(s::SLACK_TEXT);
        } else if smaller {
            text.push_str("\n\n");
            text.push_str(&s::shrink_text(
                system,
                &m,
                &old,
                &new,
                &pct(z.change_pct.unwrap_or(0.0)),
                z.used_bytes.map(gb).as_deref(),
                z.is_roomy(),
            ));
        } else {
            // What grows: the mount, or the partition alone where what is
            // mounted keeps its size (bko-holt's `grow.mount_stays`).
            let (g, stays) = grow_of(z);
            text.push_str("\n\n");
            text.push_str(&s::grow_text(
                system && stays.is_none(),
                &g,
                &old,
                &new,
                &pct(z.change_pct.unwrap_or(0.0)),
                &diff,
            ));
            if let Some(x) = stays {
                text.push('\n');
                text.push_str(&x);
            }
        }
        if smaller && refused.is_none() {
            text.push_str("\n\n");
            text.push_str(s::OR_ANOTHER);
        }
        let title = if smaller {
            s::LITTLE_SMALLER_TITLE
        } else {
            s::LITTLE_BIGGER_TITLE
        };
        let mut msg = Message::new(
            Chrome::ours(s::SCR_DISKS, title),
            Clean::text(&text, cap::PROBLEM),
        );
        msg.buttons = Vec::new();
        if refused.is_none() {
            msg.buttons.push(Button::other(
                if smaller { s::BTN_SHRINK } else { s::BTN_GROW },
                None,
                B_SHRINK,
            ));
            if !smaller {
                msg.buttons
                    .push(Button::other(s::BTN_KEEP_SIZES, None, B_KEEP));
            }
        }
        // A bigger disk's offer has Keep in its place (four buttons don't
        // fit the box); Esc and Back are the disk list either way.
        if smaller || refused.is_some() {
            msg.buttons
                .push(Button::other(s::BTN_ANOTHER_DISK, None, B_ANOTHER));
        }
        msg.buttons
            .push(Button::other(s::BTN_RAW, Some('o'), B_RAW));
        // A fix is never the default: another disk, or keeping the sizes.
        msg.focus = if refused.is_some() { 0 } else { 1 };
        msg.chrome.keys = Some(o(s::OFFER_KEYS));
        loop {
            match ui.message(&msg) {
                Answer::Button(B_SHRINK) => {
                    self.map_to(&src, c, Some((Fit::Pct(pc), false)));
                    return Ok(true);
                }
                Answer::Button(B_KEEP) => {
                    self.map_to(&src, c, None);
                    return Ok(true);
                }
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return Err(g);
                    }
                }
                Answer::Button(_) | Answer::Ok(()) | Answer::Back => return Ok(false),
                a => return Err(Go::of(a)),
            }
        }
    }

    /// More than 10 % smaller, the data fitting: the user decides, and
    /// nothing is chosen at first.  PC the fit (`--fit SRC=PCT` up to 99 %,
    /// `--fit SRC=fill` past it); None: an older bko-holt's `beyond_limit`,
    /// and only another disk is offered.
    fn decide(
        &mut self,
        ui: &mut dyn Ui,
        p: &Plan,
        pair: &Pair,
        c: &Disk,
        z: &Size,
        pc: Option<Fit>,
    ) -> Result<bool, Go> {
        let src = pair.source.name.clone();
        let mut refused: Option<String> = None;
        if let Some(pc) = pc {
            match self.fit_plan(ui, &src, c, pc) {
                Ok(fp) => {
                    refused = Self::fit_refusal(&fp, &src);
                }
                Err(Go::Stay) => return Ok(false),
                Err(g) => return Err(g),
            }
        }
        let (old_name, new_name) = (
            disk_name(pair.source.model.as_deref(), &src),
            disk_name(c.model.as_deref(), &c.node),
        );
        let n = p
            .disks
            .iter()
            .position(|d| d.source.name == src)
            .map_or(1, |k| k + 1);
        let diff = gb(c.size_bytes.abs_diff(pair.source.size_bytes));
        let m = mount_of(z);
        let (old, new) = (
            z.old_bytes.map(gb).unwrap_or_default(),
            z.new_bytes.map(gb).unwrap_or_default(),
        );
        let used = z.used_bytes.map(gb).unwrap_or_default();
        let mut text = s::was_is(
            n,
            &old_name,
            &gb(pair.source.size_bytes),
            &new_name,
            &gb(c.size_bytes),
            &diff,
            true,
        );
        text.push_str("\n\n");
        text.push_str(&s::decide_sizes(
            &m,
            &pct(z.change_pct.unwrap_or(0.0)),
            &old,
            &new,
            &used,
            pc.is_some(),
            z.is_roomy(),
        ));
        let mut rows = Vec::new();
        match (&refused, pc) {
            (Some(why), _) => {
                text.push_str("\n\n");
                text.push_str(&s::fit_refused(Clean::line(why, cap::PROBLEM).as_str()));
            }
            (None, Some(_)) => {
                text.push_str("\n\n");
                text.push_str(s::DECIDE_WHY);
                rows.push(o(&s::shrink_row(&m, &new, &new_name)));
            }
            (None, None) => {
                text.push_str("\n\n");
                text.push_str(s::BEYOND_LIMIT);
            }
        }
        rows.push(o(s::CHOOSE_ANOTHER));
        let shrink_row = rows.len() == 2;
        let mut r = Radio::new(
            Chrome::ours(s::SCR_DISKS, s::MUCH_SMALLER_TITLE),
            Clean::text(&text, cap::PROBLEM),
            rows.clone(),
            None,
        );
        r.none = o(s::CHOOSE_ONE_FIRST);
        r.plain_items = rows;
        r.buttons = vec![
            Button::ok(),
            Button::other(s::BTN_RAW, Some('o'), B_RAW),
            Button::back(),
        ];
        r.chrome.keys = Some(o(s::DECIDE_KEYS));
        loop {
            match ui.radio(&r) {
                Answer::Ok(0) if shrink_row => {
                    self.map_to(&src, c, pc.map(|x| (x, true)));
                    return Ok(true);
                }
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return Err(g);
                    }
                }
                Answer::Ok(_) | Answer::Back | Answer::Button(_) => return Ok(false),
                a => return Err(Go::of(a)),
            }
        }
    }

    /// More than 10 % bigger: keep the old sizes, chosen at first, or grow
    /// the largest partition to fill the disk (`--fit SRC=fill`), where
    /// bko-holt's `sizes[].grow` says it can.  Grow runs a second plan with
    /// it first, which has the last word: refused there, the row goes and
    /// the text gives bko-holt's reason.  Keeping runs none.  Where what
    /// is mounted keeps its size (`grow.mount_stays`), the row names the
    /// partition and the text says so; where an MBR entry's reach stops
    /// it (`grow.unused_bytes`), neither says it fills the disk.  A stick
    /// whose bko-holt has no `--fit` (`fit_per_disk`) offers Keep alone
    /// (a little bigger disk too, under TITLE).  Where the partition
    /// holds LVM and bko-holt says the LV of what is mounted can grow with
    /// it (`grow.lv`, `fit_fill_lv`: holt-json.md's open question 37), a
    /// third row grows both (`--fit SRC=fill-lv`), its second plan having
    /// the last word as Grow's does; where it can't, the text gives
    /// bko-holt's reason.
    fn much_bigger(
        &mut self,
        ui: &mut dyn Ui,
        p: &Plan,
        pair: &Pair,
        c: &Disk,
        title: &str,
    ) -> Result<bool, Go> {
        let src = pair.source.name.clone();
        let z = c.size_for(&src).cloned().unwrap_or_default();
        let (old_name, new_name) = (
            disk_name(pair.source.model.as_deref(), &src),
            disk_name(c.model.as_deref(), &c.node),
        );
        let n = p
            .disks
            .iter()
            .position(|d| d.source.name == src)
            .map_or(1, |k| k + 1);
        let diff = gb(c.size_bytes.abs_diff(pair.source.size_bytes));
        let (m, stays) = grow_of(&z);
        let old = z.old_bytes.map(gb).unwrap_or_default();
        let unused = (z.grow_unused > 0).then(|| gb(z.grow_unused));
        let mut why_not = z
            .grow_why
            .as_deref()
            .map(|w| Clean::line(w, cap::LINE).as_str().to_string());
        let mut new = z.grow_to.map(gb);
        if !self.fit_per_disk {
            new = None;
            why_not = Some(s::NO_FIT_ON_STICK.to_string());
        }
        // The third row: the LV with the partition, where the stick's
        // bko-holt takes it.
        let lv_on = self.fit_fill_lv && stays.is_some();
        let lv_luks = z.grow_lv.as_ref().is_some_and(|l| l.luks);
        let lv_old = z
            .grow_lv
            .as_ref()
            .and_then(|l| l.old_bytes)
            .map(gb)
            .unwrap_or_default();
        let mut lv = lv_grows(&z).filter(|_| lv_on);
        let mut lv_why = z
            .grow_lv
            .as_ref()
            .filter(|l| lv_on && !l.possible)
            .and_then(|l| l.why.as_deref())
            .map(why_short);
        let lv_mount = z
            .grow_lv
            .as_ref()
            .and_then(|l| l.mount.clone())
            .or(z.mount.clone())
            .map(|m| Clean::line(&m, 64).as_str().to_string());
        loop {
            let mut text = s::was_is(
                n,
                &old_name,
                &gb(pair.source.size_bytes),
                &new_name,
                &gb(c.size_bytes),
                &diff,
                false,
            );
            text.push_str("\n\n");
            match (&lv, &new) {
                (Some((lm, name, to)), Some(nw)) => {
                    let x = s::GrowLvText {
                        part: &m,
                        mount: lm,
                        lv: name,
                        luks: lv_luks,
                    };
                    // Whole where it fits the screen beside the three
                    // rows; else its last sentences go, never the figures.
                    let head = std::mem::take(&mut text);
                    for drop in 0..=2 {
                        text = format!(
                            "{head}{}",
                            s::much_bigger_lv_text_short(
                                &diff,
                                &x,
                                (&old, nw),
                                (&lv_old, &gb(*to)),
                                unused.as_deref(),
                                drop
                            )
                        );
                        if lv_body_fits(&text) {
                            break;
                        }
                    }
                }
                _ => {
                    text.push_str(&s::much_bigger_text(
                        &diff,
                        &m,
                        new.as_deref().map(|nw| (old.as_str(), nw)),
                        why_not.as_deref(),
                        unused.as_deref(),
                    ));
                    // Where the LV can't grow with it, bko-holt's reason
                    // is why what is mounted keeps its size.
                    if let (Some(x), Some(_)) = (&stays, &new) {
                        text.push('\n');
                        match &lv_why {
                            Some(w) => text.push_str(&s::stays(lv_mount.as_deref(), w)),
                            None => text.push_str(x),
                        }
                    }
                }
            }
            let mut rows = vec![o(&s::keep_row(&diff))];
            if let Some(nw) = &new {
                rows.push(o(&s::grow_row(&m, nw, unused.is_some())));
                if let Some((lm, name, to)) = &lv {
                    rows.push(o(&s::grow_lv_row(&m, lm, name, &gb(*to), unused.is_some())));
                }
            }
            // DECISION(bigger-disk-keeps-sizes): on a much bigger disk, keeping the old sizes is
            // chosen at first. Alternative: Grow is. User, 2026-11-24.
            let mut r = Radio::new(
                Chrome::ours(s::SCR_DISKS, title),
                Clean::text(&text, cap::PROBLEM),
                rows.clone(),
                Some(0),
            );
            r.plain_items = rows;
            r.empty_takes = true;
            r.buttons = vec![
                Button::ok(),
                Button::other(s::BTN_RAW, Some('o'), B_RAW),
                Button::back(),
            ];
            r.chrome.keys = Some(o(s::MUCH_BIGGER_KEYS));
            loop {
                match ui.radio(&r) {
                    Answer::Ok(1) if new.is_some() => {
                        let fp = match self.fit_plan(ui, &src, c, Fit::Fill) {
                            Ok(x) => x,
                            Err(Go::Stay) => return Ok(false),
                            Err(g) => return Err(g),
                        };
                        if let Some(why) = Self::fit_refusal(&fp, &src) {
                            new = None;
                            why_not = Some(Clean::line(&why, cap::LINE).as_str().to_string());
                            break;
                        }
                        self.map_to(&src, c, Some((Fit::Fill, true)));
                        return Ok(true);
                    }
                    // The third row: refused by its second plan, the row
                    // goes and the text says why.
                    Answer::Ok(2) if new.is_some() && lv.is_some() => {
                        let fp = match self.fit_plan(ui, &src, c, Fit::FillLv) {
                            Ok(x) => x,
                            Err(Go::Stay) => return Ok(false),
                            Err(g) => return Err(g),
                        };
                        if let Some(why) = Self::fit_refusal(&fp, &src) {
                            lv = None;
                            lv_why = Some(why_short(&why));
                            self.lv_refused.push((src.clone(), c.node.clone()));
                            break;
                        }
                        self.map_to(&src, c, Some((Fit::FillLv, true)));
                        return Ok(true);
                    }
                    Answer::Ok(_) => {
                        self.map_to(&src, c, None);
                        return Ok(true);
                    }
                    Answer::Button(B_RAW) => {
                        if let Some(g) = self.raw_view(ui) {
                            return Err(g);
                        }
                    }
                    Answer::Back | Answer::Button(_) => return Ok(false),
                    a => return Err(Go::of(a)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The much bigger screen's body with its third row (review of
    /// 2026-12-10): rescue-screens.md's own case whole; long models, an
    /// Ubuntu LV on NVMe inside LUKS and the MBR wording drop the last
    /// sentences, and then fit.
    #[test]
    fn the_lv_body_fits_the_screen() {
        let body = |old: &str, new: &str, x: &s::GrowLvText, unused: Option<&str>, drop: usize| {
            let mut t = s::was_is(1, old, "500 GB", new, "2.50 TB", "2.00 TB", false);
            t.push_str("\n\n");
            t + &s::much_bigger_lv_text_short(
                "2.00 TB",
                x,
                ("465 GB", "2.20 TB"),
                ("448 GB", "2.10 TB"),
                unused,
                drop,
            )
        };
        let x = s::GrowLvText {
            part: "sda3",
            mount: "/",
            lv: "vg/root",
            luks: true,
        };
        assert!(lv_body_fits(&body(
            "Samsung SSD 870 EVO 500GB",
            "CT1000P3PSSD8",
            &x,
            None,
            0
        )));
        let x = s::GrowLvText {
            part: "nvme0n1p3",
            mount: "/",
            lv: "ubuntu-vg/ubuntu-lv",
            luks: true,
        };
        let (old, new) = (
            "Samsung SSD 990 PRO with Heatsink 2TB",
            "WD_BLACK SN850X HS 4000GB with Heatsink",
        );
        assert!(!lv_body_fits(&body(old, new, &x, Some("80.0 GB"), 0)));
        assert!((0..=2).any(|d| lv_body_fits(&body(old, new, &x, Some("80.0 GB"), d))));
    }

    #[test]
    fn contents_and_refusals_in_words() {
        let mut d = Disk {
            node: "sdb".into(),
            blank: true,
            ..Disk::default()
        };
        assert_eq!(contents(&d), s::BLANK);
        d.blank = false;
        d.contents = vec![plan::Content {
            dev: "sdb1".into(),
            kind: Some("ext4".into()),
            label: Some("photos".into()),
            size_bytes: None,
            used_bytes: Some(312_000_000_000),
        }];
        assert_eq!(
            contents(&d),
            "has data: 1 partition, ext4 \"photos\", 312 GB used"
        );
        // A read error: never "blank", and said of what was found too.
        d.unread = Some("sdb1 can't be read at byte 0 (Input/output error (os error 5))".into());
        assert_eq!(
            contents(&d),
            format!(
                "has data: 1 partition, ext4 \"photos\", 312 GB used; {}",
                s::UNREAD
            )
        );
        d.contents.clear();
        assert_eq!(contents(&d), s::UNREAD);
        assert_eq!(
            s::it(&contents(&d)),
            "It can't all be read, and may be failing"
        );
        assert_eq!(refusal("boot_disk", "x"), s::REFUSED_STICK);
        assert_eq!(
            refusal("frobbed", "sdq is frobbed\u{1b}[2J"),
            "sdq is frobbed?[2J",
            "an unknown code: bko-holt's text, cleaned"
        );
    }
}
