//! Tests only: anything in any order on the two `Disks`, by load, which may
//! fail or be killed at any command, by bko-rescue and by hand; the disks'
//! names may swap and load's marks go.  What is wrong is told from what was
//! done, not from what load says.

use super::super::random::{
    Chance, End, Led, Runs, begun, copies, end, follow, says, search, unless_killed,
};
use super::*;

#[derive(Clone, Copy, Debug)]
enum Op {
    /// A run onto the disk: of the backup, --only or --through and the
    /// stage, --erase, --json.
    Load(
        &'static str,
        &'static str,
        [&'static str; 2],
        bool,
        bool,
        End,
    ),
    /// One, and what load says to do where it refuses that, to go on or
    /// (true) to start again, to the end.
    Follow(&'static str, &'static str, [&'static str; 2], bool, bool),
    /// bko-rescue's Go on, where status offers it, and its Start again.
    GoOn(&'static str, &'static str),
    Again(&'static str, &'static str, End),
    /// The stage by hand, of the backup.
    Hand(&'static str, Stage, &'static str),
    /// The disk's array, container or group is opened by hand.
    Open(&'static str),
    LetGo,
    Swap,
    /// The newest backup is this one, or the archiver doesn't say.
    Latest(Option<&'static str>),
    /// One of load's marks is gone, or (true) empty.
    Mark(usize, bool),
    Reboot,
}

/// Where a session begins: with disks that have those serials, and an older
/// restore each (true).
type From = (On, [&'static str; 2], bool);

const SNAPS: [&str; 3] = [A, B, "latest"];

fn from(c: &mut Chance) -> From {
    const OWN: [&str; 2] = ["TARGET-1", "TARGET-2"];
    let serials = c.one(&[OWN, OWN, ["BRIDGE"; 2], [""; 2]]);
    (c.one(&ON), serials, c.once_in(2))
}

fn op(c: &mut Chance) -> Op {
    let disk = c.one(&["vdb", "vdb", "vdc"]);
    let snap = c.one(&SNAPS);
    let (erase, json) = (c.once_in(4), c.once_in(2));
    let load = |run, erase, c: &mut Chance| Op::Load(disk, snap, run, erase, json, end(c));
    match c.below(40) {
        0..=7 => load(["--only", c.one(&LOADS)], erase, c),
        8..=16 => {
            let to = ["assemble", "format", "mount", "restore", "close", "close"];
            load(["--through", c.one(&to)], erase, c)
        }
        17 => load(["--only", "partition"], true, c),
        18 => {
            let run = [["--only", c.one(&LOADS)], ["--through", "close"]][c.below(2)];
            Op::Follow(disk, snap, run, json, c.once_in(2))
        }
        19 | 20 => Op::GoOn(disk, snap),
        21 | 22 => Op::Again(disk, snap, end(c)),
        23..=31 => Op::Hand(disk, c.one(&STAGES), c.one(&SNAPS[..2])),
        32 | 33 => Op::Open(disk),
        34 => Op::Swap,
        35 => Op::Latest(Some(c.one(&SNAPS[..2])).filter(|_| !c.once_in(5))),
        36 => Op::Mark(c.below(64), c.once_in(2)),
        37 if c.once_in(3) => Op::Reboot,
        _ => Op::LetGo,
    }
}

/// What a disk holds that can be lost while its table is there: / and /boot,
/// and where its group's label and metadata are.
#[derive(Clone, Default, PartialEq)]
struct Is {
    table: bool,
    root: Vec<u8>,
    boot: Vec<u8>,
    group: Vec<u8>,
}

/// What is known of a disk from what was done.
#[derive(Clone, Default)]
struct Was {
    /// What it held as load's last partition stage began: format may be due
    /// over it.
    older: Option<Is>,
    /// There were files as the machine started: whose, no mark says.
    before_boot: bool,
    /// In this session load made something here; its own copy has begun
    /// since; and somebody has copied by hand then.
    made: bool,
    copied: bool,
    by_hand: bool,
    /// Its file system was made by hand since, which no mark says either.
    emptied: bool,
    /// A boot stage has ended on the files that are there.
    booted: bool,
}

struct Session {
    d: Disks,
    serials: [&'static str; 2],
    was: BTreeMap<&'static str, Was>,
    /// Whose files a disk holds can't be known: the marks are gone, or may be
    /// another disk's, or name a word (layload.md, "Known").
    unsure: bool,
    /// Why the last run of load's failed.
    said: RefCell<String>,
    log: Vec<String>,
}

impl Session {
    fn new((on, serials, used): From) -> Self {
        let d = Disks::new("again-random", on, serials, used);
        Self {
            was: Self::started(&d),
            d,
            serials,
            unsure: false,
            said: RefCell::default(),
            log: Vec::new(),
        }
    }

    /// `was`, as the machine starts.
    fn started(d: &Disks) -> BTreeMap<&'static str, Was> {
        let was = |disk| Was {
            before_boot: !copies(&d.root(disk)).is_empty(),
            ..Was::default()
        };
        DISKS.map(|disk| (disk, was(disk))).into()
    }

    fn is(&self, disk: &str) -> Is {
        let in_group = self.d.volumes.borrow().get(disk) == Some(&true);
        let mut group = self.d.group(disk).filter(|_| in_group).unwrap_or_default();
        group.truncate(2 * HEADER);
        Is {
            table: self.d.s.exists(&format!("/dev/{disk}3")),
            root: self.d.root(disk),
            boot: self.d.boot(disk).unwrap_or_default(),
            group,
        }
    }

    /// `load` onto DISK, ending so: its exit, or None where it is killed, the
    /// commands it ran, and all that in a line with why it failed.
    fn go(
        &self,
        disk: &str,
        snap: &str,
        a: &[&str],
        end: End,
    ) -> (Option<u8>, Vec<String>, String) {
        let (at, far) = match end {
            End::Whole => (0, None),
            End::Fails(at, far) | End::Killed(at, far) => (at, Some(("", far))),
        };
        let d = &self.d;
        d.stop.set(far);
        d.later.set(at);
        d.killed.set(matches!(end, End::Killed(..)));
        let ran = RefCell::new(Vec::new());
        let o = d.opts(disk, snap, a);
        let run = || {
            run_with(&d.lay, &o, &d.s, &o.stages(), &|c, _, _| {
                ran.borrow_mut().push(c.argv.join(" "));
                d.step(c)
            })
        };
        let out = unless_killed(run);
        *self.said.borrow_mut() = out.iter().map(|x| x.2.clone()).collect();
        d.stop.set(None);
        d.killed.set(false);
        let ran = ran.into_inner();
        let mut line = format!("{disk} {} {end:?}: ", a.join(" "));
        line += &says(&out, ran.len());
        line += &format!(", {} there", copies(&d.root(disk)));
        (out.map(|x| x.0), ran, line)
    }

    /// The same, and whether it did what it may not.
    fn load(
        &mut self,
        disk: &'static str,
        snap: &str,
        a: &[&str],
        erase: bool,
        end: End,
    ) -> Result<Option<u8>, String> {
        let dev = format!("/dev/{disk}");
        let all = [&["--erase", dev.as_str()][..usize::from(erase) * 2], a].concat();
        let was = DISKS.map(|d| (d, self.is(d)));
        let had = begun(&self.d.s);
        let (code, ran, line) = self.go(disk, snap, &all, end);
        let has = begun(&self.d.s);
        let [wiped, copying] = [0, 1].map(|i| has[i] > had[i]);
        let newest = self.d.says.borrow().latest();
        let of = Some(snap).filter(|x| *x != "latest").or(newest);
        let of = if of == Some(B) { "B" } else { "A" };
        self.unsure |= snap == "latest" && newest.is_none();
        self.log.push(format!("{of} to {line}"));
        let mut before = Is::default();
        for (d, x) in was {
            let now = self.is(d);
            if d != disk {
                right(now == x, || format!("OTHER disk {d} was written"))?;
                continue;
            }
            let kept = |now: &[u8], was: &[u8]| copies(now).starts_with(&copies(was));
            let group = now.group == x.group || copies(&x.root).is_empty();
            let older = self.was[d].older.as_ref();
            // (An array gives back what it held, and /boot is made anew
            // beside it.)
            let may = |was: &[u8], older: Option<&[u8]>| erase || !x.table || older == Some(was);
            let root = kept(&now.root, &x.root) && group;
            let boot = kept(&now.boot, &x.boot);
            right(
                (root || may(&x.root, older.map(|o| &o.root[..])))
                    && (boot || may(&x.boot, older.map(|o| &o.boot[..]))),
                || {
                    format!(
                        "LOST on {d}: {}, /boot's {}",
                        copies(&x.root),
                        copies(&x.boot)
                    )
                },
            )?;
            before = x;
        }
        let has = |what: &[&str]| ran.iter().any(|w| what.iter().all(|x| w.contains(x)));
        let now = self.is(disk);
        let w = self.was.get_mut(disk).unwrap();
        if wiped {
            *w = Was {
                older: Some(before.clone()),
                made: true,
                ..Was::default()
            };
        }
        // (Not one that failed.)
        let mkfs = |w: &String| w.starts_with("mk") && w.contains(self.d.on.mkfs());
        if ran.iter().any(mkfs) && now.root != before.root {
            (w.made, w.copied, w.by_hand, w.emptied) = (true, false, false, false);
            w.booted = false;
        }
        w.made |= has(&["mdadm --create"]) || has(&["luksFormat"]) || has(&["pvcreate"]);
        let mut there: Vec<char> = copies(&now.root).chars().collect();
        there.sort_unstable();
        there.dedup();
        let there = String::from_iter(there);
        let known = self.unsure || !w.made || w.copied && w.by_hand || w.before_boot;
        if copied(&ran) {
            let wrote = copies(&now.root).len() > copies(&before.root).len();
            right(there == of || known || !wrote && code != Some(0), || {
                format!("MIXED on {disk}: {there} after a copy of {of}")
            })?;
        }
        w.copied |= copying;
        // (Its mark goes as the stage begins.)
        let ended = has(&["grub-install"]) && self.d.s.exists(&status::boot_marker());
        w.booted = ended || w.booted && !copying;
        if code == Some(0) && a.starts_with(&["--through", "close", "--commit"]) {
            // (In text a copy by hand counts as the one asked for.)
            let known = known || w.by_hand && !copied(&ran);
            right(
                there == of && self.d.whole(disk) && w.booted || known,
                || format!("UNDONE on {disk}: {there} there after a restore of {of}"),
            )?;
        }
        Ok(code)
    }

    fn go_on(&mut self, disk: &'static str, snap: &str) -> Result<(), String> {
        let v = self.d.status(disk, snap);
        let says = v.at(&["resume", "go_on"]).and_then(Value::as_bool);
        let stages = v.arr_at(&["resume", "stages"]).iter();
        let stages: Vec<_> = stages.filter_map(Value::as_str).collect();
        self.log
            .push(format!("{disk} goes on: {says:?} {stages:?}"));
        if says != Some(true) {
            return Ok(());
        }
        for s in &stages {
            let run = ["--only", s, "--commit", "--json"];
            if self.load(disk, snap, &run, false, End::Whole)? != Some(0) {
                return Ok(());
            }
        }
        let w = &self.was[disk];
        let emptied = w.emptied && !stages.contains(&"restore");
        let known = self.unsure || !w.made || w.by_hand || emptied;
        right(self.d.whole(disk) && w.booted || known, || {
            format!("UNDONE on {disk} once it went on")
        })
    }

    fn follow(
        &mut self,
        disk: &'static str,
        snap: &'static str,
        run: [&'static str; 2],
        json: &[&str],
        anew: bool,
    ) -> Result<(), String> {
        let led = follow(&mut (&mut *self, disk), snap, run, json, anew)?;
        let w = &self.was[disk];
        let whole = self.d.whole(disk) && (w.booted || !w.made);
        right(whole || !led || self.unsure, || {
            format!("UNDONE on {disk} once somebody did what load said")
        })
    }

    fn hand(&mut self, disk: &'static str, s: Stage, snap: &str) -> Result<(), String> {
        let d = &self.d;
        let there = d.s.exists(&format!("/dev/{disk}3"));
        let (open, mounted) = (d.open.borrow().clone(), d.mounted.borrow().clone());
        let free = open.is_none() && mounted.is_none();
        let node =
            d.s.exists(&d.node(disk)) && (d.on == On::Partition || open.as_deref() == Some(disk));
        let boot = d.on == On::Array || !d.boot(disk).unwrap_or_default().is_empty();
        let may = match s {
            Stage::Partition => free,
            Stage::Assemble => there && mounted.is_none() && open.is_none_or(|x| x == disk),
            Stage::Format => node && mounted.is_none(),
            Stage::Mount => node && mounted.is_none() && boot && !d.root(disk).is_empty(),
            Stage::Restore => mounted.as_deref() == Some(disk),
            Stage::Close => true,
            _ => false,
        };
        if !may {
            return Ok(());
        }
        let w = self.was.get_mut(disk).unwrap();
        if s == Stage::Restore {
            d.copy(disk, if snap == B { "B" } else { "A" }, true);
            (w.by_hand, w.booted) = (true, false);
        }
        // (What format was due over is taken for one by hand too.)
        let root = d.root(disk);
        w.by_hand |= s == Stage::Mount && w.older.as_ref().is_some_and(|o| o.root == root);
        let end = match s {
            Stage::Restore => Ok(()),
            _ => d.hand(disk, s),
        };
        if s == Stage::Format && end.is_ok() {
            let w = self.was.get_mut(disk).unwrap();
            (w.emptied, w.booted) = (true, false);
        }
        let of = copies(&d.root(disk));
        self.log
            .push(format!("{disk} {} by hand: {end:?}, {of} there", s.name()));
        Ok(())
    }

    fn open(&mut self, disk: &str) {
        let d = &self.d;
        let held = d
            .raw
            .borrow()
            .get(&format!("{disk}3"))
            .is_some_and(|x| !x.is_empty());
        let there = held && d.on != On::Partition && d.s.exists(&format!("/dev/{disk}3"));
        let active = d.volumes.borrow().get(disk) == Some(&true);
        let can = active || d.on != On::Volume;
        if !there || !can || d.open.borrow().is_some() {
            return;
        }
        d.opened(Some(disk), active);
        self.log.push(format!("{disk} opened by hand"));
    }

    fn marks(&self) -> Vec<std::path::PathBuf> {
        let mut dirs = vec![self.d.t.p(crate::load::RUN_DIR)];
        let mut all = Vec::new();
        while let Some(dir) = dirs.pop() {
            for x in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let to = if x.path().is_dir() {
                    &mut dirs
                } else {
                    &mut all
                };
                to.push(x.path());
            }
        }
        all.sort();
        all
    }

    fn op(&mut self, op: Op) -> Result<(), String> {
        match op {
            Op::Load(disk, snap, run, erase, json, end) => {
                let a = [&run[..], &["--commit"], JSON[usize::from(json)]].concat();
                self.load(disk, snap, &a, erase, end)?;
            }
            Op::Follow(disk, snap, run, json, anew) => {
                self.follow(disk, snap, run, JSON[usize::from(json)], anew)?;
            }
            Op::GoOn(disk, snap) => self.go_on(disk, snap)?,
            Op::Again(disk, snap, end) => {
                let only = ["--only", "partition", "--commit", "--json"];
                if self.load(disk, snap, &only, true, End::Whole)? == Some(0) {
                    let on = ["--through", "close", "--commit", "--json"];
                    self.load(disk, snap, &on, true, end)?;
                }
            }
            Op::Hand(disk, s, snap) => self.hand(disk, s, snap)?,
            Op::Open(disk) => self.open(disk),
            Op::LetGo => {
                self.d.let_go();
                self.log.push("let go".into());
            }
            Op::Swap => {
                self.d.let_go();
                self.d.swap(self.serials);
                self.serials.swap(0, 1);
                let [b, c] = DISKS.map(|d| self.was[d].clone());
                self.was = [(DISKS[0], c), (DISKS[1], b)].into();
                self.unsure |= self.serials[0] == self.serials[1];
                self.log.push("the names swap".into());
            }
            Op::Latest(is) => {
                let says = is.map(listing).ok_or("no answer".to_string());
                self.d.says.borrow_mut().answer = says;
                self.log.push(format!("latest is {is:?}"));
            }
            Op::Mark(n, cut) => {
                let marks = self.marks();
                let Some(at) = n.checked_rem(marks.len()) else {
                    return Ok(());
                };
                let name = marks[at].display().to_string();
                if cut {
                    std::fs::write(&marks[at], "").unwrap();
                } else {
                    std::fs::remove_file(&marks[at]).unwrap();
                }
                // (assemble.unfinished tells what is to be taken down.)
                let own = ["/copied/", "/left/", "/assemble.unfinished"];
                self.unsure |= own.iter().any(|x| name.contains(x));
                self.log
                    .push(format!("{name} is {}", if cut { "empty" } else { "gone" }));
            }
            Op::Reboot => {
                self.d.let_go();
                let _ = std::fs::remove_dir_all(self.d.t.p(crate::load::RUN_DIR));
                self.was = Self::started(&self.d);
                self.log.push("reboot".into());
            }
        }
        Ok(())
    }
}

impl Led for (&mut Session, &'static str) {
    fn run(&mut self, snap: &str, a: &[&str], erase: &str) -> Result<(Option<u8>, String), String> {
        let erase = erase.contains(&format!("--erase /dev/{}", self.1));
        let code = self.0.load(self.1, snap, a, erase, End::Whole)?;
        Ok((code, self.0.said.borrow().clone()))
    }

    fn let_go(&mut self) {
        self.0.d.let_go();
    }

    fn unsure(&self) -> bool {
        self.0.unsure || self.0.serials == ["BRIDGE"; 2]
    }
}

fn anything(runs: &Runs) {
    let make = |c: &mut Chance| {
        let (from, n) = (from(c), 4 + c.below(12));
        (from, (0..n).map(|_| op(c)).collect())
    };
    search(runs, make, |from, ops: &[Op]| {
        let mut s = Session::new(from);
        let mut ops = ops.iter();
        let end = ops.try_for_each(|x| s.op(*x));
        end.map_err(|e| format!("{e}\n  {}", s.log.join("\n  ")))
    });
}

/// How somebody goes on after a run onto vdb that failed: with the same
/// command, or with --erase, or bko-rescue's Try again.
#[derive(Clone, Copy, Debug)]
enum Way {
    Same,
    Erase,
    Rescue,
}

/// A restore of A onto vdb whose runs fail at any command, up to four times
/// one after another, goes on however somebody goes on, and is whole then.
fn failures(runs: &Runs) {
    let make = |c: &mut Chance| {
        let (json, other) = (c.once_in(2), c.once_in(2));
        let (from, n) = (from(c), 1 + c.below(4));
        let how = c.one(&[Way::Same, Way::Erase, Way::Rescue]);
        let fails = (0..n).map(|_| (c.below(70), c.one(&[Before, PartWay, Done])));
        ((from, json, other, how), fails.collect())
    };
    search(
        runs,
        make,
        |(from, json, other, how), fails: &[(usize, Far)]| {
            let s = Session::new(from);
            let json = JSON[usize::from(json)];
            if other && from.0.on_both() {
                onto(&s.d, "vdc", B, Fate::Whole, json)?;
            }
            let mut log = Vec::new();
            let run = |a: &[&str], fail: Option<(usize, Far)>, log: &mut Vec<String>| {
                let end = fail.map_or(End::Whole, |(at, far)| End::Fails(at, far));
                let (code, _, line) = s.go("vdb", A, &[a, &["--commit"], json].concat(), end);
                let at = |s: &str| line.contains(&format!("bko-holt load: {s}: "));
                let at = [at("partition"), at("close"), line.contains(": exit 4 ")];
                log.push(line);
                (code == Some(EXIT_OK), at)
            };
            let all = ["--erase", "/dev/vdb", "--through", "close"];
            let (mut done, mut failed) = run(&all, fails.first().copied(), &mut log);
            for i in 1..=fails.len() {
                if done {
                    break;
                }
                let fail = fails.get(i).copied();
                let [partition, close, refused] = failed;
                (done, failed) = match how {
                    // (All is there then, and may be closed in part.)
                    Way::Same | Way::Erase if close => run(&["--only", "close"], fail, &mut log),
                    // (Load doesn't know a disk without a serial for the one
                    // it was to wipe.)
                    Way::Same if !(partition && from.1[0].is_empty()) => {
                        run(&all[2..], fail, &mut log)
                    }
                    Way::Same => run(&all, fail, &mut log),
                    Way::Erase => run(&all, fail, &mut log),
                    Way::Rescue => {
                        let v = s.d.status("vdb", A);
                        let go_on =
                            v.at(&["resume", "go_on"]).and_then(Value::as_bool) == Some(true);
                        if v.get("all_done").and_then(Value::as_bool) == Some(true) {
                            break;
                        }
                        // (Refused, it is started again.)
                        let next = v.get_str("next").filter(|_| !refused);
                        let next = next.or(Some("partition").filter(|_| refused));
                        let stages: Vec<&str> = if go_on && !refused {
                            let all = v.arr_at(&["resume", "stages"]).iter();
                            all.filter_map(Value::as_str).collect()
                        } else {
                            let all = STAGES.iter().map(|s| s.name());
                            all.skip_while(|s| Some(*s) != next).collect()
                        };
                        // (At which of them the next one fails.)
                        let at = fail.map(|(at, far)| (at % stages.len().max(1), at / 7, far));
                        let anew = stages.first() == Some(&"partition");
                        let erase = &all[..usize::from(anew) * 2];
                        let mut each = stages.iter().enumerate();
                        let all = each.all(|(i, x)| {
                            let fail = at.filter(|at| at.0 == i).map(|(_, at, far)| (at, far));
                            run(&[erase, &["--only", x]].concat(), fail, &mut log).0
                        });
                        let refused = log.last().is_some_and(|l| l.contains(": exit 4 "));
                        (all && !stages.is_empty(), [false, false, refused])
                    }
                };
            }
            let whole = s.d.finished("vdb") && s.d.files("vdb") == "A";
            let whole = whole && s.d.s.exists(&status::boot_marker());
            right(whole && s.d.open.borrow().is_none(), || {
                let there = copies(&s.d.root("vdb"));
                format!("STUCK, {there} there\n  {}", log.join("\n  "))
            })
        },
    );
}

#[test]
fn nothing_is_lost_or_mixed_in_any_order() {
    anything(&Runs::Few(150));
}

#[test]
#[ignore = "needs BKO_HOLT_RANDOM=SECONDS[:SEED]"]
fn nothing_is_lost_or_mixed_in_any_order_for_long() {
    anything(&Runs::Many);
}

#[test]
fn a_restore_that_fails_anywhere_goes_on() {
    failures(&Runs::Few(60));
}

#[test]
#[ignore = "needs BKO_HOLT_RANDOM=SECONDS[:SEED]"]
fn a_restore_that_fails_anywhere_goes_on_for_long() {
    failures(&Runs::Many);
}
