//! Tests only: / on a mirror of two disks, one of which drops out, is
//! replaced, comes back or is started alone, by hand, between the stages of a
//! restore and after it.  md is stood in for as mdadm and the kernel do it
//! (`open::tests::a_real_array_opens_without_a_member_that_is_behind`).

use super::*;
use crate::load::commands::Cmd;
use crate::probe::md::sample as md;

mod random;

const DISKS: [&str; 2] = ["vdb", "vdc"];
const PART: (u32, u32, u32) = PARTS[2];
/// Where the array's data starts on a member here (`FAR`, as far as the
/// partition stage's wipe goes, would only make the tests slow).
const DATA: usize = 96 << 10;
/// How long the array is, at least.
const LEN: usize = 128 << 10;
const GONE: u16 = 0xfffe;

/// What a member's superblock says: how many changes it was told of, whether
/// the array was stopped since, and which members are in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Says {
    events: u64,
    clean: bool,
    there: [bool; 2],
}

/// A disk's third partition: its superblock, and what its half of the mirror
/// holds.
#[derive(Clone, Debug, Default, PartialEq)]
struct Half {
    says: Option<Says>,
    data: Vec<u8>,
}

struct Mirror {
    t: Tree,
    s: Sys,
    lay: Layout,
    halves: RefCell<[Half; 2]>,
    /// The halves that the array runs on: neither while it's stopped.
    on: Cell<[bool; 2]>,
    /// The half it reads from, where it may choose.
    reads: Cell<usize>,
    mounted: Cell<bool>,
    /// Counts what was made, as no two file systems are the same.
    made: Cell<u8>,
}

/// `on_an_array`, of two disks' third partitions.
fn layout() -> Layout {
    let mut v = crate::json::parse(&on_an_array(DATA as u64)).unwrap();
    let mut two = v.at(&["storage", "disks", "0"]).unwrap().clone();
    let one = v.at_mut(&["storage", "disks", "0"]).unwrap();
    one.put("serial", "SOURCE-1");
    two.put("name", "vdb");
    two.put("serial", "SOURCE-2");
    let table = two.at_mut(&["partition_table"]).unwrap();
    table.put("disk_signature", "1f2e3d4d");
    two.at_mut(&["partitions", "0"])
        .unwrap()
        .put("name", "vdb3");
    let Some(Value::Arr(disks)) = v.at_mut(&["storage", "disks"]) else {
        panic!()
    };
    disks.push(two);
    let array = v.at_mut(&["storage", "md_arrays", "0"]).unwrap();
    let json = |x: &str| crate::json::parse(x).unwrap();
    array.put("slaves", json(r#"["vda3", "vdb3"]"#));
    let md = array.at_mut(&["md"]).unwrap();
    md.put("raid_disks", 2u64);
    md.put("members", json(r#"[{"device": "vda3", "slot": "0", "state": "in_sync"}, {"device": "vdb3", "slot": "1", "state": "in_sync"}]"#));
    Layout::from_json(v).unwrap()
}

impl Mirror {
    /// Two blank disks.
    fn new(name: &str) -> Self {
        let r = Rescue::array(name, DATA as u64);
        let m = Self {
            t: r.t,
            s: r.s,
            lay: layout(),
            halves: RefCell::default(),
            on: Cell::default(),
            reads: Cell::default(),
            mounted: Cell::default(),
            made: Cell::default(),
        };
        for (i, disk) in DISKS.into_iter().enumerate() {
            m.t.disk(disk, &format!("253:{}", 16 * (i + 1)), &[], 512)
                .file(&format!("/sys/block/{disk}/size"), "33554432\n")
                .file(
                    &format!("/sys/block/{disk}/serial"),
                    format!("TARGET-{i}\n"),
                );
            m.table(i, false);
        }
        m
    }

    /// The same, after a restore of A onto them that load finished.
    fn restored(name: &str) -> Self {
        let m = Self::new(name);
        m.ok(A, &["--through", "close", "--commit"]);
        assert_eq!(m.files(), ["A+", "A+"]);
        m
    }

    /// Writes the disk I's table, or (not THERE) wipes it.
    fn table(&self, i: usize, there: bool) {
        let (disk, (n, start, len)) = (DISKS[i], PART);
        let mut table = vec![0u8; 512];
        if there {
            table[440..444].copy_from_slice(&(0x1f2e_3d4cu32 + i as u32).to_le_bytes());
            crate::parttable::build::mbr_entry(&mut table, 2, 0, 0x83, start, len);
        }
        self.t.file(&format!("/dev/{disk}"), &table);
        let p = format!("{disk}{n}");
        if there {
            let dev = format!("253:{}", 16 * (i + 1) + n as usize);
            self.t
                .partition(disk, &p, &dev, n, start.into(), len.into(), &table);
        } else {
            let _ = std::fs::remove_file(self.t.p(&format!("/dev/{p}")));
            let _ = std::fs::remove_dir_all(self.t.p(&format!("/sys/block/{disk}/{p}")));
        }
        self.show();
    }

    /// The partitions and the array, where they are there, show what they
    /// hold.
    fn show(&self) {
        let halves = self.halves.borrow();
        let holds = |half: &Half| {
            let mut data = half.data.clone();
            data.resize(data.len().max(LEN), 0);
            data
        };
        for (i, half) in halves.iter().enumerate() {
            let node = format!("/dev/{}3", DISKS[i]);
            if !self.s.exists(&node) {
                continue;
            }
            let mut is = vec![0; DATA];
            if let Some(says) = half.says {
                is = with_uuid(md::v1(DATA, 4096, "deb13:0", 1, i as u32, 0), 4096 + 16, MD);
                is[4096 + 128..][..8].copy_from_slice(&(DATA as u64 / 512).to_le_bytes());
                let role = |j: usize| if says.there[j] { j as u16 } else { GONE };
                md::v1_of(&mut is, 4096, says.events, &[role(0), role(1)]);
                if !says.clean {
                    is[4096 + 208..][..8].fill(0);
                }
            }
            is.extend(holds(half));
            self.t.file(&node, is);
        }
        if let Some(i) = self.read_from() {
            self.t.file("/dev/md127", holds(&halves[i]));
        }
    }

    /// The half that the array is read from now.
    fn read_from(&self) -> Option<usize> {
        let on = self.on.get();
        let first = self.reads.get();
        [first, 1 - first].into_iter().find(|i| on[*i])
    }

    /// The array runs on the halves ON, as the kernel and udev show it.
    fn run_on(&self, on: [bool; 2]) {
        self.on.set(on);
        let _ = std::fs::remove_dir_all(self.t.p("/sys/block/md127"));
        for node in ["/dev/md/0", "/dev/md127"] {
            let _ = std::fs::remove_file(self.t.p(node));
        }
        let holder = |d: &str| format!("/sys/block/{d}/{d}3/holders/md127");
        for d in DISKS {
            let _ = std::fs::remove_file(self.t.p(&holder(d)));
        }
        if on == [false; 2] {
            return self.show();
        }
        self.t
            .disk("md127", "9:127", &[], 512)
            .file("/sys/block/md127/size", "27000000\n")
            .symlink("/dev/md/0", "../md127");
        for (d, _) in DISKS.into_iter().zip(on).filter(|x| x.1) {
            self.t
                .file(&holder(d), "")
                .file(&format!("/sys/block/md127/slaves/{d}3"), "");
        }
        self.show();
    }

    /// The members that run are told of a change: of who is there now, or
    /// that it's stopped (CLEAN).
    fn tell(&self, clean: bool) {
        let on = self.on.get();
        let mut halves = self.halves.borrow_mut();
        let said = halves.iter().filter_map(|h| h.says).map(|s| s.events);
        let events = said.max().unwrap_or(0) + 1;
        for (half, _) in halves.iter_mut().zip(on).filter(|x| x.1) {
            half.says = Some(Says {
                events,
                clean,
                there: on,
            });
        }
    }

    /// The array is started on those of the halves OF that mdadm takes.
    fn assemble(&self, of: [bool; 2]) -> Result<(), String> {
        let says = |i: usize| self.halves.borrow()[i].says.filter(|_| of[i]);
        let Some(best) = [0, 1]
            .into_iter()
            .max_by_key(|i| (says(*i).map(|s| s.events), 1 - i))
        else {
            unreachable!()
        };
        let Some(most) = says(best) else {
            return Err("no superblock".into());
        };
        let on = [0, 1].map(|i| {
            says(i).is_some_and(|s| s.events == most.events && s.there[best] && most.there[i])
        });
        self.run_on(on);
        self.tell(false);
        self.show();
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        if self.mounted.get() {
            return Err("Cannot get exclusive access to /dev/md127".into());
        }
        self.tell(true);
        self.run_on([false; 2]);
        Ok(())
    }

    /// BYTES are written to the array after what is there, or (ANEW) for it.
    fn write(&self, bytes: &[u8], anew: bool) {
        for (half, _) in self
            .halves
            .borrow_mut()
            .iter_mut()
            .zip(self.on.get())
            .filter(|x| x.1)
        {
            if anew {
                half.data.clear();
            }
            half.data.extend(bytes);
        }
        self.show();
    }

    /// The disk I drops out of the array that runs on both.
    fn drops(&self, i: usize) {
        assert_eq!(self.on.get(), [true; 2]);
        let mut on = [true; 2];
        on[i] = false;
        self.run_on(on);
        self.tell(false);
        self.show();
    }

    /// The disk I, not running, has nothing of the array any more: another
    /// disk, blank, is in its place (else its superblock alone is gone).
    fn is_blank(&self, i: usize, blank: bool) {
        assert!(!self.on.get()[i]);
        let half = &mut self.halves.borrow_mut()[i];
        half.says = None;
        if blank {
            half.data.clear();
        }
    }

    /// What the command C does here.
    fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
        // (The file system's features aren't stood in for.)
        if c.check.as_ref().is_some_and(|(dev, _)| dev != "/dev/md/0") {
            return crate::load::exec::read_back(c, &mut None, &self.s);
        }
        let w = c.argv.join(" ");
        let last = w.rsplit(' ').next().unwrap_or_default();
        let disk = |name: &str| DISKS.iter().position(|d| name.starts_with(d)).unwrap();
        let runs = self.on.get() != [false; 2];
        match c.argv.first().map_or("", String::as_str) {
            "wipefs" => {
                let i = disk(&last[5..]);
                if self.on.get()[i] {
                    return Err(format!("{last}: Device or resource busy"));
                }
                self.table(i, false);
            }
            "sfdisk" => self.table(disk(&last[5..]), true),
            "dd" if w.contains("if=/dev/zero of=/dev/vd") => {
                let of = c.argv.iter().find_map(|x| x.strip_prefix("of=/dev/"));
                let (i, zeroed) = (disk(of.unwrap()), zeroed(c));
                let start = u64::from(PART.1) * 512;
                if zeroed.contains(&start) {
                    self.is_blank(i, zeroed.contains(&(start + FAR)));
                }
            }
            "mdadm" if w.contains("--create") => {
                if runs {
                    return Err("/dev/vdb3 is busy".into());
                }
                let both = w.ends_with(" /dev/vdb3 /dev/vdc3");
                assert!(both && w.contains(" --assume-clean "), "{w}");
                if DISKS.iter().any(|d| !self.s.exists(&format!("/dev/{d}3"))) {
                    return Err("a member isn't there".into());
                }
                for half in self.halves.borrow_mut().iter_mut() {
                    half.says = None;
                }
                self.run_on([true; 2]);
                self.tell(false);
                self.show();
            }
            _ if w.contains("mdadm --assemble") => {
                // (`open::without_some`.)
                let is = [0, 1].map(|i| {
                    let there = self.s.exists(&format!("/dev/{}3", DISKS[i]));
                    there && self.halves.borrow()[i].says.is_some()
                });
                let on = self.on.get();
                if on != is {
                    if runs && self.stop().is_err() {
                        return Err("close what is on /dev/md127, then run open again".into());
                    }
                    self.assemble(is)?;
                }
            }
            _ if w.contains("mdadm --stop") && runs => self.stop()?,
            "mkfs.btrfs" => {
                if !runs || self.mounted.get() {
                    return Err("/dev/md/0 isn't there, or mounted".into());
                }
                self.made.set(self.made.get().wrapping_add(1));
                let mut img = crate::probe::btrfs::sample::image("", 0);
                img.truncate(0x11000);
                img[0] = self.made.get();
                self.write(&with_uuid(img, 0x10020, ROOT), true);
            }
            "mount" if last == "/mnt/bko-target" => {
                let from = self.read_from().ok_or("/dev/md/0: No such file")?;
                if self.halves.borrow()[from].data.is_empty() {
                    return Err("wrong fs type".into());
                }
                self.mounted.set(true);
                self.write(b"[mounted]", false);
                self.t.file(
                    "/proc/self/mountinfo",
                    "36 35 0:44 / /mnt/bko-target rw,relatime - btrfs /dev/md/0 rw\n",
                );
                self.tree();
            }
            _ if w.contains("umount") && last == "/mnt/bko-target"
                || w.contains("then umount --recursive /mnt/bko-target;") =>
            {
                self.mounted.set(false);
                self.t.file("/proc/self/mountinfo", "");
                let _ = std::fs::remove_dir_all(self.t.p("/mnt/bko-target"));
            }
            _ if c.archiver && !w.contains(" restore --help ") => {
                if !self.mounted.get() {
                    return Err("nothing is mounted".into());
                }
                let of = if w.contains(B) { "B" } else { "A" };
                self.copy(of, true);
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    /// The backup X is copied into the tree, or (not WHOLE) some of it.
    fn copy(&self, x: &str, whole: bool) {
        assert!(self.mounted.get());
        self.write(format!("[files of {x}]").as_bytes(), false);
        if whole {
            self.write(b"[all]", false);
        }
        self.tree();
    }

    /// The tree shows what is copied.
    fn tree(&self) {
        self.t.dir("/mnt/bko-target/etc");
        let i = self.read_from().unwrap();
        let of = &self.files()[i];
        for x in of.chars().filter(char::is_ascii_alphabetic) {
            self.t.file(&format!("/mnt/bko-target/etc/of-{x}"), "x");
        }
        if of.ends_with('+') {
            self.t
                .file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        }
    }

    /// Whose files each half holds, and "+" where that is all of them.
    fn files(&self) -> [String; 2] {
        let halves = self.halves.borrow();
        [0, 1].map(|i| {
            let has = |x: &str| {
                let data = &halves[i].data;
                data.windows(x.len()).any(|w| w == x.as_bytes())
            };
            let mut of: String = ["A", "B"]
                .into_iter()
                .filter(|x| has(&format!("[files of {x}]")))
                .collect();
            if has("[all]") {
                of += "+";
            }
            of
        })
    }

    /// The options for `load` onto both, with --snapshot SNAP and A.
    fn opts(&self, snap: &str, a: &[&str]) -> Options {
        let mut o = opts(snap, a);
        o.maps = vec![("vda".into(), "vdb".into()), ("vdb".into(), "vdc".into())];
        o
    }

    /// `load` with those: its exit, its output and standard error, and the
    /// commands it ran.
    fn go(&self, snap: &str, a: &[&str]) -> (u8, String, Vec<String>) {
        let o = self.opts(snap, a);
        let ran = RefCell::new(Vec::new());
        let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
            ran.borrow_mut().push(c.argv.join(" "));
            self.step(c)
        });
        (code, out + &err, ran.into_inner())
    }

    fn ok(&self, snap: &str, a: &[&str]) -> Vec<String> {
        let (code, text, ran) = self.go(snap, a);
        assert_eq!(code, EXIT_OK, "{a:?}: {text}");
        ran
    }

    fn hand(&self, w: &str) {
        let c = Cmd::new(&w.split(' ').collect::<Vec<_>>());
        self.step(&c).unwrap_or_else(|e| panic!("{w}: {e}"));
    }
}

/// `--only STAGE --commit`, with --erase naming both disks where ERASE.
fn only(stage: &'static str, erase: bool) -> Vec<&'static str> {
    let both = ["--erase", "/dev/vdb", "--erase", "/dev/vdc"];
    let both = if erase { &both[..] } else { &[] };
    [both, &["--only", stage, "--commit"]].concat()
}

/// Whether RAN made the file system.
fn made_once(ran: &[String]) -> bool {
    made(ran) == 1
}

/// Closed, a mirror is made again only while both halves hold the same: else
/// md would read from the half that missed something too.  `--only open`,
/// which the refusal names, starts it from the other, and the rest goes on.
#[test]
fn a_mirror_is_made_again_only_from_halves_that_agree() {
    let whole = Mirror::restored("mirror-whole");
    let ran = whole.ok(A, &["--only", "assemble", "--commit"]);
    assert!(ran.iter().any(|w| w.starts_with("mdadm --create ")));
    assert_eq!(whole.files(), ["A+", "A+"]);
    // What came over the second half, or the first.
    let part_way = |m: &Mirror| {
        m.ok(A, &["--through", "mount", "--commit"]);
        m.copy("A", false);
    };
    let stale: &dyn Fn(&Mirror, usize) = &|m, i| {
        part_way(m);
        m.drops(i);
        m.copy("A", true);
        m.hand("umount /mnt/bko-target");
        m.hand("mdadm --stop /dev/md/0");
    };
    let blank: &dyn Fn(&Mirror, usize) = &|m, i| {
        part_way(m);
        m.copy("A", true);
        m.hand("umount /mnt/bko-target");
        m.hand("mdadm --stop /dev/md/0");
        m.is_blank(i, true);
        m.show();
    };
    let not_stopped: &dyn Fn(&Mirror, usize) = &|m, i| {
        blank(m, i);
        let mut halves = m.halves.borrow_mut();
        let there = Says {
            clean: false,
            ..halves[1 - i].says.unwrap()
        };
        halves[i] = halves[1 - i].clone();
        halves[i].says = Some(there);
        drop(halves);
        m.show();
    };
    for (how, then) in [
        ("stale", stale),
        ("blank", blank),
        ("not stopped", not_stopped),
    ] {
        for i in [0, 1] {
            for next in [
                &["--only", "assemble", "--commit"][..],
                &["--only", "assemble", "--commit", "--json"],
                &["--through", "close", "--commit"],
            ] {
                let m = Mirror::new("mirror-halves");
                then(&m, i);
                let was = m.halves.borrow().clone();
                let (code, text, ran) = m.go(A, next);
                assert_eq!(
                    (code, ran.len()),
                    (EXIT_PLAN_PROBLEMS, 0),
                    "{how} {i} {next:?}: {text}"
                );
                assert_eq!(*m.halves.borrow(), was, "{how} {i}");
                assert!(
                    text.contains("to go on with it, run --only open, then --only mount"),
                    "{text}"
                );
                let open = [&["--only", "open", "--commit"], &next[3..]].concat();
                let (code, text, _) = m.go(A, &open);
                assert_eq!(code, EXIT_OK, "{how} {i}: {text}");
                let warned = text.contains("warning: ") || text.contains(r#""event":"warning""#);
                assert_eq!(warned, how == "blank", "{how} {i}: {text}");
                let on = m.on.get();
                assert!(
                    on[1 - i] && (on[i] == (how == "not stopped")),
                    "{how} {i}: {on:?}"
                );
                for s in ["mount", "boot", "close"] {
                    m.ok(A, &["--only", s, "--commit"]);
                }
                assert_eq!(m.files()[1 - i], "A+");
            }
        }
    }
}

/// One that a stopped assemble had just made isn't taken for one that holds
/// what it held, though its halves agree: the same command goes on.
#[test]
fn a_mirror_that_a_stopped_assemble_made_is_made_anew() {
    let both = ["--erase", "/dev/vdb", "--erase", "/dev/vdc"];
    for (used, json) in [(false, &[][..]), (false, &["--json"]), (true, &[])] {
        let (m, erase) = match used {
            true => (Mirror::restored("mirror-stopped"), &both[..]),
            false => (Mirror::new("mirror-stopped"), &[][..]),
        };
        let close = [erase, &["--through", "close", "--commit"], json].concat();
        let o = m.opts(A, &close);
        let (code, _, err) = run_with(&m.lay, &o, &m.s, &o.stages(), &|c, _, _| {
            m.step(c)?;
            match c.argv.iter().any(|x| x == "--create") {
                true => Err("it failed".into()),
                false => Ok(Vec::new()),
            }
        });
        assert_eq!(code, EXIT_FAILED, "{err}");
        m.ok(A, &close);
        assert_eq!(m.files(), ["A+", "A+"]);
    }
}

/// Nor, killed as it had made one of halves that differ, does it leave one
/// that holds what it held: no mark of its own says so.
#[test]
fn a_mirror_that_a_killed_assemble_made_isnt_made_again() {
    let m = Mirror::new("mirror-killed");
    m.ok(A, &["--through", "mount", "--commit"]);
    m.copy("A", false);
    m.drops(1);
    m.copy("A", true);
    m.hand("umount /mnt/bko-target");
    m.hand("mdadm --stop /dev/md/0");
    let o = m.opts(A, &only("assemble", true));
    let run = || {
        run_with(&m.lay, &o, &m.s, &o.stages(), &|c, _, _| {
            m.step(c)?;
            match c.argv.iter().any(|x| x == "--create") {
                true => super::random::kill(),
                false => Ok(Vec::new()),
            }
        })
    };
    assert!(super::random::unless_killed(run).is_none());
    m.hand("mdadm --stop /dev/md/0");
    let (code, text, ran) = m.go(A, &["--through", "mount", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
}

/// A blank disk that is there for one of the two is none that load made
/// something on: what load copied onto the other is no copy by hand.
#[test]
fn a_disk_put_in_for_another_is_none_of_loads() {
    let m = Mirror::restored("mirror-another");
    m.is_blank(1, true);
    m.table(1, false);
    m.t.file("/sys/block/vdc/serial", "TARGET-2\n");
    for s in ["open", "mount", "restore", "boot"] {
        m.ok(A, &["--only", s, "--commit"]);
    }
    let (code, text, _) = m.go(B, &["--only", "restore", "--commit"]);
    assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
}

/// Made of halves that differ, an array gives back the one or the other: an
/// old system that hasn't been mounted since a disk dropped out of it, or
/// was replaced.  Whichever is read, format is due, and nothing is mounted
/// before.
#[test]
fn what_halves_that_differ_give_back_is_older_whichever_is_read() {
    for (stale, read) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        for blank in [false, true] {
            let what = format!("{stale} {read} {blank}");
            let m = Mirror::restored("mirror-older");
            if blank {
                m.is_blank(stale, true);
            } else {
                m.halves.borrow_mut()[stale]
                    .data
                    .extend(b"[it dropped out]");
            }
            m.reads.set(read);
            m.ok(B, &only("partition", true));
            m.ok(B, &only("assemble", false));
            m.reads.set(1 - read);
            m.show();
            let (code, text, ran) = m.go(B, &only("mount", false));
            assert_ne!(code, EXIT_OK, "{what}: {text}");
            assert!(!ran.iter().any(|w| w.starts_with("mount ")), "{what}");
            let ran = m.ok(B, &["--through", "close", "--commit"]);
            assert!(made_once(&ran), "{what}: {ran:#?}");
            assert_eq!(m.files(), ["B+", "B+"], "{what}");
        }
    }
}

/// With --erase, assemble takes halves that differ for the same, as it's
/// asked to: then what the array holds isn't gone on with, by no stage but a
/// format that has --erase too.
#[test]
fn halves_that_differ_made_one_with_erase_are_formatted() {
    let differ = || {
        let m = Mirror::new("mirror-erase");
        m.ok(A, &["--through", "mount", "--commit"]);
        m.copy("A", false);
        m.drops(1);
        m.copy("A", true);
        m.hand("umount /mnt/bko-target");
        m.hand("mdadm --stop /dev/md/0");
        m.ok(A, &only("assemble", true));
        m
    };
    for closed in [false, true] {
        for s in ["assemble", "format", "mount"] {
            let m = differ();
            if closed {
                m.ok(A, &only("close", false));
            }
            let was = m.halves.borrow().clone().map(|h| h.data);
            let (code, text, _) = m.go(A, &only(s, false));
            assert!(
                code != EXIT_OK || s == "assemble" && !closed,
                "{s} {closed}: {text}"
            );
            assert_eq!(
                m.halves.borrow().clone().map(|h| h.data),
                was,
                "{s} {closed}"
            );
        }
    }
    let m = differ();
    let ran = m.ok(
        A,
        &[
            &only("format", true)[..4],
            &["--through", "close", "--commit"],
        ]
        .concat(),
    );
    assert!(made_once(&ran), "{ran:#?}");
    assert_eq!(m.files(), ["A+", "A+"]);
}
