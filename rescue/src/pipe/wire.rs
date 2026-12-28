//! The pipe's two ends (docs/design/ui.md, "bko-rescue-gui: the pipe
//! protocol and the skin", "Framing" and "The Rust side"): the `Wire`
//! trait (read with a timeout, write a line, the clock, a stderr line),
//! the real one on private fds, and the fixed line buffer answers are
//! read into.
//!
//! - `LineBuf` is IN_MAX bytes, allocated once.  Each line is wiped from
//!   it as soon as it is read, the rest of the buffer moved down and the
//!   tail wiped; all of it is wiped on drop.  A line that doesn't fit is
//!   dropped up to its newline and reported as too long.
//! - `FdWire::take_std` moves the protocol off fds 0 and 1 onto fds of its
//!   own (close-on-exec), then puts /dev/null on fd 0 and fd 2's file on
//!   fd 1, so no child and no stray print can write into the protocol.

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::time::Instant;

use crate::secret::wipe;
use crate::term::ffi;

/// The most an answer line takes, its newline included.
pub const IN_MAX: usize = 64 * 1024;
/// The most a message line takes, its newline included.
pub const OUT_MAX: usize = 4 * 1024 * 1024;

/// What a read got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Got {
    /// This many bytes.
    Data(usize),
    /// The GUI closed its end (or the read failed).
    Eof,
    /// Nothing within the wait.
    Timeout,
    /// A caught signal is waiting.
    Signal,
}

pub trait Wire {
    /// Up to `buf.len()` bytes, waiting at most `wait_ms` (None: until
    /// some come).
    fn read(&mut self, buf: &mut [u8], wait_ms: Option<u64>) -> Got;
    /// One whole line, its newline included.  Blocks until it is written.
    fn write_line(&mut self, line: &[u8]) -> io::Result<()>;
    /// A monotonic clock.
    fn now_ms(&mut self) -> u64;
    /// One line for stderr.  Never a line's content.
    fn note(&mut self, line: &str);
}

/// A line found in the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The first this many bytes, its newline not counted.
    Whole(usize),
    /// A line past IN_MAX, dropped.
    TooLong,
}

/// What was read and not yet consumed, at the front of a fixed buffer.
/// What is consumed is wiped: a line may hold a password.
pub struct LineBuf {
    /// Allocated once: growing it would leave an unwiped copy behind.
    buf: Box<[u8; IN_MAX]>,
    len: usize,
    /// No newline before here, so a long line in small reads isn't searched
    /// from its start each time.
    scanned: usize,
    /// In a line too long, dropping it up to its newline.
    skipping: bool,
}

impl Default for LineBuf {
    fn default() -> Self {
        LineBuf::new()
    }
}

impl LineBuf {
    pub fn new() -> LineBuf {
        LineBuf {
            buf: Box::new([0; IN_MAX]),
            len: 0,
            scanned: 0,
            skipping: false,
        }
    }

    /// A whole line waiting, if one is.  It stays until it is consumed; one
    /// too long is gone already.
    pub fn line(&mut self) -> Option<Line> {
        // autorewritten
        let unsearched = &self.buf[self.scanned..self.len];
        let Some(at) = unsearched.iter().position(|&b| b == b'\n') else {
            self.scanned = self.len;
            if self.len == IN_MAX {
                // Too long: what came of it goes, and the rest of it up to
                // its newline.  Not by `consume`, which would wipe it twice.
                wipe(&mut self.buf[..]);
                self.len = 0;
                self.scanned = 0;
                self.skipping = true;
            }
            return None;
        };
        let n = self.scanned + at;
        if self.skipping {
            self.consume(n + 1);
            self.skipping = false;
            return Some(Line::TooLong);
        }
        Some(Line::Whole(n))
    }

    /// The line `line` found, `n` bytes.
    pub fn bytes(&self, n: usize) -> &[u8] {
        &self.buf[..n]
    }

    /// The first `n` bytes gone, wiped before the rest is moved down over
    /// them (they may be a password); what the move leaves behind is wiped
    /// too.
    pub fn consume(&mut self, n: usize) {
        let rest = self.len.saturating_sub(n);
        let gone = self.len - rest;
        wipe(&mut self.buf[..gone]);
        self.buf.copy_within(gone..self.len, 0);
        wipe(&mut self.buf[rest..self.len]);
        self.len = rest;
        self.scanned = 0;
    }

    /// More bytes from `w`, at most what fits.
    pub fn fill(&mut self, w: &mut dyn Wire, wait_ms: Option<u64>) -> Got {
        let got = w.read(&mut self.buf[self.len..], wait_ms);
        if let Got::Data(n) = got {
            // No more than fits, whatever the wire says.
            self.len = self.len.saturating_add(n).min(IN_MAX);
        }
        got
    }

    /// Whether every byte is zero (the tests' check that nothing stays).
    pub fn is_zero(&self) -> bool {
        self.buf.iter().all(|&b| b == 0)
    }

    /// Whether every byte past what waits to be read is zero.
    pub fn tail_is_zero(&self) -> bool {
        self.buf[self.len..].iter().all(|&b| b == 0)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Drop for LineBuf {
    fn drop(&mut self) {
        wipe(&mut self.buf[..]);
    }
}

/// The real pipe: bko-rescue-gui's ends, on fds of their own.
pub struct FdWire {
    inp: File,
    out: File,
    start: Instant,
}

impl FdWire {
    /// The protocol moved off fds 0 and 1 (see the module's comment).
    pub fn take_std() -> io::Result<FdWire> {
        // autorewritten
        // try_clone_to_owned is fcntl(F_DUPFD_CLOEXEC): no child gets them.
        let inp = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        // Opened close-on-exec; dup2 gives fd 0 a copy without it.
        let null = File::open("/dev/null")?;
        ffi::dup_onto(null.as_raw_fd(), 0)?;
        ffi::dup_onto(2, 1)?;
        Ok(FdWire {
            inp,
            out,
            start: Instant::now(),
        })
    }
}

#[cfg(test)]
impl FdWire {
    /// Two ends of the tests' own.
    fn of(inp: File, out: File) -> FdWire {
        FdWire {
            inp,
            out,
            start: Instant::now(),
        }
    }
}

/// A poll's longest wait, so a signal that came just before it is seen.
const POLL_SLICE_MS: u64 = 1000;

impl FdWire {
    /// One poll of at most `ms`, and one read if something waits; None if
    /// nothing does.
    fn poll_and_read(&mut self, buf: &mut [u8], ms: i32) -> io::Result<Option<usize>> {
        if !ffi::poll_in(self.inp.as_raw_fd(), ms)? {
            return Ok(None);
        }
        self.inp.read(buf).map(Some)
    }
}

impl Wire for FdWire {
    fn read(&mut self, buf: &mut [u8], wait_ms: Option<u64>) -> Got {
        // autorewritten
        let until = wait_ms.map(|w| self.now_ms().saturating_add(w));
        loop {
            // First, so a signal wins over data, an EOF and the wait's end.
            if ffi::signal_pending() {
                return Got::Signal;
            }
            let left = until.map_or(u64::MAX, |u| u.saturating_sub(self.now_ms()));
            if left == 0 {
                return Got::Timeout;
            }
            match self.poll_and_read(buf, left.min(POLL_SLICE_MS) as i32) {
                Ok(None) => {}
                Ok(Some(0)) => return Got::Eof,
                Ok(Some(n)) => return Got::Data(n),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Got::Eof,
            }
        }
    }

    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        self.out.write_all(line)
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn note(&mut self, line: &str) {
        // Not eprintln!, which panics when the GUI's end of stderr is gone.
        let _ = writeln!(io::stderr(), "{}", crate::text::ascii(line));
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A GUI for the tests: what it sends (bytes, an EOF, a signal, a
    //! wait), what it reacts with to each line bko-rescue writes, and a
    //! record of every line, note and wait.

    use std::collections::VecDeque;
    use std::io;

    use super::{Got, Wire};
    use crate::json::{self, Value};

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum In {
        Bytes(Vec<u8>),
        /// Stays: every read after it is an EOF too.
        Eof,
        /// Stays, as a pending signal does.
        Signal,
        /// The next item comes this many ms later.
        After(u64),
    }

    /// What the GUI sends back when bko-rescue writes a line.
    pub type Peer = Box<dyn FnMut(&Value) -> Vec<In>>;

    pub struct Fake {
        pub inbox: VecDeque<In>,
        /// Every line written, without its newline.
        pub sent: Vec<String>,
        pub notes: Vec<String>,
        pub now: u64,
        pub peer: Option<Peer>,
        /// Writes before an EPIPE; None for never.
        pub writes_left: Option<usize>,
        /// Each read's wait.
        pub waits: Vec<Option<u64>>,
        /// Reads at most this many bytes at a time.
        pub chunk: usize,
    }

    impl Default for Fake {
        fn default() -> Self {
            // autoreviewed: original kept
            Fake {
                inbox: VecDeque::new(),
                sent: Vec::new(),
                notes: Vec::new(),
                now: 0,
                peer: None,
                writes_left: None,
                waits: Vec::new(),
                chunk: usize::MAX,
            }
        }
    }

    impl Fake {
        pub fn sending(lines: &[&str]) -> Fake {
            let mut f = Fake::default();
            for l in lines {
                f.inbox.push_back(In::Bytes(format!("{l}\n").into_bytes()));
            }
            f
        }

        /// The messages written, parsed.
        pub fn messages(&self) -> Vec<Value> {
            self.sent.iter().map(|l| json::parse(l).unwrap()).collect()
        }

        /// The `type` of each message written.
        pub fn types(&self) -> Vec<String> {
            self.messages()
                .iter()
                .map(|m| m.get_str("type").unwrap_or("").to_string())
                .collect()
        }
    }

    impl Wire for Fake {
        fn read(&mut self, buf: &mut [u8], wait_ms: Option<u64>) -> Got {
            // autoreviewed: original kept
            self.waits.push(wait_ms);
            loop {
                match self.inbox.pop_front() {
                    None => {
                        return match wait_ms {
                            Some(w) => {
                                self.now += w;
                                Got::Timeout
                            }
                            // Nothing more will come.
                            None => Got::Eof,
                        };
                    }
                    Some(In::Bytes(mut b)) => {
                        let n = b.len().min(buf.len()).min(self.chunk);
                        buf[..n].copy_from_slice(&b[..n]);
                        if n < b.len() {
                            self.inbox.push_front(In::Bytes(b.split_off(n)));
                        }
                        return Got::Data(n);
                    }
                    Some(In::Eof) => {
                        self.inbox.push_front(In::Eof);
                        return Got::Eof;
                    }
                    Some(In::Signal) => {
                        self.inbox.push_front(In::Signal);
                        return Got::Signal;
                    }
                    Some(In::After(ms)) => match wait_ms {
                        Some(w) if w < ms => {
                            self.now += w;
                            self.inbox.push_front(In::After(ms - w));
                            return Got::Timeout;
                        }
                        _ => self.now += ms,
                    },
                }
            }
        }

        fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
            // autoreviewed: original kept
            if let Some(n) = &mut self.writes_left {
                if *n == 0 {
                    return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                }
                *n -= 1;
            }
            assert_eq!(line.last(), Some(&b'\n'), "a line ends in its newline");
            let body = &line[..line.len() - 1];
            assert!(!body.contains(&b'\n'), "one line");
            let s = String::from_utf8(body.to_vec()).expect("UTF-8");
            let v = json::parse(&s).unwrap_or_else(|e| panic!("not JSON: {e}: {s}"));
            self.sent.push(s);
            if let Some(p) = &mut self.peer {
                let more = p(&v);
                self.inbox.extend(more);
            }
            Ok(())
        }

        fn now_ms(&mut self) -> u64 {
            self.now
        }

        fn note(&mut self, line: &str) {
            self.notes.push(line.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Fake, In};
    use super::*;

    #[test]
    fn lines_come_whole_across_reads_and_are_wiped() {
        // autoreviewed: original kept
        let mut w = Fake {
            chunk: 3,
            ..Fake::default()
        };
        w.inbox.push_back(In::Bytes(b"ab\ncdefg\nh".to_vec()));
        let mut b = LineBuf::new();
        let mut got = Vec::new();
        for _ in 0..20 {
            while let Some(l) = b.line() {
                match l {
                    Line::Whole(n) => {
                        got.push(String::from_utf8(b.bytes(n).to_vec()).unwrap());
                        b.consume(n + 1);
                    }
                    Line::TooLong => got.push("<long>".into()),
                }
            }
            if b.fill(&mut w, Some(5)) == Got::Timeout {
                break;
            }
        }
        assert_eq!(got, ["ab", "cdefg"]);
        assert_eq!(b.bytes(b.len()), b"h");
        b.consume(1);
        assert!(b.is_zero() && b.is_empty());
    }

    #[test]
    fn a_line_too_long_is_dropped_to_its_newline() {
        // autoreviewed: original kept
        let mut w = Fake::default();
        let mut long = vec![b'x'; IN_MAX + 10];
        long.extend_from_slice(b"\nok\n");
        w.inbox.push_back(In::Bytes(long));
        let mut b = LineBuf::new();
        let mut got = Vec::new();
        for _ in 0..10 {
            while let Some(l) = b.line() {
                match l {
                    Line::Whole(n) => {
                        got.push(String::from_utf8(b.bytes(n).to_vec()).unwrap());
                        b.consume(n + 1);
                    }
                    Line::TooLong => got.push("<long>".into()),
                }
            }
            if b.fill(&mut w, Some(5)) == Got::Timeout {
                break;
            }
        }
        assert_eq!(got, ["<long>", "ok"]);
        assert!(b.is_zero());
    }

    #[test]
    fn a_line_of_exactly_the_most_fits() {
        let mut w = Fake::default();
        let mut l = vec![b'y'; IN_MAX - 1];
        l.push(b'\n');
        w.inbox.push_back(In::Bytes(l));
        let mut b = LineBuf::new();
        assert_eq!(b.fill(&mut w, Some(1)), Got::Data(IN_MAX));
        assert_eq!(b.line(), Some(Line::Whole(IN_MAX - 1)));
    }

    /// The real wire on a socket pair: data, a timeout within its wait, a
    /// write, EOF when the GUI's end closes, and a failed write once the
    /// GUI's reading end is gone.
    #[test]
    fn an_fd_wire_reads_data_times_out_and_sees_eof() {
        // autoreviewed: original kept
        use std::io::{Read as _, Write as _};
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        let (ours_in, mut gui_out) = UnixStream::pair().unwrap();
        let (ours_out, mut gui_in) = UnixStream::pair().unwrap();
        let mut w = FdWire::of(
            File::from(OwnedFd::from(ours_in)),
            File::from(OwnedFd::from(ours_out)),
        );
        let mut buf = [0u8; 16];
        let t0 = w.now_ms();
        assert_eq!(w.read(&mut buf, Some(30)), Got::Timeout);
        let waited = w.now_ms() - t0;
        assert!((30..2000).contains(&waited), "{waited}");
        gui_out.write_all(b"{}\n").unwrap();
        assert_eq!(w.read(&mut buf, Some(5000)), Got::Data(3));
        assert_eq!(&buf[..3], b"{}\n");
        w.write_line(b"{\"type\":\"x\"}\n").unwrap();
        let mut got = [0u8; 13];
        gui_in.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"{\"type\":\"x\"}\n");
        drop(gui_out);
        assert_eq!(w.read(&mut buf, None), Got::Eof);
        drop(gui_in);
        // Rust's runtime ignores SIGPIPE, so this is EPIPE, not a death.
        let mut failed = false;
        for _ in 0..64 {
            if w.write_line(&[b'x'; 4096]).is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed, "a write to a GUI that has gone fails");
    }

    #[test]
    fn the_fake_waits_as_asked() {
        let mut w = Fake::default();
        w.inbox.extend([In::After(30), In::Bytes(b"a\n".to_vec())]);
        let mut buf = [0u8; 8];
        assert_eq!(w.read(&mut buf, Some(10)), Got::Timeout);
        assert_eq!(w.now, 10);
        assert_eq!(w.read(&mut buf, Some(100)), Got::Data(2));
        assert_eq!(w.now, 30);
        assert_eq!(w.read(&mut buf, None), Got::Eof);
    }
}
