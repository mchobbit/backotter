//! Reading the media: files at any position, and never through a symbolic
//! link or into a device, whatever a hostile medium has in a file's place.

use crate::sys;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;

/// Bytes at a position.  Set files are read this way so that a member can
/// be handed to a decompressor's thread, and passed over, without either
/// moving the other's place.
pub trait Source: Send + Sync {
    /// As `pread(2)` at POS: it can be short, and is 0 past the end.
    ///
    /// # Errors
    ///
    /// What the medium gives.
    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize>;
    /// Reads can end before it: a file's size is the one at the open.
    fn size(&self) -> u64;
}

/// A medium's file, with the size it had when `open_regular` opened it.
pub struct FileSource {
    file: File,
    size: u64,
}

impl Source for FileSource {
    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        self.file.read_at(buf, pos)
    }
    fn size(&self) -> u64 {
        self.size
    }
}

impl Source for Vec<u8> {
    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        // A `Cursor` can stand past the end, and reads nothing there.
        let mut bytes = io::Cursor::new(self);
        bytes.set_position(pos);
        bytes.read(buf)
    }
    fn size(&self) -> u64 {
        self.len() as u64
    }
}

/// Part of a `Source`, read from its start to its end.  It ends early only
/// where the source does; the caller compares lengths.
#[derive(Clone)]
pub struct Range {
    src: Arc<dyn Source>,
    /// Can be past the end: then nothing is left.
    pos: u64,
    end: u64,
}

impl Range {
    /// LEN bytes from POS, cut at the source's end.
    pub fn new(src: Arc<dyn Source>, pos: u64, len: u64) -> Self {
        let end = pos.saturating_add(len).min(src.size());
        Self { src, pos, end }
    }

    pub fn whole(src: Arc<dyn Source>) -> Self {
        Self::new(src, 0, u64::MAX)
    }

    pub fn left(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }

    /// The bytes OFF past where it is, without moving; short only at its
    /// end, or where the source ends early.
    ///
    /// # Errors
    ///
    /// What the medium gives.
    pub fn peek(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        // autorewritten
        let mut ahead = self.from(off);
        let mut n = 0;
        while n < buf.len() {
            match ahead.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(more) => n += more,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(n)
    }

    /// What is left of it OFF past where it is.
    #[must_use]
    pub fn from(&self, off: u64) -> Self {
        Self {
            pos: self.pos.saturating_add(off),
            ..self.clone()
        }
    }

    /// Ends it LEN bytes from here, if it doesn't end before.
    pub fn truncate(&mut self, len: u64) {
        self.end = self.end.min(self.pos.saturating_add(len));
    }
}

impl Read for Range {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // autorewritten
        let left = usize::try_from(self.left()).unwrap_or(usize::MAX);
        let want = left.min(buf.len());
        // A source isn't asked for 0 bytes: even then it could give an error.
        if want == 0 {
            return Ok(0);
        }
        let n = self.src.read_at(&mut buf[..want], self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

/// The regular file REL below TOP, a medium's directory.  REL is one of our
/// own, or `archives/` and a name found there that has a form Mondo uses.
/// TOP itself can be a symbolic link: the user named it.
///
/// Anything else is only looked at, never opened: to open a device could
/// start something.
///
/// # Errors
///
/// TOP or REL isn't there (`NotFound`), or there is no permission; TOP isn't
/// a directory; REL or a directory on the way is a symbolic link; or REL
/// isn't a regular file.
pub fn open_regular(top: &Path, rel: &str) -> io::Result<FileSource> {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let top = sys::open_top(top)?;
    let dir = sys::open_dir_beneath(&top, dir.as_bytes())?;
    let file = sys::open_read(&dir, name.as_bytes())?;
    let size = file.metadata()?.len();
    Ok(FileSource { file, size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::EIO;
    use crate::target::testing::Tmp;
    use std::collections::VecDeque;
    use std::fs;
    use std::io::Seek;
    use std::os::unix::fs::symlink;
    use std::sync::Mutex;

    const DIGITS: &[u8] = b"0123456789";
    const EINTR: i32 = 4;

    /// What a read of the source does: gives so many bytes at the most, or
    /// fails with this error number.
    type Answer = Result<usize, i32>;

    /// The digits, on a medium that answers as told, and with all it's asked
    /// for after that.  It keeps a list of the calls.
    struct Told {
        size: u64,
        answers: Mutex<VecDeque<Answer>>,
        calls: Mutex<Vec<String>>,
    }

    impl Told {
        fn new(size: u64, answers: &[Answer]) -> Arc<Self> {
            Arc::new(Self {
                size,
                answers: Mutex::new(answers.to_vec().into()),
                calls: Mutex::default(),
            })
        }

        /// The calls since the last time.
        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.calls.lock().unwrap())
        }
    }

    impl Source for Told {
        fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
            let call = format!("{} at {pos}", buf.len());
            self.calls.lock().unwrap().push(call);
            let answer = self.answers.lock().unwrap().pop_front();
            let most = answer
                .unwrap_or(Ok(usize::MAX))
                .map_err(io::Error::from_raw_os_error)?;
            let n = most.min(buf.len());
            DIGITS.to_vec().read_at(&mut buf[..n], pos)
        }
        fn size(&self) -> u64 {
            self.calls.lock().unwrap().push("size".into());
            self.size
        }
    }

    /// What `left` says, and what there is.
    fn rest(mut r: Range) -> (u64, String) {
        let left = r.left();
        let mut out = String::new();
        r.read_to_string(&mut out).unwrap();
        (left, out)
    }

    #[test]
    fn a_source_gives_what_it_has_at_any_position() {
        // autorewritten
        let tmp = Tmp::new("source-read");
        let path = tmp.0.join("f");
        fs::write(&path, DIGITS).unwrap();
        let file = File::open(path).unwrap();
        // Not its real size, to see that nothing asks for that again.
        let file = FileSource { file, size: 7 };
        let bytes = DIGITS.to_vec();

        for src in [&file as &dyn Source, &bytes] {
            for (pos, want) in [
                (7, "789."),
                (2, "2345"),
                (6, "6789"),
                (9, "9..."),
                (10, "...."),
                (11, "...."),
                (1 << 32, "...."),
            ] {
                let mut buf = *b"....";
                let n = src.read_at(&mut buf, pos).unwrap();
                assert_eq!(buf, want.as_bytes(), "at {pos}");
                assert_eq!(n, want.trim_end_matches('.').len(), "at {pos}");
            }
        }
        assert_eq!(bytes.read_at(&mut [0; 4], u64::MAX).unwrap(), 0);
        assert_eq!((file.size(), bytes.size()), (7, 10));
        // Another thread can be reading: the file's own place isn't used.
        assert_eq!((&file.file).stream_position().unwrap(), 0);
    }

    #[test]
    fn a_range_stops_at_its_end_and_at_the_sources() {
        // autorewritten
        let src: Arc<dyn Source> = Arc::new(DIGITS.to_vec());
        for (pos, len, want) in [
            (2, 3, (3, "234")),
            (4, 0, (0, "")),
            (8, 2, (2, "89")),
            (8, 3, (2, "89")),
            (1, u64::MAX, (9, "123456789")),
            (10, 1, (0, "")),
            (50, 1, (0, "")),
            (u64::MAX, 1, (0, "")),
        ] {
            let (left, bytes) = rest(Range::new(src.clone(), pos, len));
            assert_eq!((left, bytes.as_str()), want, "{len} from {pos}");
        }
        assert_eq!(rest(Range::whole(src)), (10, "0123456789".into()));
    }

    #[test]
    fn a_range_is_cut_from_where_it_is() {
        // autorewritten
        let mut r = Range::new(Arc::new(DIGITS.to_vec()), 1, 8);
        r.read_exact(&mut [0; 2]).unwrap();
        for (n, before, after) in [
            (0, "", "345678"),
            (2, "34", "5678"),
            (5, "34567", "8"),
            (6, "345678", ""),
            (7, "345678", ""),
            (u64::MAX, "345678", ""),
        ] {
            let mut cut = r.clone();
            cut.truncate(n);
            assert_eq!(rest(cut), (before.len() as u64, before.into()), "{n}");
            assert_eq!(rest(r.from(n)), (after.len() as u64, after.into()), "{n}");
        }
        assert_eq!(rest(r), (6, "345678".into()));
    }

    #[test]
    fn a_position_past_the_end_gives_nothing_and_never_wraps() {
        // autorewritten
        for (size, pos, left) in [(10, 50, 0), (u64::MAX, u64::MAX - 3, 3)] {
            let r = Range::new(Told::new(size, &[]), pos, 9);
            assert_eq!(r.left(), left, "{pos}");
            for off in [left, left + 1, u64::MAX] {
                assert_eq!(r.from(off).left(), 0, "{off} from {pos}");
                assert_eq!(r.peek(off, &mut [0]).unwrap(), 0, "{off} from {pos}");
                let mut cut = r.clone();
                cut.truncate(off);
                assert_eq!(cut.left(), left, "{off} from {pos}");
            }
        }
    }

    #[test]
    fn a_read_asks_the_source_once_and_moves_by_what_it_gave() {
        // autorewritten
        let src = Told::new(10, &[Ok(2), Err(EINTR), Err(EIO), Ok(0)]);
        let mut r = Range::new(src.clone(), 3, 5);
        assert_eq!(src.calls(), ["size"]);

        let mut buf = [0; 4];
        let mut read = || r.read(&mut buf).map_err(|e| e.raw_os_error().unwrap());
        let got = [read(), read(), read(), read(), read()];
        assert_eq!(got, [Ok(2), Err(EINTR), Err(EIO), Ok(0), Ok(3)]);
        let again = "3 at 5";
        assert_eq!(src.calls(), ["4 at 3", again, again, again, again]);
        assert_eq!(&buf[..3], b"567");

        // At its end, or without room, there is nothing to ask for.
        assert_eq!(r.read(&mut buf).unwrap(), 0);
        assert!(src.calls().is_empty());
        let mut whole = Range::whole(src.clone());
        assert_eq!(whole.read(&mut []).unwrap(), 0);
        whole.truncate(5);
        assert_eq!(whole.from(1).left(), 4);
        assert_eq!(src.calls(), ["size"]);
    }

    #[test]
    fn a_look_ahead_fills_the_buffer_and_does_not_move_the_range() {
        // autorewritten
        type Case<'a> = (&'a [Answer], u64, Result<&'a str, i32>, &'a [&'a str]);
        let cases: [Case<'_>; 8] = [
            (&[], 0, Ok("3456"), &["4 at 3"]),
            (
                &[Ok(1), Err(EINTR), Ok(2)],
                1,
                Ok("4567"),
                &["4 at 4", "3 at 5", "3 at 5", "1 at 7"],
            ),
            // The range's end, though the source has more.
            (&[], 4, Ok("78.."), &["2 at 7"]),
            (&[], 6, Ok("...."), &[]),
            (&[], u64::MAX, Ok("...."), &[]),
            // The source ends before its size.
            (&[Ok(1), Ok(0)], 0, Ok("3..."), &["4 at 3", "3 at 4"]),
            (&[Err(EIO)], 0, Err(EIO), &["4 at 3"]),
            (&[Ok(1), Err(EIO)], 0, Err(EIO), &["4 at 3", "3 at 4"]),
        ];
        for (answers, off, want, calls) in cases {
            let src = Told::new(10, answers);
            let r = Range::new(src.clone(), 3, 6);
            src.calls();

            let mut buf = *b"....";
            let got = r.peek(off, &mut buf);
            let got = got.map_err(|e| e.raw_os_error().unwrap());
            let len = want.map(|s| s.trim_end_matches('.').len());
            assert_eq!(got, len, "{answers:?}, {off}");
            if let Ok(want) = want {
                assert_eq!(buf, want.as_bytes(), "{answers:?}, {off}");
            }
            assert_eq!(src.calls(), calls, "{answers:?}, {off}");
            assert_eq!(rest(r), (6, "345678".into()));
        }
    }

    #[test]
    fn only_a_regular_file_is_opened_and_no_link_followed() {
        // autorewritten
        const FIFO: u32 = 0o010_600;
        const SOCKET: u32 = 0o140_600;

        let tmp = Tmp::new("source-open");
        let top = tmp.0.join("cd");
        let archives = top.join("archives");
        fs::create_dir_all(archives.join("deep")).unwrap();
        fs::write(tmp.0.join("outside"), "").unwrap();
        fs::write(top.join("f"), "at the top").unwrap();
        fs::write(archives.join("deep/f"), "below").unwrap();
        symlink("deep/f", archives.join("link")).unwrap();
        symlink("archives", top.join("link")).unwrap();
        symlink("cd", tmp.0.join("link")).unwrap();
        let dir = sys::open_top(&archives).unwrap();
        sys::make_node(&dir, b"socket", SOCKET, 0, 0).unwrap();
        sys::make_node(&dir, b"fifo", FIFO, 0, 0).unwrap();

        let open = |top: &Path, rel| {
            let src = open_regular(top, rel)?;
            Ok::<_, io::Error>(rest(Range::whole(Arc::new(src))))
        };
        assert_eq!(open(&top, "f").unwrap(), (10, "at the top".into()));
        assert_eq!(open(&top, "archives/deep/f").unwrap(), (5, "below".into()));
        // The user can name the medium by a link.
        let linked = open(&tmp.0.join("link"), "archives/deep/f");
        assert_eq!(linked.unwrap(), (5, "below".into()));

        // To open a socket gives an error of its own, so this one means that
        // it was only looked at.
        for rel in [
            "archives/socket",
            "archives/fifo",
            "archives/link",
            "link",
            "archives",
            "archives/",
            "",
        ] {
            let e = open(&top, rel).unwrap_err();
            assert_eq!(e.to_string(), "not a regular file", "{rel:?}");
        }
        let device = open(Path::new("/dev"), "null").unwrap_err();
        assert_eq!(device.to_string(), "not a regular file");

        // Which error a link on the way gives depends on the kernel.
        let link = open(&top, "link/deep/f").unwrap_err().raw_os_error();
        assert!(matches!(link, Some(sys::ELOOP | sys::ENOTDIR)), "{link:?}");
        open(&top, "../outside").unwrap_err();
        let kind = |top: &Path, rel| open(top, rel).unwrap_err().kind();
        assert_eq!(kind(&top, "gone"), io::ErrorKind::NotFound);
        assert_eq!(kind(&top, "gone/f"), io::ErrorKind::NotFound);
        assert_eq!(kind(&tmp.0.join("gone"), "f"), io::ErrorKind::NotFound);
        assert_eq!(kind(&top, "f/f"), io::ErrorKind::NotADirectory);
        assert_eq!(kind(&top.join("f"), ""), io::ErrorKind::NotADirectory);
    }

    #[test]
    fn a_file_keeps_its_first_size_and_gives_its_errors() {
        // autorewritten
        let tmp = Tmp::new("source-size");
        let path = tmp.0.join("f");
        fs::write(&path, "12345").unwrap();
        let src = Arc::new(open_regular(&tmp.0, "f").unwrap());
        for (now, found) in [("1234567", "12345"), ("123", "123")] {
            fs::write(&path, now).unwrap();
            assert_eq!(rest(Range::whole(src.clone())), (5, found.into()));
        }

        let file = File::open(&tmp.0).unwrap();
        let e = FileSource { file, size: 1 }.read_at(&mut [0], 0);
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::IsADirectory);
    }
}
