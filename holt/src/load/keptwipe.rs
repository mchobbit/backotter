//! When assemble may clear a container whose LUKS2 header the backup kept
//! (`Builder::kept_wipe`).  That header brings the source's volume key back,
//! so a container closed after a restore still opens to what was restored:
//! a second assemble over it would lose that data, where elsewhere it only
//! makes the container anew with a new volume key.
//!
//! So assemble may clear one only where this session's partition stage has
//! just emptied the disk.  `emptied_marker` says so: written at that stage's
//! end beside its records, and gone from the moment anything could be put
//! into the new file systems (`ends`).  An assemble that failed is run again
//! as ever.  Everything else is refused before the run writes anything
//! (`problems`, part of every plan and writing run), and `guard` looks at
//! the disks themselves once more when assemble runs.
//!
//! Nothing here does anything for a layout with no kept header.

use super::codes::{Problem, ProblemCode};
use super::commands::{Built, Cmd};
use super::layout::Layout;
use super::plan::WouldRun;
use super::status::restore_mark_text;
use super::target::{self, Mapping, System};
use super::{Options, RUN_DIR, Stage, shell_quote};
use crate::sys::Sys;

/// A container assemble clears before it writes its kept header back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptWipe {
    /// The source's name for what holds it.
    pub under: String,
    /// The node of that here.
    pub dev: String,
    /// The source disks it sits on (`Builder::disks_under`).
    pub disks: Vec<String>,
}

/// The file that says nothing has been restored since the targets were
/// emptied.  It holds `restore_mark_text`, and is there from the end of a
/// partition stage until the mount stage (`ends`).  In `RUN_DIR`, so a
/// reboot forgets it, as it does the partition records.
pub fn emptied_marker() -> String {
    format!("{RUN_DIR}/emptied")
}

/// Whether reaching stage S (run, or skipped as done already) ends what
/// `emptied_marker` says.  MOUNTED: something is mounted under the target.
pub(crate) fn ends(s: Stage, mounted: bool) -> bool {
    // autorewritten
    match s {
        // From mount on, the administrator too may put files into the tree
        // (a restore without --repo).
        Stage::Mount | Stage::Restore | Stage::Boot | Stage::Snapshots => true,
        // With nothing mounted, it only lets go of what a failed assemble
        // left open.
        Stage::Close => mounted,
        _ => false,
    }
}

/// Assemble's first step where it clears any of KEPT: all of them are
/// looked at before the first is touched.  One that is open (a holder in
/// SYSFS, /sys but in tests) stops the stage, and so does one that has a
/// LUKS header, unless MARK (`emptied_marker`) is there.
///
/// It relies on the partition stage zeroing each partition's first 4 MiB:
/// after it there's no header until assemble writes one, and only an
/// assemble that failed leaves one beside MARK.
pub(crate) fn guard(kept: &[KeptWipe], sysfs: &str, mark: &str) -> Cmd {
    // autorewritten
    let devs: Vec<String> = kept.iter().map(|k| shell_quote(&k.dev)).collect();
    let mark = shell_quote(mark);
    let script = format!(
        concat!(
            "for d in {devs}; do ",
            // What isn't there yet (on an md array or an LV this stage makes)
            // is passed over.
            r#"[ -e "$d" ] || continue; "#,
            // The holders are under the kernel's name: dm-N for a
            // /dev/mapper link.  (With none, the glob names no file.)
            r#"b=$(basename "$(readlink -f "$d")"); "#,
            r#"for h in {sysfs}/class/block/"$b"/holders/*; do "#,
            r#"[ ! -e "$h" ] || {{ echo "$d is open (${{h##*/}}): no container was cleared" >&2; exit 1; }}; "#,
            "done; ",
            r#"[ -e {mark} ] || [ "$(dd if="$d" bs=4 count=1 2>/dev/null | tr -d '\0')" != LUKS ] || "#,
            r#"{{ echo "$d has a LUKS header, and {mark_name} isn't there to say that nothing was restored into it: no container was cleared" >&2; exit 1; }}; "#,
            "done",
        ),
        devs = devs.join(" "),
        sysfs = shell_quote(sysfs),
        mark = mark,
        // (It stands in double quotes there.)
        mark_name = mark.replace('\'', ""),
    );
    Cmd::new(&["sh", "-c", &script]).why("the containers whose header is kept: all of them closed, and emptied by the partition stage, before any is cleared")
}

/// Why a run that would run WOULD may not run assemble over the containers
/// it clears (`Built::kept`): a problem per target disk that this session's
/// partition stage didn't just empty, or that has one of them still open.
/// None for a blank disk, nor for one named with --erase that this run's own
/// partition stage wipes.  LAYOUT is the one the stages build from.
pub(crate) fn problems(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
    would: &WouldRun,
) -> Vec<Problem> {
    // autorewritten
    // (Not root, the disks can't be read and the plan is refused for that.)
    if built.kept.is_empty() || !would.remaking.contains(&Stage::Assemble) || !sys.privileged {
        return Vec::new();
    }
    let marked = sys
        .read(&emptied_marker())
        .is_some_and(|text| text == restore_mark_text(layout, mapping));

    let refusal = |src: &String, tgt: &str| {
        let (d, t) = (layout.disk(src)?, system.disk(tgt)?);
        let kept: Vec<&KeptWipe> = (built.kept.iter())
            .filter(|k| k.disks.contains(src))
            .collect();
        if kept.is_empty() || t.blank() || (would.partition && target::is_erased(opts, t, sys)) {
            return None;
        }
        let recorded = target::load_wrote(layout, d, t, sys);
        if !recorded || !marked {
            return Some(maybe_restored(src, &t.path(), &kept, recorded));
        }
        // Just emptied.  An assemble that failed part way may have left one
        // open; that is refused here only where no partition stage comes
        // first.
        if would.partition {
            return None;
        }
        let open: Vec<&KeptWipe> = kept.into_iter().filter(|k| is_open(k, system)).collect();
        (!open.is_empty()).then(|| left_open(src, &t.path(), &open))
    };
    (mapping.pairs.iter())
        .filter_map(|(src, tgt)| {
            let problem = Problem::new(ProblemCode::RemakeAfterRestore, refusal(src, tgt)?)
                .with("disk", src)
                .with("target", tgt)
                .with("stage", Stage::Assemble.name());
            Some(problem)
        })
        .collect()
}

/// Whether something holds K's node here, found by its kernel name or as
/// /dev/mapper/NAME.  An md array's, which `KeptWipe::dev` gives as
/// /dev/md/NAME, is never found: it's left to `guard` to see it open.
fn is_open(k: &KeptWipe, system: &System) -> bool {
    let node = k.dev.trim_start_matches("/dev/");
    let dm_name = node.strip_prefix("mapper/");
    system.devs.iter().any(|b| {
        let is_it = b.name == node || (dm_name.is_some() && b.dm_name.as_deref() == dm_name);
        is_it && !b.holders.is_empty()
    })
}

// The refusals' words.  testvm/test2/tests/test_restore_retry.py reads them
// here, so each stays one literal, `format!(` and "to start again" on a line.

/// PATH (SRC's target) may hold a finished restore; RECORDED: this session's
/// partition stage did wipe it once.
fn maybe_restored(src: &str, path: &str, kept: &[&KeptWipe], recorded: bool) -> String {
    // autorewritten
    let why = if recorded {
        "this session has gone on to mount or restore there since it wiped the disk"
    } else {
        "this session has no record that it wiped the disk (a reboot forgets it)"
    };
    let start_again = start_again(path);
    format!(
        "{src} -> {path}: assemble would clear the LUKS containers whose headers the backup kept, {}, and {why}; to open what was restored there, run --only open, then the stages after it, without --erase; {start_again}",
        names(kept)
    )
}

/// A failed assemble left the containers OPEN on PATH, SRC's target.
fn left_open(src: &str, path: &str, open: &[&KeptWipe]) -> String {
    let start_again = start_again(path);
    format!(
        "{src} -> {path}: assemble would clear the LUKS containers whose headers the backup kept, and {} is open, from an assemble that didn't finish; close it (cryptsetup close) and run this again, or {start_again}",
        names(open)
    )
}

fn start_again(path: &str) -> String {
    format!("to start again, run --only partition with --erase {path}, which wipes it first")
}

fn names(kept: &[&KeptWipe]) -> String {
    let each: Vec<String> = (kept.iter())
        .map(|k| format!("{} ({})", k.under, k.dev))
        .collect();
    each.join(", ")
}

#[cfg(test)]
mod tests {
    use super::{KeptWipe, emptied_marker, ends, guard, problems};
    use crate::load::codes::{Problem, ProblemCode};
    use crate::load::commands::{self, Built, Cmd};
    use crate::load::exec::run_with;
    use crate::load::layout::{Disk, Layout, sample};
    use crate::load::plan::WouldRun;
    use crate::load::status::{restore_mark_text, restore_started_marker};
    use crate::load::target::{self, Mapping, System};
    use crate::load::{
        EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, Options, Parsed, RUN_DIR, Stage, parse_args,
    };
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    // ---- the mark and the guard

    #[test]
    fn the_mark_and_what_ends_it() {
        assert_eq!(emptied_marker(), format!("{RUN_DIR}/emptied"));
        for s in Stage::ALL {
            let always = (Stage::Mount..=Stage::Snapshots).contains(&s);
            assert_eq!(ends(s, false), always, "{s:?}");
            assert_eq!(ends(s, true), always || s == Stage::Close, "{s:?}");
        }
    }

    fn kept(under: &str, dev: &str, disks: &[&str]) -> KeptWipe {
        KeptWipe {
            under: under.into(),
            dev: dev.into(),
            disks: disks.iter().map(ToString::to_string).collect(),
        }
    }

    /// The guard to the letter: the plan shows it, and `plan_sha256` has it.
    #[test]
    fn the_guards_words() {
        // autorewritten
        let boxes = [
            kept("vda3", "/dev/vdb3", &["vda"]),
            kept("vda2", "/dev/mapper/it's 2", &[]),
        ];
        let script = r#"for d in /dev/vdb3 '/dev/mapper/it'\''s 2'; do [ -e "$d" ] || continue; b=$(basename "$(readlink -f "$d")"); for h in '/my sys'/class/block/"$b"/holders/*; do [ ! -e "$h" ] || { echo "$d is open (${h##*/}): no container was cleared" >&2; exit 1; }; done; [ -e '/the mark' ] || [ "$(dd if="$d" bs=4 count=1 2>/dev/null | tr -d '\0')" != LUKS ] || { echo "$d has a LUKS header, and /the mark isn't there to say that nothing was restored into it: no container was cleared" >&2; exit 1; }; done"#;
        let why = "the containers whose header is kept: all of them closed, and emptied by the partition stage, before any is cleared";
        assert_eq!(
            guard(&boxes, "/my sys", "/the mark"),
            Cmd::new(&["sh", "-c", script]).why(why)
        );
    }

    /// The guard's script, run on files.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_guards_script() {
        // autorewritten
        let t = Tree::new("keptwipe-guard");
        let path = |p: &str| t.p(p).to_string_lossy().into_owned();
        let [first, second] = ["/dev/mapper/first", "/dev/it's 2"];
        let boxes = [first, second].map(|dev| kept("", &path(dev), &[]));
        let c = guard(&boxes, &path("/sys"), &path("/emptied"));
        let run = || {
            let o = std::process::Command::new(&c.argv[0])
                .args(&c.argv[1..])
                .output()
                .unwrap();
            let said = String::from_utf8(o.stderr).unwrap();
            assert_eq!(o.status.code(), Some(i32::from(!said.is_empty())), "{said}");
            said.is_empty().then_some(()).ok_or(said)
        };
        let open = |dev: &str, holder: &str| {
            let dev = path(dev);
            Err(format!(
                "{dev} is open ({holder}): no container was cleared\n"
            ))
        };
        let has_header = |dev: &str| {
            let (dev, mark) = (path(dev), path("/emptied"));
            Err(format!(
                "{dev} has a LUKS header, and {mark} isn't there to say that nothing was restored into it: no container was cleared\n"
            ))
        };
        let header = crate::probe::luks::sample::luks2(BOXES[1].uuid, "");
        let zeros = vec![0u8; 4096];

        // Neither is there yet; then both, emptied.
        assert_eq!(run(), Ok(()));
        t.symlink(first, "../dm-7")
            .file("/dev/dm-7", &zeros)
            .file(second, &zeros);
        assert_eq!(run(), Ok(()));
        // A header, behind one that is fine.
        t.file(second, &header);
        assert_eq!(run(), has_header(second));
        // The first that isn't fine is the one named, and for being open
        // before its header.
        t.file("/dev/dm-7", &header);
        assert_eq!(run(), has_header(first));
        t.file("/sys/class/block/it's 2/holders/dm-0", "");
        assert_eq!(run(), has_header(first));
        t.file(first, &zeros);
        assert_eq!(run(), open(second, "dm-0"));
        // The mark allows a header, not an open one.  A mapper link's
        // holders are its dm-N's.
        t.file("/emptied", "").file(first, &header);
        assert_eq!(run(), open(second, "dm-0"));
        std::fs::remove_file(t.p("/sys/class/block/it's 2/holders/dm-0")).unwrap();
        assert_eq!(run(), Ok(()));
        t.file("/sys/class/block/dm-7/holders/dm-9", "");
        assert_eq!(run(), open(first, "dm-9"));
    }

    // ---- the plan's refusals, by themselves

    /// What `problems` is given for a run of assemble alone over two disks:
    /// vda goes to vdb and vdy to vdc, neither of them blank.  A container
    /// is on each, and a third over both.
    struct Disks {
        t: Tree,
        sys: Sys,
        lay: Layout,
        opts: Options,
        system: System,
        mapping: Mapping,
        built: Built,
        would: WouldRun,
    }

    impl Disks {
        fn new(name: &str) -> Self {
            // autorewritten
            let t = Tree::new(name);
            let mut table = vec![0u8; 512];
            crate::parttable::build::mbr_entry(&mut table, 0, 0, 0x83, 2048, 2048);
            t.disk("vdb", "253:16", &table, 512)
                .disk("vdc", "253:32", &table, 512)
                .file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "");
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let mut lay = layout(&sample::luks_keyfile());
            let vdy = Disk {
                name: "vdy".into(),
                ..lay.disks[0].clone()
            };
            lay.disks.push(vdy);
            let opts = options(["l.json"]);
            let mapping = Mapping {
                pairs: [("vda", "vdb"), ("vdy", "vdc")]
                    .map(|(src, tgt)| (src.into(), tgt.into()))
                    .into(),
                ..Mapping::default()
            };
            let mut built = commands::build(&lay, &opts, &mapping);
            built.kept = vec![
                kept("vda3", "/dev/vdb3", &["vda"]),
                kept("dm-5", "/dev/mapper/both", &["vda", "vdy"]),
                kept("vdy1", "/dev/vdc1", &["vdy"]),
            ];
            let would = WouldRun {
                remaking: vec![Stage::Assemble],
                ..WouldRun::default()
            };
            Self {
                system: target::scan(&sys, &opts, &[]),
                t,
                sys,
                lay,
                opts,
                mapping,
                built,
                would,
            }
        }

        /// The partition stage's record of SRC on TGT.
        fn record(&self, src: &str, tgt: &str) {
            let (d, t) = (self.lay.disk(src).unwrap(), self.system.disk(tgt).unwrap());
            let text = target::table_record_text(&self.lay, d, t, &self.sys);
            self.t.file(&target::table_record(tgt), text);
        }

        /// The mark, with MORE after its text.
        fn mark(&self, more: &str) {
            let text = restore_mark_text(&self.lay, &self.mapping) + more;
            self.t.file(&emptied_marker(), text);
        }

        /// This session has just emptied both disks.
        fn just_emptied(name: &str) -> Self {
            let d = Self::new(name);
            d.record("vda", "vdb");
            d.record("vdy", "vdc");
            d.mark("");
            d
        }

        /// A block device NAME, held if HELD.
        fn device(&mut self, name: &str, dm_name: Option<&str>, held: bool) {
            self.system.devs.push(crate::blockdev::BlockDev {
                name: name.into(),
                dm_name: dm_name.map(str::to_string),
                holders: held.then(|| "dm-9".to_string()).into_iter().collect(),
                ..Default::default()
            });
        }

        fn problems(&self) -> Vec<Problem> {
            // autorewritten
            problems(
                &self.lay,
                &self.opts,
                &self.system,
                &self.sys,
                &self.mapping,
                &self.built,
                &self.would,
            )
        }

        /// The targets refused, each with why.
        fn refused(&self) -> Vec<(String, &'static str)> {
            // autorewritten
            let why = |p: &Problem| {
                [GONE_ON, NO_RECORD, LEFT_OPEN]
                    .into_iter()
                    .find(|w| p.text.contains(w))
                    .unwrap()
            };
            (self.problems().iter())
                .map(|p| (p.str_field("target").unwrap().to_string(), why(p)))
                .collect()
        }
    }

    /// A target's refusal: SRC on TGT, for WHY.
    fn refusal(src: &str, tgt: &str, why: &str) -> Problem {
        let text = format!(
            "{src} -> /dev/{tgt}: assemble would clear the LUKS containers whose headers the backup kept, {why} to start again, run --only partition with --erase /dev/{tgt}, which wipes it first"
        );
        Problem::new(ProblemCode::RemakeAfterRestore, text)
            .with("disk", src)
            .with("target", tgt)
            .with("stage", "assemble")
    }

    /// Each target is refused by itself, naming every container on it, and
    /// for the reason that is its own.
    #[test]
    fn a_disk_not_just_emptied_is_refused() {
        // autorewritten
        const ON_VDA: &str = "vda3 (/dev/vdb3), dm-5 (/dev/mapper/both)";
        const ON_VDY: &str = "dm-5 (/dev/mapper/both), vdy1 (/dev/vdc1)";
        const OPEN_IT: &str = "to open what was restored there, run --only open, then the stages after it, without --erase;";
        let gone_on = format!("and {GONE_ON} since it wiped the disk; {OPEN_IT}");
        let no_record = format!("and {NO_RECORD} (a reboot forgets it); {OPEN_IT}");
        let d = Disks::new("keptwipe-not-emptied");
        let neither = [
            refusal("vda", "vdb", &format!("{ON_VDA}, {no_record}")),
            refusal("vdy", "vdc", &format!("{ON_VDY}, {no_record}")),
        ];
        assert_eq!(d.problems(), neither);
        // The mark says nothing of a disk with no record.
        d.mark("");
        assert_eq!(d.problems(), neither);
        d.record("vda", "vdb");
        assert_eq!(d.problems(), neither[1..]);
        // Nor does a mark that isn't this one to the letter.
        d.mark("\n");
        let [_, vdy] = neither;
        let vda = refusal("vda", "vdb", &format!("{ON_VDA}, {gone_on}"));
        assert_eq!(d.problems(), [vda, vdy]);
    }

    /// Only the open ones are named, found by kernel name or mapper name.
    #[test]
    fn a_disk_just_emptied_is_refused_for_what_is_open() {
        // autorewritten
        let mut d = Disks::just_emptied("keptwipe-left-open");
        let left_open = |src, tgt, names: &str| {
            let why = format!(
                "and {names} {LEFT_OPEN}; close it (cryptsetup close) and run this again, or"
            );
            refusal(src, tgt, &why)
        };
        // There, but not held; and held, but none of them.
        d.device("vdb3", None, false);
        d.device("dm-5", Some("both"), false);
        d.device("both", None, true);
        d.device("dm-6", Some("vdb3"), true);
        d.device("dm-8", None, true);
        assert_eq!(d.refused(), []);
        d.device("vdb3", None, true);
        assert_eq!(d.problems(), [left_open("vda", "vdb", "vda3 (/dev/vdb3)")]);
        d.device("dm-5", Some("both"), true);
        assert_eq!(
            d.problems(),
            [
                left_open("vda", "vdb", "vda3 (/dev/vdb3), dm-5 (/dev/mapper/both)"),
                left_open("vdy", "vdc", "dm-5 (/dev/mapper/both)"),
            ]
        );
        // The partition stage is to run first.
        d.would.partition = true;
        assert_eq!(d.refused(), []);
    }

    /// What has nothing to refuse, and what comes close to it.
    #[test]
    fn where_assemble_may_run() {
        // autorewritten
        let both = [
            ("vdb".to_string(), NO_RECORD),
            ("vdc".to_string(), NO_RECORD),
        ];
        let mut d = Disks::new("keptwipe-may-run");
        assert_eq!(d.refused(), both);

        // Assemble doesn't run, or not as root.
        d.would.remaking = vec![Stage::Format];
        assert_eq!(d.refused(), []);
        d.would.remaking = vec![Stage::Assemble, Stage::Format];
        d.sys.privileged = false;
        assert_eq!(d.refused(), []);
        d.sys.privileged = true;
        assert_eq!(d.refused(), both);

        // The run wipes the disk itself, named with --erase: both, not either.
        d.opts.erase = vec!["/dev/vdb".into()];
        assert_eq!(d.refused(), both);
        d.would.partition = true;
        assert_eq!(d.refused(), both[1..]);
        d.opts.erase.clear();
        assert_eq!(d.refused(), both);

        // A pair with a disk that isn't there, on either side.
        d.mapping.pairs.insert(0, ("vda".into(), "vdx".into()));
        d.mapping.pairs.insert(0, ("vdx".into(), "vdc".into()));
        assert_eq!(d.refused(), both);

        // A blank disk, but not one that couldn't be read.
        let vdb = d
            .system
            .disks
            .iter_mut()
            .find(|t| t.b.name == "vdb")
            .unwrap();
        (vdb.table, vdb.unread) = (None, Some("vdb can't be read at byte 0".into()));
        vdb.parts.clear();
        vdb.signatures.clear();
        assert_eq!(d.refused(), both);
        d.system.disks.iter_mut().for_each(|t| t.unread = None);
        assert_eq!(d.refused(), both[1..]);

        // No kept container on it; none at all.
        d.built
            .kept
            .retain(|k| !k.disks.contains(&"vdy".to_string()));
        assert_eq!(d.refused(), []);
        d.built.kept.clear();
        assert_eq!(d.refused(), []);
    }

    // ---- whole runs

    /// A LUKS2 container of the source's, and what it is here.
    struct Luks {
        part: &'static str,
        uuid: &'static str,
        dev: &'static str,
        /// What it is opened as, and the device that is then its holder.
        name: &'static str,
        holder: &'static str,
    }

    const BOXES: [Luks; 2] = [
        Luks {
            part: "vda2",
            uuid: "a2a2a2a2-0000-4000-8000-000000000002",
            dev: "/dev/vdb2",
            name: "cryptswap",
            holder: "/sys/block/vdb/vdb2/holders/dm-0",
        },
        Luks {
            part: "vda3",
            uuid: "a3a3a3a3-0000-4000-8000-000000000003",
            dev: "/dev/vdb3",
            name: "cryptroot",
            holder: "/sys/block/vdb/vdb3/holders/dm-1",
        },
    ];

    impl Luks {
        fn mapped(&self) -> String {
            format!("/dev/mapper/{}", self.name)
        }
    }

    const BOOT_UUID: &str = "0b0e2c6e-1111-4222-8333-444455556666";
    const SWAP_UUID: &str = "5e5e5e5e-0000-4000-8000-000000000002";
    const ROOT_UUID: &str = "b7b7b7b7-0000-4000-8000-000000000003";
    /// The disk's partitions: number, start and length in sectors.
    const PARTS: [(u32, u32, u32); 3] = [
        (1, 2048, 1_953_792),
        (2, 1_955_840, 3_905_536),
        (3, 5_861_376, 27_693_056),
    ];
    const TOOLS: &str = "wipefs dd sfdisk udevadm mke2fs tune2fs mkswap mkfs.btrfs btrfs mkdir \
                         mount umount chroot cp sh bash cryptsetup blockdev grub-install \
                         update-grub rustic-bko";

    /// IMG with UUID at byte AT.
    fn with_uuid(mut img: Vec<u8>, at: usize, uuid: &str) -> Vec<u8> {
        let uuid = u128::from_str_radix(&uuid.replace('-', ""), 16).unwrap();
        img[at..at + 16].copy_from_slice(&uuid.to_be_bytes());
        img
    }

    fn layout(json: &str) -> Layout {
        Layout::from_json(crate::json::parse(json).unwrap()).unwrap()
    }

    fn options<S: ToString>(args: impl IntoIterator<Item = S>) -> Options {
        let args: Vec<String> = args.into_iter().map(|a| a.to_string()).collect();
        match parse_args(&args).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// The sample with a key file, its swap in a LUKS2 container too, and
    /// both opened by a passphrase.  HEADERS: `luks_headers`' entries, if any
    /// were kept.
    fn two_boxes(headers: Option<&str>) -> Layout {
        // autorewritten
        let segments = r#""segments": [{"offset": "16777216", "size": "dynamic"}]"#;
        let swap = format!(
            r#""content": {{"type": "swap", "usage": "other", "uuid": "{SWAP_UUID}", "label": null, "page_size": 4096}}"#
        );
        let swap_box = format!(
            r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{}", "label": null, "version": "2", {segments}}}"#,
            BOXES[0].uuid
        );
        let opened_swap = format!(
            r#""dm_devices": [{{"name": "dm-2", "kind": "dm", "size_bytes": 1982857216, "slaves": ["vda2"], "holders": [], {swap},
                "dm": {{"dm_name": "cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS2"}}}},"#
        );
        let mut json = sample::luks_keyfile();
        let mut edit = |old: &str, new: &str| {
            assert!(json.contains(old), "{old}");
            json = json.replacen(old, new, 1);
        };
        edit(r#""key_file": "/etc/keys/root.key""#, r#""key_file": null"#);
        edit(
            r#""label": null, "version": "2"}"#,
            &format!(r#""label": null, "version": "2", {segments}}}"#),
        );
        edit(&swap, &swap_box);
        edit(r#""dm_devices": ["#, &opened_swap);
        edit(r#""resolves_to": "vda2""#, r#""resolves_to": "dm-2""#);
        if let Some(headers) = headers {
            edit(
                r#""md_arrays": []"#,
                &format!(r#""luks_headers": [{headers}], "md_arrays": []"#),
            );
        }
        layout(&json)
    }

    /// A rescue system with the sample's disk as vdb, its swap and its root
    /// each in a LUKS2 container (`two_boxes`).  `go` runs load with a
    /// stand-in for the commands that keeps what each container holds.
    struct Rescue {
        t: Tree,
        s: Sys,
        lay: Layout,
        /// The containers' contents, by the name they are opened as.
        held: RefCell<BTreeMap<String, Vec<u8>>>,
        /// The command that fails, once: the first with this in it.
        fails: RefCell<Option<String>>,
    }

    impl Rescue {
        /// KEPT: the dump kept both containers' headers; else neither's, and
        /// the folder that `opts` names for them isn't there.
        fn new(name: &str, kept: bool) -> Self {
            // autorewritten
            use std::os::unix::fs::PermissionsExt;
            let t = Tree::new(name);
            // The source's own table: its own disk as found.
            let mut table = vec![0u8; 512];
            table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
            for (n, start, len) in PARTS {
                crate::parttable::build::mbr_entry(&mut table, n as usize - 1, 0, 0x83, start, len);
            }
            t.disk("vdb", "253:16", &table, 512)
                .file("/sys/block/vdb/size", "33554432\n");
            for (n, start, len) in PARTS {
                let (name, devno) = (format!("vdb{n}"), format!("253:{}", 16 + n));
                t.partition("vdb", &name, &devno, n, start.into(), len.into(), &table);
            }
            t.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            for tool in TOOLS.split_whitespace() {
                t.file(&format!("/usr/sbin/{tool}"), "");
            }
            t.bko_holt();
            t.file("/k/pw", "pw");
            for (p, mode) in [("/k/pw", 0o600), ("/k", 0o700)] {
                std::fs::set_permissions(t.p(p), std::fs::Permissions::from_mode(mode)).unwrap();
            }
            let keep_header = |Luks { part, uuid, .. }: Luks| {
                let file = format!("/hdr/{part}.img");
                t.file(&file, format!("{part}'s header"));
                let sha256 = crate::bytes::sha256_file(&t.p(&file)).unwrap();
                format!(
                    r#"{{"device": "{part}", "luks_uuid": "{uuid}", "file": "{part}.img", "sha256": "{sha256}"}}"#
                )
            };
            let headers = kept.then(|| BOXES.map(keep_header).join(", "));
            let lay = two_boxes(headers.as_deref());
            let rustic = "rustic 0.12.0+backotter.4\n";
            let runner = FakeRunner::default().with("/usr/sbin/rustic-bko --version", rustic);
            Self {
                s: Sys::new(t.root(), Box::new(runner), true),
                t,
                lay,
                held: RefCell::default(),
                fails: RefCell::default(),
            }
        }

        fn opts(&self, a: &[&str]) -> Options {
            // autorewritten
            let headers = self.t.p("/hdr").to_string_lossy().into_owned();
            let keys = BOXES.map(|b| format!("{}=/k/pw", b.name));
            let own = [
                "l.json",
                "--map",
                "vda=vdb",
                "--luks-header-dir",
                &headers,
                "--key-file",
                &keys[0],
                "--key-file",
                &keys[1],
            ];
            options(own.iter().chain(a))
        }

        fn rm(&self, p: &str) {
            let _ = std::fs::remove_file(self.t.p(p));
        }

        fn reboot(&self) {
            std::fs::remove_dir_all(self.t.p(RUN_DIR)).unwrap();
        }

        fn marked(&self) -> bool {
            self.s.exists(&emptied_marker())
        }

        fn open(&self, b: &Luks) {
            let holds = self.held.borrow().get(b.name).cloned();
            self.t
                .file(&b.mapped(), holds.unwrap_or_default())
                .file(b.holder, "");
        }

        fn close(&self, b: &Luks) {
            self.rm(&b.mapped());
            self.rm(b.holder);
        }

        /// The open container NAME gets the file system IMG.
        fn make_fs(&self, name: &str, img: Vec<u8>) {
            self.t.file(&format!("/dev/mapper/{name}"), &img);
            self.held.borrow_mut().insert(name.to_string(), img);
        }

        /// What the command C does here.
        fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
            // autorewritten
            let w = c.argv.join(" ");
            if self.fails.borrow().as_ref().is_some_and(|f| w.contains(f)) {
                self.fails.take();
                return Err("it failed".into());
            }
            if w == "wipefs --all /dev/vdb" {
                for (n, _, _) in PARTS {
                    self.t.file(&format!("/dev/vdb{n}"), "");
                }
                self.held.borrow_mut().clear();
            }
            for b in &BOXES {
                self.step_on(b, &w);
            }
            // Close's, not boot's of what it bound into the tree: by
            // itself, or in close's `mountpoint -q` choice of it and
            // umount-tree (audit r2rerun-1).
            let unmount = w.contains("umount") && w.ends_with(" /mnt/bko-target")
                || w.contains("then umount --recursive /mnt/bko-target;");
            match c.argv.first().map_or("", String::as_str) {
                "mkswap" => {
                    let img = crate::probe::misc::sample::swap(16, "");
                    self.make_fs("cryptswap", with_uuid(img, 1036, SWAP_UUID));
                }
                "mkfs.btrfs" => {
                    let img = crate::probe::btrfs::sample::image("", 0);
                    self.make_fs("cryptroot", with_uuid(img, 0x10020, ROOT_UUID));
                }
                "mke2fs" => {
                    let img = crate::probe::ext::sample::image(0, 0, 0, "");
                    self.t
                        .file("/dev/vdb1", with_uuid(img, 1024 + 104, BOOT_UUID));
                }
                // Format's own, while it makes a btrfs.
                "mount" if w.contains(RUN_DIR) => {}
                "mount" => {
                    self.t.file("/proc/self/mountinfo", "36 35 0:44 / /mnt/bko-target rw,relatime - btrfs /dev/mapper/cryptroot rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
                }
                _ if unmount => {
                    assert!(self.s.exists("/dev/mapper/cryptroot"));
                    self.t.file("/proc/self/mountinfo", "");
                    self.rm("/mnt/bko-target/etc/fstab");
                    self.rm("/mnt/bko-target/etc/os-release");
                }
                _ if c.archiver => self.restored(),
                _ => {}
            }
            Ok(Vec::new())
        }

        /// What the command W does to the container B.
        fn step_on(&self, b: &Luks, w: &str) {
            // autorewritten
            let on_it = |cmd: &str| w.contains(cmd) && w.contains(b.dev);
            let is_open = self.s.exists(&b.mapped());
            let header = || crate::probe::luks::sample::luks2(b.uuid, "");
            if w == format!("wipefs --all {}", b.dev) {
                assert!(!is_open, "{} is open: wipefs refuses it", b.dev);
                self.held.borrow_mut().remove(b.name);
                self.t.file(b.dev, "");
            } else if on_it("luksHeaderRestore") {
                self.t.file(b.dev, header());
            } else if on_it("luksFormat") {
                // (A new volume key: what was under the old one is noise.)
                self.held.borrow_mut().remove(b.name);
                self.t.file(b.dev, header());
            } else if on_it("cryptsetup open") && !is_open {
                self.open(b);
            } else if w.contains(&format!("cryptsetup close {}", b.name)) {
                self.close(b);
            }
        }

        /// A restored system in the tree, by the archiver or by hand.
        fn restored(&self) {
            self.t
                .file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            let mut held = self.held.borrow_mut();
            held.get_mut("cryptroot").unwrap().extend(b"restored");
        }

        /// What the root's container holds, nothing if it was made anew.
        fn root(&self) -> Vec<u8> {
            let held = self.held.borrow();
            held.get("cryptroot").cloned().unwrap_or_default()
        }

        fn holds_the_restore(&self) -> bool {
            self.root().ends_with(b"restored")
        }

        /// `load` with A: its exit, its output and standard error, and the
        /// commands it ran.
        fn go(&self, a: &[&str]) -> (u8, String, Vec<String>) {
            // autorewritten
            let o = self.opts(a);
            if o.stages() == [Stage::Plan] {
                let (code, out, err) = crate::load::plan::run(&self.lay, &o, &self.s);
                return (code, out + &err, Vec::new());
            }
            let ran = RefCell::new(Vec::new());
            let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
                ran.borrow_mut().push(c.argv.join(" "));
                self.step(c)
            });
            (code, out + &err, ran.into_inner())
        }

        fn ok(&self, a: &[&str]) -> Vec<String> {
            let (code, text, ran) = self.go(a);
            assert_eq!(code, EXIT_OK, "{a:?}: {text}");
            ran
        }

        /// A, stopped where the first command with WHAT in it fails.
        fn fails_at(&self, what: &str, a: &[&str]) -> Vec<String> {
            self.fails.replace(Some(what.to_string()));
            let (code, text, ran) = self.go(a);
            assert_eq!(code, EXIT_FAILED, "{a:?}: {text}");
            ran
        }

        /// A is refused with nothing run, and what the containers hold
        /// stays.  What it says.
        fn turned_away(&self, a: &[&str]) -> String {
            let held = self.held.borrow().clone();
            let (code, text, ran) = self.go(a);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, vec![]), "{a:?}: {text}");
            assert_eq!(*self.held.borrow(), held, "{a:?}");
            text
        }

        /// A is refused, saying WANT and how to start again.
        fn refused(&self, a: &[&str], want: &str) -> String {
            let text = self.turned_away(a);
            for w in [want, "run --only partition with --erase /dev/vdb"] {
                assert!(text.contains(w), "{a:?}: {w}: {text}");
            }
            text
        }

        /// A is refused by the erase gate (target.rs `erase_gate`, in text
        /// mode too since audit mut-1): the run would wipe a disk that
        /// carries the layout's identifiers, with no record that load wrote
        /// it and no --erase.  As under --json (`json_refuses_once`), that
        /// refusal stands for the target, and the kept header's isn't said
        /// too.
        fn refused_erase(&self, a: &[&str]) {
            let text = self.turned_away(a);
            let gate = "give --erase /dev/vdb to wipe it";
            assert!(text.contains(gate), "{a:?}: {text}");
            assert!(!text.contains(NO_RECORD), "{a:?}: {text}");
        }
    }

    const GONE_ON: &str = "this session has gone on to mount or restore there";
    const NO_RECORD: &str = "this session has no record that it wiped the disk";
    const LEFT_OPEN: &str = "is open, from an assemble that didn't finish";

    const REPO: [&str; 4] = ["--repo", "/srv/r", "--password-file", "/k/pw"];
    const ERASE: [&str; 2] = ["--erase", "/dev/vdb"];

    /// REPO's options and A.
    fn with<'a>(a: &[&'a str]) -> Vec<&'a str> {
        [&REPO[..], a].concat()
    }

    /// REPO's, ERASE's and A.
    fn erasing<'a>(a: &[&'a str]) -> Vec<&'a str> {
        [&REPO[..], &ERASE, a].concat()
    }

    /// How many containers RAN cleared.
    fn clears(ran: &[String]) -> usize {
        let clears_one = |w: &&String| {
            BOXES
                .iter()
                .any(|b| **w == format!("wipefs --all {}", b.dev))
        };
        ran.iter().filter(clears_one).count()
    }

    /// bko-stick-restore's and bs1-restore's runs: the plan, `--through
    /// restore`, `--through close`, status, --erase in each, on the source's
    /// own disk.  Then (A) any run that would make the containers again is
    /// refused, `--only open` opens them and the stages after it go on, and
    /// `--only partition` starts again.
    #[test]
    fn a_finished_restore_is_not_cleared() {
        // autorewritten
        let r = Rescue::new("keptwipe-finished", true);
        let through_restore = erasing(&["--through", "restore", "--commit"]);
        let through_close = erasing(&["--through", "close", "--commit"]);
        r.ok(&erasing(&[]));
        let ran = r.ok(&through_restore);
        assert_eq!(clears(&ran), 2, "{ran:?}");
        // The guard is before the first of them.
        let at = |w: &str| ran.iter().position(|x| x.contains(w)).unwrap();
        let guard_at = at("no container was cleared");
        assert!(
            BOXES
                .iter()
                .all(|b| guard_at < at(&format!("wipefs --all {}", b.dev)))
        );
        assert!(r.holds_the_restore() && !r.marked());
        let ran = r.ok(&through_close);
        assert_eq!(clears(&ran), 0, "{ran:?}");
        let status = r.opts(&erasing(&["--only", "status"]));
        let (_, said, _) = crate::load::status::run(&r.lay, &status, &r.s);
        assert!(
            said.contains("next: nothing; every stage is done"),
            "{said}"
        );

        for a in [
            &[][..],
            &["--through", "close", "--commit"],
            &["--through", "boot", "--commit"],
            &["--through", "restore", "--commit"],
            &["--only", "assemble", "--commit"],
            &["--only", "assemble"],
        ] {
            for a in [erasing(a), with(a)] {
                let text = r.refused(&a, GONE_ON);
                assert!(text.contains("run --only open, then the stages after it"));
            }
        }
        // (C) One of them open: the closed one isn't cleared either.
        r.open(&BOXES[1]);
        r.refused(&through_close, GONE_ON);
        r.close(&BOXES[1]);

        // What the message says.
        for a in [["--only", "open"], ["--through", "close"]] {
            let ran = r.ok(&with(&[&a[..], &["--commit"]].concat()));
            assert_eq!(clears(&ran), 0, "{ran:?}");
        }
        assert!(r.holds_the_restore());
        r.ok(&erasing(&["--only", "partition", "--commit"]));
        assert!(r.root().is_empty() && r.marked());
        let ran = r.ok(&through_restore);
        assert_eq!(clears(&ran), 2, "{ran:?}");
        r.ok(&through_close);
    }

    /// (B) After a reboot, or on the source's own disk as found: without
    /// --erase nothing is cleared, nor with it by a run whose partition
    /// stage doesn't run.  `--only open` opens an earlier restore; what it
    /// opened isn't cleared later either.
    #[test]
    fn no_record_of_the_erase() {
        // autorewritten
        let r = Rescue::new("keptwipe-reboot", true);
        let through_close = ["--through", "close", "--commit"];
        let only_assemble = ["--only", "assemble", "--commit"];
        r.ok(&erasing(&through_close));
        r.reboot();
        // Without --erase, the erase gate's refusal (audit mut-1) is the
        // one said; with it, the kept header's.
        r.refused_erase(&with(&[]));
        r.refused_erase(&with(&through_close));
        r.refused_erase(&with(&only_assemble));
        r.refused(&erasing(&only_assemble), NO_RECORD);
        r.ok(&with(&["--only", "open", "--commit"]));
        r.ok(&with(&["--only", "close", "--commit"]));
        r.refused_erase(&with(&through_close));
        // --erase names it and the partition stage runs: agreed.
        let ran = r.ok(&erasing(&through_close));
        assert_eq!(clears(&ran), 2, "{ran:?}");
        // Another disk's mark, or another layout's, says nothing here.
        r.t.file(&emptied_marker(), "layout other -\ntarget vda vdb\n");
        r.refused(&with(&through_close), GONE_ON);
    }

    /// Assemble that failed before anything was restored is run again: with
    /// the containers closed (a wrong key), and with one open once it's
    /// closed, the closed one left alone until then (C).
    #[test]
    fn a_failed_assemble_runs_again() {
        // autorewritten
        let r = Rescue::new("keptwipe-retry", true);
        let run = erasing(&["--through", "restore", "--commit"]);
        r.fails_at("cryptsetup open", &run);
        assert!(r.marked());
        // Nothing is mounted before that, and assemble may still clear them.
        let text = r.turned_away(&with(&["--only", "mount", "--commit"]));
        assert!(text.contains("run --only assemble again"), "{text}");
        assert!(r.marked());
        // The second container's header fails: the first is open.
        let [first, second] = in_assemble_order(&r);
        let ran = r.fails_at(&format!("--batch-mode {}", second.dev), &run);
        assert_eq!(clears(&ran), 2, "{ran:?}");
        r.refused(&run, LEFT_OPEN);
        r.close(first);
        let ran = r.ok(&run);
        assert_eq!(clears(&ran), 2, "{ran:?}");
        assert!(r.holds_the_restore());
        // Restored, the tree let go of (bko-stick-restore's `finish`): the
        // close runs, and assemble is refused from then on.
        r.ok(&erasing(&["--only", "close", "--commit"]));
        r.refused(&run, GONE_ON);
    }

    /// The containers as assemble makes them, one after the other.
    fn in_assemble_order(r: &Rescue) -> [&'static Luks; 2] {
        let o = r.opts(&REPO);
        let mapping = target::prepare(&r.lay, &o, &r.s).mapping;
        let kept = commands::build(&r.lay, &o, &mapping).kept;
        assert_eq!(kept.len(), 2);
        [0, 1].map(|i| BOXES.iter().find(|b| b.dev == kept[i].dev).unwrap())
    }

    /// A restore by hand (no --repo) has no copy mark; the mount stage ends
    /// what the partition stage said all the same, and so does a tree
    /// mounted by hand once boot or close comes by.
    #[test]
    fn a_restore_by_hand_is_not_cleared() {
        // autorewritten
        let r = Rescue::new("keptwipe-hand", true);
        r.ok(&["--erase", "/dev/vdb", "--through", "mount", "--commit"]);
        r.restored();
        assert!(!r.s.exists(&restore_started_marker()));
        r.ok(&["--only", "boot", "--commit"]);
        r.ok(&["--only", "close", "--commit"]);
        r.refused(&["--through", "mount", "--commit"], GONE_ON);
        r.ok(&["--erase", "/dev/vdb", "--only", "partition", "--commit"]);
        r.ok(&["--through", "format", "--commit"]);
        assert!(r.marked());
        r.step(&Cmd::new(&["mount"])).unwrap();
        r.restored();
        r.ok(&["--only", "close", "--commit"]);
        r.refused(&["--only", "assemble", "--commit"], GONE_ON);
    }

    /// Under --json a target refused already is refused once; what its own
    /// checks don't see (opened after a reboot, then closed) is refused too.
    #[test]
    fn json_refuses_once() {
        // autorewritten
        let r = Rescue::new("keptwipe-json", true);
        r.ok(&erasing(&["--through", "close", "--commit"]));
        let o = r.opts(&with(&["--only", "assemble", "--json"]));
        let codes = || {
            let refused = crate::load::plan::check(&r.lay, &o, &r.s).problems;
            refused.iter().map(|p| p.code).collect::<Vec<_>>()
        };
        assert_eq!(codes(), [ProblemCode::RemakeAfterRestore]);
        r.rm(&restore_started_marker());
        assert_eq!(codes(), [ProblemCode::RemakeAfterRestore]);
        r.reboot();
        assert_eq!(codes(), [ProblemCode::EraseRequired]);
    }

    /// A layout with no kept header: no mark, no guard, no refusal.
    #[test]
    fn without_a_kept_header_as_before() {
        let r = Rescue::new("keptwipe-none", false);
        let run = erasing(&["--through", "close", "--commit"]);
        let ran = r.ok(&run);
        let guarded = ran.iter().any(|w| w.contains("no container was cleared"));
        assert!(!guarded, "{ran:?}");
        assert!(!r.marked());
        let ran = r.ok(&run);
        assert!(ran.iter().any(|w| w.contains("luksFormat")), "{ran:?}");
    }

    /// Another backup over a closed restore, no header kept: its run makes
    /// the containers and the file systems anew and stops at the mount
    /// stage.  Nothing of the first copy is left, so run again it goes on.
    #[test]
    fn another_backup_stopped_before_its_copy_goes_on() {
        let r = Rescue::new("keptwipe-another-backup", false);
        let of = |snap| erasing(&["--snapshot", snap, "--through", "close", "--commit"]);
        r.ok(&of("3a91f0c2"));
        assert!(r.holds_the_restore());
        r.fails_at(" /mnt/bko-target", &of("b70d52e4"));
        assert!(!r.holds_the_restore());
        r.ok(&of("b70d52e4"));
        assert!(r.holds_the_restore());
    }

    /// Nor is a restore that finished lost there to a run without --erase:
    /// closed, every stage from assemble on would make it anew.
    #[test]
    fn a_finished_restore_without_a_kept_header() {
        // autorewritten
        let r = Rescue::new("keptwipe-none-finished", false);
        r.ok(&erasing(&["--through", "close", "--commit"]));
        for (a, stage) in [
            (&["--through", "close", "--commit"][..], "assemble"),
            (&["--through", "mount", "--commit"], "assemble"),
            (&[], "assemble"),
            (&["--only", "assemble", "--commit"], "assemble"),
            (&["--only", "format", "--commit"], "format"),
        ] {
            let want = format!("vda -> /dev/vdb: {stage} would make /dev/vdb");
            r.refused(&with(a), &want);
        }
        // What the message says.
        for stage in ["open", "mount", "close"] {
            r.ok(&with(&["--only", stage, "--commit"]));
        }
        assert!(r.holds_the_restore());
        // Named, it's made anew; /boot is there until format is run so too.
        r.ok(&erasing(&["--only", "assemble", "--commit"]));
        assert!(r.root().is_empty());
        let format = ["--only", "format", "--commit"];
        r.refused(&with(&format), "format would make /dev/vdb1 (ext2) anew");
        r.ok(&erasing(&format));
        r.ok(&with(&format));
    }
}
