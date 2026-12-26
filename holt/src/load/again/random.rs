//! Tests only: what people may do in a session, by chance, one thing after
//! another, each such sequence on fake disks of its own; and of what goes
//! wrong the shortest sequence that still does.

use super::table::Far::{self, Before, Done, PartWay};
use super::table::right;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS, Stage};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Numbers by chance, the same ones for the same seed (xorshift64*).
pub(super) struct Chance(u64);

impl Chance {
    fn new(seed: u64, nth: u64) -> Self {
        let mix = (seed << 32 | nth).wrapping_add(1);
        let mut c = Self(mix.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..5).for_each(|_| _ = c.below(2));
        c
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as usize % n
    }

    /// Once in N.
    pub fn once_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// How a run of load's ends: by itself, or at that command.
#[derive(Clone, Copy, Debug)]
pub(super) enum End {
    Whole,
    Fails(usize, Far),
    Killed(usize, Far),
}

pub(super) fn end(c: &mut Chance) -> End {
    let (at, far) = (c.below(40), c.one(&[Before, PartWay, Done]));
    match c.below(10) {
        0..=5 => End::Whole,
        6 | 7 => End::Fails(at, far),
        _ => End::Killed(at, far),
    }
}

const KILLED: &str = "killed";

/// The run of load's ends here (it says nothing, as a panic would).
pub(super) fn kill() -> ! {
    resume_unwind(Box::new(KILLED))
}

/// What RUN gives, but where it was killed.
pub(super) fn unless_killed<T>(run: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(x) => Some(x),
        Err(e) if e.downcast_ref::<&str>() == Some(&KILLED) => None,
        Err(e) => resume_unwind(e),
    }
}

/// How a run of load's went that ran so many commands, for the log: its exit
/// and why it failed.
pub(super) fn says(run: &Option<(u8, String, String)>, n: usize) -> String {
    match run {
        Some((code, _, err)) => {
            let why = err.lines().next().unwrap_or_default();
            format!("exit {code} after {n}: {why:.300}")
        }
        None => format!("after {n}"),
    }
}

/// What load says to do where it refuses a run.
enum Advice {
    /// These stages, without --erase.
    Stages(Vec<Stage>),
    /// partition with --erase, and those after it.
    Erase,
    /// --only close, or the commands that close another disk's, and the same
    /// run then.
    Close,
    LetGo,
    /// Another disk's tree is let go of, and this one's mounted.
    Mount,
    /// The same run with the snapshot that is there.
    Snapshot(&'static str),
    Nothing,
}

/// The advice in TEXT, to go on or (ANEW) to start again.
fn advice(text: &str, anew: bool) -> Advice {
    if text.contains("; close it (") || text.contains("then run open again") {
        return Advice::LetGo;
    }
    if text.contains("Unmount it (or close that restore), then run the mount stage") {
        return Advice::Mount;
    }
    if text.contains("`--only close` first") {
        return Advice::Close;
    }
    if anew && text.contains("--erase /dev/") {
        return Advice::Erase;
    }
    let named = |from: &str| {
        let (_, x) = text.split_once(from)?;
        let x = x.split(';').next()?.split("--only ").skip(1);
        let name = |x: &str| {
            x.split(|c: char| !c.is_ascii_lowercase())
                .next()
                .map(Stage::parse)
        };
        x.map(|x| name(x)?).collect::<Option<Vec<Stage>>>()
    };
    let ways = [
        "to go on with it, run ",
        "to go on, run ",
        "nothing was mounted; run ",
    ];
    if let Some(mut stages) = ways.into_iter().find_map(named) {
        let last = stages.last().copied();
        if last == Some(Stage::Partition) {
            return Advice::Erase;
        }
        stages.extend(Stage::WRITING.into_iter().filter(|s| Some(*s) > last));
        return Advice::Stages(stages);
    }
    let there = |id: &&str| text.contains(&format!("give --snapshot {}", &id[..8]));
    if let Some(id) = [super::A, super::B].into_iter().find(there) {
        return Advice::Snapshot(id);
    }
    match named("copied by hand, go on with ") {
        Some(stages) => Advice::Stages(stages),
        None if text.contains("--erase /dev/") => Advice::Erase,
        None => Advice::Nothing,
    }
}

/// A session in which somebody does what load says.
pub(super) trait Led {
    /// A run of the backup SNAP with A, and --erase for each of its disks
    /// that ERASE names: its exit, and why it failed.
    fn run(&mut self, snap: &str, a: &[&str], erase: &str) -> Result<(Option<u8>, String), String>;
    fn let_go(&mut self);
    /// Whether what load knows of its disks may be another's, or what it says
    /// can't be done.
    fn unsure(&self) -> bool {
        false
    }
}

/// RUN, and what load says to do where it refuses that, to go on or (ANEW) to
/// start again, to the end.  Whether it was led to one.
pub(super) fn follow(
    s: &mut impl Led,
    mut snap: &'static str,
    run: [&'static str; 2],
    json: &[&str],
    anew: bool,
) -> Result<bool, String> {
    let (mut todo, mut said) = (vec![(run, String::new())], Vec::new());
    let mut led = false;
    while let Some((run, erase)) = todo.first().cloned() {
        let a = [&run[..], &["--commit"], json].concat();
        let (code, why) = s.run(snap, &a, &erase)?;
        if code == Some(EXIT_OK) {
            todo.remove(0);
            continue;
        }
        // (All is let go of, but --erase, or a disk that is blank now, has
        // the row of close not done.)
        if run[1] == "close" && why.contains("close ran, but the disks don't show it done") {
            todo.remove(0);
            continue;
        }
        if code != Some(EXIT_PLAN_PROBLEMS) && !led {
            return Ok(false);
        }
        // (An older group has come back with its array: the same run again.)
        let again = why.contains(" without -ff\n");
        let told = again || why.contains("then run open again") || code == Some(EXIT_PLAN_PROBLEMS);
        let on = told && !said.contains(&why);
        if !on && s.unsure() {
            return Ok(false);
        }
        right(on, || {
            format!("WAY on of load's that fails: {said:?}, then {why}")
        })?;
        let only = |s: Stage| (["--only", s.name()], String::new());
        match advice(&why, anew) {
            _ if again => {}
            Advice::Stages(all) => {
                led = true;
                todo = all.into_iter().map(only).collect();
            }
            Advice::Erase => {
                led = true;
                todo = vec![
                    (["--only", "partition"], erase + &why),
                    (["--through", "close"], String::new()),
                ];
            }
            Advice::Close => todo.insert(0, (["--only", "close"], erase)),
            Advice::LetGo => s.let_go(),
            Advice::Mount => {
                s.let_go();
                todo.insert(0, only(Stage::Mount));
            }
            Advice::Snapshot(id) => snap = id,
            Advice::Nothing => return Ok(false),
        }
        said.push(why);
    }
    Ok(led)
}

/// How often load's partition stage has begun, which may wipe all then, and
/// its restore stage, from which on the files are its own, as far as load can
/// tell.
pub(super) fn begun(s: &crate::sys::Sys) -> [usize; 2] {
    let log = s.read("/run/bko-holt/log/load.log").unwrap_or_default();
    let began = |stage| log.lines().filter(|l| *l == stage).count();
    ["==== stage partition", "==== stage restore"].map(began)
}

/// Whose files were copied into a file system, one after another.
pub(super) fn copies(is: &[u8]) -> String {
    let mark = b"[files of ";
    let at = is.windows(mark.len() + 1).filter(|w| w.starts_with(mark));
    at.map(|w| char::from(w[mark.len()])).collect()
}

/// How many sequences are played.
pub(super) enum Runs {
    Few(u64),
    /// As many as the seconds are enough for that `BKO_HOLT_RANDOM` has,
    /// SECONDS or SECONDS:SEED.
    Many,
}

/// Plays sequences that MAKE makes, each with what it begins from, and fails
/// with those that PLAY says something is wrong with: one of each kind (the
/// first word), and what was done until then.
pub(super) fn search<S: Copy + Debug, O: Clone + Debug>(
    runs: &Runs,
    make: impl Fn(&mut Chance) -> (S, Vec<O>) + Sync,
    play: impl Fn(S, &[O]) -> Result<(), String> + Sync,
) {
    let (n, secs, seed) = match runs {
        Runs::Few(n) => (*n, u64::MAX, 1),
        Runs::Many => {
            let is = std::env::var("BKO_HOLT_RANDOM").expect("BKO_HOLT_RANDOM=SECONDS[:SEED]");
            let (secs, seed) = is.split_once(':').unwrap_or((&is, "1"));
            (u64::MAX, secs.parse().unwrap(), seed.parse().unwrap())
        }
    };
    let kind = |e: &str| e.split_whitespace().next().unwrap_or_default().to_string();
    let (began, next) = (Instant::now(), AtomicU64::new(0));
    let wrong = Mutex::new(BTreeMap::new());
    let work = || {
        while began.elapsed().as_secs() < secs {
            let nth = next.fetch_add(1, Ordering::Relaxed);
            if nth >= n {
                break;
            }
            let (from, mut ops) = make(&mut Chance::new(seed, nth));
            let Err(mut e) = play(from, &ops) else {
                continue;
            };
            let mut i = 0;
            while i < ops.len() {
                let mut less = ops.clone();
                less.remove(i);
                match play(from, &less) {
                    Err(x) if kind(&x) == kind(&e) => (ops, e) = (less, x),
                    _ => i += 1,
                }
            }
            let mut wrong = wrong.lock().unwrap();
            let (often, len, _) = wrong
                .entry(kind(&e))
                .or_insert((0, usize::MAX, String::new()));
            *often += 1;
            if ops.len() < *len {
                let (often, len) = (*often, ops.len());
                let text = format!("{seed}:{nth} {from:?}\n{e}");
                wrong.insert(kind(&e), (often, len, text));
            }
        }
    };
    std::thread::scope(|s| (0..4).for_each(|_| _ = s.spawn(&work)));
    let played = next.into_inner().min(n);
    println!("{played} sequences");
    let wrong = wrong.into_inner().unwrap();
    let all = wrong
        .values()
        .map(|(n, _, text)| format!("{n} times: {text}"));
    let all: Vec<_> = all.collect();
    assert!(all.is_empty(), "of {played}:\n{}", all.join("\n\n"));
}
