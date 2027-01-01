//! The late snapshots' steps on a real btrfs (as root: `cargo test -- --ignored
//! loop_tests`, with btrfs-progs).

use super::*;
use crate::load::snapshots::{self, Host, Real};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;

const UUID: &str = "5c5c5c5c-0000-4000-8000-000000000007";

fn sh(dir: &Path, script: &str) -> String {
    let mut c = Command::new("sh");
    let o = c.args(["-ec", script]).current_dir(dir).output().unwrap();
    let said = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
    assert!(o.status.success(), "{script}: {said}");
    said
}

/// The btrfs in the file `img`, mounted; it is a `Host` whose archiver copies from
/// the directory `backup` beside it.
struct Disk {
    dir: PathBuf,
    img: String,
    /// How many more things its programs may do: then the machine has stopped.
    left: Cell<usize>,
    /// The archiver breaks off half-way.
    is_bad: Cell<bool>,
    /// The disk as it is before each thing they do, as a power cut would leave it.
    cuts: RefCell<Option<Vec<String>>>,
    said: RefCell<String>,
}

impl Disk {
    /// The btrfs IMG in DIR.
    fn mounted(dir: &Path, img: &str) -> Self {
        let mount = format!("mkdir -p {UUID}; mount -o loop,noatime {img} {UUID}");
        sh(dir, &mount);
        Self {
            dir: dir.into(),
            img: img.into(),
            left: Cell::new(usize::MAX),
            is_bad: Cell::new(false),
            cuts: RefCell::default(),
            said: RefCell::default(),
        }
    }

    /// A new one, with @live, and the backup of the snapshots.
    fn new(dir: &Path) -> Self {
        sh(
            dir,
            &format!(
                "truncate -s 256M img; mkfs.btrfs -q -U {UUID} img
                 mkdir -p run backup/sub; cd backup
                 echo one >one; chmod 600 one; ln one sub/two; ln -s one link
                 head -c 3000000 /dev/urandom >big; touch -d @1000000000 big; chmod 1777 sub"
            ),
        );
        let d = Self::mounted(dir, "img");
        sh(
            &d.top(),
            "btrfs -q subvolume create @live; cp -a ../backup/. @live; echo new >@live/one
             echo x >@live/more; mkdir @s; sync",
        );
        d
    }

    fn top(&self) -> PathBuf {
        self.dir.join(UUID)
    }

    /// One more thing is done, if it hasn't stopped.
    fn go(&self) -> io::Result<()> {
        if let Some(cuts) = &mut *self.cuts.borrow_mut() {
            let to = format!("cut-{}", cuts.len());
            sh(&self.dir, &format!("cp --sparse=always {} {to}", self.img));
            cuts.push(to);
        }
        let left = self.left.get();
        self.left.set(left.saturating_sub(1));
        if left == 0 {
            return Err(io::Error::other("stopped"));
        }
        Ok(())
    }

    /// The step VERB with ARGS: its exit status.
    fn run(&self, verb: &str, args: &[&str]) -> u8 {
        let top = self.top();
        let all = [&[verb, top.to_str().unwrap()], args].concat();
        let all: Vec<String> = all.iter().map(ToString::to_string).collect();
        snapshots::run(&all, self)
    }

    fn list(&self) -> State {
        State::read(&self.top()).unwrap().unwrap()
    }

    /// Whether what is at P in the top level is the backup's, to the last mode and time.
    fn is_exact(&self, p: &str) -> bool {
        let what = "find . -printf '%P %y %m %s %l %n %T@\\n' | sed '/^ d/d; / d /s/ [0-9]* *[0-9]* [0-9.]*$//' | sort; find . -type f | sort | xargs md5sum";
        sh(&self.top().join(p), what) == sh(&self.dir.join("backup"), what)
    }

    fn uuid(&self, p: &str) -> String {
        let said = sh(&self.top(), &format!("btrfs subvolume show {p}"));
        let its = said.lines().find_map(|l| l.trim().strip_prefix("UUID:"));
        its.unwrap().trim().to_string()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = Command::new("umount").arg(self.top()).status();
    }
}

impl Host for Disk {
    /// The archiver: `restore --exact FROM TO`.
    fn run(&self, argv: &[&str]) -> Result<u8, String> {
        self.go().map_err(|e| e.to_string())?;
        assert_eq!(argv[0], "archiver");
        let to = argv[argv.len() - 1];
        sh(&self.dir, &format!("find {to} -mindepth 1 -delete"));
        if self.is_bad.get() {
            sh(&self.dir, &format!("echo half >{to}/one"));
            return Ok(1);
        }
        sh(&self.dir, &format!("cp -a backup/. {to}"));
        Ok(0)
    }

    fn run_watched(&self, argv: &[&str], _: snapshots::IsLow<'_>) -> Result<Option<u8>, String> {
        Host::run(self, argv).map(Some)
    }

    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String> {
        if argv[0] == "archiver" {
            return Ok((true, String::new()));
        }
        // (To look changes nothing.)
        if !argv.contains(&"show") && !argv.contains(&"rootid") {
            self.go().map_err(|e| e.to_string())?;
        }
        Real.ask(argv)
    }

    fn is_sub(&self, p: &Path) -> bool {
        Real.is_sub(p)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.go()?;
        Real.rename(from, to)
    }

    fn fs_uuids(&self, p: &Path) -> io::Result<[String; 2]> {
        Real.fs_uuids(p)
    }

    fn sync(&self, p: &Path) -> io::Result<()> {
        self.go()?;
        Real.sync(p)
    }

    fn run_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    fn state(&self) -> Option<String> {
        None
    }

    fn backup(&self) -> Option<String> {
        Some("abcd1234".into())
    }

    fn say(&self, text: &str) {
        *self.said.borrow_mut() += &format!("{text}\n");
    }

    fn warn(&self, text: &str) {
        self.say(text);
    }
}

/// A late snapshot: its path, its ID on the source, and whether it is filled in its place.
struct Slot(String, String, bool);

impl Slot {
    fn new(n: usize, in_place: bool) -> Self {
        Self(format!("@s/{n}/snapshot"), (1000 + n).to_string(), in_place)
    }

    /// All its steps, up to the first that fails.
    fn make(&self, d: &Disk) -> u8 {
        let Self(path, id, in_place) = self;
        let its = [path, id, "--late"];
        let from = ["--from", "abcd1234:/x", "--run", "archiver"];
        if *in_place {
            return d.run("fill", &[&its[..], &["--in-place"], &from].concat());
        }
        let make = [&its[..], &["--new-id", "1", "--base", "@live"]].concat();
        let steps = [
            ("make", make),
            ("fill", [&its[..], &from].concat()),
            ("place", its.to_vec()),
        ];
        let mut codes = steps.iter().map(|(verb, args)| d.run(verb, args));
        codes.find(|c| *c != 0).unwrap_or(0)
    }

    fn aside(&self, d: &Disk) -> u8 {
        let its = [&self.0, &self.1, "--late", "--new-id", "1"];
        let stays = Some("--stays").filter(|_| !self.2);
        d.run("aside", &its.into_iter().chain(stays).collect::<Vec<_>>())
    }
}

/// What is in a late one's place when the restore begins.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Start {
    Nothing,
    Empty,
    /// An earlier restore's, read-only.
    Old,
    /// It is filled there, empty at first.
    InPlace,
    /// Nothing; its first try fails, and is put aside.
    Fails,
}

const STARTS: [Start; 5] = [
    Start::Nothing,
    Start::Empty,
    Start::Old,
    Start::InPlace,
    Start::Fails,
];

fn begin(d: &Disk, n: usize, start: Start) -> Slot {
    let s = Slot::new(n, start == Start::InPlace);
    let how = match start {
        Start::Nothing | Start::Fails => "mkdir -p",
        _ => "btrfs -q subvolume create",
    };
    sh(&d.top(), &format!("mkdir -p @s/{n}; {how} {}", s.0));
    if start == Start::Old {
        let old = "echo old >one; echo x >gone; btrfs property set -ts . ro true";
        sh(&d.top().join(&s.0), old);
    }
    assert_eq!(d.run("list-begin", &["latest", &s.0]), 0);
    sh(&d.top(), &format!("touch -d @{OLD} @s/{n}; sync"));
    s
}

/// The times of what holds the snapshots, which the main restore gave it.
const OLD: &str = "1000000000";

/// The directory that holds S has its time, also where the power failed.
fn keeps_time(d: &Disk, s: &Slot, when: &str) {
    let holder = Path::new(&s.0).parent().unwrap().display();
    let its = sh(&d.top(), &format!("stat -c %Y {holder}"));
    assert_eq!(its.trim(), OLD, "{when}");
}

/// The try that is broken off.
fn first_try(d: &Disk, s: &Slot, start: Start) -> bool {
    d.is_bad.set(start == Start::Fails);
    let code = s.make(d);
    let done = if start == Start::Fails {
        code == 1 && s.aside(d) == 0
    } else {
        code == 0
    };
    d.is_bad.set(false);
    done
}

/// What must hold wherever it stopped: nothing is on the list that isn't exact, and what
/// is in its place is nothing, what was there, or exact.
fn is_sound(d: &Disk, s: &Slot, start: Start) {
    let whole = d.list().whole;
    let temp = format!(".bko-holt-unfinished-{}", s.1);
    for (uuid, path) in &whole {
        let at = [&s.0, &temp]
            .into_iter()
            .find(|p| Real.is_sub(&d.top().join(p)) && d.uuid(p) == *uuid);
        assert!(
            at.is_some_and(|p| d.is_exact(p)) && *path == s.0,
            "{start:?}"
        );
    }
    let has_files = fs::read_dir(d.top().join(&s.0)).is_ok_and(|mut x| x.next().is_some());
    if has_files && matches!(start, Start::Nothing | Start::Empty | Start::Fails) {
        assert!(d.is_exact(&s.0) && !whole.is_empty(), "{start:?}");
    }
}

/// After the next try it is there, exact, and nothing else is.
fn goes_on(d: &Disk, s: &Slot, when: &str) {
    assert_eq!(s.make(d), 0, "{when}: {}", d.said.take());
    assert!(d.is_exact(&s.0), "{when}");
    assert_eq!(d.list().whole.get(&d.uuid(&s.0)), Some(&s.0), "{when}");
    let names = sh(&d.top(), "ls -A");
    assert_eq!(names, ".bko-holt-state\n@live\n@s\n", "{when}");
}

/// Load stops between any two of its steps' commands, for each thing that may be in the
/// snapshot's place: the next run makes it exact.
#[test]
#[ignore = "root only: a loop device, btrfs"]
fn a_stop_between_any_two_steps() {
    let t = TempDir::new("late-stops");
    let d = Disk::new(&fs::canonicalize(t.path()).unwrap());
    let mut n = 0;
    for start in STARTS {
        for left in 0.. {
            n += 1;
            let s = begin(&d, n, start);
            d.left.set(left);
            // (A failure that was asked for looks like one that a stop made.)
            let is_done = first_try(&d, &s, start) && d.left.get() > 0;
            d.left.set(usize::MAX);
            is_sound(&d, &s, start);
            goes_on(&d, &s, &format!("{start:?}, {left}"));
            if is_done {
                println!("{start:?}: {left} stops");
                assert!(left > 2);
                break;
            }
            assert!(left < 60, "{start:?}: {}", d.said.take());
        }
    }
}

/// The power fails before any of its commands: what the disk has then is sound too.
#[test]
#[ignore = "root only: a loop device, btrfs"]
fn a_power_cut_at_any_step() {
    for start in STARTS {
        let t = TempDir::new("late-cuts");
        let dir = fs::canonicalize(t.path()).unwrap();
        let d = Disk::new(&dir);
        let s = begin(&d, 1, start);
        d.cuts.replace(Some(Vec::new()));
        assert!(first_try(&d, &s, start), "{}", d.said.take());
        let _ = d.go();
        let cuts = d.cuts.take().unwrap();
        // (One with its UUID at a time.)
        drop(d);
        println!("{start:?}: {} cuts", cuts.len());
        for cut in cuts {
            let d = Disk::mounted(&dir, &cut);
            let when = format!("{start:?}, {cut}");
            is_sound(&d, &s, start);
            keeps_time(&d, &s, &when);
            goes_on(&d, &s, &when);
            keeps_time(&d, &s, &when);
        }
    }
}

/// A restore over a finished system makes all exact again.  In the run after it one that
/// was deleted since stays away, and a subvolume that isn't load's stays as it is.
#[test]
#[ignore = "root only: a loop device, btrfs"]
fn what_was_there_and_what_came_since() {
    let t = TempDir::new("late-again");
    let d = Disk::new(&fs::canonicalize(t.path()).unwrap());
    let all: Vec<Slot> = (1..=4).map(|n| Slot::new(n, n == 4)).collect();
    let paths: Vec<&str> = all.iter().map(|s| &*s.0).collect();
    let begin = || {
        let args = [&["latest"], &paths[..]].concat();
        assert_eq!(d.run("list-begin", &args), 0);
    };
    let top = d.top();
    sh(
        &top,
        "mkdir @s/1 @s/2 @s/3 @s/4; btrfs -q subvolume create @s/4/snapshot",
    );
    begin();
    for s in &all {
        assert_eq!(s.make(&d), 0, "{}", d.said.take());
        sh(&top, &format!("btrfs property set -ts {} ro true", s.0));
    }
    fs::write(d.run_dir().join("boot.done"), "").unwrap();
    fs::write(d.run_dir().join(DONE), "").unwrap();
    assert_eq!((d.run("list-booted", &[]), d.run("list-end", &[])), (0, 0));
    assert_eq!(sh(&top, "ls -A"), "@live\n@s\n");
    // Used since.
    let used = "for n in 1 2 3 4; do btrfs property set -ts @s/$n/snapshot ro false; echo x >@s/$n/snapshot/one; done; btrfs property set -ts @s/1/snapshot ro true";
    sh(&top, used);
    begin();
    for s in &all {
        assert_eq!(s.make(&d), 0, "{}", d.said.take());
        assert!(d.is_exact(&s.0));
    }
    // Two of them are deleted, and one of those has another in its place; and the
    // third is one that load didn't get to.
    let mut list = d.list();
    list.whole.retain(|_, p| *p != all[2].0);
    list.write(&top).unwrap();
    sh(
        &top,
        "for n in 1 2 3; do btrfs -q subvolume delete @s/$n/snapshot; done; for n in 2 3; do btrfs -q subvolume create @s/$n/snapshot; done; echo mine >@s/3/snapshot/mine",
    );
    let [second, third] = [d.uuid(&all[1].0), d.uuid(&all[2].0)];
    let codes: Vec<u8> = all.iter().map(|s| s.make(&d)).collect();
    assert_eq!(codes, [0, 0, 1, 0], "{}", d.said.take());
    assert_eq!(all[2].aside(&d), 0);
    assert!(!top.join(&all[0].0).exists());
    assert_eq!([d.uuid(&all[1].0), d.uuid(&all[2].0)], [second, third]);
    assert_eq!(
        sh(&top, "ls -A @s/2/snapshot @s/3/snapshot"),
        "@s/2/snapshot:\n\n@s/3/snapshot:\nmine\n"
    );
    // An empty one that isn't load's: not touched either.
    sh(&top, "rm @s/3/snapshot/mine");
    assert_eq!((all[2].make(&d), all[2].aside(&d)), (1, 0));
    assert_eq!(
        sh(&top, "btrfs property get -ts @s/3/snapshot ro"),
        "ro=false\n"
    );
}
