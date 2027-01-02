//! The whole snapshots stage on two real btrfs's (as root, with btrfs-progs: `cargo test
//! -- --ignored loop_tests --test-threads 1`): load's executor and the plan's own steps.
//! Only the archiver is a stand-in: it copies from the bench's directory `backup`.

use super::*;
use crate::load::shared::mounted_tests::Disks;
use crate::testutil::{Loop, executable};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The btrfs of /, whose top level is read-only, and so is @home; and the one of /srv.
const FIRST: &str = "b7b7b7b7-0000-4000-8000-000000000003";
const SECOND: &str = "5ec05ec0-0000-4000-8000-000000000002";

/// The late snapshots: their btrfs, their paths and where the backup has them.
const LATE: [(&str, &str, &str); 5] = [
    (FIRST, "@home/s/1", "/home/s/1"),
    (FIRST, "@s/2", "/mnt/top/@s/2"),
    (FIRST, "@s/3", "/mnt/top/@s/3"),
    (SECOND, "@srv/s/1", "/srv/s/1"),
    (SECOND, "@srv/s/2", "/srv/s/2"),
];

/// What `Machine::picture` shows of each once it is finished.
const DONE: [(&str, &str); 2] = [
    (
        FIRST,
        "@home\n@rootfs\n@s\n. 1000000000\n@home/s 1000000000\n@s 1000000000\n. ro=true\n@home ro=true\n@home/s/1 ro=true\n@rootfs ro=false\n@s/2 ro=true\n@s/3 ro=true\nquotas\n",
    ),
    (
        SECOND,
        "@srv\n. 1000000000\n@srv/s 1000000000\n. ro=false\n@srv ro=false\n@srv/s/1 ro=true\n@srv/s/2 ro=true\n",
    ),
];

const ARCHIVER: &str = r#"#!/bin/sh
echo "restore $*" >>"$B/log"
for a do from=$to; to=$a; done
case " $* " in *" restore "*:*) ;; *) exit 0 ;; esac
case " $* " in *" --glob-file "*) exit ;; esac
[ ! -f "$B/backup${from#*:}" ] || { cp -a "$B/backup${from#*:}" "$to"; exit; }
find "$to" -mindepth 1 -delete || exit
! grep -qsxF -e "$from" "$B/fat" || while head -c 1000000 /dev/zero; do sleep .02; done >"$to/one"
! grep -qsxF -e "$from" "$B/bad" || { echo half >"$to/one"; cat "$B/why" >&2; exit 1; }
cp -a "$B/backup${from#*:}/." "$to"
"#;

/// What close's script runs for the list, in place of `State::delete` (which has its own
/// test): the script itself is the plan's.
const LIST_END: &str = r#"#!/bin/sh
[ "$2" = list-end ] && [ -e "$B/run/bko-holt/snapshots.done" ] || exit
touch -r "$3" "$B/times"; rm "$3/.bko-holt-state"; touch -r "$B/times" "$3"
"#;

/// All that the archiver restores of what is in a directory.
const LISTING: &str = r"find . -type d -printf '%P %m %U:%G %T@\n' | sort
find . ! -type d -printf '%P %y %m %U:%G %s %l %n %T@\n' | sort; find . -type f -exec md5sum {} + | sort";

fn sh(dir: &Path, script: &str) -> String {
    let mut c = Command::new("sh");
    let o = c.args(["-ec", script]).current_dir(dir).output().unwrap();
    let said = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
    assert!(o.status.success(), "{script}: {said}");
    said
}

/// The layout with both.
fn both() -> Value {
    let mut v = layout(
        &[
            (257, "@home", 0, true),
            (258, "@home/s/1", 257, true),
            (259, "@s/2", 258, true),
            (260, "@s/3", 259, true),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put(
        "top_level",
        crate::json::parse(r#"{"readonly": true}"#).unwrap(),
    );
    fs.put("quota_enabled", true);
    let second = layout(
        &[
            (257, "@srv", 0, false),
            (258, "@srv/s/1", 257, true),
            (259, "@srv/s/2", 258, true),
        ],
        &[("/srv", "@srv")],
        &[("/srv", "subvol=@srv")],
    );
    let on_vda2 = |x: &Value| {
        let text = x
            .compact()
            .replace(FIRST, SECOND)
            .replace("vda3", "vda2")
            .replace("\"u2", "\"v2");
        crate::json::parse(&text).unwrap()
    };
    let content = on_vda2(
        second
            .at(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap(),
    );
    let part = v
        .at_mut(&["storage", "disks", "0", "partitions", "1"])
        .unwrap();
    part.put("type", "0x83");
    part.put("content", content);
    let all = |v: &mut Value, key: &str| {
        v.at_mut(&["storage", key])
            .unwrap()
            .as_array_mut()
            .unwrap()
            .clone()
    };
    for key in ["btrfs", "mounts", "backup_sources", "fstab"] {
        let mut its = on_vda2(
            second
                .at(&["storage", key])
                .unwrap()
                .as_array()
                .unwrap()
                .last()
                .unwrap(),
        );
        if key == "btrfs" {
            // (Without @rootfs.)
            its.at_mut(&["subvolumes"])
                .unwrap()
                .as_array_mut()
                .unwrap()
                .remove(0);
        }
        let mut now = all(&mut v, key);
        now.retain(|x| x.get_str("type") != Some("swap"));
        now.push(its);
        v.at_mut(&["storage"]).unwrap().put(key, Value::Arr(now));
    }
    // (40 MiB were free on each, so the least stays free: 256.)
    for part in ["1", "2"] {
        let at = ["storage", "disks", "0", "partitions", part, "content"];
        let c = v.at_mut(&at).unwrap();
        c.put("total_bytes", 1u64 << 30);
        c.put("bytes_used", (1u64 << 30) - (40 << 20));
    }
    v
}

/// `both`, where no mount showed the first's top level, and that has TS, a Timeshift
/// snapshot, with its @home.
fn with_a_date() -> Value {
    let mut v = both();
    for (key, name) in [("mounts", "target"), ("backup_sources", "path")] {
        let all = v.at_mut(&["storage", key]).unwrap().as_array_mut();
        all.unwrap().retain(|x| x.get_str(name) != Some("/mnt/top"));
    }
    let subs = v.at_mut(&["storage", "btrfs", "0", "subvolumes"]).unwrap();
    // (What no mount showed isn't made as a snapshot of a read-only @home.)
    subs.as_array_mut().unwrap()[1].put("readonly", false);
    for (id, path, of) in [
        (261, TS.to_string(), 256),
        (262, TS.replace("/@", "/@home"), 257),
    ] {
        let sub = format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{path}", "uuid": "u{id}", "parent_uuid": "u{of}", "readonly": false}}"#
        );
        let all = subs.as_array_mut().unwrap();
        all.push(crate::json::parse(&sub).unwrap());
    }
    with_row(v, &[])
}

/// `with_a_date`, with @data, which nothing mounts and has a limit, and a read-only one
/// in it.
fn with_data() -> Value {
    let mut v = with_a_date();
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    for (id, path, ro) in [(263, "@data", false), (264, "@data/in", true)] {
        let sub = format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{path}", "uuid": "u{id}", "parent_uuid": null, "readonly": {ro}}}"#
        );
        let all = fs.at_mut(&["subvolumes"]).unwrap().as_array_mut().unwrap();
        all.push(crate::json::parse(&sub).unwrap());
    }
    let groups = r#"[{"qgroupid": "0/263", "max_exclusive": 1048576}]"#;
    fs.put("qgroups", crate::json::parse(groups).unwrap());
    v
}

/// The real archiver, for what load restores from the backup's own places.
const REAL: &str = r#"#!/bin/sh
echo "restore $*" >>"$B/log"
case " $* " in *" restore "*:* | *" ls "*:* | *" --help "*) ;; *) exit 0 ;; esac
for a do
    shift
    case $a in /srv/r) a=$B/repo ;; */k/pw) a=$B/pw ;; 1a2b3c4d:*) a=latest:${a#*:} ;; esac
    set -- "$@" "$a"
done
RUSTIC_NO_CACHE=true exec "$B/archiver" "$@"
"#;

/// The machine that is restored: its disks are files.
struct Machine {
    r: Restore,
    dir: PathBuf,
    loops: Vec<Loop>,
}

impl Machine {
    /// The live system is restored but for its boot stage, and the late snapshots' places
    /// are there.
    fn new(name: &str) -> Self {
        Self::of(name, both())
    }

    /// The same of the layout V, which is `both` with changes.
    fn of(name: &str, v: Value) -> Self {
        let mut r = Restore::new(name, v);
        mkfs_leaves(&r.t, &r.lay, &Cmd::new(&["mkfs.btrfs", "/dev/vdb2"]));
        r.mounts += "41 36 253:18 / /mnt/bko-target/srv rw,relatime - btrfs /dev/vdb2 rw\n";
        r.t.file(MOUNTINFO, r.mounts.as_str());
        let dir = std::fs::canonicalize(r.b.path("")).unwrap();
        for stand_in in ["mount", "umount", "mountpoint", "stat", "btrfs"] {
            std::fs::remove_file(dir.join("bin").join(stand_in)).unwrap();
        }
        for (p, text) in [("bin/rustic-bko", ARCHIVER), ("bin/bko-holt", LIST_END)] {
            r.b.write(p, text);
            executable(r.b.path(p));
        }
        std::fs::remove_dir_all(r.b.path(TOP)).unwrap();
        for (_, _, at) in LATE {
            let one = format!(
                "mkdir -p backup{at}; cd backup{at}; echo {at} >one; chmod 640 one; chown 7:8 one; ln one two; ln -s one link
                 head -c 300000 /dev/urandom >big; mkdir -m 1777 tmp; touch -d @1100000000 big tmp; touch -d @1200000000 ."
            );
            sh(&dir, &one);
        }
        for (img, uuid) in [("first", FIRST), ("second", SECOND)] {
            sh(
                &dir,
                &format!("truncate -s 500M {img}; mkfs.btrfs -q -U {uuid} {img}"),
            );
        }
        let mut m = Self {
            r,
            dir,
            loops: Vec::new(),
        };
        m.attach("");
        m.on(FIRST, "btrfs -q subvolume create @rootfs; btrfs -q subvolume create @home; echo live >@home/one
             mkdir -p @home/s/1 @s/2 @s/3; touch -d @1000000000 @home/s @s .");
        m.on(SECOND, "btrfs -q subvolume create x; btrfs -q subvolume create @srv; btrfs -q subvolume delete x
             echo live >@srv/one; mkdir -p @srv/s/1 @srv/s/2; touch -d @1000000000 @srv/s .");
        m
    }

    /// The disks are the files whose names end with END.
    fn attach(&mut self, end: &str) {
        self.let_go();
        self.loops.clear();
        self.loops = ["first", "second"]
            .map(|img| Loop::new(&self.dir.join(format!("{img}{end}"))))
            .into();
        let nodes: Vec<(String, String)> = ["/dev/vdb3", "/dev/vdb2"]
            .iter()
            .zip(&self.loops)
            .map(|(dev, l)| (dev.to_string(), l.0.clone()))
            .collect();
        // The lists are printed by the kernel's own mount.
        let mut runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.12.0+backotter.4\n",
        );
        let asks: Vec<_> = nodes
            .iter()
            .enumerate()
            .map(|(i, (dev, own))| {
                (
                    format!("unshare -m sh -c {PRINT_LIST} sh {dev}"),
                    own.clone(),
                    self.dir.join(format!("list-{i}")),
                )
            })
            .collect();
        runner.files.extend(
            asks.iter()
                .map(|(print, _, file)| (print.clone(), file.clone())),
        );
        runner.act = Some(Rc::new(move |said, _| {
            for (_, own, file) in asks.iter().filter(|(print, ..)| print == said) {
                let o = Command::new("unshare")
                    .args(["-m", "sh", "-c", PRINT_LIST, "sh", own])
                    .output()
                    .unwrap();
                assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
                std::fs::write(file, o.stdout).unwrap();
            }
        }));
        self.r.s = Sys::new(self.r.t.root(), Box::new(runner), true);
        self.r.b.disks = Some(Disks {
            nodes,
            before: Box::new(|| ()),
        });
    }

    /// From now on the disks are copied before each thing that load does, once something
    /// was written since the last copy: as a power cut would leave them.  How many there are.
    fn copies(&mut self) -> Rc<Cell<usize>> {
        let n = Rc::new(Cell::new(0));
        let (count, dir) = (Rc::clone(&n), self.dir.clone());
        let stats = self
            .loops
            .iter()
            .map(|l| l.0.replace("/dev/", "/sys/block/") + "/stat");
        // (Its seventh field: the sectors written.)
        let stats = stats.collect::<Vec<_>>().join(" ");
        let last = RefCell::new(String::new());
        let before = move || {
            let now = sh(&dir, &format!("awk '{{print $7}}' {stats}"));
            if last.replace(now.clone()) != now {
                let i = count.get();
                sh(
                    &dir,
                    &format!("for f in first second; do cp --sparse=always $f $f-{i}; done"),
                );
                count.set(i + 1);
            }
        };
        self.r.b.disks.as_mut().unwrap().before = Box::new(before);
        n
    }

    /// What a run that was stopped left mounted.
    fn let_go(&self) {
        for uuid in [FIRST, SECOND] {
            let top = self.dir.join(format!("run/bko-holt/btrfs/{uuid}"));
            let _ = Command::new("umount")
                .arg(top)
                .stderr(Stdio::null())
                .status();
        }
    }

    /// SCRIPT in the top level of the btrfs UUID: what it says.
    fn on(&self, uuid: &str, script: &str) -> String {
        let node = &self.loops[usize::from(uuid == SECOND)].0;
        sh(
            &self.dir,
            &format!(
                "mkdir -p look; mount -t btrfs -o subvolid=5,noatime {node} look; trap 'umount look' EXIT; (cd look; {script})"
            ),
        )
    }

    /// What is in its top level, the times of the directories where snapshots are put,
    /// each subvolume's flag, and whether it has quotas.
    fn picture(&self, uuid: &str) -> String {
        self.on(uuid, r#"ls -A; stat -c '%n %Y' . $(ls -d @home/s @srv/s @s 2>/dev/null)
            for d in . $(btrfs subvolume list . | sed 's/.* path //' | sort); do echo "$d $(btrfs property get -ts $d ro)"; done
            ! btrfs qgroup show . >/dev/null 2>&1 || echo quotas"#)
    }

    /// Whether the late snapshot PATH is there, and the backup's AT to the last mode and time.
    fn is_exact(&self, (uuid, path, at): (&str, &str, &str)) -> bool {
        self.on(uuid, &format!("cd {path}; {LISTING}"))
            == sh(&self.dir.join(format!("backup{at}")), LISTING)
    }

    /// Every snapshot is there, and no trace of load.
    fn is_finished(&self, when: &str) {
        for (uuid, want) in DONE {
            assert_eq!(self.picture(uuid), want, "{when}");
        }
        for x in LATE {
            assert!(self.is_exact(x), "{when}: {x:?}");
        }
    }

    fn ids(&self, uuid: &str) -> String {
        self.on(
            uuid,
            "btrfs subvolume list . | sed 's/^ID \\([0-9]*\\) .* path /\\1 /'",
        )
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The stage is stopped in the second btrfs: the first is finished, both lists are there,
/// and the next run makes the rest only.  One of those fails: close runs, and the run
/// ends with 7.  Then it is made too, and both lists go.
#[test]
#[ignore = "root only: loop devices, btrfs"]
fn the_stage_on_two_real_btrfs() {
    let mut m = Machine::new("stage-real");
    let (code, _, err) = m.r.load(&["--through", "boot"]);
    assert_eq!(code, EXIT_OK, "{err}");
    for (uuid, live) in [(FIRST, "256 @rootfs\n257 @home\n"), (SECOND, "257 @srv\n")] {
        assert_eq!(m.ids(uuid), live);
        m.on(
            uuid,
            "grep '^backup \"1a2b3c4d\"$' .bko-holt-state; ! grep -x booted .bko-holt-state",
        );
    }
    m.r.stops = Some("btrfs-snapshot fill /run/bko-holt/btrfs/5ec05ec0");
    let (code, _, err) = m.r.load(&["--through", "close", "--json"]);
    assert_eq!(code, EXIT_STOPPED, "{err}");
    m.let_go();
    for uuid in [FIRST, SECOND] {
        m.on(uuid, "grep -x booted .bko-holt-state");
    }
    assert_eq!(m.picture(FIRST), format!(".bko-holt-state\n{}", DONE[0].1));
    assert!(LATE[..3].iter().all(|x| m.is_exact(*x)));
    let first = m.ids(FIRST);
    assert_eq!(
        first,
        "256 @rootfs\n257 @home\n258 @home/s/1\n259 @s/2\n260 @s/3\n"
    );
    assert_eq!(goes_on(&m.r.status()), "snapshots close");

    m.r.stops = None;
    m.r.b.write("bad", "1a2b3c4d:/srv/s/2\n");
    let (code, evs, err) = m.r.load(&["--through", "close"]);
    assert_eq!(
        (code, ran(&evs)),
        (EXIT_SNAPSHOTS, vec!["snapshots", "close"]),
        "{err}"
    );
    assert!(err.contains("@srv/s/2: failed: error: connection lost; what could be restored is in .bko-holt-unfinished-259"), "{err}");
    assert!(
        m.is_exact(LATE[3]) && m.ids(SECOND).contains("258 @srv/s/1\n"),
        "{}",
        m.ids(SECOND)
    );
    m.on(SECOND, "[ -e .bko-holt-state ] && ! [ -e @srv/s/2/one ]");

    m.r.b.write("bad", "");
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    m.is_finished("at the end");
    assert_eq!(m.ids(FIRST), first);
    assert_eq!(m.on(SECOND, "cat @srv/one"), "live\n");
}

/// One of the first btrfs's would fill it: the archiver is stopped while some is free for
/// the system, the snapshot is deleted, and the next is made.  The other btrfs's are
/// made too.
#[test]
#[ignore = "root only: loop devices, btrfs"]
fn some_space_stays_free_on_a_real_btrfs() {
    let m = Machine::new("stage-low");
    m.r.b.write("fat", "1a2b3c4d:/mnt/top/@s/2\n");
    let free = |m: &Machine| -> u64 {
        let said = m.on(FIRST, "stat -f -c '%a %S' .");
        let n = said.trim().split(' ').map(|n| n.parse::<u64>().unwrap());
        n.product::<u64>() >> 20
    };
    let before = free(&m);
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let said = "@s/2: failed: no room, but for what stays free for the system";
    assert!(err.contains(said), "{err}");
    assert!([0, 2, 3, 4].iter().all(|i| m.is_exact(LATE[*i])));
    let there = "256 @rootfs\n257 @home\n258 @home/s/1\n260 @s/3\n";
    assert_eq!(m.ids(FIRST), there);
    assert!(before - free(&m) < 3, "its room is there again");

    m.r.b.write("fat", "");
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    m.is_finished("once it fits");
}

/// What compresses takes less than btrfs's counters say before it is on the disk: the
/// archiver isn't stopped for that.
#[test]
#[ignore = "root only: a loop device, btrfs"]
fn what_compresses_finds_room_on_a_real_btrfs() {
    use crate::load::snapshots::{Host, IsLow, Real, watched};
    let t = crate::testutil::TempDir::new("stage-zstd");
    let dir = std::fs::canonicalize(t.path()).unwrap();
    sh(
        &dir,
        "truncate -s 2G img; mkfs.btrfs -q -m single img; mkdir on
         for i in $(seq 250); do head -c 1000 /dev/urandom; head -c 3000 /dev/zero; done >a",
    );
    let disk = Loop::new(&dir.join("img"));
    sh(&dir, &format!("mount -o compress=zstd:1 {} on", disk.0));
    let (on, keep) = (dir.join("on"), 512 << 20);
    let (looks, syncs) = (Cell::new(0), Cell::new(0));
    let is_low: IsLow<'_> = &|is_sure| {
        looks.set(looks.get() + 1);
        if is_sure {
            syncs.set(syncs.get() + 1);
            Real.sync(&on).unwrap();
        }
        Ok(Real.room(&on).unwrap().is_low(keep))
    };
    // COUNT times the million bytes, which take about a quarter.
    let write = |count: u32| {
        let mut c = Command::new("sh");
        let script = format!("for i in $(seq {count}); do cat a; done >on/b");
        watched(c.args(["-c", &script]).current_dir(&dir), is_low)
    };
    let fits = write(4700);
    let (n, free) = (syncs.get(), Real.room(&on).unwrap());
    let too_much = write(9000);
    sh(&dir, "umount on");
    println!("{n} waits of {} looks; {free:?} left", looks.get());
    assert_eq!((fits, too_much), (Ok(Some(0)), Ok(None)));
}

/// The power fails before any command of the stage and of close.  After the restart
/// status says how to go on.  Once the lists say that the system can start, and it was
/// used, nothing of it is restored again.
#[test]
#[ignore = "root only: loop devices, btrfs"]
fn a_power_cut_anywhere_in_the_stage() {
    let mut m = Machine::new("stage-cuts");
    let (code, _, err) = m.r.load(&["--through", "boot"]);
    assert_eq!(code, EXIT_OK, "{err}");
    let n = m.copies();
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    (m.r.b.disks.as_ref().unwrap().before)();
    m.is_finished("without a cut");
    m.r.lay = known(both());
    let mut ways = std::collections::BTreeMap::new();
    for i in 0..n.get() {
        m.attach(&format!("-{i}"));
        m.r.restart();
        let lists = [FIRST, SECOND].map(|uuid| m.on(uuid, "cat .bko-holt-state 2>/dev/null || :"));
        if lists.iter().all(String::is_empty) {
            m.is_finished(&format!("cut {i}, all done"));
            *ways.entry("finished".to_string()).or_insert(0) += 1;
            continue;
        }
        let mut v = m.r.status();
        if goes_on(&v).ends_with(", ask again") {
            assert_eq!(m.r.load(&["--only", "open"]).0, EXIT_OK);
            v = m.r.status();
        }
        let mut way = goes_on(&v);
        *ways.entry(way.clone()).or_insert(0) += 1;
        if way.is_empty() {
            // One list has the word and the other not yet: as the refusal says, by hand.
            let why = v.at(&["resume", "why"]).unwrap().compact();
            assert!(why.contains("some don't"), "cut {i}: {why}");
            way = "mount restore boot snapshots close".into();
        }
        let is_used = !way.contains("restore");
        assert!(
            is_used || !lists.iter().all(|l| l.contains("\nbooted\n")),
            "cut {i}: {way}"
        );
        if is_used {
            m.on(SECOND, "echo used >@srv/one; touch -d @1000000000 @srv/s");
        }
        for stage in way.split(' ') {
            let (code, _, err) = m.r.load(&["--only", stage]);
            assert_eq!(code, EXIT_OK, "cut {i}, {stage}: {err}");
        }
        m.is_finished(&format!("cut {i}, {way}"));
        assert_eq!(
            m.on(SECOND, "cat @srv/one"),
            if is_used { "used\n" } else { "live\n" }
        );
        sh(&m.dir, &format!("rm first-{i} second-{i}"));
    }
    println!("{ways:?}");
    assert!(ways["open mount snapshots close"] > 20, "{ways:?}");
}

/// A Timeshift snapshot of which no mount showed anything, on a btrfs whose top level is
/// read-only.  Its @home fails: its @ is there, read-only, and it isn't listed; the next
/// try makes all as on the source.  Then the same with the power failing before any
/// command: it is never listed without one of its parts, and what is there without the
/// record is read-only, but for the moment after it got its name.  Go on finishes it.
#[test]
#[ignore = "root only: loop devices, btrfs"]
fn a_timeshift_snapshot_on_a_real_btrfs() {
    let dir = TS.strip_suffix("/@").unwrap();
    let info = format!("{dir}/info.json");
    let new = |name| {
        let m = Machine::of(name, with_a_date());
        let one = format!(
            "r=backup{ROW}; mkdir -p $r/{dir} $r/@s; cp -a backup/mnt/top/@s/2 backup/mnt/top/@s/3 $r/@s/
             for p in @ @home; do cp -a backup/mnt/top/@s/2 $r/{dir}/$p; echo $p >$r/{dir}/$p/own; done
             echo '{{}}' >$r/{info}; chmod 640 $r/{info}; chown 7:8 $r/{info}; touch -d @1300000000 $r/{info}"
        );
        sh(&m.dir, &one);
        let (code, _, err) = m.r.load(&["--through", "boot"]);
        assert_eq!(code, EXIT_OK, "{err}");
        m
    };
    // What there is: each part with its flag, and the record by its name.
    let there = |m: &Machine| {
        let script = format!(
            "cd {dir} 2>/dev/null || exit 0; for p in @ @home; do [ ! -d $p ] || echo $p $(btrfs property get -ts $p ro); done; ls -A | grep info || :"
        );
        m.on(FIRST, &script)
    };
    let done = "@ ro=false\n@home ro=false\ninfo.json\n";
    let is_done = |m: &Machine, when: &str| {
        assert_eq!(there(m), done, "{when}");
        for p in ["@", "@home"] {
            let path = format!("{dir}/{p}");
            assert!(
                m.is_exact((FIRST, &path, &format!("{ROW}/{path}"))),
                "{when}: {p}"
            );
        }
        let meta = |at: &str| format!("stat -c '%a %u:%g %Y' {at}; cat {at}");
        let its = sh(&m.dir, &meta(&format!("backup{ROW}/{info}")));
        assert_eq!(m.on(FIRST, &meta(&info)), its, "{when}");
    };
    let m = new("date-real");
    m.r.b.write("bad", &format!("1a2b3c4d:{ROW}/{TS}home\n"));
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(there(&m), "@ ro=true\n.bko-holt-info.json\n", "{err}");
    m.r.b.write("bad", "");
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    is_done(&m, "after a second try");
    drop(m);

    let mut m = new("date-cuts");
    let n = m.copies();
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    is_done(&m, "without a cut");
    m.r.lay = known(with_a_date());
    let (mut writable, mut cuts) = (0, 0);
    for i in 0..n.get() {
        m.attach(&format!("-{i}"));
        m.r.restart();
        let now = there(&m);
        let parts = now.matches(" ro=").count();
        let is_listed = now.contains("\ninfo.json");
        assert!(!is_listed || parts == 2, "cut {i}: {now}");
        writable += usize::from(!is_listed && now.contains("ro=false"));
        cuts += usize::from(now != done);
        let booted = "grep -qsx booted .bko-holt-state && echo yes || :";
        if !m.on(FIRST, booted).is_empty() && !m.on(SECOND, booted).is_empty() {
            for stage in ["open", "mount", "snapshots", "close"] {
                let (code, _, err) = m.r.load(&["--only", stage]);
                assert_eq!(code, EXIT_OK, "cut {i}, {stage}: {err}");
            }
            is_done(&m, &format!("cut {i}"));
        }
        sh(&m.dir, &format!("rm first-{i} second-{i}"));
    }
    println!("{cuts} cuts before it was done, {writable} just after a part got its name");
    assert!(cuts > 15 && writable <= 2, "{cuts} {writable}");
}

/// All that the backup has of a btrfs whose top level no mount showed, by the real archiver
/// (`BKO_HOLT_ARCHIVER=/path/to/rustic-bko`): the top level's own files, @data with its
/// limit, one in that, snapshots and a Timeshift date.  All is as in the backup, to the last
/// time; then once more with the power failing before any command, and Go on.
#[test]
#[ignore = "root only: loop devices, btrfs, a real archiver"]
fn all_of_a_top_level_on_a_real_btrfs() {
    let dir = TS.strip_suffix("/@").unwrap();
    let archiver = std::env::var("BKO_HOLT_ARCHIVER").expect("BKO_HOLT_ARCHIVER");
    let new = |name| {
        let m = Machine::of(name, with_data());
        let one = format!(
            "r=backup{ROW}; mkdir -p $r/{dir} $r/@s $r/@data/in $r/dir; cp -a backup/mnt/top/@s/2 backup/mnt/top/@s/3 $r/@s/
             for p in {dir}/@ {dir}/@home @data @data/in; do cp -a backup/mnt/top/@s/2/. $r/$p; echo $p >$r/$p/own; done
             head -c 3000000 /dev/urandom >$r/@data/more; echo '{{}}' >$r/{dir}/info.json; echo note >$r/note
             chmod 640 $r/note $r/{dir}/info.json; chown 7:8 $r/note $r/dir $r/{dir}; chmod 2711 $r/dir
             chown 5:6 $r; chmod 751 $r; find $r -depth -type d -exec touch -d @1300000000.123456789 {{}} +
             echo x >pw; ln -s {archiver} archiver
             export RUSTIC_NO_CACHE=true RUSTIC_REPOSITORY=$PWD/repo RUSTIC_PASSWORD=x
             ./archiver backup --init --as-path / $PWD/backup"
        );
        sh(&m.dir, &one);
        m.r.b.write("bin/rustic-bko", REAL);
        // (As format does, with their IDs: 263 and 264.)
        m.on(FIRST, "for i in 1 2 3 4 5; do btrfs -q subvolume create x; btrfs -q subvolume delete x; done; btrfs -q subvolume sync .
             btrfs -q subvolume create @data; btrfs -q subvolume create @data/in");
        let (code, _, err) = m.r.load(&["--through", "boot"]);
        assert_eq!(code, EXIT_OK, "{err}");
        m
    };
    let all = r"find . \( -path ./@rootfs -o -path ./@home -o -path ./.bko-holt-state \) -prune -o -type d -printf '%P %m %U:%G %T@\n' -o -printf '%P %y %m %U:%G %s %l %n %T@\n' | sort
        find . \( -path ./@rootfs -o -path ./@home \) -prune -o -type f -exec md5sum {} + | sort";
    let is_done = |m: &Machine, when: &str| {
        let (got, want) = (
            m.on(FIRST, all),
            sh(&m.dir.join(format!("backup{ROW}")), all),
        );
        let odd = |a: &str, b: &str| {
            a.lines()
                .filter(|l| !b.lines().any(|x| x == *l))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(
            got == want,
            "{when}: got\n{}\nand want\n{}",
            odd(&got, &want),
            odd(&want, &got)
        );
        let live = m.on(FIRST, "cat @home/one; LC_ALL=C ls -A; for p in . @data @data/in @s/2; do btrfs property get -ts $p ro; done; btrfs qgroup show -e --raw . | grep -c 1048576");
        let want = "live\n@data\n@home\n@rootfs\n@s\ndir\nnote\ntimeshift-btrfs\nro=true\nro=false\nro=true\nro=true\n1\n";
        assert_eq!(live, want, "{when}");
        assert!(m.is_exact(LATE[0]) && m.is_exact(LATE[3]), "{when}");
    };
    let m = new("row-real");
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    is_done(&m, "without a cut");
    drop(m);

    let mut m = new("row-cuts");
    let n = m.copies();
    let (code, _, err) = m.r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    m.r.lay = known(with_data());
    let mut again = 0;
    for i in 0..n.get() {
        m.attach(&format!("-{i}"));
        m.r.restart();
        let booted = "grep -qsx booted .bko-holt-state && echo yes || :";
        if !m.on(FIRST, booted).is_empty() && !m.on(SECOND, booted).is_empty() {
            again += 1;
            for stage in ["open", "mount", "snapshots", "close"] {
                let (code, _, err) = m.r.load(&["--only", stage]);
                assert_eq!(code, EXIT_OK, "cut {i}, {stage}: {err}");
            }
            is_done(&m, &format!("cut {i}"));
        }
        sh(&m.dir, &format!("rm first-{i} second-{i}"));
    }
    println!("{again} of {} cuts gone on from", n.get());
    assert!(again > 15, "{again}");
}
