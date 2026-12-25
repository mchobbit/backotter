//! Progress lines on stderr: one at each step, and one now and then within
//! a long one.

use std::time::{Duration, Instant};

pub const EVERY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Progress {
    /// `unpack` or `check`, for the start of each line.
    pub command: &'static str,
    /// The bytes of all the sets and slices.
    pub total: u64,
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

    /// WHAT is being done, DONE of `total` bytes read: a line now if the
    /// last one is `EVERY` old, or if WHAT is NEW.
    pub fn at(&mut self, what: &str, done: u64, new: bool) {
        if !new && self.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.last = Some(Instant::now());
        let pct = done
            .min(self.total)
            .saturating_mul(100)
            .checked_div(self.total)
            .unwrap_or(100);
        eprintln!("bko-mondo {}: {pct}%, {what}", self.command);
    }
}
