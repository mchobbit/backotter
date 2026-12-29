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
    use crate::luksheader::sample::{copy, json};
    use crate::sys::{FakeRunner, Runner};
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    const U: &str = "b93c93b3-cf55-40e1-9972-c5b49656a810";

    /// A container of 2 MiB, its header's copies of 16 KiB with sequence
    /// ids S1 and S2, 0x5a from the end of its 256 KiB keyslots area on.
    fn container(s1: u64, s2: u64) -> Vec<u8> {
        let j = json(1 << 20, 256 << 10);
        let mut b = copy(U, 0, 16384, s1, &j);
        b.extend(copy(U, 16384, 16384, s2, &j));
        b.resize((32 << 10) + (256 << 10), 0x11);
        b.resize(2 << 20, 0x5a);
        b
    }

    fn hurt(mut b: Vec<u8>, at: usize) -> Vec<u8> {
        b[at..at + 9].copy_from_slice(b"BKODAMAGE");
        b
    }

    #[test]
    fn copies_sees_what_cryptsetup_repairs() {
        let state = |b: &[u8]| read(&crate::bytes::MemSource(b.to_vec())).copies;
        let good = container(3, 3);
        assert_eq!(state(&good), Copies::Whole);
        assert_eq!(state(&container(3, 4)), Copies::Bad("first", "older than the second"));
        assert_eq!(state(&container(4, 3)), Copies::Bad("second", "older than the first"));
        // The JSON (its checksum) or the magic.
        for at in [5000, 0] {
            assert_eq!(state(&hurt(good.clone(), at)), Copies::Bad("first", "damaged"), "{at}");
            assert_eq!(state(&hurt(good.clone(), 16384 + at)), Copies::Bad("second", "damaged"), "{at}");
        }
        assert_eq!(state(&hurt(hurt(good.clone(), 5000), 16384 + 5000)), Copies::Unknown);
        assert_eq!(state(&[0; 65536]), Copies::Unknown);
        assert_eq!(state(b""), Copies::Unknown);
        let mut one = vec![0u8; 65536];
        one[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        assert_eq!(state(&one), Copies::Whole);
    }

    #[test]
    fn area_is_what_cryptsetup_reads() {
        let of = |b: &[u8]| read(&crate::bytes::MemSource(b.to_vec())).far;
        let far = Some((32 << 10) + (256 << 10));
        assert_eq!(of(&container(3, 3)), far);
        assert_eq!(of(&hurt(container(3, 3), 0)), far);
        assert_eq!(of(&hurt(hurt(container(3, 3), 0), 16384)), None);
        // The copies differ: as far as the larger says, whichever it is.
        let (small, large) = (json(1 << 20, 256 << 10), json(1 << 20, 512 << 10));
        for (a, b) in [(&small, &large), (&large, &small)] {
            let mut c = copy(U, 0, 16384, 3, a);
            c.extend(copy(U, 16384, 16384, 4, b));
            c.resize(2 << 20, 0);
            assert_eq!(of(&c), Some((32 << 10) + (512 << 10)));
        }
        // LUKS1: a 64-byte key, 4000 stripes, the last slot at sector 3584.
        let mut b = vec![0u8; 4096];
        b[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        b[108..112].copy_from_slice(&64_u32.to_be_bytes());
        for i in 0..8 {
            b[208 + 48 * i + 40..][..4].copy_from_slice(&(8 + 512 * u32::try_from(i).unwrap()).to_be_bytes());
            b[208 + 48 * i + 44..][..4].copy_from_slice(&4000_u32.to_be_bytes());
        }
        assert_eq!(of(&b), Some(3592 * 512 + 4000 * 64));
    }

    /// Looks at the file it is given as cryptsetup would, and writes to it.
    struct Writes(Rc<RefCell<Vec<(String, Vec<u8>, u32)>>>);
    impl Runner for Writes {
        fn run(&self, _: &str, args: &[&str]) -> Option<String> {
            use std::os::unix::fs::PermissionsExt;
            let b = std::fs::read(args[0]).ok()?;
            let mode = std::fs::metadata(args[0]).ok()?.permissions().mode() & 0o7777;
            self.0.borrow_mut().push((args[0].to_string(), b, mode));
            std::fs::write(args[0], b"repaired").ok()?;
            Some(String::new())
        }
    }

    /// cryptsetup gets a private file: the header area, a hole after it, as
    /// long as the source; whatever it writes there, the source stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_source_is_never_given_to_cryptsetup() {
        let t = Tree::new("lukscopy-run");
        let b = hurt(container(3, 3), 5000);
        t.file("/dev/vda5", b.clone());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sys = Sys::new(t.root(), Box::new(Writes(seen.clone())), true);
        let h = Header::new(&sys, "/dev/vda5");
        assert!(h.run(|n| sys.run("cryptsetup", &[n]), Option::is_none).unwrap().is_some());
        let (at, got, mode) = seen.borrow()[0].clone();
        assert!(at.starts_with("/proc/"), "{at}");
        assert_eq!(mode, 0o600);
        assert_eq!(got.len(), b.len());
        // Up to a multiple of 64 KiB.
        let n = ((32_usize << 10) + (256 << 10)).next_multiple_of(65536);
        assert!(got[..n] == b[..n] && got[n..].iter().all(|x| *x == 0));
        // It failed there: with a damaged copy, never on the source.
        let ran = RefCell::new(Vec::new());
        let why = h.run(|n| ran.borrow_mut().push(n.to_string()), |()| true).unwrap_err();
        assert_eq!(*ran.borrow(), [at.clone()]);
        assert!(why.contains("failed on a private copy") && why.contains("the header's first copy is damaged"), "{why}");
        assert!(std::fs::read(t.p("/dev/vda5")).unwrap() == b);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // Gone with it (another test may have a file by that number now).
        let ino = |p: &str| std::fs::metadata(p).map(|m| std::os::unix::fs::MetadataExt::ino(&m)).ok();
        let was = ino(&at);
        drop(h);
        assert!(was.is_some() && ino(&at) != was);
        // Both whole: the source too, where it writes nothing.
        t.file("/dev/vda6", container(3, 3));
        let h = Header::new(&sys, "/dev/vda6");
        assert_eq!(h.run(str::to_string, |_| true).unwrap(), "/dev/vda6");
        assert_ne!(h.run(str::to_string, |_| false).unwrap(), "/dev/vda6");
    }

    /// The real cryptsetup, where there is one: the same key test and header
    /// backup as from the source, and the source's bytes stay, either copy
    /// damaged too (where, run on the source, it writes there).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_cryptsetup_answers_from_the_copy() {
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
                let _ = std::fs::remove_file(&out);
                sys.run("cryptsetup", &["luksHeaderBackup", on, "--header-backup-file", &out])
            };
            h.run(run, Option::is_none).unwrap().expect("luksHeaderBackup");
            std::fs::read(&out).unwrap()
        };
        for at in [None, Some(5000), Some(16384 + 5000)] {
            let b = at.map_or_else(|| good.clone(), |at| hurt(good.clone(), at));
            std::fs::write(&src, &b).unwrap();
            let h = Header::new(&sys, &src);
            let test = |on: &str| {
                assert!(on.starts_with("/proc/"), "{on}");
                sys.run_code("cryptsetup", &["open", "--test-passphrase", "--verbose", &key, on])
            };
            let (said, code) = h.run(test, Option::is_none).unwrap().unwrap();
            assert_eq!((crate::lukskeys::unlocked_slot(&said), code), (Some(0), 0), "{at:?}");
            let kept = backup(&h);
            assert!(std::fs::read(&src).unwrap() == b, "{at:?}: written to");
            assert_eq!(kept.len(), 16 << 20);
            if at.is_none() {
                assert!(kept == good[..16 << 20]);
            }
            assert_eq!(seen(&kept, Vec::new()).copies, Copies::Whole, "{at:?}");
        }
    }

    /// No copy: the source where cryptsetup writes nothing, else not run.
    #[test]
    fn without_a_copy_the_source_only_when_whole() {
        let h = |copies| Header { node: "/dev/vda5", copies, copy: Err(NoCopy::Other("no memfd".into())) };
        assert_eq!(h(Copies::Whole).run(str::to_string, |_| false).unwrap(), "/dev/vda5");
        let never = |n: &str| -> () { panic!("run on {n}") };
        let why = h(Copies::Bad("second", "damaged")).run(never, |()| false).unwrap_err();
        for want in ["no memfd", "isn't run on /dev/vda5 itself", "second copy is damaged"] {
            assert!(why.contains(want), "{want}: {why}");
        }
        assert!(h(Copies::Unknown).run(never, |()| false).is_err());
        // A read error in the header's area is said, when cryptsetup fails
        // on it too.
        let h = Header { node: "/dev/vda5", copies: Copies::Whole, copy: Err(NoCopy::Unread(409_600)) };
        assert_eq!(h.run(str::to_string, |_| false).unwrap(), "/dev/vda5");
        let why = h.run(str::to_string, |_| true).unwrap_err();
        assert!(why.contains("a read error in the header's area, at byte 409600") && why.contains("cryptsetup failed on /dev/vda5 itself too"), "{why}");
        // Nor on a device bko-holt can't open.
        let t = Tree::new("lukscopy-noopen");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let why = Header::new(&sys, "/dev/vda5").run(never, |()| false).unwrap_err();
        assert!(why.contains("No such file") && why.contains("isn't run on /dev/vda5 itself"), "{why}");
    }

    /// Where the disk can't be read past the cache, or has no whole copy,
    /// what the cache shows makes nothing better.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_worse_of_disk_and_cache_counts() {
        let t = Tree::new("lukscopy-worse");
        let both = hurt(hurt(container(3, 3), 5000), 16384 + 5000);
        for (n, b) in [("/good", container(3, 3)), ("/first", hurt(container(3, 3), 5000)), ("/both", both)] {
            t.file(n, b);
        }
        let of = |disk: &str, cache: &str| {
            let (disk, cache) = (t.p(disk), t.p(cache));
            let (l, f) = take_either(&|| FileSource::open(&disk), &|| FileSource::open(&cache));
            assert_eq!(l.no_copy.is_none(), f.is_ok());
            assert!(!l.cached_only || !disk.exists());
            (l.copies, f.is_ok())
        };
        let first = Copies::Bad("first", "damaged");
        assert_eq!(of("/good", "/both"), (Copies::Whole, true));
        assert_eq!(of("/first", "/good"), (first, true));
        assert_eq!(of("/both", "/good"), (Copies::Unknown, true));
        assert_eq!(of("/none", "/good"), (Copies::Unknown, true));
        assert_eq!(of("/none", "/first"), (Copies::Unknown, true));
        assert!(take_either(&|| FileSource::open(&t.p("/none")), &|| FileSource::open(&t.p("/first"))).0.cached_only);
    }

    /// A disk with bad blocks, read past the page cache: a read that
    /// touches one gives nothing.  Counts those, and all of them.
    struct BadAt {
        disk: Vec<u8>,
        bad: Vec<usize>,
        failed: std::cell::Cell<usize>,
        reads: std::cell::Cell<usize>,
    }
    impl ByteSource for BadAt {
        fn size(&self) -> u64 {
            self.disk.len() as u64
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.set(self.reads.get() + 1);
            let at = usize::try_from(offset).unwrap();
            let end = (at + len).min(self.disk.len());
            if self.bad.iter().any(|b| b * 4096 < end && (b + 1) * 4096 > at) {
                self.failed.set(self.failed.get() + 1);
                return Vec::new();
            }
            self.disk[at.min(end)..end].to_vec()
        }
    }

    impl ByteSource for Rc<BadAt> {
        fn size(&self) -> u64 {
            (**self).size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            (**self).read_at(offset, len)
        }
    }

    fn bad_at(disk: Vec<u8>, bad: &[usize]) -> Rc<BadAt> {
        Rc::new(BadAt { disk, bad: bad.to_vec(), failed: 0.into(), reads: 0.into() })
    }

    /// 10 MiB, its header's copies of SIZE.
    fn sized(size: usize) -> Vec<u8> {
        let j = json(9 << 20, 256 << 10);
        let mut b = copy(U, 0, size, 3, &j);
        b.extend(copy(U, size as u64, size, 3, &j));
        b.resize(10 << 20, 0x5a);
        b
    }

    /// (the header, whether all was read, failed reads, reads) of DISK with
    /// the blocks BAD.
    fn read_bad(disk: Vec<u8>, bad: &[usize]) -> (Copies, bool, usize, usize) {
        let src = bad_at(disk, bad);
        let s = read(&src);
        (s.copies, s.bad.is_empty(), src.failed.get(), src.reads.get())
    }

    #[test]
    fn a_bad_sector_costs_little_and_hides_no_copy() {
        let first = Copies::Bad("first", "unreadable");
        let second = Copies::Bad("second", "unreadable");
        // Copies of 16 KiB: blocks 0-3 and 4-7; the rest is never read.
        assert_eq!(read_bad(sized(16384), &[]), (Copies::Whole, true, 0, 4));
        for (bad, want, failed) in [(0, first, 1), (1, first, 2), (3, first, 2), (5, second, 2), (100, Copies::Whole, 0), (512, Copies::Whole, 0), (2000, Copies::Whole, 0)] {
            let (c, all, f, _) = read_bad(sized(16384), &[bad]);
            assert_eq!((c, all, f), (want, want == Copies::Whole, failed), "{bad}");
        }
        // Of 4 MiB: blocks 0-1023 and 1024-2047.
        for (bad, want) in [(1, first), (5, first), (100, first), (512, first), (2000, second)] {
            let (c, all, f, _) = read_bad(sized(4 << 20), &[bad]);
            assert_eq!((c, all, f), (want, false, 2), "{bad}");
        }
        // A dead disk is given up on.
        for size in [16384, 4 << 20] {
            let (c, all, f, reads) = read_bad(sized(size), &(0..2560).collect::<Vec<_>>());
            assert!(c == Copies::Unknown && !all && f <= 17 && reads <= 17, "{f} {reads}");
            let (_, _, f, _) = read_bad(sized(size), &(1..2560).collect::<Vec<_>>());
            assert!(f <= 17, "{f}");
        }
    }

    #[test]
    fn the_second_copy_is_found_at_every_legal_offset() {
        for size in legal_offsets() {
            let whole = sized(size);
            assert_eq!(read_bad(whole.clone(), &[]).0, Copies::Whole, "{size}");
            // The first copy's start unreadable, its magic gone, its JSON
            // damaged, its size wrong.
            assert_eq!(read_bad(whole.clone(), &[0]).0, Copies::Bad("first", "unreadable"), "{size}");
            for at in [0, 5000, 8] {
                assert_eq!(read_bad(hurt(whole.clone(), at), &[]).0, Copies::Bad("first", "damaged"), "{size} {at}");
            }
        }
    }

    /// The disk's bad block is asked of the page cache once, and what the
    /// cache has of the rest makes nothing of the disk's state worse or
    /// better (the lab's block 1: "neither copy", said beside "the first").
    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_error_gives_one_state_and_few_failed_reads() {
        let first = Copies::Bad("first", "unreadable");
        let second = Copies::Bad("second", "unreadable");
        // Block 66: in the keyslots.
        for (bad, want, failed) in [(1, first, 2), (5, second, 2), (66, Copies::Whole, 2)] {
            let (disk, cache) = (bad_at(container(3, 3), &[bad]), bad_at(container(3, 3), &[bad]));
            let (l, f) = take_either(&|| Ok(disk.clone()), &|| Ok(cache.clone()));
            let at = bad as u64 * 4096;
            assert_eq!((l.copies, l.shown.unwrap().copies), (want, want), "{bad}");
            assert_eq!((l.no_copy, f.unwrap_err()), (Some(NoCopy::Unread(at)), NoCopy::Unread(at)));
            assert_eq!((disk.failed.get(), cache.failed.get(), cache.reads.get()), (failed, 1, 1), "{bad}");
            // The cache has it: a copy, but the state is the disk's.
            let cache = bad_at(container(3, 3), &[]);
            let (l, f) = take_either(&|| Ok(disk.clone()), &|| Ok(cache.clone()));
            assert_eq!((l.copies, l.shown.unwrap().copies, l.cached_only), (want, want, true), "{bad}");
            assert!(read_back(&f.unwrap(), 0, 32768).unwrap() == container(3, 3)[..32768]);
        }
        let (disk, cache) = (bad_at(container(3, 3), &[1, 5]), bad_at(container(3, 3), &[1, 5]));
        let (l, _) = take_either(&|| Ok(disk.clone()), &|| Ok(cache.clone()));
        assert_eq!((l.copies, cache.failed.get()), (Copies::Unknown, 1));
    }

    /// A container whose header can't be copied is tried once in a dump,
    /// for the kept header, the key file's test and the warning.
    #[test]
    fn a_header_that_cant_be_read_is_tried_once() {
        let t = Tree::new("lukscopy-once");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let why = |h: &Header<'_>| h.copy.as_ref().err().cloned();
        let e = why(&Header::new(&sys, "/dev/vda5"));
        assert!(e.is_some());
        t.file("/dev/vda5", hurt(container(3, 3), 5000));
        assert_eq!(why(&Header::new(&sys, "/dev/vda5")), e);
        assert_eq!(look(&sys, "/dev/vda5"), None);
        // What it found of one that could be is the warning's too.
        t.file("/dev/vda6", hurt(container(3, 3), 5000));
        Header::new(&sys, "/dev/vda6");
        std::fs::remove_file(t.p("/dev/vda6")).unwrap();
        assert_eq!(look(&sys, "/dev/vda6").unwrap().copies, Copies::Bad("first", "damaged"));
    }

    /// SYS's warnings; those that say load can't restore the dump are the
    /// layout's `restore_refused` too, with no option that answers them, so
    /// that a stick backup doesn't end as good (stick-backup.md).
    fn said(sys: &Sys) -> Vec<String> {
        let w = sys.warnings();
        let lost: Vec<&str> = w.iter().map(String::as_str).filter(|x| x.contains("can't restore")).collect();
        let r = sys.restore_refused().unwrap_or_default();
        assert_eq!(r.iter().filter_map(|x| x.get_str("text")).collect::<Vec<_>>(), lost);
        assert!(r.iter().all(|x| x.get("accept").is_some_and(Value::is_null)), "{r:?}");
        w
    }

    /// An open LUKS2 mapping with the second copy's UUID proves the
    /// container whose first copy is gone; no other holder does.
    #[test]
    fn an_open_container_without_its_first_copy_is_said() {
        let t = Tree::new("lukscopy-open");
        t.file("/dev/vda3", hurt(container(3, 3), 0));
        let warned_as = |now: &str, kind: &str, uuid: &str| -> Vec<String> {
            let v = crate::json::parse(&format!(
                r#"[{{"name":"vda","partition_table":{{"type":"gpt"}},"partitions":[{{"name":"vda3",{now},"holders":["dm-0"]}}]}},
                    {{"name":"dm-0","content":{{"type":"ext4"}},"dm":{{"target":"crypt","crypt_type":"{kind}","luks_uuid":"{uuid}"}}}}]"#
            ))
            .unwrap();
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            warn_bad_copies(&sys, &[v.as_array().unwrap()], &[], &[]);
            said(&sys)
        };
        let warned = |kind: &str, uuid: &str| warned_as(r#""content":null"#, kind, uuid);
        let w = warned("LUKS2", U);
        assert_eq!(w.len(), 1, "{w:?}");
        for want in ["vda3: the first copy of its LUKS2 header is gone", "load can't restore it", "`cryptsetup luksDump /dev/vda3`", "then dump and back up again"] {
            assert!(w[0].contains(want), "{want}: {}", w[0]);
        }
        assert!(warned("PLAIN", U).is_empty());
        assert!(w[0].contains("But don't repair it if you open it with a header kept elsewhere"), "{}", w[0]);
        // Another container's mapping, or LUKS1's: no proof that the copy is
        // its, but load can't make what that sits on.
        let lost = |w: Vec<String>, kind: &str| {
            assert_eq!(w.len(), 1, "{w:?}");
            for want in [&format!("vda3: a {kind} mapping (dm-0) is open on it"), "bko-holt load can't restore this dump", "or it is kept elsewhere", "copy its data elsewhere first"] {
                assert!(w[0].contains(want), "{want}: {}", w[0]);
            }
            assert!(!w[0].contains("`cryptsetup"), "{}", w[0]);
        };
        lost(warned("LUKS1", U), "LUKS1");
        lost(warned("LUKS2", "00000000-cf55-40e1-9972-c5b49656a810"), "LUKS2");
        // Its start taken for something else now: said on that proof only.
        for (now, what) in [
            (r#""content":{"type":"ext4"}"#, "takes vda3 for something else (ext4,"),
            (r#""content":null,"partition_table":{"type":"dos"}"#, "takes vda3 for something else (a partition table,"),
        ] {
            let w = warned_as(now, "LUKS2", U);
            assert_eq!(w.len(), 1, "{w:?}");
            assert!(w[0].contains(what) && w[0].contains("`cryptsetup repair /dev/vda3`") && !w[0].contains("luksDump"), "{}", w[0]);
            lost(warned_as(now, "LUKS2", "00000000-cf55-40e1-9972-c5b49656a810"), "LUKS2");
            assert!(warned_as(now, "PLAIN", U).is_empty());
        }
    }

    /// A header written to while it is copied is read again; one that
    /// never holds still gives no copy.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_header_that_changes_meanwhile_is_read_again() {
        let t = Tree::new("lukscopy-race");
        let p = t.p("/dev/vda5");
        t.file("/dev/vda5", container(3, 3));
        let opened = std::cell::Cell::new(0);
        let take_with = |stops: u64| {
            opened.set(0);
            std::fs::write(&p, container(3, 3)).unwrap();
            // Each open but the first STOPS writes a newer header first.
            take(&|| {
                opened.set(opened.get() + 1);
                if (2..=stops).contains(&opened.get()) {
                    std::fs::write(&p, container(3 + opened.get(), 3 + opened.get())).unwrap();
                }
                FileSource::open(&p)
            })
        };
        let (s, f) = take_with(2);
        assert_eq!((s.unwrap().copies, opened.get()), (Copies::Whole, 4));
        assert!(read_back(&f.unwrap(), 0, 32768).unwrap() == container(5, 5)[..32768]);
        let (_, f) = take_with(u64::MAX);
        assert_eq!(f.unwrap_err(), NoCopy::Changing);
        // That state passes: not tried through the cache, nor kept.
        let n = std::cell::Cell::new(3);
        let (l, _) = take_either(
            &|| {
                n.set(n.get() + 1);
                Ok(crate::bytes::MemSource(container(n.get(), n.get())))
            },
            &|| -> std::io::Result<Plain<File>> { panic!("tried") },
        );
        assert_eq!(l.no_copy, Some(NoCopy::Changing));
    }

    /// Neither copy can be read, or both are damaged, or the device can't be
    /// opened, and a LUKS mapping is open on it: said, with what is known,
    /// with --keep-luks-header or without, and through dm-integrity's device
    /// too, which is no container itself.
    #[test]
    fn an_open_container_without_a_header_is_said() {
        let t = Tree::new("lukscopy-lost");
        t.file("/dev/vda3", hurt(hurt(container(3, 3), 0), 16384));
        let v = |dif: bool, content: &str, kind: &str| {
            let on = if dif { "dm-1" } else { "dm-0" };
            let dif = if dif {
                r#",{"name":"dm-1","content":null,"holders":["dm-0"],"dm":{"dm_name":"data_dif","target":"crypt","crypt_type":"SUBDEV"}}"#
            } else {
                ""
            };
            crate::json::parse(&format!(
                r#"[{{"name":"vda","partitions":[{{"name":"vda3","content":{content},"holders":["{on}"]}}]}},
                    {{"name":"dm-0","content":{{"type":"ext4"}},"dm":{{"dm_name":"data","target":"crypt","crypt_type":"{kind}","luks_uuid":"{U}"}}}}{dif}]"#
            ))
            .unwrap()
        };
        let warned = |v: &Value, looked: Option<Looked>| {
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            if let Some(l) = looked {
                sys.luks_looks.borrow_mut().insert("/dev/vda3".into(), l);
            }
            warn_bad_copies(&sys, &[v.as_array().unwrap()], &[], &[]);
            said(&sys)
        };
        let look = |s| Looked { shown: s, copies: Copies::Unknown, no_copy: None, cached_only: false };
        for kind in ["LUKS1", "LUKS2"] {
            for dif in [false, true] {
                let w = warned(&v(dif, "null", kind), None);
                assert_eq!(w.len(), 1, "{w:?}");
                for want in [&format!("vda3: a {kind} mapping (dm-0) is open on it"), "load can't restore this dump", "damaged or written over", "Keep the mapping open"] {
                    assert!(w[0].contains(want), "{want}: {}", w[0]);
                }
            }
        }
        assert!(warned(&v(false, "null", "PLAIN"), None).is_empty());
        let whole = look(Some(super::read(&crate::bytes::MemSource(container(3, 3)))));
        assert!(warned(&v(true, r#"{"type":"crypto_LUKS","version":"2"}"#, "LUKS2"), Some(whole)).is_empty());
        let read = read(&*bad_at(container(3, 3), &[0, 4]));
        assert_eq!((read.copies, &read.bad[..]), (Copies::Unknown, &[0, 16384][..]));
        let w = warned(&v(false, "null", "LUKS2"), Some(look(Some(read))));
        assert!(w.len() == 1 && w[0].contains("the disk has a read error at its start, at byte 0"), "{w:?}");
        let w = warned(&v(false, "null", "LUKS2"), Some(look(None)));
        assert!(w.len() == 1 && w[0].contains("/dev/vda3 couldn't be opened"), "{w:?}");
        // One copy, either: its read error, and no repair.
        let one = |bad: usize| look(Some(super::read(&*bad_at(container(3, 3), &[bad]))));
        let luks = r#"{"type":"crypto_LUKS","version":"2"}"#;
        for (content, block, which) in [(luks, 1, "first"), (luks, 5, "second"), ("null", 0, "first")] {
            let w = warned(&v(false, content, "LUKS2"), Some(one(block)));
            assert_eq!(w.len(), 1, "{w:?}");
            for want in [
                format!("the {which} copy of its LUKS2 header can't be read"),
                format!("a read error there, at byte {}.", block * 4096),
                "may refuse to open the container again".to_string(),
                "don't close it or reboot before its data is copied to another disk".to_string(),
                "replace it, don't repair it".to_string(),
            ] {
                assert!(w[0].contains(&want), "{want}: {}", w[0]);
            }
            for not in ["cryptsetup uses", "luksDump", "repair /dev", "after that", "--header"] {
                assert!(!w[0].contains(not), "{not}: {}", w[0]);
            }
            assert_eq!(w[0].contains("load can't restore it"), content == "null", "{}", w[0]);
        }
        // Recognised, neither copy whole: the mapping is to stay open.
        let w = warned(&v(false, luks, "LUKS2"), None);
        assert!(w.len() == 1 && w[0].contains("neither copy of its LUKS2 header is whole: the disk may be failing") && w[0].contains("keep it open and don't reboot"), "{w:?}");
        let both = || look(Some(super::read(&*bad_at(container(3, 3), &[1, 5]))));
        let w = warned(&v(false, luks, "LUKS2"), Some(both()));
        assert!(w.len() == 1 && w[0].contains("a read error there, at byte 4096, and is failing") && w[0].contains("keep it open"), "{w:?}");
        assert!(warned(&v(false, luks, "PLAIN"), Some(both())).is_empty());
        // The same for the warning of metadata that can't be read.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let said = |l: Option<Looked>| {
            sys.luks_looks.borrow_mut().clear();
            if let Some(l) = l {
                sys.luks_looks.borrow_mut().insert("/dev/vda3".into(), l);
            }
            hands_off(&sys, "/dev/vda3")
        };
        assert_eq!(said(Some(one(1))), Some(("the disk has a read error in that header, at byte 4096".into(), false)));
        assert_eq!(said(Some(both())), Some(("the disk has a read error in that header, at byte 4096, and neither copy of that header is whole".into(), true)));
        assert_eq!(said(None), Some(("neither copy of that header is whole".into(), true)));
        // Looked at once for both warnings.
        assert!(sys.luks_looks.borrow().contains_key("/dev/vda3"));
        t.file("/dev/vda3", hurt(container(3, 3), 5000));
        assert_eq!(said(None), None);
        // Closed, block 0: the read error, and the way in.
        let closed = crate::json::parse(r#"[{"name":"vda","partitions":[{"name":"vda3","content":null}]}]"#).unwrap();
        let w = warned(&closed, Some(one(0)));
        assert_eq!(w.len(), 1, "{w:?}");
        for want in ["the disk has a read error at its start, at byte 0: it is failing", "a leftover", "`cryptsetup open --header FILE /dev/vda3 NAME`", "without that --header"] {
            assert!(w[0].contains(want), "{want}: {}", w[0]);
        }
        // Closed: how it can still be opened.
        let w = warned(&v(false, luks, "PLAIN"), Some(one(1)));
        assert!(w.len() == 1 && w[0].contains("`cryptsetup open --header FILE /dev/vda3 NAME`") && !w[0].contains("reboot"), "{w:?}");
        assert!(w[0].contains("`ddrescue -d -b 4096 -s 16777216 /dev/vda3 FILE MAP`, then `truncate"), "{w:?}");
        for want in ["16 MiB (more if the container was made with other header sizes)", "`mount -o ro,noload` for ext4", "`-o ro,norecovery` for XFS"] {
            assert!(w[0].contains(want), "{want}: {}", w[0]);
        }
        // Under dm-integrity no repair makes the dump restorable.
        let gone = Seen { bad: Vec::new(), copies: Copies::Bad("first", "damaged"), ..super::read(&*bad_at(container(3, 3), &[0])) };
        let w = warned(&v(true, "null", "LUKS2"), Some(look(Some(gone))));
        assert!(w.len() == 1 && w[0].contains("load refuses that one too"), "{w:?}");
    }

    /// A healthy container on an `integritysetup` device, whose mapping is on
    /// that and not on the partition under it, is no warning, whatever that
    /// device's name; nor is the partition, when its header is damaged.
    #[test]
    fn a_container_on_an_integrity_device_is_that_devices() {
        let t = Tree::new("lukscopy-integrity");
        t.file("/dev/vda3", vec![0; 1 << 20]);
        for (name, img, warns) in [("under", container(3, 3), 0), ("x_dif", container(3, 3), 0), ("under", hurt(container(3, 3), 5000), 1)] {
            t.file("/dev/dm-0", img);
            let v = crate::json::parse(&format!(
                r#"[{{"name":"vda","partitions":[{{"name":"vda3","content":null,"holders":["dm-0"]}}]}},
                    {{"name":"dm-0","content":{{"type":"crypto_LUKS","version":"2"}},"holders":["dm-1"],"dm":{{"dm_name":"{name}","target":"crypt","crypt_type":"INTEGRITY"}}}},
                    {{"name":"dm-1","content":{{"type":"ext4"}},"dm":{{"dm_name":"data","target":"crypt","crypt_type":"LUKS2","luks_uuid":"{U}"}}}}]"#
            ))
            .unwrap();
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            warn_bad_copies(&sys, &[v.as_array().unwrap()], &[], &[]);
            let w = sys.warnings();
            assert_eq!(w.len(), warns, "{name}: {w:?}");
            assert!(w.iter().all(|w| !w.contains("vda3")), "{w:?}");
        }
    }

    #[test]
    fn a_damaged_copy_is_a_warning() {
        let t = Tree::new("lukscopy-warn");
        t.file("/dev/vda1", container(3, 3));
        t.file("/dev/vda2", hurt(container(3, 3), 5000));
        t.file("/dev/vda3", hurt(container(3, 3), 16384 + 5000));
        t.file("/dev/vda4", hurt(container(3, 3), 0));
        t.file("/dev/vda5", hurt(hurt(container(3, 3), 5000), 16384 + 5000));
        for d in ["vda7", "vda8", "vdb"] {
            t.file(&format!("/dev/{d}"), hurt(container(3, 3), 0));
        }
        let v = crate::json::parse(
            r#"[{"name":"vda","content":null,"partition_table":{"type":"gpt"},"partitions":[
                {"name":"vda1","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda2","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda3","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda4","content":null},
                {"name":"vda5","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda6","content":null},
                {"name":"vda7","content":null,"holders":["dm-0"]},
                {"name":"vda8","content":null}]},
              {"name":"vdb","content":null,"partition_table":{"type":"gpt"}}]"#,
        )
        .unwrap();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        warn_bad_copies(&sys, &[v.as_array().unwrap()], &["vda8"], &[]);
        let mut w = sys.warnings();
        assert_eq!(w.len(), 4, "{w:?}");
        assert!(w[0].starts_with("vda2: the first copy of its LUKS2 header is damaged") && w[0].contains("dump and back up again after"), "{}", w[0]);
        assert!(w[1].starts_with("vda3: the second copy of its LUKS2 header is damaged") && !w[1].contains("dump and back up"), "{}", w[1]);
        for w in &w[..2] {
            assert!(w.find("First be sure").unwrap() < w.find("cryptsetup luksDump /dev/vda").unwrap(), "{w}");
            assert!(w.contains("its open mapping proves it") && !w.contains("passphrase"), "{w}");
        }
        // Closed, and neither copy whole: no word of a repair either.  Once
        // only, where its metadata can't be read (report.rs says it).
        let w5 = w.pop().unwrap();
        assert!(w5.starts_with("vda5: neither copy of its LUKS2 header is whole: the disk may be failing") && w5.contains("It isn't open, and may not open again"), "{w5}");
        assert!(!w5.contains("luksDump") && !w5.contains("repair"), "{w5}");
        let v5 = crate::json::parse(r#"[{"name":"vda5","content":{"type":"crypto_LUKS","version":"2","json_error":"x"}}]"#).unwrap();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        warn_bad_copies(&sys, &[v5.as_array().unwrap()], &[], &[]);
        assert!(sys.warnings().is_empty());
        // Perhaps not a container at all: never a repair.
        assert!(w[2].starts_with("vda4: nothing is recognised on it, but an old LUKS2 header copy"), "{}", w[2]);
        assert!(w[2].contains("may be a leftover") && w[2].contains("Don't run cryptsetup") && w[2].contains("overwrite the start"), "{}", w[2]);
        assert!(!w[2].contains("repair") && !w[2].contains("writes that copy"), "{}", w[2]);
        // The dump only looked.
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == hurt(container(3, 3), 5000));
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        warn_bad_copies(&sys, &[v.as_array().unwrap()], &["vda8"], &[]);
        assert!(sys.warnings().is_empty());
    }

    #[test]
    fn crypttab_lines_that_arent_luks() {
        for (key, options, otherwise) in [
            ("/dev/urandom", "swap,cipher=aes-xts-plain64", true),
            ("/dev/urandom", "", true),
            ("/k", "plain", true),
            ("none", "tmp=ext4", true),
            ("/k", "tcrypt-veracrypt", true),
            ("none", "luks,discard", false),
            ("none", "", false),
            ("/k", "luks,swap", false),
        ] {
            let e = crate::mounts::parse_crypttab(&format!("x /dev/vda5 {key} {options}\n"))[0].to_json(Some("vda5"));
            assert_eq!(opens_otherwise(&e), otherwise, "{key} {options}");
        }
    }
}
