//! A decompressor program: its input fed from a thread, its output read
//! here, its exit status checked.  It gets an absolute path, no environment
//! but `LC_ALL=C`, `/` as its directory and nothing but its three streams.

use crate::codec::{Tail, Unpack};
use crate::entry::show;
use crate::source::Range;
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{self, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};

pub struct Child {
    name: String,
    /// The most bytes to give, and how many were given so far.
    limit: u64,
    given: u64,
    /// `None` once it has ended and was waited for.
    running: Option<Running>,
    /// Why its output isn't to be trusted, once it has ended.
    failed: Option<String>,
    /// Zeros `codec::open` kept from the program, and what it said it left.
    pub(crate) tail: Tail,
    /// For `codec::open_set`: what follows a sound stream isn't an error.
    pub(crate) more_is_fine: bool,
}

struct Running {
    process: process::Child,
    out: ChildStdout,
    /// False: the program ended before it had read everything.
    feeder: JoinHandle<io::Result<bool>>,
    /// The first of its stderr.
    errors: JoinHandle<Vec<u8>>,
}

impl Child {
    /// PROGRAM with ARGS, reading INPUT.  At most LIMIT bytes of its output
    /// are given; one more is an error and ends the program.
    ///
    /// # Errors
    ///
    /// It can't be started.
    pub fn start(program: &Path, args: &[&str], input: Range, limit: u64) -> io::Result<Self> {
        // autorewritten
        let name = program
            .file_name()
            .unwrap_or(program.as_os_str())
            .to_string_lossy()
            .into_owned();
        let explain =
            |e: io::Error| io::Error::new(e.kind(), format!("{name} can't be started: {e}"));

        let mut process = Command::new(program)
            .args(args)
            .env_clear()
            // What it says is matched in English.
            .env("LC_ALL", "C")
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(explain)?;
        let (Some(to), Some(out), Some(err)) = (
            process.stdin.take(),
            process.stdout.take(),
            process.stderr.take(),
        ) else {
            end(&mut process);
            return Err(io::Error::other(format!("{name} has no streams")));
        };

        // `thread::spawn` would panic where there's no room for a thread.
        let feeder = thread::Builder::new().spawn(move || feed(input, to));
        let threads = feeder.and_then(|feeder| {
            let errors = thread::Builder::new().spawn(move || first(err))?;
            Ok((feeder, errors))
        });
        let (feeder, errors) = threads.map_err(|e| {
            end(&mut process);
            explain(e)
        })?;

        Ok(Self {
            name,
            limit,
            given: 0,
            running: Some(Running {
                process,
                out,
                feeder,
                errors,
            }),
            failed: None,
            tail: Tail::default(),
            more_is_fine: false,
        })
    }

    /// Its output has ended: waits for the program itself, which may still
    /// have a failure to tell, and judges it.  Done once; after that the
    /// verdict stands.
    fn conclude(&mut self) {
        // autorewritten
        let Some(mut r) = self.running.take() else {
            return;
        };
        // First of all, for the sake of programs this one started: one that
        // writes on ends only when the pipe is closed, and holds stderr open
        // until then.
        drop(r.out);
        let status = r.process.wait();
        let fed = r.feeder.join();
        let said = r.errors.join().unwrap_or_default();
        self.failed = self.judge(fed, status, &said).err();
    }

    /// Whether its output is to be trusted, and if not, why: the first cause
    /// found is the one told.
    fn judge(
        &mut self,
        fed: thread::Result<io::Result<bool>>,
        status: io::Result<ExitStatus>,
        said: &[u8],
    ) -> Result<(), String> {
        // autorewritten
        let name = &self.name;
        // The medium's own error explains the program's.
        let read_all = fed
            .map_err(|_| format!("{name} couldn't be fed"))?
            .map_err(|e| format!("can't be read: {e}"))?;
        let status = status.map_err(|e| format!("{name}'s end isn't known: {e}"))?;
        if !status.success() {
            return Err(format!("{name} failed ({status}){}", quote(said)));
        }
        // bzip2 is content with anything at all after its stream, and says
        // this only when the stream itself was sound.  It needn't have read
        // all of what follows.
        if is_garbage(said) {
            if !self.more_is_fine {
                return Err(format!("other data follow what {name} unpacked"));
            }
            self.tail.other = true;
            return Ok(());
        }
        if !read_all {
            return Err(format!("{name} didn't read all of it"));
        }
        Ok(())
    }

    /// Ends the program and waits, so that neither it nor a thread is left.
    fn stop(&mut self) {
        if let Some(r) = &mut self.running {
            // It may have ended by itself; then there's nothing to end.
            let _ = r.process.kill();
        }
        self.conclude();
    }
}

/// Ends a program that was started in vain.
fn end(process: &mut process::Child) {
    let _ = process.kill();
    let _ = process.wait();
}

impl Drop for Child {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The most of a program's stderr that is kept, for the message.
pub const STDERR_MAX: usize = 4096;

/// Whether SAID has bzip2's words for something that follows its stream.
fn is_garbage(said: &[u8]) -> bool {
    let words = b"trailing garbage";
    said.windows(words.len()).any(|w| w == words)
}

/// Gives the program all of FROM, then the end of its input.  False: it
/// ended before it had read everything.
fn feed(mut from: Range, mut to: ChildStdin) -> io::Result<bool> {
    // autorewritten
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        // Only the program's end can close the pipe.
        if to.write_all(&buf[..n]).is_err() {
            return Ok(false);
        }
    }
}

/// The first `STDERR_MAX` bytes of what FROM gives; the rest is read too, so
/// that the program never waits for us.
fn first(mut from: ChildStderr) -> Vec<u8> {
    let mut kept = Vec::new();
    // What can't be read of a message is no loss.
    let _ = from.by_ref().take(STDERR_MAX as u64).read_to_end(&mut kept);
    let _ = io::copy(&mut from, &mut io::sink());
    kept
}

/// The first line that says something, to follow a message: ": " and at most
/// 200 bytes of it.  Nothing if there's no such line.
fn quote(said: &[u8]) -> String {
    let mut lines = said.split(|&b| b == b'\n').map(<[u8]>::trim_ascii);
    match lines.find(|l| !l.is_empty()) {
        Some(line) => format!(": {}", show(&line[..line.len().min(200)])),
        None => String::new(),
    }
}

impl Read for Child {
    /// The program's exit status is checked before the end is given, so who
    /// only reads learns of damage too.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // autorewritten
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(r) = &mut self.running {
            let got = loop {
                match r.out.read(buf) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    done => break done?,
                }
            };
            // Room for more than a `usize` counts is room for any buffer.
            let room = usize::try_from(self.limit - self.given).unwrap_or(usize::MAX);
            let n = got.min(room);
            self.given += n as u64;
            if got > room {
                self.stop();
                // Whatever else was wrong with it, this is why it was ended.
                self.failed = Some(format!("it unpacks to over {} bytes", self.limit));
            } else if got == 0 {
                self.conclude();
            }
            // What went wrong is told by the next read, after the data.
            if n > 0 {
                return Ok(n);
            }
        }
        match &self.failed {
            Some(text) => Err(io::Error::new(ErrorKind::InvalidData, text.clone())),
            None => Ok(0),
        }
    }
}

impl Unpack for Child {
    /// Waits for it.  A program still writing when this is called is ended
    /// first (only ever by the handle this started).
    fn finish(mut self: Box<Self>) -> Result<Tail, String> {
        if self.running.is_some() {
            self.stop();
            return Err("not read to its end".into());
        }
        match self.failed.take() {
            Some(text) => Err(text),
            None => Ok(self.tail),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;
    use std::io;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    /// A medium of 1 MB, more than the pipe holds, that is read by this.
    struct Medium<F>(F);

    impl<F> Source for Medium<F>
    where
        F: Fn(&mut [u8], u64) -> io::Result<usize> + Send + Sync,
    {
        fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
            self.0(buf, pos)
        }
        fn size(&self) -> u64 {
            1_000_000
        }
    }

    fn sh(script: &str, input: impl Source + 'static, limit: u64) -> Child {
        let input = Range::whole(Arc::new(input));
        Child::start(Path::new("/bin/sh"), &["-c", script], input, limit).unwrap()
    }

    /// All that C gives, and its end: every read after the data has to tell
    /// what `finish` does, and an empty one nothing.
    fn all(mut c: Child) -> (Vec<u8>, Result<Tail, String>) {
        // autorewritten
        let mut out = Vec::new();
        let first = c.read_to_end(&mut out);
        let second = c.read(&mut [0]);
        assert_eq!(c.read(&mut []).unwrap(), 0);
        let end = Box::new(c).finish();
        for (read, n) in [(first, out.len()), (second, 0)] {
            assert_eq!(
                read.map_err(|e| (e.kind(), e.to_string())),
                end.clone()
                    .map(|_| n)
                    .map_err(|text| (ErrorKind::InvalidData, text))
            );
        }
        (out, end)
    }

    /// The end of SCRIPT, whose output doesn't matter.
    fn end(script: &str, input: impl Source + 'static) -> Result<Tail, String> {
        all(sh(script, input, 1 << 30)).1
    }

    /// As `end`, where what follows a stream is fine and seven zeros did.
    fn end_of_set(script: &str, input: impl Source + 'static) -> Result<Tail, String> {
        let mut c = sh(script, input, 1 << 30);
        c.more_is_fine = true;
        c.tail.zeros = 7;
        all(c).1
    }

    fn err<T>(text: &str) -> Result<T, String> {
        Err(text.into())
    }

    const SOUND: Result<Tail, String> = Ok(Tail {
        zeros: 0,
        other: false,
    });

    #[test]
    fn more_than_the_pipes_hold_goes_through() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| i.to_le_bytes()[1]).collect();
        let (out, end) = all(sh("exec cat", data.clone(), 1 << 30));
        assert!(out == data);
        assert_eq!(end, SOUND);
    }

    #[test]
    fn a_medium_may_give_little_at_a_time_and_be_interrupted() {
        // autorewritten
        let interrupted = AtomicBool::new(false);
        let medium = Medium(move |buf: &mut [u8], pos: u64| {
            if !interrupted.fetch_xor(true, Ordering::Relaxed) {
                return Err(ErrorKind::Interrupted.into());
            }
            let n = buf.len().min(9999);
            buf[..n].fill(pos.to_le_bytes()[0]);
            Ok(n)
        });
        let (out, end) = all(sh("exec cat", medium, 1 << 30));
        assert_eq!(end, SOUND);
        assert_eq!(out.len(), 1_000_000);
        for (i, piece) in out.chunks(9999).enumerate() {
            let fill = (i * 9999).to_le_bytes()[0];
            assert!(piece.iter().all(|&b| b == fill), "{i}");
        }
    }

    #[test]
    fn it_gets_no_environment_and_the_root_as_its_directory() {
        let (out, _) = all(sh("pwd", Vec::new(), 99));
        assert_eq!(out, b"/\n");
        // Not from the shell, which adds some of its own.
        let input = Range::whole(Arc::new(Vec::new()));
        let env = Child::start(Path::new("/usr/bin/env"), &[], input, 1000).unwrap();
        let out = String::from_utf8(all(env).0).unwrap();
        assert_eq!(out, "LC_ALL=C\n");
    }

    #[test]
    fn a_failure_is_told_with_its_first_words_after_the_data() {
        let script = "cat; echo >&2; echo 'no \x1b good' >&2; echo more >&2; exit 3";
        let (out, end) = all(sh(script, b"abc".to_vec(), 99));
        assert_eq!(out, b"abc");
        assert_eq!(end, err("sh failed (exit status: 3): no \\033 good"));
    }

    #[test]
    fn its_words_are_trimmed_and_cut() {
        // autorewritten
        let end = |script| end(script, Vec::new());
        assert_eq!(
            end(r"printf '\n \t\r\n\t bad  \nmore' >&2; exit 3"),
            err("sh failed (exit status: 3): bad")
        );
        assert_eq!(
            end(r"printf ' \n\t\n' >&2; exit 3"),
            err("sh failed (exit status: 3)")
        );
        // 200 bytes end in the middle of the e with an accent.
        assert_eq!(
            end(r"printf '  %0199d\303\251 more' 0 >&2; exit 3"),
            err(&format!(
                "sh failed (exit status: 3): {}\\303",
                "0".repeat(199)
            ))
        );
    }

    #[test]
    fn a_flood_of_messages_neither_blocks_nor_is_kept() {
        // autorewritten
        let script = "i=0; while [ $i -lt 5000 ]; do echo 0123456789012345678901234567890 >&2; \
                      i=$((i+1)); done; exec cat";
        let got = all(sh(script, b"abc".to_vec(), 99));
        assert_eq!(got, (b"abc".to_vec(), SOUND));
        // `printf` puts blanks before the words.
        let end = |script| end(script, Vec::new());
        assert_eq!(STDERR_MAX, 4096);
        assert_eq!(
            end("printf %4096s 'trailing garbage' >&2"),
            err("other data follow what sh unpacked")
        );
        assert_eq!(end("printf %4097s 'trailing garbage' >&2"), SOUND);
    }

    #[test]
    fn input_left_over_is_no_success() {
        let left = || vec![b'x'; 1_000_000];
        let (out, end) = all(sh("exec head -c 5", left(), 99));
        assert_eq!(out, b"xxxxx");
        assert_eq!(end, err("sh didn't read all of it"));
        // Not for a set either: bzip2 has to say that its stream was sound.
        assert_eq!(end_of_set("exit 0", left()), end);
    }

    #[test]
    fn what_follows_a_stream_is_an_error_but_for_a_set() {
        // autorewritten
        let garbage = "echo 'sh: trailing garbage ignored' >&2";
        let follow = err("other data follow what sh unpacked");
        let set = |other| Ok(Tail { zeros: 7, other });
        // All of it read, and next to nothing.
        let whole = format!("cat; {garbage}");
        for script in [&whole, garbage] {
            let input = || vec![b'x'; 1_000_000];
            assert_eq!(end(script, input()), follow, "{script}");
            assert_eq!(end_of_set(script, input()), set(true), "{script}");
        }
        assert_eq!(end_of_set("cat", b"x".to_vec()), set(false));
        assert_eq!(end("echo 'Trailing garbage' >&2", Vec::new()), SOUND);
    }

    #[test]
    fn the_first_cause_is_the_one_told() {
        // autorewritten
        // Everything is wrong at once.
        let bad = "echo 'trailing garbage' >&2; exit 3";
        let failed = err("sh failed (exit status: 3): trailing garbage");
        assert_eq!(end(bad, vec![0; 1_000_000]), failed);
        assert_eq!(end_of_set(bad, vec![0; 1_000_000]), failed);

        let broken = || Medium(|_: &mut [u8], _| Err(io::Error::other("bad sector")));
        assert_eq!(end(bad, broken()), err("can't be read: bad sector"));
        assert_eq!(end("cat", broken()), err("can't be read: bad sector"));
        let panics = Medium(|_: &mut [u8], _| panic!("on purpose"));
        assert_eq!(end(bad, panics), err("sh couldn't be fed"));

        let (_, end) = all(sh("while :; do echo yes; done", broken(), 9));
        assert_eq!(end, err("it unpacks to over 9 bytes"));
    }

    #[test]
    fn it_may_fail_after_its_output_has_ended() {
        assert_eq!(
            end("exec >&-; sleep 0.2; exit 4", Vec::new()),
            err("sh failed (exit status: 4)")
        );
    }

    #[test]
    fn the_limit_itself_is_allowed_and_one_byte_more_is_not() {
        // autorewritten
        let abc = |limit| sh("printf abc", Vec::new(), limit);
        assert_eq!(all(abc(u64::MAX)), (b"abc".to_vec(), SOUND));
        assert_eq!(all(abc(3)), (b"abc".to_vec(), SOUND));
        let over = err("it unpacks to over 2 bytes");
        assert_eq!(all(abc(2)), (b"ab".to_vec(), over.clone()));
        // With no room left it is told at once.
        let mut c = abc(2);
        c.read_exact(&mut [0; 2]).unwrap();
        assert_eq!(all(c), (Vec::new(), over));
        assert_eq!(all(abc(0)).1, err("it unpacks to over 0 bytes"));
        assert_eq!(all(sh("exit 0", Vec::new(), 0)), (Vec::new(), SOUND));
    }

    #[test]
    fn one_that_never_stops_is_ended_at_the_limit_and_when_dropped() {
        let begun = Instant::now();
        let (out, end) = all(sh("while :; do echo yes; done", Vec::new(), 100_000));
        assert_eq!(out.len(), 100_000);
        assert_eq!(end, err("it unpacks to over 100000 bytes"));
        drop(sh("exec sleep 60", vec![0; 1_000_000], 9));
        let end = Box::new(sh("exec sleep 60", Vec::new(), 9)).finish();
        assert_eq!(end, err("not read to its end"));
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn nothing_is_left_of_one_that_was_not_read_to_its_end() {
        // autorewritten
        // The program, and its place in /proc, which is there until the
        // program has ended and was waited for.
        let start = || {
            let mut c = sh("printf %9d $$; exec sleep 60", Vec::new(), 9);
            let mut pid = [0; 9];
            c.read_exact(&mut pid).unwrap();
            let pid = String::from_utf8(pid.to_vec()).unwrap();
            let proc = Path::new("/proc").join(pid.trim());
            assert!(proc.exists());
            (c, proc)
        };
        let (c, proc) = start();
        drop(c);
        assert!(!proc.exists());
        let (c, proc) = start();
        assert_eq!(Box::new(c).finish(), err("not read to its end"));
        assert!(!proc.exists());
        // All was read, but not that it was all.
        let mut c = sh("printf abc", Vec::new(), 9);
        c.read_exact(&mut [0; 3]).unwrap();
        assert_eq!(Box::new(c).finish(), err("not read to its end"));
    }

    #[test]
    fn what_a_program_started_and_left_does_not_hold_us_up() {
        let (done, wait) = mpsc::channel();
        // In a thread, or a failure would be a test that never ends.
        thread::spawn(move || {
            let script = "while :; do echo yes; done & exec sleep 60";
            let _ = done.send(all(sh(script, Vec::new(), 9)).1);
        });
        let end = wait.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(end, err("it unpacks to over 9 bytes"));
    }

    #[test]
    fn what_cannot_be_started_is_named() {
        // autorewritten
        let start = |program: &str| {
            let input = Range::whole(Arc::new(Vec::new()));
            let e = Child::start(Path::new(program), &[], input, 1);
            e.err().map(|e| (e.kind(), e.to_string())).unwrap()
        };
        let (kind, text) = start("/no/such");
        assert_eq!(kind, ErrorKind::NotFound);
        assert!(text.starts_with("such can't be started: No such"), "{text}");
        let (kind, text) = start("/");
        assert_eq!(kind, ErrorKind::PermissionDenied);
        assert!(text.starts_with("/ can't be started: "), "{text}");
    }
}
