//! The one question about what bko-backup left out.
//!
//! bko-backup leaves out what its setup is told to, and some things that
//! setup has no question for, which it only says.  The layout in its
//! system.json lists them all, in words (`storage.left_out`;
//! docs/design/bko-backup.md, "system.json"); no dump does.
//!
//! With that list, a run that would erase something on a target that isn't
//! blank asks: a plan problem, `only_copy`, says what isn't in the backup,
//! and `--accept-empty /dev/TARGET` answers it.  Nothing works out whether
//! any of it is on that disk.  What this rescue session's load wrote there
//! isn't asked about.
//!
//! What the list hasn't (an old pool of an imported one's name, a file
//! system nothing mounted), this question doesn't name.  Such a thing keeps
//! a question of its own (load/unbacked.rs), which --accept-empty with the
//! target doesn't answer.
//! What the list has is marked at its device too, and `is` tells it.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD};
use super::layout::Layout;
use super::target::{self, Mapping, System, TargetDisk};
use super::{Options, status};
use crate::bytes::{ByteSource, is_zero};
use crate::json::Value;
use crate::sys::Sys;

/// Whether source device DEV is marked as left out: the list has it, so the
/// other notes and questions about what comes back empty pass it by.
pub(super) fn is(layout: &Layout, dev: &str) -> bool {
    layout
        .device(dev)
        .is_some_and(|d| d.get("left_out").is_some())
}

/// How much of the list is named (Docker's datasets may be hundreds).
const NAMED: usize = 8;

/// The list in words, cut after `NAMED`; None where LAYOUT has none.
fn listed(layout: &Layout) -> Option<String> {
    // autorewritten
    let list = layout.arr(&["storage", "left_out"]).iter();
    let things: Vec<&str> = list.filter_map(Value::as_str).collect();
    match things.len() {
        0 => None,
        n if n <= NAMED => Some(things.join(", ")),
        n => {
            let named = things[..NAMED].join(", ");
            Some(format!("{named} and {} more", n - NAMED))
        }
    }
}

/// Whether T holds nothing, and that can be read: its first `ZERO_HEAD`
/// bytes, or all of a smaller one, are there and zero.  (`TargetDisk::blank`
/// is true too of a disk that can't be read, and of data nothing
/// recognises.)
pub(super) fn blank(sys: &Sys, t: &TargetDisk) -> bool {
    t.blank()
        && sys.open_dev(&t.path()).is_some_and(|disk| {
            let head = disk.read_at(0, ZERO_HEAD as usize);
            let whole = head.len() as u64 == disk.size().min(ZERO_HEAD);
            whole && !head.is_empty() && is_zero(&head)
        })
}

/// A plan problem for each target that isn't blank and that this run would
/// erase something on, where LAYOUT lists something as left out.  WRITES, as
/// `plan::would_run` has them: per pair of MAPPING, in its order, the target
/// and the stages that make something anew on it.
pub(super) fn problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    writes: impl FnOnce() -> Vec<(String, Vec<&'static str>)>,
) -> Vec<Problem> {
    // autorewritten
    let Some(things) = listed(layout) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ((src, _), (tgt, stages)) in mapping.pairs.iter().zip(writes()) {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(&tgt)) else {
            continue;
        };
        let ours = target::load_wrote(layout, d, t, sys)
            || status::partition_unfinished_on(layout, src, t, sys);
        let answered = opts.accept_empty.contains(&t.path());
        // DECISION(left-out-ask-every-disk): where bko-backup left something out, load asks about
        // every target that isn't blank. Alternative: work out which disk holds it, and ask about
        // that one alone. User, 2026-12-24.
        if stages.is_empty() || ours || answered || blank(sys, t) {
            continue;
        }
        out.push(only_copy(t, &things));
    }
    out
}

/// The question about target T, where THINGS aren't in the backup.
fn only_copy(t: &TargetDisk, things: &str) -> Problem {
    // autorewritten
    let dev = t.path();
    let holds = if !t.signatures.is_empty() {
        t.signatures.join("; ")
    } else if t.table.is_some() {
        "a partition table".to_string()
    } else {
        "bko-holt can't tell what is on it".to_string()
    };
    Problem::new(
        ProblemCode::OnlyCopy,
        format!(
            "{dev}: it isn't blank ({holds}), and the restore would erase everything on it; not in the backup, as bko-backup left it out: {things}; copy off what you still need, or give --accept-empty {dev} to restore all the same"
        ),
    )
    .with("dev", dev.as_str())
    .with("target", t.b.name.as_str())
    .with("type", "")
    .with("mount", "")
    .with("left_out", things)
    .with("contents", t.signatures.clone())
}

/// The plan's note of what LAYOUT lists.
pub(super) fn note(layout: &Layout) -> Option<String> {
    let things = listed(layout)?;
    Some(format!(
        "not in the backup, as bko-backup left it out: {things}: it comes back empty, or not at all"
    ))
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is a target that `problems` may ask
    /// about.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        let Some(disk) = name.strip_prefix("/dev/") else {
            return false;
        };
        let mut pairs = self.names.mapping.pairs.iter();
        pairs.any(|(_, tgt)| tgt == disk) && listed(self.layout).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blockdev::BlockDev;
    use crate::load::{Stage, commands, status};
    use crate::parttable::{Mbr, Table};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// A layout of the disks vda, vdb and vdc, with LIST as
    /// `storage.left_out` (None: it has none).
    fn layout(list: Option<Value>) -> Layout {
        // autorewritten
        let mut v = crate::json::parse(
            r#"{"format": "bko-holt", "schema": 1, "os": {"id": "debian", "version_id": "13"},
                "storage": {"disks": [
                    {"name": "vda", "content": {"type": "ext4"}},
                    {"name": "vdb", "left_out": true, "content": null},
                    {"name": "vdc", "partitions": [
                        {"name": "vdc1", "left_out": {"type": "crypto_LUKS"}, "content": null},
                        {"name": "vdc2", "left_out": false, "content": null},
                        {"name": "vdc3", "left_out": null, "content": null}]}]}}"#,
        )
        .unwrap();
        if let Some(list) = list {
            v.at_mut(&["storage"]).unwrap().put("left_out", list);
        }
        Layout::from_json(v).unwrap()
    }

    fn of(list: &[&str]) -> Layout {
        layout(Some(list.to_vec().into()))
    }

    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    /// Target disk NAME with SIGNATURES on it.
    fn disk(name: &str, signatures: &[&str]) -> TargetDisk {
        // autorewritten
        TargetDisk {
            b: BlockDev {
                name: name.into(),
                size_bytes: 1 << 30,
                ..BlockDev::default()
            },
            parts: vec![],
            table: None,
            signatures: signatures.iter().map(ToString::to_string).collect(),
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        }
    }

    /// The mark counts by being there, whatever it says.
    #[test]
    fn a_marked_device() {
        // autorewritten
        let l = of(&[]);
        for (dev, marked) in [
            ("vda", false),
            ("vdb", true),
            ("vdc", false),
            ("vdc1", true),
            ("vdc2", true),
            ("vdc3", true),
            ("vdz", false),
        ] {
            assert_eq!(is(&l, dev), marked, "{dev}");
        }
    }

    /// The list in a sentence, a long one cut; no note where there is none.
    #[test]
    fn what_is_noted() {
        // autorewritten
        let noted = |things: &str| {
            Some(format!(
                "not in the backup, as bko-backup left it out: {things}: it comes back empty, or not at all"
            ))
        };
        assert_eq!(note(&layout(None)), None);
        assert_eq!(note(&layout(Some("/data".into()))), None);
        assert_eq!(note(&of(&[])), None);
        // (What isn't text is passed over.)
        assert_eq!(note(&layout(Some(vec![1, 2].into()))), None);
        let mixed = crate::json::parse(r#"[7, null, "x"]"#).unwrap();
        assert_eq!(note(&layout(Some(mixed))), noted("x"));
        let ten = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        assert_eq!(note(&of(&ten[..1])), noted("a"));
        assert_eq!(note(&of(&ten[..8])), noted("a, b, c, d, e, f, g, h"));
        assert_eq!(
            note(&of(&ten[..9])),
            noted("a, b, c, d, e, f, g, h and 1 more")
        );
        assert_eq!(note(&of(&ten)), noted("a, b, c, d, e, f, g, h and 2 more"));
    }

    #[test]
    fn a_blank_target() {
        // autorewritten
        const HEAD: usize = 4 << 20;
        let zeros_but = |len: usize, at: usize| {
            let mut image = vec![0; len];
            image[at] = 1;
            image
        };
        let t = Tree::new("left-out-blank");
        t.file("/dev/zeros", vec![0; HEAD + 512])
            .file("/dev/small", vec![0; 512])
            .file("/dev/small_end", zeros_but(512, 511))
            .file("/dev/empty", "")
            .file("/dev/first", zeros_but(HEAD + 512, 0))
            .file("/dev/last", zeros_but(HEAD + 512, HEAD - 1))
            .file("/dev/past", zeros_but(HEAD + 512, HEAD))
            .file("/dev/unread", vec![0; HEAD]);
        // (Its first MiB can be read.)
        crate::bytes::fail_read(&t.p("/dev/unread"), 1 << 20);
        for (name, is_blank) in [
            ("zeros", true),
            ("small", true),
            ("small_end", false),
            ("empty", false),
            ("first", false),
            ("last", false),
            ("past", true),
            ("unread", false),
        ] {
            assert_eq!(blank(&sys(&t), &disk(name, &[])), is_blank, "{name}");
        }
        // One that can't be opened, or isn't as not root.
        let s = sys(&t);
        assert!(!blank(&s, &disk("gone", &[])));
        assert_eq!(s.warnings().len(), 1, "{:?}", s.warnings());
        let not_root = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert!(!blank(&not_root, &disk("zeros", &[])));
        // What the scan found something on isn't opened.
        let s = sys(&t);
        assert!(!blank(&s, &disk("gone", &["gone: ext4"])));
        assert_eq!(s.warnings(), Vec::<String>::new());
    }

    /// A run that would restore vda, vdb and vdc of a layout onto sda, sdb
    /// and sdc.  None of those is in /dev, so a look at whether one is blank
    /// leaves a warning.
    struct Run {
        t: Tree,
        layout: Layout,
        opts: Options,
        system: System,
        mapping: Mapping,
        /// The stages that would erase something, per target.
        stages: Vec<Vec<&'static str>>,
    }

    impl Run {
        fn new() -> Self {
            // autorewritten
            let pairs = [("vda", "sda"), ("vdb", "sdb"), ("vdc", "sdc")];
            Self {
                t: Tree::new("left-out-run"),
                layout: of(&["/data", "/srv"]),
                opts: Options::new("l.json"),
                system: System {
                    disks: ["sda", "sdb", "sdc"].map(|name| disk(name, &[])).into(),
                    mounts: vec![],
                    pools: vec![],
                    pvs: vec![],
                    devs: vec![],
                    swaps: vec![],
                },
                mapping: Mapping {
                    pairs: pairs.map(|(s, t)| (s.into(), t.into())).into(),
                    ..Mapping::default()
                },
                stages: vec![vec!["partition"]; 3],
            }
        }

        fn problems(&self, sys: &Sys) -> Vec<Problem> {
            // autorewritten
            let targets = self.mapping.pairs.iter().map(|(_, t)| t.clone());
            let writes = || targets.zip(self.stages.clone()).collect();
            problems(
                &self.layout,
                &self.opts,
                sys,
                &self.system,
                &self.mapping,
                writes,
            )
        }

        /// The targets asked about, and those looked at (`Run`'s doc).
        fn asked_and_opened(&self) -> (Vec<String>, Vec<String>) {
            // autorewritten
            let sys = sys(&self.t);
            let asked = self.problems(&sys);
            let asked = asked.iter().filter_map(|p| p.str_field("target"));
            let opened = sys.warnings();
            let opened = opened
                .iter()
                .filter_map(|w| w.strip_prefix("/dev/")?.split(':').next());
            (
                asked.map(str::to_string).collect(),
                opened.map(str::to_string).collect(),
            )
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// The question's text and fields, for each kind of target.
    #[test]
    fn what_is_asked() {
        // autorewritten
        let mut run = Run::new();
        run.system.disks[0] = disk("sda", &["sda1: ext4 UUID=1", "sda2: swap"]);
        // (With a table too, what is on it is said.)
        for disk in &mut run.system.disks[..2] {
            disk.table = Some(Table::Mbr(Mbr {
                disk_signature: 1,
                boot_code: vec![],
                parts: vec![],
                problems: vec![],
            }));
        }
        let asked = run.problems(&sys(&run.t));
        assert_eq!(asked.len(), 3);
        for (p, (name, holds, contents)) in asked.iter().zip([
            (
                "sda",
                "sda1: ext4 UUID=1; sda2: swap",
                &["sda1: ext4 UUID=1", "sda2: swap"][..],
            ),
            ("sdb", "a partition table", &[]),
            ("sdc", "bko-holt can't tell what is on it", &[]),
        ]) {
            let text = format!(
                "/dev/{name}: it isn't blank ({holds}), and the restore would erase everything on it; not in the backup, as bko-backup left it out: /data, /srv; copy off what you still need, or give --accept-empty /dev/{name} to restore all the same"
            );
            let expected = Problem::new(ProblemCode::OnlyCopy, text)
                .with("dev", format!("/dev/{name}"))
                .with("target", name)
                .with("type", "")
                .with("mount", "")
                .with("left_out", "/data, /srv")
                .with("contents", contents.to_vec());
            assert_eq!(p.to_json().compact(), expected.to_json().compact());
        }
    }

    /// Which targets are asked about, and that the others aren't opened.
    #[test]
    fn who_is_asked_about() {
        // autorewritten
        let all = names(&["sda", "sdb", "sdc"]);
        let run = Run::new();
        assert_eq!(run.asked_and_opened(), (all.clone(), all.clone()));

        // One that is blank.
        run.t.file("/dev/sdb", vec![0; 512]);
        assert_eq!(
            run.asked_and_opened(),
            (names(&["sda", "sdc"]), names(&["sda", "sdc"]))
        );

        // One with something on it is known not to be, unopened.
        let mut run = Run::new();
        run.system.disks[1] = disk("sdb", &["sdb: ext4"]);
        assert_eq!(run.asked_and_opened(), (all, names(&["sda", "sdc"])));

        // One that --accept-empty names, by its path only.
        let mut run = Run::new();
        run.opts.accept_empty = names(&["/dev/sda", "sdb"]);
        assert_eq!(
            run.asked_and_opened(),
            (names(&["sdb", "sdc"]), names(&["sdb", "sdc"]))
        );

        // One that nothing would be erased on.
        let mut run = Run::new();
        run.stages[0].clear();
        assert_eq!(
            run.asked_and_opened(),
            (names(&["sdb", "sdc"]), names(&["sdb", "sdc"]))
        );

        // A pair whose source or target isn't there.
        let mut run = Run::new();
        run.mapping.pairs[0].0 = "vdz".into();
        run.mapping.pairs[1].1 = "sdz".into();
        assert_eq!(run.asked_and_opened(), (names(&["sdc"]), names(&["sdc"])));
    }

    /// Not about what this rescue session's load wrote: a table it wrote (its
    /// record says so), or began to (the partition stage's mark).
    #[test]
    fn loads_own_targets() {
        // autorewritten
        let run = Run::new();
        let s = sys(&run.t);
        let (d, t) = (run.layout.disk("vda").unwrap(), &run.system.disks[0]);
        let record = target::table_record_text(&run.layout, d, t, &s);
        run.t.file(&target::table_record("sda"), record);
        let others = names(&["sdb", "sdc"]);
        assert_eq!(run.asked_and_opened(), (others.clone(), others));
        // (One of a layout made at another time isn't this one's.)
        let mut other = of(&[]);
        other.v.put("generated", "2026-01-01T00:00:00Z");
        let record = target::table_record_text(&other, d, t, &s);
        run.t.file(&target::table_record("sda"), record);
        let all = names(&["sda", "sdb", "sdc"]);
        assert_eq!(run.asked_and_opened(), (all.clone(), all));

        let run = Run::new();
        let pairs = run.mapping.pairs[1..].to_vec();
        let began_on = Mapping {
            pairs,
            ..Mapping::default()
        };
        let mark = status::partition_unfinished_text(&run.layout, &began_on, &run.system, &s);
        run.t
            .file(&status::unfinished_marker(Stage::Partition), mark);
        assert_eq!(run.asked_and_opened(), (names(&["sda"]), names(&["sda"])));
    }

    /// What the run writes is worked out once, and only where there is a list.
    #[test]
    fn writes_asked_for_once() {
        // autorewritten
        let mut run = Run::new();
        let calls = std::cell::Cell::new(0);
        let count = |run: &Run| {
            calls.set(0);
            let writes = || {
                calls.set(calls.get() + 1);
                // (By position: the first pair's, though it names another
                // target.  The rest have none, and aren't asked about.)
                vec![("sdb".to_string(), vec!["format"])]
            };
            let found = problems(
                &run.layout,
                &run.opts,
                &sys(&run.t),
                &run.system,
                &run.mapping,
                writes,
            );
            let asked = found.iter().filter_map(|p| p.str_field("target"));
            (asked.map(str::to_string).collect(), calls.get())
        };
        assert_eq!(count(&run), (names(&["sdb"]), 1));
        run.mapping.pairs.clear();
        assert_eq!(count(&run), (names(&[]), 1));
        run.layout = of(&[]);
        assert_eq!(count(&run), (names(&[]), 0));
    }

    /// --accept-empty with a target's path answers something where there is
    /// a list; elsewhere, and with any other name, the plan refuses it.
    #[test]
    fn accept_empty_with_a_target() {
        // autorewritten
        let refused = |layout: &Layout, name: &str| {
            let mut run = Run::new();
            run.opts.accept_empty = names(&[name]);
            let built = commands::build(layout, &run.opts, &run.mapping);
            let start = format!("--accept-empty {name}: ");
            built.problems.iter().any(|p| p.starts_with(&start))
        };
        let with_list = of(&["/data"]);
        for (name, is_refused) in [
            ("/dev/sda", false),
            ("/dev/sdc", false),
            ("sda", true),
            ("/dev/sdz", true),
            ("/dev/vda", true),
        ] {
            assert_eq!(refused(&with_list, name), is_refused, "{name}");
            assert!(refused(&of(&[]), name), "{name}");
        }
    }
}
