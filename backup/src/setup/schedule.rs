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

/// Whether PROGRAM (a cron daemon's file) is dcron's crond, whose
/// /etc/cron.d lines have no user field: its log line names it ("dillon's
/// cron daemon"), and only it signals itself through `cron.update`.
pub fn is_dcron(program: &[u8]) -> bool {
    let has = |n: &[u8]| program.windows(n.len()).any(|w| w == n);
    has(b"dillon's cron daemon") || has(b"cron.update")
}

/// The cron daemon that reads `/etc/cron.d`, among PROCS (each process's
/// name, `comm`, and the file it runs, `/proc/PID/exe`): Debian's and
/// Vixie's `cron`, cronie's and dcron's `crond`, which Void names
/// `cronie-crond` and `dcrond`; busybox's crond reads only its crontabs
/// folder, so not it.  How it is shown, and its program.
pub fn cron_reader(procs: &[(String, String)]) -> Option<(String, String)> {
    procs
        .iter()
        .find(|(comm, exe)| {
            matches!(comm.as_str(), "cron" | "crond" | "cronie-crond" | "dcrond")
                && !exe.rsplit('/').next().unwrap_or("").starts_with("busybox")
        })
        .map(|(comm, exe)| (format!("{comm} ({exe})"), exe.clone()))
}

/// Whether `systemctl list-timers --all --no-legend bko-backup.timer`'s
/// OUT lists the timer.
pub fn timer_listed(out: &str) -> bool {
    out.lines()
        .any(|l| l.split_whitespace().any(|w| w == TIMER))
}

/// The next run as `systemctl show -p NextElapseUSecRealtime --value`
/// gives it (empty or `n/a` when none), for `status`.
pub fn next_elapse(out: &str) -> Option<String> {
    let t = out.trim();
    (!t.is_empty() && t != "n/a" && t != "0").then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        let s = service_unit("/usr/local/sbin/bko-backup", 700);
        for want in [
            "\nExecStart=/usr/bin/env /usr/local/sbin/bko-backup run\n",
            "\nSyslogIdentifier=bko-backup\n",
            "Type=oneshot",
            "Nice=10",
            "IOSchedulingClass=idle",
            "SuccessExitStatus=4",
            "\nKillMode=mixed\n",
            "\nTimeoutStopSec=700\n",
            "\nLimitCORE=0\n",
        ] {
            assert!(s.contains(want), "{want}");
        }
        let starts = |s: &str| s.lines().filter(|l| l.starts_with("ExecStart=")).count();
        assert_eq!(starts(&s), 1);
        let p = service_unit("/usr/libexec/backotter/bko-backup", 90);
        assert!(p.contains("\nExecStart=/usr/bin/env /usr/libexec/backotter/bko-backup run\n"));
        assert_eq!(starts(&p), 1);
        let hook = |pre: bool, post: bool, t: u64| crate::config::Hook {
            name: "h".into(),
            pre: pre.then(|| vec!["/bin/true".to_string()]),
            post: post.then(|| vec!["/bin/true".to_string()]),
            covers: Vec::new(),
            timeout_s: t,
            on_fail: crate::config::OnFail::Fail,
        };
        assert_eq!(stop_timeout_s(&[]), STOP_BASE_S);
        assert_eq!(stop_timeout_s(&[hook(true, false, 3600)]), STOP_BASE_S + 10);
        assert_eq!(
            stop_timeout_s(&[hook(true, true, 600), hook(false, true, 3600)]),
            STOP_BASE_S + 10 + 610 + 3610
        );
        let t = timer_unit();
        for want in [
            "OnCalendar=daily",
            "Persistent=true",
            "RandomizedDelaySec=1h",
            "WantedBy=timers.target",
        ] {
            assert!(t.contains(want), "{want}");
        }
    }

    #[test]
    fn cron() {
        let exe = "/usr/local/lib/backotter/bko-backup";
        let c = cron_file(exe, 7, 3, true, None);
        assert!(
            c.contains(&format!("\n7 3 * * * root {exe} run >/dev/null 2>&1\n")),
            "{c}"
        );
        assert!(c.contains("\nSHELL=/bin/sh\n"));
        assert_eq!(cron_line_time(&c), Some(("7".into(), "3".into())));
        let c = cron_file(exe, 59, 23, false, Some("/usr/bin/logger"));
        assert!(
            c.contains(&format!(
                "\n59 23 * * * {exe} run 2>&1 | /usr/bin/logger -t bko-backup\n"
            )),
            "{c}"
        );
        assert!(!c.contains("SHELL=") && !c.contains(" root "), "{c}");
        assert_eq!(cron_line_time(&c), Some(("59".into(), "23".into())));
        assert!(is_dcron(b"..crond 4.5 dillon's cron daemon, started.."));
        assert!(is_dcron(b"..cron.update.."));
        assert!(!is_dcron(b"..cronie /etc/cron.d SYSCRONTAB.."));
        assert_eq!(cron_time(0), (0, 0));
        assert_eq!(cron_time(61), (1, 1));
        let (m, h) = cron_time(u32::MAX);
        assert!(m < 60 && h < 24);
        let p = |c: &str, e: &str| (c.to_string(), e.to_string());
        assert_eq!(
            cron_reader(&[p("sshd", "/usr/sbin/sshd"), p("crond", "/usr/sbin/crond")]),
            Some(("crond (/usr/sbin/crond)".into(), "/usr/sbin/crond".into()))
        );
        assert_eq!(
            cron_reader(&[p("cron", "/usr/sbin/cron")]).map(|c| c.0),
            Some("cron (/usr/sbin/cron)".into())
        );
        for void in ["cronie-crond", "dcrond"] {
            assert_eq!(
                cron_reader(&[p(void, &format!("/usr/bin/{void}"))]).map(|c| c.0),
                Some(format!("{void} (/usr/bin/{void})"))
            );
        }
        assert_eq!(cron_reader(&[p("crond", "/bin/busybox")]), None);
        assert_eq!(cron_reader(&[p("crond", "/bin/busybox.static")]), None);
        assert_eq!(cron_reader(&[]), None);
    }

    #[test]
    fn systemctl_readings() {
        assert!(timer_listed(
            "Mon 2026-12-21 00:23:11 UTC 5h left - - bko-backup.timer bko-backup.service\n"
        ));
        assert!(!timer_listed("0 timers listed.\n"));
        assert!(!timer_listed(""));
        assert_eq!(next_elapse("n/a\n"), None);
        assert_eq!(next_elapse("\n"), None);
        assert_eq!(
            next_elapse("Tue 2026-12-22 00:41:07 UTC\n").as_deref(),
            Some("Tue 2026-12-22 00:41:07 UTC")
        );
    }
}
