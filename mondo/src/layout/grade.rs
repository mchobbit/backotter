//! How well restores of a system from Mondo backups are tested.  The page and
//! the tests read the same file, `tests/matrix.tsv`.

use super::make::{Words, Work};
use super::{OpenKind, Whence};
use crate::json::{Obj, Value};
use std::collections::BTreeSet;

const MATRIX: &str = include_str!("../../tests/matrix.tsv");

/// A guest of the matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub id: &'static str,
    /// `*`: any.
    pub major: &'static str,
    pub system: &'static str,
    /// `native`, `workaround`, `no` or `unsettled`.
    pub mondo: &'static str,
    pub disks: BTreeSet<&'static str>,
    pub grade: &'static str,
    pub fixture: Option<&'static str>,
}

/// The matrix, without its comments and the names of its columns.  A `-` is
/// nothing.
pub(super) fn matrix() -> impl Iterator<Item = Row> {
    let lines = MATRIX.lines().filter(|l| !l.starts_with('#')).skip(1);
    lines.filter_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        let [id, major, system, _, mondo, disks, _, _, _, grade, fixture] = f[..] else {
            return None;
        };
        let some = |v: &'static str| Some(v).filter(|v| *v != "-");
        Some(Row {
            id,
            major: some(major).unwrap_or(""),
            system,
            mondo,
            disks: some(disks)
                .into_iter()
                .flat_map(str::split_whitespace)
                .collect(),
            grade,
            fixture: some(fixture),
        })
    })
}

/// What disks can be like, and the word for each on the page.
const WORDS: [(&str, &str); 23] = [
    ("bios", "BIOS"),
    ("uefi", "UEFI"),
    ("mbr", "an MBR"),
    ("gpt", "GPT"),
    ("logical", "logical partitions"),
    ("4k", "4096-byte sectors"),
    ("several", "more than one disk"),
    ("ext2", "ext2"),
    ("ext3", "ext3"),
    ("ext4", "ext4"),
    ("xfs", "XFS"),
    ("vfat", "FAT"),
    ("swap", "a swap partition"),
    ("btrfs", "btrfs"),
    ("f2fs", "F2FS"),
    ("nilfs2", "NILFS2"),
    ("jfs", "JFS"),
    ("zfs", "ZFS"),
    ("lvm", "LVM"),
    ("stripes", "striped volumes"),
    ("thin", "thin volumes"),
    ("luks", "LUKS"),
    ("md", "RAID"),
];

/// A proven restore says something about machines with nothing on their disks
/// that it hadn't: each of its file systems was made and read once.  These
/// it says something about only where they are the same: whether they are
/// there decides how the machine starts, or what its system is on.
const SAME: [&str; 1] = ["lvm"];

/// How the disks of the layout in WORK are, by `WORDS`.
fn disks(work: &Work<'_>) -> BTreeSet<&'static str> {
    let mut all = BTreeSet::from([if work.uefi { "uefi" } else { "bios" }]);
    for d in &work.disks {
        all.insert(if d.gpt { "gpt" } else { "mbr" });
        if d.sector != 512 {
            all.insert("4k");
        }
        if !d.gpt && d.parts.iter().any(|p| p.number > 4) {
            all.insert("logical");
        }
    }
    if work.disks.len() > 1 {
        all.insert("several");
    }
    if !work.volumes.groups.is_empty() {
        all.insert("lvm");
    }
    if work.volumes.groups.iter().any(striped) {
        all.insert("stripes");
    }
    for c in work.contents.values() {
        all.extend(WORDS.iter().map(|w| w.0).find(|w| *w == c.kind));
    }
    all
}

fn striped(group: &Value) -> bool {
    let lvs = group.arr_at(&["logical_volumes"]).iter();
    let mut segments = lvs.flat_map(|l| l.arr_at(&["segments"]));
    segments.any(|s| s.get_u64("stripe_count").is_some_and(|n| n > 1))
}

/// What of HAVE a restore of PROVEN's disks says nothing about.
fn untested(have: &BTreeSet<&str>, proven: &BTreeSet<&str>) -> Vec<String> {
    let new = WORDS
        .iter()
        .filter(|(w, _)| have.contains(w) && !proven.contains(w));
    let gone = WORDS
        .iter()
        .filter(|(w, _)| SAME.contains(w) && proven.contains(w) && !have.contains(w));
    let gone = gone.map(|(_, name)| format!("no {name}"));
    new.map(|(_, name)| (*name).to_string())
        .chain(gone)
        .collect()
}

/// The grade of the system ID, MAJOR with DISKS, and its line on the page.
fn grade(id: &str, major: &str, disks: &BTreeSet<&str>) -> (&'static str, String) {
    let of_it = |r: &Row| r.id == id && (r.major == major || r.major == "*");
    let rows: Vec<Row> = matrix().filter(of_it).collect();
    let proven = rows.iter().filter(|r| r.grade == "proven");
    let nearest = proven
        .map(|r| untested(disks, &r.disks))
        .min_by_key(Vec::len);
    match nearest {
        Some(new) if new.is_empty() => (
            "proven",
            "Restores of this system from Mondo backups have been tested.".into(),
        ),
        Some(new) => (
            "proven_other_disks",
            format!(
                "Restores of this system have been tested, but not with disks like these ({}).",
                new.join(", ")
            ),
        ),
        None if rows.iter().any(|r| r.grade == "records") => (
            "records",
            "No Mondo backup of this system has been restored in a test yet; only its records \
             were tested."
                .into(),
        ),
        None => (
            "modelled",
            "No Mondo backup of this system has been tested.  Keep the old disk until the \
             restored system has started."
                .into(),
        ),
    }
}

/// `mondo.grade`; all but the best is an open point too.
pub(super) fn plan(work: &mut Work<'_>) -> Value {
    let (id, major) = work.system;
    let (name, line) = grade(id, major, &disks(work));
    if name != "proven" {
        let mut tested: Vec<&str> = Vec::new();
        for r in matrix().filter(|r| r.grade == "proven") {
            if !tested.contains(&r.system) {
                tested.push(r.system);
            }
        }
        let words = Words {
            what: line.clone(),
            why: format!(
                "every system and every kind of disk has its own ways; restored in tests were {}",
                tested.join(", ")
            ),
            risk: "something that nobody has seen yet can keep it from starting".into(),
            ..Words::default()
        };
        let from = (Whence::Derived, "the list of tests in bko-mondo");
        work.marks.open(
            "system_unproven",
            OpenKind::Unproven,
            Vec::new(),
            from,
            words,
        );
    }
    Obj::new().set("name", name).set("text", line).build()
}

#[cfg(test)]
mod tests {
    use super::super::gather::fixture;
    use super::super::testing::*;
    use super::super::{Facts, facts, refuse};
    use super::*;

    const HOLT: &str = include_str!("../../../holt/src/osrel.rs");

    /// bko-holt's table, ID and major version.
    fn supported() -> Vec<(&'static str, &'static str)> {
        let (_, table) = HOLT.split_once("pub const SUPPORTED").unwrap();
        let (table, _) = table.split_once("\n];").unwrap();
        let rows = table.lines().filter_map(|l| {
            let mut words = l.strip_prefix("    (\"")?.split('"');
            let id = words.next()?;
            Some((id, words.nth(1)?))
        });
        rows.collect()
    }

    /// Those of its systems that aren't Linux.
    const OTHERS: [&str; 12] = [
        "freebsd",
        "hardenedbsd",
        "ghostbsd",
        "netbsd",
        "alpinebsd",
        "openbsd",
        "dragonfly",
        "haiku",
        "omnios",
        "openindiana",
        "redox",
        "sculpt",
    ];

    /// Rows of the matrix that `main` has in SUPPORTED, but this branch not
    /// yet.  None today: both tables are the same.
    const NOT_HERE_YET: [(&str, &str); 0] = [];

    #[test]
    fn the_matrix_has_every_linux_that_holt_restores() {
        let holt = supported();
        assert!(holt.len() >= 74, "{}", holt.len());
        let linux = holt.iter().filter(|(id, _)| !OTHERS.contains(id));
        let matrix: BTreeSet<_> = matrix().map(|r| (r.id, r.major)).collect();
        for row in linux {
            assert!(matrix.contains(row), "tests/matrix.tsv lacks {row:?}");
        }
        for row in &matrix {
            let known = holt.contains(row) || NOT_HERE_YET.contains(row);
            assert!(known, "bko-holt doesn't restore {row:?}");
        }
        for row in NOT_HERE_YET {
            assert!(matrix.contains(&row) && !holt.contains(&row), "{row:?}");
        }
        for id in OTHERS {
            assert!(holt.iter().any(|h| h.0 == id), "{id}");
        }
    }

    #[test]
    fn every_line_of_the_matrix_has_its_form() {
        let lines = MATRIX.lines().filter(|l| !l.starts_with('#'));
        let lines: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
        let columns = [
            "id", "major", "system", "guest", "mondo", "disks", "stage", "expect", "mkfs", "grade",
            "fixture",
        ];
        assert_eq!(lines[0], columns);
        assert_eq!(matrix().count(), lines.len() - 1);
        let mut guests = BTreeSet::new();
        for l in &lines[1..] {
            let [
                id,
                major,
                _,
                guest,
                mondo,
                disks,
                stage,
                expect,
                mkfs,
                grade,
                _,
            ] = l[..]
            else {
                panic!("{l:?}");
            };
            assert!(
                guest == "-" || guests.insert(guest),
                "{guest} is there twice"
            );
            assert!(
                ["native", "workaround", "no", "unsettled"].contains(&mondo),
                "{l:?}"
            );
            assert!(disks == "-" || disks.split(' ').all(|d| WORDS.iter().any(|w| w.0 == d)));
            assert!(stage.parse::<u8>().is_ok_and(|s| s <= 7), "{l:?}");
            assert!(["own", "build-host", "?"].contains(&mkfs), "{l:?}");
            assert!(
                ["proven", "records", "modelled", "-"].contains(&grade),
                "{l:?}"
            );
            // One that `layout` takes has a grade, and no other.
            let version = Some(major).filter(|m| *m != "-");
            let taken = refuse::family(id, version, None).is_some();
            assert_eq!(taken, grade != "-", "{l:?}");
            assert_eq!(
                !taken,
                expect == "os_unsupported" && guest != "kinoite44",
                "{l:?}"
            );
        }
    }

    fn of(f: &Facts) -> (String, String) {
        let v = made(f, &[]);
        let get = |k| v.str_at(&["mondo", "grade", k]).unwrap().to_string();
        (get("name"), get("text"))
    }

    /// What is proven has the records it was proven with, and they are of
    /// that system, with those disks: no word may be claimed that they lack.
    #[test]
    fn what_is_proven_has_a_fixture() {
        let mut fixtures = Vec::new();
        for r in matrix() {
            assert_eq!(r.grade == "proven", r.fixture.is_some(), "{r:?}");
            let Some(name) = r.fixture else { continue };
            let f = facts::read(&fixture::load(name));
            let os = f.os_release.here().unwrap();
            assert_eq!(os["ID"], r.id);
            assert_eq!(os["VERSION_ID"].split('.').next(), Some(r.major));
            assert_eq!(of(&f).0, "proven", "{name}");
            let v = made(&f, &[]);
            let mut have: BTreeSet<&str> = BTreeSet::new();
            for d in v.arr_at(&["storage", "disks"]) {
                let gpt = d.str_at(&["partition_table", "type"]) == Some("gpt");
                have.insert(if gpt { "gpt" } else { "mbr" });
                have.extend(d.arr_at(&["partitions"]).iter().filter_map(kind));
            }
            have.extend(v.arr_at(&["storage", "dm_devices"]).iter().filter_map(kind));
            have.insert(v.str_at(&["firmware", "mode"]).unwrap());
            assert_eq!(have, r.disks, "{name}");
            fixtures.push(name);
        }
        fixtures.sort_unstable();
        let mut all = fixture::ALL.to_vec();
        all.sort_unstable();
        assert_eq!(fixtures, all);
    }

    fn kind(d: &Value) -> Option<&str> {
        match d.str_at(&["content", "type"])? {
            "LVM2_member" => Some("lvm"),
            t => Some(t),
        }
    }

    fn named(f: &mut Facts, id: &str, version: &str) {
        let os = here(&mut f.os_release);
        os.insert("ID".into(), id.into());
        os.insert("VERSION_ID".into(), version.into());
    }

    #[test]
    fn the_grade_goes_by_the_system_and_by_its_disks() {
        let line = "Restores of this system from Mondo backups have been tested.";
        for f in [deb(), ubuefi(), rlvm()] {
            assert_eq!(of(&f), ("proven".into(), line.into()));
            assert!(!all_open(&made(&f, &[])).contains(&"system_unproven"));
        }

        let modelled = "No Mondo backup of this system has been tested.  Keep the old disk \
                        until the restored system has started.";
        let mut f = deb();
        named(&mut f, "debian", "13");
        assert_eq!(of(&f), ("modelled".into(), modelled.into()));
        assert!(all_open(&made(&f, &[])).contains(&"system_unproven"));

        // Debian 12 was proven with BIOS and an MBR.
        let mut f = ubuefi();
        named(&mut f, "debian", "12");
        let other = "Restores of this system have been tested, but not with disks like these \
                     (UEFI, GPT, FAT).";
        assert_eq!(of(&f), ("proven_other_disks".into(), other.into()));
        // Without its swap there is nothing on it that wasn't tested.
        let mut f = deb();
        here(&mut f.mountlist).retain(|r| r.mount != "swap");
        here(&mut f.fstab).retain(|l| l.fstype != "swap");
        here(&mut f.swaps).clear();
        f.resume = super::super::Found::Absent;
        assert_eq!(of(&f).0, "proven");
        // A second disk is something else.
        let mut f = rlvm();
        data_group(&mut f, "data", &["a"]);
        below(&mut f, "srv", 3);
        line_of(&mut f);
        let got = of(&f).1;
        assert!(
            got.ends_with("disks like these (more than one disk)."),
            "{got}"
        );
    }

    fn line_of(f: &mut Facts) {
        row(
            f,
            "/dev/mapper/data-a /srv xfs lvm 11111111-2222-3333-4444-555555555555",
        );
        line(f, "/dev/mapper/data-a /srv xfs defaults");
    }

    #[test]
    fn what_was_not_tested_is_named() {
        let set = |w: &'static str| w.split(' ').collect::<BTreeSet<_>>();
        let proven = set("bios gpt xfs lvm swap");
        for (have, want) in [
            ("bios gpt xfs lvm swap", ""),
            ("bios gpt xfs lvm", ""),
            ("bios gpt xfs swap", "no LVM"),
            ("uefi gpt vfat xfs lvm", "UEFI, FAT"),
            (
                "bios mbr ext4 logical 4k",
                "an MBR, logical partitions, 4096-byte sectors, ext4, no LVM",
            ),
        ] {
            assert_eq!(untested(&set(have), &proven).join(", "), want, "{have}");
        }
    }

    #[test]
    fn a_system_whose_records_alone_were_tested() {
        // No row says so yet; the line is there for the first.
        assert!(!matrix().any(|r| r.grade == "records"));
        let (name, _) = grade("nothing", "1", &BTreeSet::new());
        assert_eq!(name, "modelled");
    }
}
