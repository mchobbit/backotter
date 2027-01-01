//! What starts the daily run (docs/design/bko-backup.md, "CLI" and Setup
//! step 11): a systemd timer, or a cron file where systemd isn't the init.
//! Only texts here: those setup writes, and the reading of what tells it
//! that the timer or a cron daemon is live.  live.rs writes the files and
//! runs the commands.
//!
//! `testvm/test2/tests/test_backup_package_scripts.py` takes the service, the
//! two cron lines, `UNIT_DIR` and `CRON_FILE` out of this source by pattern:
//! change how they are written here only together with it.

use std::fmt::Write as _;

/// The folder of `TIMER` and `SERVICE`.
pub const UNIT_DIR: &str = "/etc/systemd/system";
/// It names no service, so systemd starts the one of the same name, `SERVICE`.
pub const TIMER: &str = "bko-backup.timer";
pub const SERVICE: &str = "bko-backup.service";
/// Without a dot: Debian's cron passes over a name with one.
pub const CRON_FILE: &str = "/etc/cron.d/bko-backup";

/// What starts runs on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scheduler {
    /// systemd is the init (`/run/systemd/system` is there): the timer.
    Systemd,
    /// A cron daemon that reads `/etc/cron.d` is running.
    Cron {
        /// The daemon as messages name it (`cron_reader`).
        daemon: String,
        /// Whether its lines in `/etc/cron.d` name the user: cronie's,
        /// Debian's and Vixie's do; dcron's have no such field and run as
        /// root.
        user_field: bool,
    },
}

/// The service: one run of EXE, which never prompts, at low priority.
///
/// - `SuccessExitStatus=4`: a run put off (a drive not plugged in, a busy
///   system) is no failure.  The journal says why, and the timer's next run,
///   a day later, tries again.
/// - `KillMode=mixed`: a stop (`systemctl stop`, a shutdown) sends SIGTERM
///   to bko-backup only, which stops a running `pre` and rustic-bko and then
///   runs the `post`s owed: a process that holds a lock for a hook has to
///   live until then.  What is left when bko-backup ends, or `STOP_S`
///   seconds after the SIGTERM (`stop_timeout_s`), gets SIGKILL.
/// - `/usr/bin/env`: `SELinux` labels a file in /usr/local/lib as a library
///   (`lib_t`), and a program systemd starts from there stays in systemd's
///   own domain (`init_t`), which may not use the disks or the backup drive.
///   env has a program's label.  It replaces itself with EXE, so bko-backup
///   is still the main process, the one `KillMode=mixed` signals.
/// - `SyslogIdentifier`: without it the journal would name the lines `env`.
/// - `LimitCORE=0`: no core dump, as the run has passwords in memory.
pub fn service_unit(exe: &str, stop_s: u64) -> String {
    // autorewritten
    // DECISION(unit-through-env): the unit starts bko-backup through /usr/bin/env, on every
    // system and from both folders, and sets no SELinux label or rule.
    // Alternative: a label with a policy rule, or another folder for the tarball's bundle.
    // Default, not asked.
    format!(
        "\
# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).
[Unit]
Description=BackOtter backup of this system (bko-backup run)
Wants=network-online.target
After=network-online.target local-fs.target

[Service]
Type=oneshot
# Through env: started straight from /usr/local/lib, SELinux would keep the run
# in systemd's own domain (init_t) and refuse it the disks and the backup drive.
ExecStart=/usr/bin/env {exe} run
SyslogIdentifier=bko-backup
Nice=10
IOSchedulingClass=idle
SuccessExitStatus=4
KillMode=mixed
TimeoutStopSec={stop_s}
LimitCORE=0
"
    )
}

/// The seconds a stopped run gets for all but its hooks: to stop rustic-bko,
/// release the tree and the snapshots and write the result.
pub const STOP_BASE_S: u64 = 90;

/// The service's stop timeout for HOOKS, in seconds: `STOP_BASE_S`, the
/// grace of the one `pre` that may be running, and the timeout and grace of
/// every `post`, since a stopped run still runs all those owed, one after
/// another.  Setup writes it from config.json's hooks: after a change there
/// by hand, setup must run again.
pub fn stop_timeout_s(hooks: &[crate::config::Hook]) -> u64 {
    let grace = crate::hook::exec::GRACE.as_secs();
    let has_pre = hooks.iter().any(|h| h.pre.is_some());
    let pre = if has_pre { grace } else { 0 };
    hooks
        .iter()
        .filter(|h| h.post.is_some())
        .map(|h| h.timeout_s + grace)
        .fold(STOP_BASE_S + pre, u64::saturating_add)
}

/// The timer: a run daily, at a random moment of the hour after midnight, or
/// caught up once the machine is on again.
pub fn timer_unit() -> String {
    // autorewritten
    "\
# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).
[Unit]
Description=Daily BackOtter backup of this system

[Timer]
OnCalendar=daily
Persistent=true
RandomizedDelaySec=1h

[Install]
WantedBy=timers.target
"
    .to_string()
}

/// The cron file: EXE run daily at MINUTE past HOUR, as root.
///
/// With `USER_FIELD` the line names root, as cronie, Debian's cron and Vixie's
/// want it in /etc/cron.d.  Without, it is for dcron, whose lines there have
/// no such field, and which knows no lines that set variables.
///
/// The output goes to LOGGER (a path; it writes to the journal or syslog), or
/// nowhere when there is none: the run keeps a log of its own either way.
pub fn cron_file(
    exe: &str,
    minute: u32,
    hour: u32,
    user_field: bool,
    logger: Option<&str>,
) -> String {
    // autorewritten
    let out = match logger {
        Some(logger) => format!("2>&1 | {logger} -t bko-backup"),
        None => ">/dev/null 2>&1".to_string(),
    };
    let mut s = String::from(
        "# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).\n",
    );
    // `schedule_texts` in testvm/test2/tests/test_backup_package_scripts.py finds both lines in
    // the source, by their `writeln!`: the one with the user comes first.
    if user_field {
        s.push_str("SHELL=/bin/sh\n");
        s.push_str("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n");
        let _ = writeln!(s, "{minute} {hour} * * * root {exe} run {out}");
    } else {
        let _ = writeln!(s, "{minute} {hour} * * * {exe} run {out}");
    }
    s
}

/// The minute and the hour, as written, of the line that starts the run in
/// TEXT, a file that `cron_file` made: its line's first two fields, with a
/// user field or without.
pub fn cron_line_time(text: &str) -> Option<(String, String)> {
    let line = text
        .lines()
        .find(|l| !l.starts_with('#') && l.contains(" run ") && l.contains("bko-backup"))?;
    let mut fields = line.split_whitespace().map(str::to_string);
    Some((fields.next()?, fields.next()?))
}

/// The minute and the hour for a cron file, from SEED (random bytes): any time
/// of the day, to spread the runs of many machines, as the timer's delay does.
pub fn cron_time(seed: u32) -> (u32, u32) {
    (seed % 60, (seed / 60) % 24)
}

/// The first cron daemon that reads `/etc/cron.d` among PROCS (each
/// process's number, its name, `/proc/PID/comm`, and its program,
/// `/proc/PID/exe`, empty when that can't be read): how it is shown, and its
/// number.
///
/// Debian's and Vixie's is `cron`; cronie's and dcron's are `crond`, on Void
/// `cronie-crond` and `dcrond`.  busybox's is `crond` too, but reads only its
/// crontabs folder: only its program's name tells it.
pub fn cron_reader(procs: &[(u32, String, String)]) -> Option<(String, u32)> {
    // autorewritten
    let is_cron = |comm: &str| matches!(comm, "cron" | "crond" | "cronie-crond" | "dcrond");
    let mut crons = procs.iter().filter(|(_, comm, _)| is_cron(comm));
    let (pid, comm, exe) = crons.find(|(.., exe)| {
        let file = exe.rsplit('/').next().unwrap_or_default();
        !file.starts_with("busybox")
    })?;
    Some((format!("{comm} ({exe})"), *pid))
}

/// Whether PROGRAM, the bytes of a cron daemon that `cron_reader` found, is
/// dcron's: its lines in /etc/cron.d have no user field.  It names itself in
/// a log line ("dillon's cron daemon") and signals itself through
/// `cron.update`.  (busybox has that text too, but `cron_reader` passes it
/// over.)
pub fn is_dcron(program: &[u8]) -> bool {
    let has = |mark: &[u8]| program.windows(mark.len()).any(|w| w == mark);
    has(b"dillon's cron daemon") || has(b"cron.update")
}

/// Whether OUT, of `systemctl list-timers --all --no-legend` for `TIMER`,
/// lists it: as a word of its own, in whatever column.
pub fn timer_listed(out: &str) -> bool {
    out.split_whitespace().any(|word| word == TIMER)
}

/// When the timer starts the next run, from OUT of `systemctl show -p
/// NextElapseUSecRealtime --value`.  Empty, `n/a` or `0` is taken as none.
pub fn next_elapse(out: &str) -> Option<String> {
    match out.trim() {
        "" | "n/a" | "0" => None,
        time => Some(time.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Hook, OnFail};
    use crate::hook::exec::GRACE;

    const EXE: &str = "/opt/b/bko-backup";
    /// What each file begins with, for the person who opens it.
    const NOTE: &str =
        "# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).\n";

    /// The settings of the unit TEXT, each after its section's name.
    fn settings(text: &str) -> Vec<String> {
        // autorewritten
        assert!(text.starts_with(NOTE) && text.ends_with('\n'), "{text}");
        let (mut section, mut before, mut out) = ("", "", Vec::new());
        for line in text.lines() {
            if line.starts_with('[') {
                assert!(section.is_empty() || before.is_empty(), "{text}");
                section = line;
            } else if !line.is_empty() && !line.starts_with('#') {
                out.push(format!("{section} {line}"));
            }
            before = line;
        }
        out
    }

    #[test]
    fn units() {
        // autorewritten
        let text = service_unit(EXE, 700);
        let want = [
            "[Unit] Description=BackOtter backup of this system (bko-backup run)",
            "[Unit] Wants=network-online.target",
            "[Unit] After=network-online.target local-fs.target", // a repository on a server
            "[Service] Type=oneshot",
            "[Service] ExecStart=/usr/bin/env /opt/b/bko-backup run",
            "[Service] SyslogIdentifier=bko-backup", // else the journal says `env`
            "[Service] Nice=10",
            "[Service] IOSchedulingClass=idle",
            "[Service] SuccessExitStatus=4", // no drive plugged in, or a busy system
            "[Service] KillMode=mixed",      // a lock's holder lives until its `post`
            "[Service] TimeoutStopSec=700",
            "[Service] LimitCORE=0", // passwords are in memory
        ];
        assert_eq!(settings(&text), want);
        // The reason for env stands above it.
        let (above, _) = text.split_once("ExecStart=").unwrap();
        assert!(above.contains("SELinux") && above.contains("init_t"));
        let want = [
            "[Unit] Description=Daily BackOtter backup of this system",
            "[Timer] OnCalendar=daily",
            "[Timer] Persistent=true",
            "[Timer] RandomizedDelaySec=1h",
            "[Install] WantedBy=timers.target",
        ];
        assert_eq!(settings(&timer_unit()), want);
        assert_eq!(UNIT_DIR, "/etc/systemd/system");
        // The timer has no `Unit=`: its name says what it starts.
        assert_eq!((TIMER, SERVICE), ("bko-backup.timer", "bko-backup.service"));
    }

    #[test]
    fn stop_timeout() {
        // autorewritten
        let hook = |pre: bool, post: bool, timeout_s| Hook {
            name: "h".into(),
            pre: pre.then(|| vec!["/bin/true".into()]),
            post: post.then(|| vec!["/bin/true".into()]),
            covers: Vec::new(),
            timeout_s,
            on_fail: OnFail::Fail,
        };
        let grace = GRACE.as_secs();
        assert_eq!((STOP_BASE_S, stop_timeout_s(&[])), (90, 90));
        // A stopped `pre` gets no more than the grace, and only one runs.
        let pres = [hook(true, false, 3600), hook(true, false, 60)];
        assert_eq!(stop_timeout_s(&pres), 90 + grace);
        assert_eq!(stop_timeout_s(&[hook(false, true, 7)]), 90 + 7 + grace);
        let all = [hook(false, true, 7), hook(true, true, 600)];
        assert_eq!(stop_timeout_s(&all), 90 + 7 + 600 + 3 * grace);
        let endless = hook(false, true, u64::MAX - grace);
        assert_eq!(stop_timeout_s(&[endless.clone(), endless]), u64::MAX);
    }

    #[test]
    fn cron_files() {
        // autorewritten
        assert_eq!(CRON_FILE, "/etc/cron.d/bko-backup");
        let body = |user_field, logger| {
            let text = cron_file(EXE, 7, 23, user_field, logger);
            assert_eq!(cron_line_time(&text), Some(("7".into(), "23".into())));
            // cron wants an end on the last line too.
            assert!(text.ends_with('\n'), "{text}");
            text.strip_prefix(NOTE).expect("the note").to_string()
        };
        // Variables count for the lines after them.
        let variables =
            "SHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n";
        // dcron knows none, and would take the user for the command.
        for (user_field, before, user) in [(true, variables, "root "), (false, "", "")] {
            let job = format!("{before}7 23 * * * {user}{EXE} run");
            let quiet = body(user_field, None);
            assert_eq!(quiet, format!("{job} >/dev/null 2>&1\n"));
            let logged = body(user_field, Some("/bin/logger"));
            assert_eq!(logged, format!("{job} 2>&1 | /bin/logger -t bko-backup\n"));
        }
    }

    #[test]
    fn cron_line_times() {
        let time = |text: &str| cron_line_time(text).map(|(m, h)| format!("{m} {h}"));
        let others =
            "# 1 1 * * * bko-backup run x\n2 2 * * * bko-backup rerun x\n3 3 * * * my run x\n";
        let runs = "\t04  5\t* * * bko-backup run x\r\n6 6 * * * bko-backup run x";
        assert_eq!(time(&format!("{others}{runs}")).as_deref(), Some("04 5"));
        assert_eq!((time(others), time("")), (None, None));
    }

    #[test]
    fn cron_times() {
        let times: std::collections::BTreeSet<_> = (0..1440).map(cron_time).collect();
        assert_eq!(times.len(), 1440);
        assert_eq!(times.last(), Some(&(59, 23)));
        assert_eq!((cron_time(61), cron_time(u32::MAX)), ((1, 1), (15, 4)));
    }

    #[test]
    fn dcron() {
        assert!(is_dcron(b"\0crond 4.5 dillon's cron daemon, started\0"));
        assert!(is_dcron(b"cron.update"));
        let near = b"dillon's cron daemo, a cron daemon, cron.updat, cron-update";
        assert!(!is_dcron(near) && !is_dcron(b""));
    }

    #[test]
    fn cron_readers() {
        // autorewritten
        // The processes are numbered from 1.
        let reader = |procs: &[(&str, &str)]| {
            let owned = (1..).zip(procs);
            let owned = owned.map(|(pid, &(comm, exe))| (pid, comm.into(), exe.into()));
            cron_reader(&owned.collect::<Vec<_>>())
        };
        for name in ["cron", "crond", "cronie-crond", "dcrond"] {
            let want = Some((format!("{name} (/sbin/x)"), 2));
            assert_eq!(reader(&[("sh", "/bin/sh"), (name, "/sbin/x")]), want);
        }
        for exe in ["/bin/busybox", "/bin/busybox.static", "busybox"] {
            assert_eq!(reader(&[("crond", exe)]), None, "{exe}");
        }
        for comm in ["crontab", "anacron", ""] {
            assert_eq!(reader(&[(comm, "/sbin/crond")]), None, "{comm}");
        }
        // The first that will do; busybox is told by how its file's name begins.
        let two = [("crond", "/busybox/notbusybox"), ("cron", "/sbin/cron")];
        assert_eq!(reader(&two).unwrap().1, 1);
        // One passed over, or upgraded while it runs, doesn't mislead.
        let upgraded = [
            ("crond", "/bin/busybox (deleted)"),
            ("crond", "/usr/sbin/crond (deleted)"),
        ];
        let want = ("crond (/usr/sbin/crond (deleted))".to_string(), 2);
        assert_eq!(reader(&upgraded), Some(want));
        // One whose program can't be told still counts.
        assert!(reader(&[("cron", "")]).is_some());
    }

    #[test]
    fn systemctl_readings() {
        // autorewritten
        let next = "Tue 2026-12-22 00:41:07 UTC";
        let line = |timer| format!("{next} 5h left - - {timer} bko-backup.service\n");
        assert!(timer_listed(&(line("x.timer") + &line("bko-backup.timer"))));
        for other in ["my-bko-backup.timer", "bko-backup.timer.old", "-"] {
            assert!(!timer_listed(&line(other)), "{other}");
        }
        for none in ["", "\n", "n/a\n", " 0 \n"] {
            assert_eq!(next_elapse(none), None, "{none:?}");
        }
        assert_eq!(next_elapse(&format!(" {next}\n")).as_deref(), Some(next));
    }
}
