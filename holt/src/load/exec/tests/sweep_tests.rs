//! What status advises in every state that a restore with snapshots of their own stage
//! can be left in.  Each state is built from facts: how far a restore came, in which
//! session, what is open, what is gone, and how status is asked.  What status should say
//! comes from those facts, never from the code that decides it (load/found.rs).

use super::*;
use std::collections::BTreeMap;

/// What the disks are.
#[derive(Clone, Copy, PartialEq, Debug)]
enum On {
    /// The system's btrfs on vdb3, /boot on vdb1, and a swap on vdb2.
    Plain,
    /// A second btrfs, with such snapshots too, on vdb2.
    Two,
    /// The system's btrfs in a LUKS container.
    Luks,
    /// The same, and an ext4 on a second disk, vdc.
    Disks,
}

/// How far a restore came on them.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Past {
    Blank,
    Partitioned,
    Assembled,
    Formatted,
    /// The copy began: the lists are there.
    Cut,
    /// It ended, and the boot stage hasn't run.
    Copied,
    /// Only the boot stage ran in this session, on a copy of an earlier one.
    BootAlone,
    /// The boot stage ended, and no list says so yet.
    Booted,
    /// The lists say that the system is complete.
    Listed,
    /// All snapshots are made, and the lists are deleted.
    Ended,
}

/// What this session has to do with that.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Session {
    /// It did it all.
    Same,
    /// The machine has restarted since.
    Later,
    /// The same, and then `--only open` ran.
    Opened,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Up {
    Shut,
    /// The container is open, and nothing is mounted.
    Open,
    Mounted,
}

/// What the system's btrfs shows of its list.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Fine,
    Unread,
    Garbled,
    OtherBackup,
    /// The second btrfs's list says something else.
    Differs,
}

/// What is gone from the disks since.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Gone {
    Nothing,
    Boot,
    /// Vdb2's: the swap's signature, or the second btrfs's.
    Second,
    /// The system's btrfs's signature, or its container's header.
    System,
    Table,
    /// The table, and so the partitions' nodes.
    Nodes,
    /// The second disk's table and nodes.
    OtherDisk,
}

#[derive(Clone, Copy, Debug)]
struct State {
    on: On,
    past: Past,
    session: Session,
    up: Up,
    look: Look,
    gone: Gone,
    /// Of each disk: whether it may be the source machine's own.
    is_own: [bool; 2],
    /// Of each disk: whether --erase names it.
    erase: [bool; 2],
    has_repo: bool,
    is_root: bool,
}

const ERASING: [&str; 3] = ["partition", "assemble", "format"];
const DISKS: [&str; 2] = ["/dev/vdb", "/dev/vdc"];
const TREE: &str = "/mnt/bko-target";

impl State {
    fn is_luks(&self) -> bool {
        matches!(self.on, On::Luks | On::Disks)
    }

    fn disks(&self) -> usize {
        if self.on == On::Disks { 2 } else { 1 }
    }

    /// Whether such a state can be.
    fn can_be(&self) -> bool {
        let s = self;
        let has_btrfs = s.past >= Past::Formatted;
        let has_list = s.past >= Past::Cut && s.past != Past::Ended;
        let is_open = !s.is_luks() || s.up != Up::Shut;
        let is_there = match s.gone {
            Gone::Nothing => true,
            Gone::Second | Gone::Boot => s.past >= Past::Formatted,
            Gone::System => s.past >= Past::Formatted,
            Gone::Table => s.past >= Past::Partitioned,
            Gone::Nodes => s.past >= Past::Partitioned && s.up == Up::Shut,
            Gone::OtherDisk => {
                s.on == On::Disks && s.past >= Past::Partitioned && s.up != Up::Mounted
            }
        };
        is_there
            && (s.past != Past::Assembled || s.is_luks())
            && (s.up != Up::Open || s.is_luks() && s.past >= Past::Assembled)
            && (s.up != Up::Mounted || has_btrfs)
            && (s.look == Look::Fine || has_btrfs && is_open && s.gone != Gone::System)
            && (!matches!(s.look, Look::OtherBackup | Look::Garbled) || has_list)
            && (s.look != Look::OtherBackup || s.has_repo && s.session != Session::Same)
            && (s.look != Look::Differs || s.on == On::Two && s.past == Past::Listed && s.gone != Gone::Second)
            // (After a restart the list of both says what that of a cut copy says.)
            && (s.past != Past::Booted || s.session == Session::Same)
            && (s.past != Past::BootAlone || s.session == Session::Later && s.look != Look::OtherBackup)
            && (s.past != Past::Blank || s.session == Session::Later)
            && (s.session != Session::Opened || has_btrfs && is_open && !s.is_own[0] && !s.is_own[1])
            && (s.on == On::Disks || !s.is_own[1] && !s.erase[1])
            // (This session's marks are for root alone to read.)
            && (s.is_root || s.session == Session::Later && s.past != Past::BootAlone)
    }

    /// Whether the system was complete, and snapshots were still to come.
    fn is_complete(&self) -> bool {
        matches!(self.past, Past::BootAlone | Past::Booted | Past::Listed)
    }

    /// Whether this session's own marks tell how far the restore came.
    fn has_marks(&self) -> bool {
        self.session == Session::Same || self.past == Past::BootAlone
    }

    /// Of each disk: whether a part of what a restore makes is still on it.
    fn traces(&self) -> [bool; 2] {
        let s = self;
        // (Before format only the container is there, on the first disk.)
        let (one, two) = (s.past >= Past::Assembled, s.past >= Past::Formatted);
        [
            one && s.gone != Gone::Nodes,
            s.on == On::Disks && two && s.gone != Gone::OtherDisk,
        ]
    }

    /// Whether each btrfs that had a list can be looked into.
    fn is_seen(&self) -> bool {
        let s = self;
        s.is_root
            && s.past >= Past::Formatted
            && s.look == Look::Fine
            && s.gone != Gone::Nodes
            && (s.gone != Gone::System || s.is_luks())
            && !(s.on == On::Two && s.gone == Gone::Second)
            && !(s.is_luks() && s.up == Up::Shut)
    }

    /// Whether status can't know if a system there is complete.
    fn is_unknown(&self) -> bool {
        let is_any = self.traces().contains(&true) || !self.is_root;
        !self.has_marks() && is_any && !self.is_seen()
    }

    /// The one exception to rule 1: --erase names each disk that has something of a
    /// restore, each of them may be the source machine's own, and the system is closed.
    fn may_be_old(&self) -> bool {
        let of = self.traces();
        let mut all = (0..2).filter(|i| of[*i]);
        self.is_root
            && !self.has_marks()
            && self.is_luks()
            && self.up == Up::Shut
            && of.contains(&true)
            && all.all(|i| self.is_own[i] && self.erase[i])
    }
}

/// A machine for the states of one kind.
struct Machine {
    on: On,
    r: Restore,
    /// What is on each node once all is made.
    images: BTreeMap<&'static str, Vec<u8>>,
    /// The answers of `refuses`.
    asked: BTreeMap<String, Option<String>>,
}

/// V, and an ext4 on /data that is on a disk of its own.
fn with_data_disk(mut v: Value) -> Value {
    let json = |x: &str| crate::json::parse(x).unwrap();
    let moved = |x: &Value| {
        let text = x.compact().replace("/boot", "/data");
        json(&text.replace("vda1", "vdb1").replace(BOOT, DATA))
    };
    let mut disk = v.at(&["storage", "disks", "0"]).unwrap().clone();
    disk.put("name", "vdb");
    let mut table = disk.at(&["partition_table"]).unwrap().clone();
    table.put("disk_signature", "2a2a2a2a");
    disk.put("partition_table", table);
    let part = moved(disk.at(&["partitions", "0"]).unwrap());
    disk.put("partitions", Value::Arr(vec![part]));
    disk.put("boot_code", Value::Null);
    let at = ["storage", "disks"];
    v.at_mut(&at).unwrap().as_array_mut().unwrap().push(disk);
    for key in ["fstab", "backup_sources"] {
        let all = v.at_mut(&["storage", key]).unwrap().as_array_mut().unwrap();
        let its: Vec<_> = { all.iter() }
            .filter(|x| x.compact().contains("/boot"))
            .map(moved)
            .collect();
        all.extend(its);
    }
    v
}

const BOOT: &str = "0b0e2c6e-1111-4222-8333-444455556666";
const DATA: &str = "0da7a0da-1111-4222-8333-444455556666";

impl Machine {
    fn new(on: On, name: &str) -> Self {
        let v = match on {
            On::Plain => chain(),
            On::Two => loop_tests::both(),
            On::Luks => encrypted(),
            On::Disks => with_data_disk(encrypted()),
        };
        let mut r = Restore::new(&format!("sweep-{name}"), chain());
        r.t.file("/dev/mapper/control", "");
        if on == On::Two {
            r.lay = Layout::from_json(v.clone()).unwrap();
            mkfs_leaves(&r.t, &r.lay, &Cmd::new(&["mkfs.btrfs", "/dev/vdb2"]));
        }
        let mut images = BTreeMap::new();
        for node in ["/dev/vdb", "/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
            images.insert(node, std::fs::read(r.t.p(node)).unwrap());
        }
        if matches!(on, On::Luks | On::Disks) {
            let header = crate::probe::luks::sample::luks2(LUKS, "");
            let inside = images.insert("/dev/vdb3", header).unwrap();
            images.insert("/dev/mapper/cryptroot", inside);
        }
        if on == On::Disks {
            let mut table = vec![0u8; 512];
            table[440..444].copy_from_slice(&0x2a2a_2a2au32.to_le_bytes());
            crate::parttable::build::mbr_entry(&mut table, 0, 0, 0x83, 2048, 1_953_792);
            r.t.disk("vdc", "253:32", &table, 512)
                .file("/sys/block/vdc/size", "33554432\n");
            images.insert("/dev/vdc", table);
            let data = crate::probe::ext::sample::image(0, 0, 0, "");
            images.insert(
                "/dev/vdc1",
                super::super::super::tests::with_uuid(data, 1024 + 104, DATA),
            );
        }
        r.lay = Layout::from_json(v).unwrap();
        Self {
            on,
            r,
            images,
            asked: BTreeMap::new(),
        }
    }

    /// Makes S of it.
    fn make(&mut self, s: &State) {
        let r = &mut self.r;
        // The records and marks of an earlier state, and what its run left.
        for e in std::fs::read_dir(r.t.p(RUN_DIR)).unwrap() {
            let at = e.unwrap().path();
            if at.is_dir() && !at.ends_with("btrfs") {
                std::fs::remove_dir_all(at).unwrap();
            } else if !at.is_dir() {
                std::fs::remove_file(at).unwrap();
            }
        }
        // Who the disks are.
        let mut v = r.lay.v.clone();
        for (i, serial) in ["BKOSRC-1", "BKOSRC-2"].iter().enumerate().take(s.disks()) {
            let disk = v.at_mut(&["storage", "disks", &i.to_string()]).unwrap();
            disk.put("serial", *serial);
            let name = ["vdb", "vdc"][i];
            let its = if s.is_own[i] { "" } else { "BKOTGT\n" };
            r.t.file(
                &format!("/sys/block/{name}/device/serial"),
                format!("{its}{}", if its.is_empty() { "" } else { name }),
            );
        }
        r.lay = Layout::from_json(v).unwrap();
        // What is on them, as the restore left it.
        let is_open = s.up != Up::Shut;
        let blank = || vec![0u8; 8192];
        for (node, image) in &self.images {
            let from = match *node {
                "/dev/vdb" | "/dev/vdc" => Past::Partitioned,
                "/dev/vdb3" if s.is_luks() => Past::Assembled,
                _ => Past::Formatted,
            };
            let is_disk = from == Past::Partitioned;
            let is_mapper = node.starts_with("/dev/mapper/");
            if s.past == Past::Blank && !is_disk || is_mapper && !is_open {
                let _ = std::fs::remove_file(r.t.p(node));
            } else if s.past >= from {
                r.t.file(node, image.clone());
            } else {
                r.t.file(node, if is_disk { vec![0u8; 512] } else { blank() });
            }
        }
        let _ = std::fs::remove_file(r.t.p(MOUNTINFO));
        r.t.file(MOUNTINFO, "");
        r.s = Sys::new(r.t.root(), Box::new(FakeRunner::default()), true);
        // This session's records of that.
        let o = opts_of(&self.maps());
        let r = &mut self.r;
        let mapping = crate::load::target::prepare(&r.lay, &o, &r.s).mapping;
        let mark = status::restore_mark_text(&r.lay, &mapping);
        if s.session != Session::Later && s.past >= Past::Partitioned {
            for (path, text) in &mapping.records {
                r.t.file(path, text.as_str());
            }
        }
        let is_same = s.session == Session::Same;
        if s.session == Session::Opened {
            r.t.file(&status::opened_marker(), mark.as_str());
        }
        let boots = is_same && s.past > Past::Copied || s.past == Past::BootAlone;
        for (is_it, marker, text) in [
            (
                is_same && s.past >= Past::Cut,
                status::restore_started_marker(),
                mark.as_str(),
            ),
            (
                is_same && s.past >= Past::Copied,
                status::restore_done_marker(),
                &mark,
            ),
            (boots, status::boot_started_marker(), &mark),
            (boots, status::boot_marker(), ""),
            (
                is_same && s.past == Past::Ended,
                status::snapshots_done_marker(),
                &mark,
            ),
        ] {
            if is_it {
                r.t.file(&marker, text);
            }
        }
        // What happened to them since.
        match s.gone {
            Gone::Nothing => {}
            Gone::Boot => gone(r, "/dev/vdb1"),
            Gone::Second => gone(r, "/dev/vdb2"),
            Gone::System => gone(r, "/dev/vdb3"),
            Gone::Table | Gone::Nodes => {
                r.t.file("/dev/vdb", vec![0u8; 512]);
            }
            Gone::OtherDisk => {
                r.t.file("/dev/vdc", vec![0u8; 512]);
                std::fs::remove_file(r.t.p("/dev/vdc1")).unwrap();
            }
        }
        if s.gone == Gone::Nodes {
            for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
                std::fs::remove_file(r.t.p(node)).unwrap();
            }
        }
        // What is mounted, and the system's files there.
        if s.up == Up::Mounted {
            let more = match s.on {
                On::Two => format!("41 36 253:18 / {TREE}/srv rw,relatime - btrfs /dev/vdb2 rw\n"),
                On::Disks => {
                    format!("41 36 253:33 / {TREE}/data rw,relatime - ext4 /dev/vdc1 rw\n")
                }
                _ => String::new(),
            };
            r.t.file(MOUNTINFO, format!("{MOUNTS}{more}"));
        }
        for f in ["fstab", "os-release"] {
            let _ = std::fs::remove_file(r.t.p(&format!("{TREE}/etc/{f}")));
        }
        if s.up == Up::Mounted && s.past >= Past::Cut {
            files(r);
        }
        // The lists.
        let text = |booted| list("1a2b3c4d", booted, &["@s/1"]);
        let its = match s.past {
            Past::Cut | Past::Copied | Past::BootAlone | Past::Booted => text(false),
            Past::Listed => text(true),
            _ => String::new(),
        };
        let first = match s.look {
            Look::Fine | Look::Differs => Some(its.clone()),
            Look::Unread => None,
            Look::Garbled => Some("x\n".into()),
            Look::OtherBackup => Some(its.replace("1a2b3c4d", "99999999")),
        };
        let second = if s.look == Look::Differs {
            text(false)
        } else {
            its
        };
        let mut runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.12.0+backotter.4\n",
        );
        let first_on = if s.is_luks() {
            "/dev/mapper/cryptroot"
        } else {
            "/dev/vdb3"
        };
        for (dev, text) in [(first_on, first), ("/dev/vdb2", Some(second))] {
            if let Some(text) = text {
                runner = runner.with(&format!("unshare -m sh -c {PRINT_LIST} sh {dev}"), &text);
            }
        }
        r.s = Sys::new(r.t.root(), Box::new(runner), s.is_root);
    }

    fn maps(&self) -> Vec<&'static str> {
        let all = ["--map", "vda=vdb", "--map", "vdb=vdc"];
        all[..if self.on == On::Disks { 4 } else { 2 }].to_vec()
    }

    /// The command line of S for STAGE, which gets what it needs.
    fn args(&self, s: &State, stage: &str) -> Vec<&'static str> {
        let mut a = self.maps();
        if s.has_repo || stage != "status" {
            a.extend(REPO);
        }
        if s.is_luks() {
            a.extend(KEY);
        }
        for i in 0..s.disks() {
            // (Each stage that wipes wants --erase for what isn't blank.)
            if s.erase[i] || ERASING.contains(&stage) {
                a.extend(["--erase", DISKS[i]]);
            }
        }
        a
    }

    /// Whether load refuses to begin STAGE in S, and why.  (It is run up to its first
    /// command, once for all states that differ only in what that run doesn't get or ask.)
    fn refuses(&mut self, s: &State, stage: &'static str, is_json: bool) -> Option<String> {
        let mut a = self.args(s, stage);
        a.extend(["--commit", "--only", stage]);
        a.extend(is_json.then_some("--json"));
        let key = format!(
            "{a:?} {:?}",
            (s.past, s.session, s.up, s.look, s.gone, s.is_own)
        );
        if let Some(known) = self.asked.get(&key) {
            return known.clone();
        }
        self.make(s);
        let begun = std::cell::Cell::new(false);
        let step: Step<'_> = &|_, _, _, _, _| {
            begun.set(true);
            Err(StepFail::of_text("enough".into()))
        };
        let stages = opts_of(&a).stages();
        let (code, _, err) = events_with(&self.r.lay, &a, &self.r.s, &stages, step, &|| false);
        let said = (code != EXIT_OK && !begun.get()).then_some(err);
        self.asked.insert(key, said.clone());
        said
    }
}

/// After a restart, a system in a closed container on vdb whose snapshots are to come;
/// the second disk, vdc, has lost its table.  `IS_OWN`: as `State` has it.
pub(super) fn two_disks_closed(is_own: [bool; 2]) -> Restore {
    let mut m = Machine::new(On::Disks, if is_own[0] { "two-own" } else { "two-others" });
    m.make(&State {
        on: On::Disks,
        past: Past::Listed,
        session: Session::Later,
        up: Up::Shut,
        look: Look::Fine,
        gone: Gone::OtherDisk,
        is_own,
        erase: [false, false],
        has_repo: true,
        is_root: true,
    });
    m.r
}

/// What is wrong with what status says in S.
fn wrongs(m: &mut Machine, s: &State) -> Vec<String> {
    m.make(s);
    let a = [&m.args(s, "status")[..], &["--only", "status"]].concat();
    let text = status::run(&m.r.lay, &opts_of(&a), &m.r.s).1;
    let o = opts_of(&[&a[..], &["--json"]].concat());
    let v = crate::json::parse(&status::json_run(&m.r.lay, &o, &m.r.s).1).unwrap();
    let mut out = Vec::new();
    let mut wrong = |is_wrong: bool, what: String| {
        if is_wrong {
            out.push(format!("{what}\n{s:?}\n{text}{}\n", v.compact()));
        }
    };
    let next = text.lines().last().and_then(|l| l.strip_prefix("next: "));
    let next = next.unwrap_or_else(|| panic!("{s:?}: {text}"));
    let is_end = next == "nothing; every stage is done";
    let next = Some(next).filter(|x| !x.starts_with("nothing"));
    let erases = next.is_some_and(|x| ERASING.contains(&x));
    let careful = text.lines().find(|l| l.starts_with(CAREFUL));
    let kept = text.contains(KEPT);
    let why = v.at(&["resume", "why"]).unwrap().compact();
    let goes: Vec<&str> = v
        .at(&["resume", "stages"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();

    wrong(
        v.get_str("next") != next,
        "the two modes name two stages".into(),
    );
    wrong(
        careful.is_some() != v.get_str("doubt").is_some(),
        "only one mode is in doubt".into(),
    );
    wrong(
        kept != why.contains(KEPT),
        "only one mode says what not to run".into(),
    );
    wrong(
        v.get_bool("all_done") != Some(is_end),
        "only one mode says that all is done".into(),
    );
    wrong(
        careful.is_some() && COPIES.iter().any(|x| text.contains(x)),
        "another line says to copy".into(),
    );

    // RULE 1.
    let is_told = s.traces().contains(&true) || s.has_marks();
    let is_warned = careful.is_some_and(|l| l.contains("the partition stage erases it"));
    let is_exception = next == Some("partition") && s.may_be_old() && is_warned;
    if s.is_complete() && is_told {
        wrong(
            erases && !is_exception,
            "RULE 1: a stage that erases a complete system".into(),
        );
        wrong(
            goes.iter().any(|x| ERASING.contains(x)),
            "RULE 1: Go on erases it".into(),
        );
        let advises = text.contains("--through close") && !kept && careful.is_none();
        let is_erased = s.erase.contains(&true);
        wrong(
            is_erased && advises,
            "RULE 1: --through with --erase".into(),
        );
        // What is missing is said, and how to go on.
        let lacks = s.gone != Gone::Nothing && s.is_root;
        wrong(
            lacks && !kept && !is_exception,
            "RULE 1: nothing is said of what is gone".into(),
        );
        wrong(
            !lacks && kept,
            "RULE 1: something is said to be gone".into(),
        );
        let can_tell = s.has_marks() || s.is_seen();
        let copies = goes.iter().any(|x| ["restore", "boot"].contains(x));
        wrong(
            can_tell && copies,
            "Go on restores over a complete system".into(),
        );
    }
    wrong(
        !s.is_root && erases,
        "RULE 1: it can't see what it erases".into(),
    );

    // RULE 2.
    let goes_over = next == Some("restore") || next == Some("boot");
    let is_unlisted = s.past == Past::Ended && !s.has_marks();
    wrong(
        goes_over && (s.is_unknown() || is_unlisted) && careful.is_none(),
        "RULE 2: no word of the doubt".into(),
    );
    wrong(
        is_end && !(s.past == Past::Ended && s.session == Session::Same),
        "not every stage is done".into(),
    );
    let is_known = s.has_marks() && s.look != Look::OtherBackup
        || s.is_seen() && matches!(s.past, Past::Cut | Past::Copied | Past::Listed);
    wrong(
        is_known && s.is_root && careful.is_some(),
        "it is in doubt of what it can see".into(),
    );

    // A first restore.
    if s.is_root && s.past <= Past::Partitioned {
        wrong(
            careful.is_some() || kept,
            "a first restore is warned".into(),
        );
        wrong(!erases, "a first restore isn't begun".into());
    }

    // A way to go on.
    let ways = ["--only open", "--only mount", "Run status as root"];
    wrong(
        next.is_none() && !is_end && !ways.iter().any(|x| text.contains(x)),
        "no way on".into(),
    );
    let ends = s.past == Past::Ended && s.session == Session::Same;
    wrong(
        next == Some("close") && !ends && !kept,
        "close alone leads nowhere".into(),
    );
    wrong(
        goes.is_empty() && why == "[]" && !is_end,
        "no Go on, and no reason".into(),
    );

    // What is named can be run.
    let stage = { Stage::WRITING.iter() }
        .map(|x| x.name())
        .chain(["open"])
        .find(|x| Some(*x) == next);
    if let (Some(stage), true) = (stage, s.is_root) {
        let said = m.refuses(s, stage, false);
        wrong(
            said.is_some(),
            format!("load refuses {stage}: {}", said.unwrap_or_default()),
        );
    }
    let first = { Stage::WRITING.iter() }
        .map(|x| x.name())
        .chain(["open"])
        .find(|x| goes.first() == Some(x));
    if let (Some(stage), true) = (first, s.is_root) {
        let said = m.refuses(s, stage, true);
        wrong(
            said.is_some(),
            format!(
                "load --json refuses Go on's {stage}: {}",
                said.unwrap_or_default()
            ),
        );
    }
    out
}

/// Every state of ON.
fn states(on: On) -> Vec<State> {
    use Past::{
        Assembled, Blank, BootAlone, Booted, Copied, Cut, Ended, Formatted, Listed, Partitioned,
    };
    let pasts = [
        Blank,
        Partitioned,
        Assembled,
        Formatted,
        Cut,
        Copied,
        BootAlone,
        Booted,
        Listed,
        Ended,
    ];
    let looks = [
        Look::Fine,
        Look::Unread,
        Look::Garbled,
        Look::OtherBackup,
        Look::Differs,
    ];
    let gones = [
        Gone::Nothing,
        Gone::Boot,
        Gone::Second,
        Gone::System,
        Gone::Table,
        Gone::Nodes,
        Gone::OtherDisk,
    ];
    let sessions = [Session::Same, Session::Later, Session::Opened];
    let both = [[false, false], [true, false], [false, true], [true, true]];
    let mut out = Vec::new();
    for past in pasts {
        for session in sessions {
            for up in [Up::Shut, Up::Open, Up::Mounted] {
                for look in looks {
                    for gone in gones {
                        for (is_own, erase) in both.iter().flat_map(|a| both.map(|b| (*a, b))) {
                            for (has_repo, is_root) in [(true, true), (false, true), (true, false)]
                            {
                                out.push(State {
                                    on,
                                    past,
                                    session,
                                    up,
                                    look,
                                    gone,
                                    is_own,
                                    erase,
                                    has_repo,
                                    is_root,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    out.retain(State::can_be);
    out
}

/// Whether S is in the normal suite's sweep.  What seldom matters together is varied
/// one at a time there; `every_state` has all.
fn is_quick(s: &State) -> bool {
    let is_bare = s.is_own == [false, false] && s.erase == [false, false];
    let is_usual = s.has_repo && s.is_root;
    // (Like another state: a copy that ended is one that was cut off but for boot, and on
    // plain partitions the swap is as /boot.)
    let is_twin = s.past == Past::Copied && s.session != Session::Same
        || s.gone == Gone::Second && s.on != On::Two
        || s.up == Up::Open && s.session == Session::Same;
    let is_looked_at = matches!(
        s.past,
        Past::Cut | Past::BootAlone | Past::Listed | Past::Ended
    );
    let may_look = s.look == Look::Fine
        || is_bare
            && is_looked_at
            && s.session == Session::Later
            && matches!(s.gone, Gone::Nothing | Gone::Boot);
    // Whose disk it is, and --erase.
    let is_named = is_bare
        || s.session == Session::Later
            && is_usual
            && s.up != Up::Open
            && matches!(
                s.past,
                Past::Blank | Past::Partitioned | Past::Assembled | Past::Cut | Past::Listed
            )
            && matches!(
                s.gone,
                Gone::Nothing | Gone::System | Gone::Nodes | Gone::OtherDisk
            );
    // Two disks are as one, but for what only one of them has lost or --erase names.
    let is_apart = s.on != On::Disks
        || s.up == Up::Shut
            && is_usual
            && matches!(s.past, Past::Partitioned | Past::Listed)
            && matches!(s.gone, Gone::Nothing | Gone::System | Gone::OtherDisk);
    let is_asked =
        is_usual || s.look == Look::Fine && matches!(s.gone, Gone::Nothing | Gone::System);
    !is_twin && may_look && is_named && is_apart && is_asked
}

fn sweep(on: On, name: &str, is_wanted: fn(&State) -> bool) {
    let mut m = Machine::new(on, name);
    let mut all = states(on);
    all.retain(is_wanted);
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in &all {
        for w in wrongs(&mut m, s) {
            let (what, more) = w.split_once('\n').unwrap();
            found.entry(what.into()).or_default().push(more.into());
        }
    }
    let n: usize = found.values().map(Vec::len).sum();
    let text: String = { found.iter() }
        .map(|(what, all)| format!("== {} times: {what}\n{}\n", all.len(), all[0]))
        .collect();
    println!("{on:?}: {} states", all.len());
    assert!(n == 0, "{} states, {n} faults\n{text}", all.len());
}

#[test]
fn on_plain_partitions() {
    sweep(On::Plain, "plain", is_quick);
}

#[test]
fn on_two_btrfs() {
    sweep(On::Two, "two", is_quick);
}

#[test]
fn in_a_container() {
    sweep(On::Luks, "luks", is_quick);
}

#[test]
fn on_two_disks() {
    sweep(On::Disks, "disks", is_quick);
}

/// Each state there is, in some minutes: `cargo test -- --ignored every_state`.
#[test]
#[ignore = "takes minutes"]
fn every_state() {
    std::thread::scope(|all| {
        for on in [On::Plain, On::Two, On::Luks, On::Disks] {
            all.spawn(move || sweep(on, &format!("every-{on:?}"), |_| true));
        }
    });
}
