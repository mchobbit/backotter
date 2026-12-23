//! The running machine as setup's `SetupHost` (Linux, as root): its facts
//! as a run gathers them, bko-holt's `needed_by_system`, the running
//! program, the timer or cron file written and checked live.

use super::SetupHost;
use super::schedule::{self, Scheduler};
use crate::exit::{Exit, Stop};
use crate::lock;
use crate::run::{busy, live::System};
use crate::tool;
use crate::tree::{facts, others::Facts};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where `bko-backup` links to the installed bundle's.
pub const SBIN: &str = "/usr/local/sbin";

fn failed(code: &'static str, e: impl std::fmt::Display) -> Stop {
    Stop::new(Exit::Failed, code, e.to_string())
}

/// Each process's name and program, from /proc.
fn processes() -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let dir = Path::new("/proc").join(pid);
        let Ok(comm) = std::fs::read_to_string(dir.join("comm")) else {
            continue;
        };
        let exe = std::fs::read_link(dir.join("exe"))
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        out.push((comm.trim_end().to_string(), exe));
    }
    out
}

/// Writes TEXT as P (0644): a new file beside it, synced, renamed over.
fn put(p: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let dir = p
        .parent()
        .ok_or_else(|| format!("{} has no folder", p.display()))?;
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{} names no file", p.display()))?;
    let tmp = dir.join(format!(".{name}.bko-new"));
    let _ = std::fs::remove_file(&tmp);
    let r = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)?;
        std::fs::File::open(dir)?.sync_all()
    })();
    r.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't write {}: {e}", p.display())
    })
}

fn systemctl(args: &[&str]) -> Result<tool::Out, Stop> {
    tool::system("systemctl", args, Duration::from_secs(120)).map_err(|e| failed("schedule", e))
}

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
        let p = std::fs::read_link("/proc/self/exe").map_err(|e| failed("bundle", e))?;
        let b = std::fs::read("/proc/self/exe").map_err(|e| failed("bundle", e))?;
        Ok((p, b))
    }

    fn sbin(&self) -> Option<PathBuf> {
        Some(PathBuf::from(SBIN))
    }

    fn fs_type(&self, p: &Path) -> Option<String> {
        let info = std::fs::read_to_string("/proc/thread-self/mountinfo").ok()?;
        let at = p.to_str()?;
        bko_holt::mounts::parse_mountinfo(&info)
            .into_iter()
            .rev()
            .find(|m| m.target == at && m.root == "/")
            .map(|m| m.fstype)
    }

    fn scheduler(&mut self) -> Result<Scheduler, Stop> {
        if systemd_runs() {
            return Ok(Scheduler::Systemd);
        }
        if let Some((daemon, exe)) = schedule::cron_reader(&processes()) {
            if Path::new("/etc/cron.d").is_dir() {
                // dcron's /etc/cron.d lines have no user field: told by
                // its program (an unreadable one is taken as cronie's).
                let dcron = std::fs::read(&exe).is_ok_and(|b| schedule::is_dcron(&b));
                return Ok(Scheduler::Cron {
                    daemon,
                    user_field: !dcron,
                });
            }
        }
        Err(Stop::new(
            Exit::Refused,
            "no_scheduler",
            "nothing here would start the daily runs: systemd isn't the init, and no cron daemon that reads /etc/cron.d (cron, cronie's or dcron's crond, with /etc/cron.d there) is running; start one (busybox's crond reads only its crontabs), then run setup again",
        ))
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
        if systemd_runs() {
            let o = tool::system(
                "systemctl",
                &[
                    "show",
                    "-p",
                    "NextElapseUSecRealtime",
                    "--value",
                    schedule::TIMER,
                ],
                Duration::from_secs(30),
            )
            .ok()?;
            return o.ok().then(|| schedule::next_elapse(&o.stdout)).flatten();
        }
        let text = std::fs::read_to_string(schedule::CRON_FILE).ok()?;
        let (minute, hour) = schedule::cron_line_time(&text)?;
        Some(format!("daily at {hour:0>2}:{minute:0>2} (cron)"))
    }

    fn lock_holder(&self) -> Option<i64> {
        busy::flock_holder(&Path::new(lock::LOCK_DIR).join(lock::LOCK_FILE))
    }

    fn random(&self) -> [u8; 4] {
        let mut b = [0u8; 4];
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
        b
    }
}
