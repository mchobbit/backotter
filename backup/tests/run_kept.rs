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
use bko_backup::store::{Machine, Store};
use bko_backup::tree::{Plan, Setup};
use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const UUID: &str = "1b2c3d4e-0000-4000-8000-000000000001";
const ID: &str = "0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b";
const REPO: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";

struct Test {
    paths: Paths,
    drive: PathBuf,
    layout: Value,
    tree: PathBuf,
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

    fn dump(&mut self, _req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        Ok(self.layout.compact())
    }

    fn special(&self) -> bko_backup::special::Live {
        bko_backup::special::Live::default()
    }

    /// Only the start of `vda32` is all zeros.
    fn blank(&mut self, dev: &str) -> bool {
        dev.ends_with("vda32")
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
    let mut add = |at: &[&str], item: &str| {
        let a = l.at_mut(at).and_then(Value::as_array_mut).unwrap();
        a.push(json(item));
    };
    for (n, content, at) in [
        (
            31,
            r#"{"type": "ntfs", "usage": "filesystem", "uuid": "W-1"}"#,
            "/run/media/m/W",
        ),
        (32, "null", ""),
        (
            33,
            r#"{"type": "ext4", "usage": "filesystem", "uuid": "H-1"}"#,
            "/home",
        ),
    ] {
        let mounted = if at.is_empty() {
            String::new()
        } else {
            format!("{at:?}")
        };
        add(
            &["storage", "disks", "0", "partitions"],
            &format!(
                r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "links": [], "holders": [],
                    "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "bc000000-0000-4000-8000-0000000000{n}",
                    "start_lba": 64, "size_sectors": 8, "size_bytes": 32768, "attributes": [],
                    "content": {content}, "mounted_at": [{mounted}]}}"#
            ),
        );
        if at.is_empty() {
            continue;
        }
        add(
            &["storage", "mounts"],
            &format!(
                r#"{{"target": "{at}", "source": "/dev/vda{n}", "fstype": "auto", "device": "vda{n}", "root": "/", "options": "rw"}}"#
            ),
        );
        add(
            &["storage", "backup_sources"],
            &format!(
                r#"{{"path": "{at}", "from": "{at}", "source": "/dev/vda{n}", "device": "vda{n}", "fstype": "auto", "subvol": null}}"#
            ),
        );
    }
    l
}

/// The `layout` a run with config.json's KEYS puts in the backup's
/// system.json, and what the run said.
fn kept(keys: &str) -> (Value, Vec<String>) {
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
    let aside = tp.join("system.json");
    let rustic = format!(
        r#"#!/bin/sh
for a; do
	case $a in
	--version) echo 'rustic 0.11.4+backotter.8'; exit ;;
	--help) echo '--add-file'; exit ;;
	config) echo '{{"version": 2, "id": "{REPO}"}}'; exit ;;
	snapshots) echo '[]'; exit ;;
	backup) backup=1 ;;
	esac
done
[ "$backup" ] && /bin/cp '{}/system.json' '{}'
exit 1
"#,
        paths.work.display(),
        aside.display()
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
            "repository_id": "{REPO}", "disks": ["QM00001"], {keys}}}"#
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
        layout: dump(),
        tree,
    };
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
    (doc.at(&["layout"]).unwrap().clone(), rep.said)
}

/// QA 22: what the backup keeps isn't the dump as it is: what setup left out
/// is marked in it, as if nothing had it mounted, so that a restore asks
/// before it erases that.  With an earlier setup's config.json, what the
/// system has come to use of it too.
#[test]
fn what_setup_left_out_is_marked() {
    let since = r#""asked_all": true, "left_out": [{"uuid": "W-1"}]"#;
    let earlier = r#""left_out": [{"uuid": "W-1"}, {"uuid": "H-1"}]"#;
    for (keys, marked) in [(since, &["vda31"][..]), (earlier, &["vda31", "vda33"])] {
        let (l, said) = kept(keys);
        let parts = l.arr_at(&["storage", "disks", "0", "partitions"]);
        let name = |v: &Value, k: &str| v.get_str(k).unwrap_or_default().to_string();
        let marks: Vec<String> = parts
            .iter()
            .filter(|p| p.get("left_out").is_some())
            .map(|p| name(p, "name"))
            .collect();
        assert_eq!(marks, marked, "{keys}");
        for (list, key) in [("mounts", "device"), ("backup_sources", "device")] {
            let listed = l.arr_at(&["storage", list]);
            let of = |v: &&Value| marks.contains(&name(v, key));
            assert_eq!(listed.iter().filter(of).count(), 0, "{keys}: {list}");
        }
        // (The run went on with vda32, whose start is read.)
        let blank = |l: &&String| l.starts_with("vda32") && l.contains("all zeros");
        assert_eq!(said.iter().filter(blank).count(), 1, "{said:?}");
    }
}
