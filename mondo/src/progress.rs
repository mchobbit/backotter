//! Progress lines on stderr: one at each step, and one now and then within
//! a long one.

use std::time::{Duration, Instant};

/// How old the last line is before the same step gets another.
pub const EVERY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Progress {
    /// What runs, for the start of each line: `unpack`, `check` or
    /// `unpack: counting`.
    pub command: &'static str,
    /// The bytes of all the sets and slices.
    pub total: u64,
    /// When the last line was printed.
    pub last: Option<Instant>,
}

impl Progress {
    pub fn new(command: &'static str, total: u64) -> Self {
        Self {
            command,
            total,
            last: None,
        }
    }

    /// WHAT is being done, DONE of `total` bytes read: a line now if WHAT is
    /// NEW, or if the last line is `EVERY` old.
    pub fn at(&mut self, what: &str, done: u64, new: bool) {
        if new || self.last.is_none_or(|t| t.elapsed() >= EVERY) {
            self.last = Some(Instant::now());
            eprintln!(
                "bko-mondo {}: {}%, {what}",
                self.command,
                self.percent(done)
            );
        }
    }

    /// DONE as a percentage of `total`: never over 100, and 100 where there
    /// is nothing to read.
    fn percent(&self, done: u64) -> u64 {
        if self.total == 0 {
            return 100;
        }
        done.min(self.total).saturating_mul(100) / self.total
    }
}

#[cfg(test)]
mod tests {
    use super::{EVERY, Progress};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// A time that is never `EVERY` ago, however slow the machine is.
    fn just_now() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    #[test]
    fn a_line_comes_for_a_new_step_or_after_two_seconds() {
        // autorewritten
        assert_eq!(EVERY, Duration::from_secs(2));
        let mut p = Progress::new("test", 1);
        assert_eq!(p.last, None);
        p.at("the first line needs no new step", 0, false);
        assert!(p.last.is_some());

        let recent = Some(just_now());
        p.last = recent;
        p.at("the same step", 0, false);
        assert_eq!(p.last, recent);
        p.at("a new step", 0, true);
        assert!(p.last < recent);

        let old = Instant::now().checked_sub(Duration::from_secs(2));
        assert!(old.is_some());
        p.last = old;
        p.at("the same step", 0, false);
        assert!(p.last > old);
    }

    /// The media say how long their files are, and a sparse one can be of any
    /// length: no panic for that.
    #[test]
    fn no_size_is_too_big() {
        Progress::new("check", u64::MAX).at("set 1", u64::MAX, true);
    }

    /// The lines go to stderr itself, so this program runs once more, for
    /// this test alone, and its stderr is read.
    #[test]
    fn a_line_has_the_command_the_whole_percent_and_the_step() {
        // autorewritten
        const INSIDE: &str = "BKO_MONDO_PROGRESS_LINES";
        if std::env::var_os(INSIDE).is_some() {
            let mut p = Progress::new("unpack", 200);
            p.at("nothing yet", 0, true);
            p.at("rounded down", 199, true);
            p.at("all", 200, true);
            p.at("more than there is", 500, true);
            p.last = Some(just_now());
            p.at("too soon", 200, false);
            Progress::new("check", 0).at("an empty backup", 0, true);
            return;
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("progress::tests::a_line_has_the_command_the_whole_percent_and_the_step")
            .env(INSIDE, "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            "bko-mondo unpack: 0%, nothing yet\n\
             bko-mondo unpack: 99%, rounded down\n\
             bko-mondo unpack: 100%, all\n\
             bko-mondo unpack: 100%, more than there is\n\
             bko-mondo check: 100%, an empty backup\n"
        );
    }
}
