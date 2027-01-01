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

/// Exit 1, `schedule`, with E's text.
fn unscheduled(e: impl std::fmt::Display) -> Stop {
    failed("schedule", e)
}

/// Writes the service (EXE's run, `STOP_S` its stop timeout) and its timer,
/// enables and starts the timer, then asks systemd whether the timer is live:
/// `enable` can end well without that.
fn start_timer(exe: &str, stop_s: u64) -> Result<(), Stop> {
    // autorewritten
    let timer = schedule::TIMER;
    let units = [
        (schedule::SERVICE, schedule::service_unit(exe, stop_s)),
        (timer, schedule::timer_unit()),
    ];
    for (name, text) in units {
        put(&Path::new(schedule::UNIT_DIR).join(name), &text).map_err(unscheduled)?;
    }
    let steps: [&[&str]; 2] = [&["daemon-reload"], &["enable", "--now", timer]];
    for args in steps {
        let done = systemctl(args)?;
        if !done.ok() {
            return Err(unscheduled(done.why(&tool::shown("systemctl", args))));
        }
    }

    let listed = systemctl(&["list-timers", "--all", "--no-legend", "--no-pager", timer])?;
    let active = systemctl(&["is-active", timer])?;
    let state = active.stdout.trim();
    if listed.ok() && schedule::timer_listed(&listed.stdout) && state == "active" {
        return Ok(());
    }
    Err(unscheduled(format!(
        "{timer} was enabled but isn't active (systemctl is-active: {state:?})"
    )))
}

/// Removes the cron file of an earlier setup, which would start a second run
/// a day beside the timer's.  The line said, if there was one.
fn remove_cron_file() -> Result<Option<String>, Stop> {
    let file = schedule::CRON_FILE;
    if !Path::new(file).exists() {
        return Ok(None);
    }
    std::fs::remove_file(file).map_err(unscheduled)?;
    Ok(Some(format!("removed {file} (the timer starts runs now)")))
}

/// Writes the cron file, EXE's run at a time that SEED picks, for DAEMON
/// (`USER_FIELD`: see `Scheduler::Cron`), and looks whether a cron daemon
/// still runs to read it.  The lines said.
fn write_cron_file(
    exe: &str,
    seed: u32,
    daemon: &str,
    user_field: bool,
) -> Result<Vec<String>, Stop> {
    // autorewritten
    let file = schedule::CRON_FILE;
    let (minute, hour) = schedule::cron_time(seed);
    let logger = ["/usr/bin/logger", "/bin/logger"]
        .into_iter()
        .find(|p| Path::new(p).is_file());
    let text = schedule::cron_file(exe, minute, hour, user_field, logger);
    put(Path::new(file), &text).map_err(unscheduled)?;
    if schedule::cron_reader(&processes()).is_none() {
        return Err(unscheduled(format!(
            "{file} was written, but {daemon} is no longer running"
        )));
    }

    let mut said = Vec::new();
    if logger.is_none() {
        said.push(
            "no logger here: the cron job's own output goes nowhere \
             (each run's log is in /var/log/backotter)"
                .to_string(),
        );
    }
    if !user_field {
        said.push(format!(
            "{daemon} is dcron: its /etc/cron.d line has no user field (root's); \
             dcron isn't checked by a run of the job here"
        ));
    }
    said.push(format!(
        "wrote {file}: a run daily at {hour:02}:{minute:02}, started by {daemon} \
         (a day the machine is off at that time has no run)"
    ));
    Ok(said)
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
        // autorewritten
        let exe = exe.display().to_string();
        match s {
            Scheduler::Systemd => {
                start_timer(&exe, stop_s)?;
                // Only now that the timer is live: until then the cron file is
                // all that starts runs.
                let removed = remove_cron_file()?;
                let next = match self.next_run() {
                    Some(time) => format!("next {time}"),
                    None => "next: not known yet".to_string(),
                };
                let active = format!(
                    "{} is active: a run daily, caught up after the machine was off ({next})",
                    schedule::TIMER
                );
                Ok(removed.into_iter().chain([active]).collect())
            }
            Scheduler::Cron { daemon, user_field } => {
                write_cron_file(&exe, seed, daemon, *user_field)
            }
        }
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

#[cfg(test)]
mod tests {
    // These need /proc, and `cat` and `true`.  They write in folders of their
    // own, and only read the rest of the machine, but for a `System`'s end: it
    // removes its folders in /run/bko-backup, if they are there and empty.

    use super::*;
    use bko_holt::testutil::{TempDir, executable};
    use std::fs;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    /// A process of the test's own, ended with it.
    struct Running(Child);

    impl Running {
        /// It as `processes` lists it: its number, its name and its program.
        fn listed(&self) -> (u32, String, String) {
            let mut all = processes().into_iter();
            all.find(|(pid, ..)| *pid == self.0.id()).unwrap()
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Whether a daemon is told as dcron that runs PROGRAM, the bytes of
    /// `cat` with or without more at their end, from a file that is gone
    /// since, as after an upgrade.
    fn told_as_dcron(program: &[u8]) -> bool {
        // autorewritten
        let t = TempDir::new("bkob-setup-deleted");
        let file = t.path().join("daemon");
        fs::write(&file, program).unwrap();
        executable(&file);
        // Named `cat` to itself, for one that is many tools in one file.
        let mut cat = Command::new(&file);
        cat.arg0("cat").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut running = Running(cat.spawn().unwrap());
        fs::remove_file(&file).unwrap();
        // A program just started can still have its parent's name.  Once it
        // gives back what it is given, it has its own.
        let Child { stdin, stdout, .. } = &mut running.0;
        stdin.as_mut().unwrap().write_all(b".").unwrap();
        stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();

        let (pid, comm, exe) = running.listed();
        assert_eq!(comm, "daemon");
        assert!(exe.ends_with("/daemon (deleted)"), "{exe}");
        // From here on as if it had a cron daemon's name.
        let shown = format!("crond ({exe})");
        let found = schedule::cron_reader(&[(pid, "crond".into(), exe)]);
        assert_eq!(found, Some((shown, pid)));
        runs_dcron(pid)
    }

    #[test]
    fn dcron_whose_file_is_gone() {
        let cat = fs::read(tool::which("cat").unwrap()).unwrap();
        let marked = [&cat[..], b"\0dillon's cron daemon\0"].concat();
        assert!(told_as_dcron(&marked));
        // Not without the mark, but where `cat` is busybox, whose own bytes
        // have one.
        assert_eq!(told_as_dcron(&cat), schedule::is_dcron(&cat));
        // One that can't be read: there is no process 0.
        assert!(!runs_dcron(0));
    }

    /// One whose program can't be told, here as it has ended and only its
    /// parent hasn't asked yet, is listed all the same.
    #[test]
    fn a_process_without_a_program() {
        let child = Command::new("true").stdout(Stdio::piped()).spawn();
        let mut ended = Running(child.unwrap());
        // Its output is closed after its program is let go.
        let mut out = ended.0.stdout.take().unwrap();
        out.read_to_end(&mut Vec::new()).unwrap();
        assert_eq!(ended.listed().2, "");
    }

    #[test]
    fn files_put() {
        // autorewritten
        let t = TempDir::new("bkob-setup-put");
        let at = |name: &str| t.path().join(name);
        let (job, new, other) = (at("job"), at(".job.bko-new"), at("other"));
        let mode = |p: &Path| fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777;
        fs::write(&other, "another's").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o400)).unwrap();
        let put_there = || {
            put(&job, "ours\n").unwrap();
            assert!(!job.is_symlink());
            assert_eq!(fs::read_to_string(&job).unwrap(), "ours\n");
            assert_eq!(fs::read_to_string(&other).unwrap(), "another's");
            assert_eq!((mode(&job), mode(&other)), (0o644, 0o400));
        };
        put_there();
        // Another's file at both names, by a link, then as a second name of
        // it: replaced, not written through.
        let links: [fn(&Path, &Path) -> std::io::Result<()>; 2] =
            [|to, p| symlink(to, p), |to, p| fs::hard_link(to, p)];
        for link in links {
            fs::remove_file(&job).unwrap();
            for p in [&job, &new] {
                link(&other, p).unwrap();
            }
            put_there();
        }

        // A folder in the file's place, no folder to put it in, no name for it.
        fs::create_dir(at("folder")).unwrap();
        for p in [at("folder"), at("none/job")] {
            let why = put(&p, "ours\n").unwrap_err();
            let start = format!("can't write {}: ", p.display());
            assert!(why.starts_with(&start), "{why}");
        }
        assert_eq!(put(Path::new(""), "").unwrap_err(), " has no folder");
        let unnamed = t.path().join(std::ffi::OsStr::from_bytes(b"\xff"));
        let why = put(&unnamed, "").unwrap_err();
        assert_eq!(why, format!("{} names no file", unnamed.display()));

        // Nothing half made is left, whatever happened.
        let left = fs::read_dir(t.path()).unwrap();
        let mut left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["folder", "job", "other"]);
    }

    #[test]
    fn this_machine() {
        // autorewritten
        let mut h = System::default();
        let (exe, bytes) = h.running().unwrap();
        assert_eq!(exe, std::env::current_exe().unwrap());
        assert!(bytes == fs::read(SELF_EXE).unwrap());

        let links = h.links().unwrap();
        assert_eq!(links.sbin, Path::new("/usr/local/sbin"));
        assert_eq!(links.bin, Path::new("/usr/local/bin"));

        // Three alike: once in 2^64 times.
        let drawn = [(); 3].map(|()| h.random());
        assert!(drawn.iter().any(|bytes| *bytes != drawn[0]), "{drawn:?}");

        // systemd's timer comes first, whatever cron daemon runs.
        let found = h.scheduler();
        assert_eq!(matches!(found, Ok(Scheduler::Systemd)), systemd_runs());
        if let Err(stop) = found {
            assert_eq!((stop.exit, stop.code), (Exit::Refused, "no_scheduler"));
        }
    }

    #[test]
    fn types_at_mounts() {
        // autorewritten
        let h = System::default();
        assert_eq!(h.fs_type(Path::new("/proc")).as_deref(), Some("proc"));
        // Only what is mounted itself has a type, not what lies in it.
        assert_eq!(h.fs_type(Path::new("/proc/self")), None);

        // Where this machine has them: a mount of only a part of a file system
        // has none, and of two whole ones at a place the last counts.
        let table = || crate::ns::read_lossy("/proc/thread-self/mountinfo").unwrap();
        let before = table();
        let mounts = bko_holt::mounts::parse_mountinfo(&before);
        let counts = |at: &str| {
            let last = mounts.iter().rfind(|m| m.target == at && m.root == "/");
            last.map(|m| m.fstype.clone())
        };
        for m in &mounts {
            let want = counts(&m.target);
            if want.as_ref() != Some(&m.fstype) {
                let told = h.fs_type(Path::new(&m.target));
                // Unless something was mounted or unmounted meanwhile.
                assert!(told == want || table() != before, "{m:?}: {told:?}");
            }
        }
    }
}
