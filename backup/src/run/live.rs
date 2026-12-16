//! The running machine as the run sequence's `Host` (Linux, as root): the
//! lock, the namespace and the signals (Run step 0), automounts, the sweep
//! and Solus's ESP (step 1), the target drive found by its file system's
//! UUID and mounted in the namespace when the system hasn't, the busy
//! checks, logind's inhibitor (step 2), the dump in-process (step 3), the
//! other disks (step 4) and the live tree (steps 8, 10).

use super::{Host, Paths, Start, busy};
use crate::exit::{Exit, Stop};
use crate::store::Machine;
use crate::tree::{Plan, Setup, build, coverage, facts, others, prepare};
use crate::{lock, ns, rootmeta, special, sweep, tool};
use bko_holt::json::Value;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set by SIGTERM, SIGINT and SIGHUP (Run step 0).
static STOP: AtomicBool = AtomicBool::new(false);

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

// SAFETY: signal(2) has this signature on Linux: a handler is
// pointer-sized (SIG_DFL 0, SIG_ERR all ones).
unsafe extern "C" {
    fn signal(sig: std::os::raw::c_int, handler: usize) -> usize;
}

extern "C" fn on_stop(sig: std::os::raw::c_int) {
    STOP.store(true, Ordering::SeqCst);
    // SAFETY: signal(2) is async-signal-safe; on_stop lives as long as the
    // program.
    unsafe {
        signal(sig, on_stop as extern "C" fn(std::os::raw::c_int) as usize);
    }
}

fn catch_signals() {
    for sig in [SIGTERM, SIGINT, SIGHUP] {
        // SAFETY: on_stop only stores to an atomic and calls signal(2).
        unsafe {
            signal(sig, on_stop as extern "C" fn(std::os::raw::c_int) as usize);
        }
    }
}

/// Where the run mounts the target drive when the system hasn't.
pub const TARGET_DIR: &str = "/run/bko-backup/target";

/// The machine.
pub struct System {
    paths: Paths,
    lock: Option<lock::Lock>,
    namespace: Option<ns::Namespace>,
    tree: Option<build::Tree>,
    awake: Option<std::process::Child>,
}

impl Default for System {
    fn default() -> Self {
        System {
            paths: Paths::system(),
            lock: None,
            namespace: None,
            tree: None,
            awake: None,
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        if let Some(t) = &mut self.tree {
            t.release();
        }
        if let Some(mut c) = self.awake.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// The mount of the file system on device DEV (its node's `rdev`, and
/// path) at its root, among TABLE: where it is and whether it is
/// read-write.
pub fn mounted_at(
    table: &[bko_holt::mounts::Mount],
    dev: &str,
    rdev: (u32, u32),
) -> Option<(String, bool)> {
    let devno = format!("{}:{}", rdev.0, rdev.1);
    table
        .iter()
        .filter(|m| m.root == "/" && (m.devno == devno || m.source == dev))
        .find(|m| !m.target.starts_with(ns::RUN_DIR) || m.target == TARGET_DIR)
        .map(|m| (m.target.clone(), m.options.split(',').any(|o| o == "rw")))
}

fn major(dev: u64) -> u32 {
    u32::try_from(((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff)).unwrap_or(u32::MAX)
}

fn minor(dev: u64) -> u32 {
    u32::try_from(((dev >> 12) & 0xffff_ff00) | (dev & 0xff)).unwrap_or(u32::MAX)
}

impl Host for System {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn start(&mut self, how: Start, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
        if bko_holt::sys::euid() != 0 {
            return Err(Stop::new(Exit::Refused, "not_root", "run it as root"));
        }
        let l = match lock::take(Path::new(lock::LOCK_DIR), lock::LOCK_FILE) {
            Ok(Some(l)) => l,
            Ok(None) => {
                return Err(Stop::new(
                    Exit::Deferred,
                    "busy",
                    format!(
                        "another bko-backup run holds {}/{}",
                        lock::LOCK_DIR,
                        lock::LOCK_FILE
                    ),
                ));
            }
            Err(e) => return Err(Stop::new(Exit::Failed, "lock_failed", e)),
        };
        self.lock = Some(l);
        let run = matches!(how, Start::Run { .. });
        if run {
            prepare::walk_automounts(say);
        }
        let n = ns::enter().map_err(|e| Stop::new(Exit::Failed, "namespace_failed", e))?;
        say(&format!(
            "in a private mount namespace ({}; init's {}), {} a tmpfs of its own",
            n.id,
            n.init,
            n.run_dir.display()
        ));
        self.namespace = Some(n);
        catch_signals();
        if let Start::Run { dry_run } = how {
            if dry_run {
                say("dry run: a killed run's snapshots aren't swept");
            } else {
                let swept = sweep::sweep();
                for s in &swept.removed {
                    say(&format!("swept a killed run's leftover: {s}"));
                }
                if !swept.failed.is_empty() {
                    return Err(Stop::new(
                        Exit::Failed,
                        "sweep_failed",
                        format!(
                            "a killed run's leftovers couldn't be removed: {}",
                            swept.failed.join("; ")
                        ),
                    ));
                }
            }
            prepare::solus_esp(say)?;
        }
        Ok(())
    }

    fn stop_flag(&self) -> Option<&'static AtomicBool> {
        Some(&STOP)
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn mount_target(
        &mut self,
        uuid: &str,
        dry: bool,
        say: &mut dyn FnMut(&str),
    ) -> Result<Option<PathBuf>, Stop> {
        if uuid.is_empty() || uuid.contains('/') || uuid.starts_with('.') {
            return Err(Stop::new(
                Exit::Usage,
                "bad_config",
                format!("config.json's target UUID {uuid:?}"),
            ));
        }
        let link = Path::new("/dev/disk/by-uuid").join(uuid);
        let Ok(dev) = std::fs::canonicalize(&link) else {
            return Ok(None);
        };
        let Ok(m) = std::fs::metadata(&dev) else {
            return Ok(None);
        };
        let dev_s = dev.display().to_string();
        let info = std::fs::read_to_string("/proc/thread-self/mountinfo")
            .map_err(|e| Stop::new(Exit::Failed, "target", format!("mountinfo: {e}")))?;
        let table = bko_holt::mounts::parse_mountinfo(&info);
        if let Some((at, rw)) = mounted_at(&table, &dev_s, (major(m.rdev()), minor(m.rdev()))) {
            if !rw && !dry {
                return Err(Stop::new(
                    Exit::Failed,
                    "target_read_only",
                    format!("the backup drive ({dev_s}) is mounted read-only at {at}"),
                ));
            }
            say(&format!("the backup drive {dev_s} is mounted at {at}"));
            return Ok(Some(PathBuf::from(at)));
        }
        crate::state::ensure_dir(Path::new(TARGET_DIR))
            .map_err(|e| Stop::new(Exit::Failed, "target", e))?;
        let opts = if dry {
            "ro,nosuid,nodev,noexec"
        } else {
            "nosuid,nodev,noexec"
        };
        let o = tool::system(
            "mount",
            &["-o", opts, "--", &dev_s, TARGET_DIR],
            Duration::from_secs(300),
        )
        .map_err(|e| Stop::new(Exit::Failed, "target", e))?;
        if !o.ok() {
            return Err(Stop::new(
                Exit::Failed,
                "target_mount_failed",
                o.why(&tool::shown("mount", &["-o", opts, &dev_s, TARGET_DIR])),
            ));
        }
        say(&format!(
            "the backup drive {dev_s} mounted at {TARGET_DIR} (in this run's namespace only)"
        ));
        Ok(Some(PathBuf::from(TARGET_DIR)))
    }

    fn pin(&mut self, m: &Machine) -> Result<PathBuf, String> {
        let at = self.paths.pin.clone();
        m.pin(&at)
    }

    fn busy(&mut self) -> Vec<String> {
        busy::busy()
    }

    fn hold_awake(&mut self, say: &mut dyn FnMut(&str)) {
        let Some(inh) = tool::which("systemd-inhibit").or_else(|| tool::which("elogind-inhibit"))
        else {
            say(
                "no systemd-inhibit or elogind-inhibit: nothing holds sleep off (an idle desktop's power manager could suspend the machine)",
            );
            return;
        };
        match tool::run(&inh, &["--list".into()], Duration::from_secs(30)) {
            Ok(o) if o.ok() => {}
            _ => {
                say(&format!(
                    "{} can't reach logind: nothing holds sleep off",
                    inh.display()
                ));
                return;
            }
        }
        let pid = std::process::id().to_string();
        let child = std::process::Command::new(&inh)
            .args([
                "--what=sleep:idle:handle-lid-switch",
                "--mode=block",
                "--who=bko-backup",
                "--why=a backup is running",
                "sh",
                "-c",
                "while kill -0 \"$1\" 2>/dev/null; do sleep 5; done",
                "bko-backup-awake",
                &pid,
            ])
            .env_clear()
            .env("PATH", tool::PATH)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(c) => {
                say(&format!(
                    "holding sleep, idle and the lid switch off while this runs ({}, pid {})",
                    inh.display(),
                    c.id()
                ));
                self.awake = Some(c);
            }
            Err(e) => say(&format!(
                "{} didn't start ({e}): nothing holds sleep off",
                inh.display()
            )),
        }
    }

    fn dump(&mut self, req: &bko_holt::DumpRequest) -> Result<String, bko_holt::DumpError> {
        bko_holt::dump_layout(req)
    }

    fn special(&self) -> special::Live {
        special::live()
    }

    fn others(&mut self, layout: &Value, setup: &Setup<'_>) -> Result<Vec<String>, Stop> {
        let f = facts::gather().map_err(|e| Stop::new(Exit::Failed, "facts", e))?;
        let (said, refused) = others::check(&coverage::recorded_disks(layout), setup, &f);
        if refused.is_empty() {
            Ok(said)
        } else {
            Err(Stop::new(Exit::Refused, "other_disk", refused.join("\n")))
        }
    }

    fn root_meta(&self) -> Result<Value, String> {
        rootmeta::root_meta(Path::new("/"))
    }

    fn build_tree(&mut self, plan: &Plan, say: &mut dyn FnMut(&str)) -> Result<PathBuf, Stop> {
        let o = build::Options {
            holt: self.paths.holt(),
            ..build::Options::default()
        };
        let t = build::Tree::build(plan, &o, say)?;
        let dir = t.dir.clone();
        self.tree = Some(t);
        Ok(dir)
    }

    fn release_tree(&mut self) -> Vec<String> {
        self.tree
            .take()
            .map(|mut t| t.release())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_s_mount() {
        let info = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
40 22 8:17 /sub /mnt/sub rw shared:2 - ext4 /dev/sdb1 rw
41 22 8:17 / /media/usb ro,relatime shared:3 - ext4 /dev/sdb1 ro
42 22 0:45 / /media/b rw shared:4 - btrfs /dev/sdc1 rw
";
        let t = bko_holt::mounts::parse_mountinfo(info);
        assert_eq!(
            mounted_at(&t, "/dev/sdb1", (8, 17)),
            Some(("/media/usb".into(), false))
        );
        assert_eq!(
            mounted_at(&t, "/dev/sdc1", (8, 33)),
            Some(("/media/b".into(), true))
        );
        assert_eq!(mounted_at(&t, "/dev/sdd1", (8, 49)), None);
    }
}
