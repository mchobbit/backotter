//! The compressors Mondo offers.  gzip is ours (`gzip`); the others are
//! programs (`child`), found before anything is written.

use crate::child::Child;
use crate::gzip::Gunzip;
use crate::source::Range;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Gzip,
    Bzip2,
    Lzop,
    /// 3.2.2's `-Y`: the old .lzma form, not xz's.
    Lzma,
    /// The 3.3 snapshot's `-Y`.
    Xz,
}

impl Codec {
    /// From the end of a set's or slice's name.  `None`: not one of
    /// Mondo's.  `Some(None)`: not compressed (level 0).
    pub fn from_suffix(suffix: &str) -> Option<Option<Self>> {
        Some(match suffix {
            "" => None,
            "gz" => Some(Self::Gzip),
            "bz2" => Some(Self::Bzip2),
            "lzo" => Some(Self::Lzop),
            "lzma" => Some(Self::Lzma),
            "xz" => Some(Self::Xz),
            _ => return None,
        })
    }

    /// From the first bytes.  .lzma has no magic number, so it's never the
    /// answer: the name has to say it.
    pub fn from_magic(head: &[u8]) -> Option<Self> {
        [
            (&b"\x1f\x8b"[..], Self::Gzip),
            (b"BZh", Self::Bzip2),
            (b"\x89LZO\0\r\n\x1a\n", Self::Lzop),
            (b"\xfd7zXZ\0", Self::Xz),
        ]
        .into_iter()
        .find_map(|(m, c)| head.starts_with(m).then_some(c))
    }
}

/// Where the programs are looked for.  Not `PATH`: this runs as root, and
/// what it runs mustn't depend on the caller's environment.
pub const TOOL_DIRS: [&str; 3] = ["/usr/bin", "/bin", "/usr/local/bin"];

/// The decompressors this system has, by absolute path.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub bzip2: Option<PathBuf>,
    pub lzop: Option<PathBuf>,
    /// It reads .lzma too (`--format=lzma`).
    pub xz: Option<PathBuf>,
}

impl Tools {
    /// The first of DIRS that has each.
    pub fn find(dirs: &[&Path]) -> Self {
        let first = |name: &str| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
        Self {
            bzip2: first("bzip2"),
            lzop: first("lzop"),
            xz: first("xz"),
        }
    }

    /// The name of the program CODEC needs and this system hasn't.
    pub fn missing(&self, codec: Codec) -> Option<&'static str> {
        match codec {
            Codec::Gzip => None,
            Codec::Bzip2 => self.bzip2.is_none().then_some("bzip2"),
            Codec::Lzop => self.lzop.is_none().then_some("lzop"),
            Codec::Lzma | Codec::Xz => self.xz.is_none().then_some("xz"),
        }
    }
}

/// The most one compressed stream may give: ext4's largest file.  A stream
/// past it is damage, or a bomb.
pub const STREAM_MAX: u64 = 16 << 40;

/// What came after a stream's own end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tail {
    /// Zeros only, and this many.
    pub zeros: u64,
    /// Something else.  Only from `open_set`; everywhere else it's an error.
    pub other: bool,
}

/// A compressed stream being read.  An `Ok(0)` from `read` proves nothing
/// yet: `finish` checks the sums, the length and a program's exit status.
pub trait Unpack: Read {
    /// # Errors
    ///
    /// The stream was damaged, cut short or over its limit, or bytes other
    /// than zeros follow it (but see `open_set`).
    fn finish(self: Box<Self>) -> Result<Tail, String>;
}

/// INPUT unpacked, at most LIMIT bytes of it.
///
/// # Errors
///
/// The program can't be started.  Damage shows in `read` and `finish`.
pub fn open(codec: Codec, input: Range, tools: &Tools, limit: u64) -> io::Result<Box<dyn Unpack>> {
    start(codec, input, tools, limit, false)
}

/// As `open`, for a set that is one stream.  Where that is a sound .bz2 one,
/// as all of star's are, and something follows it, that is no error here but
/// `Tail::other`: what it is, `after_bzip2` can tell.
///
/// # Errors
///
/// As `open`.
pub fn open_set(codec: Codec, input: Range, tools: &Tools) -> io::Result<Box<dyn Unpack>> {
    start(codec, input, tools, STREAM_MAX, codec == Codec::Bzip2)
}

fn start(
    codec: Codec,
    mut input: Range,
    tools: &Tools,
    limit: u64,
    more_is_fine: bool,
) -> io::Result<Box<dyn Unpack>> {
    let (program, args): (_, &[&str]) = match codec {
        Codec::Gzip => return Ok(Box::new(Gunzip::new(input, limit))),
        Codec::Bzip2 => (&tools.bzip2, &["-dc"]),
        Codec::Lzop => (&tools.lzop, &["-dc"]),
        Codec::Lzma => (&tools.xz, &["-dc", "--format=lzma", "-T1", XZ_MEMORY]),
        Codec::Xz => (&tools.xz, &["-dc", "--format=xz", "-T1", XZ_MEMORY]),
    };
    let Some(program) = program else {
        let name = tools.missing(codec).unwrap_or("a program");
        return Err(io::Error::other(format!("{name} isn't installed")));
    };
    let whole = input.left();
    let end = match codec {
        Codec::Bzip2 => bzip2_end(&input)?,
        Codec::Xz => xz_end(&input)?,
        _ => whole,
    };
    input.truncate(end);
    let mut child = Child::start(program, args, input, limit)?;
    child.tail.zeros = whole - end;
    child.more_is_fine = more_is_fine;
    Ok(Box::new(child))
}

/// xz's own highest level needs 65 MiB.
const XZ_MEMORY: &str = "--memlimit-decompress=256MiB";

/// Where the zeros at INPUT's end begin.
fn zeros_from(input: &Range) -> io::Result<u64> {
    let mut end = input.left();
    let mut buf = vec![0; 64 << 10];
    while end > 0 {
        let from = end.saturating_sub(buf.len() as u64);
        let n = input.peek(from, &mut buf)?;
        // Never past END, which an earlier round has seen.
        let n = n.min(usize::try_from(end - from).unwrap_or(n));
        if let Some(i) = buf[..n].iter().rposition(|&b| b != 0) {
            return Ok(from + i as u64 + 1);
        }
        end = from;
    }
    Ok(0)
}

/// Where an .xz stream ends that only zeros follow.  `xz` calls such zeros
/// damage unless there are a multiple of four, so it isn't given them.
fn xz_end(input: &Range) -> io::Result<u64> {
    let end = zeros_from(input)?;
    let mut magic = [0; 2];
    if end >= 2 && input.peek(end - 2, &mut magic)? == 2 && magic == *b"YZ" {
        return Ok(end);
    }
    Ok(input.left())
}

/// Where a .bz2 stream ends that only zeros follow.  `bzip2` ignores
/// whatever follows one, zeros or not, so what follows is looked at here.
/// The stream's last bytes can themselves be zeros: its end is a magic
/// number, at any bit, then a CRC of 32 bits.
fn bzip2_end(input: &Range) -> io::Result<u64> {
    let whole = input.left();
    let from = zeros_from(input)?;
    if from == whole {
        return Ok(whole);
    }
    // Room for the magic number before the first end that could be meant.
    let base = from.saturating_sub(11);
    for end in from..=whole.min(from + 5) {
        let mut b = [0; 16];
        let n = usize::try_from(end - base).unwrap_or(0).min(16);
        if input.peek(base, &mut b[16 - n..])? != n {
            break;
        }
        let bits = u128::from_be_bytes(b);
        for pad in 0..8 {
            let empty = bits & ((1 << pad) - 1) == 0;
            if empty && bits >> (pad + 32) & 0xffff_ffff_ffff == u128::from(BZIP2_END) {
                return Ok(end);
            }
        }
    }
    Ok(whole)
}

/// What a .bz2 stream's end begins with, at any bit.
const BZIP2_END: u64 = 0x1772_4538_5090;

/// What lies behind the .bz2 stream at INPUT's start.  `None`: no end was
/// found.  Whether the stream is sound is for `bzip2` to say.
///
/// # Errors
///
/// What the medium gives.
pub fn after_bzip2(input: &Range) -> io::Result<Option<Range>> {
    let mut buf = vec![0; 64 << 10];
    let (mut at, mut bits) = (0u64, 0u64);
    loop {
        let n = input.peek(at, &mut buf)?;
        if n == 0 {
            return Ok(None);
        }
        for (i, &b) in buf[..n].iter().enumerate() {
            bits = bits << 8 | u64::from(b);
            if (0..8).any(|pad| bits >> pad & 0xffff_ffff_ffff == BZIP2_END) {
                // Then a CRC of 32 bits, which ends as many bits before a
                // whole byte.
                let end = at + i as u64 + 5;
                // pbzip2 makes a stream of each block; `bzip2` reads on too,
                // but only where all four of these are right.
                let mut next = [0; 4];
                input.peek(end, &mut next)?;
                if !matches!(next, [b'B', b'Z', b'h', b'1'..=b'9']) {
                    return Ok(Some(input.from(end)));
                }
            }
        }
        at += n as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn suffixes_are_mondos_and_nothing_else() {
        assert_eq!(Codec::from_suffix("gz"), Some(Some(Codec::Gzip)));
        assert_eq!(Codec::from_suffix(""), Some(None));
        assert_eq!(Codec::from_suffix("zst"), None);
        assert_eq!(Codec::from_suffix("(null)"), None);
    }

    #[test]
    fn magic_numbers_tell_all_but_lzma() {
        assert_eq!(Codec::from_magic(b"\x1f\x8b\x08"), Some(Codec::Gzip));
        assert_eq!(Codec::from_magic(b"BZh9"), Some(Codec::Bzip2));
        assert_eq!(Codec::from_magic(b"\xfd7zXZ\0\0"), Some(Codec::Xz));
        assert_eq!(
            Codec::from_magic(b"\x89LZO\0\r\n\x1a\n\x10"),
            Some(Codec::Lzop)
        );
        assert_eq!(Codec::from_magic(b"]\0\0\x80\0"), None);
        assert_eq!(Codec::from_magic(b""), None);
    }

    #[test]
    fn a_missing_program_is_named() {
        let none = Tools::default();
        assert_eq!(none.missing(Codec::Gzip), None);
        assert_eq!(none.missing(Codec::Lzma), Some("xz"));
        assert_eq!(none.missing(Codec::Lzop), Some("lzop"));
    }

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    fn unpack(codec: Codec, packed: &[u8]) -> (Vec<u8>, Result<Tail, String>) {
        let input = Range::whole(Arc::new(packed.to_vec()));
        let mut r = open(codec, input, &tools(), 1 << 20).unwrap();
        let mut out = Vec::new();
        let _ = r.read_to_end(&mut out);
        (out, r.finish())
    }

    fn zero_tail(zeros: u64) -> Tail {
        Tail {
            zeros,
            other: false,
        }
    }

    /// `bzip2`'s and `xz`'s output for nothing and for "hello".  The first
    /// ends in a CRC of zeros.
    const BZIP2: [&[u8]; 2] = [
        b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0",
        b"BZh91AY&SY\x19\x31\x65\x3d\0\0\0\x81\0\x02\x44\xa0\0\x21\x9a\x68\
          \x33\x4d\x07\x33\x8b\xb9\x22\x9c\x28\x48\x0c\x98\xb2\x9e\x80",
    ];

    #[test]
    fn zeros_after_a_bzip2_stream_are_told_from_its_own() {
        if tools().missing(Codec::Bzip2).is_some() {
            eprintln!("skipped: bzip2 isn't installed");
            return;
        }
        for (stream, plain) in BZIP2.iter().zip([&b""[..], b"hello"]) {
            for zeros in [0, 1, 2, 5, 6, 40, 70_000] {
                let mut p = stream.to_vec();
                p.resize(p.len() + zeros, 0);
                let zeros = zeros as u64;
                let got = unpack(Codec::Bzip2, &p);
                assert_eq!(got, (plain.to_vec(), Ok(zero_tail(zeros))));
            }
            for tail in [&b"x"[..], b"\0\0x", b"x\0\0\0", b"\0x\0\0\0\0\0\0"] {
                let (_, end) = unpack(Codec::Bzip2, &[stream, tail].concat());
                assert!(end.unwrap_err().contains("follow"), "{tail:?}");
            }
            for n in 0..stream.len() {
                assert!(unpack(Codec::Bzip2, &stream[..n]).1.is_err(), "{n}");
            }
        }
    }

    #[test]
    fn what_follows_a_whole_set_is_told_and_not_an_error() {
        if tools().missing(Codec::Bzip2).is_some() {
            eprintln!("skipped: bzip2 isn't installed");
            return;
        }
        let read = |packed: Vec<u8>| {
            let input = Range::whole(Arc::new(packed));
            let rest = after_bzip2(&input).unwrap().map(|r| r.left());
            let mut r = open_set(Codec::Bzip2, input, &tools()).unwrap();
            let mut out = Vec::new();
            let _ = r.read_to_end(&mut out);
            (out, r.finish().map(|t| t.other), rest)
        };
        for (stream, plain) in BZIP2.iter().zip([&b""[..], b"hello"]) {
            assert_eq!(read(stream.to_vec()), (plain.to_vec(), Ok(false), Some(0)));
            // One that the pipe can't hold as well: bzip2 reads no further.
            // A header that isn't one is where bzip2 stops too.
            let level = [b"BZh\x79", &stream[4..]].concat();
            let rubbish = b"rubbish".repeat(50_000);
            for tail in [&b"x"[..], b"\0\0x", &rubbish, b"BZh0", &level] {
                let n = tail.len() as u64;
                let got = read([stream, tail].concat());
                assert_eq!(got, (plain.to_vec(), Ok(true), Some(n)));
                // As pbzip2 makes them.
                let got = read([stream, *stream, tail].concat());
                assert_eq!(got, (plain.repeat(2), Ok(true), Some(n)));
            }
            for n in 0..stream.len() {
                assert!(read(stream[..n].to_vec()).1.is_err(), "{n}");
                let short = read([&stream[..n], b"x", &stream[n + 1..], b"rubbish"].concat());
                // Not every bit of a stream has a say in what comes out.
                assert!(short.1.is_err() || short.0 == plain, "{n}");
            }
        }
    }

    #[test]
    fn zeros_after_an_xz_stream_are_kept_from_xz() {
        let Some(xz) = tools().xz else {
            eprintln!("skipped: xz isn't installed");
            return;
        };
        let pack = |format: &str| {
            let input = Range::whole(Arc::new(b"hello".to_vec()));
            let mut c = Child::start(&xz, &["-c", format], input, 1 << 20).unwrap();
            let mut out = Vec::new();
            c.read_to_end(&mut out).unwrap();
            out
        };
        let stream = pack("--format=xz");
        for zeros in [0, 1, 3, 4, 50] {
            let mut p = stream.clone();
            p.resize(p.len() + zeros, 0);
            let zeros = zeros as u64;
            let got = unpack(Codec::Xz, &p);
            assert_eq!(got, (b"hello".to_vec(), Ok(zero_tail(zeros))));
        }
        assert!(
            unpack(Codec::Xz, &[&stream[..], b"YZ\0"].concat())
                .1
                .is_err()
        );
        for n in 0..stream.len() {
            assert!(unpack(Codec::Xz, &stream[..n]).1.is_err(), "{n}");
        }
        // The old form has no such end to look for.
        let stream = pack("--format=lzma");
        assert_eq!(
            unpack(Codec::Lzma, &stream),
            (b"hello".to_vec(), Ok(Tail::default()))
        );
        let (out, end) = unpack(Codec::Lzma, &[&stream[..], &[0; 50]].concat());
        assert_eq!(out, b"hello");
        assert!(end.is_err());
    }

    #[test]
    fn a_program_that_is_missing_is_an_error_not_a_guess() {
        let input = Range::whole(Arc::new(Vec::new()));
        let e = open(Codec::Lzop, input, &Tools::default(), 1)
            .err()
            .unwrap();
        assert_eq!(e.to_string(), "lzop isn't installed");
    }
}
