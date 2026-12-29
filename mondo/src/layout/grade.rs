//! How well restores of a system from Mondo backups are tested.  The page and
//! the tests read the same file, `tests/matrix.tsv`.

use super::make::{Words, Work};
use super::names::MX;
use super::{OpenKind, Whence, btrfs};
use crate::entry::show;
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

/// The rows of the matrix, without its comments and the names of its columns.
pub(super) fn matrix() -> impl Iterator<Item = Row> {
    let lines = MATRIX.lines().filter(|l| !l.starts_with('#'));
    lines.skip(1).filter_map(matrix_row)
}

/// LINE's row, if it has every column.  A `-` is nothing, but as a grade it
/// stays: that of a system that `layout` refuses.
fn matrix_row(line: &'static str) -> Option<Row> {
    // autorewritten
    let columns: Vec<&str> = line.split('\t').collect();
    let [id, major, system, _, mondo, disks, _, _, _, grade, fixture] = columns[..] else {
        return None;
    };
    let given = |column: &'static str| (column != "-").then_some(column);
    Some(Row {
        id,
        major: given(major).unwrap_or(""),
        system,
        mondo,
        disks: given(disks).unwrap_or("").split_whitespace().collect(),
        grade,
        fixture: given(fixture),
    })
}

/// What disks can be like, and the word for each on the page.
const WORDS: [(&str, &str); 30] = [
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
    ("btrfs_top", "/ in the top level of a btrfs"),
    ("btrfs_boot", "/boot on btrfs"),
    ("btrfs_else", "btrfs elsewhere than at /"),
    ("f2fs", "F2FS"),
    ("f2fs_boot", "/boot on F2FS"),
    ("f2fs_else", "F2FS elsewhere than at /"),
    ("nilfs2", "NILFS2"),
    ("nilfs2_boot", "/boot on NILFS2"),
    ("nilfs2_else", "NILFS2 elsewhere than at /"),
    ("jfs", "JFS"),
    ("zfs", "ZFS"),
    ("lvm", "LVM"),
    ("stripes", "striped volumes"),
    ("thin", "thin volumes"),
    ("luks", "LUKS"),
    ("md", "RAID"),
];

/// The file systems that were restored with `/` on them and with `/boot` on another,
/// and in no other way.  Their own word says that `/` is on one; the others are for
/// where GRUB reads the kernel from it, and for one that isn't `/`'s.  A row of the
/// matrix that isn't proven has the first for any place.
const ROOTS: [(&str, &str, &str); 3] = [
    ("btrfs", "btrfs_boot", "btrfs_else"),
    ("f2fs", "f2fs_boot", "f2fs_else"),
    ("nilfs2", "nilfs2_boot", "nilfs2_else"),
];

/// A proven restore says something about a machine only if that has nothing on
/// its disks that the proven one hadn't.  With less it is as good: each of its
/// file systems was made, filled and read.  But a system that was on LVM and
/// now isn't, or the other way round, starts in another way, so these must be
/// on both or on neither.  So must a `/` on one of `ROOTS`: what else the proven
/// machine had was never what it started from.  The word for one that isn't:
const SAME: [(&str, &str); 4] = [
    ("lvm", "no LVM"),
    ("btrfs", "/ not on btrfs"),
    ("f2fs", "/ not on F2FS"),
    ("nilfs2", "/ not on NILFS2"),
];

/// How the disks of the layout in WORK are, by `WORDS`.  A file system that has
/// no word there is one that no restore was ever proven with.
fn disks<'a>(work: &'a Work<'_>) -> BTreeSet<&'a str> {
    // autorewritten
    let mut words = BTreeSet::from([if work.uefi { "uefi" } else { "bios" }]);
    for d in &work.disks {
        words.insert(if d.gpt { "gpt" } else { "mbr" });
        if d.sector != 512 {
            words.insert("4k");
        }
        if !d.gpt && d.parts.iter().any(|p| p.number > 4) {
            words.insert("logical");
        }
    }
    if work.disks.len() > 1 {
        words.insert("several");
    }
    if !work.volumes.groups.is_empty() {
        words.insert("lvm");
    }
    if work.volumes.groups.iter().any(striped) {
        words.insert("stripes");
    }
    let boot = work.boot_device();
    for (device, content) in &work.contents {
        let kind = content.kind.as_str();
        match ROOTS.iter().find(|(root, ..)| *root == kind) {
            Some((root, with_boot, elsewhere)) => {
                words.insert(if content.is_at("/") { root } else { elsewhere });
                if boot == Some(device.as_str()) {
                    words.insert(with_boot);
                }
            }
            // Its group was looked at.
            None if kind == "LVM2_member" => {}
            None => {
                words.insert(kind);
            }
        }
    }
    if work.trees.iter().any(root_at_top) {
        words.insert("btrfs_top");
    }
    words
}

/// Whether a volume of GROUP lies in more than one stripe.
fn striped(group: &Value) -> bool {
    let volumes = group.arr_at(&["logical_volumes"]).iter();
    let mut segments = volumes.flat_map(|v| v.arr_at(&["segments"]));
    segments.any(|s| s.get_u64("stripe_count").is_some_and(|n| n > 1))
}

/// Whether `/` is in TREE's top level, whose path is empty.  What was mounted
/// counts where fstab has no `/`, or one that names no subvolume (`listed` has
/// the mount's then).
fn root_at_top(tree: &btrfs::Tree) -> bool {
    let path = tree.listed.get("/").or_else(|| tree.shown.get("/"));
    path.is_some_and(String::is_empty)
}

/// What of HAVE a restore of PROVEN's disks says nothing about: what is new, in
/// the order of `WORDS`; then each kind without a word, even one that PROVEN
/// has; then what must be on both and is only on PROVEN's.
fn untested(have: &BTreeSet<&str>, proven: &BTreeSet<&str>) -> Vec<String> {
    // autorewritten
    let mut all = Vec::new();
    for (word, name) in WORDS {
        if have.contains(word) && !proven.contains(word) {
            all.push(name.to_string());
        }
    }
    for kind in have {
        if WORDS.iter().all(|(word, _)| word != kind) {
            all.push(show(kind.as_bytes()));
        }
    }
    for (word, without) in SAME {
        if proven.contains(word) && !have.contains(word) {
            all.push(without.to_string());
        }
    }
    all
}

/// Whether the system of the row R, `Ubuntu 24.04`, is the release VERSION: a
/// number after the dot counts where the name has one.
fn is_release(r: &Row, version: &str) -> bool {
    let release = r.system.rsplit(' ').next().unwrap_or("");
    !release.contains('.') || is_or_refines(version, release)
}

/// Whether VERSION is RELEASE, or goes on with a dot: `24.04.5` is 24.04, but
/// `24.040` isn't.
fn is_or_refines(version: &str, release: &str) -> bool {
    let rest = version.strip_prefix(release);
    rest.is_some_and(|r| r.is_empty() || r.starts_with('.'))
}

/// The codenames of the releases that were proven and have one, by `ID` and
/// `VERSION_ID`, as the restored backups had them.  Another one, or none, isn't
/// that release: one of the two lines is wrong, and which one can't be told.
const CODENAMES: [(&str, &str, &str); 10] = [
    ("debian", "12", "bookworm"),
    // MX Linux 25 has them too.
    ("debian", "13", "trixie"),
    ("ubuntu", "24.04", "noble"),
    ("ubuntu", "26.04", "resolute"),
    ("linuxmint", "22.3", "zena"),
    ("zorin", "18", "noble"),
    ("neon", "24.04", "noble"),
    ("elementary", "8", "circe"),
    ("devuan", "6", "excalibur"),
    ("kali", "2026.4", "kali-rolling"),
];

/// The codename of the release VERSION of the system ID, if it was proven.
fn codename_of(id: &str, version: &str) -> Option<&'static str> {
    let mut all = CODENAMES.iter();
    let own = all.find(|(system, release, _)| *system == id && is_or_refines(version, release));
    own.map(|(.., codename)| *codename)
}

/// The system as the grade goes by it.
struct System<'a> {
    id: &'a str,
    major: &'a str,
    /// `VERSION_ID`.
    version: &'a str,
    /// It is MX Linux, whose os-release is Debian's.
    mx: bool,
}

/// The grade of the system S with DISKS, and its line on the page.  LOGGED:
/// Mondo's log has the disks, as in every backup that was restored in a test.
fn grade(s: &System<'_>, disks: &BTreeSet<&str>, logged: bool) -> (&'static str, String) {
    // autorewritten
    let is_system = |r: &Row| {
        r.id == s.id
            && (r.major == s.major || r.major == "*")
            && r.system.starts_with("MX Linux") == s.mx
    };
    let rows: Vec<Row> = matrix().filter(is_system).collect();
    let proven = rows.iter().filter(|r| r.grade == "proven");
    let proven = proven.filter(|r| is_release(r, s.version));
    // One restore must have had it all: two aren't added up.
    let nearest = proven
        .map(|r| untested(disks, &r.disks))
        .min_by_key(Vec::len);
    let Some(new) = nearest else {
        return if rows.iter().any(|r| r.grade == "records") {
            (
                "records",
                "No Mondo backup of this system has been restored in a test yet; only its \
                 records were tested."
                    .into(),
            )
        } else {
            (
                "modelled",
                "No Mondo backup of this system has been tested.  Keep the old disk until the \
                 restored system has started."
                    .into(),
            )
        };
    };
    let mut but = Vec::new();
    if !new.is_empty() {
        but.push(format!("not with disks like these ({})", new.join(", ")));
    }
    if !logged {
        but.push("not from a backup without a usable log of Mondo's".into());
    }
    if but.is_empty() {
        let text = "Restores of this system from Mondo backups have been tested.";
        return ("proven", text.into());
    }
    let name = if new.is_empty() {
        "proven_other_records"
    } else {
        "proven_other_disks"
    };
    let but = but.join(", and ");
    let text = format!("Restores of this system have been tested, but {but}.");
    (name, text)
}

/// `mondo.grade`; all but the best is an open point too.
pub(super) fn plan(work: &mut Work<'_>) -> Value {
    // autorewritten
    let (name, text) = name_and_text(work);
    if name != "proven" {
        let mut tested = Vec::new();
        for r in matrix().filter(|r| r.grade == "proven") {
            if !tested.contains(&r.system) {
                tested.push(r.system);
            }
        }
        let words = Words {
            what: text.clone(),
            why: format!(
                "every system and every kind of disk has its own ways; restored in tests were {}",
                tested.join(", ")
            ),
            risk: "something that nobody has seen yet can keep it from starting".into(),
            ..Words::default()
        };
        let from = (Whence::Derived, "the list of tests in bko-mondo");
        let kind = OpenKind::Unproven;
        work.marks
            .open("system_unproven", kind, Vec::new(), from, words);
    }
    Obj::new().set("name", name).set("text", text).build()
}

/// The grade of the system in WORK, or `unsure` where it may be another one.
fn name_and_text(work: &Work<'_>) -> (&'static str, String) {
    // autorewritten
    let facts = work.facts;
    // It may be one that was made from the one that was tested.  And of the
    // user's word nothing can be held against the release's codename.
    if facts.os_copy.is_some() || facts.os_set.is_some() {
        let text = "It isn't sure which system this is, so nothing can be said of tests with it.";
        return ("unsure", text.into());
    }
    let os_release = |key: &str| {
        let value = facts.os_release.here().and_then(|o| o.get(key));
        value.map_or("", String::as_str)
    };
    let version = os_release("VERSION_ID");
    let codename = os_release("VERSION_CODENAME");
    let (id, major) = work.system;
    let mx = facts.names.kept.contains_key(MX);
    let mx_first = if mx {
        "This is MX Linux, though it calls itself Debian.  "
    } else {
        ""
    };
    if codename_of(id, version).is_some_and(|own| own != codename) {
        let version = show(version.as_bytes());
        let codename = if codename.is_empty() {
            "no codename".into()
        } else {
            format!("the codename {}", show(codename.as_bytes()))
        };
        let text = format!(
            "{mx_first}Its os-release has the version {version} with {codename}, which don't belong \
             together, so nothing can be said of tests with it."
        );
        return ("unsure", text);
    }
    let system = System {
        id,
        major,
        version,
        mx,
    };
    let logged = facts.fdisk.here().is_some_and(|disks| !disks.is_empty());
    let (name, text) = grade(&system, &disks(work), logged);
    (name, format!("{mx_first}{text}"))
}

#[cfg(test)]
mod tests {
    use super::super::btrfs::tests::ROOTFS;
    use super::super::fdisk::TableKind;
    use super::super::gather::fixture;
    use super::super::mountlist::RowSize;
    use super::super::names::{BACKUP_SERVER, MAIL_GATEWAY};
    use super::super::system::Set;
    use super::super::testing::*;
    use super::super::{Facts, Found, Small, facts, refuse};
    use super::*;
    use crate::json;
    use crate::media::IS_LINK;

    const HOLT: &str = include_str!("../../../holt/src/osrel.rs");

    /// Rows of the matrix that `main` has in SUPPORTED, but this branch not
    /// yet.  None today: both tables are the same.
    const NOT_HERE_YET: [(&str, &str); 0] = [];

    /// The systems with a proven row, in the order of the matrix: of the 19 that
    /// `layout` takes, and MX Linux.
    const SYSTEMS: [&str; 13] = [
        "Debian 12",
        "MX Linux 25",
        "Debian 13",
        "Ubuntu 24.04",
        "Ubuntu 26.04",
        "Linux Mint 22",
        "Zorin OS 18",
        "KDE neon",
        "elementary OS 8",
        "Devuan 6",
        "Kali Linux",
        "Rocky Linux 10",
        "Fedora 44",
    ];

    const PROVEN: &str = "Restores of this system from Mondo backups have been tested.";
    const MODELLED: &str = "No Mondo backup of this system has been tested.  Keep the old disk \
                            until the restored system has started.";
    const UNSURE: &str =
        "It isn't sure which system this is, so nothing can be said of tests with it.";
    const IS_MX: &str = "This is MX Linux, though it calls itself Debian.  ";

    /// For a file system that no real backup has.
    const DATA: &str = "11111111-2222-3333-4444-555555555555";

    /// bko-holt's table, ID and major version.
    fn supported() -> Vec<(&'static str, &'static str)> {
        let (_, table) = HOLT.split_once("pub const SUPPORTED").unwrap();
        let (table, _) = table.split_once("\n];").unwrap();
        let rows = table.lines().filter_map(|l| {
            let mut words = l.strip_prefix("    (\"")?.split('"');
            Some((words.next()?, words.nth(1)?))
        });
        rows.collect()
    }

    /// The fields of every line of the matrix but the comments; the first has the
    /// names of the columns.
    fn lines_of_the_matrix() -> Vec<Vec<&'static str>> {
        let lines = MATRIX.lines().filter(|l| !l.starts_with('#'));
        lines.map(|l| l.split('\t').collect()).collect()
    }

    fn real(name: &str) -> Facts {
        facts::read(&fixture::load(name))
    }

    /// V's open point CODE, if there is just one.
    fn point<'a>(v: &'a Value, code: &str) -> Option<&'a Value> {
        let all = v.arr_at(&["mondo", "open"]).iter();
        let of_it: Vec<_> = all.filter(|o| o.get_str("code") == Some(code)).collect();
        assert!(of_it.len() < 2, "{of_it:?}");
        of_it.first().copied()
    }

    /// The grade of F, its name and text.  All but the best must be an open point with
    /// the same text.
    fn graded(f: &Facts) -> (String, String) {
        let v = made(f, &[]);
        let get = |key| v.str_at(&["mondo", "grade", key]).unwrap().to_string();
        let (name, text) = (get("name"), get("text"));
        let open = point(&v, "system_unproven").map(|o| o.get_str("what").unwrap());
        assert_eq!(open, Some(&*text).filter(|_| name != "proven"), "{name}");
        (name, text)
    }

    fn name_of(f: &Facts) -> String {
        graded(f).0
    }

    /// F's system was restored, but with nothing like WHAT.
    fn lacks(f: &Facts, what: &str) {
        lacks_after("", f, what);
    }

    /// The same with OWN in front of the text.
    fn lacks_after(own: &str, f: &Facts, what: &str) {
        let text = format!(
            "{own}Restores of this system have been tested, but not with disks like these ({what})."
        );
        assert_eq!(graded(f), ("proven_other_disks".into(), text));
    }

    /// Makes F the release VERSION of the system ID, with the codename that belongs to it.
    fn named(f: &mut Facts, id: &str, version: &str) {
        let own = codename_of(id, version).unwrap_or_default();
        let os = here(&mut f.os_release);
        os.insert("ID".into(), id.into());
        os.insert("VERSION_ID".into(), version.into());
        os.insert("VERSION_CODENAME".into(), own.into());
    }

    fn codename(f: &mut Facts, name: &str) {
        here(&mut f.os_release).insert("VERSION_CODENAME".into(), name.into());
    }

    fn is_mx(f: &mut Facts) {
        f.names.kept.insert(MX.into(), Some(1));
    }

    /// Cuts F's first disk up into PARTS, with a smaller `/` to make room for more.
    fn cut_up(f: &mut Facts, table: TableKind, parts: &[&str]) {
        vda(f).parts = disk("/dev/vda", 0, table, "", parts).parts;
        here(&mut f.mountlist)[0].size = RowSize::Kib(10_000_000);
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
    }

    fn words(text: &str) -> BTreeSet<&str> {
        text.split(' ').collect()
    }

    #[test]
    fn the_matrix_has_every_linux_that_holt_restores() {
        // autorewritten
        let holt = supported();
        assert!(holt.len() >= 74, "{}", holt.len());
        let matrix: BTreeSet<_> = matrix().map(|r| (r.id, r.major)).collect();
        for row in holt.iter().filter(|h| !refuse::OTHERS.contains(&h.0)) {
            assert!(matrix.contains(row), "tests/matrix.tsv lacks {row:?}");
        }
        for row in &matrix {
            let known = holt.contains(row) || NOT_HERE_YET.contains(row);
            assert!(known, "bko-holt doesn't restore {row:?}");
        }
        for row in NOT_HERE_YET {
            assert!(matrix.contains(&row) && !holt.contains(&row), "{row:?}");
        }
        for id in refuse::OTHERS {
            assert!(holt.iter().any(|h| h.0 == id), "{id}");
        }
    }

    #[test]
    fn every_line_of_the_matrix_has_its_form() {
        // autorewritten
        let lines = lines_of_the_matrix();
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
                system,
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
            let first = guest == "-" || guests.insert(guest);
            assert!(first, "{guest} is there twice");
            let mondos = ["native", "workaround", "no", "unsettled"];
            assert!(mondos.contains(&mondo), "{l:?}");
            let is_word = |d| WORDS.iter().any(|w| w.0 == d);
            assert!(disks == "-" || disks.split(' ').all(is_word), "{l:?}");
            assert!(stage.parse::<u8>().is_ok_and(|s| s <= 7), "{l:?}");
            assert!(["own", "build-host", "odd", "?"].contains(&mkfs), "{l:?}");
            let grades = ["proven", "records", "modelled", "-"];
            assert!(grades.contains(&grade), "{l:?}");
            // One that `layout` takes has a grade, and no other.
            let version = Some(major).filter(|m| *m != "-");
            let taken = refuse::family(id, version, None).is_some();
            assert_eq!(taken, grade != "-", "{l:?}");
            // These call themselves Fedora or Debian, and are known by a file.
            let names = [
                "kinoite44",
                "kinoite45",
                "truenas25",
                "proxmox9",
                "proxmox9-mirror",
            ];
            let other = names.contains(&guest) || [BACKUP_SERVER, MAIL_GATEWAY].contains(&system);
            assert_eq!(!taken || other, expect == "os_unsupported", "{l:?}");
        }
    }

    /// Of a row whose fields are all there, and of one where `-` stands for nothing.
    #[test]
    fn a_row_has_the_fields_of_its_line() {
        // autorewritten
        let of = |guest: &str| {
            let lines = lines_of_the_matrix();
            let at = lines[1..].iter().position(|l| l[3] == guest).unwrap();
            matrix().nth(at).unwrap()
        };
        let mint = Row {
            id: "linuxmint",
            major: "22",
            system: "Linux Mint 22",
            mondo: "native",
            disks: words("bios mbr ext4 swap f2fs"),
            grade: "proven",
            fixture: Some("mint22"),
        };
        assert_eq!(of("mint22"), mint);
        let guix = Row {
            id: "guix",
            major: "",
            system: "Guix System",
            mondo: "no",
            disks: BTreeSet::new(),
            grade: "-",
            fixture: None,
        };
        assert_eq!(of("guix15"), guix);
    }

    /// What is proven has the records it was proven with, and they are of
    /// that guest and system, with those disks: no word may be claimed that they
    /// lack.
    #[test]
    fn what_is_proven_has_a_fixture() {
        // autorewritten
        // The first ones have names of their own.
        let first = [
            ("deb", "debian12"),
            ("ubuefi", "ubuntu24-uefi"),
            ("rlvm", "rocky10-lvm"),
        ];
        let mut fixtures = Vec::new();
        for (line, r) in lines_of_the_matrix()[1..].iter().zip(matrix()) {
            assert_eq!(r.grade == "proven", r.fixture.is_some(), "{r:?}");
            let Some(name) = r.fixture else { continue };
            let of_guest = first.iter().find(|f| f.0 == name).map_or(name, |f| f.1);
            assert_eq!(of_guest, line[3], "the fixture {name} is another guest's");
            let f = real(name);
            let os = f.os_release.here().unwrap();
            assert_eq!(os["ID"], r.id, "{name}");
            let major = os["VERSION_ID"].split('.').next();
            assert!(
                ["*", major.unwrap()].contains(&r.major),
                "{name}: {major:?}"
            );
            let mx = f.names.kept.contains_key(MX);
            assert_eq!(mx, r.system.starts_with("MX Linux"), "{name}");
            assert_eq!(name_of(&f), "proven", "{name}");
            assert_eq!(words_of(&made(&f, &[])), r.disks, "{name}");
            fixtures.push(name.to_string());
        }
        // And every backup that is here with an approved restore is one.
        fixtures.sort_unstable();
        assert_eq!(fixtures, fixture::whole());
    }

    /// The words for the disks of V, a layout with a proven row, told from the layout alone.
    fn words_of(v: &Value) -> BTreeSet<&str> {
        // autorewritten
        fn kind(d: &Value) -> Option<&str> {
            let kind = d.str_at(&["content", "type"])?;
            Some(if kind == "LVM2_member" { "lvm" } else { kind })
        }
        // DOS, Windows and Linux have a type each for an extended partition.
        let extended = |p: &Value| {
            let kind = p.get_str("type");
            kind.is_some_and(|t| ["0x05", "0x0f", "0x85"].contains(&t))
        };
        let disks = v.arr_at(&["storage", "disks"]);
        let mut all = BTreeSet::from([v.str_at(&["firmware", "mode"]).unwrap()]);
        all.extend((disks.len() > 1).then_some("several"));
        for d in disks {
            let gpt = d.str_at(&["partition_table", "type"]) == Some("gpt");
            all.insert(if gpt { "gpt" } else { "mbr" });
            all.extend((d.get_u64("logical_sector_size") == Some(4096)).then_some("4k"));
            let parts = d.arr_at(&["partitions"]);
            all.extend(parts.iter().filter_map(kind));
            all.extend((!gpt && parts.iter().any(extended)).then_some("logical"));
        }
        let volumes = v.arr_at(&["storage", "dm_devices"]).iter();
        all.extend(volumes.filter_map(kind));
        all
    }

    #[test]
    fn the_proven_systems_are_these() {
        let proven = matrix().filter(|r| r.grade == "proven");
        let systems: BTreeSet<&str> = proven.map(|r| r.system).collect();
        assert_eq!(systems, SYSTEMS.into());
    }

    #[test]
    fn the_grade_goes_by_the_system_and_by_its_disks() {
        // autorewritten
        for f in [deb(), ubuefi(), rlvm()] {
            assert_eq!(graded(&f), ("proven".into(), PROVEN.into()));
        }
        let mut f = deb();
        named(&mut f, "debian", "14");
        assert_eq!(graded(&f), ("modelled".into(), MODELLED.into()));

        // Debian 12 was proven with BIOS and an MBR.
        let mut f = ubuefi();
        named(&mut f, "debian", "12");
        lacks(&f, "UEFI, GPT, FAT");
        // Without its swap there is nothing on it that wasn't tested.
        let mut f = deb();
        here(&mut f.mountlist).retain(|r| r.mount != "swap");
        here(&mut f.fstab).retain(|l| l.fstype != "swap");
        here(&mut f.swaps).clear();
        f.resume = Found::Absent;
        assert_eq!(name_of(&f), "proven");
    }

    #[test]
    fn all_but_the_best_grade_is_an_open_point() {
        // autorewritten
        let mut f = deb();
        named(&mut f, "debian", "14");
        let v = made(&f, &[]);
        let grade = format!(r#"{{"name":"modelled","text":"{MODELLED}"}}"#);
        assert_eq!(at(&v, "/mondo/grade").compact(), grade);
        let want = Obj::new()
            .set("code", "system_unproven")
            .set("level", "start")
            .set("kind", "unproven")
            .set("paths", Vec::<String>::new())
            .set("from", "derived")
            .set("source", "the list of tests in bko-mondo")
            .set("what", MODELLED)
            .set(
                "why",
                format!(
                    "every system and every kind of disk has its own ways; restored in tests \
                     were {}",
                    SYSTEMS.join(", ")
                ),
            )
            .set(
                "risk",
                "something that nobody has seen yet can keep it from starting",
            )
            .set("change", Vec::<String>::new());
        assert_eq!(point(&v, "system_unproven"), Some(&want.build()));
    }

    #[test]
    fn a_system_whose_records_alone_were_tested() {
        // autorewritten
        // No row says so yet; the line is there for the first.
        assert!(!matrix().any(|r| r.grade == "records"));
        let none = System {
            id: "nothing",
            major: "1",
            version: "1",
            mx: false,
        };
        let modelled = ("modelled", MODELLED.to_string());
        assert_eq!(grade(&none, &BTreeSet::new(), true), modelled);
    }

    /// Rocky 10 on an MBR without LVM was restored, and with LVM on GPT.  One of
    /// the two must have it all.
    #[test]
    fn two_proven_rows_are_not_added_up() {
        // autorewritten
        assert_eq!(name_of(&real("rocky10-old")), "proven");
        assert_eq!(name_of(&rlvm()), "proven");
        let rows = matrix().filter(|r| r.id == "rocky" && r.grade == "proven");
        let rows: Vec<_> = rows.map(|r| r.disks).collect();
        assert_eq!(rows.len(), 2);
        let rocky = System {
            id: "rocky",
            major: "10",
            version: "10.2",
            mx: false,
        };
        let mut disks = &rows[0] | &rows[1];
        assert_eq!(grade(&rocky, &disks, true).0, "proven_other_disks");
        disks.remove("mbr");
        assert_eq!(grade(&rocky, &disks, true).0, "proven");
        // And GPT without LVM neither was.
        disks.remove("lvm");
        let (name, text) = grade(&rocky, &disks, true);
        assert_eq!(name, "proven_other_disks");
        // Both rows are as near: the first one counts.
        assert!(text.ends_with("(no LVM)."), "{text}");
    }

    /// Kali has no major version.
    #[test]
    fn a_row_for_any_version_counts_for_each() {
        // autorewritten
        let row = matrix().find(|r| r.id == "kali").unwrap();
        assert_eq!((row.major, row.grade), ("*", "proven"));
        for major in ["*", "2026", ""] {
            let kali = System {
                id: "kali",
                major,
                version: "2026.4",
                mx: false,
            };
            assert_eq!(grade(&kali, &row.disks, true).0, "proven", "{major}");
        }
    }

    /// Each word that is found by looking, and not in a name.
    #[test]
    fn every_kind_of_disk_is_seen() {
        // autorewritten
        let two_stripes = |group: &mut Value| {
            let segments = r#"[{"start_extent": 0, "extent_count": 410, "type": "striped",
                 "stripe_count": 2, "stripe_size": 128, "stripes": ["pv0", 0, "pv0", 205]}]"#;
            let segments = json::parse(segments).unwrap();
            set(group, "/logical_volumes/0/segments", segments);
        };
        // Rocky 10 with a volume in two stripes, on the one disk.
        let mut f = rlvm();
        two_stripes(group(&mut f));
        lacks(&f, "striped volumes");

        // With a group on a second disk.
        let mut f = rlvm();
        data_group(&mut f, "data", &["a"]);
        below(&mut f, "srv", 3);
        row(&mut f, &format!("/dev/mapper/data-a /srv xfs lvm {DATA}"));
        line(&mut f, "/dev/mapper/data-a /srv xfs defaults");
        lacks(&f, "more than one disk");
        // Stripes in one of the two groups are enough.
        let Some(Found::Here(t)) = f.lvm_backups.get_mut("rl_rocky10-lvm") else {
            panic!("no group");
        };
        two_stripes(&mut t.group);
        lacks(&f, "more than one disk, striped volumes");
        // Each disk has a table of its own.
        let parts = ["1 2048 20967424 8e"];
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            10_737_418_240,
            TableKind::Dos,
            "aaaaaaaa",
            &parts,
        );
        lacks(&f, "an MBR, more than one disk, striped volumes");

        // Debian 12 with 4096-byte sectors.
        let mut f = deb();
        let parts = [
            "*1 256 249856 83",
            "2 250112 499968 82",
            "3 750080 3443968 83",
        ];
        let vda = vda(&mut f);
        *vda = disk("/dev/vda", vda.bytes, TableKind::Dos, "6fbfc5db", &parts);
        vda.sector_size = Some(4096);
        lacks(&f, "4096-byte sectors");
    }

    /// With an MBR the fifth partition is in an extended one.  GPT has no such thing.
    #[test]
    fn a_partition_in_an_extended_one_is_logical() {
        // autorewritten
        let mut f = deb();
        row(&mut f, &format!("/dev/vda5 /home ext4 1048576 {DATA}"));
        line(&mut f, &format!("UUID={DATA} /home ext4 defaults 2"));
        below(&mut f, "home", 5);
        let parts = [
            "*1 2048 1998848 83",
            "2 2000896 3999744 82",
            "3 6000640 20000000 83",
            "4 26001408 7000000 5",
            "5 26003456 2097152 83",
        ];
        cut_up(&mut f, TableKind::Dos, &parts);
        lacks(&f, "logical partitions");

        let mut f = ubuefi();
        row(&mut f, &format!("/dev/vda5 /home ext4 1048576 {DATA}"));
        line(&mut f, &format!("UUID={DATA} /home ext4 defaults 2"));
        below(&mut f, "home", 5);
        let parts = [
            "1 2048 1562624 EFI System",
            "2 1564672 20000000 Linux filesystem",
            "5 26003456 2097152 Linux filesystem",
        ];
        cut_up(&mut f, TableKind::Gpt, &parts);
        assert_eq!(name_of(&f), "proven");
    }

    /// btrfs, F2FS and NILFS2 were each restored on some systems, with `/` on them and
    /// `/boot` on ext4 or XFS.  That says nothing of another system with such disks, nor of
    /// the same one with other disks, nor of `/boot` or a data disk on one.
    #[test]
    fn a_file_system_of_stage_3_is_proven_where_it_was_restored_and_nowhere_else() {
        // autorewritten
        let on = |id: &str, version: &str, kind: &str| {
            let mut f = if kind == "btrfs" {
                on_btrfs(&[ROOTFS])
            } else {
                deb()
            };
            if ["f2fs", "nilfs2"].contains(&kind) {
                root_is(&mut f, kind, "rw,relatime");
            }
            if id == "fedora" {
                red_hat(&mut f);
            } else {
                named(&mut f, id, version);
            }
            f
        };
        for (id, version, kind, what) in [
            ("debian", "13", "btrfs", ""),
            ("debian", "13", "f2fs", "F2FS"),
            ("debian", "13", "nilfs2", "NILFS2"),
            // By debian13-old, not by debian13.
            ("debian", "13", "ext4", ""),
            ("debian", "12", "btrfs", "btrfs"),
            ("linuxmint", "22.3", "f2fs", ""),
            ("linuxmint", "22.3", "btrfs", "btrfs"),
            ("linuxmint", "22.3", "nilfs2", "NILFS2"),
            ("linuxmint", "22.3", "ext4", ""),
            ("zorin", "18", "nilfs2", ""),
            ("zorin", "18", "btrfs", "btrfs"),
            ("zorin", "18", "f2fs", "F2FS"),
            ("zorin", "18", "ext4", ""),
            ("fedora", "44", "btrfs", ""),
            ("fedora", "44", "f2fs", "F2FS, / not on btrfs"),
            // Both of Fedora's have an ext4 or an XFS, for `/boot`.
            ("fedora", "44", "ext4", "/ not on btrfs"),
            ("devuan", "6", "btrfs", "btrfs"),
        ] {
            let f = on(id, version, kind);
            if what.is_empty() {
                assert_eq!(name_of(&f), "proven", "{id} {version} {kind}");
            } else {
                lacks(&f, what);
            }
        }
        assert_eq!(name_of(&on("debian", "14", "btrfs")), "modelled");

        // `/boot` in `/`, for GRUB to read.
        for (id, version, kind, name) in [
            ("debian", "13", "btrfs", "btrfs"),
            ("linuxmint", "22.3", "f2fs", "F2FS"),
            ("zorin", "18", "nilfs2", "NILFS2"),
        ] {
            let mut f = on(id, version, kind);
            here(&mut f.mountlist).retain(|r| r.mount != "/boot");
            here(&mut f.fstab).retain(|l| l.file != "/boot");
            here(&mut f.mounts).retain(|m| m.target != "/boot");
            here(&mut f.df).retain(|r| r.target != "/boot");
            here(&mut f.df_inodes).retain(|r| r.device != "/dev/vda1");
            vda(&mut f).parts.remove(0);
            f.partitions = Found::Absent;
            for g in f.grub_cfg.values_mut() {
                here(g).fs_uuids = [ROOT.to_string()].into();
            }
            lacks(&f, &format!("/boot on {name}"));
        }

        // `/` on ext4 and data on a btrfs: Debian 13 was restored with either, but not so.
        let mut f = on("debian", "13", "ext4");
        row(&mut f, &format!("/dev/vda4 /srv btrfs 1048576 {DATA}"));
        line(&mut f, &format!("UUID={DATA} /srv btrfs defaults"));
        let options = "rw,relatime,space_cache=v2,subvolid=5,subvol=/";
        mount(&mut f, &format!("/dev/vda4 /srv btrfs {options}"));
        below(&mut f, "srv", 5);
        let parts = [
            "*1 2048 1998848 83",
            "2 2000896 3999744 82",
            "3 6000640 20000000 83",
            "4 26001408 2097152 83",
        ];
        cut_up(&mut f, TableKind::Dos, &parts);
        lacks(&f, "btrfs elsewhere than at /");
    }

    /// `/` in the top level, as Debian's installer had it before it made @rootfs.
    #[test]
    fn fstab_says_whether_the_root_is_the_top_level_and_else_the_log() {
        // autorewritten
        let top = "subvolid=5,subvol=/";
        for (listed, shown, is) in [
            ("defaults", top, true),
            ("subvolid=5", "subvol=/@rootfs", true),
            ("subvol=@rootfs", top, false),
            ("defaults", "", true),
        ] {
            let mut f = on_btrfs(&[("/", listed, shown)]);
            named(&mut f, "debian", "13");
            if is {
                lacks(&f, "/ in the top level of a btrfs");
            } else {
                assert_eq!(name_of(&f), "proven", "{listed}, {shown}");
            }
        }
    }

    /// The backups that were restored had Mondo's log, whole.
    #[test]
    fn without_the_log_nothing_was_tested() {
        // autorewritten
        let text = "Restores of this system have been tested, but not from a backup without \
                    a usable log of Mondo's.";
        let other_records = ("proven_other_records".to_string(), text.to_string());
        for f in [deb(), ubuefi(), rlvm()] {
            assert_eq!(graded(&no_log(f)), other_records);
        }
        // Its list of partitions is what counts.
        for none in [Found::Absent, bad("it is damaged"), Found::Here(Vec::new())] {
            let mut f = deb();
            f.fdisk = none;
            assert_eq!(graded(&f), other_records);
        }
        let mut f = no_log(ubuefi());
        named(&mut f, "debian", "12");
        let text = "Restores of this system have been tested, but not with disks like these \
                    (UEFI, GPT, FAT), and not from a backup without a usable log of Mondo's.";
        assert_eq!(graded(&f), ("proven_other_disks".into(), text.into()));
    }

    /// MX Linux has Debian's os-release and starts in another way.
    #[test]
    fn mx_linux_is_not_debian() {
        // autorewritten
        let mut f = deb();
        assert_eq!(name_of(&f), "proven");
        is_mx(&mut f);
        for (version, name, text) in [("12", "modelled", MODELLED), ("13", "proven", PROVEN)] {
            named(&mut f, "debian", version);
            assert_eq!(graded(&f), (name.into(), format!("{IS_MX}{text}")));
        }
        // An MX of Debian 12, whose version was damaged.
        codename(&mut f, "bookworm");
        let text = "Its os-release has the version 13 with the codename bookworm, which don't \
                    belong together, so nothing can be said of tests with it.";
        assert_eq!(graded(&f), ("unsure".into(), format!("{IS_MX}{text}")));

        // What was restored of the one says nothing about the other.
        let mut f = real("mx25");
        assert_eq!(name_of(&f), "proven");
        f.names.kept.remove(MX);
        lacks(&f, "ext2");
        let mut f = real("debian13-4kn");
        assert_eq!(name_of(&f), "proven");
        is_mx(&mut f);
        lacks_after(IS_MX, &f, "UEFI, GPT, 4096-byte sectors, FAT");
        let mx = matrix().filter(|r| r.system.contains("MX"));
        let mx: Vec<_> = mx.map(|r| (r.id, r.major)).collect();
        assert_eq!(mx, [("debian", "13")]);
    }

    /// Ubuntu 26.04 whose `VERSION_ID` was damaged to 24.04 isn't the release
    /// that was tested.
    #[test]
    fn a_version_with_the_codename_of_another_was_never_tested() {
        // autorewritten
        for (mut f, version, other, shown) in [
            (deb(), "12", Some("trixie"), "the codename trixie"),
            (ubuefi(), "24.04", Some("resolute"), "the codename resolute"),
            (ubuefi(), "24.04", Some("noble "), "the codename noble "),
            (ubuefi(), "24.04", Some(""), "no codename"),
            (ubuefi(), "24.04", None, "no codename"),
        ] {
            assert_eq!(name_of(&f), "proven");
            here(&mut f.os_release).remove("VERSION_CODENAME");
            if let Some(c) = other {
                codename(&mut f, c);
            }
            let text = format!(
                "Its os-release has the version {version} with {shown}, which don't belong \
                 together, so nothing can be said of tests with it."
            );
            assert_eq!(graded(&f), ("unsure".into(), text));
        }
        // Nothing in them can pass for another text.
        let mut f = deb();
        named(&mut f, "debian", "12.\\5");
        codename(&mut f, "book\\worm");
        let (_, text) = graded(&f);
        let shown = r"has the version 12.\\5 with the codename book\\worm, which";
        assert!(text.contains(shown), "{text}");
    }

    /// Each release that was proven is in the table as its backup had it, and no other.
    #[test]
    fn the_codenames_are_those_of_the_restored_backups() {
        // autorewritten
        let mut used = BTreeSet::new();
        for name in matrix().filter_map(|r| r.fixture) {
            let f = real(name);
            let os = f.os_release.here().unwrap();
            let (id, version) = (&os["ID"][..], &os["VERSION_ID"][..]);
            // Rocky has no line for it, and Fedora an empty one.
            let own = os.get("VERSION_CODENAME").map(String::as_str);
            let own = own.filter(|c| !c.is_empty());
            assert_eq!(codename_of(id, version), own, "{name}");
            assert!(own.is_some() || ["rocky", "fedora"].contains(&id), "{name}");
            used.extend(own.map(|c| (id.to_string(), c.to_string())));
        }
        let all = CODENAMES.map(|c| (c.0.to_string(), c.2.to_string()));
        assert_eq!(used, all.into());
    }

    #[test]
    fn a_codename_is_for_a_release_with_all_its_updates() {
        // autorewritten
        for version in ["12", "12.", "12.5"] {
            assert_eq!(
                codename_of("debian", version),
                Some("bookworm"),
                "{version}"
            );
        }
        for (id, version) in [
            ("debian", "120"),
            ("debian", "1"),
            ("debian", ""),
            ("ubuntu", "12"),
            ("ubuntu", "24.10"),
            ("ubuntu", "24"),
        ] {
            assert_eq!(codename_of(id, version), None, "{id} {version}");
        }
    }

    #[test]
    fn the_number_after_the_dot_counts_where_the_name_has_one() {
        // autorewritten
        for (version, want) in [
            ("24.04", "proven"),
            ("24.04.5", "proven"),
            ("24.10", "modelled"),
            ("24", "modelled"),
            ("24.040", "modelled"),
            ("26.04", "proven"),
            ("26.10", "modelled"),
        ] {
            let mut f = ubuefi();
            named(&mut f, "ubuntu", version);
            assert_eq!(name_of(&f), want, "{version}");
        }
        let mut f = rlvm();
        for version in ["10.1", "10.3", "10"] {
            named(&mut f, "rocky", version);
            assert_eq!(name_of(&f), "proven", "{version}");
        }
    }

    /// A system made from Ubuntu has Ubuntu's `/usr/lib/os-release` at times.
    #[test]
    fn a_system_that_is_not_known_for_sure_was_never_tested() {
        // autorewritten
        let (own, copy) = ("etc/os-release", "usr/lib/os-release");
        let damaged = || Small::Unreadable("set 1 is damaged".into());
        let mut b = fixture::load("ubuefi");
        let ubuntu = b.files[copy].clone();
        let tuxedo = "NAME=\"TUXEDO OS\"\nID=tuxedo\nVERSION_ID=\"24.04\"\n";
        b.names.kept.insert(own.into(), Some(1));
        b.files.insert(own.into(), Small::Bytes(tuxedo.into()));
        assert_eq!(name_of(&facts::read(&b)), "modelled");

        let unsure = ("unsure".to_string(), UNSURE.to_string());
        b.files.insert(own.into(), damaged());
        let f = facts::read(&b);
        assert_eq!(graded(&f), unsure);
        let v = made(&f, &[]);
        let o = point(&v, "os_release_copy").unwrap();
        assert_eq!(o.get_str("level"), Some("start"));
        let what = "the system is taken to be ubuntu 24.04 noble";
        assert_eq!(o.get_str("what"), Some(what));
        assert!(o.get_str("why").unwrap().contains("(set 1 is damaged)"));
        let paths = r#"["/os/id","/os/version_id","/os/version_codename"]"#;
        assert_eq!(o.get("paths").unwrap().compact(), paths);

        // Not there at all, it is the same guess: every system has one.
        let mut gone = b.clone();
        gone.files.remove(own);
        gone.names.kept.remove(own);
        let f = facts::read(&gone);
        assert_eq!(graded(&f), unsure);
        assert_eq!(
            told(&made(&f, &[]), "os_release_copy", "why"),
            "/etc/os-release can't be used (it isn't in the backup)"
        );
        // With both gone it is refused, as ever.
        b.files.insert(copy.into(), damaged());
        refused(&facts::read(&b), &[], "os_unknown", "set 1 is damaged");
        // The usual link leads to the other: that is no guess.
        b.files
            .insert(own.into(), Small::Unreadable(IS_LINK.into()));
        b.files.insert(copy.into(), ubuntu);
        let f = facts::read(&b);
        assert_eq!(name_of(&f), "proven");
        assert_eq!(f.os_copy, None);
    }

    /// Neither that it is MX Linux nor what is wrong with the codename is said of a
    /// system that was guessed at.
    #[test]
    fn a_guess_at_the_system_is_said_before_all_else() {
        // autorewritten
        let set = Set {
            answer: "debian:12".into(),
            keys: vec!["id", "version_id"],
            why: "it isn't in the backup".into(),
        };
        for (copy, set) in [(Some("damaged".to_string()), None), (None, Some(set))] {
            let mut f = deb();
            is_mx(&mut f);
            codename(&mut f, "trixie");
            (f.os_copy, f.os_set) = (copy, set);
            assert_eq!(graded(&f), ("unsure".into(), UNSURE.into()));
        }
    }

    #[test]
    fn what_was_not_tested_is_named() {
        // autorewritten
        let proven = words("bios gpt xfs lvm swap");
        for (have, want) in [
            ("bios gpt xfs lvm swap", ""),
            ("bios gpt xfs lvm", ""),
            ("bios gpt xfs swap", "no LVM"),
            ("uefi gpt vfat xfs lvm", "UEFI, FAT"),
            // One that this program has no word for yet.
            ("bios gpt newfs lvm", "newfs"),
            (
                "bios mbr ext4 logical 4k",
                "an MBR, logical partitions, 4096-byte sectors, ext4, no LVM",
            ),
            ("uefi gpt newfs a\\b", r"UEFI, a\\b, newfs, no LVM"),
        ] {
            assert_eq!(untested(&words(have), &proven).join(", "), want, "{have}");
        }
        // Not even a proven row can prove what has no word.
        let newfs = words("bios newfs");
        assert_eq!(untested(&newfs, &newfs), ["newfs"]);
        // Where more than one is gone.
        let (have, proven) = (words("bios"), words("bios nilfs2 lvm f2fs btrfs xfs"));
        let gone = "no LVM, / not on btrfs, / not on F2FS, / not on NILFS2";
        assert_eq!(untested(&have, &proven).join(", "), gone);
    }
}
