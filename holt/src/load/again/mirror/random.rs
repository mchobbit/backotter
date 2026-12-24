//! Tests only: anything in any order on the `Mirror`, by load, which may fail
//! or be killed at any command, by bko-rescue and by hand, while one of its
//! disks drops out, is put back or replaced, or runs alone.  What is wrong is
//! told from what was done, not from what load says.

use super::super::random::{
    Chance, End, Led, Runs, begun, copies, end, follow, kill, says, search, unless_killed,
};
use super::super::table::{Far, LOADS, right};
use super::*;
use crate::load::status;

#[derive(Clone, Copy, Debug)]
enum Op {
    /// A run: of the backup, --only or --through and the stage, --erase
    /// naming these of the disks, --json.
    Load(&'static str, [&'static str; 2], [bool; 2], bool, End),
    /// One, and what load says to do where it refuses that, to go on or
    /// (true) to start again, to the end.
    Follow(&'static str, [&'static str; 2], bool, bool),
    /// bko-rescue's Go on, where status offers it.
    GoOn(&'static str),
    /// By hand: a table where a disk has none, the array made of two that
    /// hold nothing, or started on those of its halves that mdadm takes, the
    /// file system made, mounted, filled from the backup, and all let go.
    Table(usize),
    Create,
    Start([bool; 2]),
    Format,
    Mount,
    Copy(&'static str),
    LetGo,
    /// The disk drops out of the array while that runs, is put into it again
    /// and has what the other has, or (true) gives way to a blank one, else
    /// only its superblock is gone.
    Drops(usize),
    Added(usize),
    Blank(usize, bool),
    /// The array reads from this half, where it may choose.
    Reads(usize),
    Reboot,
}

const SNAPS: [&str; 2] = [A, B];

fn op(c: &mut Chance) -> Op {
    let (i, snap) = (c.below(2), c.one(&SNAPS));
    match c.below(49) {
        x @ 0..=19 => {
            let run = match x {
                0..=9 => ["--only", c.one(&LOADS)],
                _ => [
                    "--through",
                    c.one(&["assemble", "format", "mount", "close", "close"]),
                ],
            };
            let erase = [
                [false; 2],
                [false; 2],
                [false; 2],
                [true; 2],
                [i == 0, i == 1],
            ];
            Op::Load(snap, run, c.one(&erase), c.once_in(2), end(c))
        }
        20 | 21 => Op::GoOn(snap),
        22 | 23 => Op::Table(i),
        24 => Op::Create,
        25..=28 => Op::Start(c.one(&[[true; 2], [true; 2], [i == 0, i == 1]])),
        29 => Op::Format,
        30..=32 => Op::Mount,
        33 | 34 => Op::Copy(snap),
        35..=37 => Op::LetGo,
        38..=40 => Op::Drops(i),
        41 => Op::Added(i),
        42 | 43 => Op::Blank(i, c.once_in(2)),
        44 | 45 => Op::Reads(i),
        46 if c.once_in(3) => Op::Reboot,
        47 => {
            let run = [["--only", c.one(&LOADS)], ["--through", "close"]][c.below(2)];
            Op::Follow(snap, run, c.once_in(2), c.once_in(2))
        }
        _ => Op::LetGo,
    }
}

/// Whether what the halves say makes them one array.
fn one(is: &[Half; 2]) -> bool {
    let says = is[0].says.filter(|s| s.there == [true; 2]);
    says.is_some_and(|x| {
        is[1]
            .says
            .is_some_and(|y| x.events == y.events && y.there == [true; 2])
    })
}

struct Session {
    m: Mirror,
    /// What the halves held as load's last partition stage began: format may
    /// be due over it.
    older: Option<[Vec<u8>; 2]>,
    /// There were files as the machine started: whose, no mark says.
    before_boot: bool,
    /// The halves, an array's as they say, differed as it started (an
    /// assemble stage hadn't ended), or as somebody made or mounted that.
    differed: bool,
    /// What the halves without a superblock held: whoever took that has given
    /// them up, though the array be made of them again.
    given_up: [Option<Vec<u8>>; 2],
    /// In this session load made something here; its own copy has begun
    /// since; and somebody has copied by hand then.
    made: bool,
    copied: bool,
    by_hand: bool,
    /// The file system was made by hand since, which no mark says.
    emptied: bool,
    /// A boot stage has ended on the files that are there.
    booted: bool,
    /// Why the last run of load's failed.
    said: String,
    log: Vec<String>,
}

impl Session {
    /// With two blank disks, or (USED) ones that load has restored A onto
    /// before the machine started.
    fn new(used: bool) -> Self {
        let name = "again-mirror-random";
        let mut s = Self {
            m: if used {
                Mirror::restored(name)
            } else {
                Mirror::new(name)
            },
            older: None,
            before_boot: false,
            differed: false,
            given_up: [None, None],
            made: false,
            copied: false,
            by_hand: false,
            emptied: false,
            booted: false,
            said: String::new(),
            log: Vec::new(),
        };
        s.reboot();
        s.log.clear();
        s
    }

    fn halves(&self) -> [Half; 2] {
        self.m.halves.borrow().clone()
    }

    /// The half that the array runs on, or would be started from.
    fn best(&self) -> usize {
        let says = self.halves().map(|h| h.says.map(|s| s.events));
        let newest = usize::from(says[1] > says[0]);
        self.m.read_from().unwrap_or(newest)
    }

    /// Whose files the array has.
    fn there(&self) -> String {
        self.m.files()[self.best()].trim_end_matches('+').into()
    }

    /// `load` with A, ending so: its exit, or None where it is killed, why it
    /// failed, the commands it ran, and all that in a line.
    fn go(&self, snap: &str, a: &[&str], end: End) -> (Option<u8>, String, Vec<String>, String) {
        let m = &self.m;
        let stop = match end {
            End::Whole => None,
            End::Fails(at, far) | End::Killed(at, far) => Some((at, far)),
        };
        let ran = RefCell::new(Vec::new());
        let o = m.opts(snap, a);
        let run = || {
            run_with(&m.lay, &o, &m.s, &o.stages(), &|c, _, _| {
                let nth = ran.borrow().len();
                ran.borrow_mut().push(c.argv.join(" "));
                let far = stop.filter(|x| x.0 == nth).map(|x| x.1);
                let out = match far {
                    Some(Far::Before) => Ok(Vec::new()),
                    Some(Far::PartWay) if c.archiver && m.mounted.get() => {
                        m.copy(if snap == B { "B" } else { "A" }, false);
                        Ok(Vec::new())
                    }
                    _ => m.step(c),
                };
                match far {
                    Some(_) if matches!(end, End::Killed(..)) => kill(),
                    Some(_) => out.and(Err("it failed".into())),
                    None => out,
                }
            })
        };
        let out = unless_killed(run);
        let ran = ran.into_inner();
        let line = format!("{} {end:?}: {}", a.join(" "), says(&out, ran.len()));
        let line = format!("{line}, {:?}", m.files());
        let (code, why) = out.map(|x| (x.0, x.2)).unzip();
        (code, why.unwrap_or_default(), ran, line)
    }

    /// The same, and whether it did what it may not.
    fn load(
        &mut self,
        snap: &str,
        a: &[&str],
        erase: [bool; 2],
        end: End,
    ) -> Result<Option<u8>, String> {
        let mut all = Vec::new();
        for (named, dev) in erase.into_iter().zip(["/dev/vdb", "/dev/vdc"]) {
            all.extend(["--erase", dev].iter().filter(|_| named));
        }
        all.extend(a);
        let was = self.halves();
        let table = DISKS.map(|d| self.m.s.exists(&format!("/dev/{d}3")));
        let up = self.m.mounted.get();
        let (code, ran, line);
        let had = begun(&self.m.s);
        (code, self.said, ran, line) = self.go(snap, &all, end);
        let have = begun(&self.m.s);
        let [wiped, copying] = [0, 1].map(|i| have[i] > had[i]);
        let of = if snap == B { "B" } else { "A" };
        self.log.push(format!("{of}: {line}"));
        let now = self.halves();
        let may = [0, 1].map(|i| {
            let older = self.older.as_ref().is_some_and(|x| x[i] == was[i].data);
            let given_up = self.given_up[i].as_ref() == Some(&was[i].data);
            erase[i] || !table[i] || older || given_up || was[i].says.is_none()
        });
        for i in [0, 1] {
            let (was, now) = (copies(&was[i].data), copies(&now[i].data));
            right(may[i] || now.starts_with(&was), || {
                format!("LOST on {}: {was}", DISKS[i])
            })?;
        }
        let differ = |is: &[Half; 2]| is[0].data != is[1].data;
        // (One that nobody has copied into is made anew yet.)
        let may = [0, 1].map(|i| may[i] || copies(&was[i].data).is_empty());
        right(
            !(differ(&was) && !one(&was) && one(&now)) || may == [true; 2],
            || "TAKEN for one".to_string(),
        )?;
        let has = |what: &str| ran.iter().any(|w| w.contains(what));
        self.differed &= !wiped && !has("mdadm --create");
        let halves = has("mount -t ") && !up && self.m.on.get() == [true; 2];
        right(!(halves && differ(&now)) || self.differed, || {
            "HALVES that differ are mounted".to_string()
        })?;
        if wiped {
            self.older = Some(was.clone().map(|h| h.data));
            (self.made, self.copied, self.by_hand) = (true, false, false);
            (self.before_boot, self.emptied, self.booted) = (false, false, false);
        }
        // (Not one that failed.)
        if has("mkfs.btrfs") && now != was {
            (self.made, self.copied, self.by_hand) = (true, false, false);
            (self.emptied, self.booted) = (false, false);
        }
        self.made |= has("mdadm --create");
        let there = self.there();
        let known = !self.made || self.copied && self.by_hand || self.before_boot;
        if copied(&ran) {
            let len = |is: &[Half; 2]| [0, 1].map(|i| copies(&is[i].data).len());
            let wrote = len(&now) > len(&was);
            right(there == of || known || !wrote && code != Some(0), || {
                format!("MIXED: {there} after a copy of {of}")
            })?;
        }
        self.copied |= copying;
        // (Its mark goes as the stage begins.)
        let ended = has("grub-install") && self.m.s.exists(&status::boot_marker());
        self.booted = ended || self.booted && !copying;
        if code == Some(0) && a.starts_with(&["--through", "close", "--commit"]) {
            let whole = self.m.files()[self.best()] == format!("{of}+") && self.booted;
            // (In text a copy by hand counts as the one asked for.)
            right(whole || known || self.by_hand && !copied(&ran), || {
                format!("UNDONE: {there} there after a restore of {of}")
            })?;
        }
        Ok(code)
    }

    fn go_on(&mut self, snap: &str) -> Result<(), String> {
        let o = self.m.opts(snap, &["--only", "status", "--json"]);
        let v = crate::json::parse(&status::json_run(&self.m.lay, &o, &self.m.s).1).unwrap();
        let says = v.at(&["resume", "go_on"]).and_then(Value::as_bool);
        let stages = v.arr_at(&["resume", "stages"]).iter();
        let stages: Vec<_> = stages.filter_map(Value::as_str).collect();
        self.log.push(format!("it goes on: {says:?} {stages:?}"));
        if says != Some(true) {
            return Ok(());
        }
        for s in &stages {
            let run = ["--only", s, "--commit", "--json"];
            if self.load(snap, &run, [false; 2], End::Whole)? != Some(0) {
                return Ok(());
            }
        }
        let emptied = self.emptied && !stages.contains(&"restore");
        // (Or a half was blanked since.)
        let gone = self.given_up.iter().any(Option::is_some);
        let known = !self.made || self.by_hand || emptied || gone;
        let whole = self.m.files()[self.best()].ends_with('+') && self.booted;
        right(whole || known, || "UNDONE once it went on".to_string())
    }

    fn follow(
        &mut self,
        snap: &'static str,
        run: [&'static str; 2],
        json: bool,
        anew: bool,
    ) -> Result<(), String> {
        let json = &["--json"][..usize::from(json)];
        let led = follow(self, snap, run, json, anew)?;
        let whole = self.m.files()[self.best()].ends_with('+');
        let whole = whole && (self.booted || !self.made);
        right(whole || !led, || {
            "UNDONE once somebody did what load said".to_string()
        })
    }

    fn reboot(&mut self) {
        self.let_go();
        let _ = std::fs::remove_dir_all(self.m.t.p(crate::load::RUN_DIR));
        self.before_boot = !self.there().is_empty();
        let is = self.halves();
        self.differed = one(&is) && is[0].data != is[1].data;
        self.given_up = [None, None];
        self.older = None;
        (self.made, self.copied, self.by_hand) = (false, false, false);
        (self.emptied, self.booted) = (false, false);
    }

    fn let_go(&self) {
        if self.m.mounted.get() {
            self.m.hand("umount /mnt/bko-target");
        }
        if self.m.on.get() != [false; 2] {
            self.m.hand("mdadm --stop /dev/md/0");
        }
    }

    fn op(&mut self, op: Op) -> Result<(), String> {
        let m = &self.m;
        let (on, mounted) = (m.on.get(), m.mounted.get());
        let runs = on != [false; 2];
        let there = DISKS.map(|d| m.s.exists(&format!("/dev/{d}3")));
        let holds = self.halves().map(|h| h.says.is_some());
        match op {
            Op::Load(snap, run, erase, json, end) => {
                let json = &["--json"][..usize::from(json)];
                let a = [&run[..], &["--commit"], json].concat();
                self.load(snap, &a, erase, end)?;
                return Ok(());
            }
            Op::Follow(snap, run, json, anew) => return self.follow(snap, run, json, anew),
            Op::GoOn(snap) => return self.go_on(snap),
            Op::Table(i) if !there[i] => m.table(i, true),
            Op::Create if !runs && there == [true; 2] && holds == [false; 2] => {
                m.hand("mdadm --create --assume-clean /dev/md/0 /dev/vdb3 /dev/vdc3");
                let is = self.halves();
                self.differed = is[0].data != is[1].data;
            }
            Op::Start(of) if !runs => {
                let of = [0, 1].map(|i| of[i] && there[i] && holds[i]);
                if of == [false; 2] {
                    return Ok(());
                }
                m.assemble(of)?;
            }
            Op::Format if runs && !mounted => {
                m.hand("mkfs.btrfs /dev/md/0");
                (self.emptied, self.booted) = (true, false);
            }
            Op::Mount if runs && !mounted && !self.halves()[self.best()].data.is_empty() => {
                // (What format was due over is taken for a copy by hand.)
                let is = self.halves().map(|h| h.data);
                self.by_hand |= self.older.as_ref() == Some(&is);
                self.differed |= on == [true; 2] && is[0] != is[1];
                m.hand("mount /dev/md/0 /mnt/bko-target");
            }
            Op::Copy(snap) if mounted => {
                m.copy(if snap == B { "B" } else { "A" }, true);
                (self.by_hand, self.booted) = (true, false);
            }
            Op::LetGo if runs => self.let_go(),
            Op::Drops(i) if on == [true; 2] => m.drops(i),
            Op::Added(i) if runs && !on[i] && there[i] => {
                let has = m.halves.borrow()[1 - i].data.clone();
                m.halves.borrow_mut()[i].data = has;
                m.run_on([true; 2]);
                m.tell(false);
                m.show();
            }
            Op::Blank(i, all) if !on[i] => {
                self.given_up[i] = Some(self.halves()[i].data.clone());
                m.is_blank(i, all);
                if all {
                    m.table(i, false);
                    let serial = format!("NEW-{}\n", self.log.len());
                    m.t.file(&format!("/sys/block/{}/serial", DISKS[i]), serial);
                }
                m.show();
            }
            Op::Reads(i) if !mounted => {
                m.reads.set(i);
                m.show();
            }
            Op::Reboot => self.reboot(),
            _ => return Ok(()),
        }
        let is = &self.m;
        self.log
            .push(format!("{op:?}: on {:?}, {:?}", is.on.get(), is.files()));
        Ok(())
    }
}

impl Led for Session {
    fn run(&mut self, snap: &str, a: &[&str], erase: &str) -> Result<(Option<u8>, String), String> {
        let erase = DISKS.map(|d| erase.contains(&format!("--erase /dev/{d}")));
        let code = self.load(snap, a, erase, End::Whole)?;
        Ok((code, self.said.clone()))
    }

    fn let_go(&mut self) {
        Session::let_go(self);
    }

    /// (Nothing can be made on a disk without its partitions, nor on one half
    /// while the array runs on the other alone.)
    fn unsure(&self) -> bool {
        let there = |d: &&str| self.m.s.exists(&format!("/dev/{d}3"));
        let on = self.m.on.get();
        !DISKS.iter().all(there) || on[0] != on[1]
    }
}

fn anything(runs: &Runs) {
    let make = |c: &mut Chance| {
        let (used, n) = (c.once_in(3), 4 + c.below(12));
        (used, (0..n).map(|_| op(c)).collect())
    };
    search(runs, make, |used, ops: &[Op]| {
        let mut s = Session::new(used);
        let mut ops = ops.iter();
        let end = ops.try_for_each(|x| s.op(*x));
        end.map_err(|e| format!("{e}\n  {}", s.log.join("\n  ")))
    });
}

/// A restore of A onto both whose runs fail at any command, up to four times
/// one after another, goes on with the same command, or (ERASE) with one that
/// has --erase, and is whole then.
fn failures(runs: &Runs) {
    let make = |c: &mut Chance| {
        let from = (c.once_in(2), c.once_in(2), c.once_in(2));
        let fails = (0..=c.below(4)).map(|_| (c.below(40), c.one(&[Far::Before, Far::Done])));
        (from, fails.collect())
    };
    search(runs, make, |(used, json, erase), fails: &[(usize, Far)]| {
        let s = Session::new(used);
        let all = [
            "--erase",
            "/dev/vdb",
            "--erase",
            "/dev/vdc",
            "--through",
            "close",
            "--commit",
            "--json",
        ];
        let all = &all[..7 + usize::from(json)];
        let mut log = Vec::new();
        let mut close = false;
        for i in 0..=fails.len() {
            let end = fails.get(i).map_or(End::Whole, |x| End::Fails(x.0, x.1));
            let only = [&["--only", "close"], &all[6..]].concat();
            let a = match i {
                // (All is there then.)
                _ if close => &only[..],
                1.. if !erase => &all[4..],
                _ => all,
            };
            let (code, _, _, line) = s.go(A, a, end);
            close = line.contains("bko-holt load: close: ");
            log.push(line);
            if code == Some(EXIT_OK) {
                break;
            }
        }
        let whole = s.m.files() == ["A+", "A+"] && s.m.s.exists(&status::boot_marker());
        right(whole && !s.m.on.get()[0], || {
            format!("STUCK\n  {}", log.join("\n  "))
        })
    });
}

#[test]
fn nothing_is_lost_or_mixed_on_a_mirror() {
    anything(&Runs::Few(150));
}

#[test]
#[ignore = "needs BKO_HOLT_RANDOM=SECONDS[:SEED]"]
fn nothing_is_lost_or_mixed_on_a_mirror_for_long() {
    anything(&Runs::Many);
}

#[test]
fn a_restore_onto_a_mirror_that_fails_anywhere_goes_on() {
    failures(&Runs::Few(60));
}

#[test]
#[ignore = "needs BKO_HOLT_RANDOM=SECONDS[:SEED]"]
fn a_restore_onto_a_mirror_that_fails_anywhere_goes_on_for_long() {
    failures(&Runs::Many);
}
