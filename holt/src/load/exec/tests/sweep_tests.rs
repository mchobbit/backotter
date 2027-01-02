//! What status advises in every state that a restore with snapshots of their own stage
//! can be left in.  Each state is built from facts: how far a restore came, in which
//! session, what is open, what is gone, and how status is asked.  A session's marks are
//! those that load's own stages leave, run here with a stand-in for their commands.  What
//! status should say comes from those facts, never from the code that decides it
//! (load/found.rs).

use super::*;
use std::collections::BTreeMap;
use std::rc::Rc;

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
    /// The partition stage had wiped the disks when it failed.
    Wiped,
    Partitioned,
    Assembled,
    /// The format stage failed as it came to a btrfs.
    HalfFormatted,
    Formatted,
    /// The copy began: the lists are there.
    Cut,
    /// It ended, and the boot stage hasn't run.
    Copied,
    /// On a complete system of an earlier session's only the boot stage ran in this one,
    /// and failed.
    BootCut,
    /// The same, and it ended.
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
    /// It did it all, after it had restored the same and run its boot stage (in text
    /// mode, where the partition stage leaves more marks).
    Again,
    /// The machine had restarted after the partition stage; this session did the rest.
    Rest,
    /// It did it all; the containers were closed, and then `--only open` ran.
    Reopened,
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
    /// It is fine, and status is asked for another backup.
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
        let is_half = matches!(s.past, Past::Wiped | Past::HalfFormatted);
        let is_there = match s.gone {
            Gone::Nothing => true,
            Gone::Second | Gone::Boot | Gone::System => has_btrfs,
            Gone::Table => s.past >= Past::Partitioned && !is_half,
            Gone::Nodes => s.past >= Past::Partitioned && !is_half && s.up == Up::Shut,
            Gone::OtherDisk => {
                s.on == On::Disks && s.past >= Past::Partitioned && !is_half && s.up != Up::Mounted
            }
        };
        let is_alone = matches!(s.past, Past::BootAlone | Past::BootCut);
        let is_earlier = matches!(s.session, Session::Later | Session::Opened);
        let can_be = match s.session {
            Session::Same => s.past > Past::Blank,
            Session::Again => s.past > Past::Blank && s.past <= Past::Formatted,
            Session::Rest => s.past > Past::Partitioned,
            Session::Reopened => s.past >= Past::Assembled && !is_half && is_open,
            Session::Later => s.past != Past::Wiped,
            Session::Opened => has_btrfs && is_open && !s.is_own[0] && !s.is_own[1],
        };
        can_be
            && is_there
            && (!is_alone || is_earlier)
            && (s.past != Past::Assembled || s.is_luks())
            && (s.up != Up::Open || s.is_luks() && s.past >= Past::Assembled)
            && (s.up != Up::Mounted || has_btrfs)
            && (matches!(s.look, Look::Fine | Look::OtherBackup)
                || has_btrfs && is_open && s.gone != Gone::System)
            && (!matches!(s.look, Look::OtherBackup | Look::Garbled) || has_list)
            && (s.look != Look::OtherBackup || s.has_repo)
            && (s.look != Look::Differs || s.on == On::Two && s.past == Past::Listed && s.gone != Gone::Second)
            && (s.on == On::Disks || !s.is_own[1] && !s.erase[1])
            // (This session's marks are for root alone to read.)
            && (s.is_root || s.session == Session::Later && !is_alone)
    }

    /// Whether the system was complete, and snapshots were still to come.
    fn is_complete(&self) -> bool {
        matches!(
            self.past,
            Past::BootAlone | Past::BootCut | Past::Booted | Past::Listed
        )
    }

    /// Whether this session's own marks tell how far the restore came.
    fn has_marks(&self) -> bool {
        !matches!(self.session, Session::Later | Session::Opened) || self.past == Past::BootAlone
    }

    /// Whether all there is is of this session's restore, which hasn't begun to copy.
    fn is_first(&self) -> bool {
        self.past <= Past::Partitioned || self.has_marks() && self.past <= Past::Formatted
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

    /// Whether what each list says is that the system is complete.
    fn is_told(&self) -> bool {
        self.is_seen() && self.past == Past::Listed
    }

    /// Whether a list can be seen there, readable or not.
    fn shows_list(&self) -> bool {
        let s = self;
        let first = s.look != Look::Unread
            && (s.gone != Gone::System || s.is_luks())
            && (!s.is_luks() || s.up != Up::Shut);
        s.past >= Past::Cut
            && s.past != Past::Ended
            && s.gone != Gone::Nodes
            && (first || s.on == On::Two && s.gone != Gone::Second)
    }

    /// Whether status can't know if a system there is complete.  (A list says the same of
    /// a copy that was cut short and of a boot stage that ended just before a restart.)
    fn is_unknown(&self) -> bool {
        let is_any = self.traces().contains(&true) || !self.is_root;
        let tells = self.is_told() || self.is_seen() && !self.shows_list();
        !self.has_marks() && is_any && !tells
    }

    /// The one exception to rule 1: no list shows that a restore was there, and --erase
    /// names the disk the system belongs on and each that has something of a restore, and
    /// each of them may be the source machine's own.
    fn may_be_old(&self) -> bool {
        let of = self.traces();
        self.is_root
            && !self.has_marks()
            && self.past != Past::BootCut
            && of.contains(&true)
            && !self.shows_list()
            && (0..2).all(|i| !(i == 0 || of[i]) || self.is_own[i] && self.erase[i])
    }
}

/// What load's stages left: the files in `RUN_DIR`, and what each node holds (None: it
/// isn't there).
struct Made {
    run: Vec<(String, Vec<u8>)>,
    nodes: Vec<(&'static str, Option<Vec<u8>>)>,
}

/// A machine for the states of one kind.
struct Machine {
    on: On,
    r: Restore,
    /// What is on each node once all is made.
    images: BTreeMap<&'static str, Vec<u8>>,
    /// The answers of `refuses`.
    asked: BTreeMap<String, Option<String>>,
    /// What the assemble stage opens holds what it held before, as an array's or a
    /// volume's may that lie where they lay.
    keeps: bool,
    /// Those of `made`.
    made: BTreeMap<String, Rc<Made>>,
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
            keeps: false,
            made: BTreeMap::new(),
        }
    }

    /// No record or mark of an earlier state is there, nor what its run left.
    fn forget(&self) {
        let r = &self.r;
        for e in std::fs::read_dir(r.t.p(RUN_DIR)).unwrap() {
            let at = e.unwrap().path();
            if at.is_dir() && !at.ends_with("btrfs") {
                std::fs::remove_dir_all(at).unwrap();
            } else if !at.is_dir() {
                std::fs::remove_file(at).unwrap();
            }
        }
        r.t.file(MOUNTINFO, "");
        for f in ["fstab", "os-release"] {
            let _ = std::fs::remove_file(r.t.p(&format!("{TREE}/etc/{f}")));
        }
    }

    /// The disks are S's, and have what PAST left on them; IS_OPEN: the container is.
    fn put(&mut self, s: &State, past: Past, is_open: bool) {
        let r = &mut self.r;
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
        let blank = || vec![0u8; 8192];
        for (node, image) in &self.images {
            let from = match *node {
                "/dev/vdb" | "/dev/vdc" => Past::Partitioned,
                "/dev/vdb3" if s.is_luks() => Past::Assembled,
                _ => Past::Formatted,
            };
            let is_disk = from == Past::Partitioned;
            let is_mapper = node.starts_with("/dev/mapper/");
            if past == Past::Blank && !is_disk || is_mapper && !is_open {
                let _ = std::fs::remove_file(r.t.p(node));
            } else if past >= from {
                r.t.file(node, image.clone());
            } else {
                r.t.file(node, if is_disk { vec![0u8; 512] } else { blank() });
            }
        }
    }

    /// What is mounted in S, all of the tree.
    fn mounts(&self) {
        let more = match self.on {
            On::Two => format!("41 36 253:18 / {TREE}/srv rw,relatime - btrfs /dev/vdb2 rw\n"),
            On::Disks => format!("41 36 253:33 / {TREE}/data rw,relatime - ext4 /dev/vdc1 rw\n"),
            _ => String::new(),
        };
        self.r.t.file(MOUNTINFO, format!("{MOUNTS}{more}"));
    }

    /// The machine's commands: each btrfs's list is LISTS's, None: it can't be read.
    fn lists(&mut self, lists: [Option<String>; 2], is_root: bool) {
        let first_on = if matches!(self.on, On::Luks | On::Disks) {
            "/dev/mapper/cryptroot"
        } else {
            "/dev/vdb3"
        };
        let mut runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.12.0+backotter.4\n",
        );
        for (dev, text) in [first_on, "/dev/vdb2"].iter().zip(lists) {
            if let Some(text) = text {
                runner = runner.with(&format!("unshare -m sh -c {PRINT_LIST} sh {dev}"), &text);
            }
        }
        self.r.s = Sys::new(self.r.t.root(), Box::new(runner), is_root);
    }

    /// Runs STAGE as S's session did, with a stand-in for its commands: the first with
    /// FAILS in it fails.
    fn run(&mut self, s: &State, stage: Stage, fails: Option<&str>) {
        // (The backup that is there is the one that this session restored.)
        let s = State {
            look: Look::Fine,
            ..*s
        };
        let mut a = self.args(&s, stage.name());
        a.extend(["--commit", "--only", stage.name()]);
        let has_failed = std::cell::Cell::new(false);
        let step: Step<'_> = &|c, _, _, _, _| {
            let (t, text) = (&self.r.t, c.shell());
            match stage {
                Stage::Partition => {
                    for (node, image) in &self.images {
                        match *node {
                            // (It writes the table last.)
                            "/dev/vdb" | "/dev/vdc" if fails.is_some() => {
                                t.file(node, vec![0u8; 512])
                            }
                            "/dev/vdb" | "/dev/vdc" => t.file(node, image.clone()),
                            "/dev/mapper/cryptroot" => continue,
                            _ => t.file(node, vec![0u8; 8192]),
                        };
                    }
                }
                Stage::Assemble if s.is_luks() => {
                    t.file("/dev/vdb3", self.images["/dev/vdb3"].clone());
                    let inside = self.images["/dev/mapper/cryptroot"].clone();
                    let inside = if self.keeps { inside } else { vec![0u8; 8192] };
                    t.file("/dev/mapper/cryptroot", inside);
                }
                Stage::Mount => self.mounts(),
                Stage::Restore => files(&self.r),
                _ => {}
            }
            if fails.is_some_and(|x| text.contains(x)) {
                has_failed.set(true);
                return Err(StepFail::of_text("no such luck".into()));
            }
            let tool = c.argv.first().map_or("", String::as_str);
            if stage == Stage::Format && tool.starts_with("mk") {
                let is_it = |node: &&&str| c.argv.iter().any(|a| a == **node);
                if let Some(node) = self.images.keys().find(is_it) {
                    t.file(node, self.images[node].clone());
                }
            }
            Ok(Vec::new())
        };
        let o = opts_of(&a);
        let (code, _, err) = events_with(&self.r.lay, &a, &self.r.s, &o.stages(), step, &|| false);
        assert_eq!(code == EXIT_OK, fails.is_none(), "{stage:?} {s:?}: {err}");
        assert_eq!(has_failed.get(), fails.is_some(), "{stage:?} {s:?}: {err}");
    }

    /// What load's own stages, run one by one, leave of S's past and session.
    fn made(&mut self, s: &State) -> Rc<Made> {
        let key = format!("{:?}", (s.past, s.session, s.is_own));
        if let Some(known) = self.made.get(&key) {
            return known.clone();
        }
        // (The fewest options that the stages need.)
        let s = State {
            erase: [false, false],
            ..*s
        };
        let past = s.past;
        let is_alone = matches!(past, Past::BootAlone | Past::BootCut);
        self.forget();
        let all = [
            (Stage::Partition, Past::Partitioned),
            (Stage::Assemble, Past::Assembled),
            (Stage::Format, Past::Formatted),
            (Stage::Mount, Past::Cut),
            (Stage::Restore, Past::Copied),
            (Stage::Boot, Past::Booted),
        ];
        let not_yet = || list("1a2b3c4d", false, &["@s/1"]);
        self.put(&s, Past::Blank, false);
        self.lists([Some(not_yet()), Some(not_yet())], true);
        let mut from = Stage::Partition;
        match s.session {
            Session::Again => {
                // (A disk with partitions has their nodes.)
                self.put(&s, Past::Partitioned, false);
                for (stage, _) in all {
                    self.run(&s, stage, None);
                }
                self.r.t.file(MOUNTINFO, "");
                let _ = std::fs::remove_file(self.r.t.p("/dev/mapper/cryptroot"));
            }
            Session::Rest => {
                self.put(&s, Past::Partitioned, false);
                from = Stage::Assemble;
            }
            Session::Later | Session::Opened => {
                self.put(&s, past, s.session == Session::Later);
                if s.session == Session::Opened {
                    self.open(&s);
                }
                if is_alone {
                    self.mounts();
                    files(&self.r);
                    let fails = (past == Past::BootCut).then_some("grub-install");
                    self.run(&s, Stage::Boot, fails);
                }
            }
            _ => {}
        }
        for (stage, to) in all.iter().filter(|(x, _)| *x >= from) {
            if matches!(s.session, Session::Later | Session::Opened) {
                break;
            }
            match (stage, past) {
                (Stage::Partition, Past::Wiped) => {
                    self.run(&s, *stage, Some("vdb"));
                    break;
                }
                (Stage::Format, Past::HalfFormatted) => {
                    self.run(&s, *stage, Some("mkfs.btrfs"));
                    break;
                }
                (Stage::Restore, Past::Cut) => {
                    self.run(&s, *stage, Some("/srv/r"));
                    break;
                }
                _ if past >= *to => self.run(&s, *stage, None),
                _ => break,
            }
        }
        if s.session == Session::Reopened {
            self.r.t.file(MOUNTINFO, "");
            self.open(&s);
        }
        if s.past == Past::Ended && s.session != Session::Later && s.session != Session::Opened {
            let o = opts_of(&self.maps());
            let mapping = crate::load::target::prepare(&self.r.lay, &o, &self.r.s).mapping;
            let mark = status::restore_mark_text(&self.r.lay, &mapping);
            self.r.t.file(&status::snapshots_done_marker(), mark);
        }
        let read = |node: &&'static str| (*node, std::fs::read(self.r.t.p(node)).ok());
        let mut run = Vec::new();
        files_in(&self.r.t.p(RUN_DIR), RUN_DIR, &mut run);
        let made = Rc::new(Made {
            run,
            nodes: self.images.keys().map(read).collect(),
        });
        self.made.insert(key, made.clone());
        made
    }

    /// The container is closed, and `--only open` opens it again.
    fn open(&mut self, s: &State) {
        let node = self.r.t.p("/dev/mapper/cryptroot");
        let inside = std::fs::read(&node).ok();
        let inside = inside.or_else(|| {
            let is_made = s.past >= Past::Formatted;
            is_made.then(|| self.images.get("/dev/mapper/cryptroot").cloned())?
        });
        let _ = std::fs::remove_file(&node);
        let mut a = self.args(s, "open");
        a.extend(["--commit", "--only", "open"]);
        let step: Step<'_> = &|c, _, _, _, _| {
            if let Some(inside) = inside
                .as_ref()
                .filter(|_| c.shell().contains("cryptsetup open"))
            {
                self.r.t.file("/dev/mapper/cryptroot", inside.clone());
            }
            Ok(Vec::new())
        };
        let o = opts_of(&a);
        let (code, _, err) = events_with(&self.r.lay, &a, &self.r.s, &o.stages(), step, &|| false);
        assert_eq!(code, EXIT_OK, "{s:?}: {err}");
    }

    /// Makes S of it.
    fn make(&mut self, s: &State) {
        let made = self.made(s);
        self.forget();
        let is_open = s.up != Up::Shut;
        self.put(s, s.past, is_open);
        for (path, bytes) in &made.run {
            self.r.t.file(path, bytes.clone());
        }
        for (node, bytes) in &made.nodes {
            let is_shut = node.starts_with("/dev/mapper/") && !is_open;
            match bytes.as_ref().filter(|_| !is_shut) {
                Some(bytes) => _ = self.r.t.file(node, bytes.clone()),
                None => _ = std::fs::remove_file(self.r.t.p(node)),
            }
        }
        let r = &self.r;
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
            self.mounts();
            if s.past >= Past::Cut {
                files(r);
            }
        }
        // The lists.
        let text = |booted| list("1a2b3c4d", booted, &["@s/1"]);
        let its = match s.past {
            Past::Listed => text(true),
            Past::Ended => String::new(),
            past if past >= Past::Cut => text(false),
            _ => String::new(),
        };
        let first = match s.look {
            Look::Fine | Look::Differs | Look::OtherBackup => Some(its.clone()),
            Look::Unread => None,
            Look::Garbled => Some("x\n".into()),
        };
        let second = if s.look == Look::Differs {
            text(false)
        } else {
            its
        };
        self.lists([first, Some(second)], s.is_root);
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
        if s.look == Look::OtherBackup {
            a.pop();
            a.push("99999999");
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

/// The files in DIR and below, but for the bench's own and the logs, by their paths
/// under AT.
fn files_in(dir: &std::path::Path, at: &str, out: &mut Vec<(String, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        let at = format!("{at}/{name}");
        if !path.is_dir() {
            out.push((at, std::fs::read(&path).unwrap()));
        } else if name != "btrfs" && name != "log" {
            files_in(&path, &at, out);
        }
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

/// In the session that restored it, a mounted system whose boot stage ended.
pub(super) fn restored_here() -> Restore {
    let mut m = Machine::new(On::Plain, "restored-here");
    m.make(&State {
        on: On::Plain,
        past: Past::Booted,
        session: Session::Same,
        up: Up::Mounted,
        look: Look::Fine,
        gone: Gone::Nothing,
        is_own: [false, false],
        erase: [false, false],
        has_repo: true,
        is_root: true,
    });
    m.r
}

/// This session made the partitions and the container anew over a system whose snapshots
/// were to come, and in it what was there before shows again, its list too.
pub(super) fn assembled_over() -> Restore {
    let mut m = Machine::new(On::Luks, "assembled-over");
    let s = State {
        on: On::Luks,
        past: Past::Listed,
        session: Session::Later,
        up: Up::Shut,
        look: Look::Fine,
        gone: Gone::Nothing,
        is_own: [false, false],
        erase: [true, false],
        has_repo: true,
        is_root: true,
    };
    m.make(&s);
    m.keeps = true;
    m.run(&s, Stage::Partition, None);
    m.run(&s, Stage::Assemble, None);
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
        let can_tell = s.has_marks() || s.is_told() || s.past == Past::BootCut;
        let copies = goes.iter().any(|x| ["restore", "boot"].contains(x));
        wrong(
            copies && (can_tell || careful.is_none()),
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
    let is_other = s.look == Look::OtherBackup;
    let is_over = s.is_unknown() || is_unlisted || is_other && s.is_complete();
    wrong(
        goes_over && is_over && careful.is_none(),
        "RULE 2: no word of the doubt".into(),
    );
    wrong(
        is_end && !(s.past == Past::Ended && s.has_marks()),
        "not every stage is done".into(),
    );
    let is_known = s.has_marks() && !is_other || s.is_told();
    wrong(
        is_known && s.is_root && careful.is_some(),
        "it is in doubt of what it can see".into(),
    );

    // A first restore.
    if s.is_root && s.is_first() {
        wrong(
            careful.is_some() || kept,
            "a first restore is warned".into(),
        );
        let begins = s.past <= Past::Partitioned;
        wrong(
            next.is_none() || next == Some("close") || begins && !erases,
            "a first restore can't go on".into(),
        );
    }
    // One in place: what is there may be the source machine's own.
    wrong(
        s.may_be_old() && next != Some("partition"),
        "a restore in place can't go on".into(),
    );

    // A way to go on.
    let ways = ["--only open", "--only mount", "Run status as root"];
    wrong(
        next.is_none() && !is_end && !ways.iter().any(|x| text.contains(x)),
        "no way on".into(),
    );
    let ends = s.past == Past::Ended && s.has_marks();
    wrong(
        next == Some("close") && !ends && !kept,
        "close alone leads nowhere".into(),
    );
    wrong(
        goes.is_empty() && why == "[]" && !is_end,
        "no Go on, and no reason".into(),
    );

    // What is named can be run.  (But no copy goes over this session's own of another
    // backup, and load says so.)
    let is_wrong = |said: &String| !(is_other && s.has_marks() && said.contains("1a2b3c4d"));
    let stage = { Stage::WRITING.iter() }
        .map(|x| x.name())
        .chain(["open"])
        .find(|x| Some(*x) == next);
    if let (Some(stage), true) = (stage, s.is_root) {
        let said = m.refuses(s, stage, false).filter(is_wrong);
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
        Assembled, Blank, BootAlone, BootCut, Booted, Copied, Cut, Ended, Formatted, HalfFormatted,
        Listed, Partitioned, Wiped,
    };
    let pasts = [
        Blank,
        Wiped,
        Partitioned,
        Assembled,
        HalfFormatted,
        Formatted,
        Cut,
        Copied,
        BootCut,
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
    let sessions = [
        Session::Same,
        Session::Again,
        Session::Rest,
        Session::Reopened,
        Session::Later,
        Session::Opened,
    ];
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
    let is_earlier = matches!(s.session, Session::Later | Session::Opened);
    // (Like another state: on plain partitions the swap is as /boot; after a restart a
    // copy that ended is one that was cut short; and a session that went on after a
    // restart, or opened its own, is like any once it has copied.)
    let is_twin = s.past == Past::Copied && is_earlier
        || s.gone == Gone::Second && s.on != On::Two
        || s.up == Up::Open && s.session == Session::Same
        || matches!(s.session, Session::Rest | Session::Reopened)
            && s.past > Past::Formatted
            && s.past != Past::Booted;
    let is_looked_at = matches!(
        s.past,
        Past::Cut | Past::BootCut | Past::BootAlone | Past::Booted | Past::Listed | Past::Ended
    );
    let may_look = s.look == Look::Fine
        || s.look == Look::OtherBackup && s.past == Past::Booted && is_usual && !is_earlier
        || is_bare
            && is_looked_at
            && s.session == Session::Later
            && matches!(s.gone, Gone::Nothing | Gone::Boot);
    // Whose disk it is, and --erase.
    let is_named = is_bare
        || (s.session == Session::Later || s.session == Session::Rest && s.past == Past::Booted)
            && (is_usual || !s.is_root)
            && s.up != Up::Open
            && matches!(
                s.past,
                Past::Blank
                    | Past::BootCut
                    | Past::Partitioned
                    | Past::Assembled
                    | Past::Formatted
                    | Past::Cut
                    | Past::Booted
                    | Past::Listed
            )
            && matches!(
                s.gone,
                Gone::Nothing | Gone::Second | Gone::System | Gone::Nodes | Gone::OtherDisk
            );
    // Two disks are as one, but for what only one of them has lost or --erase names.
    let is_apart = s.on != On::Disks
        || s.up == Up::Shut
            && is_usual
            && s.session == Session::Later
            && matches!(s.past, Past::Partitioned | Past::Listed)
            && matches!(
                s.gone,
                Gone::Nothing | Gone::System | Gone::Nodes | Gone::OtherDisk
            );
    let is_asked =
        is_usual || s.look == Look::Fine && matches!(s.gone, Gone::Nothing | Gone::System);
    !is_twin && may_look && is_named && is_apart && is_asked
}

/// States that reviews found, each with what status is to name, whether it is careful, and
/// whether it says what not to run.
#[test]
fn what_reviews_found() {
    use Past::{Assembled, BootCut, Booted, HalfFormatted, Listed, Partitioned, Wiped};
    let of = |on, past, session, up, gone| State {
        on,
        past,
        session,
        up,
        look: Look::Fine,
        gone,
        is_own: [false, false],
        erase: [false, false],
        has_repo: true,
        is_root: true,
    };
    let other = |s: State| State {
        look: Look::OtherBackup,
        ..s
    };
    let on_disk = |s: State, is_own, erase| State { is_own, erase, ..s };
    let (plain, two, luks, disks) = (On::Plain, On::Two, On::Luks, On::Disks);
    let (shut, open, mounted) = (Up::Shut, Up::Open, Up::Mounted);
    let (none, boot) = (Gone::Nothing, Gone::Boot);
    let (again, rest, later) = (Session::Again, Session::Rest, Session::Later);
    let (first, second) = ([true, false], [false, true]);
    let all = [
        // Started again in the session that had restored it and run its boot stage.
        (
            of(plain, Wiped, again, shut, none),
            "partition",
            false,
            false,
        ),
        (
            of(plain, Partitioned, again, shut, none),
            "format",
            false,
            false,
        ),
        (
            of(two, Partitioned, again, shut, none),
            "format",
            false,
            false,
        ),
        (
            of(luks, Partitioned, again, shut, none),
            "assemble",
            false,
            false,
        ),
        (
            of(luks, Assembled, again, open, none),
            "format",
            false,
            false,
        ),
        (
            of(plain, HalfFormatted, again, shut, none),
            "format",
            false,
            false,
        ),
        // Another backup is asked for than the one this session restored.
        (
            other(of(plain, Booted, Session::Same, shut, boot)),
            "close",
            true,
            true,
        ),
        (
            other(of(luks, Booted, Session::Same, mounted, boot)),
            "close",
            true,
            true,
        ),
        (
            other(of(plain, Booted, Session::Same, mounted, none)),
            "restore",
            true,
            false,
        ),
        (
            on_disk(
                other(of(plain, Booted, rest, mounted, none)),
                [false; 2],
                first,
            ),
            "restore",
            true,
            false,
        ),
        // The boot loader was to be repaired, and that failed.
        (
            of(plain, BootCut, later, mounted, none),
            "restore",
            true,
            false,
        ),
        (
            of(luks, BootCut, Session::Opened, mounted, none),
            "restore",
            true,
            false,
        ),
        (of(plain, BootCut, later, shut, boot), "close", true, true),
        // The disk that held the system isn't the source's, and has lost its table.
        (
            on_disk(of(disks, Listed, later, shut, Gone::Nodes), second, second),
            "close",
            true,
            true,
        ),
        // A first restore that went on after a restart, or opened its own container.
        (
            of(luks, Assembled, rest, open, none),
            "format",
            false,
            false,
        ),
        (
            of(plain, HalfFormatted, rest, shut, none),
            "format",
            false,
            false,
        ),
        (
            of(two, HalfFormatted, rest, shut, none),
            "format",
            false,
            false,
        ),
        (
            of(luks, HalfFormatted, rest, open, none),
            "format",
            false,
            false,
        ),
        (
            of(luks, Assembled, Session::Reopened, open, none),
            "format",
            false,
            false,
        ),
        // In place, and the btrfs itself is gone.
        (
            on_disk(of(plain, Listed, later, shut, Gone::System), first, first),
            "partition",
            true,
            false,
        ),
        // The boot stage ended, and a restart came before the snapshots stage.
        (of(plain, Booted, later, shut, boot), "close", true, true),
        (of(luks, Booted, later, mounted, boot), "close", true, true),
        (
            of(two, Booted, later, mounted, none),
            "restore",
            true,
            false,
        ),
    ];
    let mut wrong = String::new();
    for (i, (s, want, is_careful, is_kept)) in all.into_iter().enumerate() {
        assert!(s.can_be(), "{s:?}");
        let mut m = Machine::new(s.on, &format!("found-{i}"));
        for x in wrongs(&mut m, &s) {
            wrong += &format!("{x}\n");
        }
        m.make(&s);
        let a = [&m.args(&s, "status")[..], &["--only", "status"]].concat();
        let text = status::run(&m.r.lay, &opts_of(&a), &m.r.s).1;
        let is_it = text.ends_with(&format!("next: {want}\n"))
            && text.contains(CAREFUL) == is_careful
            && text.contains(KEPT) == is_kept;
        if !is_it {
            wrong += &format!("{s:?}: not {want} {is_careful} {is_kept}:\n{text}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Checks each OF-th state, from the PART-th on, of those that `IS_WANTED` takes.
fn sweep_part(on: On, name: &str, is_wanted: fn(&State) -> bool, (part, of): (usize, usize)) {
    let mut m = Machine::new(on, name);
    let all = states(on).into_iter().filter(is_wanted);
    let all: Vec<State> = all.skip(part).step_by(of).collect();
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

fn sweep(on: On, name: &str, is_wanted: fn(&State) -> bool) {
    sweep_part(on, name, is_wanted, (0, 1));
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
            for part in 0..4 {
                let name = format!("every-{on:?}-{part}");
                all.spawn(move || sweep_part(on, &name, |_| true, (part, 4)));
            }
        }
    });
}
