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
        // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    use crate::source::Source;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::Arc;

    const ALL: [Codec; 5] = [
        Codec::Gzip,
        Codec::Bzip2,
        Codec::Lzop,
        Codec::Lzma,
        Codec::Xz,
    ];

    /// A gzip stream of "hello", in a stored block: not what `gzip` makes.
    const GZIP: &[u8] =
        b"\x1f\x8b\x08\0\0\0\0\0\0\x03\x01\x05\0\xfa\xffhello\x86\xa6\x10\x36\x05\0\0\0";

    /// `bzip2`'s output for nothing and for "hello", and what was packed.
    /// The first ends in a CRC of zeros.
    const BZIP2: [(&[u8], &[u8]); 2] = [
        (b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0", b""),
        (
            b"BZh91AY&SY\x19\x31\x65\x3d\0\0\0\x81\0\x02\x44\xa0\0\x21\x9a\x68\
              \x33\x4d\x07\x33\x8b\xb9\x22\x9c\x28\x48\x0c\x98\xb2\x9e\x80",
            b"hello",
        ),
    ];

    fn range(bytes: &[u8]) -> Range {
        Range::whole(Arc::new(bytes.to_vec()))
    }

    /// A medium with one byte, at BAD, that can't be read.
    struct Scratched {
        bytes: Vec<u8>,
        bad: u64,
    }

    impl Source for Scratched {
        fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
            let n = self.bytes.read_at(buf, pos)?;
            if (pos..pos + n as u64).contains(&self.bad) {
                return Err(io::Error::other("a scratch"));
            }
            Ok(n)
        }
        fn size(&self) -> u64 {
            self.bytes.size()
        }
    }

    fn scratched(bytes: &[u8], bad: u64) -> Range {
        let bytes = bytes.to_vec();
        Range::whole(Arc::new(Scratched { bytes, bad }))
    }

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    fn is_missing(codec: Codec) -> bool {
        let missing = tools().missing(codec);
        if let Some(name) = missing {
            eprintln!("skipped: {name} isn't installed");
        }
        missing.is_some()
    }

    fn read_all(mut stream: Box<dyn Unpack>) -> (Vec<u8>, Result<Tail, String>) {
        let mut out = Vec::new();
        // An error here is one of `finish` too.
        let _ = stream.read_to_end(&mut out);
        (out, stream.finish())
    }

    fn unpack(codec: Codec, packed: &[u8]) -> (Vec<u8>, Result<Tail, String>) {
        read_all(open(codec, range(packed), &tools(), 1 << 20).unwrap())
    }

    /// STREAM with each number of ZEROS behind it gives PLAIN and that number.
    fn assert_zeros_are_counted(codec: Codec, stream: &[u8], plain: &[u8], zeros: &[usize]) {
        for &n in zeros {
            let tail = Tail {
                zeros: n as u64,
                other: false,
            };
            let got = unpack(codec, &[stream, &vec![0; n]].concat());
            assert_eq!(got, (plain.to_vec(), Ok(tail)), "{codec:?}, {n} zeros");
        }
    }

    /// The end of a .bz2 stream: the magic number, CRC, and PAD zero bits up
    /// to a whole byte.  Always 11 bytes.
    fn bzip2_tail(crc: u32, pad: u32) -> Vec<u8> {
        let bits = ((0x1772_4538_5090 << 32) | u128::from(crc)) << pad;
        bits.to_be_bytes()[16 - 11..].to_vec()
    }

    #[test]
    fn suffixes_are_mondos_and_nothing_else() {
        // autorewritten
        assert_eq!(Codec::from_suffix(""), Some(None));
        let names = ["gz", "bz2", "lzo", "lzma", "xz"];
        assert_eq!(
            names.map(Codec::from_suffix),
            ALL.map(|codec| Some(Some(codec)))
        );
        for other in ["zst", "(null)", "GZ", ".gz", "bz"] {
            assert_eq!(Codec::from_suffix(other), None, "{other}");
        }
    }

    #[test]
    fn magic_numbers_tell_all_but_lzma() {
        // autorewritten
        for (magic, codec) in [
            (&b"\x1f\x8b"[..], Codec::Gzip),
            (b"BZh", Codec::Bzip2),
            (b"\x89LZO\0\r\n\x1a\n", Codec::Lzop),
            (b"\xfd7zXZ\0", Codec::Xz),
        ] {
            assert_eq!(Codec::from_magic(magic), Some(codec));
            assert_eq!(Codec::from_magic(&[magic, b"9\0"].concat()), Some(codec));
            for n in 0..magic.len() {
                assert_eq!(Codec::from_magic(&magic[..n]), None, "{codec:?}, {n}");
            }
        }
        assert_eq!(Codec::from_magic(b"]\0\0\x80\0"), None);
        assert_eq!(Codec::from_magic(b"\0BZh9"), None);
    }

    #[test]
    fn a_program_is_the_first_file_of_its_name() {
        // autorewritten
        assert_eq!(TOOL_DIRS, ["/usr/bin", "/bin", "/usr/local/bin"]);
        let top = std::env::temp_dir().join(format!("bko-mondo-codec-{}", std::process::id()));
        let (a, b) = (top.join("a"), top.join("b"));
        // A directory is no program, a link to a file is.
        fs::create_dir_all(a.join("bzip2")).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(b.join("bzip2"), "").unwrap();
        fs::write(b.join("lzop"), "").unwrap();
        symlink("../b/lzop", a.join("lzop")).unwrap();
        let both = Tools::find(&[&a, &b]);
        let turned = Tools::find(&[&b, &a]);
        fs::remove_dir_all(&top).unwrap();
        assert_eq!(both.bzip2, Some(b.join("bzip2")));
        assert_eq!(both.lzop, Some(a.join("lzop")));
        assert_eq!(both.xz, None);
        assert_eq!(turned.lzop, Some(b.join("lzop")));
    }

    #[test]
    fn a_missing_program_is_named_before_anything_is_read() {
        // autorewritten
        let none = Tools::default();
        let names = [None, Some("bzip2"), Some("lzop"), Some("xz"), Some("xz")];
        assert_eq!(ALL.map(|codec| none.missing(codec)), names);
        let all = Tools {
            bzip2: Some("/nowhere/bzip2".into()),
            lzop: Some("/nowhere/lzop".into()),
            xz: Some("/nowhere/xz".into()),
        };
        assert_eq!(ALL.map(|codec| all.missing(codec)), [None; 5]);
        let lzop = Tools {
            lzop: all.lzop.clone(),
            ..Tools::default()
        };
        let names_but_lzop = [None, Some("bzip2"), None, Some("xz"), Some("xz")];
        assert_eq!(ALL.map(|codec| lzop.missing(codec)), names_but_lzop);

        let error = |codec, tools: &Tools| {
            let opened = open(codec, scratched(b"x", 0), tools, 1);
            opened.err().map(|e| e.to_string())
        };
        // gzip is ours, and reads nothing yet.
        assert_eq!(error(Codec::Gzip, &none), None);
        for (codec, name) in ALL.into_iter().zip(names).skip(1) {
            let name = name.unwrap();
            assert_eq!(
                error(codec, &none).unwrap(),
                format!("{name} isn't installed")
            );
            // The end of these two is looked for before the program starts.
            let begins = if matches!(codec, Codec::Bzip2 | Codec::Xz) {
                "a scratch".to_string()
            } else {
                format!("{name} can't be started")
            };
            let e = error(codec, &all).unwrap();
            assert!(e.starts_with(&begins), "{codec:?}: {e}");
        }
    }

    #[test]
    fn a_stream_gives_no_more_than_its_limit() {
        // autorewritten
        assert_eq!(STREAM_MAX, 16 * 1024 * 1024 * 1024 * 1024);
        for (codec, packed) in [(Codec::Gzip, GZIP), (Codec::Bzip2, BZIP2[1].0)] {
            if is_missing(codec) {
                continue;
            }
            let upto = |limit| read_all(open(codec, range(packed), &tools(), limit).unwrap());
            assert_eq!(upto(5), (b"hello".to_vec(), Ok(Tail::default())));
            let (out, end) = upto(4);
            assert_eq!(out, b"hell");
            assert!(end.unwrap_err().contains("over 4 bytes"), "{codec:?}");
        }
    }

    #[test]
    fn zeros_are_looked_for_from_the_end() {
        // autorewritten
        for len in [0, 1, 65_536] {
            for zeros in [0, 1, 65_535, 65_536, 65_537] {
                let bytes = [vec![1; len], vec![0; zeros]].concat();
                assert_eq!(zeros_from(&range(&bytes)).unwrap(), len as u64, "{zeros}");
            }
        }
        // Counted from where the range is, and only up to its end.
        let part = Range::new(Arc::new(b"777\0\x007\0\0\x007".to_vec()), 2, 7);
        assert_eq!(zeros_from(&part).unwrap(), 4);
        assert!(zeros_from(&scratched(b"7\0\0", 1)).is_err());
    }

    #[test]
    fn an_xz_stream_ends_in_yz() {
        // autorewritten
        for (bytes, end) in [
            (&b"..YZ"[..], 4),
            (b"..YZ\0\0\0", 4),
            (b"YZ\0", 2),
            // No stream, so all of it is xz's to judge.
            (b"", 0),
            (b"\0\0\0", 3),
            (b"Z\0", 2),
            (b"YZ.\0\0", 5),
            (b"Y\0Z\0", 4),
        ] {
            assert_eq!(xz_end(&range(bytes)).unwrap(), end, "{bytes:?}");
        }
    }

    #[test]
    fn a_bzip2_streams_own_zeros_are_no_tail() {
        // autorewritten
        let end = |bytes: &[u8]| bzip2_end(&range(bytes)).unwrap();
        for pad in 0..8 {
            for crc in [0, 1 << 31, 0x1234_0000, 0x1234_5600, 0x1234_5678] {
                let stream = [b"BZh9..", &bzip2_tail(crc, pad)[..]].concat();
                for zeros in [0, 1, 2, 5, 6, 40] {
                    let followed = [&stream[..], &vec![0; zeros]].concat();
                    assert_eq!(end(&followed), 6 + 11, "{crc:x}, {pad}, {zeros}");
                }
            }
            // Without zeros after the CRC up to a whole byte it is no end.
            if pad > 0 {
                let mut stream = bzip2_tail(0, pad);
                stream[10] |= 1;
                stream.push(0);
                assert_eq!(end(&stream), 12, "{pad}");
            }
        }
        // The shortest there can be, and no stream at all.
        assert_eq!(end(b"\x17\x72\x45\x38\x50\x90\0\0\0\0\0"), 10);
        assert_eq!(end(b"hello\0\0"), 7);
        for n in 0..20 {
            assert_eq!(end(&vec![0; n]), n as u64);
        }
    }

    #[test]
    fn what_lies_behind_a_bzip2_stream_is_found_at_any_bit() {
        // autorewritten
        let behind = |parts: &[&[u8]]| {
            let rest = after_bzip2(&range(&parts.concat())).unwrap();
            rest.map(|mut rest| {
                let mut bytes = Vec::new();
                rest.read_to_end(&mut bytes).unwrap();
                bytes
            })
        };
        let rubbish = Some(b"rubbish".to_vec());
        for pad in 0..8 {
            let tail = &bzip2_tail(0x1234_5678, pad)[..];
            assert_eq!(behind(&[tail]), Some(vec![]));
            // As pbzip2 makes them.
            let two = [tail, b"BZh1", tail, b"BZh9", tail, b"rubbish"];
            assert_eq!(behind(&two), rubbish, "{pad}");
            // The number lies across two blocks of what is read.
            let late = [&vec![b'.'; 65_530][..], tail, b"rubbish"];
            assert_eq!(behind(&late), rubbish, "{pad}");
            // The CRC is cut short: that is for bzip2 to say.
            assert_eq!(behind(&[&tail[..9]]), Some(vec![]));
            assert_eq!(behind(&[tail, b"BZh9"]), None);
            for other in [&b"BZh"[..], b"BZh0", b"BZh:", b"BZH9", b"\0BZh9"] {
                assert_eq!(behind(&[tail, other]), Some(other.to_vec()));
            }
        }
        assert_eq!(behind(&[]), None);
        assert_eq!(behind(&[b"BZh9 and no end"]), None);
    }

    #[test]
    fn a_scratch_behind_a_bzip2_stream_counts_only_near_it() {
        // The stream ends where the first block that is read does.
        let mut bytes = vec![b'.'; 65_536 - 11];
        bytes.extend(bzip2_tail(0, 0));
        bytes.extend(b"rubbish");
        for (bad, is_error) in [(0, true), (65_535, true), (65_539, true), (65_540, false)] {
            let rest = after_bzip2(&scratched(&bytes, bad));
            assert_eq!(rest.is_err(), is_error, "{bad}");
        }
    }

    #[test]
    fn zeros_after_a_bzip2_stream_are_told_from_its_own() {
        // autorewritten
        if is_missing(Codec::Bzip2) {
            return;
        }
        for (stream, plain) in BZIP2 {
            let zeros = [0, 1, 2, 5, 6, 40, 70_000];
            assert_zeros_are_counted(Codec::Bzip2, stream, plain, &zeros);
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
        // autorewritten
        // Only for .bz2.
        let gzip = range(&[GZIP, b"x"].concat());
        let (_, end) = read_all(open_set(Codec::Gzip, gzip, &tools()).unwrap());
        assert!(end.is_err());
        if is_missing(Codec::Bzip2) {
            return;
        }
        // What was unpacked, whether something follows, and how much.
        let read = |packed: &[u8]| {
            let input = range(packed);
            let rest = after_bzip2(&input).unwrap().map(|rest| rest.left());
            let (out, end) = read_all(open_set(Codec::Bzip2, input, &tools()).unwrap());
            (out, end.map(|tail| tail.other), rest)
        };
        for (stream, plain) in BZIP2 {
            assert_eq!(read(stream), (plain.to_vec(), Ok(false), Some(0)));
            // One that the pipe can't hold as well: bzip2 reads no further.
            // A header that isn't one is where bzip2 stops too.
            let rubbish = b"rubbish".repeat(50_000);
            let no_level = [b"BZh\x79", &stream[4..]].concat();
            for tail in [&b"x"[..], b"\0\0x", &rubbish, b"BZh0", &no_level] {
                let n = Some(tail.len() as u64);
                let got = read(&[stream, tail].concat());
                assert_eq!(got, (plain.to_vec(), Ok(true), n));
                // As pbzip2 makes them.
                let got = read(&[stream, stream, tail].concat());
                assert_eq!(got, (plain.repeat(2), Ok(true), n));
            }
            for n in 0..stream.len() {
                assert!(read(&stream[..n]).1.is_err(), "{n}");
                let mut damaged = [stream, b"rubbish"].concat();
                damaged[n] = b'x';
                let (out, end, _) = read(&damaged);
                // Not every bit of a stream has a say in what comes out.
                assert!(end.is_err() || out == plain, "{n}");
            }
        }
    }

    #[test]
    fn zeros_after_an_xz_stream_are_kept_from_xz() {
        // autorewritten
        if is_missing(Codec::Xz) {
            return;
        }
        let xz = tools().xz.unwrap();
        let pack = |format| {
            let mut packer = Child::start(&xz, &["-c", format], range(b"hello"), 1 << 20).unwrap();
            let mut out = Vec::new();
            packer.read_to_end(&mut out).unwrap();
            out
        };
        let stream = pack("--format=xz");
        assert_zeros_are_counted(Codec::Xz, &stream, b"hello", &[0, 1, 3, 4, 50]);
        let twice_ended = [&stream[..], b"YZ\0"].concat();
        assert!(unpack(Codec::Xz, &twice_ended).1.is_err());
        for n in 0..stream.len() {
            assert!(unpack(Codec::Xz, &stream[..n]).1.is_err(), "{n}");
        }

        // The old form has no such end to look for.
        let xz_stream = stream;
        let mut stream = pack("--format=lzma");
        assert!(unpack(Codec::Lzma, &xz_stream).1.is_err());
        assert!(unpack(Codec::Xz, &stream).1.is_err());
        assert_zeros_are_counted(Codec::Lzma, &stream, b"hello", &[0]);
        let (out, end) = unpack(Codec::Lzma, &[&stream[..], &[0; 50]].concat());
        assert_eq!(out, b"hello");
        assert!(end.is_err());

        // It says at 1 how much memory it wants.
        let mut wanting = |mib: u32| {
            stream[1..5].copy_from_slice(&(mib << 20).to_le_bytes());
            unpack(Codec::Lzma, &stream)
        };
        assert_eq!(wanting(192), (b"hello".to_vec(), Ok(Tail::default())));
        assert!(wanting(256).1.is_err());
    }
}
