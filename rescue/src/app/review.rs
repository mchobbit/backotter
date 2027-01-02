//! Passphrases, the keyboard at start-up, the Resume offer, and Review
//! with Commands and Advanced (rescue-screens.md, sections 6 to 8).
//!
//! - Passphrases: one screen per `keys` group whose `unlock` is a
//!   passphrase, typed twice (once for a kept header, or a resume's
//!   containers); each to a new 0600 file in the session's directory,
//!   passed as `--key-file NAME=FILE` for each of the group's names.  An
//!   `unlock` this doesn't know blocks (Principle 6).
//! - Resume (J14): `status --json` with the map and the keys; shown when
//!   this session's records show bko-holt's work there, or after a reboot
//!   when a target holds an earlier restore of the layout (`ours`, not the
//!   source's own disk, unrecorded, and `resumable`: known to be another
//!   disk).  Go on only when status's `resume.go_on` says so; else Start
//!   again alone.  When status can't name the backup the disks were being
//!   filled from (`marks.snapshot`), Go on is said to be for the chosen
//!   one alone and doesn't have the focus.
//!   Go on's runs are status's `resume.stages`, each `--only
//!   STAGE --commit`: when they begin with `open` (RT10o), which opens
//!   what the first session made and makes nothing, Review's plan may
//!   name `erase_required` for those disks (they have no record until
//!   open runs), `remake_after_restore` and `only_copy` (the plan runs
//!   every stage, assemble and format too), and Go on passes them over.
//! - Review: `plan --json` with the full argument list (holt_args.rs,
//!   `review_load`: `full_load` with `--only-disk` for every target, so
//!   bko-holt leaves every other disk alone), `--erase` for every target
//!   but on Go on.  A plan that would touch a disk left alone
//!   (`plan::BYSTANDER_CODES`) blocks, with bko-holt's why.  The ERASED
//!   list is the plan's `will_erase` (and every target the run writes);
//!   each is confirmed by the last six characters of its serial, typed
//!   (case aside), or, with no serial of its own, by its size and kernel
//!   name.  What was typed is kept with the disk it confirmed
//!   (`DiskId`: node, link, path, size, model, serial), so a replan that
//!   puts another disk at a row asks for that one again; Shell and the
//!   bystander's help clear them all.  Restore's run is then Review's
//!   arguments with `--through
//!   close --commit --expect-plan` (`Load::run_of`): restore.rs runs
//!   it.
//! - Start again (J14's interim): Review plans `--through plan` with
//!   every target in `--erase` and shows each ERASED (with this session's
//!   record the plan skips partition, so it says no target is wiped, and
//!   may name the copy there, `other_snapshot` or `remake_after_restore`:
//!   passed over), and
//!   the runs are `--only close` when anything is open, `--only
//!   partition` (the stage that wipes them), `--through close`.  The
//!   containers are made anew, so their passphrases are asked again,
//!   twice.

use crate::secret::Secret;
use crate::text::{cap, Clean};
use crate::ui::{self, Answer, Button, Chrome, Cycle, CycleRow, Menu, Message, Passphrase, Question, Review, SerialRow, TextView, Ui};

use crate::widgets::serials;

use super::disks::{disk_name, role, serial_of};
use super::holt_args::{Load, Stage};
use super::keyboard;
use super::plan::{self, gb, pct, Key, Plan};
use super::repo::Snap;
use super::strings as s;
use super::sys;
use super::{App, Go, Step, B_KEYBOARD};

/// The longest of `Plan::room_notes`: 20 snapshots with their paths.
const NOTE_MAX: usize = 4 * cap::PROBLEM;
pub(crate) const B_COMMANDS: usize = 40;
pub(crate) const B_ADVANCED: usize = 41;
pub(crate) const B_GO_ON: usize = 42;
pub(crate) const B_START_AGAIN: usize = 43;
pub(crate) const B_UNDO: usize = 44;

/// Lines of the plan's text Commands shows, at most.
pub const COMMANDS_MAX: usize = 20_000;

/// How many characters of a serial confirm it (rescue-screens.md, "8.
/// Review").
pub const SERIAL_TAIL: usize = 6;

/// `only_copy`'s way to keep the files, its phrase as the plan has it.
fn way_of(x: &plan::Problem) -> Option<String> {
    x.way.as_deref().map(|w| Clean::line(w, cap::LINE).as_str().to_string())
}

/// How much of a question may be names; the text before them is never cut off.
pub(crate) const NAMES_MAX: usize = 64 * 1024;

/// NAMES in a row, and how many more there are where they are too much for any screen.
fn named(names: &[String]) -> String {
    let mut s = String::new();
    for (i, n) in names.iter().enumerate() {
        let n = Clean::line(n, cap::LINE);
        if s.len() + n.as_str().len() > NAMES_MAX - cap::LINE {
            return format!("{s} and {} more", names.len() - i);
        }
        s.push_str(if i == 0 { "" } else { ", " });
        s.push_str(n.as_str());
    }
    s
}

/// What bko-holt says is missing, each clause on its own.
fn clauses(all: &[String]) -> Vec<String> {
    all.iter().map(|c| Clean::line(c, NAMES_MAX).as_str().to_string()).collect()
}

/// The devices of the volume group G, in a row.
fn vg_on(g: &plan::Vg) -> String {
    let on: Vec<String> = g.on.iter().map(|d| Clean::line(d, 64).as_str().to_string()).collect();
    on.join(", ")
}

/// What is missing with a volume group left out, by the plan's note N.
pub(crate) fn vg_left_out(n: &plan::Problem) -> String {
    s::sentence(&clauses(&n.missing).join("; "))
}

fn o(s: &str) -> Clean {
    Clean::ours(s)
}

/// The unlock kinds this asks a passphrase for; `temporary` asks nothing.
const ASKED: &[&str] = &["passphrase", "old_passphrase"];

/// A type as people write it.
pub fn fs_name(t: &str) -> String {
    match t {
        "xfs" => "XFS".to_string(),
        t => Clean::line(t, 16).as_str().to_string(),
    }
}

/// The most characters of a kernel name a confirmation asks for.
pub const NODE_MAX: usize = 24;

/// A serial that is a disk's own and can be shown whole: none, one
/// another disk shares (`serial_shared`), one of spaces alone, or one
/// longer than the screens show isn't.
fn own_serial(c: &plan::Disk) -> Option<String> {
    let x = c.serial.as_deref().filter(|_| !c.serial_shared)?;
    if x.trim().is_empty() || x.chars().count() > cap::SERIAL {
        return None;
    }
    Some(Clean::line(x, cap::SERIAL).as_str().to_string())
}

/// What confirms a disk: the last six characters of its own serial,
/// spaces aside (`matches` ignores them, so they never count as one of
/// the six); or, with no serial of its own, its size and kernel name, as
/// its row shows them: the name tells two disks of one size and model
/// apart, where a model can't (rescue-screens.md: "A disk with no serial
/// asks for its size and model instead"; open, decided here).
pub fn confirm_by(c: &plan::Disk) -> (String, bool) {
    match own_serial(c) {
        Some(x) => {
            let v: Vec<char> = x.chars().filter(|c| !c.is_whitespace()).collect();
            (v[v.len().saturating_sub(SERIAL_TAIL)..].iter().collect(), true)
        }
        // DECISION(no-serial-confirmation): a disk without a serial of its own is confirmed by its
        // size and kernel name. Alternative: size and model, as rescue-screens.md says, or a plain
        // yes. Default, not asked.
        None => (format!("{} {}", gb(c.size_bytes), Clean::line(&c.node, NODE_MAX).as_str()), false),
    }
}

/// The disk a typed confirmation confirmed, as Review's plan named it:
/// a replan that puts another disk at the row (another model of the same
/// rounded size at the same kernel name, with no serial of its own) is
/// another disk, and its confirmation is asked again (audit 2026-12-23
/// F11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiskId {
    node: String,
    by_id: Option<String>,
    path: String,
    size_bytes: u64,
    model: Option<String>,
    serial: Option<String>,
}

impl DiskId {
    pub(crate) fn of(c: &plan::Disk) -> DiskId {
        DiskId { node: c.node.clone(), by_id: c.by_id.clone(), path: c.path.clone(), size_bytes: c.size_bytes, model: c.model.clone(), serial: c.serial.clone() }
    }
}

/// A confirmation typed on Review, with the disk it confirmed.
#[derive(Clone, Debug)]
pub(crate) struct Typed {
    pub(crate) id: DiskId,
    pub(crate) value: String,
}

/// Review's fields for the disks SHOWN, a value a row: what was typed for
/// that same disk (`DiskId`), else nothing.  A row whose disk changed
/// since is asked again.
pub(crate) fn typed_for(kept: &[Typed], shown: &[plan::Disk]) -> Vec<String> {
    shown
        .iter()
        .map(|c| {
            let id = DiskId::of(c);
            kept.iter().find(|t| t.id == id).map(|t| t.value.clone()).unwrap_or_default()
        })
        .collect()
}

/// What Review's fields TYPED confirmed, each with its row's disk.
pub(crate) fn typed_of(typed: Vec<String>, shown: &[plan::Disk]) -> Vec<Typed> {
    typed.into_iter().zip(shown).filter(|(v, _)| !v.is_empty()).map(|(value, c)| Typed { id: DiskId::of(c), value }).collect()
}

/// Review's row for a disk: `ERASED  1.00 TB  CT1000P3PSSD8  2318E6F3A9C1`,
/// the last part (the serial, or what confirms a disk without one) under
/// the rest when it doesn't fit beside a field of WIDTH cells: a serial is
/// never cut.
pub fn review_row(word: &str, size: &str, name: &str, tail: &str, width: u16) -> String {
    let one = format!("{word:<8}{size:>7}  {name:<21}  {tail}");
    if one.chars().count() <= serials::room(width) {
        return one;
    }
    // Under the serials' column when it fits there, else under the name.
    let at = if 40 + tail.chars().count() <= usize::from(crate::widgets::list::ROW_W) { 40 } else { 17 };
    format!("{word:<8}{size:>7}  {name}\n{:at$}{tail}", "")
}

/// The disks key K's containers are on, here: `the system disk
/// (CT1000P3PSSD8)`, found by the mount points they held among each old
/// disk's; empty when any can't be.  A disk is named once, by `/` if it had that,
/// else by the first of them, and of a ZFS mirror each disk is.
fn key_disks(p: &Plan, k: &Key) -> Vec<String> {
    let (mut v, mut named) = (Vec::new(), Vec::new());
    let most = if k.kind == "zfs" { p.disks.len() } else { 1 };
    let (root, rest): (Vec<_>, Vec<_>) = k.holds.iter().partition(|h| *h == "/");
    for h in root.into_iter().chain(rest).take(6) {
        let on: Vec<_> = p.disks.iter().filter(|d| d.source.mounts.iter().any(|m| m == h)).take(most).collect();
        if on.is_empty() {
            return Vec::new();
        }
        for pair in on {
            let Some(c) = pair.target.as_ref().and_then(|t| p.candidate(&t.node)) else { return Vec::new() };
            if named.contains(&&c.node) {
                continue;
            }
            named.push(&c.node);
            let role = if h == "/" { s::ROLE_SYSTEM_SHORT.to_string() } else { Clean::line(h, 64).as_str().to_string() };
            v.push(s::role_disk(&role, &disk_name(c.model.as_deref(), &c.node)));
        }
    }
    v
}

/// Whether a key's passphrase is asked twice for new containers (and
/// once on a resume): a new one may be chosen.
fn twice_when_new(k: &Key) -> bool {
    k.unlock == "passphrase" && k.new_ok
}

/// `2 3 1 8 E 6`: a serial a character at a time, for a screen reader.
pub fn spelled(x: &str) -> String {
    x.chars().map(String::from).collect::<Vec<_>>().join(" ")
}

/// Review's row for disk N of the run, and plain mode's line for it.
pub fn serial_row(n: usize, word: &str, c: &plan::Disk) -> (SerialRow, String) {
    let name = disk_name(c.model.as_deref(), &c.node);
    let (expect, by_serial) = confirm_by(c);
    let size = gb(c.size_bytes);
    let width = if by_serial { SERIAL_TAIL as u16 } else { 16 };
    let serial = serial_of(c.serial.as_deref()).unwrap_or_default();
    let tail = if by_serial { serial.clone() } else { s::by_size_tail(&expect, c.serial.is_some()) };
    let row = review_row(word, &size, &name, &tail, width);
    let (ask, wrong) = if by_serial { (s::ask_serial(n), s::wrong_serial(n, &name)) } else { (s::ask_size(n, &expect), s::wrong_size(n, &expect)) };
    let head = format!("  {}", s::plain_disk(n, &name, &size));
    let tail = if by_serial { format!("serial {}", spelled(&serial)) } else { tail };
    // On one line when it fits plain mode's 72 columns, else the serial
    // on its own, never broken.
    let line = if head.chars().count() + 1 + tail.chars().count() <= crate::plain::WIDTH { format!("{head} {tail}") } else { format!("{head}\n          {tail}") };
    let row = SerialRow {
        text: Clean::text(&row, cap::LINE),
        expect,
        width,
        ask: o(&ask),
        wrong: Clean::line(&wrong, cap::PROBLEM),
        confirmed: o(&s::confirmed(n)),
    };
    (row, line)
}

impl App {
    /// The keys the user types, in the plan's order.
    /// After the wipe (holt-json.md's open question 25), only those a
    /// retry's plan still needs (`need_keys`).
    pub(crate) fn asked_keys(&self) -> Vec<Key> {
        let again = self.key_retry.is_some();
        self.plan
            .as_ref()
            .map(|p| p.keys.iter().filter(|k| k.unlock != "temporary" && (!again || k.names.iter().any(|n| self.need_keys.contains(n)))).cloned().collect())
            .unwrap_or_default()
    }

    /// After Disks: the start-up keyboard offer and the passphrases, then
    /// Resume or Review.
    pub(crate) fn after_disks(&mut self, ui: &mut dyn Ui) -> Go {
        let keys = self.asked_keys();
        if let Some(k) = keys.iter().find(|k| !ASKED.contains(&k.unlock.as_str())) {
            return self.key_blocked(ui, k);
        }
        self.drop_unasked(&keys);
        if keys.is_empty() {
            return self.after_keys(ui);
        }
        Go::To(Step::Passphrase(0))
    }

    /// Key files from an earlier plan whose groups are gone from KEYS; whether
    /// there were any.
    fn drop_unasked(&mut self, keys: &[Key]) -> bool {
        let had = self.keys.len();
        self.keys.retain(|(g, _, p)| {
            let keep = keys.iter().any(|k| k.group == *g);
            if !keep {
                sys::wipe_file(p);
            }
            keep
        });
        self.keys.len() < had
    }

    /// A key this stick can't ask for: say so, never skip it.
    fn key_blocked(&mut self, ui: &mut dyn Ui, k: &Key) -> Go {
        let why = if k.unlock == "key_file_elsewhere" { s::KEY_FILE_ELSEWHERE.to_string() } else { s::unlock_unknown(Clean::line(&k.unlock, 32).as_str()) };
        let p = super::Problem {
            code: "key_unasked",
            screen: s::SCR_PASSPHRASES,
            title: s::KEY_BLOCKED_TITLE.to_string(),
            what: s::key_blocked_what(Clean::line(&k.group, 64).as_str()),
            why,
            todo: s::KEY_BLOCKED_TODO.to_string(),
            fixes: Vec::new(),
            again: false,
            back: Some(Go::Back),
        };
        self.problem(ui, p)
    }

    /// The keyboard at start-up (rescue-screens.md): before each passphrase,
    /// once for each, when the machine's start-up prompt takes it in
    /// another layout than the one set (the dump's `prompts`, holt-json.md's
    /// open question 34; `boot_prompt` before it).  Not over ssh or serial,
    /// not where this stick can't change the layout, not when the dump
    /// doesn't say or the passphrase is asked at prompts of different
    /// layouts (then the passphrase screen says so).  With more than one
    /// passphrase it names what this one opens.
    fn boot_keyboard(&mut self, ui: &mut dyn Ui, k: &Key, many: bool) -> Option<Go> {
        if !self.keyboard.can_change || self.wh.ssh || self.wh.serial || self.boot_offered.iter().any(|(kind, g)| *kind == k.kind && *g == k.group) {
            return None;
        }
        let m = self.chosen()?.clone();
        let keyboard::At::Layout(want) = keyboard::key_prompt(m.keyboard.as_ref(), &k.kind, &k.names, &k.devices) else { return None };
        want.row()?;
        if want == self.keyboard.set {
            return None;
        }
        self.boot_offered.push((k.kind.clone(), k.group.clone()));
        let short = self.keyboard.set.short();
        // The machine's own layout, when its backup names it and it isn't
        // the start-up prompt's.
        let own = keyboard::canonical(m.keyboard.as_ref()).filter(|c| *c != want).map(|c| c.short());
        let moves = if want == keyboard::Xkb::of(&keyboard::US) { s::layout_moves(&self.keyboard.set.layout) } else { None };
        let which = many.then(|| {
            let holds: Vec<String> = k.holds.iter().take(4).map(|h| Clean::line(h, 64).as_str().to_string()).collect();
            let names: Vec<String> = k.names.iter().take(4).map(|h| Clean::line(h, 64).as_str().to_string()).collect();
            s::passphrase_for(&names, &holds)
        });
        let text = s::boot_kb(m.name().as_str(), &short, &want.name(), own.as_deref(), moves, which.as_deref());
        let mut q = Question::new(Chrome::ours(s::SCR_PASSPHRASES, s::BOOT_KB_TITLE), Clean::text(&text, cap::PROBLEM));
        q.chrome.keys = Some(o(s::RESUME_KEYS));
        q.yes = o(&s::btn_switch(&want.name()));
        q.no = o(&s::btn_keep(&short));
        q.buttons = vec![Button::back()];
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                if let Err(e) = self.set_layout(&want) {
                    return Some(self.layout_failed(ui, &want, e));
                }
                self.keyboard.set = want;
                self.keyboard.from = keyboard::From::Backup(m.name().as_str().to_string());
                None
            }
            Answer::Ok(false) => None,
            a => {
                self.boot_offered.retain(|(kind, g)| !(*kind == k.kind && *g == k.group));
                Some(Go::of(a))
            }
        }
    }

    /// A new passphrase asked at start-up prompts whose layouts put some of
    /// its characters on other keys (holt-json.md's open question 47: GRUB's
    /// US, then the initramfs's German): warn, naming them, never refuse.
    /// Only the pairs this stick knows (`keyboard::moved_chars`: US against
    /// de, at or ch); characters US has no key for are named apart.  None:
    /// go on (nothing moves, or Keep this one).  Go::Stay: type another.
    /// The characters are on the screen only; the passphrase itself is
    /// never shown, logged or kept.
    fn keys_differ(&self, ui: &mut dyn Ui, k: &Key, pass: &Secret) -> Option<Go> {
        let m = self.chosen()?;
        let keyboard::At::Differ(there) = keyboard::key_prompt(m.keyboard.as_ref(), &k.kind, &k.names, &k.devices) else { return None };
        let found = keyboard::moved_chars(&there, pass.expose());
        if found.is_empty() {
            return None;
        }
        let names: Vec<String> = there.iter().take(4).map(keyboard::Xkb::name).collect();
        let us = keyboard::Xkb::of(&keyboard::US).name();
        let text = s::keys_differ(&self.host_name(), &names, &us, &s::moved_list(&found.moved), &s::moved_list(&found.untyped), found.partial);
        let mut q = Question::new(Chrome::ours(s::SCR_PASSPHRASES, s::KEYS_DIFFER_TITLE), Clean::text(&text, cap::PROBLEM));
        q.chrome.keys = Some(o(s::KEYS_DIFFER_KEYS));
        q.yes = o(s::BTN_TYPE_ANOTHER);
        q.no = o(s::BTN_KEEP_THIS_ONE);
        match ui.yes_no(&q) {
            Answer::Ok(false) => None,
            Answer::Ok(true) | Answer::Back | Answer::Button(_) => Some(Go::Stay),
            a => Some(Go::of(a)),
        }
    }

    /// The keyboard line on Passphrases, for the key K.
    fn boot_keyboard_line(&self, k: &Key) -> String {
        let name = self.host_name();
        if self.wh.ssh {
            return s::KEYBOARD_SSH.to_string();
        }
        if self.wh.serial {
            return s::KEYBOARD_SERIAL.to_string();
        }
        let set = self.keyboard.set.name();
        let at = self.chosen().map_or(keyboard::At::Unknown, |m| keyboard::key_prompt(m.keyboard.as_ref(), &k.kind, &k.names, &k.devices));
        match at {
            keyboard::At::Layout(x) if x == self.keyboard.set => s::kb_as_at_start(&set, &name),
            keyboard::At::Layout(x) => s::kb_not_at_start(&set, &name, &x.name()),
            keyboard::At::Differ(v) => s::kb_start_differs(&set, &name, &v.iter().take(4).map(keyboard::Xkb::name).collect::<Vec<_>>()),
            keyboard::At::Unknown => s::kb_start_unknown(&set, &name),
            keyboard::At::NotAtStart => s::kb_not_asked_at_start(&set, &name),
        }
    }

    // ---- 6. Passphrases ----

    pub(crate) fn passphrase(&mut self, ui: &mut dyn Ui, n: usize) -> Go {
        let keys = self.asked_keys();
        let Some(k) = keys.get(n).cloned() else { return self.after_keys(ui) };
        if let Some(g) = self.boot_keyboard(ui, &k, keys.len() > 1) {
            return g;
        }
        // A resume's containers are there: their passphrase, once.  Start
        // again makes them anew.
        // A retry's after the wipe: the containers are there too.
        let resume = (self.status.as_ref().is_some_and(plan::Status::work_found) && self.resume != Some(false)) || self.key_retry.is_some();
        let once = !twice_when_new(&k) || resume;
        let holds: Vec<String> = k.holds.iter().take(6).map(|h| Clean::line(h, 64).as_str().to_string()).collect();
        let names: Vec<String> = k.names.iter().take(6).map(|h| Clean::line(h, 64).as_str().to_string()).collect();
        // The disks it opens, by what they held and where they go (the
        // mock's words); the containers' names when that can't be said.
        let disks = self.plan.as_ref().map(|p| key_disks(p, &k)).unwrap_or_default();
        let mut text = if disks.is_empty() { s::opens(&names, &holds) } else { s::opens_disks(&disks) };
        text.push_str("\n\n");
        text.push_str(if self.key_retry.is_some() {
            s::PASS_AFTER_WIPE
        } else if resume {
            s::PASS_RESUME
        } else if once {
            s::PASS_KEPT_HEADER
        } else {
            s::PASS_NEW
        });
        let labels = if once { vec![o(s::LABEL_PASSPHRASE)] } else { vec![o(s::LABEL_PASSPHRASE), o(s::LABEL_AGAIN)] };
        let mut d = Passphrase::new(Chrome::ours(s::SCR_PASSPHRASES, &s::passphrase_title(n + 1, keys.len())), Clean::text(&text, cap::PROBLEM), labels);
        d.after = Clean::text(&self.boot_keyboard_line(&k), cap::PROBLEM);
        d.chrome.keys = Some(o(s::PASSPHRASE_KEYS));
        if self.keyboard.can_change {
            d.buttons.insert(1, Button::other(s::BTN_KEYBOARD, None, B_KEYBOARD));
        }
        loop {
            match ui.passphrase(&d) {
                Answer::Ok(v) => {
                    let first: &Secret = match v.first() {
                        Some(x) => x,
                        None => return Go::Stay,
                    };
                    let len = first.len() as u64;
                    if first.is_empty() {
                        d.notice = Some(o(s::PASS_EMPTY));
                    } else if v.iter().any(|x| x.expose() != first.expose()) {
                        d.notice = Some(o(s::PASS_MISMATCH));
                    } else if len < k.min_bytes || len > k.max_bytes {
                        d.notice = Some(o(&s::pass_length(k.min_bytes, k.max_bytes)));
                    } else {
                        // A new one whose characters move between its
                        // start-up prompts' layouts: warned of, not refused.
                        if !once {
                            match self.keys_differ(ui, &k, first) {
                                Some(Go::Stay) => {
                                    d.notice = Some(o(s::PASS_TYPE_ANOTHER));
                                    continue;
                                }
                                Some(g) => return g,
                                None => {}
                            }
                        }
                        let i = self.plan.as_ref().and_then(|p| p.keys.iter().position(|x| x.group == k.group)).unwrap_or(n);
                        match self.session.secret_file(&format!("k{i}"), first) {
                            Ok(path) => {
                                self.keys.retain(|(g, _, _)| *g != k.group);
                                self.keys.push((k.group.clone(), k.names.clone(), path));
                                self.pass_round = self.resume;
                                self.serials.clear();
                            }
                            Err(e) => return self.failed_here(ui, s::SESSION_FAILED, &e.to_string()),
                        }
                        drop(v);
                        return if n + 1 < keys.len() { Go::To(Step::Passphrase(n + 1)) } else { self.after_keys(ui) };
                    }
                }
                Answer::Button(B_KEYBOARD) => match self.keyboard_screen(ui) {
                    Go::Stay => {
                        d.after = Clean::text(&self.boot_keyboard_line(&k), cap::PROBLEM);
                    }
                    g => return g,
                },
                a => return Go::of(a),
            }
        }
    }

    /// The keys given: Resume when bko-holt's work is there, else Review.
    /// Asked again for Resume's answer (Start again's anew, Go on's as
    /// the first time): on to Review.
    pub(crate) fn after_keys(&mut self, ui: &mut dyn Ui) -> Go {
        // The keys a retry asked for again after the wipe: back to its
        // Restore, which makes the run again (`restore_screen`).
        if self.key_retry.is_some() {
            return Go::BackTo(Step::Restore);
        }
        if self.resume.is_some() {
            return Go::To(Step::Review);
        }
        let Some(l) = self.full_load(Stage::Status, false) else { return Go::Back };
        match self.status_run(ui, &l) {
            Ok(st) => self.status = Some(st),
            Err(g) => return g,
        }
        if self.status.as_ref().is_some_and(plan::Status::work_found) {
            Go::To(Step::Resume)
        } else {
            self.resume = None;
            Go::To(Step::Review)
        }
    }

    // ---- 7. Resume offer ----

    pub(crate) fn resume_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(st) = self.status.clone() else { return Go::Swap(Step::Review) };
        let Some(p) = self.plan.clone() else { return Go::Back };
        let host = self.host_name();
        let mut text = s::resume_head(&host);
        for (_, node, _) in &self.map {
            if let Some(c) = p.candidate(node) {
                let serial = serial_of(c.serial.as_deref()).map(|x| format!(", serial {x}")).unwrap_or_default();
                text.push_str(&format!("\n  {}, {}{serial}", disk_name(c.model.as_deref(), &c.node), gb(c.size_bytes)));
            }
        }
        text.push('\n');
        let cells: Vec<String> = st
            .stages
            .iter()
            .filter_map(|r| {
                let label = crate::demo::stage_label(&r.name)?;
                let mark = if r.state == "done" { "[x]" } else { "[ ]" };
                let mut c = format!("{mark} {label}");
                if r.name == "restore" && r.state != "done" && st.restore_started {
                    c = format!("{c:<30}{}", s::STARTED_NOT_FINISHED);
                }
                Some(c)
            })
            .collect();
        // Two a row, as the mock; a long one alone.
        let mut i = 0;
        while i < cells.len() {
            if cells[i].len() <= 30 && cells.get(i + 1).is_some_and(|c| c.len() <= 30) {
                text.push_str(&format!("\n  {:<30}{}", cells[i], cells[i + 1]));
                i += 2;
            } else {
                text.push_str(&format!("\n  {}", cells[i]));
                i += 1;
            }
        }
        text.push_str("\n\n");
        let mut m;
        // The choices come after the disks: room for every one's line.
        let room = cap::PROBLEM * (1 + self.map.len());
        if st.go_on {
            // The copy deletes nothing: over another backup's it would
            // leave both backups' files there.
            // (The list that says the system is complete names its backup:
            // bko-holt has no Go on with another.)
            let sure = st.makes_anew() || st.only_snapshots() || (st.snapshot.is_some() && st.snapshot == self.snap_arg());
            let choices = match sure {
                _ if st.only_snapshots() => s::resume_choices_snapshots(),
                true => s::RESUME_CHOICES.to_string(),
                false => s::resume_choices_unsure(&self.snap_when().0),
            };
            text.push_str(&if st.ask_again { s::resume_choices_ask_again(&choices) } else { choices });
            m = Message::new(
                Chrome::ours(s::SCR_RESUME, s::RESUME_TITLE),
                Clean::text(&text, room),
            );
            m.buttons = vec![Button::other(s::BTN_GO_ON, None, B_GO_ON), Button::other(s::BTN_START_AGAIN, None, B_START_AGAIN), Button::back()];
            m.focus = if sure { 0 } else { 2 };
        } else {
            let why: Vec<String> = st.why_not.iter().take(4).map(|w| Clean::line(w, cap::LINE).as_str().to_string()).collect();
            text.push_str(&s::resume_only_again(&why.join("; ")));
            m = Message::new(
                Chrome::ours(s::SCR_RESUME, s::RESUME_TITLE),
                Clean::text(&text, room),
            );
            m.buttons = vec![Button::other(s::BTN_START_AGAIN, None, B_START_AGAIN), Button::back()];
        }
        m.chrome.keys = Some(o(s::RESUME_KEYS));
        let anew = self.asked_keys().iter().any(twice_when_new);
        match ui.message(&m) {
            Answer::Button(B_GO_ON) if st.go_on => {
                self.resume = Some(true);
                self.serials.clear();
                // Typed for Start again, they may be new ones: the first
                // time's are asked for.
                if anew && self.pass_round == Some(false) {
                    return Go::To(Step::Passphrase(0));
                }
                Go::To(Step::Review)
            }
            Answer::Button(B_START_AGAIN) => {
                self.resume = Some(false);
                self.serials.clear();
                // New containers: their passphrases twice, as for new
                // disks (asked once, for the resume, until now).
                if anew && self.pass_round != Some(false) {
                    return Go::To(Step::Passphrase(0));
                }
                Go::To(Step::Review)
            }
            Answer::Ok(()) | Answer::Button(_) => Go::Stay,
            a => {
                // Back to the passphrases: asked as the first time, then
                // Resume again.
                self.resume = None;
                Go::of(a)
            }
        }
    }

    // ---- 8. Review ----

    pub(crate) fn review_screen(&mut self, ui: &mut dyn Ui) -> Go {
        let go_on = self.resume == Some(true);
        let again = self.resume == Some(false);
        // A plan, `--through plan`, always: `--only partition` under
        // --json is that stage's dry run, events, not a plan document.
        // With this session's record the plan has partition skipped, so
        // its targets aren't `will_erase`; Start again's runs wipe them
        // all (`--only partition`, every target in --erase), so each is
        // shown ERASED here (J14).
        let Some(l) = self.review_load(Stage::Plan, !go_on) else { return Go::Back };
        let p = match self.plan_run(ui, &l, s::PLANNING_REVIEW) {
            Ok(p) => p,
            Err(g) => return g,
        };
        self.plan = Some(p.clone());
        // A disk or a volume group left out here, after the passphrases: those typed for it go,
        // and the plan is made again, as this one was given their files.  (One with
        // a problem may name no keys for that alone.)
        let leaves_out = !self.leave_out.is_empty() || !self.leave_out_vg.is_empty();
        if leaves_out && self.key_retry.is_none() && p.problems.is_empty() {
            let keys = self.asked_keys();
            if self.drop_unasked(&keys) {
                return Go::Stay;
            }
        }
        let open = self.status.as_ref().is_none_or(|st| st.open);
        // What still blocks the run.  Start again's `--only close` comes
        // first when anything is open, and lets go of what `ours_busy`
        // names (bko-holt's own words for it: "`--only close` first lets
        // go of it").
        // Go on that opens first: the plan's erase gate names the disks
        // this session has no record of, which open takes (`open_refused`
        // is its own gate's word, asked of bko-holt when it runs); and the
        // plan, over every stage, has assemble and format run again
        // (`remake_after_restore`), which Go on's runs never do (status's
        // `resume.stages`): so none of them erases what no backup has
        // (`only_copy`) either.
        let opens = go_on && self.status.as_ref().is_some_and(plan::Status::opens);
        let keeps = go_on && self.status.as_ref().is_some_and(plan::Status::only_opens);
        // Start again's `--only partition` wipes the copy the plan still
        // finds there, another backup's (`other_snapshot`) or not
        // (`remake_after_restore`).
        let problems: Vec<plan::Problem> = p
            .problems
            .iter()
            .filter(|x| !(again && open && x.code == "ours_busy") && !(opens && ["erase_required", "remake_after_restore"].contains(&x.code.as_str())) && !(keeps && x.code == "only_copy"))
            .filter(|x| !(again && ["other_snapshot", "remake_after_restore"].contains(&x.code.as_str())))
            .cloned()
            .collect();
        let full = ui.full_screen();
        let host = self.host_name();
        let (when, date, bytes) = self.snap_when();
        // The stick's name for it (`Debian 13`), else the plan's.
        let os = self.chosen().and_then(|m| m.os.clone()).or_else(|| p.os_name.clone()).map(|x| Clean::line(&x, 64).as_str().to_string());
        let size = bytes.map(gb);
        let mark = self.snaps.iter().find(|x| Some(&x.id) == self.snap.as_ref()).and_then(Snap::mark);
        let mut text = s::review_head(&host, os.as_deref(), mark, &when, size.as_deref(), p.same_machine);
        let mut plain = text.clone();
        plain.push('\n');
        plain.push_str(s::NOTHING_CHANGED);
        text.push_str("\n\n");
        let next = self
            .status
            .as_ref()
            .and_then(|st| st.resume_stages.first().cloned().or_else(|| st.next.clone()))
            .and_then(|n| crate::demo::stage_label(&n))
            .unwrap_or("the next stage");
        text.push_str(&if go_on { s::review_go_on(next) } else { s::REVIEW_ERASE.to_string() });
        plain.push('\n');
        plain.push_str(&if go_on { s::review_go_on_plain(next) } else { s::REVIEW_ERASE_PLAIN.to_string() });
        // The rows: every target the run writes, in the old disks' order.
        let mut rows = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut unshown: Vec<String> = Vec::new();
        let mut by_size: Option<String> = None;
        let mut shown: Vec<plan::Disk> = Vec::new();
        for pair in &p.disks {
            let Some(t) = &pair.target else { continue };
            if seen.contains(&t.node) || !(go_on || again || t.will_erase || !t.writes.is_empty()) {
                continue;
            }
            seen.push(t.node.clone());
            // A disk the run writes that can't be shown can't be
            // confirmed: Restore is blocked, never passed over.
            let Some(c) = p.candidate(&t.node) else {
                unshown.push(Clean::line(&t.node, NODE_MAX).as_str().to_string());
                continue;
            };
            let word = if go_on {
                s::WORD_GOES_ON
            } else if again || t.will_erase {
                s::WORD_ERASED
            } else {
                s::WORD_WRITTEN
            };
            let (row, line) = serial_row(rows.len() + 1, word, c);
            if row.width != SERIAL_TAIL as u16 {
                by_size.get_or_insert(row.expect.clone());
            }
            plain.push('\n');
            plain.push_str(&line);
            rows.push(row);
            shown.push(c.clone());
        }
        if let Some(e) = &by_size {
            text.push_str("  ");
            text.push_str(&s::by_size_text(e));
        }
        let mut after: Vec<String> = Vec::new();
        let mut own: Vec<(String, String)> = Vec::new();
        for pair in &p.disks {
            let Some(t) = &pair.target else { continue };
            if t.same_identity {
                if let Some(c) = p.candidate(&t.node) {
                    own.push((disk_name(c.model.as_deref(), &c.node), super::disks::role(pair)));
                }
            }
        }
        match own.as_slice() {
            [] => {}
            [(name, role)] => after.push(s::own_disk_review(name, &host, role, &date)),
            all => after.push(s::own_disks_review(all, &host, &date)),
        }
        // (Whole, with every snapshot named: what doesn't fit scrolls.)
        after.extend(p.room_notes().map(|n| Clean::line(&n.text, NOTE_MAX).as_str().to_string()));
        let changes = self.changes(&p);
        let problem = problems.first().map(|x| Clean::line(&x.text, cap::PROBLEM).as_str().to_string());
        let problems_line = match &problem {
            Some(t) => s::review_problem(t),
            None => s::NO_PROBLEMS.to_string(),
        };
        let untouched: Vec<String> = p
            .candidates
            .iter()
            .filter(|c| !p.disks.iter().any(|d| d.target.as_ref().is_some_and(|t| t.node == c.node)))
            .map(|c| if c.refused.as_ref().is_some_and(|r| r.0 == "boot_disk") { s::THIS_STICK.to_string() } else { format!("the {}", disk_name(c.model.as_deref(), &c.node)) })
            .collect();
        let untouched = if untouched.is_empty() { s::NOTHING_ELSE.to_string() } else { untouched.join(", ") };
        if changes.is_empty() {
            after.push(format!("{}  {problems_line}", s::CHANGES_NONE));
            after.push(s::not_touched(&untouched));
        } else {
            for (i, c) in changes.iter().enumerate() {
                after.push(if i == 0 { format!("{:<10}{c}", s::CHANGES) } else { format!("{:<10}{c}", "") });
            }
            after.push(format!("{}  {problems_line}", s::not_touched(&untouched)));
        }
        // Nothing to confirm, or a disk the run writes not among the
        // disks found: never a restore.
        let blocked = if !unshown.is_empty() {
            Some(s::review_unshown(&unshown.join(", ")))
        } else if rows.is_empty() {
            Some(s::REVIEW_NO_ROWS.to_string())
        } else {
            None
        };
        if let Some(b) = &blocked {
            after.push(b.clone());
        }
        plain.push('\n');
        plain.push_str(&after.join("\n"));
        after.push(s::NOTHING_CHANGED.to_string());
        // Room for every disk's words, however many there are.
        let room = cap::PROBLEM * (2 + p.candidates.len()) + NOTE_MAX * p.room_notes().count();
        let mut d = Review {
            chrome: Chrome::ours(s::SCR_REVIEW, s::REVIEW_TITLE),
            text: Clean::text(&text, cap::PROBLEM),
            rows,
            after: Clean::text(&after.join("\n"), room),
            blocked: blocked.as_deref().map(|b| Clean::text(b, cap::PROBLEM)),
            notice: None,
            plain: Clean::text(&plain, room * 2),
            buttons: Vec::new(),
        };
        // bko-holt refuses --reformat with --fit: no Advanced once
        // a shrink or a grow is agreed on Disks.
        // Nor on Go on: what is formatted already stays as it is.
        let advanced = p.reformat_possible && !p.reformat.is_empty() && self.fit.is_empty() && !go_on;
        let restore = if self.opts.dry_run { s::BTN_SHOW_WHAT } else { s::BTN_RESTORE };
        if full {
            d.buttons.push(Button::new(restore, None, ui::Act::Ok));
            d.buttons.push(Button::other(s::BTN_COMMANDS, Some('c'), B_COMMANDS));
            if advanced {
                d.buttons.push(Button::other(s::BTN_ADVANCED, None, B_ADVANCED));
            }
        } else {
            d.buttons.push(Button::new(if self.opts.dry_run { s::BTN_SHOW_WHAT } else { s::BTN_RESTORE_NOW }, Some('r'), ui::Act::Ok));
            d.buttons.push(Button::other(s::BTN_EVERY_COMMAND, Some('c'), B_COMMANDS));
            if advanced {
                d.buttons.push(Button::other(s::BTN_ADVANCED, Some('a'), B_ADVANCED));
            }
        }
        d.buttons.push(Button::back());
        d.chrome.keys = Some(o(if self.opts.dry_run { s::REVIEW_KEYS_DRY } else { s::REVIEW_KEYS }));
        // What was typed for each disk shown, kept when it is still the
        // same disk (`DiskId`): a replan that put another disk at a row
        // asks for it again.
        let mut typed = typed_for(&std::mem::take(&mut self.serials), &shown);
        loop {
            let a = ui.review(&d, &mut typed);
            match a {
                Answer::Ok(()) => {
                    // The Ui checked them; checked again here, so no Ui
                    // can start a restore unconfirmed.
                    if let Some(b) = &d.blocked {
                        d.notice = Some(b.clone());
                        continue;
                    }
                    if let Some(i) = d.rows.iter().enumerate().position(|(i, r)| !ui::matches(typed.get(i).map_or("", String::as_str), &r.expect)) {
                        d.notice = Some(d.rows[i].wrong.clone());
                        continue;
                    }
                    if let Some(x) = problems.first() {
                        self.serials = typed_of(typed, &shown);
                        let g = self.review_problem(ui, x);
                        if matches!(g, Go::BackTo(_)) {
                            self.serials.clear();
                        }
                        return g;
                    }
                    self.serials = typed_of(typed, &shown);
                    self.reviewed = self.runs_of(&l, &p.plan_sha256, open);
                    self.seen = self.status.clone().map(|st| super::restore::Seen::new(st, shown.clone()));
                    self.outside = false;
                    self.log_mark = self.log_now();
                    self.confirmed = shown;
                    self.confirmed_erase = !go_on;
                    self.wipe = if go_on { super::restore::Wipe::Past } else { super::restore::Wipe::Due };
                    return Go::To(Step::Restore);
                }
                Answer::Button(B_COMMANDS) => {
                    if let Some(g) = self.commands(ui, &p, opens) {
                        self.serials = typed_of(typed, &shown);
                        return g;
                    }
                }
                Answer::Button(B_ADVANCED) if advanced => match self.another_fs(ui, &p) {
                    Ok(true) => {
                        // What will be written changed: the serials go.
                        return Go::Stay;
                    }
                    Ok(false) => {}
                    Err(g) => {
                        self.serials = typed_of(typed, &shown);
                        return g;
                    }
                },
                Answer::Back => {
                    self.serials.clear();
                    return Go::Back;
                }
                a => {
                    self.serials = typed_of(typed, &shown);
                    return Go::of(a);
                }
            }
        }
    }

    /// STAGES's runs, each stage alone; but where the other snapshots are made,
    /// boot (or these, with boot done) and all after it are one `--through
    /// close`.  Boot wipes the secrets, which only its own process still has for
    /// the snapshots; and these wipe them too, so that close alone would ask for
    /// the disks' passphrases again.
    pub(crate) fn runs_each(l: &Load, sha: &str, stages: &[&str]) -> Vec<Load> {
        let snapshots = stages.contains(&plan::SNAPSHOTS);
        let last = stages.iter().position(|x| snapshots && matches!(*x, "boot" | plan::SNAPSHOTS));
        let (alone, rest) = stages.split_at(last.unwrap_or(stages.len()));
        let mut v: Vec<Load> = alone.iter().map(|x| l.run_of(Stage::Only(x.to_string()), sha)).collect();
        if !rest.is_empty() {
            v.push(l.run_of(Stage::Through("close".to_string()), sha));
        }
        v
    }

    /// The runs Review's plan stands for, each its arguments with its
    /// stage, `--commit` and the plan's hash (`Load::run_of`): Go on's
    /// stages, status's `resume.stages` (from a bko-holt before RT10o,
    /// from status's next to close), one by one (`runs_each`); Start again's `--only
    /// close` when anything is open, its `--only partition`, then
    /// `--through close` (J14), `--erase` kept; else `--through close`.
    pub(crate) fn runs_of(&self, l: &Load, sha: &str, open: bool) -> Vec<Load> {
        let only = |x: &str| Stage::Only(x.to_string());
        let through_close = Stage::Through("close".to_string());
        match self.resume {
            // Go on: one by one (a `--through` would skip by status's
            // rows, which a resume's stages already show).
            Some(true) => {
                let Some(st) = self.status.as_ref() else { return Vec::new() };
                let mut stages: Vec<&str> = st.resume_stages.iter().map(String::as_str).collect();
                if stages.is_empty() {
                    stages = st.plan_stages().skip_while(|x| Some(*x) != st.next.as_deref()).collect();
                }
                App::runs_each(l, sha, &stages)
            }
            Some(false) => {
                let mut v = Vec::new();
                if open {
                    v.push(l.run_of(only("close"), sha));
                }
                v.push(l.run_of(only("partition"), sha));
                v.push(l.run_of(through_close, sha));
                v
            }
            None => vec![l.run_of(through_close, sha)],
        }
    }

    /// Review's "Changes:" lines, from bko-holt's plan: fit's new sizes,
    /// the filesystems chosen, the passphrases.
    pub(super) fn changes(&self, p: &Plan) -> Vec<String> {
        let mut v = Vec::new();
        for f in &p.fit {
            let (Some(a), Some(b)) = (f.old_sectors, f.new_sectors) else { continue };
            if a == b || a == 0 {
                continue;
            }
            let pair = p.disks.iter().find(|d| d.source.name == f.disk);
            let m = pair.and_then(|d| d.source.largest.as_ref()).and_then(|l| l.mount.clone().or(l.partition.clone())).unwrap_or_else(|| "the largest partition".into());
            let m = Clean::line(&m, 64).as_str().to_string();
            let change = pct((a.abs_diff(b) as f64) * 100.0 / a as f64);
            let (old, new) = (gb(a * f.sector), gb(b * f.sector));
            let decided = self.fit.iter().any(|x| x.0 == f.disk && x.2);
            let fill = self.fit.iter().any(|x| x.0 == f.disk && x.1 == super::holt_args::Fit::Fill);
            if b < a {
                v.push(s::shrinks(&m, &change, &old, &new, decided));
                continue;
            }
            // Growing, bko-holt's verdict for this pair says whether what is
            // mounted grows too (`grow.mount_stays`: else the partition is
            // what grows) and whether an MBR entry's reach stops it.
            let z = p.target_of(&f.disk).and_then(|c| c.size_for(&f.disk));
            let keeps = z.filter(|z| z.grow_stays.is_some());
            let short = z.is_some_and(|z| z.grow_unused > 0);
            // `--fit SRC=fill-lv`: the partition and the LV grown with it
            // (`fit[].lv`, holt-json.md's open question 37).
            if let Some(l) = &f.lv {
                let part = Clean::line(z.and_then(|z| z.partition.as_deref()).unwrap_or("the largest partition"), 64).as_str().to_string();
                let name = Clean::line(&l.name, 64).as_str().to_string();
                let lm = l.mount.as_deref().map_or_else(|| name.clone(), |x| Clean::line(x, 64).as_str().to_string());
                v.push(s::grows_lv(&part, &old, &new, &lm, &name, &gb(l.old_bytes), &gb(l.new_bytes), short));
                continue;
            }
            match keeps {
                Some(z) => {
                    let part = Clean::line(z.partition.as_deref().unwrap_or("the largest partition"), 64).as_str().to_string();
                    v.push(s::grows(&part, &change, &old, &new, fill, short, Some(&m)));
                }
                None => v.push(s::grows(&m, &change, &old, &new, fill, short, None)),
            }
        }
        for (m, t) in &self.reformat {
            let was = p.reformat.iter().find(|r| r.mount == *m).map(|r| fs_name(&r.kind)).unwrap_or_default();
            v.push(s::made_as(Clean::line(m, 64).as_str(), &fs_name(t), &was));
        }
        // An old pool's device is erased, and a disk here, a boot area not
        // restored; some come back without what the backup lacks; the rest
        // come back empty.
        let (boot, rest): (Vec<&String>, Vec<&String>) = self.accept_empty.iter().partition(|d| self.accept_empty_boot.iter().any(|b| b.0 == **d));
        let (pools, rest): (Vec<&String>, Vec<&String>) = rest.into_iter().partition(|d| self.accept_empty_pools.contains(d));
        let (seeds, rest): (Vec<&String>, Vec<&String>) = rest.into_iter().partition(|d| self.accept_empty_seeds.iter().any(|x| x.0 == **d));
        let (part, rest): (Vec<&String>, Vec<&String>) = rest.into_iter().partition(|d| self.accept_empty_part.contains(d));
        let (gone, empty): (Vec<&String>, Vec<&String>) = rest.into_iter().partition(|d| self.accept_empty_gone.contains(d));
        v.extend(gone.iter().map(|d| s::is_gone(Clean::line(d, cap::LINE).as_str())));
        v.extend(pools.iter().map(|d| s::pool_is_erased(Clean::line(d, cap::LINE).as_str())));
        let (here, empty): (Vec<&String>, Vec<&String>) = empty.into_iter().partition(|d| d.starts_with("/dev/"));
        v.extend(here.iter().map(|d| s::is_erased(Clean::line(d, cap::LINE).as_str())));
        v.extend(boot.iter().map(|d| s::boot_area_change(Clean::line(d, cap::LINE).as_str())));
        v.extend(seeds.iter().map(|d| s::seed_comes_back_empty(Clean::line(d, cap::LINE).as_str(), self.accept_empty_seeds.contains(&((*d).clone(), true)))));
        match part.as_slice() {
            a if a.len() > 2 => v.push(s::come_back_without(a.len())),
            a => v.extend(a.iter().map(|d| s::comes_back_without(Clean::line(d, cap::LINE).as_str()))),
        }
        match empty.as_slice() {
            a if a.len() > 2 => v.push(s::come_back_empty(a.len(), a.iter().all(|x| x.contains('/')))),
            a => v.extend(a.iter().map(|lv| s::comes_back_empty(Clean::line(lv, cap::LINE).as_str()))),
        }
        v.extend(self.accept_luks_defaults.iter().map(|d| s::luks_defaults_change(Clean::line(d, cap::LINE).as_str())));
        for d in &self.leave_out {
            let name = match p.disks.iter().position(|x| x.source.name == *d) {
                Some(i) => format!("Old disk {} ({})", i + 1, disk_name(p.disks[i].source.model.as_deref(), &p.disks[i].source.name)),
                None => Clean::line(d, NODE_MAX).as_str().to_string(),
            };
            v.push(s::left_out_change(&name, self.images_on(std::slice::from_ref(d)).as_deref()));
        }
        v.extend(p.vgs_left_out().map(vg_left_out));
        if !self.keys.is_empty() && self.status.as_ref().is_none_or(|st| !st.work_found()) {
            v.push(s::CHANGE_PASSPHRASE.to_string());
        }
        if !p.reformat_possible {
            v.push(s::NO_OTHER_FS.to_string());
        }
        v
    }

    /// A problem the plan still has: its help screen, with the fix its
    /// code has (holt-json.md, "Plan problems").
    pub(crate) fn review_problem(&mut self, ui: &mut dyn Ui, x: &plan::Problem) -> Go {
        let first_key = Step::Passphrase(0);
        // One LV at a time, its own words, and its own yes or no: one whose
        // content the dump couldn't read, or a raw one with no image in the
        // backup (a raw partition's problem names no `lv`).
        let lv = x.lv.clone().filter(|_| matches!(x.code.as_str(), "lv_unread" | "raw_image_missing"));
        let lack = plan::Lack::of(x);
        // The old disks with none of the backup's files: left out on a yes.
        let out = Some(x.disks.clone()).filter(|d| x.code == plan::NOT_IN_BACKUP && !d.is_empty());
        // A filesystem whose files aren't in the backup (its only copy, or
        // nothing bko-holt recognises), or a pool no backup has: empty
        // (erased) on a yes.  Never `/`, and not again once accepted
        // (bko-holt would be refusing something else).
        let fs = x
            .dev
            .clone()
            .filter(|d| plan::ACCEPT_EMPTY_CODES.contains(&x.code.as_str()) && !d.is_empty() && x.mount.as_deref() != Some("/") && !self.accept_empty.contains(d));
        // A LUKS2 volume whose metadata the backup couldn't read: made with
        // cryptsetup's defaults on a yes, and not asked again.
        let luks = x.dev.clone().filter(|d| x.code == plan::LUKS_UNREAD && x.accept != Some(false) && !d.is_empty() && !self.accept_luks_defaults.contains(d));
        // DECISION(only-confirmed-disks): a plan that would touch a disk that wasn't chosen stops
        // until that disk is unplugged. Alternative: offer to go on. User, 2026-12-09.
        if plan::BYSTANDER_CODES.contains(&x.code.as_str()) {
            // Its way on is a disk unplugged (or one pulled by mistake):
            // whatever its answer, every confirmation is typed again.
            let g = self.bystander_problem(ui, x);
            self.serials.clear();
            return g;
        }
        if out.is_some() {
            self.know_images(x);
        }
        // An only copy beside a raw volume, whose old disks may be left out
        // instead (2026-12-28): the same question, by a fix of its own.
        let or_out = Some(x.disks.clone()).filter(|d| x.code == "only_copy" && !d.is_empty());
        if or_out.is_some() {
            self.know_images(x);
        }
        let mut fixes = match x.code.as_str() {
            "lv_unread" | "raw_image_missing" if lv.is_some() => vec![(s::BTN_ACCEPT_EMPTY.to_string(), Go::Swap(Step::Review))],
            "only_copy" if fs.is_some() => vec![(s::BTN_ERASE_ONLY_COPY.to_string(), Go::Swap(Step::Review))],
            "fs_unrecognised" | "zfs_not_imported" if fs.is_some() => vec![(s::BTN_ACCEPT_EMPTY.to_string(), Go::Swap(Step::Review))],
            "zfs_stale_pool" if fs.is_some() => vec![(s::BTN_ERASE_ONLY_COPY.to_string(), Go::Swap(Step::Review))],
            plan::BOOT_AREA_MISSING if fs.is_some() => vec![(s::BTN_WITHOUT_BOOT_AREA.to_string(), Go::Swap(Step::Review))],
            plan::LUKS_UNREAD if luks.is_some() => vec![(s::BTN_LUKS_DEFAULTS.to_string(), Go::Swap(Step::Review))],
            _ if !x.leave_out_vg.is_empty() => vec![(s::BTN_TO_LEAVE_OUT_VG.to_string(), Go::Swap(Step::Review))],
            plan::NOT_IN_BACKUP if out.is_some() => vec![(s::BTN_TO_LEAVE_OUT.to_string(), Go::Swap(Step::Review))],
            // holt-json.md, "Plan problems": a disk's, or a plan that
            // changed since it was shown, goes back to Disks.
            c if plan::DISK_CODES.contains(&c) || c == "plan_changed" => vec![(s::BTN_TO_DISKS.to_string(), Go::BackTo(Step::Disks))],
            c if plan::KEY_CODES.contains(&c) && self.history.contains(&first_key) => vec![(s::BTN_TO_PASSPHRASES.to_string(), Go::BackTo(first_key))],
            // Made anew over this session's restore, or another backup
            // copied over it: Resume's Start again.
            "remake_after_restore" | "other_snapshot" if self.history.contains(&Step::Resume) => vec![(s::BTN_TO_RESUME.to_string(), Go::BackTo(Step::Resume))],
            _ => Vec::new(),
        };
        if or_out.is_some() {
            fixes.push((s::BTN_TO_LEAVE_OUT.to_string(), Go::BackTo(Step::Review)));
        }
        let mut p = super::Problem {
            code: "plan_problem",
            screen: s::SCR_REVIEW,
            title: s::REVIEW_PROBLEM_TITLE.to_string(),
            // (A pool's names are the question's: here they would be cut off, and the end with them.)
            what: if !x.datasets.is_empty() && x.text.chars().count() > cap::PROBLEM {
                s::pool_problem_what(x.pool.as_deref().map(|p| Clean::line(p, 64).as_str().to_string()).as_deref(), x.datasets.len())
            } else {
                s::review_problem_what(Clean::line(&x.text, cap::PROBLEM).as_str())
            },
            why: if plan::ERASE_CODES.contains(&x.code.as_str()) { s::ERASE_PROBLEM_WHY.to_string() } else { s::REVIEW_PROBLEM_WHY.to_string() },
            todo: if lv.is_some() && x.code == "raw_image_missing" {
                s::RAW_MISSING_TODO.to_string()
            } else if lv.is_some() {
                s::LV_UNREAD_TODO.to_string()
            } else if out.is_some() {
                if x.images.is_empty() { s::LEAVE_OUT_TODO } else { s::LEAVE_OUT_IMAGES_TODO }.to_string()
            } else if !x.leave_out_vg.is_empty() {
                s::LEAVE_OUT_VG_TODO.to_string()
            } else if !x.vg_needed.is_empty() {
                s::VG_NEEDED_TODO.to_string()
            } else if fs.is_some() && x.code == "only_copy" && x.vg.is_some() {
                s::VG_ONLY_COPY_TODO.to_string()
            } else if fs.is_some() && x.code == "only_copy" && x.left_out.is_some() {
                s::LEFT_OUT_TODO.to_string()
            } else if luks.is_some() {
                s::LUKS_UNREAD_TODO.to_string()
            } else if fs.is_some() && !x.datasets.is_empty() {
                s::pool_todo(way_of(x).as_deref())
            } else if fs.is_some() && !x.partitions.is_empty() {
                if lack.apart() { s::MD_PARTITIONS_APART_TODO } else { s::MD_PARTITIONS_TODO }.to_string()
            } else if fs.is_some() && x.unread.is_some() {
                s::UNREAD_TODO.to_string()
            } else if fs.is_some() && !x.lvs.is_empty() {
                let apart = x.lvs.iter().all(|l| plan::Lack::of(l).apart());
                if apart { s::ONLY_COPY_LVS_APART_TODO } else { s::ONLY_COPY_LVS_TODO }.to_string()
            } else if fs.is_some() && x.seed_of.is_some() {
                s::only_copy_seed_todo(x.why.is_some(), x.seed_of_several())
            } else if fs.is_some() && x.is_unmade() {
                s::UNMADE_CONTENT_TODO.to_string()
            } else if fs.is_some() && x.code == "only_copy" {
                s::only_copy_todo(lack, way_of(x).as_deref())
            } else if fs.is_some() && x.code == "zfs_stale_pool" {
                s::ZFS_STALE_POOL_TODO.to_string()
            } else if fs.is_some() && x.code == "zfs_not_imported" {
                s::ZFS_NOT_IMPORTED_TODO.to_string()
            } else if fs.is_some() && x.code == plan::BOOT_AREA_MISSING && x.why.as_deref() == Some("too_big") {
                s::BOOT_AREA_TOO_BIG_TODO.to_string()
            } else if fs.is_some() && x.code == plan::BOOT_AREA_MISSING {
                s::BOOT_AREA_TODO.to_string()
            } else if fs.is_some() {
                s::FS_UNRECOGNISED_TODO.to_string()
            } else {
                s::REVIEW_PROBLEM_TODO.to_string()
            },
            fixes,
            again: true,
            back: None,
        };
        if or_out.is_some() {
            p.todo = format!("{}  {}", p.todo, s::OR_LEAVE_OUT_TODO);
        }
        let go = self.problem(ui, p);
        if let Some(d) = or_out.filter(|_| go == Go::BackTo(Step::Review)) {
            return self.leave_out_question(ui, s::SCR_REVIEW, x.os.as_deref(), &d).map_or_else(|g| g, |_| Go::Stay);
        }
        if go == Go::Swap(Step::Review) && !x.leave_out_vg.is_empty() {
            return match self.leave_out_vg_question(ui, s::SCR_REVIEW, x) {
                Ok(true) => self.status_again(ui),
                Ok(false) => Go::Stay,
                Err(g) => g,
            };
        }
        if let (Go::Swap(Step::Review), Some(dev)) = (&go, &luks) {
            return self.luks_defaults_question(ui, dev);
        }
        match (go, lv, out, fs) {
            (Go::Swap(Step::Review), Some(lv), _, _) => {
                let name = Clean::line(&lv, cap::LINE);
                let text = if x.code == "raw_image_missing" {
                    let mount = x.mount.as_deref().map(|m| Clean::line(m, 64).as_str().to_string()).filter(|m| !m.is_empty());
                    s::raw_missing(name.as_str(), mount.as_deref())
                } else {
                    s::accept_empty(name.as_str())
                };
                self.accept_empty(ui, lv, s::ACCEPT_EMPTY_TITLE, &text, s::BTN_LEAVE_EMPTY)
            }
            // Review plans again either way.
            (Go::Swap(Step::Review), None, Some(d), _) => match self.leave_out_question(ui, s::SCR_REVIEW, x.os.as_deref(), &d) {
                Ok(_) => Go::Stay,
                Err(g) => g,
            },
            // Several LVs: each its own question, until a No.
            (Go::Swap(Step::Review), None, None, Some(_)) if !x.lvs.is_empty() => {
                for lv in &x.lvs {
                    let Some(dev) = lv.dev.clone().filter(|d| !d.is_empty()) else { continue };
                    let g = self.only_copy_question(ui, lv, &dev);
                    if !self.accept_empty.contains(&dev) {
                        return g;
                    }
                }
                Go::Stay
            }
            (Go::Swap(Step::Review), None, None, Some(dev)) => {
                let (title, text, yes) = self.accept_empty_words(x, &dev);
                if x.code == "zfs_stale_pool" && !self.accept_empty_pools.contains(&dev) {
                    let g = self.accept_empty(ui, dev.clone(), title, &text, yes);
                    if self.accept_empty.contains(&dev) {
                        self.accept_empty_pools.push(dev);
                    }
                    return g;
                }
                // (Its device is empty, whatever the backup has.)
                if x.seed_of.is_some() {
                    let g = self.accept_empty(ui, dev.clone(), title, &text, yes);
                    if x.why.is_none() && self.accept_empty.contains(&dev) {
                        self.accept_empty_seeds.push((dev, x.seed_of_several()));
                    }
                    return g;
                }
                if x.code == "only_copy" {
                    return self.only_copy_question(ui, x, &dev);
                }
                if x.code == plan::BOOT_AREA_MISSING {
                    let g = self.accept_empty(ui, dev.clone(), title, &text, yes);
                    if self.accept_empty.contains(&dev) {
                        self.accept_empty_boot.push((dev, x.again.clone()));
                    }
                    return g;
                }
                self.accept_empty(ui, dev, title, &text, yes)
            }
            (g, _, _, _) => g,
        }
    }

    /// Whether `only_copy`'s DEV may be erased.
    fn only_copy_question(&mut self, ui: &mut dyn Ui, x: &plan::Problem, dev: &str) -> Go {
        let (title, text, yes) = self.accept_empty_words(x, dev);
        let g = self.accept_empty(ui, dev.to_string(), title, &text, yes);
        if (!plan::Lack::of(x).empties() || !x.partitions.is_empty()) && self.accept_empty.iter().any(|d| d == dev) {
            self.accept_empty_part.push(dev.to_string());
        } else if (x.is_unmade() || x.vg.is_some()) && self.accept_empty.iter().any(|d| d == dev) {
            self.accept_empty_gone.push(dev.to_string());
        }
        g
    }

    /// The question for `only_copy`'s, `fs_unrecognised`'s,
    /// `zfs_stale_pool`'s, `zfs_not_imported`'s or `boot_area_missing`'s DEV
    /// (`plan::ACCEPT_EMPTY_CODES`): its title, its
    /// text (the device, what is on it and where, as the refusal names
    /// them, and what a yes loses), and its yes.
    fn accept_empty_words(&self, x: &plan::Problem, dev: &str) -> (&'static str, String, &'static str) {
        let dev = Clean::line(dev, cap::LINE).as_str().to_string();
        let ty = x.fstype.as_deref().map(|t| Clean::line(t, 32).as_str().to_string()).filter(|t| !t.is_empty());
        let mount = x.mount.as_deref().map(|m| Clean::line(m, 64).as_str().to_string()).filter(|m| !m.is_empty());
        // The disk it is on now: the plan's candidate for `target`.
        let disk = || {
            x.target.as_deref().map(|t| {
                self.plan
                    .as_ref()
                    .and_then(|p| p.candidate(t))
                    .map(|c| format!("the {} ({})", disk_name(c.model.as_deref(), &c.node), Clean::line(&c.node, NODE_MAX).as_str()))
                    .unwrap_or_else(|| format!("/dev/{}", Clean::line(t, NODE_MAX).as_str()))
            })
        };
        let word = |v: &Option<String>| v.as_deref().map(|v| Clean::line(v, 64).as_str().to_string()).filter(|v| !v.is_empty());
        let lack = plan::Lack::of(x);
        if let Some(things) = x.left_out.as_deref().filter(|_| x.code == "only_copy") {
            let things = Clean::line(things, cap::PROBLEM);
            (s::LEFT_OUT_TITLE, s::left_out(things.as_str(), &disk().unwrap_or(dev)), s::BTN_ERASE_IT)
        } else if let Some(vg) = word(&x.vg).filter(|_| x.code == "only_copy") {
            let why = x.unread.as_deref().map(|w| Clean::line(w, cap::LINE).as_str().to_string());
            let text = s::vg_only_copy(&dev, &vg, &named(&x.volumes), disk().as_deref(), why.as_deref());
            (s::ONLY_COPY_TITLE, text, s::BTN_ERASE_IT)
        } else if !x.datasets.is_empty() {
            let sets = named(&x.datasets);
            let why = x.unread.as_deref().map(|w| Clean::line(w, cap::LINE).as_str().to_string());
            let text = s::pool_data(word(&x.pool).as_deref(), &sets, x.datasets.len() > 1, way_of(x).as_deref(), x.hides, x.beside, disk().as_deref(), why.as_deref(), x.undated);
            (s::ONLY_COPY_PART_TITLE, text, s::BTN_ERASE_IT)
        } else if !x.partitions.is_empty() {
            let parts = Clean::line(&x.partitions.join(", "), cap::PROBLEM);
            let why = x.unread.as_deref().map(|w| Clean::line(w, cap::LINE).as_str().to_string());
            let text = s::md_partitions(&dev, parts.as_str(), x.partitions.len() > 1, disk().as_deref(), why.as_deref(), x.undated, lack.apart());
            (s::ONLY_COPY_PART_TITLE, text, s::BTN_ERASE_IT)
        } else if x.is_unmade() {
            let why = x.unread.as_deref().map(|w| Clean::line(w, cap::LINE).as_str().to_string());
            (s::ONLY_COPY_TITLE, s::unmade_content(lack, &dev, ty.as_deref(), x.left_empty, disk().as_deref(), why.as_deref(), x.undated), s::BTN_ERASE_IT)
        } else if let Some(why) = &x.unread {
            let why = Clean::line(why, cap::LINE).as_str().to_string();
            let pool = (x.code == "zfs_stale_pool").then(|| s::old_pool(word(&x.pool).as_deref(), word(&x.guid).as_deref()));
            (s::UNREAD_TITLE, s::unread(lack, &dev, ty.as_deref(), mount.as_deref(), disk().as_deref(), &why, pool.as_deref()), s::BTN_ERASE_IT)
        } else if x.seed_of.is_some() {
            // (Its `why` may be of one of several only: the words true of any.)
            let several = x.seed_of_several();
            let lack = x.why.as_ref().map(|_| if several { plan::Lack::Unknown } else { lack });
            (s::ONLY_COPY_SEED_TITLE, s::only_copy_seed(lack, several, &dev, way_of(x).as_deref()), s::BTN_ERASE_IT)
        } else if x.code == "only_copy" {
            let words = if x.undated { s::only_copy_undated } else { s::only_copy };
            let text = words(lack, &dev, ty.as_deref(), mount.as_deref(), disk().as_deref(), way_of(x).as_deref());
            (s::only_copy_title(lack), text, s::BTN_ERASE_IT)
        } else if x.code == "zfs_not_imported" {
            (s::ZFS_NOT_IMPORTED_TITLE, s::zfs_not_imported(&dev, word(&x.pool).as_deref(), word(&x.guid).as_deref()), s::BTN_LEAVE_EMPTY)
        } else if x.code == "zfs_stale_pool" {
            let within = x.container.as_deref().map(|c| s::stale_pool_container(c, word(&x.container_at).as_deref()));
            let text = s::zfs_stale_pool(&dev, word(&x.pool).as_deref(), word(&x.guid).as_deref(), word(&x.live_guid).as_deref(), disk().as_deref(), within.as_deref());
            (s::ZFS_STALE_POOL_TITLE, text, s::BTN_ERASE_IT)
        } else if x.code == plan::BOOT_AREA_MISSING {
            let again = x.again.as_deref().map(|a| Clean::line(a, cap::PROBLEM).as_str().to_string());
            let text = s::boot_area(&dev, x.what.as_deref().unwrap_or(""), x.why.as_deref() == Some("too_big"), x.boots.as_deref().unwrap_or(""), x.loader, again.as_deref());
            (s::BOOT_AREA_TITLE, text, s::BTN_YES_GO_ON)
        } else {
            (s::FS_UNRECOGNISED_TITLE, s::fs_unrecognised(&dev, ty.as_deref(), mount.as_deref(), x.by.as_deref() == Some("fstab")), s::BTN_LEAVE_EMPTY)
        }
    }

    /// Keep what X, `plan::NOT_IN_BACKUP` or an only copy whose disks may be left
    /// out, says of the images on its disks.
    pub(crate) fn know_images(&mut self, x: &plan::Problem) {
        self.leave_out_images.retain(|i| !x.images.iter().any(|n| n.name == i.name));
        self.leave_out_images.extend(x.images.iter().cloned());
    }

    /// The names of what the backup has images of on the old disks DISKS;
    /// None: of nothing there.  (An image whose name is missing: an empty
    /// list, so that it is still said.)
    fn images_on(&self, disks: &[String]) -> Option<Vec<String>> {
        let on: Vec<&plan::Image> = self.leave_out_images.iter().filter(|i| i.disks.iter().any(|d| disks.contains(d))).collect();
        let named = on.iter().filter(|i| !i.name.is_empty()).map(|i| Clean::line(&i.name, cap::LINE).as_str().to_string());
        (!on.is_empty()).then(|| named.collect())
    }

    /// Whether the old disks DISKS, of which the backup has no files
    /// (`plan::NOT_IN_BACKUP`, audit 2026-12-14 A6; or an only copy), are left out of the
    /// restore: asked on its own, the focus on No, Esc No.  Ok(true): left
    /// out (`--leave-out-disk` on every load from now on; their choices on
    /// Disks and the serials go); Ok(false): No or Back, nothing changed.
    pub(crate) fn leave_out_question(&mut self, ui: &mut dyn Ui, screen: &str, os: Option<&str>, disks: &[String]) -> Result<bool, Go> {
        let named: Vec<String> = disks
            .iter()
            .map(|d| {
                self.plan
                    .as_ref()
                    .and_then(|p| p.disks.iter().enumerate().find(|(_, x)| x.source.name == *d))
                    .map(|(i, x)| s::old_disk_named(i + 1, &disk_name(x.source.model.as_deref(), &x.source.name), &gb(x.source.size_bytes), &role(x)))
                    .unwrap_or_else(|| format!("Old disk {}", Clean::line(d, NODE_MAX).as_str()))
            })
            .collect();
        let os = os.map(|x| Clean::line(x, 32).as_str().to_string());
        let text = s::leave_out(os.as_deref(), &named, self.images_on(disks).as_deref());
        let mut q = Question::new(Chrome::ours(screen, s::LEAVE_OUT_TITLE), Clean::text(&text, cap::PROBLEM));
        q.yes = o(s::BTN_LEAVE_OUT);
        q.no = o(s::BTN_DONT);
        q.no_first = true;
        q.esc_no = true;
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                // Nor is their target one that the status read before should
                // name: Try again compares a new one with it (`Seen::holds`).
                let gone: Vec<String> = self.map.iter().filter(|(src, _, _)| disks.contains(src)).map(|(_, node, _)| node.clone()).collect();
                if let Some(st) = &mut self.status {
                    for on in [&mut st.ours, &mut st.earlier, &mut st.recorded, &mut st.partitioned] {
                        on.retain(|n| !gone.contains(n));
                    }
                }
                for d in disks {
                    if !self.leave_out.contains(d) {
                        self.leave_out.push(d.clone());
                    }
                    // No target for it: bko-holt refuses a --map of a disk
                    // it leaves out.
                    self.map.retain(|(src, _, _)| src != d);
                    self.fit.retain(|(src, _, _)| src != d);
                }
                // (A volume group on that disk goes with it.)
                self.forget_vgs();
                self.forget_accepted();
                Ok(true)
            }
            Answer::Ok(false) | Answer::Back => Ok(false),
            a => Err(Go::of(a)),
        }
    }

    /// What was accepted may name a device of what is left out now, which
    /// bko-holt refuses as naming nothing; its name (`VG/LV`, dm-3) doesn't
    /// say what it is on.  So all of it goes, and Review asks again about what
    /// is left.
    fn forget_accepted(&mut self) {
        self.accept_empty.clear();
        self.accept_empty_pools.clear();
        self.accept_empty_part.clear();
        self.accept_empty_gone.clear();
        self.accept_empty_seeds.clear();
        self.accept_empty_boot.clear();
        self.accept_luks_defaults.clear();
        // What will be written changed: the serials go.
        self.serials.clear();
    }

    /// The volume groups left out, and that they were asked about: the layout
    /// that the answers were for is another one now.
    pub(crate) fn forget_vgs(&mut self) {
        self.leave_out_vg.clear();
        self.leave_out_vg_asked.clear();
    }

    /// Whether the volume group of X, which LVM can't make or activate again, is
    /// left out of the restore: asked on its own, the focus on No, Esc No.  Of
    /// two with one name the user picks which first.  Only what bko-holt
    /// offers is (`plan::VgWay`).  Ok(true): left out (`--leave-out-vg` on every
    /// load from now on).
    pub(crate) fn leave_out_vg_question(&mut self, ui: &mut dyn Ui, screen: &str, x: &plan::Problem) -> Result<bool, Go> {
        let says = s::sentence(Clean::line(x.says.as_deref().unwrap_or(&x.text), cap::PROBLEM).as_str());
        let needed: Vec<String> = x
            .vg_needed
            .iter()
            .filter_map(|g| Some(s::vg_needed(&vg_on(g), Clean::line(g.why.as_deref()?, cap::LINE).as_str())))
            .collect();
        let i = if x.leave_out_vg.len() > 1 {
            let item = |w: &plan::VgWay| {
                let each: Vec<String> = w.groups.iter().map(|g| s::vg_row(&vg_on(g), Clean::line(&g.uuid, 64).as_str())).collect();
                let mounts: Vec<String> = w.mounts.iter().map(|m| Clean::line(m, 64).as_str().to_string()).collect();
                let row = format!("{}\n{}", each.join("\n"), s::vg_row_mounts(&mounts));
                (Clean::text(&row, cap::PROBLEM), Clean::default())
            };
            let items = x.leave_out_vg.iter().map(item).collect();
            let mut m = Menu::new(Chrome::ours(screen, s::WHICH_VG_TITLE), Clean::text(&format!("{says}\n\n{}", s::WHICH_VG), 2 * cap::PROBLEM), items);
            m.buttons = vec![Button::back()];
            match ui.menu(&m) {
                Answer::Ok(i) if i < x.leave_out_vg.len() => i,
                Answer::Ok(_) | Answer::Back => return Ok(false),
                a => return Err(Go::of(a)),
            }
        } else {
            0
        };
        let Some(way) = x.leave_out_vg.get(i) else { return Ok(false) };
        let missing = clauses(&way.missing);
        let text = s::leave_out_vg(&says, &needed, &missing, way.groups.len() > 1);
        let mut q = Question::new(Chrome::ours(screen, s::LEAVE_OUT_VG_TITLE), Clean::text(&text, NAMES_MAX + 2 * cap::PROBLEM));
        q.yes = o(s::BTN_LEAVE_OUT);
        q.no = o(s::BTN_DONT);
        q.no_first = true;
        q.esc_no = true;
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                self.leave_out_vg.push(way.clone());
                self.forget_accepted();
                Ok(true)
            }
            Answer::Ok(false) | Answer::Back => Ok(false),
            a => Err(Go::of(a)),
        }
    }

    /// A volume group was left out on Review.  The status read before was of a
    /// restore with it: read again, and Resume asks again where a restore was
    /// begun.
    fn status_again(&mut self, ui: &mut dyn Ui) -> Go {
        let Some(l) = self.full_load(Stage::Status, false) else { return Go::Back };
        match self.status_run(ui, &l) {
            Ok(st) => self.status = Some(st),
            Err(g) => return g,
        }
        self.resume = None;
        if self.status.as_ref().is_some_and(plan::Status::work_found) {
            return Go::Swap(Step::Resume);
        }
        Go::Stay
    }

    /// A disk `--only-disk` leaves alone that the plan would still touch
    /// (`plan::BYSTANDER_CODES`): the restore is blocked, bko-holt's why
    /// shown with the disk's name; Try again (or Back) plans again, once
    /// that disk is disconnected, and the fix goes back to Disks.
    fn bystander_problem(&mut self, ui: &mut dyn Ui, x: &plan::Problem) -> Go {
        let disk = self
            .plan
            .as_ref()
            .zip(x.target.as_deref())
            .and_then(|(p, t)| p.candidate(t).map(|c| format!("the {}", disk_name(c.model.as_deref(), &c.node))).or_else(|| Some(format!("/dev/{}", Clean::line(t, NODE_MAX).as_str()))))
            .unwrap_or_else(|| s::A_DISK_LEFT_ALONE.to_string());
        // The disk with the backup, or this stick: needed, never to be
        // disconnected; what holds it open is closed from Shell instead.
        let needed = self
            .plan
            .as_ref()
            .zip(x.target.as_deref())
            .and_then(|(p, t)| p.candidate(t)?.refused.as_ref())
            .is_some_and(|(code, _)| matches!(code.as_str(), "backup_drive" | "boot_disk" | "running_root"));
        let p = super::Problem {
            code: "plan_problem",
            screen: s::SCR_REVIEW,
            title: s::BYSTANDER_TITLE.to_string(),
            what: s::bystander_what(&disk, Clean::line(&x.text, cap::PROBLEM).as_str()),
            why: s::BYSTANDER_WHY.to_string(),
            todo: if needed { s::BYSTANDER_NEEDED_TODO } else { s::BYSTANDER_TODO }.to_string(),
            fixes: vec![(s::BTN_TO_DISKS.to_string(), Go::BackTo(Step::Disks))],
            again: true,
            back: None,
        };
        self.problem(ui, p)
    }

    /// Whether DEV, an LV or a filesystem whose content isn't in the
    /// backup, may come back empty (`--accept-empty DEV` on every load from
    /// then on): TEXT asked on its own, YES its yes, the focus on No, Esc
    /// No.  Review plans again either way.
    fn accept_empty(&mut self, ui: &mut dyn Ui, dev: String, title: &str, text: &str, yes: &str) -> Go {
        let mut q = Question::new(Chrome::ours(s::SCR_REVIEW, title), Clean::text(text, NAMES_MAX + 2 * cap::PROBLEM));
        q.yes = o(yes);
        q.no = o(s::BTN_DONT);
        q.no_first = true;
        q.esc_no = true;
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                if !self.accept_empty.contains(&dev) {
                    self.accept_empty.push(dev);
                }
                // What will be written changed: the serials go.
                self.serials.clear();
                Go::Stay
            }
            Answer::Ok(false) | Answer::Back => Go::Stay,
            a => Go::of(a),
        }
    }

    /// Whether the LUKS2 volume DEV, whose header metadata the backup
    /// couldn't read (`luks_unread`), may be made with cryptsetup's
    /// defaults (`--accept-luks-defaults DEV` on every load from then on):
    /// asked on its own, the focus on No, Esc No.  Review plans again
    /// either way.
    fn luks_defaults_question(&mut self, ui: &mut dyn Ui, dev: &str) -> Go {
        let text = s::luks_unread(Clean::line(dev, cap::LINE).as_str());
        let mut q = Question::new(Chrome::ours(s::SCR_REVIEW, s::LUKS_UNREAD_TITLE), Clean::text(&text, cap::PROBLEM));
        q.yes = o(s::BTN_USE_DEFAULTS);
        q.no = o(s::BTN_DONT);
        q.no_first = true;
        q.esc_no = true;
        match ui.yes_no(&q) {
            Answer::Ok(true) => {
                self.accept_luks_defaults.push(dev.to_string());
                // What will be written changed: the serials go.
                self.serials.clear();
                Go::Stay
            }
            Answer::Ok(false) | Answer::Back => Go::Stay,
            a => Go::of(a),
        }
    }

    /// Commands: the plan's text, as text mode prints it (J18); on a Go
    /// on that opens first, open's commands before it (`commands_text`).
    fn commands(&mut self, ui: &mut dyn Ui, p: &Plan, opens: bool) -> Option<Go> {
        let lines: Vec<Clean> = commands_text(p, opens).iter().take(COMMANDS_MAX).map(|l| Clean::line(l, cap::LOG_LINE)).collect();
        let v = TextView::new(Chrome::ours(s::SCR_REVIEW, s::COMMANDS_TITLE), lines);
        match ui.view(&v) {
            Answer::Ok(()) | Answer::Back => None,
            a => Some(Go::of(a)),
        }
    }

    /// Advanced: another filesystem.  Ok(true) when the choice changed
    /// (Review plans again, its serials cleared).
    fn another_fs(&mut self, ui: &mut dyn Ui, p: &Plan) -> Result<bool, Go> {
        let mut rows = Vec::new();
        let mut types: Vec<Vec<String>> = Vec::new();
        for r in &p.reformat {
            let mut ts = vec![r.kind.clone()];
            let mut note = Vec::new();
            for (t, why) in &r.to {
                match why {
                    None => ts.push(t.clone()),
                    Some(w) => note.push(Clean::line(w, cap::LINE).as_str().to_string()),
                }
            }
            let start = self.reformat.iter().find(|(m, _)| *m == r.mount).and_then(|(_, t)| ts.iter().position(|x| x == t)).unwrap_or(0);
            let mount = Clean::line(&r.mount, 64).as_str().to_string();
            rows.push(CycleRow {
                label: o(&format!("{mount:<11}{:<8}->  ", fs_name(&r.kind))),
                choices: ts.iter().map(|t| o(&fs_name(t))).collect(),
                start,
                note: Clean::text(&note.join("\n"), cap::PROBLEM),
            });
            types.push(ts);
        }
        let mut d = Cycle {
            chrome: Chrome::ours(s::SCR_REVIEW, s::ADVANCED_FS_TITLE),
            text: o(s::ADVANCED_FS_TEXT),
            rows,
            after: o(s::ADVANCED_FS_AFTER),
            as_was: o(s::AS_IT_WAS),
            changed: o(s::CHANGED),
            cant: o(s::CANT_CHANGE),
            buttons: vec![Button::ok(), Button::other(s::BTN_UNDO_ALL, None, B_UNDO), Button::back()],
        };
        loop {
            match ui.cycle(&d) {
                Answer::Ok(choice) => {
                    let mut new = Vec::new();
                    for (i, c) in choice.iter().enumerate() {
                        if let (Some(r), Some(t)) = (p.reformat.get(i), types.get(i).and_then(|ts| ts.get(*c))) {
                            if *c > 0 {
                                new.push((r.mount.clone(), t.clone()));
                            }
                        }
                    }
                    let changed = new != self.reformat;
                    if changed {
                        self.reformat = new;
                        self.serials.clear();
                    }
                    return Ok(changed);
                }
                Answer::Button(B_UNDO) => {
                    for r in &mut d.rows {
                        r.start = 0;
                    }
                }
                Answer::Back => return Ok(false),
                a => return Err(Go::of(a)),
            }
        }
    }
}

/// A word for a shell line, quoted when it needs to be (bko-holt's
/// `shell_quote`, so open's commands read as the plan's text does).
fn shell_word(w: &str) -> String {
    if !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=,+@%^".contains(&b)) {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', "'\\''"))
    }
}

/// One command of the plan's `open` as the plan's text shows a stage's:
/// its why as comments, then the line a person would type (a read-back,
/// which bko-holt makes itself, as a comment).
fn open_lines(c: &plan::PlanCmd) -> Vec<String> {
    let mut v: Vec<String> = c.why.iter().flat_map(|w| w.lines().map(|l| format!("# {l}")).collect::<Vec<_>>()).collect();
    match c.kind.as_str() {
        "check" => v.push(s::open_check(c.dev.as_deref().unwrap_or("?"))),
        "write" => v.push(format!("cat > {}", shell_word(c.path.as_deref().unwrap_or("?")))),
        "note" => {}
        // A kind this doesn't know: its argv as given, never left out.
        _ => v.push(c.argv.iter().map(|a| shell_word(a)).collect::<Vec<_>>().join(" ")),
    }
    if let Some(n) = c.stdin_bytes.filter(|_| c.kind != "write") {
        v.push(s::open_stdin(n));
    }
    v
}

/// Commands' lines (holt-json.md's open question 38): on a Go on that
/// opens first (status's `resume.stages` begin with `open`), open's
/// commands under their own heading, from the plan's `open`, or one line
/// saying this stick's bko-holt doesn't list them; then the plan's text
/// as text mode prints it (J18), as for any restore.
pub fn commands_text(p: &Plan, opens: bool) -> Vec<String> {
    let mut v = Vec::new();
    if opens {
        match &p.open {
            Some(cmds) => {
                v.push(s::OPEN_HEAD.to_string());
                if cmds.is_empty() {
                    v.push(s::OPEN_NOTHING.to_string());
                }
                for c in cmds {
                    v.extend(open_lines(c));
                }
            }
            None => v.extend(s::OPEN_UNLISTED.lines().map(str::to_string)),
        }
        v.push(String::new());
        v.push(s::OPEN_THEN.to_string());
        v.push(String::new());
    }
    v.extend(p.text.lines().map(str::to_string));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key names each disk it opens once, whatever was mounted from it, and both
    /// disks of a ZFS mirror.  The disk with `/` is the system's, wherever `/` comes.
    #[test]
    fn a_key_names_each_disk_once() {
        let pair = |src: &str, node: &str| plan::Pair {
            source: plan::Source { name: src.into(), mounts: vec!["/".into(), "/home".into()], ..Default::default() },
            target: Some(plan::Target { node: node.into(), ..Default::default() }),
        };
        let disk = |node: &str, model: &str| plan::Disk { node: node.into(), model: Some(model.into()), ..Default::default() };
        let p = Plan { disks: vec![pair("vda", "sda"), pair("vdb", "sdb")], candidates: vec![disk("sda", "One"), disk("sdb", "Two")], ..Default::default() };
        for holds in [["/", "/home"], ["/home", "/"]] {
            let key = |kind: &str| Key { kind: kind.into(), holds: holds.map(String::from).into(), ..Default::default() };
            assert_eq!(key_disks(&p, &key("zfs")), ["the system disk (One)", "the system disk (Two)"]);
            assert_eq!(key_disks(&p, &key("luks")), ["the system disk (One)"]);
        }
    }

    /// Commands (holt-json.md's open question 38): open's commands first
    /// on a Go on that opens, under their own heading; one line where the
    /// plan doesn't list them; a fresh restore's as it was.
    #[test]
    fn commands_list_opens_commands_first_on_a_go_on_that_opens() {
        let cmd = |kind: &str, argv: &[&str], dev: Option<&str>, why: Option<&str>| plan::PlanCmd {
            kind: kind.into(),
            argv: argv.iter().map(|x| x.to_string()).collect(),
            dev: dev.map(str::to_string),
            why: why.map(str::to_string),
            ..plan::PlanCmd::default()
        };
        let mut p = Plan { text: "# bko-holt load plan for /run/bko-rescue/layout.json\n# ---- partition ----\nwipefs --all /dev/vdb".into(), ..Plan::default() };
        let plain: Vec<String> = p.text.lines().map(str::to_string).collect();
        assert_eq!(commands_text(&p, false), plain, "a fresh restore's: the plan's text alone");
        assert_eq!(commands_text(&p, true), s::OPEN_UNLISTED.lines().chain(["", s::OPEN_THEN, ""]).map(str::to_string).chain(plain.clone()).collect::<Vec<_>>(), "no `open`: not known, said");
        p.open = Some(vec![
            cmd("check", &[], Some("/dev/vdb3"), None),
            cmd("run", &["sh", "-c", "[ -e /dev/mapper/cryptroot ] || cryptsetup open /dev/vdb3 cryptroot"], None, Some("LUKS on /dev/vdb3: opened as cryptroot, nothing made")),
            cmd("run", &["vgchange", "--devicesfile", "", "--activate", "y", "vg"], None, None),
        ]);
        let v = commands_text(&p, true);
        assert_eq!(
            v[..7],
            [
                s::OPEN_HEAD,
                "# check: /dev/vdb3, read back before it is opened",
                "# LUKS on /dev/vdb3: opened as cryptroot, nothing made",
                "sh -c '[ -e /dev/mapper/cryptroot ] || cryptsetup open /dev/vdb3 cryptroot'",
                "vgchange --devicesfile '' --activate y vg",
                "",
                s::OPEN_THEN,
            ]
        );
        assert_eq!(v[8..], plain[..]);
        assert_eq!(commands_text(&p, false), plain, "Go on that doesn't open: as before");
        p.open = Some(Vec::new());
        assert_eq!(commands_text(&p, true)[..2], [s::OPEN_HEAD, s::OPEN_NOTHING]);
    }

    #[test]
    fn a_serial_is_confirmed_by_its_last_six() {
        let mut c = plan::Disk { node: "sdb".into(), size_bytes: 2_000_398_934_016, model: Some("WDC WD20EFRX-68EUZN0".into()), serial: Some("WD-WCC4M5XK7HPL".into()), ..plan::Disk::default() };
        assert_eq!(confirm_by(&c), ("XK7HPL".to_string(), true));
        assert!(ui::matches("xk7hpl", "XK7HPL") && ui::matches(" XK7 HPL ", "XK7HPL") && !ui::matches("XK7HP", "XK7HPL"));
        // Spaces in it never count as one of the six.
        c.serial = Some("  WD-WCC4M5 XK7 HPL  ".into());
        assert_eq!(confirm_by(&c), ("XK7HPL".to_string(), true));
        c.serial = Some("A1B".into());
        assert_eq!(confirm_by(&c), ("A1B".to_string(), true), "shorter than six: all of it");
        // One the screens can't show whole, one of spaces alone, a shared
        // one: its size and kernel name, which tell two alike apart.
        c.serial = Some("X".repeat(cap::SERIAL + 1));
        assert_eq!(confirm_by(&c), ("2.00 TB sdb".to_string(), false));
        c.serial = Some("   ".into());
        assert_eq!(confirm_by(&c).1, false);
        c.serial = Some("WD-WCC4M5XK7HPL".into());
        c.serial_shared = true;
        assert_eq!(confirm_by(&c), ("2.00 TB sdb".to_string(), false), "a shared serial tells nothing");
        let mut twin = c.clone();
        twin.node = "sdc".into();
        assert_ne!(confirm_by(&c).0, confirm_by(&twin).0, "two of one size and model are told apart");
        c.serial = None;
        c.model = None;
        assert_eq!(confirm_by(&c).0, "2.00 TB sdb");
        assert!(!ui::matches("", ""), "nothing never confirms");
        assert_eq!(spelled("2318E6"), "2 3 1 8 E 6");
    }

    #[test]
    fn a_confirmation_is_kept_for_its_own_disk_only() {
        let a = plan::Disk { node: "sdb".into(), path: "/dev/sdb".into(), size_bytes: 2_000_398_934_016, model: Some("WDC WD20EFRX-68EUZN0".into()), ..plan::Disk::default() };
        let nvme = plan::Disk { node: "nvme0n1".into(), path: "/dev/nvme0n1".into(), size_bytes: 1_000_204_886_016, model: Some("CT1000P3PSSD8".into()), serial: Some("2318E6F3A9C1".into()), ..plan::Disk::default() };
        let kept = typed_of(vec!["F3A9C1".into(), "2.00 TB sdb".into()], &[nvme.clone(), a.clone()]);
        assert_eq!(typed_for(&kept, &[nvme.clone(), a.clone()]), ["F3A9C1", "2.00 TB sdb"], "the same disks: kept");
        assert_eq!(typed_for(&kept, &[a.clone(), nvme.clone()]), ["2.00 TB sdb", "F3A9C1"], "each follows its disk");
        // Another disk at sdb, the same rounded size, no serial: what
        // confirms it reads the same, but it was typed for the one before.
        let b = plan::Disk { model: Some("ST2000DM008-2UB102".into()), size_bytes: 2_000_000_000_000, ..a.clone() };
        assert_eq!(confirm_by(&a).0, confirm_by(&b).0);
        assert_eq!(typed_for(&kept, &[nvme.clone(), b.clone()]), ["F3A9C1", ""]);
        for c in [plan::Disk { by_id: Some("/dev/disk/by-id/ata-X".into()), ..a.clone() }, plan::Disk { path: "/dev/sdx".into(), ..a.clone() }, plan::Disk { serial: Some("Z1".into()), ..a.clone() }] {
            assert_eq!(typed_for(&kept, &[c]), [""], "any part of its identity changed: asked again");
        }
        assert!(typed_of(vec![String::new()], &[a]).is_empty(), "nothing typed, nothing kept");
    }

    #[test]
    fn a_serial_is_never_cut() {
        // The review's example: a long model, a 15-character serial.
        let r = review_row("ERASED", "500 GB", "Samsung SSD 870 EVO 500GB", "S6PXNM0T412345A", 6);
        assert_eq!(r, format!("ERASED   500 GB  Samsung SSD 870 EVO 500GB\n{:40}S6PXNM0T412345A", ""));
        // A 20-character NVMe serial with a short model.
        let r = review_row("ERASED", "1.00 TB", "CT1000P3PSSD8", "2318E6F3A9C1ABCDEF12", 6);
        assert!(r.ends_with("\n                                        2318E6F3A9C1ABCDEF12"), "{r}");
        // One that fits stays on the row, as the mock draws it.
        let r = review_row("ERASED", "480 GB", "KINGSTON SA400S37480G", "50026B7782A1F3C4", 6);
        assert_eq!(r, "ERASED   480 GB  KINGSTON SA400S37480G  50026B7782A1F3C4");
        // Drawn: every character of the serial is on the screen.
        let mut d = plan::Disk { node: "sda".into(), size_bytes: 500_107_862_016, model: Some("Samsung SSD 870 EVO 500GB".into()), serial: Some("S6PXNM0T412345A".into()), ..plan::Disk::default() };
        let (row, _) = serial_row(1, s::WORD_ERASED, &d);
        let mut s2 = crate::widgets::serials::Serials::new(&[(row.text.clone(), row.width)], &[]);
        s2.window = 4;
        let mut c = crate::screen::Canvas::new(8, 80, crate::screen::DIALOG);
        s2.draw(&mut c, 0, true);
        let dump = c.dump(crate::term::out::Lines::Ascii, false);
        assert!(dump.contains("S6PXNM0T412345A"), "{dump}");
        d.serial = Some("X".repeat(48));
        let (row, _) = serial_row(1, s::WORD_ERASED, &d);
        assert!(row.text.as_str().ends_with(&"X".repeat(48)), "{:?}", row.text.as_str());
    }
}
