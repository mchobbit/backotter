//! `bko-holt store`: the store by hand, and `scan` and `release` for
//! bko-rescue on a system that gives `run` its own `Host` (`FreeBSD`'s stick:
//! `crate::stick::slice4::scan`).  Not in bko-holt's usage.

use super::scan::{Disk, FileSystem, Host, Mount, Released, SCAN_ROOT, release, release_all, scan};
use super::{Store, snaps};
use crate::json::{self, Value};
use crate::load::jsonout;
use std::path::Path;

const USAGE: &str = "Usage: bko-holt store init TOP
       bko-holt store record TOP ID SNAPSHOTS [--hostname NAME]
       bko-holt store scan --json [--base DIR] [--no-mount] [--file-systems FILE]
       bko-holt store release [--base DIR] [--keep PATH]
       bko-holt store release --all

The backup store, backotter/ at the top of a file system.

  init      makes the store at TOP, what is missing of it
  record    writes machine ID's backups.txt from SNAPSHOTS, the output of
            `rustic-bko snapshots --json`
  scan      the stores on this computer's file systems, as bko-rescue reads
            them (a bko-store-scan document); those that hold one stay
            mounted, read-only, in DIR (/run/bko-store, on a BSD
            /var/run/bko-store)
  release   unmounts what scan left mounted in DIR, but the file system PATH
            is in; --all: what every console's scan left, unless a restore
            reads it (then nothing, and exit status 1)

  --file-systems FILE
            look in the file systems FILE lists, all of them mounted: a JSON
            array of {device, fstype, label, uuid, top, read_only,
            disk: {name, model, serial, size_bytes, tran}}
";

/// The file systems a FILE lists: nothing is mounted or unmounted.
struct Listed(Vec<FileSystem>);

impl Host for Listed {
    fn file_systems(&mut self) -> Result<Vec<FileSystem>, String> {
        Ok(self.0.clone())
    }
    fn mount_ro(&mut self, _: &FileSystem, _: &Path) -> Result<(), String> {
        Err("it isn't mounted".into())
    }
    fn unmount(&mut self, _: &Path) -> Result<(), String> {
        Err("it isn't the scan's".into())
    }
    fn mounts(&mut self) -> Result<Vec<Mount>, String> {
        Ok(Vec::new())
    }
}

fn listed(text: &str) -> Result<Listed, String> {
    let v = json::parse(text.trim()).map_err(|e| e.to_string())?;
    let some = |v: &Value, k: &str| v.get_str(k).map(str::to_string);
    let one = |v: &Value| {
        let disk = v.get("disk").unwrap_or(&Value::Null);
        Some(FileSystem {
            device: some(v, "device")?,
            fstype: some(v, "fstype").unwrap_or_default(),
            label: some(v, "label"),
            uuid: some(v, "uuid"),
            mounts: some(v, "top")
                .map(|at| Mount {
                    at: at.into(),
                    read_only: v.get_bool("read_only"),
                })
                .into_iter()
                .collect(),
            disk: Disk {
                name: some(disk, "name").unwrap_or_default(),
                model: some(disk, "model"),
                serial: some(disk, "serial"),
                size_bytes: disk.get_u64("size_bytes"),
                tran: some(disk, "tran"),
            },
        })
    };
    v.as_array()
        .and_then(|a| a.iter().map(one).collect::<Option<_>>())
        .map(Listed)
        .ok_or_else(|| "it isn't an array of file systems, each with a device".into())
}

/// `bko-holt store ARGS`: its exit status.  With HOST the system to scan; None: only `--file-systems`'.
pub fn run(args: &[String], host: Option<&mut dyn Host>) -> u8 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return 0;
    }
    match command(args, host) {
        Ok(code) => code,
        Err((code, why)) => {
            eprintln!("bko-holt store: {why}");
            if code == 2 {
                eprint!("\n{USAGE}");
            }
            code
        }
    }
}

type Failed = (u8, String);

fn command(args: &[String], host: Option<&mut dyn Host>) -> Result<u8, Failed> {
    let usage = |why: String| (2, why);
    let failed = |why: String| (1, why);
    let mut words: Vec<&str> = Vec::new();
    let (mut base, mut keep, mut file, mut hostname) = (None, None, None, None);
    let (mut mount, mut as_json, mut every) = (true, false, false);
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        let slot = match a {
            "--base" => &mut base,
            "--keep" => &mut keep,
            "--file-systems" => &mut file,
            "--hostname" => &mut hostname,
            "--no-mount" => {
                mount = false;
                continue;
            }
            "--json" => {
                as_json = true;
                continue;
            }
            "--all" => {
                every = true;
                continue;
            }
            _ if a.starts_with('-') => return Err(usage(format!("unknown argument {a:?}"))),
            _ => {
                words.push(a);
                continue;
            }
        };
        *slot = Some(
            it.next()
                .ok_or_else(|| usage(format!("{a} needs a value")))?,
        );
    }
    if every && (words != ["release"] || base.is_some() || keep.is_some()) {
        return Err(usage("--all is for release, alone".into()));
    }
    let root = host
        .as_ref()
        .map_or_else(|| SCAN_ROOT.into(), |h| h.scan_root());
    let base = base.map_or(root.as_path(), Path::new);
    if !base.is_absolute() {
        return Err(usage("--base needs a whole path".into()));
    }
    let read = |p: &str| std::fs::read_to_string(p).map_err(|e| failed(format!("{p}: {e}")));
    let no_host = || failed("this bko-holt can't tell this system's file systems yet".into());
    let writes = || match jsonout::no_commit() {
        Some(v) => Err(failed(format!(
            "{}={v} is set (a dry run): nothing is written",
            jsonout::NO_COMMIT_VAR
        ))),
        None => Ok(()),
    };
    match words[..] {
        ["init", top] => {
            writes()?;
            Store::open(Path::new(top), now()).map_err(failed)?;
        }
        ["record", top, id, list] => {
            writes()?;
            let all = snaps::parse(&read(list)?).map_err(failed)?;
            Store::open(Path::new(top), now())
                .and_then(|s| s.machine(id))
                .and_then(|m| m.write_backups_txt(&all, hostname))
                .map_err(failed)?;
        }
        ["scan"] if as_json => {
            let doc = if let Some(f) = file {
                let mut l = listed(&read(f)?).map_err(|e| failed(format!("{f}: {e}")))?;
                scan(&mut l, base, false)
            } else {
                scan(host.ok_or_else(no_host)?, base, mount)
            };
            jsonout::write_stdout(&doc.map_err(failed)?.pretty());
        }
        ["scan"] => return Err(usage("scan needs --json".into())),
        ["release"] if every => {
            for top in release_all(host.ok_or_else(no_host)?).map_err(failed)? {
                println!("released {}", top.display());
            }
        }
        ["release"] => {
            let did = release(host.ok_or_else(no_host)?, base, keep.map(Path::new));
            let mut code = 0;
            for (top, what) in did.map_err(failed)? {
                let top = top.display();
                match what {
                    Released::Released => println!("released {top}"),
                    Released::Kept => println!("kept {top}"),
                    Released::Busy(why) => {
                        println!("busy {top}: {why}");
                        code = 1;
                    }
                }
            }
            return Ok(code);
        }
        [] => return Err(usage("say init, record, scan or release".into())),
        _ => return Err(usage("wrong command or number of arguments".into())),
    }
    Ok(0)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn go(args: &[&str]) -> Result<u8, Failed> {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        command(&args, None)
    }

    #[test]
    fn arguments() {
        for bad in [
            &[][..],
            &["scan"],
            &["init"],
            &["nope"],
            &["scan", "--json", "--base"],
            &["scan", "--json", "--base", "rel"],
            &["scan", "--what"],
            &["scan", "--json", "--all"],
            &["release", "--all", "--keep", "/x"],
        ] {
            assert_eq!(go(bad).unwrap_err().0, 2, "{bad:?}");
        }
        assert_eq!(go(&["scan", "--json"]).unwrap_err().0, 1, "no host yet");
        assert_eq!(go(&["release"]).unwrap_err().0, 1);
    }

    #[test]
    fn init_and_record() {
        let t = TempDir::new("bkstore-cmd");
        let top = t.path().to_str().unwrap();
        assert_eq!(go(&["init", top]), Ok(0));
        let l = t.path().join("snaps.json");
        std::fs::write(&l, "[]").unwrap();
        assert_eq!(go(&["record", top, "x", l.to_str().unwrap()]), Ok(0));
        assert!(t.path().join("backotter/machines/x/backups.txt").is_file());
        std::fs::write(&l, "oops").unwrap();
        assert_eq!(
            go(&["record", top, "x", l.to_str().unwrap()])
                .unwrap_err()
                .0,
            1
        );
    }

    #[test]
    fn a_list_of_file_systems() {
        let l = listed(
            r#"[{"device":"/dev/da0s4","top":"/m","read_only":true,"disk":{"name":"/dev/da0","size_bytes":5}}]"#,
        )
        .unwrap();
        assert_eq!(l.0[0].mounts[0].read_only, Some(true));
        assert_eq!(l.0[0].disk.size_bytes, Some(5));
        assert!(listed("{}").is_err() && listed("[{}]").is_err() && listed("").is_err());
    }
}
