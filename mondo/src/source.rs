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

    #[test]
    fn a_range_stops_at_its_end_and_at_the_sources() {
        let src: Arc<dyn Source> = Arc::new(b"0123456789".to_vec());
        let read = |pos, len| {
            let mut out = Vec::new();
            Range::new(src.clone(), pos, len)
                .read_to_end(&mut out)
                .unwrap();
            out
        };
        assert_eq!(read(2, 3), b"234");
        assert_eq!(read(8, 50), b"89");
        assert_eq!(read(50, 1), b"");
        assert_eq!(read(1, u64::MAX), b"123456789");
        assert_eq!(Range::new(src.clone(), 50, 1).left(), 0);
    }

    #[test]
    fn a_look_ahead_does_not_move_a_range_or_leave_it() {
        let mut r = Range::new(Arc::new(b"0123456789".to_vec()), 2, 6);
        let mut b = [0; 4];
        assert_eq!(r.peek(1, &mut b).unwrap(), 4);
        assert_eq!(&b, b"3456");
        assert_eq!(r.peek(4, &mut b).unwrap(), 2);
        assert_eq!(r.peek(u64::MAX, &mut b).unwrap(), 0);
        r.truncate(100);
        assert_eq!(r.left(), 6);
        r.truncate(3);
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"234");
    }

    #[test]
    fn a_link_or_a_directory_in_a_files_place_is_not_read() {
        let top = std::env::temp_dir().join(format!("bko-mondo-source-{}", std::process::id()));
        std::fs::create_dir_all(top.join("archives")).unwrap();
        std::fs::write(top.join("archives/f"), b"x").unwrap();
        std::os::unix::fs::symlink("f", top.join("archives/l")).unwrap();
        std::os::unix::fs::symlink("archives", top.join("a")).unwrap();
        // To open a socket gives ENXIO, so any other error means that it was
        // only looked at: opening a device can start or change something.
        let _socket = std::os::unix::net::UnixListener::bind(top.join("archives/s")).unwrap();
        let socket = open_regular(&top, "archives/s").err().unwrap();
        let ok = |rel| open_regular(&top, rel).is_ok();
        let got = [
            ok("archives/f"),
            ok("archives/l"),
            ok("a/f"),
            ok("archives"),
            ok("no"),
        ];
        std::fs::remove_dir_all(&top).unwrap();
        assert_eq!(got, [true, false, false, false, false]);
        assert_eq!(socket.raw_os_error(), None, "{socket}");
    }
}
