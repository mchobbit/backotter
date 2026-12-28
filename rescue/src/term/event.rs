//! What the program waits for: keys, a resize, a tick, a signal or a hang
//! up, from one loop around `poll` (docs/design/rescue-tui.md, "Size and
//! resize", "Input and keys", "Restoring the terminal").
//!
//! - Keys come from the decoder; a lone ESC becomes Esc once nothing more
//!   came within the profile's Esc timeout.
//! - The size is read again every 250 ms, also while keys keep coming, so a
//!   resize is noticed without a SIGWINCH handler.
//! - SIGHUP and SIGTERM only set a flag (`ffi::catch_hup_term`); poll then
//!   returns early, and the next call says `Signal`.  The caller returns,
//!   and dropping `Term` puts the terminal back, then gives both signals
//!   their default action again (`tty::give_back_signals`).
//!
//! The source of bytes, time and size is a trait, so all of it is tested
//! without a terminal.

use std::collections::VecDeque;
use std::io::{self, Write as _};
use std::time::Instant;

use super::ffi;
use super::keys::{Decoder, Key};
use super::profile::Profile;
use super::tty::{self, Got, Input, RawMode, Size};

/// How often the size is read again: no wait is longer.
pub const TICK_MS: u64 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A key, and the number of the read it came in: keys of one read
    /// came together (Alt+key, a paste, a fast passphrase), which a
    /// widget may want to know.
    Key(Key, u32),
    /// The terminal has a new size: redraw in full.
    Resize(Size),
    /// The time the caller asked for came.
    Tick,
    /// SIGHUP or SIGTERM: put the terminal back and exit 128 + it.
    Signal(i32),
    /// The terminal hung up (read returned 0, or EIO).
    Hangup,
}

/// Where bytes, the size, the time and signals come from.
pub trait Source {
    /// Wait up to `timeout_ms` for bytes, and read what is there.
    fn read(&mut self, buf: &mut [u8], timeout_ms: u64) -> io::Result<Got>;
    fn size(&mut self) -> Size;
    /// Milliseconds from any fixed start.
    fn now_ms(&mut self) -> u64;
    /// A signal caught since the last call.
    fn signal(&mut self) -> Option<i32>;
}

/// The real terminal: fd 0, TIOCGWINSZ, the monotonic clock, and the
/// flag the signal handler sets.
pub struct TtySource {
    input: Input,
    start: Instant,
}

impl Default for TtySource {
    fn default() -> Self {
        TtySource::new()
    }
}

impl TtySource {
    pub fn new() -> TtySource {
        TtySource {
            input: Input::new(),
            start: Instant::now(),
        }
    }
}

impl Source for TtySource {
    fn read(&mut self, buf: &mut [u8], timeout_ms: u64) -> io::Result<Got> {
        // Never negative: poll would wait for ever.
        let timeout_ms = i32::try_from(timeout_ms).unwrap_or(i32::MAX);
        self.input.read(buf, timeout_ms)
    }

    fn size(&mut self) -> Size {
        tty::size()
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn signal(&mut self) -> Option<i32> {
        ffi::take_signal()
    }
}

/// The loop, and what it keeps from one event to the next.
pub struct Events<S: Source> {
    src: S,
    /// The size at the last look, and when to look again.
    size: Size,
    size_due: u64,
    dec: Decoder,
    /// When the last byte of a half-read sequence came.
    pending_at: Option<u64>,
    /// The number of the last read.
    reads: u32,
    /// Where the decoder puts its keys; empty between calls.
    keys: Vec<Key>,
    /// The keys still to be returned, as events.
    queue: VecDeque<Event>,
    hung_up: bool,
    /// How long a lone ESC waits for more; a change counts at once.
    pub esc_ms: u64,
}

impl<S: Source> Events<S> {
    pub fn new(mut src: S, esc_ms: u64) -> Events<S> {
        // autorewritten
        let size = src.size();
        let size_due = src.now_ms().saturating_add(TICK_MS);
        Events {
            src,
            size,
            size_due,
            dec: Decoder::new(),
            pending_at: None,
            reads: 0,
            keys: Vec::new(),
            queue: VecDeque::new(),
            hung_up: false,
            esc_ms,
        }
    }

    /// The size the terminal had at the last look.
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn now_ms(&mut self) -> u64 {
        self.src.now_ms()
    }

    /// Whether keys are waiting already: a caller can leave drawing until
    /// they are all handled.
    pub fn queued(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn source(&mut self) -> &mut S {
        &mut self.src
    }

    /// The next event.  `until` is a time (from `now_ms`) at which to
    /// return `Tick` if nothing else came first; None waits for an event.
    pub fn next(&mut self, until: Option<u64>) -> io::Result<Event> {
        // autorewritten
        let mut buf = [0; 256];
        loop {
            if let Some(sig) = self.src.signal() {
                return Ok(Event::Signal(sig));
            }
            if let Some(key) = self.queue.pop_front() {
                return Ok(key);
            }
            if self.hung_up {
                return Ok(Event::Hangup);
            }

            let now = self.src.now_ms();
            let esc_due = self.pending_at.map(|t| t.saturating_add(self.esc_ms));
            if esc_due.is_some_and(|t| now >= t) {
                // A number of its own: Esc didn't come with any other key.
                self.reads = self.reads.wrapping_add(1);
                self.end_sequence();
                continue;
            }
            if now >= self.size_due {
                self.size_due = now.saturating_add(TICK_MS);
                let size = self.src.size();
                if size != self.size {
                    self.size = size;
                    return Ok(Event::Resize(size));
                }
            }
            if until.is_some_and(|t| now >= t) {
                return Ok(Event::Tick);
            }

            // Wait for whichever is due first.
            let mut wait = self.size_due.saturating_sub(now);
            if let Some(t) = esc_due {
                wait = wait.min(t.saturating_sub(now));
            }
            if let Some(t) = until {
                wait = wait.min(t.saturating_sub(now));
            }
            match self.src.read(&mut buf, wait.max(1))? {
                Got::Bytes(n) => self.take_bytes(&buf[..n.min(buf.len())]),
                // The loop looks at the time, the size and the flag.
                Got::Timeout | Got::Interrupted => {}
                Got::Eof => {
                    self.hung_up = true;
                    // A lone ESC that came last is still Esc.
                    self.end_sequence();
                }
            }
        }
    }

    /// The bytes of one read, as keys in the queue.
    fn take_bytes(&mut self, bytes: &[u8]) {
        self.reads = self.reads.wrapping_add(1);
        for &b in bytes {
            self.dec.feed(b, &mut self.keys);
        }
        self.pending_at = self.dec.pending().then(|| self.src.now_ms());
        self.queue_keys();
    }

    /// Nothing more comes for a half-read sequence: a lone ESC is Esc,
    /// anything else is dropped.
    fn end_sequence(&mut self) {
        self.dec.timeout(&mut self.keys);
        self.pending_at = None;
        self.queue_keys();
    }

    fn queue_keys(&mut self) {
        let keys = self.keys.drain(..);
        self.queue.extend(keys.map(|k| Event::Key(k, self.reads)));
    }
}

/// The terminal in full-screen mode: SIGHUP and SIGTERM caught, raw mode
/// on (put back on drop, on a panic and by `tty::restore`), the events,
/// and stdout.
///
/// Dropping it puts everything back: the terminal first, then the signals'
/// default action, so a SIGTERM or SIGHUP after the full-screen part ends
/// the program again.  A signal the caller took (`Event::Signal`) is its
/// own to exit with, as 128 + it; one that came and wasn't taken is raised
/// again then.  A caller that keeps the signals caught
/// (`tty::keep_signals_caught`: the app, whose session's files are still
/// there) finds it pending instead.
pub struct Term {
    raw: RawMode,
    pub events: Events<TtySource>,
}

impl Term {
    pub fn open(p: &Profile) -> io::Result<Term> {
        // The handlers first: they only set a flag, and a signal between
        // raw mode and them would kill us with the terminal raw.
        if !ffi::catch_hup_term() {
            return Err(io::Error::other("can't catch SIGHUP and SIGTERM"));
        }
        let raw = RawMode::enter(p.lines, p.caps).inspect_err(|_| tty::give_back_signals())?;
        let events = Events::new(TtySource::new(), p.esc_ms);
        Ok(Term { raw, events })
    }

    /// One frame's bytes, in one write.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut out = io::stdout().lock();
        out.write_all(bytes)?;
        out.flush()
    }

    /// The profile changed (`L` or `C`): the screen is reset for it when
    /// the terminal is put back, and its Esc timeout counts from here on.
    pub fn set_profile(&mut self, p: &Profile) {
        self.raw.set_reset(p.lines, p.caps);
        self.events.esc_ms = p.esc_ms;
    }

    pub fn raw(&self) -> &RawMode {
        &self.raw
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        // Not left to `raw`, which drops only after this (and then finds
        // nothing to do): giving the signals back raises one that waits,
        // and it would end the program with the terminal still raw.
        tty::restore();
        tty::give_back_signals();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, fuzz_cases};
    use Key::*;

    /// A terminal that follows a script and logs what it is asked.  Time
    /// moves only as reads wait.
    #[derive(Default)]
    struct Fake {
        now: u64,
        /// What reads find, and from when, in time order.
        input: VecDeque<(u64, Found)>,
        /// The sizes after S80, and from when.
        sizes: Vec<(u64, Size)>,
        signal_at: Option<(u64, i32)>,
        log: Vec<Call>,
    }

    enum Found {
        Bytes(Vec<u8>),
        /// The buffer full of `x`, and this said to be the number read.
        Claim(usize),
        Interrupted,
        Error,
        Eof,
    }

    #[derive(Debug, PartialEq)]
    enum Call {
        Signal,
        Now,
        Size,
        /// The buffer's length and the timeout.
        Read(usize, u64),
    }

    const S80: Size = Size {
        rows: 24,
        cols: 80,
        assumed: false,
    };
    const S100: Size = Size {
        rows: 30,
        cols: 100,
        assumed: false,
    };

    impl Fake {
        fn note(&mut self, call: Call) {
            assert!(self.log.len() < 1_000_000, "going round for ever");
            self.log.push(call);
        }
    }

    impl Source for Fake {
        fn read(&mut self, buf: &mut [u8], timeout_ms: u64) -> io::Result<Got> {
            // autorewritten
            self.note(Call::Read(buf.len(), timeout_ms));
            let end = self.now.saturating_add(timeout_ms);
            if let Some((t, _)) = self.signal_at.filter(|(t, _)| *t <= end) {
                self.now = self.now.max(t);
                return Ok(Got::Interrupted);
            }
            if self.input.front().is_none_or(|(t, _)| *t > end) {
                self.now = end;
                return Ok(Got::Timeout);
            }
            let (t, found) = self.input.pop_front().unwrap();
            self.now = self.now.max(t);
            match found {
                Found::Bytes(mut b) => {
                    let n = b.len().min(buf.len());
                    buf[..n].copy_from_slice(&b[..n]);
                    if n < b.len() {
                        self.input.push_front((t, Found::Bytes(b.split_off(n))));
                    }
                    Ok(Got::Bytes(n))
                }
                Found::Claim(n) => {
                    buf.fill(b'x');
                    Ok(Got::Bytes(n))
                }
                Found::Interrupted => Ok(Got::Interrupted),
                Found::Error => Err(io::Error::other("a bad line")),
                Found::Eof => Ok(Got::Eof),
            }
        }

        fn size(&mut self) -> Size {
            self.note(Call::Size);
            let past = self.sizes.iter().rev().find(|(t, _)| *t <= self.now);
            past.map_or(S80, |(_, s)| *s)
        }

        fn now_ms(&mut self) -> u64 {
            self.note(Call::Now);
            self.now
        }

        fn signal(&mut self) -> Option<i32> {
            self.note(Call::Signal);
            let (_, sig) = self.signal_at.take_if(|(t, _)| *t <= self.now)?;
            Some(sig)
        }
    }

    /// The loop on a fake terminal, with an Esc timeout of 100 ms.
    fn events_of(input: impl IntoIterator<Item = (u64, Found)>) -> Events<Fake> {
        let input = input.into_iter().collect();
        Events::new(
            Fake {
                input,
                ..Fake::default()
            },
            100,
        )
    }

    fn events(input: &[(u64, &[u8])]) -> Events<Fake> {
        events_of(input.iter().map(|(t, b)| (*t, bytes(b))))
    }

    fn bytes(b: &[u8]) -> Found {
        Found::Bytes(b.to_vec())
    }

    /// Every event before `end` ms and when it came, up to a hang-up or a
    /// signal.
    fn all(e: &mut Events<Fake>, end: u64) -> Vec<(u64, Event)> {
        // autorewritten
        let mut v = Vec::new();
        loop {
            let ev = e.next(Some(end)).unwrap();
            if ev == Event::Tick {
                return v;
            }
            v.push((e.source().now, ev));
            if matches!(ev, Event::Hangup | Event::Signal(_)) {
                return v;
            }
        }
    }

    /// The keys among them, each with the number of its read.
    fn numbered(v: &[(u64, Event)]) -> Vec<(Key, u32)> {
        v.iter()
            .filter_map(|(_, e)| match e {
                Event::Key(k, read) => Some((*k, *read)),
                _ => None,
            })
            .collect()
    }

    fn just_keys(v: &[(u64, Event)]) -> Vec<Key> {
        numbered(v).into_iter().map(|(k, _)| k).collect()
    }

    /// What the terminal was asked since the last look at the log.
    fn calls(e: &mut Events<Fake>) -> Vec<Call> {
        std::mem::take(&mut e.source().log)
    }

    /// The timeouts among those calls.
    fn waits(e: &mut Events<Fake>) -> Vec<u64> {
        calls(e)
            .into_iter()
            .filter_map(|c| match c {
                Call::Read(_, wait) => Some(wait),
                _ => None,
            })
            .collect()
    }

    // ---- Esc and sequences

    #[test]
    fn a_lone_esc_waits_for_the_timeout() {
        // At the timeout after the ESC: not before it, and no later.
        let mut e = events(&[(10, b"\x1b")]);
        assert_eq!(all(&mut e, 1000), [(110, Event::Key(Esc, 2))]);
    }

    #[test]
    fn a_sequence_split_across_reads_within_the_timeout_is_one_key() {
        // The timeout counts from the last byte: ESC to A is 140 ms.
        let mut e = events(&[(10, b"\x1b"), (60, b"["), (150, b"A"), (500, b"\x1b[B")]);
        assert_eq!(just_keys(&all(&mut e, 1000)), [Up, Down]);
    }

    #[test]
    fn an_f1_split_across_reads_is_dropped() {
        // autorewritten
        // The Linux console's F1, its bytes read one by one, then a key;
        // and one whose last byte never comes: the next key is taken.
        let mut e = events(&[
            (10, b"\x1b"),
            (60, b"["),
            (110, b"["),
            (160, b"A"),
            (170, b"x"),
            (300, b"\x1b[["),
            (450, b"A"),
        ]);
        assert_eq!(just_keys(&all(&mut e, 1000)), [Char('x'), Char('A')]);
    }

    #[test]
    fn a_split_longer_than_the_timeout_is_esc_then_keys() {
        // The plan's risk: on a slow line ESC [ A read as Esc, [ and A.
        let mut e = events(&[(10, b"\x1b"), (200, b"[A")]);
        assert_eq!(just_keys(&all(&mut e, 1000)), [Esc, Char('['), Char('A')]);
    }

    #[test]
    fn an_esc_past_its_timeout_is_esc_though_the_rest_is_there() {
        // The caller was busy: the rest came in time, but wasn't read.
        let mut e = events(&[(10, b"\x1b"), (60, b"[A")]);
        assert_eq!(e.next(Some(20)).unwrap(), Event::Tick);
        e.source().now = 110;
        assert_eq!(just_keys(&all(&mut e, 1000)), [Esc, Char('['), Char('A')]);
    }

    #[test]
    fn a_changed_esc_timeout_counts_for_an_esc_already_waiting() {
        let mut e = events(&[(10, b"\x1b")]);
        e.esc_ms = u64::MAX;
        assert_eq!(all(&mut e, 5000), [], "never");
        e.esc_ms = 6000;
        assert_eq!(all(&mut e, 9000), [(6010, Event::Key(Esc, 2))]);
    }

    #[test]
    fn a_read_of_nothing_starts_the_timeout_again() {
        let mut e = events(&[(10, b"\x1b"), (60, b"")]);
        assert_eq!(all(&mut e, 1000), [(160, Event::Key(Esc, 3))]);
    }

    // ---- The numbers of reads

    #[test]
    fn keys_of_one_read_share_its_number() {
        let mut e = events(&[(10, b"\x1bq"), (20, b"x")]);
        let v = all(&mut e, 1000);
        assert_eq!(numbered(&v), [(Esc, 1), (Char('q'), 1), (Char('x'), 2)]);
    }

    #[test]
    fn a_dropped_sequence_uses_a_number_up() {
        let mut e = events(&[(10, b"a\x1b[1"), (500, b"b")]);
        let v = all(&mut e, 1000);
        assert_eq!(numbered(&v), [(Char('a'), 1), (Char('b'), 3)]);
    }

    #[test]
    fn big_reads_are_taken_in_pieces() {
        let mut e = events(&[(10, &[b'x'; 1000])]);
        let keys = numbered(&all(&mut e, 100));
        let of_read = |n| keys.iter().filter(|k| **k == (Char('x'), n)).count();
        assert_eq!([1, 2, 3, 4].map(of_read), [256, 256, 256, 232]);
    }

    #[test]
    fn a_count_over_the_buffer_is_cut_to_it() {
        let mut e = events_of([(10, Found::Claim(999))]);
        assert_eq!(just_keys(&all(&mut e, 100)), [Char('x'); 256]);
    }

    // ---- The size

    #[test]
    fn a_resize_is_seen_within_a_tick() {
        let mut e = events(&[]);
        e.source().sizes.push((400, S100));
        assert_eq!(e.next(Some(499)).unwrap(), Event::Tick);
        assert_eq!(e.size(), S80, "the size at the last look");
        assert_eq!(all(&mut e, 2000), [(500, Event::Resize(S100))]);
        assert_eq!(e.size(), S100);
    }

    #[test]
    fn a_resize_is_seen_while_keys_keep_coming() {
        // autorewritten
        let input: Vec<(u64, &[u8])> = (0..40).map(|i| (i * 20, &b"x"[..])).collect();
        let mut e = events(&input);
        e.source().sizes.push((100, S100));
        let v = all(&mut e, 900);
        assert!(v.contains(&(250, Event::Resize(S100))), "{v:?}");
        assert_eq!(just_keys(&v), [Char('x'); 40]);
        // At the start, then at 250, 500 and 750 only.
        let looks = calls(&mut e).iter().filter(|c| **c == Call::Size).count();
        assert_eq!(looks, 4);
    }

    #[test]
    fn a_size_no_longer_assumed_is_a_resize() {
        // autorewritten
        let known = S80;
        let assumed = Size {
            assumed: true,
            ..known
        };
        let mut e = events(&[]);
        e.source().sizes = vec![(100, assumed), (300, known)];
        let want = [(250, Event::Resize(assumed)), (500, Event::Resize(known))];
        assert_eq!(all(&mut e, 1000), want);
    }

    // ---- Ticks, waits and the clock

    #[test]
    fn ticks_come_when_asked() {
        let mut e = events(&[]);
        assert_eq!(e.next(Some(1234)).unwrap(), Event::Tick);
        assert_eq!(e.now_ms(), 1234);
    }

    #[test]
    fn a_time_already_past_is_a_tick_without_a_read() {
        let mut e = events(&[(0, b"x")]);
        e.source().now = 100;
        for until in [0, 99, 100, 100] {
            calls(&mut e);
            assert_eq!(e.next(Some(until)).unwrap(), Event::Tick);
            assert_eq!(calls(&mut e), [Call::Signal, Call::Now]);
        }
    }

    #[test]
    fn the_look_at_the_start_counts_as_a_ticks() {
        // autorewritten
        let start = Fake {
            now: 1000,
            ..Fake::default()
        };
        let mut e = Events::new(start, 100);
        assert_eq!(calls(&mut e), [Call::Size, Call::Now]);
        assert_eq!(e.next(Some(1200)).unwrap(), Event::Tick);
        let turn = [Call::Signal, Call::Now, Call::Read(256, 200)];
        assert_eq!(calls(&mut e)[..3], turn, "no second look at 1000");
    }

    #[test]
    fn a_read_waits_for_what_is_due_first() {
        // autorewritten
        let mut e = events(&[(610, b"\x1b")]);
        // The size every 250 ms, then the caller's time.
        assert_eq!(e.next(Some(600)).unwrap(), Event::Tick);
        assert_eq!(waits(&mut e), [250, 250, 100]);
        // The size at 750, though the ESC comes; then the ESC's 710.
        assert_eq!(e.next(None).unwrap(), Event::Key(Esc, 2));
        assert_eq!(waits(&mut e), [150, 100]);
        // A late look at the size: the next is 250 ms after it, not at 1000.
        e.source().now = 900;
        assert_eq!(e.next(Some(1200)).unwrap(), Event::Tick);
        assert_eq!(waits(&mut e), [250, 50]);
    }

    #[test]
    fn clocks_at_their_end_or_going_back_do_no_harm() {
        // autorewritten
        let mut e = events(&[(0, b"\x1b")]);
        e.source().now = u64::MAX - 10;
        assert_eq!(e.next(None).unwrap(), Event::Key(Esc, 2));
        assert_eq!(e.now_ms(), u64::MAX);
        // Everything is due at the end of time, and a read still waits.
        calls(&mut e);
        e.source().input.push_back((0, bytes(b"x")));
        assert_eq!(e.next(None).unwrap(), Event::Key(Char('x'), 3));
        assert_eq!(waits(&mut e), [1]);

        let mut e = events(&[]);
        assert_eq!(e.next(Some(1000)).unwrap(), Event::Tick);
        e.source().now = 0;
        e.source().input.push_back((0, bytes(b"x")));
        calls(&mut e);
        assert_eq!(e.next(None).unwrap(), Event::Key(Char('x'), 1));
        assert_eq!(waits(&mut e), [1250]);
    }

    #[test]
    fn the_real_clock_counts_milliseconds_from_new() {
        let began = Instant::now();
        let mut s = TtySource::new();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let now = s.now_ms();
        assert!(now >= 5, "{now}");
        assert!(u128::from(now) <= began.elapsed().as_millis(), "{now}");
    }

    // ---- Which event comes first

    #[test]
    fn esc_then_a_resize_then_the_tick_when_all_are_due() {
        // autorewritten
        let mut e = events(&[(10, b"\x1b")]);
        assert_eq!(e.next(Some(20)).unwrap(), Event::Tick);
        e.source().sizes.push((100, S100));
        e.source().now = 1000;
        calls(&mut e);

        assert_eq!(e.next(Some(1000)).unwrap(), Event::Key(Esc, 2));
        // The turn starts over once the Esc is queued.
        assert_eq!(calls(&mut e), [Call::Signal, Call::Now, Call::Signal]);
        assert_eq!(e.next(Some(1000)).unwrap(), Event::Resize(S100));
        assert_eq!(calls(&mut e), [Call::Signal, Call::Now, Call::Size]);
        assert_eq!(e.next(Some(1000)).unwrap(), Event::Tick);
        assert_eq!(calls(&mut e), [Call::Signal, Call::Now]);
    }

    #[test]
    fn a_signal_ends_the_wait() {
        let mut e = events(&[(5000, b"x")]);
        e.source().signal_at = Some((300, 15));
        assert_eq!(e.next(None).unwrap(), Event::Signal(15));
        assert_eq!(e.now_ms(), 300);
    }

    #[test]
    fn a_signal_comes_before_keys_that_wait() {
        // autorewritten
        let mut e = events(&[(10, b"ab")]);
        assert!(!e.queued());
        assert_eq!(e.next(None).unwrap(), Event::Key(Char('a'), 1));
        assert!(e.queued());
        e.source().signal_at = Some((0, 1));
        assert_eq!(e.next(None).unwrap(), Event::Signal(1));
        // The key is still there, and needs no look at the time.
        calls(&mut e);
        assert_eq!(e.next(Some(0)).unwrap(), Event::Key(Char('b'), 1));
        assert_eq!(calls(&mut e), [Call::Signal]);
        assert!(!e.queued());
    }

    #[test]
    fn a_wait_interrupted_without_a_signal_goes_on() {
        let mut e = events_of([(10, Found::Interrupted), (20, bytes(b"x"))]);
        assert_eq!(all(&mut e, 100), [(20, Event::Key(Char('x'), 1))]);
    }

    #[test]
    fn a_hang_up_after_the_last_keys() {
        // autorewritten
        // The Esc doesn't wait for its timeout, and came with a and b.
        let mut e = events_of([(10, bytes(b"ab\x1b")), (50, Found::Eof)]);
        let v = all(&mut e, 1000);
        assert_eq!(numbered(&v), [(Char('a'), 1), (Char('b'), 1), (Esc, 1)]);
        assert_eq!(v.last(), Some(&(50, Event::Hangup)));
        // For good, with no more reads; only a signal still comes first.
        assert!(!e.queued());
        calls(&mut e);
        assert_eq!(e.next(None).unwrap(), Event::Hangup);
        assert_eq!(e.next(Some(0)).unwrap(), Event::Hangup);
        assert_eq!(calls(&mut e), [Call::Signal, Call::Signal]);
        e.source().signal_at = Some((0, 1));
        assert_eq!(e.next(None).unwrap(), Event::Signal(1));
        assert_eq!(e.next(None).unwrap(), Event::Hangup);
    }

    #[test]
    fn a_read_error_is_passed_on_and_loses_nothing() {
        let mut e = events_of([(10, bytes(b"\x1b")), (60, Found::Error), (70, bytes(b"[A"))]);
        let err = e.next(None).unwrap_err();
        assert_eq!(err.to_string(), "a bad line");
        assert_eq!(e.next(None).unwrap(), Event::Key(Up, 2));
    }

    /// Fuzz-style: random keys sent as bytes arriving in random pieces at
    /// random times, every gap inside a sequence shorter than the Esc
    /// timeout, and Esc followed by a gap longer than it.  Exactly those
    /// keys come out, and each Esc at the timeout after its ESC.
    #[test]
    fn random_pieces_at_random_times() {
        // autorewritten
        let mut r = Rng::new(0xfeed_f00d);
        for case in 0..fuzz_cases(100_000) / 50 {
            let mut want = Vec::new();
            let mut esc_at = Vec::new();
            let mut input = Vec::new();
            let mut t = 0;
            for _ in 0..r.below(10) {
                let (k, b): (Key, &[u8]) = *r.pick(&[
                    (Up, &b"\x1b[A"[..]),
                    (Left, b"\x1bOD"),
                    (Right, b"\x1b[1;5C"),
                    (Enter, b"\r"),
                    (Tab, b"\t"),
                    (Char('q'), b"q"),
                    (Char('é'), "é".as_bytes()),
                    (Esc, b"\x1b"),
                ]);
                want.push(k);
                if k == Esc {
                    esc_at.push(t + 100);
                }
                // Within a key, gaps under the timeout; between keys,
                // anything, but more than the timeout after an Esc.
                let mut rest = b;
                while !rest.is_empty() {
                    let n = 1 + r.below(b.len() as u64) as usize;
                    let (piece, later) = rest.split_at(n.min(rest.len()));
                    input.push((t, bytes(piece)));
                    rest = later;
                    t += r.below(90);
                }
                t += if k == Esc {
                    101 + r.below(500)
                } else {
                    r.below(300)
                };
            }
            let v = all(&mut events_of(input), t + 1000);
            assert_eq!(just_keys(&v), want, "case {case}");
            let escs = v.iter().filter(|(_, e)| matches!(e, Event::Key(Esc, _)));
            let came: Vec<u64> = escs.map(|(t, _)| *t).collect();
            assert_eq!(came, esc_at, "case {case}");
        }
    }
}
