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
    use super::{Built, Stage};
    use crate::bytes::{MemSource, fail_read};
    use crate::json::Value;
    use crate::load::commands::{self, Cmd};
    use crate::load::exec::run_with;
    use crate::load::layout::Layout;
    use crate::load::{
        EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, Options, Parsed, RUN_DIR, parse_args, status,
        target,
    };
    use crate::parttable::build::mbr_entry;
    use crate::probe;
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;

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

    const NETBSD: Bsd = Bsd {
        guest: "netbsd11",
        disk: "ld0",
        nodes: &["/dev/vdba"],
        first: true,
    };
    const OPENBSD: Bsd = Bsd {
        guest: "openbsd8",
        disk: "sd0",
        nodes: &["/dev/vdba"],
        first: true,
    };
    const DRAGONFLY: Bsd = Bsd {
        guest: "dragonfly6",
        disk: "vbd0",
        nodes: &["/dev/vdbs1a", "/dev/vdbs1d"],
        first: false,
    };
    const THREE: [&Bsd; 3] = [&NETBSD, &OPENBSD, &DRAGONFLY];

    const UNTOLD: &str = "this session's restore wrote the target, and what is on it now isn't told for the restore's own (";
    /// What status says beside a next stage.
    const HINT: &str = "# Give --erase /dev/vdb with the next stage, or it is refused: nothing on the disk shows that it is this session's restore.  With it, partition, assemble and format make their part anew over what is there (--only always does, --through where the stage isn't done above); open, mount, restore, boot and close wipe nothing\n";
    const ALL: [&str; 5] = ["--erase", "/dev/vdb", "--through", "close", "--commit"];

    /// A partition with nothing on it.
    static BLANK: [u8; 131_072] = [0; 131_072];

    /// A UFS or HAMMER2 with an identifier that says N.
    fn made(kind: &str, n: u8) -> Vec<u8> {
        let (mut img, id) = match kind {
            "hammer2" => (probe::hammer2::sample::image(), 0x4f),
            _ => (probe::ufs::sample::image(""), 65536 + 148),
        };
        img[id] = n;
        img
    }

    /// IMG with a softraid chunk's head on it, whose volume has a UUID of all
    /// BYTE.
    fn chunk(mut img: Vec<u8>, byte: u8) -> Vec<u8> {
        img[8192..8200].copy_from_slice(b"marcCRAM");
        img[8208..8224].copy_from_slice(&[byte; 16]);
        img
    }

    /// A file system that has no identifier.
    fn befs() -> Vec<u8> {
        probe::bfs::sample::image("Haiku")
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
        fails: Cell<Option<&'static str>>,
    }

    impl<'a> Rescue<'a> {
        fn new(of: &'a Bsd) -> Self {
            // autorewritten
            let guest = of.guest;
            let t = Tree::new(&format!("asmade-{guest}"));
            let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
            let text = std::fs::read_to_string(format!("{corpus}/{guest}/src.json")).unwrap();
            let lay = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
            let d = lay.disk(of.disk).unwrap();
            let id = d.table.as_ref().unwrap().id.as_deref();
            assert_eq!(id, Some("0x00000000"), "{guest}");

            let p = &d.parts[0];
            let mut mbr = vec![0u8; 512];
            let (start, len) = (p.start_lba as u32, p.sectors as u32);
            mbr_entry(&mut mbr, p.number as usize - 1, 0x80, 0xa9, start, len);
            mbr[510..].copy_from_slice(&[0x55, 0xaa]);
            let slice = format!("vdb{}", p.number);
            t.disk("vdb", "253:16", &mbr, 512)
                .file("/sys/block/vdb/size", "33554432\n")
                .partition(
                    "vdb",
                    &slice,
                    "253:17",
                    p.number,
                    p.start_lba,
                    p.sectors,
                    &mbr,
                )
                .file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");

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
            for (p, mode) in [("/k/pw", 0o600), ("/k", 0o700)] {
                let mode = std::fs::Permissions::from_mode(mode);
                std::fs::set_permissions(t.p(p), mode).unwrap();
            }
            let runner = FakeRunner::default().with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            );
            let r = Self {
                of,
                s: Sys::new(t.root(), Box::new(runner), true),
                t,
                lay,
                slice: format!("/dev/{slice}"),
                newfs: Cell::new(0),
                fails: Cell::new(None),
            };
            for n in of.nodes {
                r.put(n, &BLANK);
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

        /// So many times the restore's file systems were made in all.
        fn made_each(&self, times: usize) {
            let made = usize::from(self.newfs.get());
            assert_eq!(made, times * self.of.nodes.len(), "{}", self.of.guest);
        }

        /// What the command C does here.
        fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
            // autorewritten
            let w = c.argv.join(" ");
            if self.fails.get().is_some_and(|f| w.contains(f)) {
                self.fails.set(None);
                return Err("it failed".into());
            }
            let last = c.argv.last().map_or("", String::as_str);
            match c.argv.first().map_or("", String::as_str) {
                "newfs" => self.new_fs(&last.replacen("/dev/rvdb", "/dev/vdb", 1), "ufs"),
                "newfs_hammer2" => self.new_fs(last, "hammer2"),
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
            // autorewritten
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
            let all: Vec<String> = base.iter().chain(a).map(ToString::to_string).collect();
            match parse_args(&all).unwrap() {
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

        /// It ends well.  What it said.
        fn ok(&self, a: &[&str]) -> String {
            let (code, text, _) = self.go(a);
            assert_eq!(code, EXIT_OK, "{} {a:?}: {text}", self.of.guest);
            text
        }

        /// It stops at the first command with WHAT in it.
        fn fails_at(&self, what: &'static str, a: &[&str]) {
            self.fails.set(Some(what));
            let (code, text, _) = self.go(a);
            assert_eq!(code, EXIT_FAILED, "{} {what}: {text}", self.of.guest);
        }

        /// It is refused, and runs nothing.  What it said.
        fn runs_nothing(&self, a: &[&str]) -> String {
            let (code, text, ran) = self.go(a);
            let what = format!("{} {a:?}: {text}", self.of.guest);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, 0), "{what}");
            text
        }

        /// One stage, as a run of its own that names the disk again.
        fn only(&self, stage: &str) {
            self.ok(&["--erase", "/dev/vdb", "--only", stage, "--commit"]);
        }

        /// What status says, given A too.
        fn says(&self, a: &[&str]) -> (u8, String) {
            let o = self.opts(&[&["--only", "status"], a].concat());
            let (code, text, _) = status::run(&self.lay, &o, &self.s);
            (code, text)
        }

        /// Status without --erase, as ht1-bsd.sh asks after bko-rescue's
        /// restore: its exit, its text and its document.
        fn status(&self) -> (u8, String, Value) {
            let (code, text) = self.says(&[]);
            let o = self.opts(&["--only", "status", "--json"]);
            let doc = status::json_run(&self.lay, &o, &self.s).1;
            (code, text, crate::json::parse(&doc).unwrap())
        }

        /// Status refuses the disk, as something that isn't the restore's own.
        fn refused(&self, what: &str) {
            // autorewritten
            let (code, text, doc) = self.status();
            let what = format!("{} {what}: {text}{}", self.of.guest, doc.compact());
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{what}");
            assert!(text.contains(UNTOLD), "{what}");
            assert!(
                !text.contains("next:") && !text.contains("# Give"),
                "{what}"
            );
            Self::no_way_on(&doc, &what);
        }

        /// The document is what it was before status knew any of it: the
        /// problem, no stage, and no Go on.
        fn no_way_on(doc: &Value, what: &str) {
            assert!(doc.compact().contains(UNTOLD), "{what}");
            assert_eq!(doc.get_u64("exit"), Some(4), "{what}");
            assert_eq!(doc.get_bool("all_done"), Some(false), "{what}");
            assert_eq!(doc.get_str("next"), None, "{what}");
            assert!(doc.arr_at(&["stages"]).is_empty(), "{what}");
            let go_on = doc.at(&["resume", "go_on"]).and_then(Value::as_bool);
            assert_eq!(go_on, Some(false), "{what}");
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
            Self::no_way_on(&doc, &what);
        }

        fn finished(&self) {
            // autorewritten
            let (code, text, doc) = self.status();
            let what = format!("{}: {text}{}", self.of.guest, doc.compact());
            assert_eq!(code, EXIT_OK, "{what}");
            for s in ["partition", "format", "close"] {
                assert!(text.contains(&format!("\n{s:<10} done ")), "{what}");
            }
            let end = "next: nothing; every stage is done\n";
            assert!(text.ends_with(end) && !text.contains("--erase"), "{what}");
            assert_eq!(doc.get_u64("exit"), Some(0), "{what}");
            assert_eq!(doc.get_bool("all_done"), Some(true), "{what}");
            assert!(doc.arr_at(&["problems"]).is_empty(), "{what}");
            // Go on would be refused, and isn't offered.
            let resume = doc.at(&["resume"]).unwrap().compact();
            let why =
                r#"{"go_on":false,"why":["/dev/vdb: every stage is done, but only status can tell"#;
            assert!(resume.starts_with(why), "{what}");
            assert!(resume.ends_with(r#""stages":[]}"#), "{what}");
        }

        /// What load goes by, given A too: the targets, and what it would
        /// make there.
        fn plan(&self, a: &[&str]) -> (target::Prepared<'_>, Built) {
            let o = self.opts(a);
            let p = target::prepare(&self.lay, &o, &self.s);
            let built = commands::build(&self.lay, &o, &p.mapping);
            (p, built)
        }

        /// What is there once the stage ENDED has, where load makes what
        /// CHANGE leaves of its plan.
        fn there(&self, ended: Stage, change: impl FnOnce(&mut Built)) -> Option<String> {
            let (p, mut built) = self.plan(&[]);
            change(&mut built);
            super::there(ended, &self.lay, &p.mapping, &p.system, &built, &self.s)
        }

        /// The marks that a format stage with A writes: each file and its text.
        fn marks(&self, a: &[&str]) -> Vec<(String, String)> {
            super::marks(Stage::Format, &self.lay, &self.opts(a), &self.s)
        }

        /// Whether TGTS hold what load made, for a status with A.
        fn as_made(&self, tgts: &[&str], a: &[&str]) -> bool {
            let (p, built) = self.plan(a);
            super::as_made(tgts, &self.lay, &p.mapping, &p.system, &built, &self.s)
        }
    }

    /// t2h-20261227T0202-c510's netbsd11, openbsd8 and dragonfly6 +rescue:
    /// `--only status` after a restore that ended refused the disk as one that
    /// something else may have written on.
    #[test]
    fn a_finished_netbsd_restore_is_known() {
        finished_is_known(&NETBSD);
    }

    #[test]
    fn a_finished_openbsd_restore_is_known() {
        finished_is_known(&OPENBSD);
    }

    #[test]
    fn a_finished_dragonfly_restore_is_known() {
        finished_is_known(&DRAGONFLY);
    }

    fn finished_is_known(of: &Bsd) {
        // autorewritten
        let r = Rescue::new(of);
        r.ok(&ALL);
        r.made_each(1);
        r.finished();
        // Every other run is refused without --erase, as it was.
        for [how, stage] in [
            ["--through", "close"],
            ["--only", "partition"],
            ["--only", "format"],
            ["--only", "mount"],
            ["--only", "restore"],
            ["--only", "close"],
        ] {
            let text = r.runs_nothing(&[how, stage, "--commit"]);
            assert!(text.contains(UNTOLD), "{how} {stage}: {text}");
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
        // autorewritten
        let ext = probe::ext::sample::image(0, 0, 0, "other");
        for of in THREE {
            let r = Rescue::new(of);
            r.ok(&ALL);
            for node in of.nodes {
                let was = std::fs::read(r.t.p(node)).unwrap();
                let hammer2 = node.ends_with('d');
                r.new_fs(node, if hammer2 { "hammer2" } else { "ufs" });
                r.refused("made anew");
                r.put(node, &ext);
                r.refused("another kind");
                r.put(node, &BLANK);
                r.refused("zeroed");
                // Beside it, where the restore's own shows still.
                let mut both = was.clone();
                both[1024..2048].copy_from_slice(&ext[1024..2048]);
                let on = probe::probe_all(&MemSource(both.clone()));
                assert_eq!(on.len(), 2, "{node}");
                r.put(node, &both);
                r.refused("another over it");
                r.put(node, &was);
                r.finished();
            }
            // Nothing says what load made there.
            let marks = format!("{RUN_DIR}/{}", super::MADE);
            std::fs::remove_dir_all(r.t.p(&marks)).unwrap();
            r.refused("no mark");
        }
    }

    /// Nor is it this layout's restore where the record is another dump's, or
    /// the table isn't the source's any more: never "nothing".
    #[test]
    fn another_table_or_dump_is_not_finished() {
        // autorewritten
        for of in THREE {
            let mut r = Rescue::new(of);
            r.ok(&ALL);
            let table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
            let mut other = table.clone();
            let slot = r.lay.disk(of.disk).unwrap().parts[0].number as usize - 1;
            // (The low byte of its length.)
            other[446 + 16 * slot + 12] ^= 8;
            r.t.file("/dev/vdb", other);
            let (_, text, doc) = r.status();
            assert!(text.ends_with("next: partition\n"), "{text}");
            assert!(text.contains("its table isn't the source's"), "{text}");
            assert_eq!(doc.get_bool("all_done"), Some(false));
            r.t.file("/dev/vdb", table);
            r.finished();
            // With no record of this dump's, nothing says that load wrote it.
            let mut v = r.lay.v.clone();
            v.put("generated", "2026-12-02T02:00:00Z");
            r.lay = Layout::from_json(v).unwrap();
            let d = r.lay.disk(of.disk).unwrap();
            let system = r.plan(&[]).0.system;
            let vdb = system.disk("vdb").unwrap();
            assert!(!target::load_wrote(&r.lay, d, vdb, &r.s));
            r.runs_nothing(&["--through", "close", "--commit"]);
        }
    }

    /// A restore that stopped is never "nothing": status says how far it is.
    #[test]
    fn an_unfinished_restore_says_which_stage_is_next() {
        // autorewritten
        for of in THREE {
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

    /// A format stage that failed, and was done anew.
    #[test]
    fn a_failed_format_goes_on_with_erase() {
        for of in THREE {
            let r = Rescue::new(of);
            r.fails_at("newfs", &ALL);
            r.ok(&ALL);
            r.made_each(1);
            r.finished();
        }
    }

    /// A copy or a boot stage that failed, then close: not finished.  And what
    /// status says beside the next stage is so: without --erase nothing runs;
    /// with it the restore goes on and keeps its file systems, but for the
    /// stages that make them.
    #[test]
    fn going_on_with_erase_keeps_what_is_done() {
        // autorewritten
        for of in THREE {
            for fails in ["rustic-bko", "log-copy"] {
                let r = Rescue::new(of);
                r.fails_at(fails, &ALL);
                r.only("close");
                r.unfinished(&["partition", "format", "close"], "mount");
                // (--erase answers it: the rows are the same, and no hint.)
                let erase = r.says(&["--erase", "/dev/vdb"]).1;
                assert_eq!(r.says(&[]).1.replace(HINT, ""), erase);
                r.runs_nothing(&["--only", "mount", "--commit"]);
                r.runs_nothing(&["--through", "close", "--commit"]);
                let table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
                for s in ["mount", "restore", "boot", "close"] {
                    r.only(s);
                }
                r.finished();
                r.made_each(1);
                // Or all at once.
                let r = Rescue::new(of);
                r.fails_at(fails, &ALL);
                r.only("close");
                let text = r.ok(&ALL);
                for s in ["partition", "format"] {
                    let skipped = format!("# ---- {s}: done already\n");
                    assert!(text.contains(&skipped), "{text}");
                }
                r.made_each(1);
                assert_eq!(std::fs::read(r.t.p("/dev/vdb")).unwrap(), table);
                r.finished();
                r.only("format");
                r.made_each(2);
            }
        }
    }

    /// A format stage that failed: what it made in part, nobody marked.
    #[test]
    fn a_format_stage_that_failed_is_not_finished() {
        // autorewritten
        for of in THREE {
            let r = Rescue::new(of);
            r.ok(&ALL);
            r.only("partition");
            // (On the old partitions, the old file systems show.)
            let (_, text) = r.says(&[]);
            assert!(!text.contains("next: nothing"), "{text}");
            // The last of them.
            let newfs = match of.nodes.len() {
                1 => "newfs",
                _ => "newfs_hammer2",
            };
            r.fails_at(
                newfs,
                &["--erase", "/dev/vdb", "--only", "format", "--commit"],
            );
            let (_, text, doc) = r.status();
            assert!(!text.contains("next: nothing"), "{text}");
            assert_eq!(doc.get_bool("all_done"), Some(false), "{text}");
        }
    }

    /// Each kind of line a mark has, in the order of the places.  Marks of an
    /// older build are read by a newer one, so the text stays as it is.
    #[test]
    fn a_line_says_what_a_place_holds() {
        // autorewritten
        let r = Rescue::new(&OPENBSD);
        r.new_fs("/dev/vdba", "ufs");
        let ufs = "/dev/vdba ufs 6a1b2c3d01020301\n";
        // (There is no raw device of the others, so they have no line.)
        let there = || r.there(Stage::Partition, |_| {}).unwrap();
        assert_eq!(there(), ufs);
        // It is the raw device that is read, but the node that is named.
        r.t.file("/dev/vdba", BLANK)
            .file("/dev/vdb", befs())
            .file("/dev/rvdb", BLANK)
            .file("/dev/rvdb4", chunk(befs(), 0xab))
            .symlink("/dev/rvdbb", "gone");
        let id = "ab".repeat(16);
        let others = format!("/dev/vdb -\n/dev/vdb4 befs - softraid {id}\n/dev/vdbb unreadable\n");
        assert_eq!(there(), others + ufs);
    }

    /// What load made has to be there, readable and with an identifier, or
    /// there is no mark.  Of what it didn't make the line just says so.
    #[test]
    fn what_load_made_needs_an_identifier() {
        // autorewritten
        let r = Rescue::new(&OPENBSD);
        let node = "/dev/vdba";
        let there = |ended| r.there(ended, |_| {});
        for (img, line) in [
            (BLANK.to_vec(), "/dev/vdba -\n"),
            (befs(), "/dev/vdba befs -\n"),
        ] {
            r.put(node, &img);
            assert_eq!(there(Stage::Partition).unwrap(), line);
            assert_eq!(there(Stage::Assemble).unwrap(), line);
            assert_eq!(there(Stage::Format), None, "{line}");
        }
        // One is enough, whichever of the things there has it.
        r.put(node, &chunk(befs(), 0xab));
        assert!(there(Stage::Format).is_some());
        // A bad sector, though the file system shows.
        r.new_fs(node, "ufs");
        assert!(there(Stage::Format).is_some());
        fail_read(&r.t.p("/dev/rvdba"), 8192);
        assert_eq!(there(Stage::Partition).unwrap(), "/dev/vdba unreadable\n");
        assert_eq!(there(Stage::Format), None);
        std::fs::remove_file(r.t.p("/dev/rvdba")).unwrap();
        assert_eq!(there(Stage::Partition).unwrap(), "");
        assert_eq!(there(Stage::Format), None);
    }

    /// Softraid's chunk, which no probe knows, shows by its volume's UUID.
    #[test]
    fn a_softraid_chunk_needs_its_whole_head() {
        // autorewritten
        let r = Rescue::new(&OPENBSD);
        let whole = chunk(vec![0; 8224], 0);
        let mut other = whole.clone();
        other[8199] = b'N';
        let zeros = format!("/dev/vdba softraid {}\n", "0".repeat(32));
        for (img, line) in [
            (&whole[..], &*zeros),
            (&whole[..8223], "/dev/vdba -\n"),
            (&whole[..8199], "/dev/vdba -\n"),
            (&whole[..8192], "/dev/vdba -\n"),
            (&other, "/dev/vdba -\n"),
        ] {
            r.put("/dev/vdba", img);
            let there = r.there(Stage::Partition, |_| {});
            assert_eq!(there.as_deref(), Some(line), "{} bytes", img.len());
        }
    }

    /// A container shows by its own identifier; what is in one that shows
    /// none, nothing tells from another's.
    #[test]
    fn what_is_in_a_container_goes_by_the_containers_identifier() {
        // autorewritten
        let r = Rescue::new(&OPENBSD);
        r.put("/dev/vdba", &chunk(BLANK.to_vec(), 0xab));
        let line = format!("/dev/vdba softraid {}\n", "ab".repeat(16));
        let in_volume = |b: &mut Built| b.filesystems[0].0 = "/dev/0123456789abcdef.a".into();
        let in_pool = |b: &mut Built| b.pools.push("tank".into());
        // Assemble makes the volume on vdba.
        let on_chunk = |b: &mut Built| {
            in_volume(b);
            let mut bioctl = b.stage(Stage::Format)[0].clone();
            bioctl.argv = vec!["bioctl".into(), "/dev/vdba".into()];
            b.stages.retain(|(s, _)| *s != Stage::Assemble);
            b.stages.push((Stage::Assemble, vec![bioctl]));
        };
        assert_eq!(r.there(Stage::Format, |_| {}).unwrap(), line);
        assert_eq!(r.there(Stage::Partition, in_volume).unwrap(), line);
        assert_eq!(r.there(Stage::Partition, in_pool).unwrap(), line);
        for ended in [Stage::Assemble, Stage::Format] {
            assert_eq!(r.there(ended, in_volume), None);
            assert_eq!(r.there(ended, in_pool), None);
            assert_eq!(r.there(ended, on_chunk).unwrap(), line);
        }
        r.put("/dev/vdba", &BLANK);
        assert_eq!(r.there(Stage::Assemble, on_chunk), None);
        assert!(r.there(Stage::Partition, on_chunk).is_some());
    }

    /// Where what is on the disks says whose it is, there are no marks.
    #[test]
    fn only_a_target_that_shows_nothing_of_the_layouts_gets_marks() {
        // autorewritten
        let mut r = Rescue::new(&NETBSD);
        // Nothing to tell the file system by.
        assert!(r.marks(&[]).is_empty());
        r.new_fs("/dev/vdba", "ufs");
        let marks = r.marks(&[]);
        let (file, text) = &marks[0];
        assert_eq!(marks.len(), 1);
        assert!(file.starts_with(&format!("{RUN_DIR}/made/")), "{file}");
        let (own, lines) = text.split_once('\n').unwrap();
        assert!(own.starts_with("disk vdb "), "{own}");
        assert_eq!(Some(lines), r.there(Stage::Format, |_| {}).as_deref());

        // The layout's table shows by a signature.
        r.lay.disks[0].table.as_mut().unwrap().id = Some("0x04030201".into());
        let mut table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
        table[440..444].copy_from_slice(&[1, 2, 3, 4]);
        r.t.file("/dev/vdb", &table);
        assert!(r.marks(&[]).is_empty());
        // A second disk's doesn't, so both get them.
        let mut second = r.lay.disks[0].clone();
        second.name = "ld1".into();
        second.parts.clear();
        r.lay.disks.push(second);
        r.t.disk("vdc", "253:32", &[0; 4096], 512);
        let two = r.marks(&["--map", "ld1=vdc"]);
        assert_eq!(two.len(), 2);
        assert!(two[0].1.starts_with("disk vdb ") && two[1].1.starts_with("disk vdc "));

        // Linux: not even a look at the disks, which would warn of this one.
        std::fs::remove_file(r.t.p("/dev/vdb")).unwrap();
        r.lay.v.get_mut("os").unwrap().put("family", "linux");
        let warned = r.s.warnings().len();
        assert!(r.marks(&[]).is_empty());
        assert_eq!(r.s.warnings().len(), warned);
    }

    /// Every target asked about has to have a mark of its own that says, line
    /// for line, what is on all of them.
    #[test]
    fn a_mark_speaks_for_all_the_targets() {
        // autorewritten
        let mut r = Rescue::new(&NETBSD);
        let mut second = r.lay.disks[0].clone();
        second.name = "ld1".into();
        second.parts.clear();
        r.lay.disks.push(second);
        r.t.disk("vdc", "253:32", &BLANK, 512);
        r.new_fs("/dev/vdba", "ufs");
        let map = ["--map", "ld1=vdc"];
        let marks = r.marks(&map);
        for (file, text) in &marks {
            r.t.file(file, text);
        }
        let both = ["vdb", "vdc"];
        for tgts in [&both[..], &["vdb"], &["vdc"]] {
            assert!(r.as_made(tgts, &map), "{tgts:?}");
        }
        assert!(!r.as_made(&[], &map));
        assert!(!r.as_made(&["vdb", "vdz"], &map));
        // A change on one refuses the other too.
        r.t.file("/dev/vdc", befs());
        assert!(!r.as_made(&["vdb"], &map));
        r.t.file("/dev/vdc", BLANK);

        let (file, text) = &marks[1];
        let (own, lines) = text.split_once('\n').unwrap();
        for other in [
            String::new(),
            own.into(),
            lines.into(),
            text.trim_end().into(),
            format!("{text}/dev/vdc9 -\n"),
        ] {
            r.t.file(file, &other);
            assert!(r.as_made(&["vdb"], &map));
            assert!(!r.as_made(&both, &map), "{other}");
        }
        r.t.file(file, text);
        assert!(r.as_made(&both, &map));
    }

    /// A mark isn't surely about a disk that has another's serial.
    #[test]
    fn a_twins_mark_is_not_taken() {
        // autorewritten
        let r = Rescue::new(&NETBSD);
        r.t.file("/sys/block/vdb/serial", "S1\n");
        r.new_fs("/dev/vdba", "ufs");
        let (file, text) = r.marks(&[]).remove(0);
        r.t.file(&file, text);
        assert!(r.as_made(&["vdb"], &[]));
        r.t.disk("vdc", "253:32", &[0; 4096], 512)
            .file("/sys/block/vdc/size", "33554432\n")
            .file("/sys/block/vdc/serial", "S1\n");
        assert!(!r.as_made(&["vdb"], &[]));
        // Nor one that was written while the twin was there.
        let (file, text) = r.marks(&[]).remove(0);
        r.t.file(&file, text);
        std::fs::remove_dir_all(r.t.p("/sys/block/vdc")).unwrap();
        assert!(!r.as_made(&["vdb"], &[]));
    }
}
