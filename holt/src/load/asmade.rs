//! Whether a target of this session's restore still holds the file systems
//! that load made there, for status.
//!
//! NetBSD, OpenBSD and `DragonFly` have MBRs with a signature of 0, and give
//! each new UFS and HAMMER2 an identifier of its own (newfs can't be told the
//! source's).  So nothing on such a disk is the layout's, and
//! `target::check_target` can't tell the restore's own from somebody else's.
//!
//! What tells them apart is the marks (`MADE`): once a partition, assemble or
//! format stage has ended, they say what each partition of the targets holds,
//! by its kind and the identifier it was made with, and by nothing else.
//! - A mount, a copy and a boot stage change none of that.
//! - Another newfs or another disk do, and so does a dd that reaches the
//!   superblock (or HAMMER2's volume header).
//! - What changes behind an identifier that stays isn't seen: files that
//!   somebody changed or deleted, or a dd further in.
//!
//! Only status goes by them (`status::read_as`).  Every run that may write
//! refuses such a target without --erase all the same.

use super::Stage;
use super::anew;
use super::commands::Built;
use super::layout::Layout;
use super::status::{self, disk_says};
use super::target::{Mapping, System, layout_uuids};
use crate::bytes::{ByteSource, FileSource, hex};
use crate::other::Family;
use crate::other::softraid::META_OFFSET;
use crate::probe::probe_all;
use crate::sys::Sys;

/// The marks (`status::disk_marks`): `there`'s lines.  In `RUN_DIR`, so a
/// reboot forgets them, as it does the partition record.
pub(crate) const MADE: &str = "made";

/// A line for each disk and partition of the targets that is there: its node,
/// and the kind and identifier of whatever is on it, `-` for nothing.  None:
/// something that the stages up to ENDED made can't be read or has no
/// identifier, so nothing would tell it from another of its kind.
fn there(
    ended: Stage,
    layout: &Layout,
    mapping: &Mapping,
    system: &System,
    built: &Built,
    sys: &Sys,
) -> Option<String> {
    // autorewritten
    let places = anew::on_the_disks(layout, mapping, system, built);
    // A pool, or a file system that isn't on the disks themselves, is inside
    // something that assemble makes there: the container's identifier is what
    // shows.  Without a container among PLACES, nothing would.
    let on_the_disks = |node: &str| places.iter().any(|(_, place)| place == node);
    let inside =
        !built.pools.is_empty() || !built.filesystems.iter().all(|(n, ..)| on_the_disks(n));
    let container = places.iter().any(|(stage, _)| *stage == Stage::Assemble);
    if inside && !container && ended >= Stage::Assemble {
        return None;
    }

    let family = Family::of_layout(&layout.v);
    let mut lines = String::new();
    for (stage, node) in places {
        // (Where only partition writes, nothing has to be.)
        let made = stage != Stage::Partition && stage <= ended;
        let path = status::read_path(sys, family, &node);
        if !made && !sys.exists(&path) {
            continue;
        }
        let on = sys.open_dev(&path).and_then(|dev| held(&dev));
        let identified = on.iter().flatten().any(|(_, uuid)| uuid.is_some());
        if made && !identified {
            return None;
        }
        lines += &node;
        match on {
            None => lines += " unreadable",
            Some(on) if on.is_empty() => lines += " -",
            Some(on) => {
                for (kind, uuid) in on {
                    lines += &format!(" {kind} {}", uuid.as_deref().unwrap_or("-"));
                }
            }
        }
        lines += "\n";
    }
    Some(lines)
}

/// The kind and identifier of each thing on DEV.  None: it can't be read.
fn held(dev: &FileSource) -> Option<Vec<(String, Option<String>)>> {
    // autorewritten
    let probed = probe_all(dev).into_iter().map(|c| (c.kind, c.uuid));
    let mut on: Vec<_> = probed.collect();
    // A softraid chunk, which no probe knows: its volume's UUID.
    let meta = dev.read_exact_at(META_OFFSET, 32);
    if let Some(meta) = meta.filter(|m| m.starts_with(b"marcCRAM")) {
        on.push(("softraid".into(), Some(hex(&meta[16..]))));
    }
    // (Asked last: it tells of every read above.)
    dev.read_error().is_none().then_some(on)
}

/// The marks to write once STAGE (one that makes something) has ended and the
/// disks show it done.  None on Linux, where what load makes has the source's
/// identifiers, nor where each target is known by its own
/// (`TargetDisk::is_ours`).
pub(crate) fn marks(
    stage: Stage,
    layout: &Layout,
    opts: &super::Options,
    sys: &Sys,
) -> Vec<(String, String)> {
    // autorewritten
    // (Before `status::read`, which reads all the disks.)
    if Family::of_layout(&layout.v).is_none() {
        return Vec::new();
    }
    let r = status::read(layout, opts, sys);
    // The layout as the stages built from it (--fit-largest's).
    let (layout, mapping, system) = (&*r.layout, &r.mapping, &r.system);
    let ours = layout_uuids(layout);
    let known = mapping.pairs.iter().all(|(src, tgt)| {
        let both = layout.disk(src).zip(system.disk(tgt));
        both.is_some_and(|(disk, target)| target.is_ours(disk, &ours))
    });
    if known {
        return Vec::new();
    }
    let Some(says) = there(stage, layout, mapping, system, &r.built, sys) else {
        return Vec::new();
    };
    status::disk_marks(MADE, &says, mapping, system, sys)
}

/// Whether the targets TGTS hold what load made there, by their marks.  Each
/// mark has the lines of all the targets, so a change on one refuses all.
pub(crate) fn as_made(
    tgts: &[&str],
    layout: &Layout,
    mapping: &Mapping,
    system: &System,
    built: &Built,
    sys: &Sys,
) -> bool {
    // autorewritten
    if tgts.is_empty() {
        return false;
    }
    let mark = |tgt: &&str| {
        let (text, sure) = disk_says(MADE, system.disk(tgt)?, system, sys)?;
        // (After the disk's own line.)
        let (_, made) = text.split_once('\n')?;
        sure.then(|| made.to_string())
    };
    let Some(marks) = tgts.iter().map(mark).collect::<Option<Vec<_>>>() else {
        return false;
    };
    // (Partition, whichever stage wrote the marks: what had to have an
    // identifier had it then.)
    let now = there(Stage::Partition, layout, mapping, system, built, sys);
    now.is_some_and(|now| marks.iter().all(|mark| *mark == now))
}

#[cfg(test)]
mod tests {
    use crate::json::Value;
    use crate::load::commands::Cmd;
    use crate::load::exec::run_with;
    use crate::load::layout::Layout;
    use crate::load::{
        EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, Options, Parsed, parse_args, status, target,
    };
    use crate::parttable::build::mbr_entry;
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;
    use std::cell::{Cell, RefCell};

    /// A system whose restored disk shows nothing of the layout's: its dump
    /// (tests/corpus), its disk, and on the target vdb the nodes of its file
    /// systems.  FIRST: its slice begins with the first of them, where the
    /// scan sees it (DragonFly's begins with the disklabel64).
    struct Bsd {
        guest: &'static str,
        disk: &'static str,
        nodes: &'static [&'static str],
        first: bool,
    }

    const THREE: [Bsd; 3] = [
        Bsd {
            guest: "netbsd11",
            disk: "ld0",
            nodes: &["/dev/vdba"],
            first: true,
        },
        Bsd {
            guest: "openbsd8",
            disk: "sd0",
            nodes: &["/dev/vdba"],
            first: true,
        },
        Bsd {
            guest: "dragonfly6",
            disk: "vbd0",
            nodes: &["/dev/vdbs1a", "/dev/vdbs1d"],
            first: false,
        },
    ];

    const UNTOLD: &str = "this session's restore wrote the target, and what is on it now isn't told for the restore's own (";
    /// What status says beside a next stage.
    const HINT: &str = "# Give --erase /dev/vdb with the next stage, or it is refused: nothing on the disk shows that it is this session's restore.  With it, partition, assemble and format make their part anew over what is there (--only always does, --through where the stage isn't done above); open, mount, restore, boot and close wipe nothing\n";
    const ALL: [&str; 5] = ["--erase", "/dev/vdb", "--through", "close", "--commit"];

    /// A UFS or HAMMER2 with an identifier that says N.
    fn made(kind: &str, n: u8) -> Vec<u8> {
        if kind == "hammer2" {
            let mut img = crate::probe::hammer2::sample::image();
            img[0x4f] = n;
            return img;
        }
        let mut img = crate::probe::ufs::sample::image("");
        img[65536 + 148] = n;
        img
    }

    /// A rescue system with the target vdb, on which the partition stage has
    /// (in effect) written the source's table.
    struct Rescue<'a> {
        of: &'a Bsd,
        t: Tree,
        s: Sys,
        lay: Layout,
        slice: String,
        /// Counts the file systems made, as no two have one identifier.
        newfs: Cell<u8>,
        /// The command that fails: the first with this in it.
        fails: RefCell<Option<&'static str>>,
    }

    impl<'a> Rescue<'a> {
        fn new(of: &'a Bsd) -> Self {
            let t = Tree::new(&format!("asmade-{}", of.guest));
            let path = format!(
                "{}/tests/corpus/{}/src.json",
                env!("CARGO_MANIFEST_DIR"),
                of.guest
            );
            let text = std::fs::read_to_string(path).unwrap();
            let lay = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
            let d = lay.disk(of.disk).unwrap();
            assert_eq!(
                d.table.as_ref().unwrap().id.as_deref(),
                Some("0x00000000"),
                "{}",
                of.guest
            );
            let p = &d.parts[0];
            let mut mbr = vec![0u8; 512];
            let (start, len) = (p.start_lba as u32, p.sectors as u32);
            mbr_entry(&mut mbr, p.number as usize - 1, 0x80, 0xa9, start, len);
            mbr[510..].copy_from_slice(&[0x55, 0xaa]);
            t.disk("vdb", "253:16", &mbr, 512)
                .file("/sys/block/vdb/size", "33554432\n")
                .file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            let slice = format!("vdb{}", p.number);
            t.partition(
                "vdb",
                &slice,
                "253:17",
                p.number,
                p.start_lba,
                p.sectors,
                &mbr,
            );
            for tool in [
                "newfs",
                "newfs_hammer2",
                "mount",
                "umount",
                "disklabel",
                "disklabel64",
                "installboot",
                "rustic-bko",
                "mkdir",
                "sh",
            ] {
                t.file(&format!("/usr/sbin/{tool}"), "");
            }
            t.bko_holt().file("/k/pw", "pw");
            {
                use std::os::unix::fs::PermissionsExt;
                for (p, mode) in [("/k/pw", 0o600), ("/k", 0o700)] {
                    let mode = std::fs::Permissions::from_mode(mode);
                    std::fs::set_permissions(t.p(p), mode).unwrap();
                }
            }
            let r = Self {
                of,
                s: Sys::new(
                    t.root(),
                    Box::new(FakeRunner::default().with(
                        "/usr/sbin/rustic-bko --version",
                        "rustic 0.12.0+backotter.4\n",
                    )),
                    true,
                ),
                t,
                lay,
                slice: format!("/dev/{slice}"),
                newfs: Cell::new(0),
                fails: RefCell::default(),
            };
            for n in of.nodes {
                r.put(n, &[0; 131_072]);
            }
            r
        }

        /// NODE holds IMG, and so does OpenBSD's raw device of it, and the
        /// slice that begins with it.
        fn put(&self, node: &str, img: &[u8]) {
            self.t
                .file(node, img)
                .file(&node.replacen("/dev/", "/dev/r", 1), img);
            if self.of.first && node == self.of.nodes[0] {
                self.t.file(&self.slice, img);
            }
        }

        /// NetBSD opens no block device that is mounted (EBUSY), so its file
        /// system can't be read then.
        fn busy(&self, mounted: bool) {
            let (node, away) = (self.t.p("/dev/vdba"), self.t.p("/dev/.vdba"));
            let (from, to) = if mounted { (node, away) } else { (away, node) };
            if self.of.guest == "netbsd11" && from.exists() {
                std::fs::rename(from, to).unwrap();
            }
        }

        fn new_fs(&self, node: &str, kind: &str) {
            self.newfs.set(self.newfs.get() + 1);
            self.put(node, &made(kind, self.newfs.get()));
        }

        fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
            let w = c.argv.join(" ");
            if self.fails.borrow().is_some_and(|f| w.contains(f)) {
                *self.fails.borrow_mut() = None;
                return Err("it failed".into());
            }
            let last = c.argv.last().cloned().unwrap_or_default();
            match c.argv.first().map_or("", String::as_str) {
                "newfs" => self.new_fs(&last.replacen("/dev/rvdb", "/dev/vdb", 1), "ufs"),
                "newfs_hammer2" => self.new_fs(&last, "hammer2"),
                "mount" => {
                    let from = &c.argv[c.argv.len() - 2];
                    let was = self.s.read("/proc/self/mountinfo").unwrap();
                    let n = was.lines().count() + 36;
                    let line = format!("{n} 35 253:17 / {last} rw - ufs {from} rw\n");
                    self.t.file("/proc/self/mountinfo", was + &line);
                    self.busy(true);
                }
                "sh" if w.contains("umount") => {
                    self.t.file("/proc/self/mountinfo", "");
                    self.busy(false);
                }
                _ if c.archiver => {
                    let marker = crate::other::restored_marker(&self.lay.v);
                    self.t.file(&format!("/mnt/bko-target/{marker}"), "x");
                }
                _ => {}
            }
            Ok(Vec::new())
        }

        fn opts(&self, a: &[&str]) -> Options {
            let map = format!("{}=vdb", self.of.disk);
            let base = [
                "l.json",
                "--map",
                &map,
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
            ];
            let v: Vec<String> = [&base[..], a]
                .concat()
                .iter()
                .map(ToString::to_string)
                .collect();
            match parse_args(&v).unwrap() {
                Parsed::Run(o) => o,
                Parsed::Help => unreachable!(),
            }
        }

        /// `load` with A: its exit, what it said, and how many commands it ran.
        fn go(&self, a: &[&str]) -> (u8, String, usize) {
            let o = self.opts(a);
            let ran = Cell::new(0);
            let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
                ran.set(ran.get() + 1);
                self.step(c)
            });
            (code, out + &err, ran.get())
        }

        fn ok(&self, a: &[&str]) {
            let (code, text, _) = self.go(a);
            assert_eq!(code, EXIT_OK, "{} {a:?}: {text}", self.of.guest);
        }

        /// One stage, as a run of its own that names the disk again.
        fn only(&self, stage: &str) {
            self.ok(&["--erase", "/dev/vdb", "--only", stage, "--commit"]);
        }

        /// Status without --erase, as ht1-bsd.sh asks after bko-rescue's
        /// restore: its exit, its text and its document.
        fn status(&self) -> (u8, String, Value) {
            let (code, text, _) =
                status::run(&self.lay, &self.opts(&["--only", "status"]), &self.s);
            let o = self.opts(&["--only", "status", "--json"]);
            let doc = status::json_run(&self.lay, &o, &self.s).1;
            (code, text, crate::json::parse(&doc).unwrap())
        }

        /// Status refuses the disk, as something that isn't the restore's own.
        fn refused(&self, what: &str) {
            let (code, text, doc) = self.status();
            let what = format!("{} {what}: {text}{}", self.of.guest, doc.compact());
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{what}");
            assert!(text.contains(UNTOLD) && !text.contains("next:"), "{what}");
            assert!(!text.contains("# Give"), "{what}");
            self.no_way_on(&doc, &what);
        }

        /// The document is what it was before status knew any of it: the
        /// problem, no stage, and no Go on.
        fn no_way_on(&self, doc: &Value, what: &str) {
            assert!(doc.compact().contains(UNTOLD), "{what}");
            assert_eq!(doc.get_u64("exit"), Some(4), "{what}");
            assert_eq!(doc.get_bool("all_done"), Some(false), "{what}");
            assert_eq!(doc.get_str("next"), None, "{what}");
            assert!(doc.arr_at(&["stages"]).is_empty(), "{what}");
            assert_eq!(
                doc.at(&["resume", "go_on"]).and_then(Value::as_bool),
                Some(false),
                "{what}"
            );
        }

        /// Status says that DONE are done and which stage is NEXT; its
        /// document offers no more than it did.
        fn unfinished(&self, done: &[&str], next: &str) {
            let (code, text, doc) = self.status();
            let what = format!("{} before {next}: {text}{}", self.of.guest, doc.compact());
            assert_eq!(code, EXIT_OK, "{what}");
            for s in done {
                assert!(text.contains(&format!("\n{s:<10} done ")), "{what}");
            }
            assert!(text.ends_with(&format!("\n{HINT}next: {next}\n")), "{what}");
            self.no_way_on(&doc, &what);
        }

        fn finished(&self) {
            let (code, text, doc) = self.status();
            let what = format!("{}: {text}{}", self.of.guest, doc.compact());
            assert_eq!(code, EXIT_OK, "{what}");
            for s in ["partition", "format", "close"] {
                assert!(text.contains(&format!("\n{s:<10} done ")), "{what}");
            }
            assert!(
                text.ends_with("next: nothing; every stage is done\n") && !text.contains("--erase"),
                "{what}"
            );
            assert_eq!(doc.get_u64("exit"), Some(0), "{what}");
            assert_eq!(doc.get_bool("all_done"), Some(true), "{what}");
            assert!(doc.arr_at(&["problems"]).is_empty(), "{what}");
            // Go on would be refused, and isn't offered.
            let resume = doc.at(&["resume"]).unwrap().compact();
            assert!(
                resume.starts_with(r#"{"go_on":false,"why":["/dev/vdb: every stage is done, but only status can tell"#)
                    && resume.ends_with(r#""stages":[]}"#),
                "{what}"
            );
        }
    }

    /// t2h-20261227T0202-c510's netbsd11, openbsd8 and dragonfly6 +rescue:
    /// `--only status` after a restore that ended refused the disk as one that
    /// something else may have written on.
    #[test]
    fn a_finished_netbsd_restore_is_known() {
        finished_is_known(&THREE[0]);
    }

    #[test]
    fn a_finished_openbsd_restore_is_known() {
        finished_is_known(&THREE[1]);
    }

    #[test]
    fn a_finished_dragonfly_restore_is_known() {
        finished_is_known(&THREE[2]);
    }

    fn finished_is_known(of: &Bsd) {
        let r = Rescue::new(of);
        r.ok(&ALL);
        assert_eq!(usize::from(r.newfs.get()), of.nodes.len());
        r.finished();
        // Every other run is refused without --erase, as it was, and runs
        // nothing.
        for a in [
            &["--through", "close", "--commit"][..],
            &["--only", "partition", "--commit"],
            &["--only", "format", "--commit"],
            &["--only", "mount", "--commit"],
            &["--only", "restore", "--commit"],
            &["--only", "close", "--commit"],
        ] {
            let (code, text, ran) = r.go(a);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, 0), "{a:?}: {text}");
            assert!(text.contains(UNTOLD), "{a:?}: {text}");
        }
        r.finished();
        // The same stage by stage.
        let r = Rescue::new(of);
        for s in ["partition", "format", "mount", "restore", "boot", "close"] {
            r.only(s);
        }
        r.finished();
    }

    /// What was written there since is somebody else's: a new file system of
    /// the same kind, another kind, or nothing where one was, on any of them.
    #[test]
    fn what_changed_since_the_restore_is_refused() {
        for of in &THREE {
            for node in of.nodes {
                let r = Rescue::new(of);
                r.ok(&ALL);
                let was = std::fs::read(r.t.p(node)).unwrap();
                let kind = if node.ends_with('d') {
                    "hammer2"
                } else {
                    "ufs"
                };
                r.new_fs(node, kind);
                r.refused("made anew");
                let ext = crate::probe::ext::sample::image(0, 0, 0, "other");
                r.put(node, &ext);
                r.refused("another kind");
                r.put(node, &[0; 131_072]);
                r.refused("zeroed");
                // Beside it, where the restore's own shows still.
                let mut both = was.clone();
                both[1024..2048].copy_from_slice(&ext[1024..2048]);
                let on = crate::probe::probe_all(&crate::bytes::MemSource(both.clone()));
                assert_eq!(on.len(), 2, "{node}");
                r.put(node, &both);
                r.refused("another over it");
                r.put(node, &was);
                r.finished();
                // Nothing says what load made there.
                std::fs::remove_dir_all(r.t.p(&format!("/run/bko-holt/{}", super::MADE))).unwrap();
                r.refused("no mark");
            }
        }
    }

    /// Nor is it this layout's restore where the record is another dump's, or
    /// the table isn't the source's any more: never "nothing".
    #[test]
    fn another_table_or_dump_is_not_finished() {
        for of in &THREE {
            let mut r = Rescue::new(of);
            r.ok(&ALL);
            let table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
            let mut other = table.clone();
            let slot = r.lay.disk(of.disk).unwrap().parts[0].number as usize - 1;
            other[446 + 16 * slot + 12] ^= 8;
            r.t.file("/dev/vdb", other);
            let (_, text, doc) = r.status();
            assert!(
                text.ends_with("next: partition\n")
                    && text.contains("its table isn't the source's"),
                "{text}"
            );
            assert_eq!(doc.get_bool("all_done"), Some(false));
            r.t.file("/dev/vdb", table);
            r.finished();
            // With no record of this dump's, nothing says that load wrote it.
            let mut v = r.lay.v.clone();
            v.put("generated", "2026-12-02T02:00:00Z");
            r.lay = Layout::from_json(v).unwrap();
            let d = r.lay.disk(of.disk).unwrap();
            let system = target::prepare(&r.lay, &r.opts(&[]), &r.s).system;
            assert!(!target::load_wrote(
                &r.lay,
                d,
                system.disk("vdb").unwrap(),
                &r.s
            ));
            let (code, text, ran) = r.go(&["--through", "close", "--commit"]);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, 0), "{text}");
        }
    }

    /// A restore that stopped is never "nothing": status says how far it is.
    #[test]
    fn an_unfinished_restore_says_which_stage_is_next() {
        for of in &THREE {
            let r = Rescue::new(of);
            // (Close's row looks at no disklabel's partitions, so it reads done
            // here too, and next is mount, as with --erase.)
            r.only("partition");
            r.unfinished(&["partition"], "mount");
            assert!(r.status().1.contains("\nformat     not done "));
            r.only("format");
            r.unfinished(&["partition", "format"], "mount");
            // Closed then, everything load makes is there and nothing is open.
            r.only("close");
            r.unfinished(&["partition", "format", "close"], "mount");
            for (stage, next) in [("mount", "restore"), ("restore", "boot")] {
                r.only(stage);
                if of.guest == "netbsd11" {
                    r.refused("mounted");
                } else {
                    r.unfinished(&["partition", "format", "mount"], next);
                }
            }
            r.only("close");
            r.unfinished(&["partition", "format", "close"], "mount");
        }
    }

    /// What status says beside the next stage is so: without --erase nothing
    /// runs; with it the restore goes on and keeps its file systems, but for
    /// the stages that make them.
    #[test]
    fn going_on_with_erase_keeps_what_is_done() {
        for of in &THREE {
            let all = of.nodes.len();
            for fails in ["newfs", "rustic-bko", "log-copy"] {
                let r = Rescue::new(of);
                *r.fails.borrow_mut() = Some(fails);
                let (code, text, _) = r.go(&ALL);
                assert_eq!(code, EXIT_FAILED, "{fails}: {text}");
                if fails == "newfs" {
                    r.ok(&ALL);
                    assert_eq!(usize::from(r.newfs.get()), all, "{}", of.guest);
                    r.finished();
                    continue;
                }
                r.only("close");
                r.unfinished(&["partition", "format", "close"], "mount");
                // (--erase answers it: the rows are the same, and no hint.)
                let status = |a: &[&str]| status::run(&r.lay, &r.opts(a), &r.s).1;
                let erase = status(&["--erase", "/dev/vdb", "--only", "status"]);
                assert_eq!(status(&["--only", "status"]).replace(HINT, ""), erase);
                for a in [
                    &["--only", "mount", "--commit"][..],
                    &["--through", "close", "--commit"],
                ] {
                    let (code, text, ran) = r.go(a);
                    assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, 0), "{a:?}: {text}");
                }
                let table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
                for s in ["mount", "restore", "boot", "close"] {
                    r.only(s);
                }
                r.finished();
                assert_eq!(usize::from(r.newfs.get()), all, "{}", of.guest);
                // Or all at once.
                let r = Rescue::new(of);
                *r.fails.borrow_mut() = Some(fails);
                r.go(&ALL);
                r.only("close");
                let (code, text, _) = r.go(&ALL);
                assert_eq!(code, EXIT_OK, "{fails}: {text}");
                for s in ["partition", "format"] {
                    let skipped = format!("# ---- {s}: done already\n");
                    assert!(text.contains(&skipped), "{text}");
                }
                assert_eq!(usize::from(r.newfs.get()), all, "{}", of.guest);
                assert_eq!(std::fs::read(r.t.p("/dev/vdb")).unwrap(), table);
                r.finished();
                r.only("format");
                assert_eq!(usize::from(r.newfs.get()), 2 * all, "{}", of.guest);
            }
        }
    }

    /// A copy or a boot stage that failed, then close.
    #[test]
    fn a_stage_that_failed_is_not_finished() {
        for of in &THREE {
            for fails in ["rustic-bko", "log-copy"] {
                let r = Rescue::new(of);
                *r.fails.borrow_mut() = Some(fails);
                let (code, text, _) = r.go(&ALL);
                assert_eq!(code, EXIT_FAILED, "{fails}: {text}");
                r.only("close");
                r.unfinished(&["partition", "format", "close"], "mount");
            }
        }
    }

    /// A format stage that failed: what it made in part, nobody marked.
    #[test]
    fn a_format_stage_that_failed_is_not_finished() {
        for of in &THREE {
            let r = Rescue::new(of);
            r.ok(&ALL);
            r.only("partition");
            // (On the old partitions, the old file systems show.)
            let (_, text, _) = r.status();
            assert!(!text.contains("next: nothing"), "{text}");
            *r.fails.borrow_mut() = Some(if of.nodes.len() > 1 {
                "newfs_hammer2"
            } else {
                "newfs"
            });
            let (code, text, _) = r.go(&["--erase", "/dev/vdb", "--only", "format", "--commit"]);
            assert_eq!(code, EXIT_FAILED, "{text}");
            let (_, text, doc) = r.status();
            assert!(!text.contains("next: nothing"), "{text}");
            assert_eq!(doc.get_bool("all_done"), Some(false), "{text}");
        }
    }

    /// A container shows by its own identifier (softraid's, which no probe
    /// knows); what is in one that shows none, nothing tells from another's.
    #[test]
    fn what_is_in_a_container_goes_by_the_containers_identifier() {
        let r = Rescue::new(&THREE[1]);
        let o = r.opts(&[]);
        let p = target::prepare(&r.lay, &o, &r.s);
        let mut built = crate::load::commands::build(&r.lay, &o, &p.mapping);
        let there = |ended, built: &super::Built| {
            super::there(ended, &r.lay, &p.mapping, &p.system, built, &r.s)
        };
        let node = "/dev/vdba";
        let mut chunk = vec![0u8; 131_072];
        chunk[8192..8200].copy_from_slice(b"marcCRAM");
        chunk[8208..8224].copy_from_slice(&[0xab; 16]);
        r.put(node, &chunk);
        let says = there(super::Stage::Format, &built).unwrap();
        let line = format!("{node} softraid {}\n", "ab".repeat(16));
        assert!(says.contains(&line), "{says}");
        built.filesystems[0].0 = "/dev/0123456789abcdef.a".into();
        assert!(there(super::Stage::Partition, &built).is_some());
        assert_eq!(there(super::Stage::Format, &built), None);
    }
}
