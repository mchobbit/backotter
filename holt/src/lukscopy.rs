//! dump reads a LUKS container's header with cryptsetup on a private copy of
//! its header area, never on the source itself.  cryptsetup writes to what
//! it is given: whenever it loads a LUKS2 header as root, by any command
//! (`luksHeaderBackup`, `open --test-passphrase`), it repairs a damaged copy
//! of the two from the other, and an older one from the newer
//! (libcryptsetup's `LUKS2_disk_hdr_read`; a real guest's dump did, HoltTest1
//! run lu2a).  A dump describes the source; it doesn't change it.
//!
//! The copy is what cryptsetup reads of the container without activating it:
//! both metadata copies and the keyslots area (LUKS1: up to the last
//! keyslot's end), in a file as long as the container (a hole after them).
//! Tried on image files with cryptsetup 2.7.5, 2.8.4 and 2.8.9 (2026-12-22):
//! healthy, either copy damaged, LUKS1, a detached header, 4096-byte
//! sectors, 4 MiB metadata copies, a 100 MiB keyslots area, tokens, the
//! requirement `opal` and one unknown.  Both commands answer as on the
//! source, the header backup is the same byte for byte (but a repaired
//! copy's new random salt and its checksum), and the source's bytes stay.
//!
//! It has keyslots in it, so it never gets a name: an anonymous file in RAM
//! (memfd, mode 0600), which cryptsetup opens through /proc and which is
//! gone when bko-holt closes it or ends, however it ends.
//!
//! Where no copy can be made (no memfd: not Linux; no /proc of ours), or
//! cryptsetup fails on it (a keyslot cipher it needs dm-crypt for), it runs
//! on the source only with both copies seen whole on the disk, when it
//! writes nothing there; else not at all, and the dump says why.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, FileSource, be16, be32, be64, sub};
use crate::json::Value;
use crate::luksheader::{copy_content, header_copy};
use crate::sys::Sys;
use std::fs::File;

/// The two copies of a LUKS2 header's metadata, the better state first: the
/// `max` of two is the worse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Copies {
    /// Both whole and of one age, or LUKS1, which has one: cryptsetup
    /// writes nothing.
    Whole,
    /// One that cryptsetup would write again from the other: which, and
    /// what is wrong with it.
    Bad(&'static str, &'static str),
    /// Neither is whole (cryptsetup reads no header, and writes none), or
    /// the container can't be read.
    Unknown,
}

/// What a container's start says of its header.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    copies: Copies,
    /// How far the header goes, by the larger of the whole copies: cryptsetup
    /// may take either.
    far: Option<u64>,
    /// The LUKS UUID a whole LUKS2 copy has.
    uuid: Option<String>,
    /// Where the blocks are that were asked for and couldn't be read
    /// (`start`).
    bad: Vec<usize>,
}

/// The header SRC starts with.
fn read(src: &dyn ByteSource) -> Seen {
    let (b, bad) = start(src);
    seen(&b, bad)
}

/// What B, a container's `start`, says of its header, BAD being where it
/// couldn't be read.
fn seen(b: &[u8], bad: Vec<usize>) -> Seen {
    // autorewritten
    if version(b) == Some(1) {
        return Seen { copies: Copies::Whole, far: Some(luks1_end(b)), uuid: None, bad };
    }
    let first = whole(b, 0);
    // A whole first copy says where the second is.
    let second = match &first {
        Some((size, _)) => whole(b, *size),
        None => legal_offsets().find_map(|at| whole(b, at)),
    };
    // What is wrong with a copy that isn't whole, and ends at END.
    let fault = |end: usize| if bad.iter().any(|&at| at < end) { "unreadable" } else { "damaged" };
    let copies = match (&first, &second) {
        (Some((_, first)), Some((_, second))) => by_age(first, second),
        // With the first whole, whatever couldn't be read is the second's.
        (Some(_), None) => Copies::Bad("second", fault(usize::MAX)),
        // The second is as far in as it is long, so the first ends there.
        (None, Some((size, _))) => Copies::Bad("first", fault(*size)),
        (None, None) => Copies::Unknown,
    };
    let contents = || first.iter().chain(&second).map(|(_, content)| content);
    let far = contents().filter_map(crate::luksheader::hdr_and_areas).max();
    let uuid = contents().next().and_then(|c| c.get_str("uuid")).map(str::to_string);
    Seen { copies, far, uuid, bad }
}

/// The state of two whole copies, by their contents: cryptsetup writes the
/// older one again from the newer.
fn by_age(first: &Value, second: &Value) -> Copies {
    use std::cmp::Ordering;
    let age = |content: &Value| content.get_u64("sequence_id");
    match age(first).cmp(&age(second)) {
        Ordering::Equal => Copies::Whole,
        Ordering::Less => Copies::Bad("first", "older than the second"),
        Ordering::Greater => Copies::Bad("second", "older than the first"),
    }
}

/// The LUKS version B, a container's start, says at its first copy.
fn version(b: &[u8]) -> Option<u16> {
    (b.get(..6)? == b"LUKS\xba\xbe").then(|| be16(b, 6))
}

/// The size and content of the copy at AT of B, a container's `start`, when
/// it is whole.
fn whole(b: &[u8], at: usize) -> Option<(usize, Value)> {
    let copy = header_copy(b, at)?;
    Some((copy.len(), copy_content(copy)?))
}

/// Where cryptsetup looks for a second copy without a whole first one: the
/// sizes a copy can have, 16 KiB to 4 MiB.
fn legal_offsets() -> impl Iterator<Item = usize> {
    (14..=22).map(|n| 1_usize << n)
}

/// How far the LUKS1 header B goes: the end of the last keyslot's key
/// material, which is at its offset (in sectors), as long as the volume key
/// times its stripes.
fn luks1_end(b: &[u8]) -> u64 {
    // autorewritten
    // The eight keyslots, 48 bytes each, are the header's last.
    const SLOTS: [usize; 8] = [208, 256, 304, 352, 400, 448, 496, 544];
    let field = |at: usize| u64::from(be32(b, at));
    let key_bytes = field(108);
    let ends = SLOTS.map(|slot| {
        let (sector, stripes) = (field(slot.saturating_add(40)), field(slot.saturating_add(44)));
        sector.saturating_mul(512).saturating_add(stripes.saturating_mul(key_bytes))
    });
    // At least the block that the header itself is in, whatever they say.
    ends.into_iter().fold(4096, u64::max)
}

/// The state of the copies S found; Unknown for a container that can't be
/// opened.
fn state(s: Option<&Seen>) -> Copies {
    s.map_or(Copies::Unknown, |s| s.copies)
}

/// The start of the container SRC as far as its header's copies are in it,
/// and where what was asked for couldn't be read (`Reads`).  Only the copies
/// are read, the rest is zeros: a bad sector there costs nothing.
fn start(src: &dyn ByteSource) -> (Vec<u8>, Vec<usize>) {
    let mut r = Reads { src, bytes: Vec::new(), by_block: false, bad: Vec::new() };
    r.fetch(0, Reads::BLOCK);
    if version(&r.bytes) != Some(1) {
        fetch_luks2_copies(&mut r);
    }
    (r.bytes, r.bad)
}

/// The rest of a LUKS2 header's copies, R having the first block: the first
/// copy by the size it says, and the second after it, or without a whole
/// first one each at a legal offset that says it is one.  Also for a device
/// whose start has no LUKS magic: the second copy may still be there.
fn fetch_luks2_copies(r: &mut Reads<'_>) {
    // autorewritten
    let first_size = r.size_said(0);
    if version(&r.bytes) == Some(2) && Reads::COPY_SIZES.contains(&first_size) {
        r.fetch(Reads::BLOCK, first_size);
    }
    let second_at = match whole(&r.bytes, 0) {
        Some((size, _)) => vec![size],
        None => legal_offsets().collect(),
    };
    for at in second_at {
        let body = at.saturating_add(Reads::BLOCK);
        r.fetch(at, body);
        // (It is as far in as it is long.)
        if sub(&r.bytes, at, 6) == b"SKUL\xba\xbe" && r.size_said(at) == at {
            r.fetch(body, at.saturating_mul(2));
        }
    }
}

/// Reads parts of a device that may have bad sectors, each of which can take
/// a disk seconds to give up on, and past the page cache fails the whole
/// read it is in.  So after the first read that fails, a block at a time, and
/// after `MOST_BAD` blocks that fail, none.
struct Reads<'a> {
    src: &'a dyn ByteSource,
    /// What was read, at its offset; zeros where nothing was asked for.
    bytes: Vec<u8>,
    /// A read failed: only single blocks from now on.
    by_block: bool,
    /// Where the blocks that couldn't be read are: not tried again.
    bad: Vec<usize>,
}

impl Reads<'_> {
    const BLOCK: usize = 4096;
    const MOST_BAD: usize = 16;
    /// The legal sizes of a copy.
    const COPY_SIZES: std::ops::RangeInclusive<usize> = 16 << 10..=4 << 20;
    /// What a block that couldn't be read is filled with.  No block of a
    /// whole copy is all 0xff (all zeros, the end of its JSON area may be):
    /// it damages the copy it is in, and hides no other.
    const UNREAD: u8 = 0xff;

    /// Reads the bytes from FROM to TO, or to the device's end.
    fn fetch(&mut self, from: usize, to: usize) {
        // autorewritten
        let to = to.min(usize::try_from(self.src.size()).unwrap_or(usize::MAX));
        if to <= from {
            return;
        }
        if self.bytes.len() < to {
            self.bytes.resize(to, 0);
        }
        let Some(into) = self.bytes.get_mut(from..to) else {
            return;
        };
        if !self.by_block && into.len() > Self::BLOCK {
            if let Some(got) = self.src.read_exact_at(from as u64, into.len()) {
                into.copy_from_slice(&got);
                return;
            }
            self.by_block = true;
        }
        for (block, at) in into.chunks_mut(Self::BLOCK).zip((from..).step_by(Self::BLOCK)) {
            block.fill(Self::UNREAD);
            if self.bad.len() >= Self::MOST_BAD || self.bad.contains(&at) {
                continue;
            }
            if let Some(got) = self.src.read_exact_at(at as u64, block.len()) {
                block.copy_from_slice(&got);
            } else {
                self.bad.push(at);
                self.by_block = true;
            }
        }
    }

    /// The size that the copy at AT says it has.
    fn size_said(&self, at: usize) -> usize {
        usize::try_from(be64(&self.bytes, at.saturating_add(8))).unwrap_or(0)
    }
}

/// A LUKS container dump runs cryptsetup for.
pub(crate) struct Header<'a> {
    node: &'a str,
    copies: Copies,
    /// The private copy, or why there is none.
    copy: Result<File, NoCopy>,
}

impl<'a> Header<'a> {
    pub(crate) fn new(sys: &Sys, node: &'a str) -> Self {
        // autorewritten
        let p = sys.p(node);
        let cached = || Plain::open(&p);
        let before = sys.luks_looks.borrow().get(node).cloned();
        match before {
            // What was tried in vain isn't tried again.
            Some(Looked { copies, no_copy: Some(why), .. }) => Self { node, copies, copy: Err(why) },
            Some(Looked { copies, cached_only: true, .. }) => {
                let (cache, copy) = take(&cached);
                Self { node, copies: copies.max(state(cache.as_ref())), copy }
            }
            _ => {
                let (looked, copy) = take_either(&|| FileSource::open_direct(&p), &cached);
                let copies = looked.copies;
                // A header something is writing is looked at again next time.
                if looked.no_copy != Some(NoCopy::Changing) {
                    sys.luks_looks.borrow_mut().insert(node.to_string(), looked);
                }
                Self { node, copies, copy }
            }
        }
    }

    /// The device it is of.
    pub(crate) fn node(&self) -> &str {
        self.node
    }

    /// RUN's answer (cryptsetup, on the path it is given) for the copy.
    /// Where there is none, or cryptsetup FAILED on it, for the source
    /// itself, if cryptsetup writes nothing there; else why it wasn't run.
    pub(crate) fn run<T>(&self, run: impl Fn(&str) -> T, failed: impl Fn(&T) -> bool) -> Result<T, String> {
        // autorewritten
        let why = match &self.copy {
            Ok(copy) => {
                let answer = run(&path(copy));
                // (Neither copy whole: the source would only say the same.)
                if !failed(&answer) || self.copies == Copies::Unknown {
                    return Ok(answer);
                }
                "cryptsetup failed on a private copy of its header".to_string()
            }
            Err(e) => format!("no private copy of its header could be made for cryptsetup ({e})"),
        };
        let node = self.node;
        let not_run = |would: &str, because: &str| {
            Err(format!("{why}, and it isn't run on {node} itself, which it {would} write to: {because}"))
        };
        match self.copies {
            Copies::Whole => {
                let answer = run(node);
                if failed(&answer) && matches!(self.copy, Err(NoCopy::Unread(_))) {
                    return Err(format!("{why}, and cryptsetup failed on {node} itself too"));
                }
                Ok(answer)
            }
            Copies::Bad(which, what) => not_run("would", &format!("the header's {which} copy is {what}")),
            Copies::Unknown => not_run("might", "neither copy of the header could be read whole from the disk"),
        }
    }
}

/// What `Header::new` found of a container, kept in `Sys` for the rest of
/// the dump, which so tries a bad sector once.  Not the private copy, up to
/// 136 MiB of RAM for each container: only that there was none, and why.
#[derive(Debug, Clone)]
pub(crate) struct Looked {
    /// For the warning (`look`).
    shown: Option<Seen>,
    /// For cryptsetup (`take_either`).
    copies: Copies,
    no_copy: Option<NoCopy>,
    /// There is a copy, but only through the page cache.
    cached_only: bool,
}

/// Why there is no private copy.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NoCopy {
    /// Something keeps writing the header: it may have stopped later.
    Changing,
    /// A read error at this byte.
    Unread(u64),
    Other(String),
}

impl std::fmt::Display for NoCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Changing => write!(f, "the header kept changing while it was read"),
            Self::Unread(at) => write!(f, "the disk has a read error in the header's area, at byte {at}"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for NoCopy {
    fn from(e: std::io::Error) -> Self {
        Self::Other(e.to_string())
    }
}

/// The most a LUKS2 header has: two metadata copies of 4 MiB and a keyslots
/// area of 128 MiB (cryptsetup's own limits).
const AREA_MAX: u64 = 136 << 20;

/// luksHeaderBackup reads whole pages, of 64 KiB on some machines.
const PAGE_MAX: u64 = 64 << 10;

/// `take` as cryptsetup reads, past the page cache (DIRECT), or through it
/// (CACHED) where that fails or finds neither copy whole.  The cache may
/// have what the disk has no more, so the header is then like the worse of
/// the two.
fn take_either<D: ByteSource, C: ByteSource>(
    direct: &dyn Fn() -> std::io::Result<D>,
    cached: &dyn Fn() -> std::io::Result<C>,
) -> (Looked, Result<File, NoCopy>) {
    // autorewritten
    let (disk, copy) = take(direct);
    let copies = state(disk.as_ref());
    let try_cache = match &copy {
        Ok(_) => copies == Copies::Unknown,
        // (Another try would only wait again.)
        Err(NoCopy::Changing) => false,
        Err(NoCopy::Unread(at)) => has(cached, *at),
        Err(NoCopy::Other(_)) => true,
    };
    if !try_cache {
        let no_copy = copy.as_ref().err().cloned();
        return (Looked { shown: disk, copies, no_copy, cached_only: false }, copy);
    }
    let direct_failed = copy.is_err();
    let (cache, copy) = take(cached);
    let looked = Looked {
        copies: copies.max(state(cache.as_ref())),
        shown: either(disk, || cache),
        no_copy: copy.as_ref().err().cloned(),
        cached_only: direct_failed && copy.is_ok(),
    };
    (looked, copy)
}

/// Whether the page cache (CACHED) has the block at AT, which the disk
/// can't read: nothing else there is worth a try without it.
fn has<C: ByteSource>(cached: &dyn Fn() -> std::io::Result<C>, at: u64) -> bool {
    cached().is_ok_and(|c| {
        let n = usize::try_from(c.size().saturating_sub(at).min(4096)).unwrap_or(4096);
        n > 0 && c.read_exact_at(at, n).is_some()
    })
}

/// What the warning goes by: DISK, or, where that couldn't all be read and
/// shows no whole copy, the page cache's.
fn either(disk: Option<Seen>, cache: impl FnOnce() -> Option<Seen>) -> Option<Seen> {
    match disk {
        Some(s) if s.bad.is_empty() || s.copies != Copies::Unknown => Some(s),
        s => cache().or(s),
    }
}

/// What the header OPEN gives is like (None: it can't be opened), and a
/// private copy of it.  A header that changes meanwhile is read again, five
/// times in all.
fn take<S: ByteSource>(open: &dyn Fn() -> std::io::Result<S>) -> (Option<Seen>, Result<File, NoCopy>) {
    // autorewritten
    let mut last = None;
    for _ in 0..5 {
        let copy = match open() {
            Ok(src) => {
                let header = read(&src);
                let copy = steady_copy(&src, &header, open);
                last = Some(header);
                copy
            }
            Err(e) => Err(e.into()),
        };
        match copy {
            Err(NoCopy::Changing) => std::thread::sleep(std::time::Duration::from_millis(200)),
            copy => return (last, copy.and_then(shown_in_proc)),
        }
    }
    (last, Err(NoCopy::Changing))
}

/// A private copy of SRC, whose header was seen as HEADER: one that a second
/// read (OPEN) finds the same, so not half of a header that a cryptsetup on
/// the source was writing meanwhile (`NoCopy::Changing`).
fn steady_copy<S: ByteSource>(src: &S, header: &Seen, open: &dyn Fn() -> std::io::Result<S>) -> Result<File, NoCopy> {
    // autorewritten
    let far = header.far.unwrap_or(AREA_MAX).min(AREA_MAX);
    let n = far.next_multiple_of(PAGE_MAX).min(src.size());
    if let Some(at) = header.bad.iter().map(|&at| at as u64).find(|&at| at < n) {
        return Err(NoCopy::Unread(at));
    }
    let f = private_copy(src, n)?;
    // (Bad blocks past N aren't in the copy.)
    let copied = Seen { bad: header.bad.clone(), ..read(&Plain(&f, n)) };
    if copied == *header && holds(&f, &open()?, n)? { Ok(f) } else { Err(NoCopy::Changing) }
}

/// The first N bytes of SRC, in an anonymous file as long as SRC.
fn private_copy(src: &dyn ByteSource, n: u64) -> Result<File, NoCopy> {
    // autorewritten
    use std::io::Write;
    let mut f = anonymous()?;
    for (at, len) in pieces(0..n, 1 << 20) {
        let piece = match src.read_exact_at(at, len) {
            Some(piece) => piece,
            None => piece_by_blocks(src, at, len)?,
        };
        f.write_all(&piece)?;
    }
    // The rest a hole; a length the file can't have changes nothing that
    // cryptsetup reads.
    let _ = f.set_len(src.size());
    Ok(f)
}

/// The LEN bytes of SRC at AT, which can't be read at once: 4 KiB at a time,
/// to say where the first is that can't be read.
fn piece_by_blocks(src: &dyn ByteSource, at: u64, len: usize) -> Result<Vec<u8>, NoCopy> {
    let mut piece = Vec::with_capacity(len);
    for (at, len) in pieces(at..at.saturating_add(len as u64), 4096) {
        piece.extend(src.read_exact_at(at, len).ok_or(NoCopy::Unread(at))?);
    }
    Ok(piece)
}

/// Whether the first N bytes of SRC are F's.
fn holds(f: &File, src: &dyn ByteSource, n: u64) -> std::io::Result<bool> {
    for (at, len) in pieces(0..n, 1 << 20) {
        if src.read_at(at, len) != read_back(f, at, len)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// RANGE in pieces of SIZE bytes, the last one maybe shorter: the offset and
/// length of each.
fn pieces(range: std::ops::Range<u64>, size: usize) -> impl Iterator<Item = (u64, usize)> {
    let end = range.end;
    range.step_by(size).map(move |at| {
        let left = usize::try_from(end.saturating_sub(at)).unwrap_or(usize::MAX);
        (at, left.min(size))
    })
}

/// A file's first bytes, so many: a private copy's, as many as were copied,
/// or a device's through the page cache.  Unlike `FileSource`, which keeps
/// the first MiB as far as it could be read, it reads what is asked for: a
/// bad sector hides nothing after it.
struct Plain<F>(F, u64);

impl Plain<File> {
    fn open(p: &std::path::Path) -> std::io::Result<Self> {
        use std::io::Seek;
        let mut f = File::open(p)?;
        let size = f.seek(std::io::SeekFrom::End(0))?;
        Ok(Self(f, size))
    }
}

impl<F: std::borrow::Borrow<File>> ByteSource for Plain<F> {
    fn size(&self) -> u64 {
        self.1
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        read_back(self.0.borrow(), offset, len).unwrap_or_default()
    }
}

/// N bytes of F at AT.
fn read_back(f: &File, at: u64, n: usize) -> std::io::Result<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let mut b = vec![0; n];
    f.read_exact_at(&mut b, at)?;
    Ok(b)
}

/// The path cryptsetup opens F by, a process of its own: bko-holt's
/// descriptor, which it doesn't inherit.
fn path(f: &File) -> String {
    use std::os::fd::AsRawFd;
    format!("/proc/{}/fd/{}", std::process::id(), f.as_raw_fd())
}

/// F, if its `path` is F, as cryptsetup will see it: a /proc of another pid
/// namespace, or none, has something else there, or nothing.
fn shown_in_proc(f: File) -> Result<File, NoCopy> {
    use std::os::unix::fs::MetadataExt;
    let id = |m: std::fs::Metadata| (m.dev(), m.ino());
    match (f.metadata().map(id), std::fs::metadata(path(&f)).map(id)) {
        (Ok(ours), Ok(there)) if ours == there => Ok(f),
        _ => Err(NoCopy::Other("/proc doesn't show this process".into())),
    }
}

/// A new empty file in RAM with no name, mode 0600, not inherited.
#[cfg(target_os = "linux")]
fn anonymous() -> std::io::Result<File> {
    // autorewritten
    use std::os::fd::FromRawFd;
    use std::os::raw::{c_char, c_int, c_uint};
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: the declaration matches libc's memfd_create(2).
    unsafe extern "C" {
        fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    }
    const CLOEXEC: c_uint = 1;
    // Linux 6.3's, which vm.memfd_noexec=2 asks for; EINVAL before.
    const NOEXEC_SEAL: c_uint = 8;
    let fd = [CLOEXEC | NOEXEC_SEAL, CLOEXEC]
        .into_iter()
        // SAFETY: a valid NUL-terminated name.
        .map(|flags| unsafe { memfd_create(c"bko-luks-header".as_ptr(), flags) })
        .find(|&fd| fd >= 0)
        .ok_or_else(std::io::Error::last_os_error)?;
    // SAFETY: a descriptor just made, owned by nothing else.
    let f = unsafe { File::from_raw_fd(fd) };
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(f)
}

#[cfg(not(target_os = "linux"))]
fn anonymous() -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Whether D is a dm device cryptsetup puts between a LUKS2 mapping and the
/// container: dm-integrity's `NAME_dif` (`luksFormat --integrity`), or one of
/// an online reencryption's.  Not one that is the container itself, an
/// `integritysetup` device's.
fn between(d: &Value) -> bool {
    let container = d.str_at(&["content", "type"]) == Some("crypto_LUKS");
    !container && (made_as(d, "SUBDEV") || (dm_integrity(d) && is_named_dif(d)))
}

/// Whether D is a dm-integrity device, `integritysetup`'s or the one under a
/// LUKS2 container with integrity.
pub(crate) fn dm_integrity(d: &Value) -> bool {
    d.str_at(&["dm", "target"]) == Some("integrity")
        || made_as(d, "INTEGRITY")
        || (made_as(d, "SUBDEV") && is_named_dif(d))
}

/// Whether cryptsetup made the dm device D as a KIND (its dm UUID says):
/// a SUBDEV is one for a mapping of its own.
fn made_as(d: &Value, kind: &str) -> bool {
    d.str_at(&["dm", "crypt_type"]) == Some(kind)
}

/// Whether D has the name cryptsetup gives the dm-integrity device under a
/// mapping, `NAME_dif`; an `integritysetup` device may have it too.
fn is_named_dif(d: &Value) -> bool {
    d.str_at(&["dm", "dm_name"]).is_some_and(|name| name.ends_with("_dif"))
}

/// The mapping's name and the header of E, an entry of the dump's
/// `storage.crypttab` or `storage.dmcrypt`, that keeps it elsewhere
/// (`header=`).
pub(crate) fn header_elsewhere(e: &Value) -> Option<(String, String)> {
    let in_options = || entry_options(e).find_map(|o| o.strip_prefix("header="));
    let header = e.get_str("header").or_else(in_options)?;
    Some((e.get_str("name")?.to_string(), header.to_string()))
}

/// Whether E, an entry of the dump's `storage.crypttab`, opens its device
/// otherwise than as LUKS: plain (a random key at every boot, say) or
/// another format.
pub(crate) fn opens_otherwise(e: &Value) -> bool {
    const OTHERWISE: [&str; 9] =
        ["plain", "swap", "tmp", "bitlk", "fvault2", "tcrypt", "tcrypt-system", "tcrypt-hidden", "tcrypt-veracrypt"];
    let says = |names: &[&str]| entry_options(e).any(|o| names.contains(&o.split('=').next().unwrap_or(o)));
    let random_key = matches!(e.get_str("key_file"), Some("/dev/urandom" | "/dev/random"));
    !says(&["luks"]) && (says(&OTHERWISE) || random_key)
}

/// The options of E, an entry of `storage.crypttab` or `storage.dmcrypt`.
fn entry_options(e: &Value) -> impl Iterator<Item = &str> {
    e.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
}

/// A warning for each LUKS2 container of SECTIONS (the dump's disks, md and
/// dm devices) with one copy of its header damaged or out of date: nothing
/// else says so while cryptsetup reads the other, and the next damage may
/// be to that one.  And for each device that may be such a container, though
/// the dump doesn't know it for one (`Suspect::unrecognised`).
///
/// `in_use`: the kernel names of what is mounted, swapped on, or fstab's or
/// crypttab's for something else.  `elsewhere`: the mappings whose header is
/// kept elsewhere, with it (`header_elsewhere`).
pub(crate) fn warn_bad_copies(sys: &Sys, sections: &[&[Value]], in_use: &[&str], elsewhere: &[(String, String)]) {
    // autorewritten
    if !sys.privileged {
        return;
    }
    let devices = || sections.iter().copied().flatten();
    let dm = devices().filter(|d| d.get("dm").is_some()).collect();
    let dump = Dump { dm, in_use, elsewhere };
    for d in devices().flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"]))) {
        match dump.suspect(sys, d).and_then(|s| s.warning()) {
            Some(Warning::Plain(text)) => sys.warn(text),
            Some(Warning::Refused(text)) => sys.warn_refused(text, None),
            None => {}
        }
    }
}

enum Warning {
    Plain(String),
    /// Load refuses the dump for it (`Sys::warn_refused`).
    Refused(String),
}

/// What the warnings need of the whole dump (`warn_bad_copies`).
struct Dump<'a> {
    dm: Vec<&'a Value>,
    in_use: &'a [&'a str],
    elsewhere: &'a [(String, String)],
}

impl<'a> Dump<'a> {
    /// The device D, its header read from the disk here, if it wasn't before
    /// (`look`); None for one that is no container as far as can be told, and
    /// isn't read.
    ///
    /// A device nothing is recognised on is looked at too: a first copy
    /// without its magic is a LUKS container only by the second.  But not
    /// when something holds the device or uses it, unless that is an open
    /// LUKS mapping.
    fn suspect(&self, sys: &Sys, d: &'a Value) -> Option<Suspect<'a>> {
        // autorewritten
        let name = d.get_str("name").unwrap_or_default();
        let content = d.str_at(&["content", "type"]);
        let recognised = content == Some("crypto_LUKS");
        let table = d.get("partition_table").is_some_and(|t| !t.is_null());
        let other = content.or(table.then_some("a partition table")).filter(|_| !recognised);
        let held = holders_of(d).next().is_some();
        let open = self.open_on(d);
        if !recognised && open.mappings.is_empty() && (other.is_some() || held || self.in_use.contains(&name)) {
            return None;
        }
        let node = d.get_str("path").map_or_else(|| format!("/dev/{name}"), str::to_string);
        Some(Suspect {
            called: crate::load::unrecognised::called(d, name),
            seen: look(sys, &node),
            node,
            recognised,
            other,
            held,
            kept: open.mappings.iter().find_map(|m| self.header_kept(m)),
            open,
            json_error: d.at(&["content", "json_error"]).is_some(),
        })
    }

    /// What is open on D, through what cryptsetup puts between.
    fn open_on(&self, d: &'a Value) -> OpenOn<'a> {
        // autorewritten
        let mut open = OpenOn { mappings: Vec::new(), integrity: false };
        let mut under = if between(d) { Vec::new() } else { vec![d] };
        // (At most so many layers, were the dump's holders to go round.)
        for _ in 0..4 {
            let on: Vec<&Value> = under.iter().flat_map(|d| holders_of(d)).filter_map(|n| self.dm_device(n)).collect();
            open.mappings.extend(on.iter().filter(|m| mapping_type(m).is_some_and(|c| c.starts_with("LUKS"))));
            under = on.into_iter().filter(|d| between(d)).collect();
            open.integrity |= under.iter().any(|d| dm_integrity(d));
        }
        open
    }

    fn dm_device(&self, name: &str) -> Option<&'a Value> {
        self.dm.iter().copied().find(|d| d.get_str("name") == Some(name))
    }

    /// The name and header of MAPPING, when that is kept elsewhere.
    fn header_kept(&self, mapping: &Value) -> Option<&'a (String, String)> {
        let dm_name = mapping.str_at(&["dm", "dm_name"])?;
        self.elsewhere.iter().find(|(n, _)| n == dm_name || crate::sys::dm_escaped(n) == dm_name)
    }
}

/// The kernel names of what is on D.
fn holders_of(d: &Value) -> impl Iterator<Item = &str> {
    d.arr_at(&["holders"]).iter().filter_map(Value::as_str)
}

fn mapping_type(d: &Value) -> Option<&str> {
    d.str_at(&["dm", "crypt_type"])
}

/// What is open on a device.
struct OpenOn<'a> {
    /// The LUKS mappings.
    mappings: Vec<&'a Value>,
    /// One is on a dm-integrity device that cryptsetup put between.
    integrity: bool,
}

/// A device that is a LUKS container, or may be one.
struct Suspect<'a> {
    /// What messages call it.
    called: String,
    node: String,
    /// The dump knows it for a LUKS container.
    recognised: bool,
    /// What else its start is taken for.
    other: Option<&'a str>,
    /// Something is on it, whatever that is.
    held: bool,
    open: OpenOn<'a>,
    /// The mapping on it whose header is kept elsewhere, and that header.
    kept: Option<&'a (String, String)>,
    /// None: it can't be opened.
    seen: Option<Seen>,
    /// The dump says that the header's metadata can't be read.
    json_error: bool,
}

/// What may have happened to a copy that the disk can read.
const FAILING_OR_WRITTEN: &str = "the disk may be failing, or something wrote there";

impl Suspect<'_> {
    fn warning(&self) -> Option<Warning> {
        if self.recognised { self.known_container().map(Warning::Plain) } else { self.unrecognised() }
    }

    /// The first byte the disk couldn't read.
    fn first_bad_byte(&self) -> Option<usize> {
        self.seen.as_ref()?.bad.first().copied()
    }

    /// The first byte the disk couldn't read, when a read error is what is
    /// wrong with one of the copies.
    fn unreadable_at(&self) -> Option<usize> {
        match state(self.seen.as_ref()) {
            Copies::Bad(_, "unreadable") => self.first_bad_byte(),
            _ => None,
        }
    }

    /// The warning for a container the dump knows.
    fn known_container(&self) -> Option<String> {
        // autorewritten
        let n = &self.called;
        match self.seen.as_ref()?.copies {
            Copies::Whole => None,
            Copies::Unknown => self.neither_whole(),
            Copies::Bad(which, what) => Some(match self.unreadable_at() {
                Some(at) => {
                    let error = read_error(&self.node, at, !self.open.mappings.is_empty());
                    format!("{n}: the {which} copy of its LUKS2 header can't be read: {error}")
                }
                None => self.one_damaged(which, what),
            }),
        }
    }

    fn one_damaged(&self, which: &str, what: &str) -> String {
        // autorewritten
        let (n, node) = (&self.called, &self.node);
        let then = if which == "first" {
            ", and dump and back up again after that, as this dump's record of the container is from the first copy"
        } else {
            ""
        };
        format!(
            "{n}: the {which} copy of its LUKS2 header is {what} (cryptsetup uses the other one): {FAILING_OR_WRITTEN}. bko-holt leaves it as it is. First be sure that {node} is still that container and not something else now: its open mapping proves it (`lsblk {node}` shows it). Then a cryptsetup command that reads the header as root, such as `cryptsetup luksDump {node}`, writes that copy anew from the other one{then}"
        )
    }

    fn neither_whole(&self) -> Option<String> {
        // autorewritten
        let (n, node) = (&self.called, &self.node);
        let why = self.first_bad_byte().map_or_else(
            || FAILING_OR_WRITTEN.to_string(),
            |at| format!("the disk has a read error there, at byte {at}, and is failing"),
        );
        let neither = format!("{n}: neither copy of its LUKS2 header is whole: {why}");
        if !self.open.mappings.is_empty() && self.kept.is_none() {
            return Some(format!(
                "{neither}. Its mapping is open: keep it open and don't reboot, as it won't open again without a backup of its header. Copy its data to another disk first, then what can still be read of the header (the start of {node}), before anything is tried on it"
            ));
        }
        // (Metadata that can't be read has its own warning, which says it.)
        (!self.held && !self.json_error).then(|| format!(
            "{neither}. It isn't open, and may not open again without a backup of its header: copy what can still be read of it (the start of {node}) to another disk before anything is tried on it"
        ))
    }

    /// The warning for a device the dump doesn't know for a container.  An
    /// open LUKS mapping on it is always said: load can't make what that sits
    /// on, and refuses the dump.
    fn unrecognised(&self) -> Option<Warning> {
        match (self.kept, self.open.mappings.first(), state(self.seen.as_ref())) {
            (Some((mapping, header)), ..) => Some(Warning::Refused(self.kept_elsewhere(mapping, header))),
            (None, _, Copies::Bad("first", _)) if self.proven() => Some(Warning::Refused(self.first_copy_gone())),
            (None, Some(mapping), _) => Some(Warning::Refused(self.not_the_mappings(mapping))),
            (None, None, Copies::Bad(..)) => Some(Warning::Plain(self.perhaps_a_leftover())),
            (None, None, _) => None,
        }
    }

    /// Whether the header found is that of the container open on the device:
    /// only an open LUKS2 mapping with that copy's UUID proves it, whatever
    /// the device's start is taken for now.
    fn proven(&self) -> bool {
        let Some(uuid) = self.seen.as_ref().and_then(|s| s.uuid.as_deref()) else {
            return false;
        };
        self.open.mappings.iter().any(|m| {
            mapping_type(m) == Some("LUKS2")
                && m.str_at(&["dm", "luks_uuid"]).is_some_and(|u| u.eq_ignore_ascii_case(uuid))
        })
    }

    /// What the dump takes the device for.
    fn taken(&self) -> String {
        let n = &self.called;
        match self.other {
            Some(other) => format!("takes {n} for something else ({other}, by what is at its start now)"),
            None => format!("doesn't know {n} for a LUKS container"),
        }
    }

    fn kept_elsewhere(&self, mapping: &str, header: &str) -> String {
        let (n, taken) = (&self.called, self.taken());
        format!(
            "{n}: the container on it ({mapping}, open) has its LUKS header elsewhere (header={header}), and this dump {taken}: bko-holt load doesn't make such a container, so it can't restore this dump. The files mounted from it are backed up as usual"
        )
    }

    fn first_copy_gone(&self) -> String {
        // autorewritten
        let (n, node) = (&self.called, &self.node);
        let is = format!("its mapping is open, with the second copy's UUID, so {node} is that container");
        let lost = format!("This dump {}, so bko-holt load can't restore it", self.taken());
        if let Some(at) = self.unreadable_at() {
            let error = read_error(node, at, true);
            return format!("{n}: the first copy of its LUKS2 header can't be read ({is}): {error}. {lost}");
        }
        // luksDump refuses a start with another signature, repair doesn't.
        let how = if self.other.is_some() { "repair" } else { "luksDump" };
        let never = if self.open.integrity {
            " (load refuses that one too: the container has dm-integrity, `cryptsetup luksFormat --integrity`, which load doesn't make.)"
        } else {
            ""
        };
        format!(
            "{n}: the first copy of its LUKS2 header is gone (cryptsetup uses the second one; {is}): {FAILING_OR_WRITTEN}. {lost}: repair the header (`cryptsetup {how} {node}` as root writes the first copy anew from the second), then dump and back up again.{never} But don't repair it if you open it with a header kept elsewhere (cryptsetup's --header): the copy on {node} is then an old one, and a repair would write over the start of the device"
        )
    }

    /// MAPPING is open on the device, and nothing there is known as its header.
    fn not_the_mappings(&self, mapping: &Value) -> String {
        // autorewritten
        let (n, node, taken) = (&self.called, &self.node, self.taken());
        let by = mapping.get_str("name").unwrap_or_default();
        let kind = mapping_type(mapping).unwrap_or("LUKS");
        let why = match (&self.seen, self.first_bad_byte()) {
            (None, _) => format!("{node} couldn't be opened to look for its header"),
            (_, Some(at)) => format!("the disk has a read error at its start, at byte {at}, and no whole header of that mapping's could be read"),
            _ => "no whole header of that mapping's is at its start: it is damaged or written over, both copies of a LUKS2 one, or it is kept elsewhere (cryptsetup's --header)".to_string(),
        };
        format!(
            "{n}: a {kind} mapping ({by}) is open on it, but this dump {taken}, so bko-holt load can't restore this dump: {why}. Keep the mapping open, as it may not open again: copy its data elsewhere first, then what can still be read of the header (the start of {node}), before anything is tried on it"
        )
    }

    /// Nothing is open on the device, and nothing recognised.  A second copy
    /// there is as likely a leftover, of a container the device held before,
    /// and what is on it now (plain dm-crypt, say) lost under the first copy a
    /// cryptsetup command writes there: so no word of a repair.
    fn perhaps_a_leftover(&self) -> String {
        // autorewritten
        let (n, node) = (&self.called, &self.node);
        match self.unreadable_at() {
            Some(at) => format!(
                "{n}: the disk has a read error at its start, at byte {at}: it is failing, replace it. Nothing is recognised on {n}, but the second copy of a LUKS2 header is there: it may be a container whose first copy can't be read, or that copy a leftover of one the device held before. As a container: {}. Don't run cryptsetup commands on {node} without that --header: they can overwrite its start",
                by_header_copy(node)
            ),
            None => format!(
                "{n}: nothing is recognised on it, but an old LUKS2 header copy (the second of a header's two) is there: it may be a leftover of a container the device held before, or the device may be a LUKS2 container whose first copy is gone. Don't run cryptsetup commands on it to find out, luksDump included: they can overwrite the start of the device"
            ),
        }
    }
}

/// What a read error at AT, in one copy of the header of the container on
/// NODE, means, whose mapping is OPEN.  No repair: cryptsetup's own fails on
/// most disks, and where it doesn't, exit 0 doesn't say that the block can be
/// read now (tried with 2.7.5 and 2.8.4 on a device with one bad block,
/// 2026-12-22).
fn read_error(node: &str, at: usize, open: bool) -> String {
    let then = if open {
        "So don't close it or reboot before its data is copied to another disk".to_string()
    } else {
        format!("If it doesn't open, {}", by_header_copy(node))
    };
    format!(
        "the disk has a read error there, at byte {at}. cryptsetup (2.7.5 and 2.8.4 tried) may refuse to open the container again, though the other copy is whole, and `cryptsetup repair` may fail too. {then}. The disk is failing: replace it, don't repair it"
    )
}

/// How the container on NODE is opened past a read error in its header, with
/// nothing written to NODE.
fn by_header_copy(node: &str) -> String {
    format!(
        "copy its first 16 MiB (more if the container was made with other header sizes) to a file on another disk, with zeros for what can't be read (`ddrescue -d -b 4096 -s 16777216 {node} FILE MAP`, then `truncate -s 16777216 FILE`), and open it with `cryptsetup open --header FILE {node} NAME`. Then mount it without its journal's replay, which would write to {node} (`mount -o ro,noload` for ext4, `-o ro,norecovery` for XFS), and copy its data to another disk (more on this: BackOtter's docs/design/layload.md, \"A LUKS2 header with a read error\")"
    )
}

/// Why no cryptsetup command is to be advised on the container at NODE, and
/// whether neither copy of its header is whole; None when one is and the
/// other, if it isn't, has no read error.
pub(crate) fn hands_off(sys: &Sys, node: &str) -> Option<(String, bool)> {
    let s = look(sys, node)?;
    let neither = s.copies == Copies::Unknown;
    let error = s.bad.first().map(|at| format!("the disk has a read error in that header, at byte {at}"));
    let none = neither.then(|| "neither copy of that header is whole".to_string());
    let why: Vec<String> = error.into_iter().chain(none).collect();
    (!why.is_empty()).then(|| (why.join(", and "), neither))
}

/// What the header at NODE is like for a warning: what `Header::new` found
/// already, or as the disk has it, or, where that can't be read whole and
/// shows no copy, as the page cache does.  None: it can't be opened.  Kept,
/// for the next warning.
fn look(sys: &Sys, node: &str) -> Option<Seen> {
    // autorewritten
    if let Some(l) = sys.luks_looks.borrow().get(node) {
        return l.shown.clone();
    }
    let p = sys.p(node);
    let disk = FileSource::open_direct(&p).ok().map(|src| read(&src));
    let bad = disk.as_ref().and_then(|s| s.bad.first()).map(|&at| at as u64);
    let shown = either(disk, || {
        let cached = || Plain::open(&p);
        if bad.is_some_and(|at| !has(&cached, at)) {
            return None;
        }
        Some(read(&cached().ok()?))
    });
    let looked = Looked { shown: shown.clone(), copies: state(shown.as_ref()), no_copy: None, cached_only: false };
    sys.luks_looks.borrow_mut().insert(node.to_string(), looked);
    shown
}

/// A device file for a test whose cryptsetup is a `FakeRunner`: a LUKS1
/// header with no active key slot.
#[cfg(test)]
pub(crate) fn sample_device() -> Vec<u8> {
    let mut b = vec![0; 8192];
    b[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
    b
}

/// What cryptsetup is given for the container at NODE, as `FakeRunner`'s
/// answers name it.
#[cfg(test)]
pub(crate) fn fake_node(node: &str) -> &str {
    if cfg!(target_os = "linux") { "/proc/PID/fd/N" } else { node }
}

/// The file a test's cryptsetup is given at PATH: the private copy, or
/// ROOT's own.
#[cfg(test)]
pub(crate) fn given(root: &std::path::Path, path: &str) -> std::path::PathBuf {
    if path.starts_with("/proc/") { path.into() } else { root.join(path.trim_start_matches('/')) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::luksheader::sample::{copy, json};
    use crate::sys::FakeRunner;
    #[cfg(target_os = "linux")]
    use crate::sys::Runner;
    use crate::testutil::Tree;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    // ---- Images ----

    const UUID: &str = "b93c93b3-cf55-40e1-9972-c5b49656a810";
    /// Another container's.
    const OTHER_UUID: &str = "00000000-cf55-40e1-9972-c5b49656a810";
    const BLOCK: usize = 4096;
    const KIB: usize = 1 << 10;
    const MIB: usize = 1 << 20;
    /// Where `container`'s header ends: its two copies and its keyslots.
    const FAR: usize = 288 * KIB;
    /// What is copied of it: up to a multiple of 64 KiB.
    #[cfg(target_os = "linux")]
    const COPIED: usize = 320 * KIB;

    const FIRST_DAMAGED: Copies = Copies::Bad("first", "damaged");
    const FIRST_UNREADABLE: Copies = Copies::Bad("first", "unreadable");
    const SECOND_DAMAGED: Copies = Copies::Bad("second", "damaged");
    const SECOND_UNREADABLE: Copies = Copies::Bad("second", "unreadable");

    /// SIZE bytes: a header with copies of COPY bytes, their sequence ids
    /// SEQ, and KEYSLOTS bytes of keyslots, all 0x11; 0x5a after that.
    fn image(size: usize, copy_size: usize, seq: [u64; 2], keyslots: usize) -> Vec<u8> {
        let j = json(size as u64, keyslots as u64);
        let mut b = copy(UUID, 0, copy_size, seq[0], &j);
        b.extend(copy(UUID, copy_size as u64, copy_size, seq[1], &j));
        b.resize(2 * copy_size + keyslots, 0x11);
        b.resize(size, 0x5a);
        b
    }

    /// A container of 2 MiB, its header's copies of 16 KiB with these
    /// sequence ids.
    fn container(first: u64, second: u64) -> Vec<u8> {
        image(2 * MIB, 16 * KIB, [first, second], 256 * KIB)
    }

    fn healthy() -> Vec<u8> {
        container(3, 3)
    }

    /// B, written over at each of AT.
    fn hurt(mut b: Vec<u8>, at: &[usize]) -> Vec<u8> {
        for &at in at {
            b[at..][..9].copy_from_slice(b"BKODAMAGE");
        }
        b
    }

    /// In the JSON area of `container`'s first copy, and of its second.
    const IN_FIRST: usize = 5000;
    const IN_SECOND: usize = 16 * KIB + 5000;

    fn first_damaged() -> Vec<u8> {
        hurt(healthy(), &[IN_FIRST])
    }

    fn both_damaged() -> Vec<u8> {
        hurt(healthy(), &[IN_FIRST, IN_SECOND])
    }

    /// 10 MiB, its header's copies of SIZE.
    fn sized(size: usize) -> Vec<u8> {
        image(10 * MIB, size, [3, 3], 256 * KIB)
    }

    /// A LUKS1 header with a key of KEY bytes and keyslots of (sector,
    /// stripes).
    fn luks1(key: u32, slots: [(u32, u32); 8]) -> Vec<u8> {
        let mut b = sample_device();
        b[108..112].copy_from_slice(&key.to_be_bytes());
        for (i, (sector, stripes)) in slots.into_iter().enumerate() {
            b[208 + 48 * i + 40..][..4].copy_from_slice(&sector.to_be_bytes());
            b[208 + 48 * i + 44..][..4].copy_from_slice(&stripes.to_be_bytes());
        }
        b
    }

    fn seen_in(b: &[u8]) -> Seen {
        read(&MemSource(b.to_vec()))
    }

    /// A disk with bad blocks, read past the page cache: a read that touches
    /// one gives nothing.  Its clones share the log of what was asked for.
    #[derive(Clone)]
    struct Disk {
        image: Rc<Vec<u8>>,
        bad: Rc<Vec<usize>>,
        /// It gives no longer read, bad blocks or not.
        most: usize,
        /// (offset, length, whether it failed)
        log: Rc<RefCell<Vec<(usize, usize, bool)>>>,
    }

    impl Disk {
        fn new(image: Vec<u8>, bad: &[usize]) -> Self {
            Self { image: Rc::new(image), bad: Rc::new(bad.to_vec()), most: usize::MAX, log: Rc::default() }
        }
        fn open(&self) -> impl Fn() -> std::io::Result<Self> {
            let disk = self.clone();
            move || Ok(disk.clone())
        }
        /// The reads since the last call, (offset, length).
        fn reads(&self) -> Vec<(usize, usize)> {
            self.log.take().into_iter().map(|(at, len, _)| (at, len)).collect()
        }
        fn failed(&self) -> usize {
            self.log.borrow().iter().filter(|(_, _, failed)| *failed).count()
        }
    }

    impl ByteSource for Disk {
        fn size(&self) -> u64 {
            self.image.len() as u64
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            let at = usize::try_from(offset).unwrap();
            let end = at.saturating_add(len).min(self.image.len());
            let failed = len > self.most || self.bad.iter().any(|b| (at / BLOCK..end.div_ceil(BLOCK)).contains(b));
            self.log.borrow_mut().push((at, len, failed));
            if failed { Vec::new() } else { self.image[at.min(end)..end].to_vec() }
        }
    }

    /// `container`, healthy but for these blocks (0-3 its first copy, 4-7 its
    /// second, 8-71 the keyslots).
    fn bad_blocks(bad: &[usize]) -> Disk {
        Disk::new(healthy(), bad)
    }

    /// Single blocks, as (offset, length).
    fn blocks(of: std::ops::Range<usize>) -> Vec<(usize, usize)> {
        of.map(|block| (block * BLOCK, BLOCK)).collect()
    }

    fn sys_at(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    /// A device that can't be opened.
    fn unopened<T>() -> std::io::Result<T> {
        Err(std::io::Error::other("not today"))
    }

    // ---- What a container's start says of its header ----

    #[test]
    fn copies_sees_what_cryptsetup_repairs() {
        // autorewritten
        let second_magic = 16 * KIB;
        for (what, b, want) in [
            ("healthy", healthy(), Copies::Whole),
            ("first older", container(3, 4), Copies::Bad("first", "older than the second")),
            ("second older", container(4, 3), Copies::Bad("second", "older than the first")),
            ("first's JSON", first_damaged(), FIRST_DAMAGED),
            ("first's magic", hurt(healthy(), &[0]), FIRST_DAMAGED),
            ("second's JSON", hurt(healthy(), &[IN_SECOND]), SECOND_DAMAGED),
            ("second's magic", hurt(healthy(), &[second_magic]), SECOND_DAMAGED),
            ("the newer one damaged", hurt(container(3, 4), &[IN_SECOND]), SECOND_DAMAGED),
            ("both", both_damaged(), Copies::Unknown),
            ("zeros", vec![0; 64 * KIB], Copies::Unknown),
            ("nothing", Vec::new(), Copies::Unknown),
            ("LUKS1", sample_device(), Copies::Whole),
        ] {
            assert_eq!(seen_in(&b).copies, want, "{what}");
        }
    }

    /// The better state first: `max` is the worse.
    #[test]
    fn states_are_ordered_from_good_to_bad() {
        assert!(Copies::Whole < FIRST_DAMAGED && SECOND_UNREADABLE < Copies::Unknown);
        assert_eq!(state(None), Copies::Unknown);
        assert_eq!(state(Some(&seen_in(&healthy()))), Copies::Whole);
        assert_eq!(state(Some(&seen_in(&first_damaged()))), FIRST_DAMAGED);
    }

    /// A copy that isn't whole is unreadable where a block before its end
    /// couldn't be read, else damaged.
    #[test]
    fn a_copy_is_unreadable_only_by_its_own_blocks() {
        // autorewritten
        let end = 16 * KIB;
        let second_damaged = || hurt(healthy(), &[IN_SECOND]);
        for (what, b, bad, want) in [
            ("first, all read", first_damaged(), vec![], FIRST_DAMAGED),
            ("first, the block after it", first_damaged(), vec![end], FIRST_DAMAGED),
            ("first, its last block", first_damaged(), vec![end, end - BLOCK], FIRST_UNREADABLE),
            ("second, all read", second_damaged(), vec![], SECOND_DAMAGED),
            ("second, its first block", second_damaged(), vec![end], SECOND_UNREADABLE),
            ("healthy, a block after both", healthy(), vec![MIB], Copies::Whole),
            ("both", both_damaged(), vec![0], Copies::Unknown),
            ("LUKS1", sample_device(), vec![0], Copies::Whole),
        ] {
            let s = seen(&b, bad.clone());
            assert_eq!((s.copies, s.bad), (want, bad), "{what}");
        }
    }

    /// A whole first copy says where the second is; without one, it is the
    /// first found at a legal offset.
    #[test]
    fn a_whole_first_copy_says_where_the_second_is() {
        // autorewritten
        // An older, larger header's second copy, further on.
        let with_old = |mut b: Vec<u8>| {
            b[32 * KIB..64 * KIB].copy_from_slice(&copy(OTHER_UUID, 32 << 10, 32 * KIB, 9, &json(1 << 20, 1 << 20)));
            seen_in(&b)
        };
        let of = |s: &Seen| (s.copies, s.uuid.clone().unwrap(), s.far.unwrap());
        let ours = |copies| (copies, UUID.to_string(), FAR as u64);
        assert_eq!(of(&with_old(healthy())), ours(Copies::Whole));
        assert_eq!(of(&with_old(hurt(healthy(), &[IN_SECOND]))), ours(SECOND_DAMAGED));
        assert_eq!(of(&with_old(first_damaged())), ours(FIRST_DAMAGED));
        let olds = (FIRST_DAMAGED, OTHER_UUID.to_string(), (64 << 10) + (1 << 20));
        assert_eq!(of(&with_old(both_damaged())), olds);
    }

    #[test]
    fn the_second_copy_is_found_at_every_legal_offset() {
        // autorewritten
        let sizes: Vec<usize> = legal_offsets().collect();
        assert_eq!(sizes, [16, 32, 64, 128, 256, 512, 1024, 2048, 4096].map(|n| n * KIB));
        // The first copy's magic gone, its JSON damaged, or its size wrong; or
        // its start unreadable.
        for (size, at) in sizes.into_iter().zip([0, IN_FIRST, 8].into_iter().cycle()) {
            let b = sized(size);
            assert_eq!(seen_in(&b).copies, Copies::Whole, "{size}");
            assert_eq!(seen_in(&hurt(b.clone(), &[at])).copies, FIRST_DAMAGED, "{size} {at}");
            assert_eq!(read(&Disk::new(b, &[0])).copies, FIRST_UNREADABLE, "{size}");
        }
    }

    /// How far the header goes, and its UUID, by either copy.
    #[test]
    fn area_is_what_cryptsetup_reads() {
        // autorewritten
        let of = |b: &[u8]| {
            let s = seen_in(b);
            (s.far, s.uuid)
        };
        let ours = (Some(FAR as u64), Some(UUID.to_string()));
        assert_eq!(of(&healthy()), ours);
        assert_eq!(of(&first_damaged()), ours);
        assert_eq!(of(&hurt(healthy(), &[IN_SECOND])), ours);
        assert_eq!(of(&both_damaged()), (None, None));
        // The copies differ: as far as the larger says, whichever it is; the
        // first one's UUID.
        for (first, second) in [(256, 512), (512, 256)] {
            let mut b = copy(UUID, 0, 16 * KIB, 3, &json(1 << 20, first << 10));
            b.extend(copy(OTHER_UUID, 16 << 10, 16 * KIB, 4, &json(1 << 20, second << 10)));
            assert_eq!(of(&b), (Some((32 + 512) << 10), Some(UUID.to_string())));
        }
    }

    /// LUKS1: to the end of the last keyslot's key material.
    #[test]
    fn a_luks1_header_goes_to_its_last_keyslots_end() {
        // autorewritten
        let far = |b: Vec<u8>| {
            let s = seen_in(&b);
            assert_eq!((s.copies, s.uuid), (Copies::Whole, None));
            s.far
        };
        let slots: [(u32, u32); 8] = std::array::from_fn(|i| (8 + 512 * u32::try_from(i).unwrap(), 4000));
        assert_eq!(far(luks1(64, slots)), Some(3592 * 512 + 4000 * 64));
        // Whichever slot that is.
        for i in 0..8 {
            let mut slots = [(8, 4000); 8];
            slots[i] = (9999, 3);
            assert_eq!(far(luks1(32, slots)), Some(9999 * 512 + 3 * 32), "{i}");
        }
        // Not less than the header's own 4 KiB, nor more than a number holds.
        assert_eq!(far(luks1(64, [(7, 7); 8])), Some(4096));
        assert_eq!(far(luks1(64, [(7, 8); 8])), Some(4096));
        assert_eq!(far(luks1(64, [(7, 9); 8])), Some(4160));
        assert_eq!(far(luks1(u32::MAX, [(u32::MAX, u32::MAX); 8])), Some(u64::MAX));
    }

    #[test]
    fn a_start_says_its_version() {
        assert_eq!(version(&healthy()), Some(2));
        assert_eq!(version(&sample_device()), Some(1));
        assert_eq!(version(b"LUKS\xba\xbe\x01\x02"), Some(0x102));
        assert_eq!(version(&healthy()[16 * KIB..]), None);
        assert_eq!(version(b"LUKS\xba"), None);
        let (size, content) = whole(&healthy(), 16 * KIB).unwrap();
        assert_eq!((size, content.get_str("uuid")), (16 * KIB, Some(UUID)));
        assert!(whole(&healthy(), 32 * KIB).is_none() && whole(&first_damaged(), 0).is_none());
    }

    // ---- Reading that start from a disk with bad sectors ----

    /// What is read of a disk without bad sectors: the copies, and nothing
    /// that isn't one.
    #[test]
    fn only_the_copies_are_read() {
        // autorewritten
        let reads = |b: Vec<u8>| {
            let disk = Disk::new(b, &[]);
            read(&disk);
            disk.reads()
        };
        let heads = || legal_offsets().map(|at| (at, BLOCK));
        let k16 = vec![(0, BLOCK), (BLOCK, 12 * KIB), (16 * KIB, BLOCK), (20 * KIB, 12 * KIB)];
        assert_eq!(reads(sized(16 * KIB)), k16);
        let m4 = [(0, BLOCK), (BLOCK, 4 * MIB - BLOCK), (4 * MIB, BLOCK), (4 * MIB + BLOCK, 4 * MIB - BLOCK)];
        assert_eq!(reads(sized(4 * MIB)), m4);
        assert_eq!(reads(sample_device()), [(0, BLOCK)]);
        assert_eq!(reads(Vec::new()), []);
        // No container: where a second copy could be.
        let nothing: Vec<_> = [(0, BLOCK)].into_iter().chain(heads()).collect();
        assert_eq!(reads(vec![0; 10 * MIB]), nothing);
        // A first copy damaged: every place again, the second copy whole.
        let damaged: Vec<_> = k16.iter().copied().chain(heads().skip(1)).collect();
        assert_eq!(reads(hurt(sized(16 * KIB), &[IN_FIRST])), damaged);
        // A size no copy has isn't read.
        for (size, legal) in [(16 * KIB - 1, false), (16 * KIB, true), (4 * MIB, true), (4 * MIB + 1, false)] {
            let mut b = vec![0; 10 * MIB];
            b[..8].copy_from_slice(b"LUKS\xba\xbe\0\x02");
            b[8..16].copy_from_slice(&(size as u64).to_be_bytes());
            let mut want = nothing.clone();
            if legal {
                want.insert(1, (BLOCK, size - BLOCK));
            }
            assert_eq!(reads(b.clone()), want, "{size}");
            // Nor of another version.
            b[7] = 3;
            assert_eq!(reads(b), nothing, "{size}");
        }
        // Up to the device's end.
        let mut short = healthy();
        short.truncate(20 * KIB + 100);
        assert_eq!(reads(short.clone()), [(0, BLOCK), (BLOCK, 12 * KIB), (16 * KIB, BLOCK), (20 * KIB, 100)]);
        short.truncate(16 * KIB);
        assert_eq!(reads(short), [(0, BLOCK), (BLOCK, 12 * KIB)]);
        assert_eq!(reads(vec![0; 100]), [(0, 100)]);
    }

    /// After the first read that fails, a block at a time, and none twice.
    #[test]
    fn a_failed_read_goes_on_by_blocks() {
        // autorewritten
        let other_heads = || legal_offsets().skip(1).filter(|at| *at < 2 * MIB).map(|at| (at, BLOCK));
        let disk = bad_blocks(&[1]);
        let s = read(&disk);
        assert_eq!((s.copies, s.bad), (FIRST_UNREADABLE, vec![BLOCK]));
        let mut want = vec![(0, BLOCK), (BLOCK, 12 * KIB)];
        want.extend(blocks(1..8));
        want.extend(other_heads());
        assert_eq!(disk.reads(), want);
        // The first read of all.
        let disk = bad_blocks(&[0]);
        let s = read(&disk);
        assert_eq!((s.copies, s.bad), (FIRST_UNREADABLE, vec![0]));
        let mut want = blocks(0..1);
        want.extend(blocks(4..8));
        want.extend(other_heads());
        assert_eq!(disk.reads(), want);
        // A long one that fails, and no block of it: by blocks all the same.
        let disk = Disk { most: BLOCK, ..bad_blocks(&[]) };
        let s = read(&disk);
        assert_eq!((s.copies, s.bad), (Copies::Whole, vec![]));
        assert_eq!(disk.reads(), [&[(0, BLOCK), (BLOCK, 12 * KIB)][..], &blocks(1..8)].concat());
        // A place looked at again (in the first copy of 4 MiB, and as a
        // second one's): not where it can't be read.
        let disk = Disk::new(sized(4 * MIB), &[4]);
        assert_eq!(read(&disk).copies, FIRST_UNREADABLE);
        let reads = disk.reads();
        let times = |block: usize| reads.iter().filter(|r| **r == (block * BLOCK, BLOCK)).count();
        assert_eq!((times(4), times(5), times(8)), (1, 1, 2));
    }

    /// What couldn't be read damages the copy it is in, and hides no other.
    #[test]
    fn a_bad_sector_costs_little_and_hides_no_copy() {
        // autorewritten
        let (small, large) = (sized(16 * KIB), sized(4 * MIB));
        for (image, bad, want, failed) in [
            // Blocks 0-3 and 4-7; the rest is never read.
            (&small, 0, FIRST_UNREADABLE, 1),
            (&small, 1, FIRST_UNREADABLE, 2),
            (&small, 3, FIRST_UNREADABLE, 2),
            (&small, 4, SECOND_UNREADABLE, 1),
            (&small, 5, SECOND_UNREADABLE, 2),
            (&small, 7, SECOND_UNREADABLE, 2),
            (&small, 8, Copies::Whole, 0),
            (&small, 2000, Copies::Whole, 0),
            // Blocks 0-1023 and 1024-2047.
            (&large, 1, FIRST_UNREADABLE, 2),
            (&large, 1023, FIRST_UNREADABLE, 2),
            (&large, 2000, SECOND_UNREADABLE, 2),
        ] {
            let disk = Disk::new(image.clone(), &[bad]);
            let s = read(&disk);
            assert_eq!((s.copies, disk.failed()), (want, failed), "{bad}");
            assert_eq!(s.bad, if failed == 0 { vec![] } else { vec![bad * BLOCK] }, "{bad}");
        }
    }

    #[test]
    fn a_dead_disk_is_given_up_on() {
        // autorewritten
        let image = sized(4 * MIB);
        // The start and the nine places of a second copy.
        let disk = Disk::new(image.clone(), &(0..2560).collect::<Vec<_>>());
        let s = read(&disk);
        assert_eq!((s.copies, s.bad.len(), disk.failed(), disk.reads().len()), (Copies::Unknown, 10, 10, 10));
        // The first copy at once, then sixteen blocks of it.
        let disk = Disk::new(image.clone(), &(1..2560).collect::<Vec<_>>());
        let s = read(&disk);
        assert_eq!((s.copies, disk.failed()), (Copies::Unknown, 17));
        assert_eq!(s.bad, (1..17).map(|n| n * BLOCK).collect::<Vec<_>>());
        let mut want = vec![(0, BLOCK), (BLOCK, 4 * MIB - BLOCK)];
        want.extend(blocks(1..17));
        assert_eq!(disk.reads(), want);
        // One less, and the rest is read.
        let disk = Disk::new(image.clone(), &(1..16).collect::<Vec<_>>());
        let s = read(&disk);
        assert_eq!((s.copies, s.bad.len()), (FIRST_UNREADABLE, 15));
    }

    /// Its bytes: what was read, 0xff for what couldn't be, zeros for the
    /// rest.
    #[test]
    fn a_start_has_the_blocks_at_their_offsets() {
        // autorewritten
        let (b, bad) = start(&bad_blocks(&[]));
        assert!(b == healthy()[..32 * KIB] && bad.is_empty());
        let (b, bad) = start(&bad_blocks(&[2]));
        let disk = healthy();
        assert_eq!((b.len(), bad), (MIB + BLOCK, vec![2 * BLOCK]));
        assert!(b[..2 * BLOCK] == disk[..2 * BLOCK]);
        assert!(b[2 * BLOCK..3 * BLOCK].iter().all(|x| *x == 0xff));
        assert!(b[3 * BLOCK..9 * BLOCK] == disk[3 * BLOCK..9 * BLOCK]);
        assert!(b[9 * BLOCK..64 * KIB].iter().all(|x| *x == 0));
        assert!(b[64 * KIB..][..BLOCK] == disk[64 * KIB..][..BLOCK]);
    }

    // ---- A container, and cryptsetup's run on its copy ----

    const NO_MEMFD: &str = "no private copy of its header could be made for cryptsetup (no memfd)";

    /// The header of /dev/vda5 with no private copy, for WHY.
    fn uncopied(copies: Copies, why: NoCopy) -> Header<'static> {
        Header { node: "/dev/vda5", copies, copy: Err(why) }
    }

    fn never(on: &str) {
        panic!("run on {on}");
    }

    /// Looks at the file it is given as cryptsetup would, and writes to it.
    #[cfg(target_os = "linux")]
    struct Writes(Rc<RefCell<Vec<Given>>>);

    /// What the runner found at the path it was given.
    #[cfg(target_os = "linux")]
    #[derive(Clone)]
    struct Given {
        path: String,
        bytes: Vec<u8>,
        mode: u32,
    }

    #[cfg(target_os = "linux")]
    impl Runner for Writes {
        fn run(&self, _: &str, args: &[&str]) -> Option<String> {
            use std::os::unix::fs::PermissionsExt;
            let bytes = std::fs::read(args[0]).ok()?;
            let mode = std::fs::metadata(args[0]).ok()?.permissions().mode() & 0o7777;
            self.0.borrow_mut().push(Given { path: args[0].to_string(), bytes, mode });
            std::fs::write(args[0], b"repaired").ok()?;
            Some(String::new())
        }
    }

    /// cryptsetup gets a private file: the header area, a hole after it, as
    /// long as the source; whatever it writes there, the source stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_source_is_never_given_to_cryptsetup() {
        // autorewritten
        let t = Tree::new("lukscopy-run");
        let b = first_damaged();
        t.file("/dev/vda5", b.clone());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sys = Sys::new(t.root(), Box::new(Writes(seen.clone())), true);
        let h = Header::new(&sys, "/dev/vda5");
        assert_eq!((h.node(), h.copies), ("/dev/vda5", FIRST_DAMAGED));
        assert!(h.run(|n| sys.run("cryptsetup", &[n]), Option::is_none).unwrap().is_some());
        let given = seen.borrow()[0].clone();
        assert_eq!(given.path, path(h.copy.as_ref().unwrap()));
        assert!(given.path.starts_with(&format!("/proc/{}/fd/", std::process::id())), "{}", given.path);
        assert_eq!((given.mode, given.bytes.len()), (0o600, b.len()));
        assert!(given.bytes[..COPIED] == b[..COPIED] && given.bytes[COPIED..].iter().all(|x| *x == 0));
        // It failed there: with a damaged copy, never on the source.
        let ran = RefCell::new(Vec::new());
        let why = h.run(|n| ran.borrow_mut().push(n.to_string()), |()| true).unwrap_err();
        assert_eq!(*ran.borrow(), std::slice::from_ref(&given.path));
        assert_eq!(why, "cryptsetup failed on a private copy of its header, and it isn't run on /dev/vda5 itself, which it would write to: the header's first copy is damaged");
        assert!(std::fs::read(t.p("/dev/vda5")).unwrap() == b);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // Gone with it (another test may have a file by that number now).
        let ino = |p: &str| std::fs::metadata(p).map(|m| std::os::unix::fs::MetadataExt::ino(&m)).ok();
        let was = ino(&given.path);
        drop(h);
        assert!(was.is_some() && ino(&given.path) != was);
    }

    /// Failed on the copy: the source too where both copies are whole;
    /// where neither is, it would only say the same.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failure_on_the_copy_tries_a_whole_source() {
        // autorewritten
        let t = Tree::new("lukscopy-failed");
        t.file("/dev/vda6", healthy());
        t.file("/dev/vda7", both_damaged());
        let sys = sys_at(&t);
        for (node, last) in [("/dev/vda6", "/dev/vda6"), ("/dev/vda7", "/proc/")] {
            let h = Header::new(&sys, node);
            assert!(h.run(str::to_string, |_| false).unwrap().starts_with("/proc/"));
            let answer = h.run(str::to_string, |_| true).unwrap();
            assert!(answer.starts_with(last), "{node}: {answer}");
        }
    }

    /// No copy: the source where cryptsetup writes nothing, else not run.
    #[test]
    fn without_a_copy_the_source_only_when_whole() {
        // autorewritten
        let no_memfd = || NoCopy::Other("no memfd".into());
        for fails in [false, true] {
            let h = uncopied(Copies::Whole, no_memfd());
            assert_eq!(h.run(str::to_string, |_| fails).unwrap(), "/dev/vda5");
        }
        let why = |copies| uncopied(copies, no_memfd()).run(never, |()| false).unwrap_err();
        assert_eq!(why(SECOND_DAMAGED), format!("{NO_MEMFD}, and it isn't run on /dev/vda5 itself, which it would write to: the header's second copy is damaged"));
        assert_eq!(why(Copies::Unknown), format!("{NO_MEMFD}, and it isn't run on /dev/vda5 itself, which it might write to: neither copy of the header could be read whole from the disk"));
        // A read error in the header's area is said, when cryptsetup fails
        // on it too.
        let h = uncopied(Copies::Whole, NoCopy::Unread(409_600));
        assert_eq!(h.run(str::to_string, |_| false).unwrap(), "/dev/vda5");
        assert_eq!(h.run(str::to_string, |_| true).unwrap_err(), "no private copy of its header could be made for cryptsetup (the disk has a read error in the header's area, at byte 409600), and cryptsetup failed on /dev/vda5 itself too");
        assert_eq!(NoCopy::Changing.to_string(), "the header kept changing while it was read");
    }

    /// A container whose header can't be copied is tried once in a dump,
    /// for the kept header, the key file's test and the warning.
    #[test]
    fn a_header_that_cant_be_read_is_tried_once() {
        // autorewritten
        let t = Tree::new("lukscopy-once");
        let sys = sys_at(&t);
        let why = || Header::new(&sys, "/dev/vda5").run(never, |()| false).unwrap_err();
        let first = why();
        assert!(first.contains("No such file") && first.contains("isn't run on /dev/vda5 itself"), "{first}");
        t.file("/dev/vda5", first_damaged());
        assert_eq!(why(), first);
        assert_eq!(look(&sys, "/dev/vda5"), None);
        // What it found of one that could be is the warning's too.
        t.file("/dev/vda6", first_damaged());
        Header::new(&sys, "/dev/vda6");
        std::fs::remove_file(t.p("/dev/vda6")).unwrap();
        assert_eq!(look(&sys, "/dev/vda6").unwrap().copies, FIRST_DAMAGED);
    }

    /// SYS's `luks_looks` for /dev/vda3 (looks at the file no more).
    fn kept(sys: &Sys) -> Option<Looked> {
        sys.luks_looks.borrow().get("/dev/vda3").cloned()
    }

    fn keep(sys: &Sys, looked: Looked) {
        sys.luks_looks.borrow_mut().insert("/dev/vda3".into(), looked);
    }

    /// A look that found S, with nothing against a private copy.
    fn found(shown: Option<Seen>) -> Looked {
        Looked { copies: state(shown.as_ref()), shown, no_copy: None, cached_only: false }
    }

    /// What was found is kept, but no private copy: one that could be made is
    /// made anew, from the page cache alone if only that gave it, and one that
    /// couldn't isn't tried again.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_is_kept_of_a_container() {
        // autorewritten
        let t = Tree::new("lukscopy-kept");
        t.file("/dev/vda3", healthy());
        let sys = sys_at(&t);
        assert!(Header::new(&sys, "/dev/vda3").copy.is_ok());
        let l = kept(&sys).unwrap();
        assert_eq!((l.shown, l.copies, l.no_copy, l.cached_only), (Some(seen_in(&healthy())), Copies::Whole, None, false));
        // A copy could be made: made again, of what is there now.
        t.file("/dev/vda3", first_damaged());
        assert_eq!(Header::new(&sys, "/dev/vda3").copies, FIRST_DAMAGED);
        assert_eq!(kept(&sys).unwrap().copies, FIRST_DAMAGED);
        // None could: not tried again, and the state as it was.
        let why = NoCopy::Unread(4096);
        keep(&sys, Looked { copies: SECOND_DAMAGED, no_copy: Some(why.clone()), cached_only: true, ..found(None) });
        let h = Header::new(&sys, "/dev/vda3");
        assert_eq!((h.copies, h.copy.unwrap_err()), (SECOND_DAMAGED, why));
        // Only through the cache: so again, and the state the worse of what
        // it was and is now.
        for (was, now, want) in [
            (SECOND_UNREADABLE, healthy(), SECOND_UNREADABLE),
            (Copies::Whole, first_damaged(), FIRST_DAMAGED),
            (FIRST_UNREADABLE, both_damaged(), Copies::Unknown),
        ] {
            t.file("/dev/vda3", now);
            keep(&sys, Looked { copies: was, cached_only: true, ..found(None) });
            let h = Header::new(&sys, "/dev/vda3");
            assert_eq!((h.copies, h.copy.is_ok()), (want, true));
            assert_eq!(kept(&sys).unwrap().copies, was);
        }
        std::fs::remove_file(t.p("/dev/vda3")).unwrap();
        let h = Header::new(&sys, "/dev/vda3");
        assert_eq!((h.copies, h.copy.is_err()), (Copies::Unknown, true));
        assert_eq!(kept(&sys).unwrap().no_copy, None);
    }

    /// A read error that the page cache doesn't have: a private copy, but the
    /// state is the disk's.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_error_past_the_cache_still_gives_a_copy() {
        // autorewritten
        let t = Tree::new("lukscopy-cached");
        t.file("/dev/vda3", healthy());
        crate::bytes::fail_read(&t.p("/dev/vda3"), 5000);
        let sys = sys_at(&t);
        for _ in 0..2 {
            let h = Header::new(&sys, "/dev/vda3");
            assert_eq!(h.copies, FIRST_UNREADABLE);
            assert!(read_back(h.copy.as_ref().unwrap(), 0, COPIED).unwrap() == healthy()[..COPIED]);
            assert_eq!(h.run(|_| (), |()| true).unwrap_err(), "cryptsetup failed on a private copy of its header, and it isn't run on /dev/vda3 itself, which it would write to: the header's first copy is unreadable");
            let l = kept(&sys).unwrap();
            assert_eq!((l.copies, l.no_copy, l.cached_only), (FIRST_UNREADABLE, None, true));
            assert_eq!(l.shown.unwrap().bad, [4096]);
        }
    }

    /// A header something keeps writing may hold still later: not kept.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_changing_header_isnt_kept() {
        // autorewritten
        use std::os::unix::fs::FileExt;
        use std::sync::atomic::{AtomicBool, Ordering};
        let t = Tree::new("lukscopy-changing");
        // (So much of it that every copy takes a while.)
        t.file("/dev/vda3", image(6 * MIB, 16 * KIB, [3, 3], 4 * MIB));
        let sys = sys_at(&t);
        let f = File::options().write(true).open(t.p("/dev/vda3")).unwrap();
        let stop = &AtomicBool::new(false);
        let (wrote, written) = std::sync::mpsc::channel();
        let kept_changing = std::thread::scope(|s| {
            s.spawn(move || {
                // (It ends by itself too: a panic below doesn't stop it, and
                // would wait for it.)
                let began = std::time::Instant::now();
                let goes_on = |_: &u64| !stop.load(Ordering::Relaxed) && began.elapsed().as_secs() < 30;
                for n in (1_u64..).take_while(goes_on) {
                    f.write_all_at(&n.to_be_bytes(), 100_000).unwrap();
                    if n == 1 {
                        wrote.send(()).unwrap();
                    }
                    std::thread::sleep(std::time::Duration::from_micros(50));
                }
            });
            written.recv().unwrap();
            // (The writer may be held up by a busy machine for once.)
            let changing = (0..20).find_map(|_| {
                sys.luks_looks.borrow_mut().clear();
                let h = Header::new(&sys, "/dev/vda3");
                (h.copy.err() == Some(NoCopy::Changing)).then(|| kept(&sys).is_some())
            });
            stop.store(true, Ordering::Relaxed);
            changing
        });
        assert_eq!(kept_changing, Some(false));
        assert!(Header::new(&sys, "/dev/vda3").copy.is_ok() && kept(&sys).is_some());
    }

    /// The real cryptsetup, where there is one: the same key test and header
    /// backup as from the source, and the source's bytes stay, either copy
    /// damaged too (where, run on the source, it writes there).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_cryptsetup_answers_from_the_copy() {
        // autorewritten
        let sys = Sys::new("/", Box::new(crate::sys::RealRunner { timeout: crate::sys::TIME_LIMIT }), true);
        if !sys.installed("cryptsetup") {
            crate::skip::skip("no cryptsetup here");
            return;
        }
        let t = Tree::new("lukscopy-real");
        let path = |n: &str| t.p(n).to_str().unwrap().to_string();
        t.file("/k", vec![7u8; 32]);
        t.file("/src", "");
        let (src, key, out) = (path("/src"), format!("--key-file={}", path("/k")), path("/out"));
        File::options().write(true).open(&src).unwrap().set_len(32 << 20).unwrap();
        let made = ["luksFormat", "--batch-mode", "--type=luks2", "--pbkdf=pbkdf2", "--pbkdf-force-iterations=1000", &key, &src];
        sys.run("cryptsetup", &made).expect("luksFormat");
        let good = std::fs::read(&src).unwrap();
        let backup = |h: &Header<'_>| {
            let run = |on: &str| {
                assert!(on.starts_with("/proc/"), "{on}");
                let _ = std::fs::remove_file(&out);
                sys.run("cryptsetup", &["luksHeaderBackup", on, "--header-backup-file", &out])
            };
            h.run(run, Option::is_none).unwrap().expect("luksHeaderBackup");
            std::fs::read(&out).unwrap()
        };
        for damage in [vec![], vec![IN_FIRST], vec![IN_SECOND]] {
            let b = hurt(good.clone(), &damage);
            std::fs::write(&src, &b).unwrap();
            let h = Header::new(&sys, &src);
            let test = |on: &str| {
                assert!(on.starts_with("/proc/"), "{on}");
                sys.run_code("cryptsetup", &["open", "--test-passphrase", "--verbose", &key, on])
            };
            let (said, code) = h.run(test, Option::is_none).unwrap().unwrap();
            assert_eq!((crate::lukskeys::unlocked_slot(&said), code), (Some(0), 0), "{damage:?}");
            let kept = backup(&h);
            assert!(std::fs::read(&src).unwrap() == b, "{damage:?}: written to");
            assert_eq!(kept.len(), 16 * MIB);
            if damage.is_empty() {
                assert!(kept == good[..16 * MIB]);
            }
            assert_eq!(seen(&kept, Vec::new()).copies, Copies::Whole, "{damage:?}");
        }
    }

    // ---- Making the private copy ----

    /// A new anonymous file: empty, mode 0600, closed on exec, and never to
    /// be executable where the kernel has that (Linux 6.3).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_copy_is_a_private_file_in_ram() {
        // autorewritten
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::PermissionsExt;
        let f = anonymous().unwrap();
        let m = f.metadata().unwrap();
        assert_eq!((m.len(), m.permissions().mode() & 0o7777), (0, 0o600));
        assert_eq!(std::fs::read_link(path(&f)).unwrap().to_str(), Some("/memfd:bko-luks-header (deleted)"));
        let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).unwrap();
        let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).unwrap().trim();
        assert_ne!(u32::from_str_radix(flags, 8).unwrap() & 0o2_000_000, 0, "{info}");
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
        // ("6.12.1-arch1", "6.12+x")
        let mut numbers = release.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().unwrap());
        if (numbers.next().unwrap(), numbers.next().unwrap()) >= (6, 3) {
            assert!(f.set_permissions(std::fs::Permissions::from_mode(0o700)).is_err(), "{release}");
        }
    }

    /// The copy of DISK, and what was seen of it.
    #[cfg(target_os = "linux")]
    fn taken(disk: &Disk) -> (Seen, File) {
        let (seen, f) = take(&disk.open());
        (seen.unwrap(), f.unwrap())
    }

    /// The header's area to a multiple of 64 KiB, a hole after it, as long as
    /// the source.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_copy_has_the_headers_area_and_the_sources_length() {
        // autorewritten
        use std::os::unix::fs::MetadataExt;
        for (size, keyslots, copied) in [
            // The area ends at a multiple, one over, and one short of it.
            (2 * MIB, 224 * KIB, 256 * KIB),
            (2 * MIB, 224 * KIB + 1, 320 * KIB),
            (2 * MIB, 224 * KIB - 1, 256 * KIB),
            (2 * MIB + 123, 256 * KIB, 320 * KIB),
            // The device ends before that, or before the area does.
            (300_001, 256 * KIB, 300_001),
            (100_000, 256 * KIB, 100_000),
            (16 * MIB, 256 * KIB, 320 * KIB),
        ] {
            let mut b = image(size.max(2 * MIB), 16 * KIB, [3, 3], keyslots);
            b.truncate(size);
            let (seen, f) = taken(&Disk::new(b.clone(), &[]));
            assert_eq!((seen.copies, seen.far), (Copies::Whole, Some((32 * KIB + keyslots) as u64)));
            let got = read_back(&f, 0, size).unwrap();
            assert_eq!(f.metadata().unwrap().len(), size as u64);
            assert!(got[..copied] == b[..copied] && got[copied..].iter().all(|x| *x == 0), "{size} {keyslots}");
            if size == 16 * MIB {
                // (A huge page at most, where memfd has them.)
                assert!(f.metadata().unwrap().blocks() * 512 <= 2 << 20);
            }
        }
        // LUKS1: to the end of its last keyslot.
        let slots = [(8, 4000); 8];
        let mut b = luks1(64, slots);
        b.resize(MIB, 0x5a);
        let (_, f) = taken(&Disk::new(b.clone(), &[]));
        let got = read_back(&f, 0, MIB).unwrap();
        assert!(got[..256 * KIB] == b[..256 * KIB] && got[256 * KIB..].iter().all(|x| *x == 0));
    }

    /// Zeros for ever, but for a start; keeps the furthest byte read.
    #[cfg(target_os = "linux")]
    struct Endless {
        start: Vec<u8>,
        read_to: Rc<Cell<u64>>,
    }

    #[cfg(target_os = "linux")]
    impl ByteSource for Endless {
        fn size(&self) -> u64 {
            1 << 30
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.read_to.set(self.read_to.get().max(offset + len as u64));
            let mut b = MemSource(self.start.clone()).read_at(offset, len);
            b.resize(len, 0);
            b
        }
    }

    /// However far a header says it goes, or without one that says it: no
    /// more than cryptsetup's own limits.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_copy_has_no_more_than_a_header_can() {
        // autorewritten
        let read_to = Rc::new(Cell::new(0));
        let start = luks1(u32::MAX, [(u32::MAX, u32::MAX); 8]);
        let (seen, f) = take(&|| Ok(Endless { start: start.clone(), read_to: read_to.clone() }));
        assert_eq!((seen.unwrap().far, read_to.get()), (Some(u64::MAX), 136 << 20));
        assert_eq!(f.unwrap().metadata().unwrap().len(), 1 << 30);
        // (Neither copy whole: all of a small device.)
        let b = both_damaged();
        let (seen, f) = taken(&Disk::new(b.clone(), &[]));
        assert_eq!((seen.copies, seen.far), (Copies::Unknown, None));
        assert!(read_back(&f, 0, b.len()).unwrap() == b);
    }

    /// The source is read a MiB at a time, once for the copy and once to
    /// compare.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_copy_is_read_twice_in_mib_pieces() {
        let disk = Disk::new(image(4 * MIB, 16 * KIB, [3, 3], 2 * MIB), &[]);
        taken(&disk);
        let start = [(0, BLOCK), (BLOCK, 12 * KIB), (16 * KIB, BLOCK), (20 * KIB, 12 * KIB)];
        let pieces = [(0, MIB), (MIB, MIB), (2 * MIB, 64 * KIB)];
        assert_eq!(disk.reads(), [&start[..], &pieces, &pieces].concat());
    }

    /// A read error in the keyslots: found a block at a time, and none after
    /// it is read.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_error_in_the_keyslots_is_found_by_blocks() {
        // autorewritten
        let disk = bad_blocks(&[66, 70]);
        let (seen, f) = take(&disk.open());
        assert_eq!((seen.unwrap().copies, f.unwrap_err()), (Copies::Whole, NoCopy::Unread(66 * 4096)));
        let mut want = vec![(0, COPIED)];
        want.extend(blocks(0..67));
        assert_eq!(disk.reads()[4..], want);
        // In the second MiB: only that by blocks.
        let disk = Disk::new(image(4 * MIB, 16 * KIB, [3, 3], 2 * MIB), &[256 + 2]);
        assert_eq!(take(&disk.open()).1.unwrap_err(), NoCopy::Unread(258 * 4096));
        let mut want = vec![(0, MIB), (MIB, MIB)];
        want.extend(blocks(256..259));
        assert_eq!(disk.reads()[4..], want);
    }

    /// A long read that fails, and no block of it: a copy all the same.
    #[cfg(target_os = "linux")]
    #[test]
    fn blocks_that_can_be_read_make_the_copy() {
        let opened = Cell::new(0);
        let (_, f) = take(&|| {
            opened.set(opened.get() + 1);
            Ok(Disk { most: if opened.get() == 1 { 16 * KIB } else { MIB }, ..bad_blocks(&[]) })
        });
        assert_eq!(opened.get(), 2);
        assert!(read_back(&f.unwrap(), 0, COPIED).unwrap() == healthy()[..COPIED]);
    }

    /// A bad block where a second copy was looked for, past the header's
    /// area, is no matter; one in the area is, and nothing more is read.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_bad_block_in_the_area_prevents_the_copy() {
        // autorewritten
        let after = Disk::new(first_damaged(), &[128]);
        let (seen, f) = taken(&after);
        assert_eq!((seen.copies, seen.bad), (FIRST_DAMAGED, vec![128 * 4096]));
        assert!(read_back(&f, 0, COPIED).unwrap() == first_damaged()[..COPIED]);
        // The area ends with block 15, or 16.
        for (keyslots, unread) in [(32 * KIB, None), (32 * KIB + 1, Some(16 * 4096))] {
            let b = hurt(image(2 * MIB, 16 * KIB, [3, 3], keyslots), &[IN_FIRST]);
            let disk = Disk::new(b, &[16]);
            assert_eq!(take(&disk.open()).1.err(), unread.map(NoCopy::Unread), "{keyslots}");
            if unread.is_some() {
                assert_eq!(disk.reads().last(), Some(&(MIB, BLOCK)));
            }
        }
    }

    /// The header is read again when a second read of its area finds it
    /// otherwise, wherever, and only then.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_header_that_changes_meanwhile_is_read_again() {
        // autorewritten
        for (change, opens) in [(IN_FIRST, 4), (COPIED - 9, 4), (COPIED, 2)] {
            let opened = Cell::new(0);
            let after = hurt(healthy(), &[change]);
            let (seen, f) = take(&|| {
                opened.set(opened.get() + 1);
                Ok(MemSource(if opened.get() == 1 { healthy() } else { after.clone() }))
            });
            assert_eq!(opened.get(), opens, "{change}");
            let state = if change == IN_FIRST { FIRST_DAMAGED } else { Copies::Whole };
            assert_eq!(seen.unwrap().copies, state, "{change}");
            assert!(read_back(&f.unwrap(), 0, COPIED).unwrap() == after[..COPIED], "{change}");
        }
    }

    /// Written to after the look at it and before the copy, from the same open
    /// source: that look isn't of the copy, so all is read again.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_state_is_that_of_the_copy() {
        // autorewritten
        /// The first image for the four reads of a look, then the second.
        struct Turns([MemSource; 2], Cell<usize>);
        impl ByteSource for Turns {
            fn size(&self) -> u64 {
                self.0[0].size()
            }
            fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
                let reads = self.1.replace(self.1.get() + 1);
                self.0[usize::from(reads >= 4)].read_at(offset, len)
            }
        }
        let opened = Cell::new(0);
        let (seen, f) = take(&|| {
            opened.set(opened.get() + 1);
            let before = if opened.get() == 1 { healthy() } else { first_damaged() };
            Ok(Turns([before, first_damaged()].map(MemSource), Cell::new(0)))
        });
        assert_eq!((seen.unwrap().copies, opened.get()), (FIRST_DAMAGED, 3));
        assert!(read_back(&f.unwrap(), 0, COPIED).unwrap() == first_damaged()[..COPIED]);
    }

    /// One that never holds still gives no copy: tried five times, 200 ms
    /// apart, and not through the cache.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_header_that_keeps_changing_gives_no_copy() {
        // autorewritten
        let opened = Cell::new(0);
        let began = std::time::Instant::now();
        let (l, copy) = take_either(
            &|| {
                opened.set(opened.get() + 1);
                Ok(MemSource(container(opened.get(), opened.get())))
            },
            &|| -> std::io::Result<Plain<File>> { panic!("tried") },
        );
        let took = began.elapsed().as_millis();
        assert!(took >= 1000, "{took} ms");
        assert_eq!((opened.get(), copy.unwrap_err()), (10, NoCopy::Changing));
        assert_eq!((l.shown.unwrap().copies, l.copies), (Copies::Whole, Copies::Whole));
        assert_eq!((l.no_copy, l.cached_only), (Some(NoCopy::Changing), false));
    }

    /// A device that can't be opened, at first or for the second read.
    #[test]
    fn a_device_that_cant_be_opened_gives_no_copy() {
        // autorewritten
        let (seen, copy) = take(&unopened::<MemSource>);
        assert_eq!((seen, copy.unwrap_err()), (None, NoCopy::Other("not today".into())));
        let opened = Cell::new(0);
        let (seen, copy) = take(&|| {
            opened.set(opened.get() + 1);
            if opened.get() == 1 { Ok(MemSource(first_damaged())) } else { unopened() }
        });
        assert_eq!(seen.unwrap().copies, FIRST_DAMAGED);
        assert!(matches!(copy, Err(NoCopy::Other(_))));
        if cfg!(target_os = "linux") {
            assert_eq!((opened.get(), copy.unwrap_err()), (2, NoCopy::Other("not today".into())));
        }
    }

    /// Where the disk can't be read past the cache, or has no whole copy,
    /// the cache is tried; what it shows makes nothing better.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_worse_of_disk_and_cache_counts() {
        // autorewritten
        let none = || None::<Vec<u8>>;
        for (disk, cache, copies, shown, cached_only) in [
            (Some(first_damaged()), Some(healthy()), FIRST_DAMAGED, Some(FIRST_DAMAGED), false),
            (Some(both_damaged()), Some(healthy()), Copies::Unknown, Some(Copies::Unknown), false),
            (Some(both_damaged()), Some(both_damaged()), Copies::Unknown, Some(Copies::Unknown), false),
            (none(), Some(healthy()), Copies::Unknown, Some(Copies::Whole), true),
            (none(), Some(first_damaged()), Copies::Unknown, Some(FIRST_DAMAGED), true),
        ] {
            let of = |b: &Option<Vec<u8>>| b.clone().map_or_else(unopened, |b| Ok(MemSource(b)));
            let (l, f) = take_either(&|| of(&disk), &|| of(&cache));
            assert_eq!((l.copies, l.shown.map(|s| s.copies)), (copies, shown));
            assert_eq!((l.no_copy, l.cached_only), (None, cached_only));
            // The copy is the disk's, where it has a whole one.
            let from = if copies == FIRST_DAMAGED { &disk } else { &cache };
            assert!(read_back(&f.unwrap(), 0, COPIED).unwrap() == from.as_ref().unwrap()[..COPIED]);
        }
        // A whole one on the disk: the cache isn't opened.
        let (l, f) = take_either(&bad_blocks(&[]).open(), &|| -> std::io::Result<Disk> { panic!("tried") });
        assert_eq!((l.copies, l.no_copy, l.cached_only, f.is_ok()), (Copies::Whole, None, false, true));
        // Neither can be opened, or the cache can't.
        let (l, f) = take_either(&unopened::<Disk>, &unopened::<Disk>);
        let why = NoCopy::Other("not today".into());
        assert_eq!((l.shown, l.copies, l.cached_only), (None, Copies::Unknown, false));
        assert_eq!((l.no_copy, f.unwrap_err()), (Some(why.clone()), why.clone()));
        let (l, f) = take_either(&Disk::new(both_damaged(), &[]).open(), &unopened::<Disk>);
        assert_eq!((l.shown.unwrap().copies, l.no_copy, f.unwrap_err()), (Copies::Unknown, Some(why.clone()), why));
    }

    /// The disk's bad block is asked of the page cache once, and what the
    /// cache has of the rest makes nothing of the disk's state worse or
    /// better (the lab's block 1: "neither copy", said beside "the first").
    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_error_gives_one_state_and_few_failed_reads() {
        // autorewritten
        for (bad, want, failed) in [
            (&[1][..], FIRST_UNREADABLE, 2),
            (&[5], SECOND_UNREADABLE, 2),
            // In the keyslots.
            (&[66], Copies::Whole, 2),
            (&[1, 5], Copies::Unknown, 3),
        ] {
            let (disk, cache) = (bad_blocks(bad), bad_blocks(bad));
            let (l, f) = take_either(&disk.open(), &cache.open());
            let why = NoCopy::Unread(bad[0] as u64 * 4096);
            assert_eq!((l.copies, l.shown.unwrap().copies, l.cached_only), (want, want, false), "{bad:?}");
            assert_eq!((l.no_copy, f.unwrap_err()), (Some(why.clone()), why));
            assert_eq!((disk.failed(), cache.reads()), (failed, blocks(bad[0]..bad[0] + 1)), "{bad:?}");
            // The cache has it: a copy, but the state is the disk's.
            let (l, f) = take_either(&disk.open(), &bad_blocks(&[]).open());
            let shown = if want == Copies::Unknown { Copies::Whole } else { want };
            assert_eq!((l.copies, l.shown.unwrap().copies, l.cached_only), (want, shown, true), "{bad:?}");
            assert_eq!(l.no_copy, None);
            assert!(read_back(&f.unwrap(), 0, COPIED).unwrap() == healthy()[..COPIED]);
        }
    }

    #[test]
    fn the_cache_has_a_block_or_not() {
        let mut b = healthy();
        b.truncate(10_000);
        let disk = Disk::new(b, &[1]);
        for (at, want) in [(0, true), (4096, false), (8192, true), (9999, true), (10_000, false), (20_000, false)] {
            assert_eq!(has(&disk.open(), at), want, "{at}");
        }
        assert_eq!(disk.reads(), [(0, 4096), (4096, 4096), (8192, 1808), (9999, 1)]);
        assert!(!has(&unopened::<Disk>, 0));
    }

    #[test]
    fn the_warning_goes_by_the_disk_unless_it_shows_nothing() {
        // autorewritten
        let of = |b: Vec<u8>, bad: &[usize]| Some(seen(&b, bad.to_vec()));
        let never = || -> Option<Seen> { panic!("asked") };
        for disk in [of(healthy(), &[]), of(first_damaged(), &[0]), of(both_damaged(), &[])] {
            assert_eq!(either(disk.clone(), never), disk);
        }
        let (dead, cache) = (of(both_damaged(), &[0]), of(healthy(), &[]));
        assert_eq!(either(dead.clone(), || cache.clone()), cache);
        assert_eq!(either(dead.clone(), || None), dead);
        assert_eq!(either(None, || cache.clone()), cache);
        assert_eq!(either(None, || None), None);
    }

    /// `Plain` reads all of what it is asked for, or nothing.
    #[test]
    fn a_plain_file_gives_whole_reads() {
        // autorewritten
        let t = Tree::new("lukscopy-plain");
        t.file("/f", b"0123456789");
        let f = Plain::open(&t.p("/f")).unwrap();
        assert_eq!((f.size(), f.read_at(2, 3), f.read_at(0, 10)), (10, b"234".to_vec(), b"0123456789".to_vec()));
        assert!(f.read_at(8, 3).is_empty() && f.read_at(10, 1).is_empty());
        assert_eq!(read_back(&f.0, 9, 1).unwrap(), b"9");
        assert_eq!(read_back(&f.0, 9, 2).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        // As long as it is said to be.
        let part = Plain(&f.0, 4);
        assert_eq!((part.size(), part.read_at(1, 2)), (4, b"12".to_vec()));
        assert!(Plain::open(&t.p("/none")).is_err());
    }

    // ---- What the dump's entries say ----

    fn value_of(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    #[test]
    fn crypttab_lines_that_arent_luks() {
        // autorewritten
        for (key, options, otherwise) in [
            ("/dev/urandom", "swap,cipher=aes-xts-plain64", true),
            ("/dev/urandom", "", true),
            ("/dev/random", "", true),
            ("/dev/urandom", "luks", false),
            ("/k", "plain", true),
            ("/k", "swap", true),
            ("none", "tmp", true),
            ("none", "tmp=ext4", true),
            ("none", "bitlk", true),
            ("none", "fvault2", true),
            ("/k", "tcrypt", true),
            ("/k", "tcrypt-system", true),
            ("/k", "tcrypt-hidden", true),
            ("/k", "discard,tcrypt-veracrypt", true),
            ("none", "luks,discard", false),
            ("none", "", false),
            ("none", "discard,plainly", false),
            ("/k", "luks,swap", false),
            ("/k", "swap,luks", false),
        ] {
            let e = crate::mounts::parse_crypttab(&format!("x /dev/vda5 {key} {options}\n"))[0].to_json(Some("vda5"));
            assert_eq!(opens_otherwise(&e), otherwise, "{key} {options}");
        }
        assert!(!opens_otherwise(&value_of("{}")));
    }

    #[test]
    fn an_entry_says_its_header_is_elsewhere() {
        // autorewritten
        for (e, header) in [
            (r#"{"name":"data","header":"/h"}"#, Some("/h")),
            (r#"{"name":"data","options":["luks","header=/o","header=/p"]}"#, Some("/o")),
            (r#"{"name":"data","header":"/h","options":["header=/o"]}"#, Some("/h")),
            (r#"{"name":"data","header":null,"options":["header=/o"]}"#, Some("/o")),
            (r#"{"name":"data","options":["luks","noheader=/o"]}"#, None),
            (r#"{"name":"data"}"#, None),
            (r#"{"header":"/h"}"#, None),
        ] {
            let want = header.map(|h| ("data".to_string(), h.to_string()));
            assert_eq!(header_elsewhere(&value_of(e)), want, "{e}");
        }
    }

    /// (is dm-integrity's, is one cryptsetup puts between)
    #[test]
    fn devices_between_a_mapping_and_its_container() {
        // autorewritten
        let luks = r#","content":{"type":"crypto_LUKS"}"#;
        for (dm, content, want) in [
            (r#""crypt_type":"SUBDEV","dm_name":"data_dif""#, "", (true, true)),
            (r#""crypt_type":"SUBDEV","dm_name":"data_dif""#, luks, (true, false)),
            (r#""crypt_type":"SUBDEV","dm_name":"data-hotzone""#, "", (false, true)),
            (r#""crypt_type":"SUBDEV""#, "", (false, true)),
            (r#""crypt_type":"INTEGRITY","dm_name":"data_dif""#, "", (true, true)),
            (r#""crypt_type":"INTEGRITY","dm_name":"data_dif""#, luks, (true, false)),
            (r#""crypt_type":"INTEGRITY","dm_name":"data""#, "", (true, false)),
            (r#""target":"integrity","dm_name":"data_dif""#, "", (true, true)),
            (r#""target":"integrity","dm_name":"data""#, "", (true, false)),
            (r#""target":"crypt","crypt_type":"LUKS2","dm_name":"data_dif""#, "", (false, false)),
        ] {
            let d = value_of(&format!(r#"{{"name":"dm-1","dm":{{{dm}}}{content}}}"#));
            assert_eq!((dm_integrity(&d), between(&d)), want, "{dm} {content}");
        }
        assert!(!dm_integrity(&value_of("{}")) && !between(&value_of("{}")));
    }

    // ---- Warnings ----

    /// How /dev/vda3 is opened past a read error.
    const BY_COPY: &str = "copy its first 16 MiB (more if the container was made with other header sizes) to a file on another disk, with zeros for what can't be read (`ddrescue -d -b 4096 -s 16777216 /dev/vda3 FILE MAP`, then `truncate -s 16777216 FILE`), and open it with `cryptsetup open --header FILE /dev/vda3 NAME`. Then mount it without its journal's replay, which would write to /dev/vda3 (`mount -o ro,noload` for ext4, `-o ro,norecovery` for XFS), and copy its data to another disk (more on this: BackOtter's docs/design/layload.md, \"A LUKS2 header with a read error\")";
    const DATA_FIRST: &str = "So don't close it or reboot before its data is copied to another disk";
    const REPLACE: &str = "The disk is failing: replace it, don't repair it";
    const SOMETHING: &str = "the disk may be failing, or something wrote there";
    /// What this dump takes a container for that it doesn't know.
    const UNKNOWN: &str = "doesn't know vda3 for a LUKS container";
    const AS_EXT4: &str = "takes vda3 for something else (ext4, by what is at its start now)";
    const AS_TABLE: &str = "takes vda3 for something else (a partition table, by what is at its start now)";
    const PROOF: &str = "its mapping is open, with the second copy's UUID, so /dev/vda3 is that container";

    const LUKS: &str = r#""content":{"type":"crypto_LUKS","version":"2"}"#;
    const NOTHING: &str = r#""content":null"#;
    const EXT4: &str = r#""content":{"type":"ext4"}"#;
    const TABLE: &str = r#""content":null,"partition_table":{"type":"dos"}"#;

    fn error_at(at: usize, then: &str) -> String {
        format!("the disk has a read error there, at byte {at}. cryptsetup (2.7.5 and 2.8.4 tried) may refuse to open the container again, though the other copy is whole, and `cryptsetup repair` may fail too. {then}. {REPLACE}")
    }

    /// A warning, and whether it says that load refuses the dump.
    #[derive(Debug, PartialEq, Eq)]
    enum Said {
        Warned(String),
        Refused(String),
    }
    use Said::{Refused, Warned};

    /// SYS's warnings.  Those that load refuses the dump for are the layout's
    /// `restore_refused` too, with no option that answers them, so that a
    /// stick backup doesn't end as good (stick-backup.md).
    fn said(sys: &Sys) -> Vec<Said> {
        let refused = sys.restore_refused().unwrap_or_default();
        assert!(refused.iter().all(|r| r.get("accept").is_some_and(Value::is_null)), "{refused:?}");
        let is_refused = |w: &String| refused.iter().any(|r| r.get_str("text") == Some(w));
        sys.warnings().into_iter().map(|w| if is_refused(&w) { Refused(w) } else { Warned(w) }).collect()
    }

    /// One dump, for its warnings of its device vda3.
    #[derive(Debug)]
    struct Dumped<'a> {
        /// The fields of vda3's entry, but for its name and holders.
        vda3: &'a str,
        /// What holds vda3.
        holder: &'a str,
        /// The dm devices: (name, holder, the fields of its `dm`).
        dm: Vec<(&'a str, &'a str, &'a str)>,
        in_use: &'a [&'a str],
        /// The mappings with a header elsewhere.
        elsewhere: &'a [(&'a str, &'a str)],
    }

    /// A dm device that is the mapping `data` of the container.
    const LUKS2: &str = r#""dm_name":"data","crypt_type":"LUKS2","luks_uuid":"b93c93b3-cf55-40e1-9972-c5b49656a810""#;
    const PLAIN: &str = r#""dm_name":"data","crypt_type":"PLAIN""#;
    const DIF: &str = r#""dm_name":"data_dif","crypt_type":"SUBDEV""#;

    impl<'a> Dumped<'a> {
        /// Nothing holds vda3.
        fn closed(vda3: &'a str) -> Self {
            Self { vda3, holder: "", dm: Vec::new(), in_use: &[], elsewhere: &[] }
        }
        /// dm-0 does, with DM.
        fn open(vda3: &'a str, dm: &'a str) -> Self {
            Self { holder: "dm-0", dm: vec![("dm-0", "", dm)], ..Self::closed(vda3) }
        }
        /// dm-0 does, through dm-integrity's dm-1.
        fn with_integrity(vda3: &'a str, dm: &'a str) -> Self {
            Self { holder: "dm-1", dm: vec![("dm-0", "", dm), ("dm-1", "dm-0", DIF)], ..Self::closed(vda3) }
        }
        fn warn(&self, sys: &Sys) {
            // autorewritten
            let holders = |h: &str| if h.is_empty() { "[]".to_string() } else { format!(r#"["{h}"]"#) };
            let disk = format!(
                r#"[{{"name":"vda","partition_table":{{"type":"gpt"}},"partitions":[{{"name":"vda3",{},"holders":{}}}]}}]"#,
                self.vda3,
                holders(self.holder)
            );
            let dm = self.dm.iter().map(|(name, holder, dm)| {
                format!(r#"{{"name":"{name}","content":null,"holders":{},"dm":{{"target":"crypt",{dm}}}}}"#, holders(holder))
            });
            let dm = format!("[{}]", dm.collect::<Vec<_>>().join(","));
            let (disk, dm) = (value_of(&disk), value_of(&dm));
            let elsewhere: Vec<_> = self.elsewhere.iter().map(|(n, h)| (n.to_string(), h.to_string())).collect();
            warn_bad_copies(sys, &[disk.as_array().unwrap(), dm.as_array().unwrap()], self.in_use, &elsewhere);
        }
        /// What is said when a look at vda3 finds SEEN.
        fn says(&self, seen: Seen) -> Vec<Said> {
            self.says_of(Some(seen))
        }
        /// What is said when vda3 can't be opened.
        fn says_unopened(&self) -> Vec<Said> {
            self.says_of(None)
        }
        fn says_of(&self, seen: Option<Seen>) -> Vec<Said> {
            let sys = Sys::new("/nonexistent", Box::new(FakeRunner::default()), true);
            keep(&sys, found(seen));
            self.warn(&sys);
            said(&sys)
        }
        /// Whether vda3 is looked at, a device that can't be opened.
        fn looks(&self) -> bool {
            let sys = Sys::new("/nonexistent", Box::new(FakeRunner::default()), true);
            self.warn(&sys);
            kept(&sys).is_some()
        }
    }

    /// What is seen of a healthy container with these blocks bad.
    fn unread(bad: &[usize]) -> Seen {
        read(&bad_blocks(bad))
    }

    /// The warning of a KNOWN container with its WHICH copy damaged or old.
    fn bad_copy(which: &str, what: &str, then: &str) -> Vec<Said> {
        vec![Warned(format!("vda3: the {which} copy of its LUKS2 header is {what} (cryptsetup uses the other one): {SOMETHING}. bko-holt leaves it as it is. First be sure that /dev/vda3 is still that container and not something else now: its open mapping proves it (`lsblk /dev/vda3` shows it). Then a cryptsetup command that reads the header as root, such as `cryptsetup luksDump /dev/vda3`, writes that copy anew from the other one{then}"))]
    }

    #[test]
    fn a_damaged_copy_is_a_warning() {
        // autorewritten
        let then = ", and dump and back up again after that, as this dump's record of the container is from the first copy";
        for dump in [Dumped::closed(LUKS), Dumped::open(LUKS, LUKS2), Dumped::open(LUKS, PLAIN)] {
            assert_eq!(dump.says(seen_in(&healthy())), [], "{dump:?}");
            assert_eq!(dump.says_unopened(), [], "{dump:?}");
            assert_eq!(dump.says(seen_in(&first_damaged())), bad_copy("first", "damaged", then), "{dump:?}");
            assert_eq!(dump.says(seen_in(&hurt(healthy(), &[IN_SECOND]))), bad_copy("second", "damaged", ""), "{dump:?}");
            assert_eq!(dump.says(seen_in(&container(3, 4))), bad_copy("first", "older than the second", then), "{dump:?}");
            assert_eq!(dump.says(seen_in(&container(4, 3))), bad_copy("second", "older than the first", ""), "{dump:?}");
        }
        // Whatever it is used as.
        let in_use = Dumped { in_use: &["vda3"], ..Dumped::closed(LUKS) };
        assert_eq!(in_use.says(seen_in(&first_damaged())), bad_copy("first", "damaged", then));
    }

    /// A read error in one copy: no word of a repair.
    #[test]
    fn an_unreadable_copy_is_a_warning() {
        // autorewritten
        let closed = format!("If it doesn't open, {BY_COPY}");
        for (dump, then) in [
            (Dumped::open(LUKS, LUKS2), DATA_FIRST),
            (Dumped::with_integrity(LUKS, LUKS2), DATA_FIRST),
            (Dumped::closed(LUKS), &closed),
            (Dumped::open(LUKS, PLAIN), &closed),
        ] {
            for (block, which) in [(1, "first"), (5, "second")] {
                let error = error_at(block * 4096, then);
                let want = format!("vda3: the {which} copy of its LUKS2 header can't be read: {error}");
                assert_eq!(dump.says(unread(&[block])), [Warned(want)], "{dump:?}");
            }
        }
        assert_eq!(by_header_copy("/dev/vda3"), BY_COPY);
        assert_eq!(read_error("/dev/vda3", 7, true), error_at(7, DATA_FIRST));
    }

    /// Neither copy whole: an open mapping is to stay open; a closed one, once
    /// only, where its metadata can't be read (report.rs says that).
    #[test]
    fn a_container_without_a_header_is_a_warning() {
        // autorewritten
        let open = "Its mapping is open: keep it open and don't reboot, as it won't open again without a backup of its header. Copy its data to another disk first, then what can still be read of the header (the start of /dev/vda3), before anything is tried on it";
        let closed = "It isn't open, and may not open again without a backup of its header: copy what can still be read of it (the start of /dev/vda3) to another disk before anything is tried on it";
        let says = |why: &str, advice: &str| {
            [Warned(format!("vda3: neither copy of its LUKS2 header is whole: {why}. {advice}"))]
        };
        let failing = "the disk has a read error there, at byte 4096, and is failing";
        let no_json = r#""content":{"type":"crypto_LUKS","version":"2","json_error":"x"}"#;
        for (dump, advice) in [
            (Dumped::open(LUKS, LUKS2), open),
            (Dumped::with_integrity(LUKS, LUKS2), open),
            (Dumped::open(no_json, LUKS2), open),
            (Dumped::closed(LUKS), closed),
        ] {
            assert_eq!(dump.says(seen_in(&both_damaged())), says(SOMETHING, advice));
            assert_eq!(dump.says(unread(&[1, 5])), says(failing, advice));
            assert_eq!(dump.says_unopened(), []);
        }
        for quiet in [
            Dumped::closed(no_json),
            // Held by something else, or its header is another.
            Dumped::open(LUKS, PLAIN),
            Dumped { elsewhere: &[("data", "/h")], ..Dumped::open(LUKS, LUKS2) },
        ] {
            assert_eq!(quiet.says(seen_in(&both_damaged())), []);
        }
        let other_elsewhere = Dumped { elsewhere: &[("other", "/h")], ..Dumped::open(LUKS, LUKS2) };
        assert_eq!(other_elsewhere.says(seen_in(&both_damaged())), says(SOMETHING, open));
    }

    /// Nothing is recognised on it, and a second copy found: perhaps no
    /// container at all, so never a repair.
    #[test]
    fn a_second_copy_alone_may_be_a_leftover() {
        // autorewritten
        let dump = Dumped::closed(NOTHING);
        let leftover = "vda3: nothing is recognised on it, but an old LUKS2 header copy (the second of a header's two) is there: it may be a leftover of a container the device held before, or the device may be a LUKS2 container whose first copy is gone. Don't run cryptsetup commands on it to find out, luksDump included: they can overwrite the start of the device";
        assert_eq!(dump.says(seen_in(&hurt(healthy(), &[0]))), [Warned(leftover.into())]);
        let error = format!("vda3: the disk has a read error at its start, at byte 0: it is failing, replace it. Nothing is recognised on vda3, but the second copy of a LUKS2 header is there: it may be a container whose first copy can't be read, or that copy a leftover of one the device held before. As a container: {BY_COPY}. Don't run cryptsetup commands on /dev/vda3 without that --header: they can overwrite its start");
        assert_eq!(dump.says(unread(&[0])), [Warned(error)]);
        for nothing in [seen_in(&[0; 4096]), seen_in(&both_damaged()), unread(&[0, 4]), seen_in(&healthy())] {
            assert_eq!(dump.says(nothing), []);
        }
        assert_eq!(dump.says_unopened(), []);
    }

    /// What is something else, held or in use isn't looked at without an open
    /// LUKS mapping: a read of a bad disk costs seconds.
    #[test]
    fn a_device_in_other_use_isnt_looked_at() {
        // autorewritten
        let no_table = r#""content":null,"partition_table":null"#;
        assert!(Dumped::closed(NOTHING).looks() && Dumped::closed(no_table).looks() && Dumped::closed(LUKS).looks());
        assert!(Dumped { in_use: &["vda", "vda33"], ..Dumped::closed(NOTHING) }.looks());
        for dump in [
            Dumped::closed(EXT4),
            Dumped::closed(TABLE),
            Dumped { in_use: &["vda1", "vda3"], ..Dumped::closed(NOTHING) },
            Dumped::open(NOTHING, PLAIN),
            Dumped { holder: "md0", ..Dumped::closed(NOTHING) },
        ] {
            assert!(!dump.looks(), "{dump:?}");
            assert_eq!(dump.says(seen_in(&hurt(healthy(), &[0]))), [], "{dump:?}");
        }
        for dump in [Dumped::open(EXT4, LUKS2), Dumped::open(TABLE, LUKS2)] {
            assert!(dump.looks(), "{dump:?}");
        }
        assert!(Dumped { in_use: &["vda3"], ..Dumped::open(NOTHING, LUKS2) }.looks());
    }

    /// The refusal for a container whose first copy is gone.
    fn first_gone(taken: &str, how: &str, never: &str) -> [Said; 1] {
        [Refused(format!("vda3: the first copy of its LUKS2 header is gone (cryptsetup uses the second one; {PROOF}): {SOMETHING}. This dump {taken}, so bko-holt load can't restore it: repair the header (`cryptsetup {how} /dev/vda3` as root writes the first copy anew from the second), then dump and back up again.{never} But don't repair it if you open it with a header kept elsewhere (cryptsetup's --header): the copy on /dev/vda3 is then an old one, and a repair would write over the start of the device"))]
    }

    /// The refusal for a KIND mapping, dm-0, that WHY tells no header of.
    fn no_header(kind: &str, taken: &str, why: &str) -> [Said; 1] {
        [Refused(format!("vda3: a {kind} mapping (dm-0) is open on it, but this dump {taken}, so bko-holt load can't restore this dump: {why}. Keep the mapping open, as it may not open again: copy its data elsewhere first, then what can still be read of the header (the start of /dev/vda3), before anything is tried on it"))]
    }

    const NOT_THERE: &str = "no whole header of that mapping's is at its start: it is damaged or written over, both copies of a LUKS2 one, or it is kept elsewhere (cryptsetup's --header)";

    /// An open LUKS2 mapping with the second copy's UUID proves the
    /// container whose first copy is gone, whatever its start is taken for.
    #[test]
    fn an_open_container_without_its_first_copy_is_said() {
        // autorewritten
        let gone = || seen_in(&hurt(healthy(), &[0]));
        assert_eq!(Dumped::open(NOTHING, LUKS2).says(gone()), first_gone(UNKNOWN, "luksDump", ""));
        assert_eq!(Dumped::open(EXT4, LUKS2).says(gone()), first_gone(AS_EXT4, "repair", ""));
        assert_eq!(Dumped::open(TABLE, LUKS2).says(gone()), first_gone(AS_TABLE, "repair", ""));
        let upper = LUKS2.replace("b93c93b3", "B93C93B3");
        assert_eq!(Dumped::open(NOTHING, &upper).says(gone()), first_gone(UNKNOWN, "luksDump", ""));
        // Under dm-integrity no repair makes the dump restorable.
        let never = " (load refuses that one too: the container has dm-integrity, `cryptsetup luksFormat --integrity`, which load doesn't make.)";
        assert_eq!(Dumped::with_integrity(NOTHING, LUKS2).says(gone()), first_gone(UNKNOWN, "luksDump", never));
        // Between, but not dm-integrity's.
        let hotzone = Dumped { dm: vec![("dm-0", "", LUKS2), ("dm-1", "dm-0", r#""crypt_type":"SUBDEV""#)], ..Dumped::with_integrity(NOTHING, LUKS2) };
        assert_eq!(hotzone.says(gone()), first_gone(UNKNOWN, "luksDump", ""));
        // Its first copy unreadable.
        for (vda3, taken) in [(NOTHING, UNKNOWN), (EXT4, AS_EXT4)] {
            let error = error_at(0, DATA_FIRST);
            let want = format!("vda3: the first copy of its LUKS2 header can't be read ({PROOF}): {error}. This dump {taken}, so bko-holt load can't restore it");
            assert_eq!(Dumped::open(vda3, LUKS2).says(unread(&[0])), [Refused(want)]);
        }
    }

    /// Another LUKS mapping, LUKS1's or another container's, or no copy at
    /// all: no proof, but load can't make what that sits on.
    #[test]
    fn an_open_mapping_without_a_header_is_said() {
        // autorewritten
        let gone = || seen_in(&hurt(healthy(), &[0]));
        let luks1 = LUKS2.replace("LUKS2", "LUKS1");
        let other = LUKS2.replace("b93c93b3", "00000000");
        let no_uuid = r#""dm_name":"data","crypt_type":"LUKS2""#;
        for (vda3, taken) in [(NOTHING, UNKNOWN), (EXT4, AS_EXT4)] {
            for (dm, kind) in [(&*luks1, "LUKS1"), (&*other, "LUKS2"), (no_uuid, "LUKS2")] {
                assert_eq!(Dumped::open(vda3, dm).says(gone()), no_header(kind, taken, NOT_THERE));
            }
        }
        for dump in [Dumped::open(NOTHING, LUKS2), Dumped::with_integrity(NOTHING, LUKS2)] {
            assert_eq!(dump.says(seen_in(&both_damaged())), no_header("LUKS2", UNKNOWN, NOT_THERE));
            let unopened = "/dev/vda3 couldn't be opened to look for its header";
            assert_eq!(dump.says_unopened(), no_header("LUKS2", UNKNOWN, unopened));
            let error = "the disk has a read error at its start, at byte 0, and no whole header of that mapping's could be read";
            assert_eq!(dump.says(unread(&[0, 4])), no_header("LUKS2", UNKNOWN, error));
            // Only the first copy's loss is said so.
            assert_eq!(dump.says(seen_in(&hurt(healthy(), &[IN_SECOND]))), no_header("LUKS2", UNKNOWN, NOT_THERE));
        }
    }

    /// A header kept elsewhere, by the mapping's name or as device-mapper
    /// writes that: whatever is at the device's start.
    #[test]
    fn an_open_container_with_its_header_elsewhere_is_said() {
        // autorewritten
        let says = |name: &str, taken: &str| {
            [Refused(format!("vda3: the container on it ({name}, open) has its LUKS header elsewhere (header=/boot/h), and this dump {taken}: bko-holt load doesn't make such a container, so it can't restore this dump. The files mounted from it are backed up as usual"))]
        };
        for (vda3, taken) in [(NOTHING, UNKNOWN), (EXT4, AS_EXT4)] {
            for seen in [None, Some(seen_in(&hurt(healthy(), &[0]))), Some(seen_in(&both_damaged()))] {
                let elsewhere = &[("other", "/o"), ("data", "/boot/h")];
                let dump = Dumped { elsewhere, ..Dumped::open(vda3, LUKS2) };
                assert_eq!(dump.says_of(seen.clone()), says("data", taken));
                let dump = Dumped { elsewhere, ..Dumped::with_integrity(vda3, LUKS2) };
                assert_eq!(dump.says_of(seen), says("data", taken));
            }
        }
        let escaped = r#""dm_name":"my\\x20data","crypt_type":"LUKS2""#;
        let dump = Dumped { elsewhere: &[("my data", "/boot/h")], ..Dumped::open(NOTHING, escaped) };
        assert_eq!(dump.says_unopened(), says("my data", UNKNOWN));
        // A plain mapping isn't LUKS's, whatever is said of its name.
        let dump = Dumped { elsewhere: &[("data", "/boot/h")], ..Dumped::open(NOTHING, PLAIN) };
        assert_eq!(dump.says_unopened(), []);
    }

    /// The mapping is looked for through up to three devices that cryptsetup
    /// puts between, and through nothing else.
    #[test]
    fn a_mapping_is_found_through_cryptsetups_own_devices() {
        // autorewritten
        // vda3, N devices between (dm-1 to dm-N), and the mapping, dm-0.
        let chain = |n: usize| {
            let names = ["dm-0", "dm-1", "dm-2", "dm-3", "dm-4"];
            let between = (1..=n).map(|i| (names[i], names[if i == n { 0 } else { i + 1 }], DIF));
            let dm = std::iter::once(("dm-0", "", LUKS2)).chain(between).collect();
            Dumped { holder: "dm-1", dm, ..Dumped::closed(NOTHING) }
        };
        for (n, warnings) in [(1, 1), (2, 1), (3, 1), (4, 0)] {
            assert_eq!(chain(n).says_unopened().len(), warnings, "{n}");
        }
        // Round and round.
        let round = Dumped { dm: vec![("dm-0", "", LUKS2), ("dm-1", "dm-2", DIF), ("dm-2", "dm-1", DIF)], ..chain(2) };
        assert_eq!(round.says_unopened(), []);
        // Through another one: only what that one itself is.
        let plain = Dumped { dm: vec![("dm-0", "", LUKS2), ("dm-1", "dm-0", PLAIN)], ..chain(1) };
        assert!(matches!(&plain.says_unopened()[..], [Refused(w)] if w.starts_with("dm-1: a LUKS2 mapping (dm-0) ")));
        // Of two mappings, the first.
        let luks1 = LUKS2.replace("LUKS2", "LUKS1");
        let two = Dumped { dm: vec![("dm-0", "", LUKS2), ("dm-1", "dm-0", &luks1)], ..chain(1) };
        assert!(matches!(&two.says_unopened()[0], Refused(w) if w.starts_with("vda3: a LUKS1 mapping (dm-1) is open on it")));
    }

    /// A healthy container on an `integritysetup` device, whose mapping is on
    /// that and not on the partition under it, is no warning, whatever that
    /// device's name; nor is the partition, when its header is damaged.
    #[test]
    fn a_container_on_an_integrity_device_is_that_devices() {
        // autorewritten
        let t = Tree::new("lukscopy-integrity");
        t.file("/dev/vda3", vec![0; MIB]);
        for (name, img, warns) in [("under", healthy(), 0), ("x_dif", healthy(), 0), ("under", first_damaged(), 1), ("x_dif", first_damaged(), 1)] {
            t.file("/dev/dm-0", img);
            let v = value_of(&format!(
                r#"[{{"name":"vda","partitions":[{{"name":"vda3","content":null,"holders":["dm-0"]}}]}},
                    {{"name":"dm-0",{LUKS},"holders":["dm-1"],"dm":{{"dm_name":"{name}","target":"crypt","crypt_type":"INTEGRITY"}}}},
                    {{"name":"dm-1",{EXT4},"dm":{{{LUKS2},"target":"crypt"}}}}]"#
            ));
            let sys = sys_at(&t);
            warn_bad_copies(&sys, &[v.as_array().unwrap()], &[], &[]);
            let w = sys.warnings();
            assert_eq!(w.len(), warns, "{name}: {w:?}");
            assert!(w.iter().all(|w| w.starts_with("dm-0: the first copy")), "{w:?}");
        }
    }

    /// Each device of each section and its partitions, in their order, by
    /// what messages call it and at its own node.
    #[test]
    fn every_device_of_the_dump_is_looked_at() {
        // autorewritten
        let t = Tree::new("lukscopy-warn");
        for d in ["vda", "vda1", "vda2", "mapper/vg-lv", "md0"] {
            t.file(&format!("/dev/{d}"), first_damaged());
        }
        let disks = value_of(&format!(r#"[{{"name":"vda",{LUKS},"partitions":[{{"name":"vda1",{NOTHING}}},{{"name":"vda2",{LUKS}}}]}}]"#));
        let md = value_of(&format!(r#"[{{"name":"md0",{LUKS}}}]"#));
        let dm = value_of(&format!(r#"[{{"name":"dm-7","path":"/dev/mapper/vg-lv",{LUKS},"dm":{{"vg":"vg","lv":"lv"}}}}]"#));
        let sections = [&disks, &md, &dm].map(|v| v.as_array().unwrap().as_slice());
        let sys = sys_at(&t);
        warn_bad_copies(&sys, &sections, &[], &[]);
        let w = sys.warnings();
        assert_eq!(w.iter().map(|w| w.split(": ").next().unwrap()).collect::<Vec<_>>(), ["vda", "vda1", "vda2", "md0", "vg/lv"]);
        assert!(w[4].contains("`cryptsetup luksDump /dev/mapper/vg-lv`"), "{}", w[4]);
        // The dump only looked.
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == first_damaged());
        // Not as root: nothing is said, nor read.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        warn_bad_copies(&sys, &sections, &[], &[]);
        assert!(sys.warnings().is_empty() && sys.luks_looks.borrow().is_empty());
    }

    /// Looked at once for all warnings, and through the page cache only where
    /// the disk shows nothing and the cache has what it couldn't read.
    #[test]
    fn a_look_is_kept_for_the_next_warning() {
        // autorewritten
        let t = Tree::new("lukscopy-look");
        let sys = sys_at(&t);
        t.file("/dev/vda3", first_damaged());
        let first = look(&sys, "/dev/vda3");
        assert_eq!(first, Some(seen_in(&first_damaged())));
        let l = kept(&sys).unwrap();
        assert_eq!((&l.shown, l.copies, l.no_copy, l.cached_only), (&first, FIRST_DAMAGED, None, false));
        t.file("/dev/vda3", healthy());
        assert_eq!(look(&sys, "/dev/vda3"), first);
        // That it can't be opened, too.
        assert_eq!(look(&sys, "/dev/vda4"), None);
        t.file("/dev/vda4", healthy());
        assert_eq!(look(&sys, "/dev/vda4"), None);
        assert_eq!(sys.luks_looks.borrow().get("/dev/vda4").unwrap().copies, Copies::Unknown);
        // A bad block in one copy: as the disk has it; at the very start,
        // where nothing of it can be read: as the cache has it.
        for (node, at, want) in [("/dev/vda5", 5000, FIRST_UNREADABLE), ("/dev/vda6", 0, Copies::Whole)] {
            t.file(node, healthy());
            crate::bytes::fail_read(&t.p(node), at);
            assert_eq!(look(&sys, node).unwrap().copies, want, "{node}");
            assert_eq!(sys.luks_looks.borrow().get(node).unwrap().copies, want, "{node}");
        }
    }

    #[test]
    fn hands_off_a_header_with_a_read_error_or_none() {
        // autorewritten
        let says = |seen: Option<Seen>| {
            let sys = Sys::new("/nonexistent", Box::new(FakeRunner::default()), true);
            keep(&sys, found(seen));
            hands_off(&sys, "/dev/vda3")
        };
        let error = "the disk has a read error in that header, at byte 4096";
        let none = "neither copy of that header is whole";
        assert_eq!(says(Some(unread(&[1]))), Some((error.into(), false)));
        assert_eq!(says(Some(unread(&[1, 5]))), Some((format!("{error}, and {none}"), true)));
        assert_eq!(says(Some(seen_in(&both_damaged()))), Some((none.into(), true)));
        assert_eq!(says(None), None);
        for fine in [healthy(), first_damaged(), container(3, 4)] {
            assert_eq!(says(Some(seen_in(&fine))), None);
        }
    }
}
