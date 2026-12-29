//! How runs are started (docs/design/bko-backup.md, "CLI" and Setup step
//! 11): a systemd timer, or a cron file where there is no systemd, each
//! checked live before setup says it is set up.  The texts and the checks'
//! readings are here; the host writes the files and runs the commands.

use std::fmt::Write as _;

/// Where the units and the cron file go.
pub const UNIT_DIR: &str = "/etc/systemd/system";
pub const TIMER: &str = "bko-backup.timer";
pub const SERVICE: &str = "bko-backup.service";
pub const CRON_FILE: &str = "/etc/cron.d/bko-backup";

/// What starts runs on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scheduler {
    /// systemd is the init (`/run/systemd/system`): the timer.
    Systemd,
    /// A cron daemon that reads `/etc/cron.d` is running: how it is shown,
    /// and whether its lines there name the user (cronie's, Debian's and
    /// Vixie's do; dcron's run as root and have no such field).
    Cron { daemon: String, user_field: bool },
}

/// The service: one run, never prompting, at low priority.  Exit 4 (a
/// drive not plugged in, a busy system) is no failure: the timer tries
/// again, and the journal says why.  Stopped (`systemctl stop`, a
/// shutdown) as Run step 0 says: the SIGTERM to bko-backup only
/// (`KillMode=mixed`; its stop flag stops a `pre`'s group and rustic-bko,
/// and the `post`s owed then run, a lock still held by its holder), the
/// SIGKILL to what is left once it ends, or `STOP_S` seconds after the
/// SIGTERM (`stop_timeout_s`: room for every `post`).
///
/// EXE is started through env: `SELinux` labels a file in /usr/local/lib
/// as a library (`lib_t`), and a unit that starts one directly stays in
/// systemd's own domain (`init_t`), which may not use the disks or the
/// backup drive.  env has a program's label.  It replaces itself with EXE,
/// so the main process is bko-backup, as `KillMode=mixed` needs.  Without
/// `SyslogIdentifier` the journal would name the lines `env`.
pub fn service_unit(exe: &str, stop_s: u64) -> String {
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

/// The way out of a run stopped without its hooks: rustic-bko stopped,
/// the tree and the snapshots released, the result written (systemd's
/// default stop timeout).
pub const STOP_BASE_S: u64 = 90;

/// The service's stop timeout for HOOKS: `STOP_BASE_S`, a running `pre`'s
/// stop (`exec::GRACE`), and each `post`'s own timeout and grace (a stopped
/// run still runs every `post` owed, one after another).  Setup writes it
/// from config.json's hooks: hooks changed by hand need setup again.
pub fn stop_timeout_s(hooks: &[crate::config::Hook]) -> u64 {
    let grace = crate::hook::exec::GRACE.as_secs();
    let pre = if hooks.iter().any(|h| h.pre.is_some()) {
        grace
    } else {
        0
    };
    hooks
        .iter()
        .filter(|h| h.post.is_some())
        .map(|h| h.timeout_s + grace)
        .fold(STOP_BASE_S + pre, u64::saturating_add)
}

/// The timer: daily, caught up after the machine was off, spread over an
/// hour.
pub fn timer_unit() -> String {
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

/// The cron file: daily at MINUTE past HOUR (chosen at random by setup,
/// as the timer's delay spreads runs), as root (`USER_FIELD`: the line
/// names it, as cronie's and Debian's cron read /etc/cron.d; dcron's
/// lines have no user field and set no variables), its output to LOGGER
/// (`logger -t bko-backup`, the journal's or syslog's) when there is one,
/// else nowhere (the run keeps its own log either way).
pub fn cron_file(
    exe: &str,
    minute: u32,
    hour: u32,
    user_field: bool,
    logger: Option<&str>,
) -> String {
    let out = logger.map_or_else(
        || ">/dev/null 2>&1".to_string(),
        |l| format!("2>&1 | {l} -t bko-backup"),
    );
    let mut s = String::from(
        "# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).\n",
    );
    if user_field {
        s.push_str(
            "SHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n",
        );
        let _ = writeln!(s, "{minute} {hour} * * * root {exe} run {out}");
    } else {
        let _ = writeln!(s, "{minute} {hour} * * * {exe} run {out}");
    }
    s
}

/// The minute and hour of the cron file TEXT's line, as `cron_file`
/// writes it (with a user field or without).
pub fn cron_line_time(text: &str) -> Option<(String, String)> {
    let line = text
        .lines()
        .find(|l| !l.starts_with('#') && l.contains(" run ") && l.contains("bko-backup"))?;
    let mut words = line.split_whitespace();
    Some((words.next()?.to_string(), words.next()?.to_string()))
}

/// Whether PROGRAM (a cron daemon's file) is dcron's crond, whose
/// /etc/cron.d lines have no user field: its log line names it ("dillon's
/// cron daemon"), and only it signals itself through `cron.update`.
pub fn is_dcron(program: &[u8]) -> bool {
    let has = |n: &[u8]| program.windows(n.len()).any(|w| w == n);
    has(b"dillon's cron daemon") || has(b"cron.update")
}

/// The time of day a cron file's line runs at, from SEED (random bytes):
/// a minute and an hour.
pub fn cron_time(seed: u32) -> (u32, u32) {
    (seed % 60, (seed / 60) % 24)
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
