//! What a run keeps of the dump, in system.json (docs/design/bko-backup.md,
//! "system.json"): the run sequence over a test `Host`, with a script in
//! rustic-bko's place that answers what a run asks before the backup, then
//! puts the system.json it is given aside and fails.  No tool needed, and no
//! root.  (`tests/run_whole.rs` makes whole runs, with the real ones.)

use bko_backup::exit::{Exit, Stop};
use bko_backup::installid::InstallId;
use bko_backup::run::report::Report;
use bko_backup::run::{self, Host, Options, Paths, Start};
use bko_backup::snap::listing::Listing;
use bko_backup::status::{RunResult, last_runs};
use bko_backup::store::{LOGS_KEPT, Logs, Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::fmt::Write as _;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const REPO: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";
/// Every LUKS2 header the dump keeps.
const HEADER: &[u8] = b"LUKS\xba\xbe\x00\x02 a header";
const HEADERS: &[&str] = &["storage", "luks_headers"];

struct Test {
    paths: Paths,
    drive: PathBuf,
    layout: Value,
    tree: PathBuf,
    /// The run's result.json can't be written, nor its oldest log deleted.
    logs_stuck: bool,
}

/// What rustic-bko answers of the repository's snapshots.
struct Repository {
    /// `snapshots --json`.
    snapshots: String,
    /// The shell's cases of `dump ID:PATH`.
    dumps: String,
}

impl Host for Test {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, _how: Start, _say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static std::sync::atomic::AtomicBool> {
        None
    }

    fn now(&self) -> i64 {
        1_797_984_000
    }

    fn mount_target(
        &mut self,
        _uuid: &str,
        _dry: bool,
        _say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        Ok(Some(self.drive.clone()))
    }

    fn pin(&mut self, m: &Machine) -> Result<PathBuf, String> {
        Ok(m.path().join("repo"))
    }

    fn busy(&mut self) -> Vec<String> {
        Vec::new()
    }

    fn hold_awake(&mut self, _say: &mut dyn FnMut(&str)) {}

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        if let Some(dir) = &req.luks.dir {
            for file in files(&self.layout) {
                std::fs::write(Path::new(dir).join(file), HEADER).unwrap();
            }
        }
        Ok(self.layout.compact())
    }

    fn special(&self) -> bko_backup::special::Live {
        bko_backup::special::Live::default()
    }

    /// Only the starts of `vda32` and `md126p2` are all zeros.
    fn blank(&mut self, dev: &str) -> bool {
        dev.ends_with("vda32") || dev.ends_with("md126p2")
    }

    fn others(&mut self, _layout: &Value, _setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        Ok(Vec::new())
    }

    fn root_meta(&self) -> Result<Value, String> {
        bko_backup::rootmeta::root_meta(&self.tree)
    }

    fn build_tree(&mut self, _plan: &Plan, _say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
        Ok(self.tree.clone())
    }

    fn release_tree(&mut self) -> Vec<String> {
        if self.logs_stuck {
            let log = std::fs::read_dir(&self.paths.logs).unwrap();
            let run = log.map(|e| e.unwrap().path()).max().unwrap();
            // (Where result.json is written before it gets its name.)
            std::fs::create_dir_all(run.join("result.json.new/x")).unwrap();
        }
        Vec::new()
    }

    fn listing(&mut self, _from: &str) -> Result<Listing, String> {
        Ok(Listing::default())
    }
}

fn private(p: &Path, bytes: &[u8], mode: u32) {
    std::fs::write(p, bytes).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn json(t: &str) -> Value {
    bko_holt::json::parse(t).unwrap()
}

const DISKS: &[&str] = &["storage", "disks"];
const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];
const MD: &[&str] = &["storage", "md_arrays"];

/// ITEM put at the end of L's list AT.
fn add(l: &mut Value, at: &[&str], item: &str) {
    let list = l.at_mut(at).and_then(Value::as_array_mut).unwrap();
    list.push(json(item));
}

/// Partition DEV, whose PARTUUID ends in N, with HOLDERS and CONTENT, mounted
/// at MOUNTED.
fn part(dev: &str, n: u32, holders: &str, content: &str, mounted: &str) -> String {
    format!(
        r#"{{"name": "{dev}", "path": "/dev/{dev}", "number": {n}, "links": [], "holders": [{holders}],
            "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "bc000000-0000-4000-8000-0000000000{n}",
            "start_lba": 64, "size_sectors": 8, "size_bytes": 32768, "attributes": [],
            "content": {content}, "mounted_at": [{mounted}]}}"#
    )
}

/// What holds TY, by UUID.
fn holds(ty: &str, usage: &str, uuid: &str) -> String {
    format!(r#"{{"type": "{ty}", "usage": "{usage}", "uuid": "{uuid}"}}"#)
}

/// A LUKS2 volume a passphrase opens.
fn luks2(uuid: &str) -> String {
    format!(
        r#"{{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{uuid}", "version": "2",
            "keyslots": [{{"id": "0"}}], "tokens": []}}"#
    )
}

/// Debian's dump with partitions 31 (Windows, mounted by a file manager), 32
/// (nothing bko-holt recognises, and only zeros) and 33 (an ext4 at /home).
fn dump() -> Value {
    let mut l = json(
        &std::fs::read_to_string(format!(
            "{}/../holt/tests/corpus/debian13-4kn/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    );
    for (n, content, at) in [
        (31, holds("ntfs", "filesystem", "W-1"), "/run/media/m/W"),
        (32, "null".into(), ""),
        (33, holds("ext4", "filesystem", "H-1"), "/home"),
    ] {
        let mounted = if at.is_empty() {
            String::new()
        } else {
            format!("{at:?}")
        };
        let dev = format!("vda{n}");
        add(&mut l, PARTS, &part(&dev, n, "", &content, &mounted));
        if at.is_empty() {
            continue;
        }
        add(
            &mut l,
            &["storage", "mounts"],
            &format!(
                r#"{{"target": "{at}", "source": "/dev/{dev}", "fstype": "auto", "device": "{dev}", "root": "/", "options": "rw"}}"#
            ),
        );
        add(
            &mut l,
            &["storage", "backup_sources"],
            &format!(
                r#"{{"path": "{at}", "from": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "auto", "subvol": null}}"#
            ),
        );
    }
    l
}

/// The header the dump keeps of DEV's LUKS2 volume in FILE, which is BYTES.
fn header(dev: &str, file: &str, bytes: &[u8]) -> String {
    format!(
        r#"{{"device": "{dev}", "file": "{file}", "bytes": {}, "sha256": "{}"}}"#,
        bytes.len(),
        bko_holt::bytes::sha256_hex(bytes)
    )
}

/// The files of LAYOUT's LUKS2 headers.
fn files(layout: &Value) -> Vec<String> {
    let list = layout.arr_at(HEADERS).iter();
    list.map(|h| h.get_str("file").unwrap().to_string())
        .collect()
}

/// What a run gave rustic-bko to back up, on a machine whose dump is LAYOUT,
/// where setup left out `LEFT_OUT`: system.json's `layout` and the files of the
/// LUKS2 headers; and what the run said.
fn kept(layout: Value, left_out: &str) -> (Value, Vec<String>, Vec<String>) {
    let none = Repository {
        snapshots: "[]".into(),
        dumps: String::new(),
    };
    let (doc, headers, said, _) = ran(layout, left_out, &none, false);
    (doc.at(&["layout"]).unwrap().clone(), headers, said)
}

/// `kept`, with the snapshots REPO answers and `Test::logs_stuck`: the whole
/// system.json, and what `status` says of the runs after it.
fn ran(
    layout: Value,
    left_out: &str,
    repo: &Repository,
    logs_stuck: bool,
) -> (Value, Vec<String>, Vec<String>, Vec<RunResult>) {
    let tmp = TempDir::new("bkob-kept");
    let tp = tmp.path();
    let paths = Paths {
        state: tp.join("state"),
        logs: tp.join("logs"),
        bundle: tp.join("bundle"),
        cache: tp.join("cache/rustic"),
        work: tp.join("run/work"),
        pin: tp.join("run/machine"),
        hooks_pending: tp.join("run/backotter/hooks-pending"),
    };
    let drive = tp.join("drive");
    let tree = tp.join("tree");
    for d in [&paths.bundle, &drive, &tree, &paths.state, &paths.work] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (aside, args) = (tp.join("system.json"), tp.join("args"));
    let rustic = format!(
        r#"#!/bin/sh
for a; do
	case $a in
	--version) echo 'rustic 0.11.4+backotter.8'; exit ;;
	--help) echo '--add-file'; exit ;;
	config) echo '{{"version": 2, "id": "{REPO}"}}'; exit ;;
	snapshots) echo '{}'; exit ;;
	{}
	backup) backup=1 ;;
	esac
done
[ "$backup" ] && /bin/cp '{}/system.json' '{}' && printf '%s\n' "$@" >'{}'
exit 1
"#,
        repo.snapshots,
        repo.dumps,
        paths.work.display(),
        aside.display(),
        args.display()
    );
    let mut sums = String::new();
    for (name, bytes) in [
        (run::bundle::RUSTIC, rustic.as_str()),
        (run::bundle::HOLT, "none"),
    ] {
        private(&paths.bundle.join(name), bytes.as_bytes(), 0o700);
        let sum = bko_holt::bytes::sha256_hex(bytes.as_bytes());
        let _ = writeln!(sums, "{sum}  linux-amd64/{name}");
    }
    private(
        &paths.bundle.join(run::bundle::SUMS),
        sums.as_bytes(),
        0o600,
    );
    let config = format!(
        r#"{{"format": "bko-backup-config", "schema": 1, "target": {{"kind": "local", "uuid": "{UUID}"}},
            "repository_id": "{REPO}", "disks": ["QM00001"], "asked_all": true, "left_out": [{left_out}]}}"#
    );
    private(
        &paths.state.join("password"),
        b"correct horse battery",
        0o600,
    );
    private(
        &paths.state.join("install-id"),
        format!("{ID}\n").as_bytes(),
        0o600,
    );
    private(&paths.state.join("config.json"), config.as_bytes(), 0o600);
    let store = Store::open(&drive, "2026-12-23T00:00:00Z").unwrap();
    let machine = store.machine(&InstallId::parse(ID).unwrap()).unwrap();
    std::fs::create_dir(machine.path().join("repo")).unwrap();

    let mut t = Test {
        paths,
        drive,
        layout,
        tree,
        logs_stuck,
    };
    let oldest = t.paths.logs.join("20200101-000000");
    if logs_stuck {
        std::fs::create_dir(&t.paths.logs).unwrap();
        let logs = Logs::open(&t.paths.logs).unwrap();
        for n in 0..LOGS_KEPT {
            logs.new_run(&format!("20200101-0000{n:02}")).unwrap();
        }
        std::fs::set_permissions(&oldest, std::fs::Permissions::from_mode(0o500)).unwrap();
    }
    let mut rep = Report::default();
    let o = Options {
        dry_run: false,
        no_stick: true,
    };
    let stop = run::run(&mut t, &o, &mut rep).unwrap_err();
    assert_eq!(
        (stop.exit, stop.code),
        (Exit::Failed, "backup_failed"),
        "{}",
        stop.text
    );
    let doc = json(&std::fs::read_to_string(aside).unwrap());
    let args = std::fs::read_to_string(args).unwrap();
    let at = format!("--add-file={}/", run::HEADERS_AT);
    let headers = args.lines().filter_map(|a| a.strip_prefix(&at));
    let headers = headers.filter_map(|a| Some(a.split_once('=')?.0.to_string()));
    let (runs, _) = last_runs(&t.paths.logs, &|| None);
    if logs_stuck {
        std::fs::set_permissions(&oldest, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    (doc, headers.collect(), rep.said, runs.unwrap())
}

/// A result that can't be written is said with the reason, and an old log
/// that can't be deleted; the run ends as it did, and status doesn't call it
/// stopped for certain.
#[test]
fn a_result_that_cant_be_written_is_said() {
    let none = Repository {
        snapshots: "[]".into(),
        dumps: String::new(),
    };
    let data = r#"{"uuid": "W-1"}"#;
    let (_, _, said, runs) = ran(dump(), data, &none, true);
    let one = |what: &str| {
        let n = said.iter().filter(|l| l.contains(what)).count();
        assert_eq!(n, 1, "{what}: {said:?}");
    };
    one("this run's result couldn't be written (can't write ");
    // (root deletes it all the same.)
    let mine = TempDir::new("bkob-uid");
    if std::fs::metadata(mine.path()).unwrap().uid() != 0 {
        one("old logs weren't deleted: can't remove ");
    }
    assert_eq!((runs[0].exit, runs[0].code.as_str()), (None, "no_result"));
    assert!(
        runs[0].text.ends_with(", or couldn't write its result"),
        "{runs:?}"
    );
    // One that is written is whole, and nothing is said.
    let (_, _, said, runs) = ran(dump(), data, &none, false);
    assert!(!said.iter().any(|l| l.contains("result")), "{said:?}");
    assert_eq!(runs[0].code, "backup_failed");
}

/// The newest checked backup's system.json can't be read (an unchecked one
/// after it can): said, and the time since which the backups hold their
/// layout is the one before's, or, with none that says it, left out; a
/// backup skipped by the check for a second machine is said too.
#[test]
fn a_checked_backup_that_cant_be_read_is_said() {
    let mut l = dump();
    let dmi = json(r#"{"product_uuid": "this one"}"#);
    l.at_mut(&["host"]).unwrap().put("dmi", dmi);
    let host = l.str_at(&["host", "hostname"]).unwrap().to_string();
    let snap = |c: &str, day: u32, tag: &str| {
        format!(
            r#"{{"time": "2026-12-{day:02}T00:00:00Z", "tree": "e{day}", "paths": ["/"], "hostname": "{host}",
                "tags": [{tag}], "id": "{}"}}"#,
            c.repeat(64)
        )
    };
    let snapshots = format!(
        "[{}, {}, {}]",
        snap("a", 20, ""),
        snap("b", 21, ""),
        snap("c", 22, r#""bko-unchecked""#)
    )
    .replace('\n', "");
    let system = |rest: &str| {
        format!(
            r#"{{"format": "backotter-system", "schema": 1, "sequence": 7, "machine": {{"install_id": "{ID}", "dmi": {{"system_uuid": "another"}}}}{rest}}}"#
        )
    };
    let says = |since: &str| Repository {
        snapshots: snapshots.clone(),
        dumps: format!(
            "aaaa*:/*) echo '{}'; exit ;;\n\tbbbb*:/*) echo 'a bad sector' >&2; exit 1 ;;\n\tcccc*:/*) echo '{}'; exit ;;",
            system(since),
            system("")
        ),
    };
    let data = r#"{"uuid": "W-1"}"#;
    let since = "2026-11-20T10:00:00Z";
    let b = "b".repeat(64);
    let unread = format!("the checked backup {b}'s system.json can't be read (");
    let skipped = "the check whether two machines share this repository skipped 1 backup ";
    for (found, rest) in [
        (true, format!(r#", "layouts_since": "{since}""#)),
        (false, String::new()),
    ] {
        let (doc, _, said, _) = ran(l.clone(), data, &says(&rest), false);
        let of = |what: &str| said.iter().filter(|l| l.starts_with(what)).count();
        assert_eq!((of(&unread), of(skipped)), (1, 1), "{said:?}");
        assert_eq!(doc.get_str("layouts_since"), found.then_some(since));
        let key = doc.get("layouts_since_unread");
        assert_eq!(key.is_some(), !found, "{key:?}");
        assert_eq!(doc.get_u64("sequence"), Some(8));
        let unknown = said.iter().any(|l| l.contains("isn't known now"));
        assert_eq!(unknown, !found, "{said:?}");
    }
}

/// The names of those of DEVS that are marked `left_out`.
fn marks(devs: &[Value]) -> Vec<&str> {
    let marked = |d: &&Value| d.get("left_out").is_some();
    let devs = devs.iter().filter(marked);
    devs.filter_map(|d| d.get_str("name")).collect()
}

/// QA 22: what the backup keeps isn't the dump as it is: what setup left out
/// is listed in it, also what is on a disk that isn't recorded, so that a
/// restore asks before it erases one, and marked, as if nothing had it
/// mounted.
#[test]
fn what_setup_left_out_is_marked() {
    let data = r#"{"uuid": "W-1"}, {"uuid": "E-1", "path": "/data"}"#;
    let (l, _, said) = kept(dump(), data);
    let list = l.arr_at(&["storage", "left_out"]).iter();
    let list: Vec<&str> = list.filter_map(Value::as_str).collect();
    assert_eq!(list, ["vda31 (ntfs, UUID W-1)", "/data"]);
    assert_eq!(marks(l.arr_at(PARTS)), ["vda31"]);
    for list in ["mounts", "backup_sources"] {
        let listed = l.arr_at(&["storage", list]);
        let of = |v: &&Value| v.get_str("device") == Some("vda31");
        assert_eq!(listed.iter().filter(of).count(), 0, "{list}");
    }
    // (The run went on with vda32, whose start is read.)
    let blank = |l: &&String| l.starts_with("vda32") && l.contains("all zeros");
    assert_eq!(said.iter().filter(blank).count(), 1, "{said:?}");
}

/// QA 10+22: the LUKS2 headers a backup has are those its layout lists, or
/// its read-back fails: neither that of a volume in an LVM group that is left
/// out is kept, nor that of a container left out closed.
#[test]
fn the_headers_kept_are_those_the_layout_lists() {
    let mut l = dump();
    let storage = l.at_mut(&["storage"]).unwrap();
    storage.put("luks_headers", Value::Arr(Vec::new()));
    let pv = holds("LVM2_member", "raid", "P-1");
    add(&mut l, PARTS, &part("vda34", 34, r#""dm-13""#, &pv, ""));
    add(&mut l, PARTS, &part("vda35", 35, "", &luks2("L-1"), ""));
    add(
        &mut l,
        &["storage", "dm_devices"],
        &format!(
            r#"{{"name": "dm-13", "path": "/dev/dm-13", "kind": "dm", "links": ["/dev/mapper/data-old"],
                "slaves": ["vda34"], "holders": [], "partition_table": null, "partitions": [],
                "content": {}, "mounted_at": []}}"#,
            luks2("L-2")
        ),
    );
    add(
        &mut l,
        &["storage", "lvm", "volume_groups"],
        r#"{"name": "data", "id": "data", "extent_size_bytes": 4096,
            "physical_volumes": [{"name": "pv0", "id": "P-1", "device": "vda34",
                                  "dev_size_bytes": 32768, "pe_start_bytes": 4096, "pe_count": 7}],
            "logical_volumes": [{"name": "old", "id": "old", "size_bytes": 4096, "active_device": "dm-13",
                                 "segments": [{"start_extent": 0, "extent_count": 1, "type": "striped",
                                               "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    );
    for dev in ["vda35", "dm-13"] {
        add(&mut l, HEADERS, &header(dev, &format!("{dev}.img"), HEADER));
    }
    let left_out = r#"{"uuid": "W-1"}, {"uuid": "P-1"}, {"uuid": "L-1"}"#;
    let (saved, headers, _) = kept(l, left_out);
    assert_eq!((files(&saved), headers), (vec![], vec![]));
}

/// QA 10+22: a run keeps the layout it judges.  Firmware RAID goes with what
/// setup left out on it, though a partition there was never formatted, which
/// only its start tells; and with a LUKS2 volume over the whole of it, whose
/// header the dump finds on its first disk too, with that disk's part of it.
#[test]
fn firmware_raid_left_out_is_marked() {
    let ntfs = part("md126p1", 41, "", &holds("ntfs", "filesystem", "X-1"), "");
    let zeros = part("md126p2", 42, "", "null", "");
    let on_it = |table: &str, parts: &str, content: &str, first: &str| {
        let mut l = dump();
        for (disk, holds) in [("vdb", first), ("vdc", "null")] {
            add(
                &mut l,
                DISKS,
                &format!(
                    r#"{{"name": "{disk}", "path": "/dev/{disk}", "kind": "disk", "size_bytes": 1048576,
                        "logical_sector_size": 512, "links": [], "holders": ["md126", "md127"], "slaves": [],
                        "partition_table": null, "partitions": [], "content": {holds}, "mounted_at": []}}"#
                ),
            );
        }
        for (md, level, metadata, table, parts, content) in [
            ("md127", "container", "external:imsm", "null", "", "null"),
            ("md126", "raid0", "external:/md127/0", table, parts, content),
        ] {
            add(
                &mut l,
                MD,
                &format!(
                    r#"{{"name": "{md}", "path": "/dev/{md}", "kind": "md", "size_bytes": 1048576,
                        "logical_sector_size": 512, "links": [], "holders": [], "slaves": ["vdb", "vdc"],
                        "md": {{"level": "{level}", "metadata_version": "{metadata}"}},
                        "partition_table": {table}, "partitions": [{parts}], "content": {content}, "mounted_at": []}}"#
                ),
            );
        }
        l
    };
    let volume = luks2("X-1");
    let mut whole = on_it("null", "", &volume, &volume);
    let storage = whole.at_mut(&["storage"]).unwrap();
    storage.put("luks_headers", Value::Arr(Vec::new()));
    for (dev, bytes) in [("vdb", &b"its first stripe"[..]), ("md126", HEADER)] {
        add(&mut whole, HEADERS, &header(dev, "x.img", bytes));
    }
    let table = r#"{"type": "gpt", "sector_size": 512}"#;
    let parts = format!("{ntfs},{zeros}");
    let left_out = r#"{"uuid": "W-1"}, {"uuid": "X-1"}"#;
    for l in [on_it(table, &parts, "null", "null"), whole] {
        let (saved, headers, said) = kept(l, left_out);
        assert_eq!(saved.arr_at(MD), []);
        assert_eq!(marks(saved.arr_at(DISKS)), ["vdb", "vdc"]);
        assert_eq!((files(&saved), headers), (vec![], vec![]));
        assert!(saved.get("blank").is_none());
        let refused = |l: &String| l.contains("would be refused");
        assert!(!said.iter().any(refused), "{said:?}");
    }
}
