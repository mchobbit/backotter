//! The running machine as setup's `SetupHost` (Linux, as root): its facts as
//! a run gathers them, the program that runs, and what starts the daily runs,
//! systemd's timer or a cron file: found, written, and checked to be live.
//! The texts written, and the reading of what the tools say, are schedule.rs's.

use super::install::Links;
use super::schedule::{self, Scheduler};
use super::{SetupHost, failed};
use crate::exit::{Exit, Stop};
use crate::lock;
use crate::run::busy;
use crate::run::live::{SELF_EXE, System, own_path};
use crate::run::place::{BIN, SBIN};
use crate::tool;
use crate::tree::{facts, others::Facts};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Every process, as `schedule::cron_reader` takes them: its number, its name
/// and its program, empty when that can't be read (a kernel thread's).  One
/// whose name can't be read (it has ended meanwhile) or isn't UTF-8 is left
/// out.
fn processes() -> Vec<(u32, String, String)> {
    // autorewritten
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let process = |entry: std::fs::DirEntry| {
        // What isn't a number is no process.
        let pid = entry.file_name().to_str()?.parse().ok()?;
        let dir = entry.path();
        let comm = std::fs::read_to_string(dir.join("comm")).ok()?;
        let exe = std::fs::read_link(dir.join("exe")).unwrap_or_default();
        Some((pid, comm.trim_end().to_string(), exe.display().to_string()))
    };
    entries.flatten().filter_map(process).collect()
}

/// Whether the cron daemon PID is dcron, told by the program it runs.  That
/// is read through the link itself, not at the path the link names: after an
/// upgrade the daemon still runs the old program, and no file has that path
/// (`/usr/sbin/crond (deleted)`).  One that can't be read is taken as
/// cronie's.
fn runs_dcron(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/exe")).is_ok_and(|program| schedule::is_dcron(&program))
}

/// Writes TEXT as P (0644), so that P is never half written: a new file
/// beside it (`.NAME.bko-new`), synced, renamed over it, the folder synced.
/// A link at P is replaced, not followed.
fn put(p: &Path, text: &str) -> Result<(), String> {
    // autorewritten
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let shown = p.display();
    let dir = p.parent().ok_or_else(|| format!("{shown} has no folder"))?;
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{shown} names no file"))?;
    // Hidden, so that neither systemd nor cron takes it for one of theirs.
    let new = dir.join(format!(".{name}.bko-new"));
    let write = || {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&new)?;
        // The umask may have taken some of the mode away.
        file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&new, p)?;
        // Until the folder is synced, a crash can undo the rename.
        std::fs::File::open(dir)?.sync_all()
    };

    // One that a killed setup left would be in the way.
    let _ = std::fs::remove_file(&new);
    write().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("can't write {shown}: {e}")
    })
}

/// `systemctl ARGS`, for setting the timer up.  One that ran and failed is no
/// error here (`tool::Out`).
fn systemctl(args: &[&str]) -> Result<tool::Out, Stop> {
    tool::system("systemctl", args, Duration::from_secs(120)).map_err(|e| failed("schedule", e))
}

/// Whether systemd is the init, by the folder that `sd_booted(3)` looks for,
/// and can be told what to do.
fn systemd_runs() -> bool {
    Path::new("/run/systemd/system").is_dir() && tool::which("systemctl").is_some()
}

impl SetupHost for System {
    fn host(&mut self) -> &mut dyn crate::run::Host {
        self
    }

    fn facts(&mut self) -> Result<Facts, Stop> {
        facts::gather().map_err(|e| failed("facts", e))
    }

    fn needed(&self, disks: &[String]) -> Vec<(String, String)> {
        bko_holt::report::needed_by_system(&bko_holt::sys::Sys::host(), disks, true)
    }

    fn running(&self) -> Result<(PathBuf, Vec<u8>), Stop> {
        // Through the link: these are the running program's bytes even when
        // its path has another file by now, or none.
        let bytes = std::fs::read(SELF_EXE).map_err(|e| failed("bundle", e))?;
        Ok((own_path()?, bytes))
    }

    fn links(&self) -> Option<Links> {
        Some(Links {
            sbin: SBIN.into(),
            bin: BIN.into(),
        })
    }

    fn fs_type(&self, p: &Path) -> Option<String> {
        // This thread's: setup is in a mount namespace of its own.
        let info = crate::ns::read_lossy("/proc/thread-self/mountinfo").ok()?;
        let target = p.to_str()?;
        // A mount whose root isn't `/` shows only a part of its file system (a
        // btrfs subvolume, a folder bound there) and is passed over.  Of the
        // others there, the last mounted counts.
        bko_holt::mounts::parse_mountinfo(&info)
            .into_iter()
            .rfind(|m| m.target == target && m.root == "/")
            .map(|m| m.fstype)
    }

    fn scheduler(&mut self) -> Result<Scheduler, Stop> {
        // autorewritten
        if systemd_runs() {
            return Ok(Scheduler::Systemd);
        }
        match schedule::cron_reader(&processes()) {
            Some((daemon, pid)) if Path::new("/etc/cron.d").is_dir() => Ok(Scheduler::Cron {
                daemon,
                // dcron's /etc/cron.d lines have no user field.
                user_field: !runs_dcron(pid),
            }),
            _ => Err(Stop::new(
                Exit::Refused,
                "no_scheduler",
                "nothing here would start the daily runs: systemd isn't the init, and no cron \
                 daemon that reads /etc/cron.d (cron, cronie's or dcron's crond, with /etc/cron.d \
                 there) is running; start one (busybox's crond reads only its crontabs), then run \
                 setup again",
            )),
        }
    }

    fn schedule(
        &mut self,
        s: &Scheduler,
        exe: &Path,
        seed: u32,
        stop_s: u64,
    ) -> Result<Vec<String>, Stop> {
        let exe_s = exe.display().to_string();
        let mut said = Vec::new();
        match s {
            Scheduler::Systemd => {
                let dir = Path::new(schedule::UNIT_DIR);
                put(
                    &dir.join(schedule::SERVICE),
                    &schedule::service_unit(&exe_s, stop_s),
                )
                .map_err(|e| failed("schedule", e))?;
                put(&dir.join(schedule::TIMER), &schedule::timer_unit())
                    .map_err(|e| failed("schedule", e))?;
                for args in [
                    &["daemon-reload"][..],
                    &["enable", "--now", schedule::TIMER][..],
                ] {
                    let o = systemctl(args)?;
                    if !o.ok() {
                        return Err(failed("schedule", o.why(&tool::shown("systemctl", args))));
                    }
                }
                let listed = systemctl(&[
                    "list-timers",
                    "--all",
                    "--no-legend",
                    "--no-pager",
                    schedule::TIMER,
                ])?;
                let active = systemctl(&["is-active", schedule::TIMER])?;
                if !(listed.ok()
                    && schedule::timer_listed(&listed.stdout)
                    && active.stdout.trim() == "active")
                {
                    return Err(failed(
                        "schedule",
                        format!(
                            "{} was enabled but isn't active (systemctl is-active: {:?})",
                            schedule::TIMER,
                            active.stdout.trim()
                        ),
                    ));
                }
                // An earlier setup's cron file would start a second run.
                if Path::new(schedule::CRON_FILE).exists() {
                    std::fs::remove_file(schedule::CRON_FILE).map_err(|e| failed("schedule", e))?;
                    said.push(format!(
                        "removed {} (the timer starts runs now)",
                        schedule::CRON_FILE
                    ));
                }
                said.push(format!(
                    "{} is active: a run daily, caught up after the machine was off ({})",
                    schedule::TIMER,
                    self.next_run()
                        .map_or_else(|| "next: not known yet".into(), |n| format!("next {n}"))
                ));
            }
            Scheduler::Cron { daemon, user_field } => {
                let (m, h) = schedule::cron_time(seed);
                let logger = ["/usr/bin/logger", "/bin/logger"]
                    .into_iter()
                    .find(|p| Path::new(p).is_file());
                put(
                    Path::new(schedule::CRON_FILE),
                    &schedule::cron_file(&exe_s, m, h, *user_field, logger),
                )
                .map_err(|e| failed("schedule", e))?;
                if logger.is_none() {
                    said.push("no logger here: the cron job's own output goes nowhere (each run's log is in /var/log/backotter)".into());
                }
                if !user_field {
                    said.push(format!(
                        "{daemon} is dcron: its /etc/cron.d line has no user field (root's); dcron isn't checked by a run of the job here"
                    ));
                }
                if schedule::cron_reader(&processes()).is_none() {
                    return Err(failed(
                        "schedule",
                        format!(
                            "{} was written, but {daemon} is no longer running",
                            schedule::CRON_FILE
                        ),
                    ));
                }
                said.push(format!(
                    "wrote {}: a run daily at {h:02}:{m:02}, started by {daemon} (a day the machine is off at that time has no run)",
                    schedule::CRON_FILE
                ));
            }
        }
        Ok(said)
    }

    fn next_run(&self) -> Option<String> {
        // autorewritten
        if systemd_runs() {
            let property = "NextElapseUSecRealtime";
            let args = ["show", "-p", property, "--value", schedule::TIMER];
            // Not `systemctl`: `status` asks too, and shouldn't wait as long.
            let shown = tool::system("systemctl", &args, Duration::from_secs(30)).ok()?;
            if !shown.ok() {
                return None;
            }
            return schedule::next_elapse(&shown.stdout);
        }
        let text = std::fs::read_to_string(schedule::CRON_FILE).ok()?;
        let (minute, hour) = schedule::cron_line_time(&text)?;
        Some(format!("daily at {hour:0>2}:{minute:0>2} (cron)"))
    }

    fn lock_holder(&self) -> Option<i64> {
        busy::flock_holder(&Path::new(lock::LOCK_DIR).join(lock::LOCK_FILE))
    }

    fn random(&self) -> [u8; 4] {
        let mut bytes = [0; 4];
        // Zeros where it can't be read: nothing secret is made of them.
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
        bytes
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use bko_holt::testutil::{TempDir, executable};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    /// A process of the test's own, ended with it.
    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Whether a process is told as dcron that runs BYTES, those of `sleep`
    /// with or without more at their end, from a file that is gone since, as
    /// after an upgrade.
    fn told_as_dcron(bytes: &[u8]) -> bool {
        let t = TempDir::new("bkob-setup-deleted");
        let program = t.path().join("daemon");
        std::fs::write(&program, bytes).unwrap();
        executable(&program);
        // Named `sleep` to itself, for one that is many tools in one file.
        let child = Command::new(&program).arg0("sleep").arg("60").spawn();
        let running = Running(child.unwrap());
        std::fs::remove_file(&program).unwrap();

        let (pid, comm, exe) = processes()
            .into_iter()
            .find(|(pid, ..)| *pid == running.0.id())
            .unwrap();
        assert_eq!(comm, "daemon");
        assert!(exe.ends_with("/daemon (deleted)"), "{exe}");
        // From here on as if it had a cron daemon's name.
        let found = schedule::cron_reader(&[(pid, "crond".into(), exe.clone())]);
        let (shown, pid) = found.unwrap();
        assert_eq!(shown, format!("crond ({exe})"));
        runs_dcron(pid)
    }

    #[test]
    fn dcron_whose_file_is_gone() {
        let sleep = std::fs::read(tool::which("sleep").unwrap()).unwrap();
        let marked = [&sleep[..], b"\0dillon's cron daemon\0"].concat();
        assert!(told_as_dcron(&marked));
        // Not without the mark, but where `sleep` is busybox, whose own bytes
        // have one.
        assert_eq!(told_as_dcron(&sleep), schedule::is_dcron(&sleep));
        // One that can't be read: there is no process 0.
        assert!(!runs_dcron(0));
    }
}
