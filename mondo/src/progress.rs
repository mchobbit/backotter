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
