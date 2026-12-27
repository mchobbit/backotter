//! Tier 1 of docs/design/mondo-testing.md: what `layout` makes of the records
//! that Mondo would have made on our test guests.
//!
//! `model/make.py` writes these records from bko-holt's dumps of the guests
//! (holt/tests/corpus), and from Mondo's source, not from what our parsers
//! take.  Then each row of `matrix.tsv` that has a dump must give what it says
//! there, and `judge` holds each layout against the dump: a value that differs
//! without a word is a fault.
//!
//! This file is a module of the library's tests (src/layout/mod.rs), not a test
//! program of its own: it needs `fixture::read`, `judge` and what `silent`
//! has, and none of these should be public for its sake.
//!
//! It needs python3.  Where that isn't there it fails and says so.  To leave it
//! out: `cargo test -- --skip layout::model`, which cargo then counts.

use super::gather::{Backup, fixture};
use super::judge::{Class, Finding, Judged, NEVER, judge, never_had, short, value};
use super::silent::{self, without};
use super::testing::{here as here_mut, set};
use super::{Answers, Small, facts, make, signs};
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const MATRIX: &str = include_str!("matrix.tsv");

fn here(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// A row of the matrix.
struct Row {
    guest: &'static str,
    disks: &'static str,
    expect: &'static str,
    /// Its file systems were made by its own installer.
    own: bool,
}

fn all_rows() -> impl Iterator<Item = Row> {
    let lines = MATRIX.lines().filter(|l| !l.starts_with('#')).skip(1);
    lines.map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        Row {
            guest: f[3],
            disks: f[5],
            expect: f[7],
            own: f[8] == "own",
        }
    })
}

/// Those whose guest has a dump among bko-holt's.
fn rows() -> impl Iterator<Item = Row> {
    all_rows().filter(|r| dump_text(r.guest).is_some())
}

/// The dump of GUEST.  For `mint22-ext4` and `zorin18-ext4`, which bko-holt's
/// dumps lack, that of `mint22` and `zorin18` with their root on ext4.
fn dump_text(guest: &str) -> Option<String> {
    let corpus = here("../holt/tests/corpus");
    let read = |g: &str| std::fs::read_to_string(corpus.join(g).join("src.json")).ok();
    read(guest).or_else(|| Some(on_ext4(&read(guest.strip_suffix("-ext4")?)?)))
}

/// The dump TEXT with the size of each ext4's orphan file, which every bko-holt
/// since 2026-12-27 records: the corpus's dumps are older.
fn with_orphan_sizes(text: &str) -> String {
    fn add(v: &mut Value) {
        match v {
            Value::Arr(all) => all.iter_mut().for_each(add),
            Value::Obj(all) => all.iter_mut().for_each(|(_, v)| add(v)),
            _ => {}
        }
        let mut features = v.arr_at(&["features"]).iter().filter_map(Value::as_str);
        if features.any(|f| f == "orphan_file") {
            v.put("orphan_file_blocks", 512u64);
        }
    }
    let mut d = json::parse(text).unwrap();
    add(&mut d);
    d.compact()
}

/// The dump TEXT with ext4 where the machine has F2FS or NILFS2: as mke2fs makes
/// it at that size, with the features of the ext4 for `/boot` beside it.
fn on_ext4(text: &str) -> String {
    const ODD: [&str; 2] = ["f2fs", "nilfs2"];
    let odd = |v: &Value, key: &str| v.get_str(key).is_some_and(|t| ODD.contains(&t));
    let mut d = json::parse(text).unwrap();
    let parts = "/storage/disks/0/partitions".split('/').skip(1);
    let parts: Vec<&str> = parts.collect();
    let all = d.arr_at(&parts).to_vec();
    let content = |p: &Value| p.get("content").cloned().unwrap_or(Value::Null);
    let model = all.iter().map(content);
    let mut model = model
        .into_iter()
        .find(|c| c.get_str("type") == Some("ext4"));
    let model = model.as_mut().unwrap();
    for (i, p) in all.iter().enumerate() {
        let old = content(p);
        if !odd(&old, "type") {
            continue;
        }
        // mke2fs: an inode for each 16 KiB, as many in each group, and those
        // fill whole blocks of 16.
        let blocks = p.get_u64("size_bytes").unwrap() / 4096;
        let groups = blocks.div_ceil(32768);
        let each = (blocks / 4).div_ceil(groups).next_multiple_of(16);
        set(model, "/uuid", old.get("uuid").unwrap().clone());
        set(model, "/label", old.get("label").unwrap().clone());
        set(model, "/blocks", blocks);
        set(model, "/reserved_blocks", blocks / 20);
        set(model, "/inodes_per_group", each);
        set(model, "/inodes", each * groups);
        // What the kernel doesn't count: the journal, the tables of inodes, two
        // bitmaps for each group and the groups' descriptors.  It keeps 4096
        // blocks back besides the reserved ones.
        let whole = blocks - 16384 - groups * (each / 16 + 2) - 64;
        let mounts = d.at_mut(&["storage", "mounts"]);
        for m in mounts.and_then(Value::as_array_mut).into_iter().flatten() {
            if odd(m, "fstype") {
                let used = m.get_u64("used_bytes").unwrap() / 4096;
                set(m, "/fstype", "ext4");
                set(m, "/super_options", "rw");
                set(m, "/size_bytes", whole * 4096);
                set(
                    m,
                    "/available_bytes",
                    (whole - used - blocks / 20 - 4096) * 4096,
                );
                set(model, "/free_blocks", whole - used);
            }
        }
        let path = format!("/storage/disks/0/partitions/{i}/content");
        set(&mut d, &path, model.clone());
    }
    let fstab = d.at_mut(&["storage", "fstab"]);
    for l in fstab.and_then(Value::as_array_mut).into_iter().flatten() {
        if odd(l, "type") {
            set(l, "/type", "ext4");
        }
    }
    d.compact()
}

/// A machine as make.py has it.
pub(super) struct Model {
    pub backup: Backup,
    /// The log, whole.
    pub log: Vec<u8>,
    dump: Value,
    /// Why Mondo wouldn't have made this backup.
    stops: String,
}

/// Runs make.py on the machines ALL, by name and dump.
fn run(all: &BTreeMap<String, String>, more: &[&str]) -> BTreeMap<String, Model> {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("bko-mondo-model-{}-{n}", std::process::id()));
    let dumps = dir.join("dumps");
    std::fs::create_dir_all(&dumps).unwrap();
    let mut python = Command::new("python3");
    python.arg("-I").arg(here("tests/model/make.py"));
    python.args(more).arg(&dir);
    for (name, text) in all {
        let file = dumps.join(name);
        std::fs::write(&file, text).unwrap();
        python.arg(name).arg(file);
    }
    let out = python.output();
    let out = out.unwrap_or_else(|e| panic!("this test needs python3, and that doesn't run: {e}"));
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "make.py: {error}");
    let made = all.iter().map(|(name, text)| {
        let own = dir.join(name);
        let model = Model {
            backup: fixture::read(&own),
            log: std::fs::read(own.join("log")).unwrap(),
            dump: json::parse(text).unwrap(),
            stops: std::fs::read_to_string(own.join("stops")).unwrap(),
        };
        (name.clone(), model)
    });
    let made = made.collect();
    std::fs::remove_dir_all(&dir).unwrap();
    made
}

/// Every Linux system that bko-holt has a dump of, and the rows' stand-ins.
fn models() -> &'static BTreeMap<String, Model> {
    static ALL: OnceLock<BTreeMap<String, Model>> = OnceLock::new();
    ALL.get_or_init(|| {
        let guests = std::fs::read_dir(here("../holt/tests/corpus")).unwrap();
        let guests = guests.map(|g| g.unwrap().file_name().into_string().unwrap());
        let mut all: BTreeMap<String, String> = guests
            .chain(rows().map(|r| r.guest.to_string()))
            .filter_map(|g| dump_text(&g).map(|t| (g, with_orphan_sizes(&t))))
            .collect();
        all.retain(|_, text| {
            let d = json::parse(text).unwrap();
            let id = d.str_at(&["os", "id"]).unwrap_or_default();
            !super::refuse::OTHERS.contains(&id)
        });
        let mut made = run(&all, &[]);
        // Where Mindi stops and says what to do, its user will have done it.
        let asked = made.iter().filter(|(_, m)| m.stops.contains(ASKS));
        let again = asked.map(|(name, _)| (name.clone(), by_device(&all[name])));
        for (name, mut m) in run(&again.collect(), &[]) {
            m.stops += &made[&name].stops;
            made.insert(name, m);
        }
        made
    })
}

/// "Please replace labels with their correct devices in /etc/fstab", it goes on.
const ASKS: &str = "but you lack the tool to support it";

/// The dump TEXT with devices for labels in fstab.
fn by_device(text: &str) -> String {
    let mut d = json::parse(text).unwrap();
    let fstab = d.at_mut(&["storage", "fstab"]);
    for l in fstab.and_then(Value::as_array_mut).into_iter().flatten() {
        let label = l.get_str("spec").is_some_and(|s| s.contains("LABEL="));
        if let Some(on) = l.get_str("resolves_to").filter(|_| label) {
            let device = format!("/dev/{on}");
            set(l, "/spec", device);
        }
    }
    d.compact()
}

/// How a machine's records came out.
struct Run {
    tier: u8,
    guest: String,
    /// What of them was missing; nothing: "".
    how: &'static str,
    /// `made` and the page, or the refusal's code and its text.
    result: (&'static str, String),
    judged: Option<Judged>,
    /// See `Row`.
    own: bool,
}

const NO_LOG: &str = "without the log";

fn one_run(tier: u8, guest: &str, how: &'static str, b: &Backup, dump: &Value, own: bool) -> Run {
    let made = make::make(&facts::read(b), &Answers::default());
    let judged = made.as_ref().ok().map(|v| judge(v, dump, &[]));
    let result = match made {
        Ok(v) => ("made", page(&v)),
        Err(e) => (e.why.code, e.why.text),
    };
    Run {
        tier,
        guest: guest.into(),
        how,
        result,
        judged,
        own,
    }
}

/// LAYOUT as the user sees it.
fn page(layout: &Value) -> String {
    let mut out = Vec::new();
    super::show::text(layout, None, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

/// GUEST's records, and once more without the log, which has the most of all.
fn both(tier: u8, guest: &str, b: &Backup, dump: &Value, own: bool, out: &mut Vec<Run>) {
    out.push(one_run(tier, guest, "", b, dump, own));
    if out.last().is_some_and(|r| r.judged.is_some()) {
        let mut c = b.clone();
        without(&mut c, "missing log");
        out.push(one_run(tier, guest, NO_LOG, &c, dump, own));
    }
}

/// Every row of the matrix that has a dump, and every real backup among the
/// fixtures that came with one.
fn runs() -> &'static Vec<Run> {
    static ALL: OnceLock<Vec<Run>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out = Vec::new();
        for r in rows() {
            let m = &models()[r.guest];
            both(1, r.guest, &m.backup, &m.dump, r.own, &mut out);
        }
        out.extend(real(&here("tests/fixtures/layout")));
        out
    })
}

/// The real backups below DIR, in the form of tests/fixtures/layout, that have
/// a `dump.json`: bko-holt's of the same machine, from the same boot.
fn real(dir: &Path) -> Vec<Run> {
    let all = std::fs::read_dir(dir).unwrap();
    let mut all: Vec<PathBuf> = all.map(|e| e.unwrap().path()).collect();
    all.sort();
    let mut out = Vec::new();
    for d in all {
        let Ok(text) = std::fs::read_to_string(d.join("dump.json")) else {
            continue;
        };
        let name = d.file_name().unwrap().to_str().unwrap();
        // The same installation, which ran one of its older kernels.
        let guest = name.strip_suffix("-old-kernel").unwrap_or(name);
        let own = all_rows().any(|r| r.guest == guest && r.own);
        let dump = json::parse(&text).unwrap();
        both(2, name, &fixture::read(&d), &dump, own, &mut out);
    }
    out
}

/// The guests whose real records agreed with the model.
pub(super) fn calibrated_guests() -> impl Iterator<Item = &'static str> {
    const DONE: &str = include_str!("model/calibrated.tsv");
    let lines = DONE.lines().filter(|l| !l.starts_with('#')).skip(1);
    lines.filter_map(|l| l.split('\t').next())
}

/// The kinds of disks (`WORDS` in src/layout/grade.rs) for which a real backup's
/// records had the text that make.py writes: `model/calibrated.tsv`, which
/// calibrate.py writes.
fn calibrated() -> BTreeSet<&'static str> {
    let guests: BTreeSet<&str> = calibrated_guests().collect();
    let rows = all_rows().filter(|r| guests.contains(r.guest));
    rows.flat_map(|r| r.disks.split(' ')).collect()
}

/// A line for each row: what it gives, and how the values were.
fn results(runs: &[Run]) -> String {
    let done = calibrated();
    let mut out = String::from(
        "# What `layout` makes of the modelled records of each guest that has a dump (tier 1),\n\
         # and of the real backups that came with one (tier 2).  Written by\n\
         # `BKO_MONDO_WRITE=1 cargo test --lib layout::model`, which fails without that if it\n\
         # isn't so any more.  right, wrong: guesses; gaps: other differences, each with a\n\
         # reason in src/layout/judge.rs; those in brackets are without Mondo's log.\n\
         # uncalibrated: the kinds of disks for which no real backup's records were held\n\
         # against the model's yet, so that both could share a misreading of Mondo's source\n\
         tier\tguest\texpect\tresult\tright\twrong\tgaps\tuncalibrated\n",
    );
    for r in runs.iter().filter(|r| r.how.is_empty()) {
        let row = all_rows().find(|x| x.guest == r.guest);
        let bare = runs
            .iter()
            .find(|x| (x.tier, &x.guest, x.how) == (r.tier, &r.guest, NO_LOG));
        let count = |class: fn(&Class) -> bool| {
            let of = |r: &Run| {
                let all = r.judged.iter().flat_map(|j| &j.findings);
                all.filter(|f| class(&f.class)).count()
            };
            match (&r.judged, bare) {
                (None, _) => "-".into(),
                (_, None) => of(r).to_string(),
                (_, Some(b)) => format!("{} ({})", of(r), of(b)),
            }
        };
        let right = count(|c| *c == Class::Right);
        let wrong = count(|c| *c == Class::Wrong);
        let gaps = count(|c| matches!(c, Class::Gap(_)));
        let disks = row.as_ref().map_or("-", |r| r.disks).split(' ');
        let new: Vec<&str> = disks.filter(|d| !done.contains(d)).collect();
        let new = if r.tier > 1 || new.is_empty() {
            "-".into()
        } else {
            new.join(" ")
        };
        let expect = row.map_or("-", |r| r.expect);
        let (tier, guest, result) = (r.tier, &r.guest, r.result.0);
        writeln!(
            out,
            "{tier}\t{guest}\t{expect}\t{result}\t{right}\t{wrong}\t{gaps}\t{new}"
        )
        .unwrap();
    }
    out
}

/// Guesses that a modelled backup says nothing about, since what they go by is
/// made up there: the code, the end of the kind of value, and what it is.
const MADE_UP: [(&str, &str, &str); 2] = [
    ("ext_features", "", "mke2fs.conf is a template"),
    ("xfs_features", "", "only real backups show these"),
];

/// How often each guess was right and wrong, and on which guests.
fn guesses(runs: &[Run]) -> String {
    #[derive(Default)]
    struct Line {
        right: BTreeSet<String>,
        wrong: BTreeSet<String>,
        /// How many weren't counted, by the reason.
        left: BTreeMap<&'static str, usize>,
    }
    let mut all: BTreeMap<(String, String, &str), Line> = BTreeMap::new();
    for r in runs {
        let found = r.judged.iter().flat_map(|j| &j.findings);
        let counted = |f: &&Finding| f.guess && matches!(f.class, Class::Right | Class::Wrong);
        for f in found.filter(counted) {
            let log = if r.how.is_empty() { "yes" } else { "no" };
            let kind = short(&f.kind);
            let line = all.entry((f.code.clone(), kind, log)).or_default();
            let up = |e: &&(&str, &str, &str)| f.code == e.0 && f.kind.ends_with(e.1);
            let made_up = MADE_UP.iter().find(up).filter(|_| r.tier == 1);
            if let Some(e) = made_up {
                *line.left.entry(e.2).or_default() += 1;
            } else if f.kind.contains("/content/") && !r.own {
                let why = "its installer didn't make the file system";
                *line.left.entry(why).or_default() += 1;
            } else if f.class == Class::Right {
                line.right
                    .insert(format!("{} {}", r.guest, f.of).trim().into());
            } else if f.class == Class::Wrong {
                let text = format!("{} ({}, not {})", r.guest, f.new, f.old);
                line.wrong.insert(text);
            }
        }
    }
    let mut out = String::from(
        "# How often each guess of `layout` was right, on the machines of results.tsv, and\n\
         # written like that file.  log: with Mondo's log or without.  A machine counts once\n\
         # for each kind of value, as wrong if one of its values was\n\
         code\tvalue\tlog\tright\twrong\tright on\twrong on\tnot counted\n",
    );
    for ((code, kind, log), l) in all {
        // One value of a kind can be right and another wrong on one machine.
        let guest = |t: &String| t.split(' ').next().unwrap().to_string();
        let wrong: BTreeSet<String> = l.wrong.iter().map(guest).collect();
        let right: Vec<String> = l.right.difference(&wrong).cloned().collect();
        let list = |v: Vec<String>, by: &str| {
            let text = v.join(by);
            if text.is_empty() { "-".into() } else { text }
        };
        let left = l.left.iter().map(|(why, n)| format!("{n}: {why}"));
        writeln!(
            out,
            "{code}\t{kind}\t{log}\t{}\t{}\t{}\t{}\t{}",
            right.len(),
            wrong.len(),
            list(right.clone(), " "),
            list(l.wrong.into_iter().collect(), "; "),
            list(left.collect(), "; "),
        )
        .unwrap();
    }
    out
}

/// Holds TEXT against the file NAME in tests/model, or writes it there.
fn same_as(name: &str, text: &str) {
    let path = here("tests/model").join(name);
    if std::env::var_os("BKO_MONDO_WRITE").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let new: Vec<&str> = text
        .lines()
        .filter(|l| !old.lines().any(|o| o == *l))
        .collect();
    let gone: Vec<&str> = old
        .lines()
        .filter(|l| !text.lines().any(|o| o == *l))
        .collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "tests/model/{name} isn't so any more (BKO_MONDO_WRITE=1 writes it anew): {new:#?}, not \
         {gone:#?}"
    );
}

/// What went wrong in RUNS: a value that differs in silence.
fn silent_ones(runs: &[Run]) -> Vec<String> {
    let of = |r: &Run| {
        let all = r.judged.as_ref().map(Judged::silent).unwrap_or_default();
        let line = |s: &String| format!("{} {}: {s}", r.guest, r.how);
        all.iter().map(line).collect::<Vec<_>>()
    };
    runs.iter().flat_map(of).collect()
}

/// The machines in RUNS that don't give what their row says.
fn not_as_expected(runs: &[Run]) -> Vec<String> {
    let mut wrong = Vec::new();
    for r in all_rows() {
        for x in runs.iter().filter(|x| x.guest == r.guest) {
            // Where logical partitions are, only the log tells.
            let logical = r.disks.split(' ').any(|w| w == "logical");
            let expect = if x.how == NO_LOG && logical && r.expect == "made" {
                "needs_log"
            } else {
                r.expect
            };
            if x.result.0 != expect {
                let (code, text) = &x.result;
                let (guest, how) = (r.guest, x.how);
                wrong.push(format!("{guest} {how}: {code}, not {expect}: {text}"));
            }
        }
    }
    wrong
}

/// The heart of tier 1.
#[test]
fn each_guest_gives_what_its_row_says_and_nothing_in_silence() {
    let runs = runs();
    assert_eq!(silent_ones(runs), [""; 0]);
    assert_eq!(not_as_expected(runs), [""; 0]);
    let made = runs
        .iter()
        .filter(|r| r.judged.is_some() && r.how.is_empty());
    let (made, all) = (made.count(), rows().count());
    assert!(made >= 13 && all >= 84, "{made} of {all}");
}

/// The matrix says of each guest whether Mondo can make a backup there; Mindi's
/// own source says when it stops.
#[test]
fn where_mindi_stops_the_matrix_does_not_say_native() {
    let mut wrong = Vec::new();
    for l in MATRIX.lines().filter(|l| !l.starts_with('#')).skip(1) {
        let f: Vec<&str> = l.split('\t').collect();
        if let Some(m) = models().get(f[3]) {
            if f[4] == "native" && !m.stops.is_empty() {
                wrong.push(format!("{}: {}", f[3], m.stops));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

/// Our Proxmox guests are on ZFS, for which any Debian is refused.  Its installer
/// offers LVM with thin volumes too.
#[test]
fn proxmox_is_known_by_itself_and_not_by_its_disks() {
    let read = |g: &str| json::parse(&dump_text(g).unwrap()).unwrap();
    let (proxmox, mut d) = (read("proxmox9"), read("elementary8"));
    set(&mut d, "/os", proxmox.get("os").unwrap().clone());
    let packages = proxmox.at(&["boot", "packages"]).unwrap();
    set(&mut d, "/boot/packages", packages.clone());
    let mut thin = d.clone();
    let lv = "/storage/lvm/volume_groups/0/logical_volumes/0/segments/0/type";
    set(&mut thin, lv, "thin");
    let all = [("lvm", d), ("thin", thin)];
    let all = all.map(|(name, d)| (name.to_string(), d.compact()));
    let all = run(&all.into_iter().collect(), &[]);
    for (name, m) in all {
        let mut b = m.backup;
        let refused = |b: &Backup| one_run(1, &name, "", b, &m.dump, false).result;
        let (code, text) = refused(&b);
        assert_eq!(code, "os_unsupported", "{text}");
        let start =
            "the system is Proxmox VE, though it calls itself Debian GNU/Linux 13 (trixie); ";
        assert!(text.starts_with(start), "{text}");
        // By nothing else.
        without(&mut b, "missing file usr/bin/pveversion");
        let code = refused(&b).0;
        assert_eq!(code, if name == "lvm" { "made" } else { "lvm_segment" });
    }
}

/// The two other Proxmox systems, on a Debian of ours: nobody here has one.  Their
/// server's client is on many a Debian.
#[test]
fn a_backup_server_and_a_mail_gateway_are_refused_but_no_client() {
    let mut all = BTreeMap::new();
    for package in ["proxmox-backup-server", "pmg-api", "proxmox-backup-client"] {
        let mut d = json::parse(&dump_text("debian13-4kn").unwrap()).unwrap();
        let packages = d.at_mut(&["boot", "packages"]).unwrap();
        packages.put(package, "4.1.0-1");
        all.insert(package.to_string(), d.compact());
    }
    for (package, m) in run(&all, &[]) {
        let of = |b: &Backup| one_run(1, &package, "", b, &m.dump, false).result;
        let (code, text) = of(&m.backup);
        let system = match &package[..] {
            "pmg-api" => "Proxmox Mail Gateway",
            "proxmox-backup-server" => "Proxmox Backup Server",
            _ => {
                assert_eq!(code, "made", "{text}");
                continue;
            }
        };
        assert_eq!(code, "os_unsupported", "{text}");
        let start = format!("the system is {system}, though it calls itself Debian");
        assert!(text.starts_with(&start), "{text}");
        // The tool or dpkg's word is enough, and nothing else tells it.
        let marks = super::names::MARKS.iter().filter(|m| m.1 == system);
        let marks: Vec<String> = marks.map(|m| format!("missing file {}", m.0)).collect();
        assert_eq!(marks.len(), 2);
        for one in &marks {
            let mut b = m.backup.clone();
            without(&mut b, one);
            assert_eq!(of(&b).0, "os_unsupported", "{one}");
        }
        let mut b = m.backup.clone();
        for m in &marks {
            without(&mut b, m);
        }
        assert_eq!(of(&b).0, "made");
    }
}

/// LMDE 7 has Linux Mint's ID and Debian 13 underneath, and `layout` takes both of
/// these.  On the disks of either it is refused, by its number alone, and no answer
/// makes it one of them.  Its os-release is the ISO's (docs/design/lmde.md).
#[test]
fn lmde_7_is_refused_and_not_taken_for_linux_mint_or_debian() {
    let mut all = BTreeMap::new();
    for guest in ["mint22-ext4", "debian13-4kn"] {
        let mut d = json::parse(&dump_text(guest).unwrap()).unwrap();
        all.insert(guest.to_string(), d.compact());
        for (key, is) in [
            ("id", "linuxmint"),
            ("version_id", "7"),
            ("version_codename", "gigi"),
            ("pretty_name", "LMDE 7 (gigi)"),
            ("debian_version", "13.0"),
        ] {
            set(&mut d, &format!("/os/{key}"), is);
        }
        all.insert(format!("{guest} as LMDE"), d.compact());
    }
    for (name, m) in run(&all, &[]) {
        let (code, text) = one_run(1, &name, "", &m.backup, &m.dump, false).result;
        if !name.ends_with("LMDE") {
            assert_eq!(code, "made", "{name}: {text}");
            continue;
        }
        let f = facts::read(&m.backup);
        let os = f.os_release.here().unwrap();
        assert_eq!((&*os["ID"], &*os["VERSION_ID"]), ("linuxmint", "7"));
        assert_eq!(code, "os_unsupported", "{name}: {text}");
        let start = "the system is LMDE 7 (gigi); bko-holt can restore it, but not from a Mondo \
                     backup yet.  Supported are ";
        assert!(text.starts_with(start), "{name}: {text}");
        for answer in ["os=linuxmint:22", "os=debian:13"] {
            let given = Answers::parse(&[answer]).unwrap();
            let why = make::make(&f, &given).unwrap_err().why;
            assert_eq!(why.code, "os_unsupported", "{name}, {answer}: {}", why.text);
        }
        let given = Answers::parse(&["os=linuxmint:7"]);
        assert!(given.is_err(), "{name}");
    }
}

/// On every machine that is taken: without os-release it isn't, the other files
/// give the right hint, and with the right answer the disks are the same ones.
#[test]
fn without_os_release_the_user_can_name_every_system() {
    let made = runs()
        .iter()
        .filter(|r| r.tier == 1 && r.judged.is_some() && r.how.is_empty());
    let made: BTreeSet<&str> = made.map(|r| r.guest.as_str()).collect();
    let mut out = Vec::new();
    for guest in &made {
        let m = &models()[*guest];
        let was = make::make(&facts::read(&m.backup), &Answers::default()).unwrap();
        let mut b = m.backup.clone();
        for name in ["etc/os-release", "usr/lib/os-release"] {
            without(&mut b, &format!("missing file {name}"));
        }
        let f = facts::read(&b);
        let make = |set: &str| make::make(&f, &Answers::parse(&[set]).unwrap());
        let (id, version) = (
            was.str_at(&["os", "id"]).unwrap(),
            was.str_at(&["os", "version_id"]).unwrap(),
        );
        let given = format!("{id}:{version}");

        let why = make::make(&f, &Answers::default()).unwrap_err().why;
        assert_eq!(why.code, "os_unknown", "{guest}: {}", why.text);
        let major = version.split('.').next().unwrap();
        let hint = [format!("os={id}:{major}"), format!("({id}:{major}")];
        let kali = id == "kali" && why.text.contains("os=kali");
        let hinted = hint.iter().any(|h| why.text.contains(h.as_str())) || kali;
        assert!(hinted, "{guest}: {}", why.text);

        // The other family has nothing in common with it.
        let red_hat = ["rocky", "almalinux", "centos", "fedora"].contains(&id);
        let other = if red_hat { "debian:13" } else { "rocky:10" };
        let no = make(&format!("os={other}")).unwrap_err().why;
        assert_eq!(no.code, make::USAGE, "{guest}: {}", no.text);

        let v = make(&format!("os={given}")).unwrap_or_else(|e| panic!("{guest}: {e:?}"));
        for part in ["storage", "boot", "firmware"] {
            assert_eq!(v.get(part), was.get(part), "{guest}: {part}");
        }
        let open = v.arr_at(&["mondo", "open"]).iter();
        let mut open = open.filter_map(|o| Some((o.get_str("code")?, o.get_str("level")?)));
        assert!(open.any(|o| o == ("os_answered", "start")), "{guest}");
        let judged = judge(&v, &m.dump, &[]);
        out.extend(judged.silent().iter().map(|s| format!("{guest}: {s}")));
    }
    assert!(made.len() >= 13);
    assert_eq!(out, [""; 0]);
}

/// A line of fstab for a USB disk that wasn't there: with files where it would
/// be mounted, and without.
#[test]
fn a_line_for_a_disk_that_was_not_there_stops_no_restore() {
    let mut d = json::parse(&dump_text("debian13-4kn").unwrap()).unwrap();
    let fstab = d.at_mut(&["storage", "fstab"]).unwrap();
    let mut l = fstab.as_array_mut().unwrap()[0].clone();
    // With a UUID that no disk has Mindi stops: "you lack the tool to support it".
    set(&mut l, "/spec", "/dev/sdb1");
    set(&mut l, "/file", "/mnt/usb");
    set(&mut l, "/options", "noauto,user");
    set(&mut l, "/resolves_to", Value::Null);
    fstab.as_array_mut().unwrap().push(l);
    let all = [("usb".to_string(), d.compact())];
    let (_, usb) = run(&all.into(), &[]).pop_first().unwrap();
    assert_eq!(usb.stops, "");
    let of = |b: &Backup| make::make(&facts::read(b), &Answers::default());
    let levels = |v: &Value| {
        let all = v.arr_at(&["mondo", "open"]).iter();
        let of = all.filter(|o| o.get_str("code") == Some("mount_missing"));
        of.map(|o| o.get_str("level").unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let layout = of(&usb.backup).unwrap();
    assert_eq!(levels(&layout), [""; 0]);
    let mut b = usb.backup.clone();
    b.names.below.insert("mnt/usb".into(), 40);
    let layout = of(&b).unwrap();
    assert_eq!(levels(&layout), ["loss"]);
    // The page has it broken into lines.
    let page = page(&layout);
    let page: Vec<&str> = page.split_whitespace().collect();
    let why = "there. Mondo left /dev/sdb1 out: noauto option in fstab";
    assert!(page.join(" ").contains(why), "{page:?}");
    assert_eq!(judge(&layout, &usb.dump, &[]).silent(), [""; 0]);
    // Whose the files are only the log's list of mounts can say.
    without(&mut b, "missing log mounts");
    let why = of(&b).unwrap_err().why;
    assert_eq!(why.code, "reference", "{}", why.text);
}

/// They are written on demand: see `results`.
#[test]
fn the_tables_in_tests_model_are_so() {
    same_as("results.tsv", &results(runs()));
    same_as("guesses.tsv", &guesses(runs()));
}

/// What the reasons for a gap may not hide: a volume, a segment or a loader that
/// is another one or isn't there, the disk's boot program, and what is active.
#[test]
fn a_gap_hides_no_volume_no_loader_and_no_boot_program() {
    type Fault<'a> = (&'a str, &'a str, Box<dyn Fn(&mut Value) + 'a>);
    let list = |v: &mut Value, path: &str| {
        let steps: Vec<&str> = path.split('/').skip(1).collect();
        let list = v.at_mut(&steps).and_then(Value::as_array_mut);
        list.unwrap_or_else(|| panic!("no {path}")).pop().unwrap();
    };
    let volumes = "/storage/lvm/volume_groups/0/logical_volumes";
    let segments = format!("{volumes}/0/segments");
    let grub = "/storage/disks/0/boot_code";
    let active = "/storage/disks/0/partitions/0/bootable";
    let loader = |v: &Value, key: &str| {
        let files = v.arr_at(&["boot", "esps", "0", "contents", "files"]);
        let is = |f: &Value| {
            f.get_str("path")
                .is_some_and(|p| p.ends_with("/shimx64.efi"))
        };
        let i = files.iter().position(is).expect("no shim");
        format!("/boot/esps/0/contents/files/{i}/{key}")
    };
    let faults: Vec<Fault<'_>> = vec![
        ("rocky10-lvm", volumes, Box::new(|v| list(v, volumes))),
        ("rocky10-lvm", "/segments", Box::new(|v| list(v, &segments))),
        ("debian12", grub, Box::new(|v| set(v, grub, Value::Null))),
        ("debian12", active, Box::new(|v| set(v, active, false))),
        ("rocky10-lvm", active, Box::new(|v| set(v, active, true))),
        (
            "debian13-4kn",
            "/size",
            Box::new(|v| set(v, &loader(v, "size"), 1)),
        ),
        (
            "debian13-4kn",
            "/same_as",
            Box::new(|v| set(v, &loader(v, "same_as"), "EFI/other")),
        ),
    ];
    for (guest, what, fault) in faults {
        for how in ["", NO_LOG] {
            let m = &models()[guest];
            let mut b = m.backup.clone();
            if !how.is_empty() {
                without(&mut b, "missing log");
            }
            let mut v = make::make(&facts::read(&b), &Answers::default()).unwrap();
            // Silent, or an open point's own guess that isn't right.
            let bad = |v: &Value| {
                let j = judge(v, &m.dump, &[]);
                j.of(Class::Silent).count() + j.of(Class::Wrong).count()
            };
            let before = bad(&v);
            fault(&mut v);
            assert!(bad(&v) > before, "{guest} {how}: {what}");
        }
    }
}

/// What a dump says since December 2026, on the real machine whose dump has it: whose list
/// of packages it is must be right, and no layout may say that nothing was hidden.
#[test]
fn what_newer_dumps_say_is_right_or_not_claimed() {
    let dir = here("tests/fixtures/layout/devuan6");
    let text = std::fs::read_to_string(dir.join("dump.json")).unwrap();
    let dump = json::parse(&text).unwrap();
    let layout = make::make(&facts::read(&fixture::read(&dir)), &Answers::default()).unwrap();
    let (db, hidden) = ("/boot/package_db", "/storage/covered_by_recorded");
    let own = value(&dump, db);
    assert!(own.is_some() && own == value(&layout, db));
    assert_eq!(value(&dump, hidden), Some(&Value::Bool(true)));
    let silent = |ours: &Value, dump: &Value| judge(ours, dump, &[]).silent();
    assert_eq!(silent(&layout, &dump), [""; 0]);

    let mut other = layout.clone();
    set(&mut other, db, "rpm");
    assert_eq!(silent(&other, &dump).len(), 1);
    for theirs in [Value::Null, "rpm".into()] {
        let mut other = dump.clone();
        set(&mut other, db, theirs);
        assert_eq!(silent(&layout, &other).len(), 1);
    }
    // One that was hidden is no gap: the layout would mount it in sight.
    let mut other = dump.clone();
    let mount = other.at_mut(&["storage", "mounts", "0"]).unwrap();
    mount.put("covered_by", "/srv");
    assert_eq!(silent(&layout, &other).len(), 1);

    let mut some = 0;
    for guest in rows().map(|r| r.guest) {
        let facts = facts::read(&models()[guest].backup);
        let Ok(v) = make::make(&facts, &Answers::default()) else {
            continue;
        };
        assert_eq!(value(&v, hidden), None, "{guest}");
        assert!(value(&v, db).is_some(), "{guest}");
        some += 1;
    }
    assert!(some > 10);
}

/// LVM's hint may have another device's name, and nothing else: no text that is no
/// device, no lack of it, and no other field beside it.
#[test]
fn only_a_devices_name_passes_for_another_as_a_hint() {
    let pv = "/storage/lvm/volume_groups/0/physical_volumes/0";
    let m = &models()["rocky10-lvm"];
    let layout = make::make(&facts::read(&m.backup), &Answers::default()).unwrap();
    // The fault is in the layout or in the dump.
    let silent = |key: &str, new: Value, ours: bool| {
        let (mut v, mut dump) = (layout.clone(), m.dump.clone());
        let of = if ours { &mut v } else { &mut dump };
        let was = of.at(&format!("{pv}/{key}")[1..].split('/').collect::<Vec<_>>());
        assert!(was.is_some_and(|w| *w != new), "{key}");
        set(of, &format!("{pv}/{key}"), new);
        judge(&v, &dump, &[]).silent()
    };
    assert_eq!(judge(&layout, &m.dump, &[]).silent(), [""; 0]);
    for ours in [true, false] {
        for name in ["/dev/loop0p2", "/dev/mapper/cryptdata"] {
            assert_eq!(silent("device_hint", name.into(), ours), [""; 0]);
        }
        let others: [Value; 5] = [
            "".into(),
            "/dev/".into(),
            "vda3".into(),
            "/dev/vda3 /dev/vdb".into(),
            Value::Null,
        ];
        for bad in others {
            let found = silent("device_hint", bad.clone(), ours);
            assert_eq!(found.len(), 1, "{} {ours}: {found:?}", bad.compact());
        }
        let id = silent("id", "/dev/loop0p2".into(), ours);
        assert!(!id.is_empty(), "{ours}");
    }
}

/// A block size that `df` doesn't disprove is a guess.  Where it is wrong, what
/// goes by it is the page's to say, and only what really does passes for that.
#[test]
fn what_goes_by_a_wrong_block_size_is_told_with_it() {
    let dir = here("tests/fixtures/layout/debian13-old");
    let mut f = facts::read(&fixture::read(&dir));
    let dump = json::parse(&std::fs::read_to_string(dir.join("dump.json")).unwrap()).unwrap();
    let right = make::make(&f, &Answers::default()).unwrap();
    assert_eq!(judge(&right, &dump, &[]).silent(), [""; 0]);
    // As it is once in 64 times with blocks of 1024.
    let rows = here_mut(&mut f.df);
    let boot = rows.iter_mut().find(|r| r.target == "/boot").unwrap();
    (boot.total, boot.used, boot.available) = (988_716, 110_368, 823_052);
    let v = make::make(&f, &Answers::default()).unwrap();
    let content = "/storage/disks/0/partitions/0/content";
    let of = |v: &Value, key: &str| {
        let path = format!("{content}/{key}");
        value(v, &path).and_then(Value::as_u64)
    };
    assert_eq!(of(&v, "block_size"), Some(4096));
    let judged = judge(&v, &dump, &[]);
    assert_eq!(judged.silent(), [""; 0]);
    let wrong: BTreeSet<&str> = judged
        .of(Class::Wrong)
        .filter(|f| f.of.contains("vda1"))
        .filter_map(|f| f.kind.rsplit('/').next())
        .collect();
    let all = [
        "block_size",
        "blocks",
        "features",
        "free_blocks",
        "reserved_blocks",
    ];
    assert_eq!(wrong, all.into());
    // Another count than the same bytes in larger blocks is a fault.
    for (key, by) in [
        ("blocks", 1),
        ("free_blocks", 40_000),
        ("reserved_blocks", 5000),
    ] {
        let mut v = v.clone();
        let n = of(&v, key).unwrap() - by;
        set(&mut v, &format!("{content}/{key}"), n);
        let silent = judge(&v, &dump, &[]).silent();
        assert!(silent.len() == 1 && silent[0].contains(key), "{silent:?}");
    }
    // So is each where the page doesn't say what goes by the block size.
    let mut v = v;
    let open = v.arr_at(&["mondo", "open"]).iter();
    let mut open = open.map(|o| o.get_str("code"));
    let i = open.position(|c| c == Some("ext_features")).unwrap();
    set(&mut v, &format!("/mondo/open/{i}/risk"), "it may not start");
    assert_eq!(judge(&v, &dump, &[]).silent().len(), 4);
    // With the right block size nothing else passes for mke2fs's own.
    let mut dump = dump;
    let disks = dump.arr_at(&["storage", "disks"]).iter();
    let k = disks
        .map(|d| d.get_str("name"))
        .position(|n| n == Some("vda"));
    let at = format!("/storage/disks/{}/partitions/0/content", k.unwrap());
    set(&mut dump, &format!("{at}/blocks_per_group"), 32768u64);
    assert_eq!(judge(&right, &dump, &[]).silent().len(), 1);
}

/// Every reason to let a difference pass is needed by some machine, a modelled
/// or a real one: else it only hides the next fault.
#[test]
fn every_reason_for_a_gap_is_needed() {
    let (wrong, mut gaps, mut never) = silent::undamaged();
    assert_eq!(wrong, [""; 0]);
    for j in runs().iter().filter_map(|r| r.judged.as_ref()) {
        gaps.extend(j.gaps.iter().copied());
        never.extend(j.never.iter().copied());
    }
    let unused: Vec<_> = super::judge::GAPS
        .iter()
        .filter(|g| !gaps.contains(*g))
        .collect();
    assert!(unused.is_empty(), "{unused:?}");
    let listed: Vec<&str> = never_had().collect();
    let once: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(once.len(), listed.len());
    let unused: Vec<_> = once.difference(&never).collect();
    assert!(unused.is_empty(), "{unused:?}");
    assert!(NEVER.iter().all(|e| !e.0.is_empty()));
}

/// Where a file may be missing on a sound machine, or Mindi lacked one of its
/// tools, the disks come out the same.
#[test]
fn less_in_the_records_is_told_or_changes_nothing() {
    let made: BTreeSet<&str> = {
        let of = runs().iter();
        let of = of.filter(|r| r.tier == 1 && r.judged.is_some());
        of.map(|r| r.guest.as_str()).collect()
    };
    let mut out = Vec::new();
    for guest in &made {
        let m = &models()[*guest];
        let mut c = m.backup.clone();
        without(&mut c, "missing file etc/crypttab");
        out.push(one_run(1, guest, "without crypttab", &c, &m.dump, false));
    }
    let lvm = |g: &&str| {
        models()[*g]
            .backup
            .records
            .contains_key("tmp/i-want-my-lvm")
    };
    let volumes = made.into_iter().filter(lvm);
    let volumes: BTreeMap<String, String> = volumes
        .map(|g| (g.to_string(), dump_text(g).unwrap()))
        .collect();
    assert!(volumes.len() >= 2, "{:?}", volumes.keys());
    for (guest, m) in run(&volumes, &["--no-link-tool"]) {
        let how = "without mr-read-all-link";
        out.push(one_run(1, &guest, how, &m.backup, &m.dump, false));
    }
    let bad = out.iter().filter(|r| r.result.0 != "made");
    let bad: Vec<_> = bad.map(|r| (&r.guest, r.how, &r.result)).collect();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(silent_ones(&out), [""; 0]);
}

/// The same comparison for real backups that aren't fixtures.
/// `calibrate.py --keep DIR` makes such a directory.
#[test]
#[ignore = "needs real backups: BKO_MONDO_JUDGE=DIR, with --nocapture"]
fn judge_these() {
    let dir = std::env::var_os("BKO_MONDO_JUDGE");
    let dir = dir.expect("BKO_MONDO_JUDGE=DIR: a directory with one for each machine");
    let runs = real(Path::new(&dir));
    assert!(!runs.is_empty(), "nothing there has a dump.json");
    println!("{}\n{}", results(&runs), guesses(&runs));
    let refused = runs.iter().filter(|r| r.judged.is_none());
    refused.for_each(|r| println!("{}: {}", r.guest, r.result.1));
    for r in runs.iter().filter(|r| r.judged.is_some()) {
        println!("\n==== {} {}\n{}", r.guest, r.how, r.result.1);
    }
    assert_eq!(silent_ones(&runs), [""; 0]);
    assert_eq!(not_as_expected(&runs), [""; 0]);
}

/// calibrate.py finds what differs, and no reason in it hides a UUID, a kernel
/// or a size: it tries each one there is on these machines.
#[test]
fn the_calibration_sees_every_change() {
    let mut python = Command::new("python3");
    python.arg("-I").arg(here("tests/model/calibrate.py"));
    python.arg("--self-test");
    let guests = [
        "debian12",
        "ubuntu24-uefi",
        "ubuntu24-luks",
        "rocky10-lvm",
        "rocky10-raid5",
        "fedora44",
        "fedora44-raid",
        "elementary8-luks",
        "anduinos2",
    ];
    python.args(guests.map(|g| here("../holt/tests/corpus").join(g).join("src.json")));
    let out = python.output().expect("this test needs python3");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("every kind of fault was tried"), "{text}");
    // Without a dump nothing was tried.
    let mut python = Command::new("python3");
    python.arg("-I").arg(here("tests/model/calibrate.py"));
    let out = python.arg("--self-test").output().unwrap();
    assert!(!out.status.success());
}

/// cut.py unpacks what afio packed in each of the ways Mondo has, and says so where
/// lzop is missing.
#[test]
fn a_fixture_is_cut_from_any_kind_of_set() {
    let mut python = Command::new("python3");
    python.arg("-I").arg(here("tests/fixtures/layout/cut.py"));
    let out = python.arg("--self-test").output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
}

/// Every real backup among the fixtures that came with a dump has the text that
/// make.py writes, but for what calibrate.py allows with a reason, and is in its
/// list.  That has no others.
#[test]
fn the_real_records_are_as_the_model_writes_them() {
    let all = std::fs::read_dir(here("tests/fixtures/layout")).unwrap();
    let all = all.map(|e| e.unwrap().path());
    let all: BTreeSet<PathBuf> = all.filter(|d| d.join("dump.json").exists()).collect();
    let mut python = Command::new("python3");
    python.arg("-I").arg(here("tests/model/calibrate.py"));
    let out = python.args(&all).output();
    let out = out.expect("this test needs python3");
    let (text, error) = (&out.stdout, &out.stderr);
    let [text, error] = [text, error].map(|t| String::from_utf8_lossy(t));
    // What isn't compared, or only in part, is said, and why.
    for said in [
        "/mke2fs.conf\tnot compared: a dump doesn't have it",
        "/grub.cfg\tsame but for: only its modules, UUIDs",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
    let fine = |l: &str| l.contains("\tsame") || l.contains("\tnot compared: ");
    let differ: Vec<&str> = text.lines().filter(|l| !fine(l)).collect();
    assert!(out.status.success(), "{differ:#?} {error}");
    let names = all.iter().map(|d| d.file_name().unwrap().to_str().unwrap());
    let names: BTreeSet<&str> = names.collect();
    assert!(names.len() >= 11);
    let listed: BTreeSet<&str> = calibrated_guests().collect();
    assert_eq!(names, listed);
}

/// A dump has the size of the small grub.cfg on the ESP, but not its text.  What
/// make.py writes there has that size on every machine that is taken: so it is
/// known where GRUB's own directory is without a real backup of each.
#[test]
fn the_small_grub_cfg_on_the_esp_has_the_size_that_the_dump_says() {
    let (mut wrong, mut right) = (Vec::new(), BTreeSet::new());
    for (guest, m) in taken() {
        for esp in m.dump.arr_at(&["boot", "esps"]) {
            let at = esp.get_str("mounted_at").unwrap_or_default();
            for f in esp.arr_at(&["contents", "files"]) {
                let path = f.get_str("path").unwrap();
                let small = path.ends_with("/grub.cfg") && path.split('/').count() == 3;
                if !small {
                    continue;
                }
                let name = format!("{}/{path}", at.trim_start_matches('/'));
                let ours = match m.backup.files.get(&name) {
                    Some(Small::Bytes(text)) => Some(text.len() as u64),
                    _ => None,
                };
                if ours == f.get_u64("size") {
                    right.insert(guest);
                } else {
                    wrong.push(format!("{guest}: {name}: {ours:?}"));
                }
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
    let all = [
        "elementary8",
        "ubuntu24-uefi",
        "debian13-4kn",
        "fedora44-uefi",
    ];
    assert!(all.iter().all(|g| right.contains(g)), "{right:?}");
}

/// `autotests = false`, for this file's sake, would leave out a new test program
/// without a word.
#[test]
fn every_test_program_is_in_cargo_toml() {
    let named = include_str!("../Cargo.toml");
    let files = std::fs::read_dir(here("tests")).unwrap();
    let files = files.map(|f| f.unwrap().file_name().into_string().unwrap());
    // cargo takes `NAME.rs` and `NAME/main.rs`.
    let program = |f: String| {
        let whole = here("tests").join(&f).join("main.rs").exists();
        whole
            .then(|| f.clone())
            .or(f.strip_suffix(".rs").map(String::from))
    };
    let programs = files.filter_map(program).filter(|f| f != "model");
    let programs: Vec<String> = programs.collect();
    assert!(programs.len() >= 2);
    for name in programs {
        let entry = format!("[[test]]\nname = \"{name}\"\n");
        assert!(named.contains(&entry), "{name} isn't in Cargo.toml");
    }
}

/// The guests of the matrix that `layout` takes.
pub(super) fn taken() -> impl Iterator<Item = (&'static str, &'static Model)> {
    let made = rows().filter(|r| r.expect == "made");
    made.map(|r| (r.guest, &models()[r.guest]))
}

/// The codes that the disks in D themselves allow a refusal to have.
fn true_of(d: &Value) -> BTreeSet<&'static str> {
    let mut all = BTreeSet::new();
    let mut add = |code, is: bool| {
        if is {
            all.insert(code);
        }
    };
    let storage = |k: &str| d.arr_at(&["storage", k]);
    let parts = storage("disks").iter();
    let parts = parts.flat_map(|x| x.arr_at(&["partitions"]));
    let more = storage("dm_devices").iter().chain(storage("md_arrays"));
    let more = more.chain(storage("disks"));
    for x in parts.chain(more) {
        let content = x.str_at(&["content", "type"]);
        add("luks", content == Some("crypto_LUKS"));
        add("zfs", content == Some("zfs_member"));
        // Encrypted, or with checksums: a mapped device, but no volume.
        let target = x.str_at(&["dm", "target"]);
        add("luks", matches!(target, Some("crypt" | "verity")));
    }
    add("md", !storage("md_arrays").is_empty());
    for m in storage("mounts") {
        add("zfs", m.get_str("fstype") == Some("zfs"));
    }
    all
}

/// Of every Linux system that bko-holt has a dump of, supported here or not:
/// a plain one isn't called encrypted, nor an encrypted one plain.
#[test]
fn no_dump_is_taken_for_what_it_is_not() {
    let (mut wrong, mut plain, mut others) = (Vec::new(), 0, 0);
    for (guest, m) in models() {
        let may = true_of(&m.dump);
        let got = signs::check(&facts::read(&m.backup)).map_err(|e| (e.code, e.text));
        let right = match &got {
            Ok(()) => may.is_empty(),
            Err((code, _)) => may.contains(code),
        };
        if !right {
            wrong.push(format!("{guest}: {got:?}, not of {may:?}"));
        }
        if may.is_empty() {
            plain += 1;
        } else {
            others += 1;
        }
    }
    assert_eq!(wrong, [""; 0]);
    assert!(plain >= 30 && others >= 30, "{plain} {others}");
}

/// Systems that aren't taken have a btrfs with more in it: snapper's snapshots, a
/// default subvolume that is one, GRUB's own block.  As one that is taken, nothing of
/// that goes in silence.
#[test]
fn the_btrfs_of_other_systems_has_no_silent_difference() {
    let models = models();
    for (guest, id, version, count, block) in [
        ("anduinos2", "ubuntu", "26.04", 6, true),
        ("leap16", "fedora", "44", 10, true),
        ("tumbleweed", "fedora", "44", 8, false),
    ] {
        let m = &models.iter().find(|(g, _)| *g == guest).unwrap().1;
        let mut f = facts::read(&m.backup);
        f.os_release = super::testing::shell(&[("ID", id), ("VERSION_ID", version)]);
        let v = make::make(&f, &Answers::default());
        let v = v.unwrap_or_else(|s| panic!("{guest}: {s:?}"));
        let of = |s: &String| {
            ["btrfs", "/content/", "/mounts/"]
                .iter()
                .any(|k| s.contains(k))
        };
        let silent = judge(&v, &m.dump, &[]).silent();
        let silent: Vec<String> = silent.into_iter().filter(of).collect();
        assert_eq!(silent, [""; 0], "{guest}");
        let trees = v.arr_at(&["storage", "btrfs"]);
        assert_eq!(trees[0].arr_at(&["subvolumes"]).len(), count, "{guest}");
        let open = v.arr_at(&["mondo", "open"]).iter();
        let mut open = open.filter_map(|o| o.get_str("code"));
        assert_eq!(open.any(|c| c == "grub_env"), block, "{guest}");
    }
}
