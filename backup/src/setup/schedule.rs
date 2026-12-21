//! How runs are started (docs/design/bko-backup.md, "CLI" and Setup step
//! 11): a systemd timer, or a cron file where there is no systemd, each
//! checked live before setup says it is set up.  The texts and the checks'
//! readings are here; the host writes the files and runs the commands.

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
    /// A cron daemon that reads `/etc/cron.d` is running (its name).
    Cron(String),
}

/// The service: one run, never prompting, at low priority.  Exit 4 (a
/// drive not plugged in, a busy system) is no failure: the timer tries
/// again, and the journal says why.
pub fn service_unit(exe: &str) -> String {
    format!(
        "\
# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).
[Unit]
Description=BackOtter backup of this system (bko-backup run)
Wants=network-online.target
After=network-online.target local-fs.target

[Service]
Type=oneshot
ExecStart={exe} run
Nice=10
IOSchedulingClass=idle
SuccessExitStatus=4
"
    )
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
/// as the timer's delay spreads runs), as root, its output to the
/// journal's or syslog's `logger` when there is one (the run keeps its
/// own log either way).
pub fn cron_file(exe: &str, minute: u32, hour: u32) -> String {
    format!(
        "\
# Written by bko-backup setup; setup writes it again (docs/design/bko-backup.md).
SHELL=/bin/sh
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
{minute} {hour} * * * root {exe} run >/dev/null 2>&1
"
    )
}

/// The time of day a cron file's line runs at, from SEED (random bytes):
/// a minute and an hour.
pub fn cron_time(seed: u32) -> (u32, u32) {
    (seed % 60, (seed / 60) % 24)
}

/// The cron daemon that reads `/etc/cron.d`, among PROCS (each process's
/// name, `comm`, and the file it runs, `/proc/PID/exe`): Debian's and
/// Vixie's `cron`, cronie's and dcron's `crond`; busybox's crond reads only
/// its crontabs folder, so not it.
pub fn cron_reader(procs: &[(String, String)]) -> Option<String> {
    procs
        .iter()
        .find(|(comm, exe)| {
            matches!(comm.as_str(), "cron" | "crond")
                && !exe.rsplit('/').next().unwrap_or("").starts_with("busybox")
        })
        .map(|(comm, exe)| format!("{comm} ({exe})"))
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
        let s = service_unit("/usr/local/sbin/bko-backup");
        assert!(s.contains("ExecStart=/usr/local/sbin/bko-backup run\n"));
        for want in [
            "Type=oneshot",
            "Nice=10",
            "IOSchedulingClass=idle",
            "SuccessExitStatus=4",
        ] {
            assert!(s.contains(want), "{want}");
        }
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
        let c = cron_file("/usr/local/sbin/bko-backup", 7, 3);
        assert!(c.contains("\n7 3 * * * root /usr/local/sbin/bko-backup run >/dev/null 2>&1\n"));
        assert_eq!(cron_time(0), (0, 0));
        assert_eq!(cron_time(61), (1, 1));
        let (m, h) = cron_time(u32::MAX);
        assert!(m < 60 && h < 24);
        let p = |c: &str, e: &str| (c.to_string(), e.to_string());
        assert_eq!(
            cron_reader(&[p("sshd", "/usr/sbin/sshd"), p("crond", "/usr/sbin/crond")]),
            Some("crond (/usr/sbin/crond)".into())
        );
        assert_eq!(
            cron_reader(&[p("cron", "/usr/sbin/cron")]).as_deref(),
            Some("cron (/usr/sbin/cron)")
        );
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
