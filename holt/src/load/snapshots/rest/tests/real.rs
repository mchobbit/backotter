//! The step with the real archiver, on a real btrfs, as root, with btrfs-progs, acl and
//! attr: `BKO_HOLT_ARCHIVER=/path/to/rustic-bko TESTS --ignored rest::tests::real`.

use super::*;
use crate::load::shared::mounted_tests::Disks;
use crate::testutil::Loop;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

/// What is made as a snapshot: the backup has it, and the step leaves it out.
const LATE: [&str; 5] = [SNAP, "@two ", "@[x]*", "@n\nl", "@t\t"];
/// What the system mounts: the backup has it elsewhere.
const LIVE: [&str; 2] = ["@/home", "@live"];
const SUBS: [&str; 6] = ["@", "@data", "@n", "@ro", "@two", "@xx"];
const INFO: &str = "timeshift-btrfs/snapshots/d/info.json";

/// The source's top level, as the backup has it.
const SOURCE: &str = r#"
for s in @ @data @n @ro @two @xx '@two ' '@[x]*' "$(printf '@n\nl')" "$(printf '@t\t')"; do
    btrfs -q subvolume create "$s"; echo "$s" >"$s/name"; done
mkdir -p timeshift-btrfs/snapshots/d; echo d >timeshift-btrfs/snapshots/d/info.json
btrfs -q subvolume create timeshift-btrfs/snapshots/d/@; echo d >timeshift-btrfs/snapshots/d/@/name
mkdir @/etc; echo conf >@/etc/conf; chown 3:4 @/etc; chmod 750 @/etc; ln -s usr/bin @/bin
echo one >@/one; ln @/one @/two; mkfifo @/fifo; setfattr -n user.a -v b @/one
head -c 3000000 /dev/urandom >@data/f; mkdir -m 1777 @data/tmp; echo user >@data/tmp/u; chown 1000:1000 @data/tmp/u
echo note >note; chown 7:8 note; chmod 640 note; setfacl -m u:12:r note; setfattr -n user.a -v b note
mkdir dir; echo x >dir/x; chown 9:10 dir; chmod 2711 dir; setfacl -m u:12:rx -d -m g:13:r dir; setfattr -n user.a -v b dir
[ -z "$BIG" ] || head -c "$BIG" /dev/urandom >@data/big
chown 5:6 . @xx; chmod 751 .; setfacl -m u:12:x .; setfattr -n user.top -v t .
find . -exec touch -h -d @1100000000.123456789 {} +
btrfs property set -ts @ro ro true
"#;

/// What format and the main restore leave, and an empty directory where the backup has a
/// file.
const FORMAT: &str = "
for s in @ @/home @live @data @n @ro @two @xx; do btrfs -q subvolume create $s; done
for s in @/home @live; do mkdir $s/me; echo live >$s/me/file; ln -s file $s/me/link; chown -R 1000:1000 $s/me; done
mkdir note
find @/home @live . -maxdepth 0 -exec touch -d @1000000000 {} +
";

fn sh(dir: &Path, script: &str) -> String {
    let mut c = Command::new("sh");
    let o = c.args(["-ec", script]).current_dir(dir).output().unwrap();
    let said = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
    assert!(o.status.success(), "{script}: {said}");
    said
}

/// Every entry below DIR, and DIR itself as "", with all that a restore brings back; not
/// SKIP, nor what is in that.
fn tree(dir: &Path, skip: &[&str]) -> BTreeMap<String, String> {
    let (mut out, mut todo) = (BTreeMap::new(), vec![String::new()]);
    while let Some(rel) = todo.pop() {
        let p = dir.join(&rel);
        let m = fs::symlink_metadata(&p).unwrap();
        let what = if m.is_symlink() {
            format!("to {}", fs::read_link(&p).unwrap().display())
        } else if m.is_file() {
            let mut h = DefaultHasher::new();
            fs::read(&p).unwrap().hash(&mut h);
            format!("{} names, {} bytes, {:x}", m.nlink(), m.len(), h.finish())
        } else if m.is_dir() {
            for e in fs::read_dir(&p).unwrap() {
                let name = e.unwrap().file_name().into_string().unwrap();
                let its = format!("{rel}/{name}").trim_start_matches('/').to_string();
                if !skip.contains(&its.as_str()) {
                    todo.push(its);
                }
            }
            format!("directory, subvolume: {}", m.ino() == 256)
        } else {
            format!("fifo: {}", m.file_type().is_fifo())
        };
        let mut c = Command::new("getfattr");
        let o = c
            .args(["-h", "-d", "-m", "-", "--absolute-names"])
            .arg(&p)
            .output();
        let attrs = String::from_utf8(o.unwrap().stdout).unwrap();
        let attrs: Vec<&str> = attrs.lines().skip(1).filter(|l| !l.is_empty()).collect();
        let (mode, owner) = (m.mode(), (m.uid(), m.gid()));
        let time = format!("{}.{:09}", m.mtime(), m.mtime_nsec());
        out.insert(rel, format!("{what} {mode:o} {owner:?} {time} {attrs:?}"));
    }
    out
}

fn same(got: &BTreeMap<String, String>, want: &BTreeMap<String, String>, when: &str) {
    let all = got.keys().chain(want.keys());
    let odd = all.filter(|k| got.get(*k) != want.get(*k));
    let odd: Vec<String> = odd
        .map(|k| format!("{k:?}:\n  {:?}\n  {:?}", got.get(k), want.get(k)))
        .collect();
    assert!(odd.is_empty(), "{when}: got, and want:\n{}", odd.join("\n"));
}

struct Scene {
    b: Bench,
    dir: PathBuf,
    /// The source, without what the step leaves out.
    want: BTreeMap<String, String>,
    disk: Option<Loop>,
}

impl Scene {
    /// The backup is made, and the btrfs that it is restored to, which the live system
    /// is on: the lists say so.  BIG: the size of one more file.
    fn new(name: &str, big: &str) -> Self {
        let b = Bench::new(&format!("rest-real-{name}"));
        let dir = fs::canonicalize(b.path("")).unwrap();
        for p in [
            "mount",
            "umount",
            "mountpoint",
            "stat",
            "btrfs",
            "rustic-bko",
        ] {
            fs::remove_file(dir.join("bin").join(p)).unwrap();
        }
        let archiver = std::env::var("BKO_HOLT_ARCHIVER").expect("BKO_HOLT_ARCHIVER");
        std::os::unix::fs::symlink(archiver, dir.join("bin/rustic-bko")).unwrap();
        let uuid = TOP.rsplit('/').next().unwrap();
        sh(
            &dir,
            &format!(
                "truncate -s 1G src; truncate -s 700M dst; mkfs.btrfs -q src; mkfs.btrfs -q -U {uuid} dst; mkdir from"
            ),
        );
        let src = Loop::new(&dir.join("src"));
        let from = dir.join("from");
        sh(&dir, &format!("mount {} from", src.0));
        sh(&from, &format!("BIG={big}\n{SOURCE}"));
        let skip = [&LATE[..], &[INFO]].concat();
        let want = tree(&from, &skip);
        let mut s = Self {
            b,
            dir,
            want,
            disk: None,
        };
        let mut c = Cmd::new(&[
            "rustic-bko",
            "backup",
            "--init",
            "--as-path",
            "/.bko-holt/btrfs/u",
        ]);
        c.argv.push(from.display().to_string());
        s.runs(&c);
        sh(&s.dir, "umount from");
        drop(src);
        s.b.disks = Some(Disks {
            nodes: Vec::new(),
            before: Box::new(|| ()),
        });
        s.attach("dst");
        sh(&s.top(), FORMAT);
        s.runs(&of_list(Some(&SUBS)));
        s.b.write("run/bko-holt/boot.done", "");
        s.runs(&Cmd::new(&["bko-holt", VERB, "list-booted", TOP]));
        fs::remove_file(s.b.path("run/bko-holt/boot.done")).unwrap();
        s
    }

    fn top(&self) -> PathBuf {
        self.b.path(TOP)
    }

    /// The btrfs is the one in the file IMG.
    fn attach(&mut self, img: &str) {
        self.let_go();
        let disk = Loop::new(&self.dir.join(img));
        sh(
            &self.top(),
            &format!("mount -o noatime {} \"$PWD\"", disk.0),
        );
        self.disk = Some(disk);
    }

    fn let_go(&mut self) {
        if self.disk.take().is_some() {
            sh(&self.dir, &format!("umount {}", self.top().display()));
        }
    }

    fn with_env(&self, c: &Cmd) -> Cmd {
        let mut c = c.clone();
        let repo = self.dir.join("repo").display().to_string();
        for (k, v) in [
            ("RUSTIC_REPOSITORY", repo.as_str()),
            ("RUSTIC_PASSWORD", "x"),
            ("RUSTIC_NO_CACHE", "true"),
            ("RUSTIC_STRICT_EXIT", "true"),
        ] {
            c.env.push((k.into(), v.into()));
        }
        c
    }

    fn runs(&self, c: &Cmd) -> String {
        runs(&self.b, &self.with_env(c))
    }

    fn fails(&self, c: &Cmd, code: i32, why: &[&str]) {
        fails(&self.b, &self.with_env(c), code, why);
    }

    fn step(&self, more: &[&str]) -> Cmd {
        let all = LATE[1..].iter().chain(&LIVE);
        let leave: Vec<&str> = all.flat_map(|p| ["--leave", *p]).collect();
        step(&SUBS, &[&leave, more].concat())
    }

    fn live(&self) -> Vec<BTreeMap<String, String>> {
        LIVE.iter()
            .map(|p| tree(&self.top().join(p), &[]))
            .collect()
    }

    /// What is there now, but the live system and the list.
    fn now(&self) -> BTreeMap<String, String> {
        tree(&self.top(), &[&LIVE[..], &[state::NAME]].concat())
    }

    fn is_done(&self, when: &str) {
        let all = list(&self.b);
        same(&self.now(), &self.want, when);
        assert!(all.top && all.booted && all.empty.is_empty(), "{when}");
        assert!(
            all.changed == Some(time(&self.b)) && whole(&self.b).len() == SUBS.len(),
            "{when}"
        );
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// All of it is as in the backup: what the system has mounted keeps every file, and what
/// is made as a snapshot isn't there.  So is a second restore over a finished system.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn all_of_it_comes_back() {
    let s = Scene::new("all", "");
    let live = s.live();
    s.runs(&s.step(&["--keep-free", "1000000"]));
    s.is_done("first");
    assert!(s.live() == live);

    // What tells a file that the archiver would take for right, one in a sticky directory,
    // one that is gone, and another's.
    let set = "btrfs property set -ts @ro ro true";
    let harm = r#"for f in @data/f @data/tmp/u; do
            touch -r $f ../t; printf bad | dd of=$f conv=notrunc,nocreat status=none; touch -r ../t $f; done
        rm @/one ../t; chmod 777 dir; echo new >@data/new; "#;
    sh(&s.top(), &format!("{harm}{set}"));
    State::delete(&s.top()).unwrap();
    s.runs(&of_list(Some(&SUBS)));
    s.b.write("run/bko-holt/boot.done", "");
    s.runs(&Cmd::new(&["bko-holt", VERB, "list-booted", TOP]));
    s.runs(&s.step(&[]));
    assert_eq!(
        fs::read_to_string(s.top().join("@data/new")).unwrap(),
        "new\n"
    );
    sh(
        &s.top(),
        "rm @data/new; touch -d @1100000000.123456789 @data",
    );
    s.is_done("second");
    assert!(s.live() == live);
}

/// Two files can't be written, one as a directory with files is in its place: that stays.
/// All else is restored, and the next run puts them right.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn a_second_try_after_a_failure() {
    let s = Scene::new("again", "");
    let live = s.live();
    sh(
        &s.top(),
        "echo other >@data/f; chattr +i @data/f; echo mine >note/mine",
    );
    let mut all = list(&s.b);
    all.empty.clear();
    all.write(&s.top()).unwrap();
    s.fails(
        &s.step(&[]),
        1,
        &["may not be complete: the top level's own files, @, @data, @n"],
    );
    let (mut now, mut want) = (s.now(), s.want.clone());
    let top = [&mut now, &mut want].map(|t| t.remove("").unwrap());
    println!(
        "the top level after a failure, and the source's:\n{}\n{}",
        top[0], top[1]
    );
    assert_eq!(
        top[0].replace("1000000000.000000000", "1100000000.123456789"),
        top[1]
    );
    for t in [&mut now, &mut want] {
        t.retain(|k, _| !["@data", "note"].iter().any(|p| k.starts_with(p)));
    }
    same(&now, &want, "after the failure");
    assert!(!list(&s.b).top && whole(&s.b).is_empty() && s.live() == live);
    // (Boot's end would do this to them.)
    sh(
        &s.top(),
        "[ $(cat note/mine) = mine ]; rm note/mine; chattr -i @data/f; for d in @ @data @ro; do btrfs property set -ts $d ro true; done",
    );
    s.runs(&s.step(&[]));
    s.is_done("then");
    assert!(s.live() == live);
}

/// It is stopped with the whole reserve free, and nothing is deleted.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn no_room_for_all_of_it() {
    let s = Scene::new("full", "500M");
    let live = s.live();
    let free = || crate::sys::statvfs(&s.top()).unwrap().2;
    let (before, keep) = (free(), 300 << 20);
    s.fails(
        &s.step(&["--keep-free", &keep.to_string()]),
        EXIT_LOW,
        &["stopped, as less than 300 MiB was left free", "@data"],
    );
    sh(&s.top(), "btrfs filesystem sync .");
    println!("{} MiB free, {} before", free() >> 20, before >> 20);
    assert!(free() >= keep && free() < before);
    assert!(SUBS.iter().all(|p| s.top().join(p).is_dir()) && s.top().join("@data/big").exists());
    assert!(!list(&s.b).top && whole(&s.b).is_empty());
    // (The archiver may have been stopped between an empty directory's end and the file
    // that takes its place.)
    let mut names = s.b.names();
    names.retain(|n| n != "note");
    let want = ["@", "@data", "@live", "@n", "@ro", "@two", "@xx", "dir"];
    assert_eq!(names, [&want[..], &["timeshift-btrfs"]].concat());
    assert!(s.live() == live);
}

/// The same where little more than the reserve is free as it begins, and at the tries after
/// that.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn no_room_from_the_first_look_on() {
    let s = Scene::new("near", "500M");
    let free = || crate::sys::statvfs(&s.top()).unwrap().2;
    for more in [200, 135, 100, 20] {
        sh(&s.top(), "rm -f @data/big; btrfs filesystem sync .");
        let keep = free() - (more << 20);
        for n in 1..=3 {
            let step = s.step(&["--keep-free", &keep.to_string()]);
            s.fails(&step, EXIT_LOW, &["was left free", "@data"]);
            sh(&s.top(), "btrfs filesystem sync .");
            let left = free();
            println!("{more} MiB more than the reserve, try {n}: {} MiB left of them", (left.saturating_sub(keep)) >> 20);
            assert!(left >= keep, "{more} {n}: {} KiB too little", (keep - left) >> 10);
        }
    }
}

/// The backup hasn't got the top level, or one subvolume.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn what_a_real_backup_hasnt_got() {
    let s = Scene::new("lacks", "");
    let mut c = s.step(&[]);
    for a in &mut c.argv {
        *a = a.replace("/btrfs/u", "/btrfs/v");
    }
    s.fails(
        &c,
        1,
        &[
            "the backup hasn't got latest:/.bko-holt/btrfs/v, though",
            "@xx",
        ],
    );
    sh(&s.top(), "btrfs -q subvolume create @gone");
    let mut all = list(&s.b);
    let uuid = sh(
        &s.top(),
        "btrfs subvolume show @gone | sed -n 's/^\\tUUID:[ \\t]*//p'",
    );
    all.ours.insert(uuid.trim().into());
    all.write(&s.top()).unwrap();
    sh(&s.top(), "echo mine >@gone/mine");
    s.fails(
        &s.step(&["--sub", "@gone"]),
        1,
        &["@gone: not restored: the backup hasn't got it"],
    );
    assert!(whole(&s.b).len() == SUBS.len() && list(&s.b).top);
}

/// The power fails, or load is stopped, before any command of the step and after the last:
/// the next run ends with the same.
#[test]
#[ignore = "needs BKO_HOLT_ARCHIVER, a rustic-bko, and root: a loop device, btrfs"]
fn a_cut_or_a_stop_anywhere() {
    for is_stop in [false, true] {
        let mut s = Scene::new("cuts", "");
        let live = s.live();
        let n = Rc::new(Cell::new(0));
        let (count, dir, top) = (Rc::clone(&n), s.dir.clone(), s.top());
        s.b.disks.as_mut().unwrap().before = Box::new(move || {
            if is_stop {
                // (All that was written gets to the disk.)
                sh(&top, "sync -f .");
            }
            let i = count.replace(count.get() + 1);
            sh(&dir, &format!("cp --sparse=always dst dst-{i}"));
        });
        s.runs(&s.step(&[]));
        (s.b.disks.as_ref().unwrap().before)();
        s.is_done("without a cut");
        s.b.disks.as_mut().unwrap().before = Box::new(|| ());
        let (mut n_done, mut n_begun) = (0, 0);
        for i in 0..n.get() {
            s.attach(&format!("dst-{i}"));
            let is_over = list(&s.b).top;
            n_done += usize::from(is_over);
            n_begun += usize::from(!is_over && s.top().join("note").is_file());
            s.runs(&Cmd::new(&["bko-holt", VERB, "list-booted", TOP]));
            let out = s.runs(&s.step(&[]));
            assert_eq!(out.contains("restored already"), is_over, "{i}");
            s.is_done(&format!("cut {i}"));
            assert!(s.live() == live, "cut {i}");
            s.let_go();
            fs::remove_file(s.dir.join(format!("dst-{i}"))).unwrap();
        }
        println!(
            "{} cuts, stop {is_stop}: {n_done} after the end, {n_begun} in between",
            n.get()
        );
        assert!(n_done > 0 && n_begun > 0 && n_done + n_begun < n.get());
    }
}
