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
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn sh(script: &str, input: Vec<u8>, limit: u64) -> Child {
        let input = Range::whole(Arc::new(input));
        Child::start(Path::new("/bin/sh"), &["-c", script], input, limit).unwrap()
    }

    fn all(mut c: Child) -> (Vec<u8>, Result<Tail, String>) {
        let mut out = Vec::new();
        let r = c.read_to_end(&mut out);
        let end = Box::new(c).finish();
        assert_eq!(r.is_err(), end.is_err());
        (out, end)
    }

    #[test]
    fn more_than_the_pipes_hold_goes_through() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| i.to_le_bytes()[1]).collect();
        let (out, end) = all(sh("exec cat", data.clone(), 1 << 30));
        assert!(out == data);
        assert_eq!(end, Ok(Tail::default()));
    }

    #[test]
    fn it_gets_no_environment_and_the_root_as_its_directory() {
        let (out, _) = all(sh("pwd; /usr/bin/env", Vec::new(), 1000));
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.starts_with("/\n") && out.contains("LC_ALL=C\n"),
            "{out}"
        );
        assert!(!out.contains("HOME=") && !out.contains("PATH="), "{out}");
    }

    #[test]
    fn a_failure_is_told_with_its_first_words_after_the_data() {
        let (out, end) = all(sh(
            "cat; echo >&2; echo 'no \x1b good' >&2; exit 3",
            b"abc".to_vec(),
            99,
        ));
        assert_eq!(out, b"abc");
        let text = end.unwrap_err();
        assert!(
            text.contains('3') && text.ends_with("no \\033 good"),
            "{text}"
        );
    }

    #[test]
    fn a_flood_of_messages_neither_blocks_nor_is_kept() {
        let script = "i=0; while [ $i -lt 5000 ]; do echo 0123456789012345678901234567890 >&2; \
                      i=$((i+1)); done; exec cat";
        assert_eq!(all(sh(script, b"abc".to_vec(), 99)).0, b"abc");
    }

    #[test]
    fn input_left_over_is_no_success() {
        let end = all(sh("exec head -c 5", vec![b'x'; 1_000_000], 99)).1;
        assert!(end.unwrap_err().contains("didn't read all"));
        let end = all(sh("cat; echo 'trailing garbage' >&2", vec![b'x'; 9], 99)).1;
        assert!(end.unwrap_err().contains("follow"));
    }

    #[test]
    fn one_that_never_stops_is_ended_at_the_limit_and_when_dropped() {
        let begun = Instant::now();
        let (out, end) = all(sh("while :; do echo yes; done", Vec::new(), 100_000));
        assert_eq!(out.len(), 100_000);
        assert!(end.unwrap_err().contains("over 100000"));
        drop(sh("exec sleep 60", vec![0; 1_000_000], 9));
        assert!(
            Box::new(sh("exec sleep 60", Vec::new(), 9))
                .finish()
                .is_err()
        );
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn what_cannot_be_started_is_named() {
        let input = Range::whole(Arc::new(Vec::new()));
        let e = Child::start(Path::new("/no/such"), &[], input, 1)
            .err()
            .unwrap();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().starts_with("such can't be started"));
    }
}
