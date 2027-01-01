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
//!   the data lets it (past 99 % with `--fit SRC=fill`), and a much bigger
//!   disk can be grown to fill (the same) where `sizes[].grow` says it can.  The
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
            // has no figures to resize from): Advanced's choice goes, which
            // the overview says, and Review doesn't offer it again.
            if !self.reformat.is_empty() {
                self.reformat.clear();
                self.disks_notice = Some(s::ADVANCED_DROPPED.to_string());
            }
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
        let mut l = self.full_load(Stage::Plan, true).ok_or(Go::Back)?;
        // The sizes are judged as backed up: bko-holt knows none of a
        // filesystem of a new type, and would refuse every fit.
        l.reformat.clear();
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
        // autoreviewed: original kept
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
        // autoreviewed: original kept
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
        // autoreviewed: original kept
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
}

/// The body rows an 80x24 screen has above a three-row list, OK and its
/// buttons (tests/screens/app-much-bigger-lv.txt fills them all).
const LV_BODY_ROOM: usize = 11;

/// Whether TEXT, wrapped as a dialog wraps it, fits `LV_BODY_ROOM`.
fn lv_body_fits(text: &str) -> bool {
    let width = usize::from(crate::widgets::TEXT_W);
    crate::text::wrap(&Clean::text(text, cap::PROBLEM), width).len() <= LV_BODY_ROOM
}

/// How each size screen begins: old disk PAIR, C chosen for it, and by how
/// much that is smaller or bigger.
fn was_is(p: &Plan, pair: &Pair, c: &Disk, smaller: bool) -> String {
    // autorewritten
    let old = &pair.source;
    let i = p.disks.iter().position(|d| d.source.name == old.name);
    s::was_is(
        i.map_or(1, |i| i + 1),
        &disk_name(old.model.as_deref(), &old.name),
        &gb(old.size_bytes),
        &disk_name(c.model.as_deref(), &c.node),
        &gb(c.size_bytes),
        &gb(c.size_bytes.abs_diff(old.size_bytes)),
        smaller,
    )
}

/// Where a second plan that wasn't made leads: Try again is the list, to
/// choose again.
fn no_second_plan(g: Go) -> Result<bool, Go> {
    if g == Go::Stay { Ok(false) } else { Err(g) }
}

fn raw_button() -> Button {
    Button::other(s::BTN_RAW, Some('o'), B_RAW)
}

impl App {
    /// A second plan with FIT asked for SRC alone (`--fit SRC=...`), the
    /// pair mapped: bko-holt's reason where it refuses that, which is the
    /// last word on it.  Err: no plan, and where to go.  The run's output
    /// is Raw output's.
    fn fit_refusal(
        &mut self,
        ui: &mut dyn Ui,
        src: &str,
        c: &Disk,
        fit: Fit,
    ) -> Result<Option<String>, Go> {
        // autorewritten
        let mut l = self.full_load(Stage::Plan, true).ok_or(Go::Back)?;
        l.map.retain(|(old, _)| old != src);
        l.map.push((src.to_string(), c.arg()));
        l.erase.retain(|e| *e != c.arg());
        l.erase.push(c.arg());
        l.fit.retain(|(old, _)| old != src);
        l.fit.push((src.to_string(), fit));
        // Taking the fit drops it (`map_to`).
        l.reformat.clear();
        let p = self.plan_run(ui, &l, s::PLANNING_FIT)?;
        let refused = p
            .problems_in(plan::DISK_CODES)
            .find(|x| x.disk.as_deref() == Some(src));
        Ok(refused.map(|x| x.text.clone()))
    }

    /// R's answer, Raw output shown as often as it is asked for.
    fn radio_or_raw(&mut self, ui: &mut dyn Ui, r: &Radio) -> Result<Answer<usize>, Go> {
        // autorewritten
        loop {
            match ui.radio(r) {
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return Err(g);
                    }
                }
                a => return Ok(a),
            }
        }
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
        // autorewritten
        let src = &pair.source.name;
        let refused = match self.fit_refusal(ui, src, c, Fit::Pct(pc)) {
            Ok(refused) => refused,
            Err(g) => return no_second_plan(g),
        };
        let smaller = c.size_bytes < pair.source.size_bytes;
        let mut text = was_is(p, pair, c, smaller);
        text.push_str("\n\n");
        // bko-holt's second plan has the last word: a refusal of this
        // pair there is shown, and nothing can be taken.
        text.push_str(&match &refused {
            Some(why) => s::fit_refused(&line(why, cap::PROBLEM)),
            None if smaller => format!("{}\n\n{}", shrink_words(z), s::OR_ANOTHER),
            None => grow_words(z, &gb(c.size_bytes.abs_diff(pair.source.size_bytes))),
        });
        let title = if smaller {
            s::LITTLE_SMALLER_TITLE
        } else {
            s::LITTLE_BIGGER_TITLE
        };
        let mut m = Message::new(
            Chrome::ours(s::SCR_DISKS, title),
            Clean::text(&text, cap::PROBLEM),
        );
        let another = Button::other(s::BTN_ANOTHER_DISK, None, B_ANOTHER);
        m.buttons = if refused.is_some() {
            vec![another, raw_button()]
        } else if smaller {
            let shrink = Button::other(s::BTN_SHRINK, None, B_SHRINK);
            vec![shrink, another, raw_button()]
        } else {
            // Keep in Another's place (four buttons don't fit the box);
            // Esc and Back are the disk list either way.
            let grow = Button::other(s::BTN_GROW, None, B_SHRINK);
            let keep = Button::other(s::BTN_KEEP_SIZES, None, B_KEEP);
            vec![grow, keep, raw_button()]
        };
        // A fix is never the default: another disk, or keeping the sizes.
        m.focus = if refused.is_some() { 0 } else { 1 };
        m.chrome.keys = Some(o(s::OFFER_KEYS));
        loop {
            let fit = match ui.message(&m) {
                Answer::Button(B_SHRINK) => Some((Fit::Pct(pc), false)),
                Answer::Button(B_KEEP) => None,
                Answer::Button(B_RAW) => {
                    if let Some(g) = self.raw_view(ui) {
                        return Err(g);
                    }
                    continue;
                }
                Answer::Button(_) | Answer::Ok(()) | Answer::Back => return Ok(false),
                a => return Err(Go::of(a)),
            };
            self.map_to(src, c, fit);
            return Ok(true);
        }
    }

    /// More than 10 % smaller, the data fitting: the user decides, and
    /// nothing is chosen at first.  FIT is `--fit SRC=PCT` up to 99 %,
    /// `--fit SRC=fill` past it; None: an older bko-holt's `beyond_limit`,
    /// and only another disk is offered.
    fn decide(
        &mut self,
        ui: &mut dyn Ui,
        p: &Plan,
        pair: &Pair,
        c: &Disk,
        z: &Size,
        fit: Option<Fit>,
    ) -> Result<bool, Go> {
        // autorewritten
        let src = &pair.source.name;
        let refused = match fit.map(|fit| self.fit_refusal(ui, src, c, fit)) {
            None => None,
            Some(Ok(refused)) => refused,
            Some(Err(g)) => return no_second_plan(g),
        };
        let (part, new) = (mount_of(z), gb_given(z.new_bytes));
        let sizes = s::decide_sizes(
            &part,
            &change_of(z),
            &gb_given(z.old_bytes),
            &new,
            &gb_given(z.used_bytes),
            fit.is_some(),
            z.is_roomy(),
        );
        // The fit that can be taken, if any, and what there is to say of it.
        let (shrink, say) = match (refused, fit) {
            (Some(why), _) => (None, s::fit_refused(&line(&why, cap::PROBLEM))),
            (None, Some(fit)) => (Some(fit), s::DECIDE_WHY.to_string()),
            (None, None) => (None, s::BEYOND_LIMIT.to_string()),
        };
        let text = format!("{}\n\n{sizes}\n\n{say}", was_is(p, pair, c, true));
        let mut rows = vec![o(s::CHOOSE_ANOTHER)];
        if shrink.is_some() {
            let name = disk_name(c.model.as_deref(), &c.node);
            rows.insert(0, o(&s::shrink_row(&part, &new, &name)));
        }
        let mut r = Radio::new(
            Chrome::ours(s::SCR_DISKS, s::MUCH_SMALLER_TITLE),
            Clean::text(&text, cap::PROBLEM),
            rows.clone(),
            None,
        );
        r.none = o(s::CHOOSE_ONE_FIRST);
        r.plain_items = rows;
        r.buttons = vec![Button::ok(), raw_button(), Button::back()];
        r.chrome.keys = Some(o(s::DECIDE_KEYS));
        match (self.radio_or_raw(ui, &r)?, shrink) {
            (Answer::Ok(0), Some(fit)) => {
                self.map_to(src, c, Some((fit, true)));
                Ok(true)
            }
            (Answer::Ok(_) | Answer::Back | Answer::Button(_), _) => Ok(false),
            (a, _) => Err(Go::of(a)),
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
        // autorewritten
        let src = &pair.source.name;
        let z = c.size_for(src).cloned().unwrap_or_default();
        let diff = gb(c.size_bytes.abs_diff(pair.source.size_bytes));
        let head = was_is(p, pair, c, false);
        let mut room = Room::new(&z, diff, self.fit_fill_lv);
        if !self.fit_per_disk {
            room.no_grow(s::NO_FIT_ON_STICK.to_string());
        }
        // Round again only after a refusal, with what was refused gone.
        loop {
            let rows = room.rows();
            // DECISION(bigger-disk-keeps-sizes): on a much bigger disk, keeping the old sizes is
            // chosen at first. Alternative: Grow is. User, 2026-11-24.
            let mut r = Radio::new(
                Chrome::ours(s::SCR_DISKS, title),
                Clean::text(&room.text(&head), cap::PROBLEM),
                rows.clone(),
                Some(0),
            );
            r.plain_items = rows;
            r.empty_takes = true;
            r.buttons = vec![Button::ok(), raw_button(), Button::back()];
            r.chrome.keys = Some(o(s::MUCH_BIGGER_KEYS));
            let fit = match self.radio_or_raw(ui, &r)? {
                Answer::Ok(1) if room.grown.is_some() => Fit::Fill,
                Answer::Ok(2) if room.grown.is_some() && room.lv.is_some() => Fit::FillLv,
                Answer::Ok(_) => {
                    self.map_to(src, c, None);
                    return Ok(true);
                }
                Answer::Back | Answer::Button(_) => return Ok(false),
                a => return Err(Go::of(a)),
            };
            match self.fit_refusal(ui, src, c, fit) {
                Ok(None) => {
                    self.map_to(src, c, Some((fit, true)));
                    return Ok(true);
                }
                Ok(Some(why)) if fit == Fit::FillLv => {
                    room.no_lv(&why);
                    self.lv_refused.push((src.clone(), c.node.clone()));
                }
                Ok(Some(why)) => room.no_grow(line(&why, cap::LINE)),
                Err(g) => return no_second_plan(g),
            }
        }
    }
}

/// The offer's words on a shrink that bko-holt takes.
fn shrink_words(z: &Size) -> String {
    // autorewritten
    if z.verdict == "smaller_slack" {
        return s::SLACK_TEXT.to_string();
    }
    s::shrink_text(
        z.mount.as_deref() == Some("/"),
        &mount_of(z),
        &gb_given(z.old_bytes),
        &gb_given(z.new_bytes),
        &change_of(z),
        z.used_bytes.map(gb).as_deref(),
        z.is_roomy(),
    )
}

/// The offer's words on a grow that bko-holt takes, the disk DIFF bigger.
/// What grows is the mount, or the partition alone where what is mounted
/// keeps its size (bko-holt's `grow.mount_stays`).
fn grow_words(z: &Size, diff: &str) -> String {
    let (part, stays) = grow_of(z);
    let system = z.mount.as_deref() == Some("/") && stays.is_none();
    let (old, new) = (gb_given(z.old_bytes), gb_given(z.new_bytes));
    let grow = s::grow_text(system, &part, &old, &new, &change_of(z), diff);
    match stays {
        Some(stays) => format!("{grow}\n{stays}"),
        None => grow,
    }
}

/// What the much bigger screen says and offers of the new room.
struct Room<'a> {
    z: &'a Size,
    /// How much of it there is.
    diff: String,
    /// What Grow grows, and what is said of the mount that doesn't
    /// (`grow_of`).
    part: String,
    stays: Option<String>,
    /// The size Grow makes it.  None: no Grow, nor the third row; `why_not`
    /// says why, where that is known.
    grown: Option<String>,
    why_not: Option<String>,
    /// The third row's LV (`lv_grows`).  None: no such row; `lv_why` says
    /// why, where bko-holt does.
    lv: Option<(String, String, u64)>,
    lv_why: Option<String>,
}

impl Room<'_> {
    /// As Z gives it.  FILL_LV: the stick's bko-holt takes `--fit
    /// SRC=fill-lv` (`fit_fill_lv`).
    fn new(z: &Size, diff: String, fill_lv: bool) -> Room<'_> {
        // autorewritten
        let (part, stays) = grow_of(z);
        // Only where Grow leaves the mount its size is there more to grow.
        let lv_on = fill_lv && stays.is_some();
        let stuck = z.grow_lv.as_ref().filter(|lv| lv_on && !lv.possible);
        Room {
            z,
            diff,
            part,
            stays,
            grown: z.grow_to.map(gb),
            why_not: z.grow_why.as_deref().map(|why| line(why, cap::LINE)),
            lv: lv_grows(z).filter(|_| lv_on),
            lv_why: stuck.and_then(|lv| lv.why.as_deref()).map(why_short),
        }
    }

    fn no_grow(&mut self, why: String) {
        self.grown = None;
        self.why_not = Some(why);
    }

    /// The third row was refused, WHY in bko-holt's words.
    fn no_lv(&mut self, why: &str) {
        self.lv = None;
        self.lv_why = Some(why_short(why));
    }

    /// What Grow leaves unused all the same (an MBR entry's reach).
    fn unused(&self) -> Option<String> {
        (self.z.grow_unused > 0).then(|| gb(self.z.grow_unused))
    }

    /// Keep, Grow, and Grow with the LV: those there are.
    fn rows(&self) -> Vec<Clean> {
        // autorewritten
        let mut rows = vec![o(&s::keep_row(&self.diff))];
        if let Some(grown) = &self.grown {
            let short = self.z.grow_unused > 0;
            rows.push(o(&s::grow_row(&self.part, grown, short)));
            if let Some((mount, name, to)) = &self.lv {
                let row = s::grow_lv_row(&self.part, mount, name, &gb(*to), short);
                rows.push(o(&row));
            }
        }
        rows
    }

    /// The screen's text, HEAD first.
    fn text(&self, head: &str) -> String {
        // autorewritten
        if let (Some(grown), Some(lv)) = (&self.grown, &self.lv) {
            return self.lv_text(head, grown, lv);
        }
        let old = gb_given(self.z.old_bytes);
        let mut text = s::much_bigger_text(
            &self.diff,
            &self.part,
            self.grown.as_deref().map(|grown| (old.as_str(), grown)),
            self.why_not.as_deref(),
            self.unused().as_deref(),
        );
        if let (Some(stays), Some(_)) = (&self.stays, &self.grown) {
            text.push('\n');
            // Where the LV can't grow with it, bko-holt's reason is why
            // what is mounted keeps its size.
            match &self.lv_why {
                Some(why) => text.push_str(&s::stays(self.lv_mount().as_deref(), why)),
                None => text.push_str(stays),
            }
        }
        format!("{head}\n\n{text}")
    }

    /// The text with the third row: whole where it fits the screen beside
    /// the three rows; else its last sentences go, never the figures.
    fn lv_text(&self, head: &str, grown: &str, lv: &(String, String, u64)) -> String {
        // autorewritten
        let (mount, name, to) = lv;
        let was = self.z.grow_lv.as_ref();
        let x = s::GrowLvText {
            part: &self.part,
            mount,
            lv: name,
            luks: was.is_some_and(|lv| lv.luks),
        };
        let (old, lv_old) = (
            gb_given(self.z.old_bytes),
            gb_given(was.and_then(|lv| lv.old_bytes)),
        );
        let (lv_new, unused) = (gb(*to), self.unused());
        let without = |sentences: usize| {
            let text = s::much_bigger_lv_text_short(
                &self.diff,
                &x,
                (&old, grown),
                (&lv_old, &lv_new),
                unused.as_deref(),
                sentences,
            );
            format!("{head}\n\n{text}")
        };
        // Two may go; without both it stands, fitting or not.
        (0..2)
            .map(without)
            .find(|text| lv_body_fits(text))
            .unwrap_or_else(|| without(2))
    }

    /// The mount that keeps its size: the LV's, else the partition's.
    fn lv_mount(&self) -> Option<String> {
        let lv = self.z.grow_lv.as_ref();
        let mount = lv.and_then(|lv| lv.mount.as_ref());
        mount.or(self.z.mount.as_ref()).map(|m| line(m, 64))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use super::*;
    use crate::app::{Opts, Os, Snap, Step, Where, sys};
    use crate::secret::Secret;
    use crate::ui::{Act, Input, Password, Progress, Question, TextView, Tick, Words};

    const GB: u64 = 1_000_000_000;

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    // Words.

    #[test]
    fn an_old_disk_in_words() {
        // autorewritten
        assert_eq!(disk_name(Some("Crucial P3"), "sdb"), "Crucial P3");
        assert_eq!(disk_name(Some(" P3 "), "sdb"), " P3 ");
        assert_eq!(disk_name(Some("  "), "sdb"), "sdb");
        assert_eq!(disk_name(None, "sdb"), "sdb");
        assert_eq!(disk_name(Some(&"x".repeat(50)), "sdb").len(), cap::MODEL);
        assert_eq!(serial_of(None), None);
        assert_eq!(serial_of(Some("a\u{1b}b")), some("a?b"));
        assert_eq!(serial_of(Some(&"x".repeat(50))).unwrap().len(), cap::SERIAL);

        let mut p = Pair::default();
        p.source.name = "vda".into();
        p.source.size_bytes = 500 * GB;
        assert_eq!(role(&p), s::ROLE_NOTHING);
        p.source.mounts = ["/srv", "/a\n", "/b", "/c"].map(String::from).into();
        assert_eq!(role(&p), "/srv, /a?, /b", "the first three");
        assert_eq!(old_disk(1, &p), "Old disk 2: vda, 500 GB, /srv, /a?, /b");
        p.source.mounts.push("/".into());
        assert_eq!(role(&p), s::ROLE_SYSTEM, "wherever / comes");
        p.source.mounts.clear();
        p.source.system = true;
        assert_eq!(role(&p), s::ROLE_SYSTEM);
    }

    #[test]
    fn contents_and_refusals_in_words() {
        // autorewritten
        let mut d = Disk {
            node: "sdb".into(),
            blank: true,
            ..Disk::default()
        };
        assert_eq!(contents(&d), s::BLANK);
        d.blank = false;
        assert_eq!(contents(&d), s::BLANK, "nothing found");
        let photos = plan::Content {
            dev: "sdb1".into(),
            kind: Some("ext4".into()),
            label: Some("photos".into()),
            size_bytes: None,
            used_bytes: Some(312 * GB),
        };
        d.contents = vec![photos.clone()];
        let one = "has data: 1 partition, ext4 \"photos\", 312 GB used";
        assert_eq!(contents(&d), one);
        // A read error: never "blank", and said of what was found too.
        d.unread = Some("sdb1 can't be read at byte 0 (Input/output error (os error 5))".into());
        assert_eq!(contents(&d), format!("{one}; {}", s::UNREAD));
        d.contents.clear();
        assert_eq!(contents(&d), s::UNREAD);
        assert_eq!(
            s::it(&contents(&d)),
            "It can't all be read, and may be failing"
        );
        d.blank = true;
        assert_eq!(contents(&d), s::UNREAD);

        // Two are named; one on the whole disk is no partition.
        d = Disk {
            node: "sdb".into(),
            ..Disk::default()
        };
        let whole = plan::Content {
            dev: "sdb".into(),
            label: Some(String::new()),
            ..plan::Content::default()
        };
        d.contents = vec![whole.clone()];
        assert_eq!(contents(&d), "has data: unknown");
        d.contents = vec![whole.clone(), photos.clone()];
        let two = "unknown; ext4 \"photos\", 312 GB used";
        assert_eq!(contents(&d), format!("has data: 1 partition, {two}"));
        d.contents = vec![whole, photos.clone(), photos];
        assert_eq!(contents(&d), format!("has data: 2 partitions, {two}; ..."));

        for (code, words) in [
            ("boot_disk", s::REFUSED_STICK),
            ("backup_drive", s::REFUSED_BACKUP),
            ("running_root", s::REFUSED_ROOT),
            ("in_use", s::REFUSED_IN_USE),
            ("use_unknown", s::REFUSED_UNKNOWN),
            ("read_only", s::REFUSED_READ_ONLY),
            ("sector_size", s::REFUSED_SECTOR),
        ] {
            assert_eq!(refusal(code, "x"), words);
        }
        assert_eq!(
            refusal("frobbed", "sdq is frobbed\u{1b}[2J"),
            "sdq is frobbed?[2J",
            "an unknown code: bko-holt's text, cleaned"
        );
    }

    // The size line.

    /// A verdict on old disk sda, its largest partition / on sda3.
    fn size(verdict: &str, change_pct: f64) -> Size {
        // autorewritten
        Size {
            source: "sda".into(),
            verdict: verdict.into(),
            fit_pct: Some(4),
            change_pct: Some(change_pct),
            partition: Some("sda3".into()),
            mount: Some("/".into()),
            old_bytes: Some(465 * GB),
            new_bytes: Some(445 * GB),
            data_fits: Some(true),
            ..Size::default()
        }
    }

    /// `size_line` for old disk sda, 500 GB, and a disk of BYTES with
    /// verdict Z.
    fn line_of(bytes: u64, z: &Size, fit: bool, fill_lv: bool) -> (String, Option<String>) {
        // autorewritten
        let mut src = Pair::default();
        src.source.name = "sda".into();
        src.source.size_bytes = 500 * GB;
        let c = Disk {
            size_bytes: bytes,
            sizes: vec![z.clone()],
            ..Disk::default()
        };
        let (row, why) = size_line(&src, &c, fit, fill_lv);
        (row.unwrap_or_default(), why)
    }

    #[test]
    fn the_size_line_of_a_disk_that_can_be_taken() {
        // autorewritten
        let same = (String::new(), None);
        assert_eq!(line_of(500 * GB, &size("same", 0.0), true, true), same);
        let mut other = size("smaller", 4.3);
        other.source = "sdb".into();
        assert_eq!(line_of(480 * GB, &other, true, true), same, "no verdict");

        let bigger_free = "2.00 TB bigger: left free";
        let mut grows = size("bigger", 400.0);
        grows.grow_to = Some(2400 * GB);
        for (bytes, z, row) in [
            (
                480,
                size("smaller_slack", 4.0),
                "20.0 GB smaller: only free space at the end is lost",
            ),
            (
                480,
                size("smaller", 10.0),
                "20.0 GB smaller: / would shrink from 465 GB to 445 GB",
            ),
            (
                480,
                size("smaller", 10.1),
                "much smaller: / would shrink from 465 GB to 445 GB, 10.1 %",
            ),
            (
                480,
                size("beyond_limit", 60.0),
                "much smaller: / would shrink from 465 GB to 445 GB, 60.0 %",
            ),
            (
                520,
                size("bigger", 4.3),
                "20.0 GB bigger: / would grow from 465 GB to 445 GB (you choose)",
            ),
            (2500, size("bigger", 400.0), bigger_free),
            (
                2500,
                grows,
                "2.00 TB bigger: left free, or / grows (you choose)",
            ),
        ] {
            let smaller = bytes < 500;
            assert_eq!(line_of(bytes * GB, &z, true, true), (row.into(), None));
            // No --fit on the stick: a smaller disk can't be taken, and a
            // bigger one only as it is.
            let (row_without, why) = line_of(bytes * GB, &z, false, false);
            assert_eq!(why, smaller.then(|| s::NO_FIT_SMALLER.to_string()));
            if smaller {
                assert_eq!(row_without, row);
            } else {
                assert!(row_without.ends_with("bigger: left free"), "{row_without}");
            }
        }
    }

    #[test]
    fn the_size_line_of_a_disk_that_cant() {
        // autorewritten
        let mut z = size("data_wont_fit", 40.0);
        z.used_bytes = Some(300 * GB);
        z.most_bytes = Some(200 * GB);
        z.needed_bytes = Some(310 * GB);
        let (row, why) = line_of(250 * GB, &z, true, true);
        assert_eq!(row, s::row_wont_fit("/", "300 GB", "200 GB"));
        assert_eq!(why, Some(s::wont_fit("/", "300 GB", "200 GB", "310 GB")));

        z.verdict = "cant_resize".into();
        let (row, why) = line_of(250 * GB, &z, true, true);
        assert_eq!(row, s::row_cant_resize("/", Some("300 GB")));
        let ours = s::cant_resize(s::CANT_RESIZE_WHY, "/", Some("300 GB"));
        assert_eq!(why, Some(ours));
        z.why = some("it is ZFS\n");
        z.used_bytes = None;
        let (row, why) = line_of(250 * GB, &z, true, true);
        assert_eq!(row, s::row_cant_resize("/", None));
        assert_eq!(why, Some(s::cant_resize("it is ZFS?", "/", None)));

        z.verdict = "odd\u{7}".into();
        let (row, why) = line_of(250 * GB, &z, true, true);
        assert_eq!(row, s::row_unknown("odd?"));
        assert_eq!(why, Some(s::unknown_verdict("odd?")));
    }

    /// A verdict whose partition holds LVM: what is mounted keeps its size,
    /// but its LV can grow with it.
    fn lvm(name: Option<&str>, mount: Option<&str>) -> Size {
        // autorewritten
        let mut z = size("bigger", 400.0);
        z.grow_to = Some(2400 * GB);
        z.grow_stays = some("sda3 is an LVM physical volume");
        z.grow_lv = Some(plan::GrowLv {
            possible: true,
            name: name.map(str::to_string),
            mount: mount.map(str::to_string),
            old_bytes: Some(448 * GB),
            to_bytes: Some(2300 * GB),
            ..plan::GrowLv::default()
        });
        z
    }

    #[test]
    fn what_grows_and_what_stays() {
        // autorewritten
        let mut z = size("bigger", 400.0);
        assert_eq!(grow_of(&z), ("/".into(), None));
        z.mount = None;
        assert_eq!(mount_of(&z), "sda3");
        z.partition = None;
        assert_eq!(mount_of(&z), "the largest partition");

        let mut z = lvm(Some("vg/root"), Some("/"));
        let stays = s::stays(Some("/"), "sda3 is an LVM physical volume");
        assert_eq!(grow_of(&z), ("sda3".into(), Some(stays)));
        let lv = ("/".into(), "vg/root".into(), 2300 * GB);
        assert_eq!(lv_grows(&z), Some(lv));
        // The row names the mount only where its LV can grow too.
        let row = |z: &Size, fill_lv| line_of(2500 * GB, z, true, fill_lv).0;
        let grows = |m: &str| format!("2.00 TB bigger: left free, or {m} grows (you choose)");
        assert_eq!(row(&z, true), grows("/"));
        assert_eq!(row(&z, false), grows("sda3"));
        z.grow_lv.as_mut().unwrap().possible = false;
        assert_eq!(lv_grows(&z), None);
        assert_eq!(row(&z, true), grows("sda3"));

        z = lvm(Some("vg/root"), None);
        let lv = ("vg/root".into(), "vg/root".into(), 2300 * GB);
        assert_eq!(lv_grows(&z), Some(lv), "no mount: by its name");
        z.grow_lv.as_mut().unwrap().to_bytes = None;
        assert_eq!(lv_grows(&z), None);
        assert_eq!(lv_grows(&lvm(None, Some("/"))), None);
    }

    #[test]
    fn a_refused_fits_reason_put_short() {
        // autorewritten
        for (why, short) in [
            ("--fit sda=fill-lv: no room: none", "no room: none"),
            ("--fit sda fill: no room", "--fit sda fill: no room"),
            ("no room: --fit sda", "no room: --fit sda"),
            ("--fit sda=1: a\nb", "a?b"),
        ] {
            assert_eq!(why_short(why), short);
        }
        assert_eq!(why_short(&"x".repeat(300)).len(), cap::LINE);
    }

    /// The much bigger screen's body with its third row (review of
    /// 2026-12-10): rescue-screens.md's own case whole; long models, an
    /// Ubuntu LV on NVMe inside LUKS and the MBR wording drop the last
    /// sentences, and then fit.
    #[test]
    fn the_lv_body_fits_the_screen() {
        // autorewritten
        let body = |old: &str, new: &str, x: &s::GrowLvText, unused: Option<&str>, drop: usize| {
            let head = s::was_is(1, old, "500 GB", new, "2.50 TB", "2.00 TB", false);
            let sizes = ("465 GB", "2.20 TB");
            let lv_sizes = ("448 GB", "2.10 TB");
            let text = s::much_bigger_lv_text_short("2.00 TB", x, sizes, lv_sizes, unused, drop);
            format!("{head}\n\n{text}")
        };
        let x = s::GrowLvText {
            part: "sda3",
            mount: "/",
            lv: "vg/root",
            luks: true,
        };
        let (old, new) = ("Samsung SSD 870 EVO 500GB", "CT1000P3PSSD8");
        assert!(lv_body_fits(&body(old, new, &x, None, 0)));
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

        // Eleven rows, and no more.
        assert!(lv_body_fits(&["x"; 11].join("\n")));
        assert!(!lv_body_fits(&["x"; 12].join("\n")));
    }

    // The step itself, with bko-holt's documents and the user's answers
    // made up.

    /// A system whose bko-holt answers each run with the next document.
    struct Holt {
        docs: Rc<RefCell<VecDeque<String>>>,
        ran: Rc<RefCell<Vec<String>>>,
    }

    struct Done(String);

    impl sys::Job for Done {
        fn poll(&mut self) -> Option<sys::Output> {
            Some(sys::Output {
                code: Some(0),
                stdout: self.0.clone().into_bytes(),
                ..sys::Output::default()
            })
        }
        fn kill(&mut self) {}
    }

    impl sys::Sys for Holt {
        fn start(&mut self, c: sys::Cmd) -> Box<dyn sys::Job> {
            self.ran.borrow_mut().push(c.line());
            let doc = self.docs.borrow_mut().pop_front();
            Box::new(Done(doc.expect("a run more than the test has answers for")))
        }
        fn which(&self, name: &str) -> Option<PathBuf> {
            Some(Path::new("/bin").join(name))
        }
        fn now(&self) -> i64 {
            0
        }
        fn run_base(&self) -> PathBuf {
            PathBuf::from("/nowhere")
        }
        fn exists(&self, _: &Path) -> bool {
            false
        }
        fn alive(&self, _: u32) -> bool {
            false
        }
        fn proc_start(&self, _: u32) -> Option<String> {
            None
        }
        fn read(&self, _: &Path, _: usize) -> Option<Vec<u8>> {
            None
        }
        fn read_tail(&self, _: &Path, _: usize) -> Option<Vec<u8>> {
            None
        }
        fn room(&self, _: &Path) -> Option<(u64, u64)> {
            None
        }
        fn ports(&self) -> Option<Vec<sys::Port>> {
            None
        }
        fn reachable(&mut self, _: &str, _: u16, _: u64) -> bool {
            false
        }
        fn shell(&mut self) {}
        fn sleep_ms(&mut self, _: u64) {}
        fn start_load(
            &mut self,
            _: sys::Cmd,
            _: sys::How,
            _: &Path,
            _: &Path,
        ) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
            unreachable!("Disks starts no restore")
        }
        fn attach(
            &mut self,
            _: Option<u32>,
            _: &Path,
            _: &Path,
            _: Option<&str>,
        ) -> Result<Box<dyn sys::Running>, String> {
            unreachable!("Disks starts no restore")
        }
    }

    /// The user: the answers in turn, then Quit; and the menus, lists and
    /// messages shown.
    #[derive(Default)]
    struct User {
        answers: VecDeque<Answer<usize>>,
        plain: bool,
        menus: Vec<Menu>,
        radios: Vec<Radio>,
        messages: Vec<Message>,
    }

    impl User {
        fn next(&mut self) -> Answer<usize> {
            self.answers.pop_front().unwrap_or(Answer::Quit)
        }
    }

    impl Ui for User {
        fn menu(&mut self, d: &Menu) -> Answer<usize> {
            self.menus.push(d.clone());
            self.next()
        }
        fn radio(&mut self, d: &Radio) -> Answer<usize> {
            self.radios.push(d.clone());
            self.next()
        }
        fn message(&mut self, d: &Message) -> Answer<()> {
            self.messages.push(d.clone());
            self.next().map(|_| ())
        }
        /// Row 1 is Yes.
        fn yes_no(&mut self, _: &Question) -> Answer<bool> {
            self.next().map(|row| row == 1)
        }
        fn view(&mut self, _: &TextView) -> Answer<()> {
            self.next().map(|_| ())
        }
        fn progress(&mut self, _: &Progress, tick: &mut dyn FnMut() -> Tick) -> Answer<()> {
            while tick() != Tick::Done {}
            Answer::Ok(())
        }
        fn full_screen(&self) -> bool {
            !self.plain
        }
        fn input(&mut self, _: &Input) -> Answer<String> {
            unreachable!("Disks has no field")
        }
        fn password(&mut self, _: &Password) -> Answer<Secret> {
            unreachable!("Disks has no field")
        }
        fn words(&mut self, _: &Words) -> Answer<Secret> {
            unreachable!("Disks has no field")
        }
    }

    struct Test {
        app: App,
        docs: Rc<RefCell<VecDeque<String>>>,
        ran: Rc<RefCell<Vec<String>>>,
        base: PathBuf,
    }

    impl Drop for Test {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    impl Test {
        /// A session that has its layout, with a bko-holt that takes every
        /// `--fit`.  NAME: the test's own.
        fn new(name: &str) -> Test {
            // autorewritten
            let id = std::process::id();
            let base = std::env::temp_dir().join(format!("bko-disks-{name}-{id}"));
            let (docs, ran) = (Rc::default(), Rc::default());
            let holt = Holt {
                docs: Rc::clone(&docs),
                ran: Rc::clone(&ran),
            };
            let opts = Opts {
                holt: None,
                rustic: "rustic-bko".into(),
                dry_run: false,
            };
            let wh = Where {
                os: Os::Linux,
                ssh: false,
                serial: false,
            };
            let session = sys::Session::new(&base).unwrap();
            let layout = session.bytes_file("layout.json", b"{}").unwrap();
            let mut app = App::new(Box::new(holt), session, opts, wh);
            app.layout = Some(layout);
            app.version = some("1");
            app.fit_per_disk = true;
            app.fit_fill_lv = true;
            Test {
                app,
                docs,
                ran,
                base,
            }
        }

        /// Disks once: bko-holt's documents DOCS, the user's ANSWERS.
        fn disks<const D: usize, const A: usize>(
            &mut self,
            docs: [String; D],
            answers: [Answer<usize>; A],
        ) -> (Go, User) {
            // autorewritten
            self.docs.borrow_mut().extend(docs);
            let mut user = User {
                answers: answers.into(),
                ..User::default()
            };
            let go = self.app.disks(&mut user);
            assert!(self.docs.borrow().is_empty(), "every document was read");
            assert!(user.answers.is_empty(), "every answer was taken");
            (go, user)
        }

        /// The last run's arguments after its layout.
        fn last_args(&self) -> String {
            let ran = self.ran.borrow();
            let (_, args) = ran.last().unwrap().split_once("layout.json ").unwrap();
            args.to_string()
        }
    }

    /// sdb is chosen, found by its serial, or not chosen.
    const BY_MAP: &str = r#"{"node":"sdb","matched_by":"map","same_identity":true}"#;
    const BY_SERIAL: &str = r#"{"node":"sdb","matched_by":"serial","same_identity":true}"#;
    const NOWHERE: &str = "null";

    /// A plan for old disk sda, 500 GB, and this computer's sdb of GBYTES:
    /// sda's TARGET, the verdict's other members SIZE, the PROBLEMS.
    fn plan_of(target: &str, gbytes: u64, size: &str, problems: &str) -> String {
        // autorewritten
        let sha = "0".repeat(64);
        let of = if target == NOWHERE { "null" } else { "\"sda\"" };
        format!(
            r#"{{"format":"bko-holt-plan","schema":1,"version":"1","plan_sha256":"{sha}",
            "disks":[{{"source":{{"name":"sda","size_bytes":500000000000,"model":"Old","serial":"S1",
                "mounts":["/"]}},"target":{target}}}],
            "candidates":[{{"node":"sdb","size_bytes":{gbytes}000000000,"model":"New","serial":"C1",
                "target_of":{of},"blank":true,"sizes":[{{"source":"sda","partition":"sda3","mount":"/",
                "old_bytes":465000000000,"new_bytes":445000000000,{size}}}]}}],
            "problems":[{problems}]}}"#
        )
    }

    const SAME: &str = r#""verdict":"same""#;
    const SMALLER: &str = r#""verdict":"smaller","fit_pct":5,"change_pct":4.3,"data_fits":true"#;
    const REFUSED: &str = r#"{"code":"fit_refused","disk":"sda","text":"--fit sda=x: no room"}"#;
    const STATUS: &str = r#"{"format":"bko-holt-status","schema":1,"version":"1"}"#;

    /// sda was put on sdb, with FIT agreed, and nothing else was.
    #[track_caller]
    fn on_sdb(app: &App, fit: Option<(Fit, bool)>) {
        let map = [("sda".into(), "sdb".into(), "/dev/sdb".into())];
        assert_eq!(app.map, map);
        let fit = fit.map(|(fit, decided)| ("sda".to_string(), fit, decided));
        assert_eq!(app.fit, Vec::from_iter(fit));
    }

    /// How `plan_of`'s old disk is named.
    const OLD: &str = "Old disk 1: Old, 500 GB, the system";

    /// The overview of the plan DOC, left by Back.
    fn shown(t: &mut Test, doc: &str, plain: bool) -> Menu {
        t.docs.borrow_mut().push_back(doc.to_string());
        let mut user = User {
            answers: [Answer::Back].into(),
            plain,
            ..User::default()
        };
        assert_eq!(t.app.disks(&mut user), Go::Back, "to Snapshot");
        user.menus.remove(0)
    }

    fn acts(buttons: &[Button]) -> Vec<Act> {
        buttons.iter().map(|b| b.act).collect()
    }

    #[test]
    fn the_overview_says_where_an_old_disk_goes() {
        // autorewritten
        let mut t = Test::new("overview");
        t.app.host = some("lovelace");
        t.app.snap = some("a7");
        t.app.snaps = vec![Snap {
            id: "a7".into(),
            time: 1_795_309_200,
            offset: 3600,
            hostname: "lovelace".into(),
            tags: Vec::new(),
            bytes: Some(61 * GB),
            path: None,
            original: None,
        }];
        t.app.layout_for = t.app.snap.clone();
        let (full, date, bytes) = t.app.snap_when();
        assert_eq!((date.as_str(), bytes), ("22 Nov 2026", Some(61 * GB)));
        assert!(full.starts_with("22 Nov 2026 02:00"), "{full}");

        let wwid = plan_of(&BY_SERIAL.replace("serial", "wwid"), 500, SAME, "");
        let no_serial = plan_of(BY_SERIAL, 500, SAME, "").replace(r#""serial":"C1","#, "");
        let unread = plan_of(BY_MAP, 500, SAME, "").replace("\"blank\":true", "\"unread\":\"io\"");
        let new = "New, 500 GB, serial C1";
        let may_fail = format!("{new}\n     {}", s::UNREAD);
        // The disk it goes to, and whether that is by the user's choice; else
        // it is the old disk itself.
        for (doc, goes, by_you) in [
            (plan_of(BY_MAP, 500, SAME, ""), new.to_string(), true),
            (unread, may_fail, true),
            (
                plan_of(BY_SERIAL, 500, SAME, ""),
                s::same_disk("its serial C1"),
                false,
            ),
            (wwid, s::same_disk(s::BY_WWID), false),
            (no_serial, s::same_disk(s::BY_IDENTITY), false),
        ] {
            let m = shown(&mut t, &doc, false);
            let chosen = if by_you { s::CHOSEN_BY_YOU } else { "" };
            let erased = format!("{:<49}{chosen:>17}", format!("     {}", s::WILL_BE_ERASED));
            assert_eq!(
                m.items[0].0.as_str(),
                format!("{OLD}\n  -> {goes}\n{erased}")
            );
            let own = s::own_disk(1, "lovelace", s::ROLE_SYSTEM, "22 Nov 2026");
            assert_eq!(m.after.as_str(), if by_you { "" } else { &own });
            assert_eq!((m.start, m.focus_button), (0, Some(0)));
            assert_eq!(acts(&m.buttons), [Act::Other(B_DONE), Act::Back]);

            // Plain mode has the same in sentences.
            let m = shown(&mut t, &doc, true);
            let goes = goes.lines().next().unwrap();
            let failing = if doc.contains("unread") {
                "  It can't all be read, and may be failing.\n"
            } else {
                ""
            };
            let lost = if by_you {
                s::PLAIN_ERASED.to_string()
            } else {
                s::plain_own("22 Nov 2026")
            };
            let goes = s::plain_goes(goes, by_you);
            assert_eq!(
                m.plain_text.unwrap().as_str(),
                format!("lovelace had 1 disk.\n{OLD}.\n{failing}  {goes}\n  {lost}\n")
            );
            assert_eq!(m.plain_items, [o(&s::change_where(1))]);
            let buttons = [Act::Other(B_DONE), Act::Back, Act::Shell];
            assert_eq!(acts(&m.buttons), buttons);
        }

        // Found so, but not the disk it was.
        let other = BY_SERIAL.replace("true", "false");
        let m = shown(&mut t, &plan_of(&other, 500, SAME, ""), false);
        let row = format!("{OLD}\n  -> {new}\n");
        assert!(m.items[0].0.as_str().starts_with(&row));
        assert_eq!(m.after.as_str(), "");
    }

    #[test]
    fn the_overview_says_what_no_old_disk_goes_to() {
        // autorewritten
        let mut t = Test::new("not-used");
        t.app.layout_note = some("The note.");
        let boot = r#""candidates":[{"node":"sdc","size_bytes":32000000000,"model":"Boot",
            "refused":{"code":"boot_disk","text":"x"}},"#;
        let doc = plan_of(NOWHERE, 500, SAME, "").replace("\"candidates\":[", boot);
        let m = shown(&mut t, &doc, false);
        let nowhere = format!("{OLD}\n  -> {}", s::NO_TARGET);
        assert_eq!(m.items[0].0.as_str(), nowhere);
        assert_eq!((m.start, m.focus_button), (0, None));
        let stick = s::REFUSED_STICK;
        let unused = format!(
            "Not used:     New, 500 GB, serial C1\n              {}",
            s::BLANK
        );
        assert_eq!(
            m.after.as_str(),
            format!("The note.\nNot offered:  Boot, 32.0 GB: {stick}\n{unused}")
        );

        let m = shown(&mut t, &doc, true);
        let nowhere = s::PLAIN_NO_TARGET;
        let head = format!("this machine had 1 disk.\n{OLD}.\n  {nowhere}\nThe note.\n");
        let blank = s::it(s::BLANK);
        let unused = format!("Not used: New, 500 GB, serial C1.\n  {blank}.");
        assert_eq!(
            m.plain_text.unwrap().as_str(),
            format!("{head}Not offered: Boot, 32.0 GB: {stick}.\n{unused}")
        );

        // The focus is on the first old disk with nowhere to go.
        let placed = format!(r#""disks":[{{"source":{{"name":"vdb"}},"target":{BY_MAP}}},"#);
        let m = shown(&mut t, &doc.replace("\"disks\":[", &placed), false);
        assert_eq!((m.items.len(), m.start, m.focus_button), (2, 1, None));
    }

    #[test]
    fn ok_on_the_overview_goes_on_only_with_a_plan_that_can_be() {
        // autorewritten
        let mut t = Test::new("done");
        let (go, _) = t.disks([plan_of(NOWHERE, 500, SAME, "")], [Answer::Button(B_DONE)]);
        assert_eq!((go, t.ran.borrow().len()), (Go::Stay, 1), "no other plan");
        let notice = t.app.disks_notice.clone();
        assert_eq!(notice, Some(s::missing_target(1)));

        // Every mapping is named, and what is wrong with it said.
        t.app.status = Some(plan::Status::default());
        t.app.fit = vec![("sda".into(), Fit::Pct(5), true)];
        let taken = r#"{"code":"held","text":"no"},{"code":"in_use","text":"sdb is in use"}"#;
        let found = plan_of(BY_SERIAL, 500, SAME, "");
        let bad = plan_of(BY_MAP, 500, SAME, taken);
        let (go, user) = t.disks([found.clone(), bad], [Answer::Button(B_DONE)]);
        assert_eq!(go, Go::Stay);
        let said = user.menus[0].notice.as_ref().map(Clean::as_str);
        assert_eq!(said, notice.as_deref(), "said once");
        assert!(t.last_args().contains("--map sda=/dev/sdb"));
        on_sdb(&t.app, Some((Fit::Pct(5), true)));
        assert_eq!(t.app.disks_notice, Some(s::disk_problem("sdb is in use")));
        assert!(t.app.status.is_some(), "not asked again yet");
        assert_eq!(t.app.plan.as_ref().unwrap().problems.len(), 2);

        // On, with what was accepted for the disks as they were.
        t.app.accept_empty = vec!["/dev/sdb".into()];
        t.app.resume = Some(true);
        let good = plan_of(BY_MAP, 500, SAME, "");
        // The passphrases' step asks the status once more: no answer is kept.
        let docs = [found, good, STATUS.into(), STATUS.into()];
        let (go, _) = t.disks(docs, [Answer::Button(B_DONE)]);
        assert_eq!(go, Go::To(Step::Review));
        assert_eq!(t.app.disks_notice, None);
        assert_eq!(t.app.accept_empty, ["/dev/sdb"], "mapped so already");
        assert_eq!(t.app.resume, None);
        let ran = t.ran.borrow();
        let is_status = |line: &&String| line.contains("--only status");
        let status: Vec<&String> = ran.iter().filter(is_status).collect();
        assert_eq!(status.len(), 2);
        assert!(!status.iter().any(|line| line.contains("--erase")));
    }

    #[test]
    fn a_disk_that_holds_none_of_the_backup_is_asked_about_once() {
        // autorewritten
        let mut t = Test::new("left-out");
        let problem = r#"{"code":"disk_not_in_backup","text":"x","disks":["sda"]}"#;
        let doc = || plan_of(NOWHERE, 500, SAME, problem);
        let (go, user) = t.disks([doc()], [Answer::Ok(0), Answer::Back]);
        assert_eq!((go, user.menus.len()), (Go::Back, 1), "No: the overview");
        assert!(t.app.plan.is_some());
        shown(&mut t, &doc(), false);
        t.app.leave_out_asked.clear();
        let (go, user) = t.disks([doc()], [Answer::Ok(1)]);
        assert_eq!((go, user.menus.len()), (Go::Stay, 0), "Yes: planned again");
        assert_eq!(t.app.leave_out, ["sda"]);

        // Its row asks again: No takes it back in.
        let (go, user) = t.disks([doc()], [Answer::Ok(0), Answer::Quit]);
        assert_eq!((go, t.app.leave_out.len()), (Go::Quit, 1));
        assert!(user.menus[0].items[0].0.as_str().ends_with(s::LEFT_OUT_ROW));
        assert_eq!(user.menus[0].focus_button, Some(0), "nothing to choose");
        let (go, _) = t.disks([doc()], [Answer::Ok(0), Answer::Ok(0)]);
        assert_eq!(go, Go::Stay);
        assert!(t.app.leave_out.is_empty());
    }

    #[test]
    fn a_disks_list_says_what_it_has_and_what_it_cant() {
        // autorewritten
        let mut t = Test::new("list");
        let others = r#""candidates":[
            {"node":"sdc","size_bytes":1,"model":"Boot","refused":{"code":"boot_disk","text":"x"}},
            {"node":"sdd","size_bytes":1,"model":"Other","target_of":"vda"},"#;
        let second = r#""target":null},{"source":{"name":"vda"},"target":null}"#;
        let doc = plan_of(NOWHERE, 500, SAME, "")
            .replace("\"target\":null}", second)
            .replace("\"candidates\":[", others);
        let (go, user) = t.disks([doc.clone()], [Answer::Ok(0), Answer::Back]);
        assert_eq!(go, Go::Stay, "Back is the overview");
        let used = format!("{:<15}Other, for old disk 2", s::ALREADY_USED);
        let refused = format!("{:<15}Boot, 0.00 MB: {}", s::NOT_OFFERED, s::REFUSED_STICK);
        let r = &user.radios[0];
        assert_eq!(r.after.as_str(), format!("{used}\n{refused}"));
        assert_eq!((r.items.len(), r.chosen), (1, Some(0)));
        assert_eq!(
            r.items[0].as_str(),
            format!("{:<24} 500 GB  serial C1\n  {}", "New", s::BLANK)
        );
        assert_eq!(r.plain_items[0].as_str(), "New, 500 GB, serial C1");
        assert!(r.text.as_str().contains("\n  serial S1\n\n"));

        // A long serial has a row of its own, and none of it is cut.
        let long = "0123456789".repeat(4);
        let wide = doc.replace("\"C1\"", &format!("{long:?}"));
        let (_, user) = t.disks([wide], [Answer::Ok(0), Answer::Quit]);
        let row = user.radios[0].items[0].as_str().to_string();
        assert_eq!(
            row,
            format!("{:<24} 500 GB\n  serial {long}\n  {}", "New", s::BLANK)
        );

        // Nothing to choose from: said, with the same lines.
        let none = doc.replace("\"target_of\":null", "\"target_of\":\"sdx\"");
        let (go, user) = t.disks([none], [Answer::Ok(0), Answer::Ok(0)]);
        assert_eq!((go, user.radios.len()), (Go::Stay, 0));
        let text = user.messages[0].text.as_str();
        assert!(
            text.contains(s::NO_CANDIDATES) && text.contains(&refused),
            "{text}"
        );

        // The focus starts on the disk it goes to, then on the one picked.
        // A refused one isn't taken, and says why.
        let cant = r#""verdict":"cant_resize""#;
        let small = r#""candidates":[{"node":"sde","size_bytes":1,"serial":"E1",
            "sizes":[{"source":"sda","verdict":"cant_resize"}]},"#;
        let two = plan_of(BY_MAP, 400, cant, "").replace("\"candidates\":[", small);
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Ok(1), Answer::Back];
        let (_, user) = t.disks([two], answers);
        let chosen: Vec<_> = user.radios.iter().map(|r| r.chosen).collect();
        assert_eq!(chosen, [Some(1), Some(0), Some(1)]);
        let r = &user.radios[0];
        let (row, why) = &r.blocked[1];
        assert_eq!((*row, r.blocked.len()), (1, 2));
        assert!(why.as_str().starts_with(s::CANT_RESIZE_WHY));
        let plain = format!("New, 400 GB, serial C1: {}", s::TOO_SMALL);
        assert_eq!(r.plain_items[1].as_str(), plain);

        // A row filled to its last cell isn't broken.
        let room = usize::from(crate::widgets::list::ROW_W) - 4;
        let serial = "7".repeat(room - 40);
        let mount = "m".repeat(room - 2 - s::row_cant_resize("", None).len());
        let full = plan_of(NOWHERE, 400, cant, "")
            .replace("\"C1\"", &format!("{serial:?}"))
            .replace("\"mount\":\"/\"", &format!("\"mount\":{mount:?}"));
        let (_, user) = t.disks([full], [Answer::Ok(0), Answer::Quit]);
        let rows: Vec<&str> = user.radios[0].items[0].as_str().lines().collect();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!((rows[0].len(), rows[2].len()), (room, room));

        // The same size: taken as it is.
        let (go, _) = t.disks([doc], [Answer::Ok(0), Answer::Ok(0)]);
        assert_eq!(go, Go::Stay);
        on_sdb(&t.app, None);
    }

    #[test]
    fn a_disk_a_little_smaller_is_an_offer() {
        // autorewritten
        let mut t = Test::new("smaller");
        let doc = || plan_of(NOWHERE, 480, SMALLER, "");
        // Raw output comes back to the offer; Another disk to the list.
        let answers = [
            Answer::Ok(0),
            Answer::Ok(0),
            Answer::Button(B_RAW),
            Answer::Back,
            Answer::Button(B_ANOTHER),
            Answer::Back,
        ];
        let (go, user) = t.disks([doc(), doc()], answers);
        assert_eq!((go, user.radios.len()), (Go::Stay, 2));
        assert_eq!(user.radios[1].chosen, Some(0));
        assert!(t.app.map.is_empty());
        assert!(t.last_args().contains("--map sda=/dev/sdb"));
        assert!(t.last_args().contains("--fit sda=5"));
        let (msg, again) = (&user.messages[0], &user.messages[1]);
        assert_eq!(msg.text, again.text);
        let (shrink, another) = (Act::Other(B_SHRINK), Act::Other(B_ANOTHER));
        assert_eq!(acts(&msg.buttons), [shrink, another, Act::Other(B_RAW)]);
        assert_eq!(msg.focus, 1, "a fix is never the default");
        let was = s::was_is(1, "Old", "500 GB", "New", "480 GB", "20.0 GB", true);
        let sizes = s::shrink_text(true, "/", "465 GB", "445 GB", "4.3", None, true);
        let text = format!("{was}\n\n{sizes}\n\n{}", s::OR_ANOTHER);
        assert_eq!(msg.text.as_str(), text);

        // Only free space is lost; another disk's problem isn't this one's.
        let slack = SMALLER.replace("smaller", "smaller_slack");
        let slack = |problems: &str| plan_of(NOWHERE, 480, &slack, problems);
        let other = REFUSED.replace("\"sda\"", "\"vdb\"");
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Button(B_SHRINK)];
        let (_, user) = t.disks([slack(""), slack(&other)], answers);
        assert!(user.messages[0].text.as_str().contains(s::SLACK_TEXT));
        on_sdb(&t.app, Some((Fit::Pct(5), false)));

        // Quit from Raw output is Quit.
        let raw = Answer::Button(B_RAW);
        let answers = [Answer::Ok(0), Answer::Ok(0), raw, Answer::Quit];
        let (go, user) = t.disks([doc(), doc()], answers);
        assert_eq!((go, user.messages.len()), (Go::Quit, 1));

        // Refused by the second plan: nothing to take.
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Quit];
        let refused = plan_of(NOWHERE, 480, SMALLER, REFUSED);
        let (go, user) = t.disks([doc(), refused], answers);
        assert_eq!(go, Go::Quit);
        let msg = &user.messages[0];
        assert_eq!(
            (acts(&msg.buttons), msg.focus),
            (vec![another, Act::Other(B_RAW)], 0)
        );
        let why = s::fit_refused("--fit sda=x: no room");
        assert_eq!(msg.text.as_str(), format!("{was}\n\n{why}"));
    }

    #[test]
    fn a_disk_a_little_bigger_grows_or_keeps_its_sizes() {
        // autorewritten
        let mut t = Test::new("bigger");
        let bigger = r#""verdict":"bigger","fit_pct":4,"change_pct":4.3"#;
        let stays = format!(r#"{bigger},"grow":{{"possible":true,"mount_stays":"it is LVM"}}"#);
        for (size, part, last) in [
            (bigger, "/", "way.".to_string()),
            (
                &stays,
                "sda3",
                format!("way.\n{}", s::stays(Some("/"), "it is LVM")),
            ),
        ] {
            let doc = || plan_of(NOWHERE, 520, size, "");
            let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Button(B_SHRINK)];
            let (_, user) = t.disks([doc(), doc()], answers);
            let msg = &user.messages[0];
            let text = msg.text.as_str();
            let grow = s::grow_text(part == "/", part, "465 GB", "445 GB", "4.3", "20.0 GB");
            assert!(text.contains(&grow) && text.ends_with(&last), "{text}");
            let (grow, keep) = (Act::Other(B_SHRINK), Act::Other(B_KEEP));
            assert_eq!(acts(&msg.buttons), [grow, keep, Act::Other(B_RAW)]);
            assert_eq!((msg.focus, msg.buttons[0].label.as_str()), (1, s::BTN_GROW));
            on_sdb(&t.app, Some((Fit::Pct(4), false)));

            let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Button(B_KEEP)];
            t.disks([doc(), doc()], answers);
            on_sdb(&t.app, None);
        }
    }

    #[test]
    fn no_layout_or_no_plan_is_a_problem_screen() {
        // autorewritten
        let mut t = Test::new("problem");
        let (go, user) = t.disks(["nonsense".into()], [Answer::Back]);
        assert_eq!(go, Go::Back);
        let text = user.messages[0].text.as_str();
        assert!(text.contains(s::PLAN_FAILED_WHY), "{text}");

        // The second plan's: Try again is the list, Back the overview.
        let doc = || plan_of(NOWHERE, 480, SMALLER, "");
        let failed = || [doc(), "nonsense".into()];
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Back];
        let (go, user) = t.disks(failed(), answers);
        assert_eq!((go, user.radios.len()), (Go::Stay, 1));
        let again = Answer::Button(crate::app::B_TRY);
        let answers = [Answer::Ok(0), Answer::Ok(0), again, Answer::Back];
        let (go, user) = t.disks(failed(), answers);
        assert_eq!((go, user.radios.len()), (Go::Stay, 2));

        t.app.layout = None;
        let (go, user) = t.disks([], [Answer::Back]);
        assert_eq!(go, Go::Back);
        let text = user.messages[0].text.as_str();
        assert!(text.contains(s::NO_LAYOUT_WHY) && text.contains(s::NO_LAYOUT_TODO));
    }

    #[test]
    fn a_disk_much_smaller_is_the_users_decision() {
        // autorewritten
        let mut t = Test::new("much-smaller");
        let past = SMALLER.replace("4.3", "40.0");
        let doc = || plan_of(NOWHERE, 300, &past, "");
        let list = || [Answer::Ok(0), Answer::Ok(0)];
        let [a, b] = list();
        let (_, user) = t.disks([doc(), doc()], [a, b, Answer::Ok(1), Answer::Back]);
        assert!(t.app.map.is_empty(), "the other row is Choose another disk");
        let r = &user.radios[1];
        assert_eq!((r.chosen, r.none.as_str()), (None, s::CHOOSE_ONE_FIRST));
        assert_eq!(
            r.items,
            [
                o("Shrink / to 445 GB and restore onto New"),
                o(s::CHOOSE_ANOTHER)
            ]
        );
        assert_eq!(r.items, r.plain_items);
        assert!(r.text.as_str().ends_with(s::DECIDE_WHY));
        let [a, b] = list();
        t.disks([doc(), doc()], [a, b, Answer::Ok(0)]);
        on_sdb(&t.app, Some((Fit::Pct(5), true)));

        // Refused, or past what an older bko-holt's --fit took: only
        // another disk, and no second plan for the latter.
        t.app.map.clear();
        let refused = plan_of(NOWHERE, 300, &past, REFUSED);
        let why = s::fit_refused("--fit sda=x: no room");
        let beyond = plan_of(NOWHERE, 300, &past.replace("smaller", "beyond_limit"), "");
        for (docs, why) in [
            (vec![doc(), refused], why.as_str()),
            (vec![beyond], s::BEYOND_LIMIT),
        ] {
            t.docs.borrow_mut().extend(docs);
            let [a, b] = list();
            let (_, user) = t.disks([], [a, b, Answer::Ok(0), Answer::Back]);
            let r = &user.radios[1];
            assert_eq!(r.items, [o(s::CHOOSE_ANOTHER)]);
            assert!(r.text.as_str().ends_with(why), "{}", r.text.as_str());
            assert!(t.app.map.is_empty());
        }
    }

    /// Much bigger, the partition LVM's, and its LV can grow with it.
    const LVM: &str = r#""verdict":"bigger","change_pct":400.0,"grow":{"possible":true,
        "to_bytes":2400000000000,"mount_stays":"it is LVM","lv":{"possible":true,"name":"vg/root",
        "mount":"/","old_bytes":448000000000,"to_bytes":2300000000000}}"#;

    #[test]
    fn a_disk_much_bigger_keeps_the_old_sizes_or_grows() {
        // autorewritten
        let mut t = Test::new("much-bigger");
        let doc = || plan_of(NOWHERE, 2500, LVM, "");
        let refused = || plan_of(NOWHERE, 2500, LVM, REFUSED);
        let keep = o("Keep the old sizes, and leave 2.00 TB free");
        let grow = o("Grow sda3 to 2.40 TB, to fill the disk");
        let grow_lv = o(&s::grow_lv_row("sda3", "/", "vg/root", "2.30 TB", false));

        // Keeping, chosen at first, needs no second plan.
        let (_, user) = t.disks([doc()], [Answer::Ok(0), Answer::Ok(0), Answer::Ok(0)]);
        let r = &user.radios[1];
        assert_eq!(r.chosen, Some(0));
        assert!(r.empty_takes);
        assert_eq!(r.items, [keep.clone(), grow.clone(), grow_lv]);
        on_sdb(&t.app, None);

        for (row, fit, arg) in [(1, Fit::Fill, "sda=fill"), (2, Fit::FillLv, "sda=fill-lv")] {
            let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Ok(row)];
            t.disks([doc(), doc()], answers);
            let args = t.last_args();
            assert!(args.split(' ').any(|a| a == arg), "{args}");
            on_sdb(&t.app, Some((fit, true)));
        }

        // The LV refused: its row goes, the text says why, and the list
        // names the partition again.  Then Grow refused too.
        let answers = [
            Answer::Ok(0),
            Answer::Ok(0),
            Answer::Ok(2),
            Answer::Ok(1),
            Answer::Back,
            Answer::Back,
        ];
        let (_, user) = t.disks([doc(), refused(), refused()], answers);
        let [list, _, no_lv, no_grow, list_again] = user.radios.as_slice() else {
            panic!("{} lists", user.radios.len());
        };
        assert_eq!(no_lv.items, [keep.clone(), grow]);
        let why = s::stays(Some("/"), "no room");
        assert!(
            no_lv.text.as_str().ends_with(&why),
            "{}",
            no_lv.text.as_str()
        );
        assert_eq!(no_grow.items, [keep]);
        let text = no_grow.text.as_str();
        assert!(text.ends_with(": --fit sda=x: no room"), "{text}");
        assert!(list.items[0].as_str().contains("or / grows"));
        assert!(list_again.items[0].as_str().contains("or sda3 grows"));
        assert_eq!(t.app.lv_refused, [("sda".into(), "sdb".into())]);
    }

    #[test]
    fn why_a_much_bigger_disk_isnt_filled() {
        // autorewritten
        let mut t = Test::new("not-filled");
        let grow_sda3 = "Grow sda3 to 2.40 TB, to fill the disk";
        let no_lv = LVM.replace(
            r#""lv":{"possible":true,"#,
            r#""lv":{"possible":false,"why":"--fit sda=fill-lv: it is thin","#,
        );
        let elsewhere = no_lv.replace(r#""mount":"/""#, r#""mount":"/srv""#);
        for (size, row, end) in [
            // An LV that can't: why, about its own mount.
            (no_lv, grow_sda3, s::stays(Some("/"), "it is thin")),
            (elsewhere, grow_sda3, s::stays(Some("/srv"), "it is thin")),
            // What is mounted grows by itself: the LV's row isn't needed.
            (
                LVM.replace(r#""mount_stays":"it is LVM","#, ""),
                "Grow / to 2.40 TB, to fill the disk",
                "either way.".into(),
            ),
            (
                LVM.replace(
                    r#""lv":{"possible":true"#,
                    r#""unused_bytes":5000000,"lv":{"possible":false"#,
                ),
                "Grow sda3 to 2.40 TB, as far as it reaches",
                s::stays(Some("/"), "it is LVM"),
            ),
        ] {
            let doc = plan_of(NOWHERE, 2500, &size, "");
            let (_, user) = t.disks([doc], [Answer::Ok(0), Answer::Ok(0), Answer::Quit]);
            let r = &user.radios[1];
            assert_eq!(r.items[1..], [o(row)]);
            let text = r.text.as_str();
            assert!(text.ends_with(&end), "{text}");
            assert_eq!(
                text.contains("leaving 5.00 MB unused"),
                row.contains("reaches")
            );
        }
    }

    #[test]
    fn a_long_lv_text_loses_its_last_sentences() {
        // autorewritten
        let mut t = Test::new("long");
        let model = "New 1234567 1234567 1234567 1234567";
        let head = s::was_is(1, "Old", "500 GB", model, "2.50 TB", "2.00 TB", false);
        // Longer and longer names of the LV, so that each length is shown.
        let mut dropped = Vec::new();
        for n in 1..=7 {
            let lv = format!("vg/{}", "root-lv-".repeat(n));
            let x = s::GrowLvText {
                part: "sda3",
                mount: "/",
                lv: &lv,
                luks: true,
            };
            let body = |drop| {
                let (part, lv) = (("465 GB", "2.40 TB"), ("448 GB", "2.30 TB"));
                let unused = Some("80.0 GB");
                let text = s::much_bigger_lv_text_short("2.00 TB", &x, part, lv, unused, drop);
                format!("{head}\n\n{text}")
            };
            let drop = (0..2).find(|d| lv_body_fits(&body(*d))).unwrap_or(2);
            let doc = plan_of(NOWHERE, 2500, LVM, "")
                .replace("\"New\"", &format!("{model:?}"))
                .replace("\"vg/root\"", &format!("{lv:?},\"luks\":true"))
                .replace("\"lv\":{", "\"unused_bytes\":80000000000,\"lv\":{");
            let (_, user) = t.disks([doc], [Answer::Ok(0), Answer::Ok(0), Answer::Quit]);
            assert_eq!(user.radios[1].text.as_str(), body(drop));
            dropped.push(drop);
        }
        for drop in 0..=2 {
            assert!(dropped.contains(&drop), "{drop}: {dropped:?}");
        }
    }

    /// The second plan asks for this fit in place of the old one: an option
    /// given twice is refused.
    #[test]
    fn the_second_plan_names_a_disk_once() {
        // autorewritten
        let mut t = Test::new("once");
        t.app.map = vec![("sda".into(), "sdb".into(), "/dev/sdb".into())];
        t.app.fit = vec![("sda".into(), Fit::Pct(3), true)];
        let doc = || plan_of(NOWHERE, 480, SMALLER, "");
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Quit];
        t.disks([doc(), doc()], answers);
        let args = t.last_args();
        for once in ["--map sda=/dev/sdb", "--erase /dev/sdb", "--fit sda=5"] {
            let option = once.split_once(' ').unwrap().0;
            let count = args.split(' ').filter(|a| *a == option).count();
            assert!(count == 1 && args.contains(once), "{option}: {args}");
        }
    }

    #[test]
    fn a_stick_without_fit_changes_no_size() {
        // autorewritten
        let mut t = Test::new("no-fit");
        t.app.fit_per_disk = false;
        t.app.fit_fill_lv = false;
        let smaller = plan_of(NOWHERE, 480, SMALLER, "");
        let (_, user) = t.disks([smaller], [Answer::Ok(0), Answer::Ok(0), Answer::Back]);
        assert_eq!(user.radios[0].blocked, [(0, o(s::NO_FIT_SMALLER))]);
        assert!(t.app.map.is_empty(), "not taken, whatever the list says");

        let little = LVM.replace("400.0", "4.0,\"fit_pct\":4");
        for (size, title) in [
            (LVM, s::MUCH_BIGGER_TITLE),
            (&little, s::LITTLE_BIGGER_TITLE),
        ] {
            let doc = plan_of(NOWHERE, 2500, size, "");
            let (_, user) = t.disks([doc], [Answer::Ok(0), Answer::Ok(0), Answer::Ok(0)]);
            let r = &user.radios[1];
            assert_eq!((r.chrome.title.as_str(), r.items.len()), (title, 1));
            assert!(r.text.as_str().ends_with(s::NO_FIT_ON_STICK));
            on_sdb(&t.app, None);
        }
    }

    // What the runs are given.

    #[test]
    fn a_new_choice_forgets_what_was_agreed_for_the_old_one() {
        // autorewritten
        let mut t = Test::new("map");
        let app = &mut t.app;
        let sdb = Disk {
            node: "sdb".into(),
            path: "/dev/sdb".into(),
            ..Disk::default()
        };
        let accepted = ["vg/lv", "sda1", "/dev/sdb"].map(String::from);
        app.map = vec![("sdx".into(), "sdb".into(), "/dev/sdb".into())];
        app.reformat = vec![("/".into(), "xfs".into())];
        app.accept_empty = accepted.clone().into();
        app.accept_empty_boot = vec![("sda1".into(), None)];
        app.map_to("sda", &sdb, None);
        on_sdb(app, None);
        assert_eq!(app.accept_empty, ["vg/lv"], "nor the boot area's");
        assert!(app.accept_empty_boot.is_empty());
        assert_eq!(app.reformat.len(), 1);

        // The same disk again, now with a fit.
        app.accept_empty = accepted.into();
        app.accept_empty_boot = vec![("sda1".into(), None)];
        app.map_to("sda", &sdb, Some((Fit::Fill, true)));
        on_sdb(app, Some((Fit::Fill, true)));
        assert_eq!(app.accept_empty, ["vg/lv", "sda1"]);
        assert_eq!(app.accept_empty_boot.len(), 1);
        assert!(app.reformat.is_empty(), "never with a fit");
    }

    /// bko-holt knows no size of a filesystem of a new type, and would
    /// refuse every fit: Advanced's choice isn't in the plans that judge the
    /// sizes, only in the one for the disks chosen.
    #[test]
    fn a_filesystem_chosen_in_advanced_doesnt_judge_the_sizes() {
        let mut t = Test::new("advanced");
        let ext4 = || vec![("/".to_string(), "ext4".to_string())];
        t.app.reformat = ext4();
        let doc = || plan_of(NOWHERE, 480, SMALLER, "");
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Quit];
        t.disks([doc(), doc()], answers);
        let ran = t.ran.borrow().clone();
        assert!(ran.len() == 2 && ran[1].contains("--fit sda=5"), "{ran:?}");
        assert!(!ran.iter().any(|l| l.contains("--reformat")), "{ran:?}");
        assert_eq!(t.app.reformat, ext4(), "no fit taken: kept");

        // OK with no fit: it is in the plan for the disks chosen.
        let found = plan_of(BY_SERIAL, 500, SAME, "");
        let good = plan_of(BY_MAP, 500, SAME, "");
        let docs = [found, good, STATUS.into(), STATUS.into()];
        t.disks(docs, [Answer::Button(B_DONE)]);
        let ran = t.ran.borrow().clone();
        assert!(!ran[2].contains("--reformat"), "{ran:?}");
        assert!(ran[3].contains("--reformat /=ext4"), "{ran:?}");

        // A fit taken drops it, and the overview says so, once.
        t.app.map.clear();
        let answers = [Answer::Ok(0), Answer::Ok(0), Answer::Button(B_SHRINK)];
        t.disks([doc(), doc()], answers);
        on_sdb(&t.app, Some((Fit::Pct(5), false)));
        assert!(t.app.reformat.is_empty());
        for said in [Some(s::ADVANCED_DROPPED), None] {
            let (_, user) = t.disks([plan_of(BY_MAP, 480, SAME, "")], [Answer::Quit]);
            let notice = user.menus[0].notice.as_ref().map(Clean::as_str);
            assert_eq!(notice, said);
        }
    }

    #[test]
    fn the_one_list_of_arguments() {
        // autorewritten
        let mut t = Test::new("load");
        let app = &mut t.app;
        let pair = |old: &str, node: &str| (old.into(), node.into(), format!("/dev/{node}"));
        app.map = vec![pair("sda", "sdb"), pair("sdc", "sdd"), pair("sde", "sdb")];
        app.leave_out = vec!["sdc".into()];
        app.fit = vec![("sda".into(), Fit::Pct(5), true)];
        app.snap = some("a7");
        app.password = Some("/s/password".into());
        app.location = crate::app::repo::place("/mnt/backup");
        app.headers = Some(("/s/headers".into(), some("a7")));
        let names = |names: &[&str]| names.iter().map(|n| String::from(*n)).collect();
        app.keys = vec![
            ("one".into(), names(&["root", "srv"]), "/s/k1".into()),
            ("two".into(), names(&["srv", "home"]), "/s/k2".into()),
        ];

        let l = app.full_load(Stage::Plan, true).unwrap();
        let map = [("sda", "/dev/sdb"), ("sde", "/dev/sdb")];
        assert_eq!(
            l.map,
            map.map(|(old, arg)| (old.to_string(), arg.to_string()))
        );
        assert_eq!(l.erase, ["/dev/sdb", "/dev/sdb"]);
        assert_eq!(l.leave_out_disk, ["sdc"]);
        assert_eq!(l.fit, [("sda".to_string(), Fit::Pct(5))]);
        assert_eq!(l.repo.as_deref(), Some("/mnt/backup"));
        assert_eq!(
            (l.snapshot, l.password_file),
            (some("a7"), Some("/s/password".into()))
        );
        assert_eq!(l.luks_header_dir, Some("/s/headers".into()));
        let keys = [("root", "/s/k1"), ("srv", "/s/k1"), ("home", "/s/k2")];
        assert_eq!(
            l.key_files,
            keys.map(|(name, file)| (name.to_string(), file.into()))
        );
        assert!(l.only_disk.is_empty(), "every disk is a candidate");
        assert!(
            app.full_load(Stage::Status, false)
                .unwrap()
                .erase
                .is_empty()
        );
        let review = app.review_load(Stage::Plan, true).unwrap();
        assert_eq!(review.only_disk, ["/dev/sdb", "/dev/sdd"], "each once");

        // The secrets wiped, and another backup chosen.
        app.secrets_wiped = true;
        app.snap = some("b8");
        let l = app.full_load(Stage::Plan, true).unwrap();
        assert_eq!((l.repo, l.snapshot, l.password_file), (None, None, None));
        assert_eq!(l.luks_header_dir, None);
        assert_eq!(l.key_files.len(), 3);
        app.layout = None;
        assert!(app.full_load(Stage::Plan, true).is_none());
    }

    #[test]
    fn a_machine_without_a_name_or_a_backup() {
        let mut t = Test::new("names");
        assert_eq!(t.app.host_name(), "this machine");
        t.app.host = some("ada\u{1b}");
        assert_eq!(t.app.host_name(), "ada?");
        assert_eq!(t.app.snap_when(), (String::new(), String::new(), None));
    }
}
