//! D9 (`RustAudit1`, docs/design/rust-audit.md decision D9; ledger row H2-13):
//! every parser of disk bytes is fed truncated and bit-flipped samples and
//! must return None or Err, never panic, abort, hang or allocate without
//! bound.
//!
//! The samples (holt/tests/fixtures/d9/samples.txt) are of two shapes:
//!
//!   - a device: a real image's bytes that the parsers read, kept sparse
//!     (`*.d9`: the device's size and the non-zero 512-byte pieces of what
//!     was read; testvm/audit/rust/d9-samples.sh makes them with mkfs,
//!     cryptsetup, mdadm, LVM, ZFS, sgdisk and sfdisk, and from the farm's
//!     guest images, through the ignored test `record` below), plus the
//!     probes' own unit-test images;
//!   - a byte string one parser reads whole: an LZMA stream, a GRUB core.img
//!     or EFI image, a ZFS nvlist, a dump's JSON, LVM metadata text, a
//!     disklabel's text, an EFI load option.
//!
//! Each device sample is read by every device parser (`DEV_UNITS`) through a
//! recording source, which says what each one read and whether it
//! recognised the sample.  Then the sample is mutated, and each mutation is
//! read through a `MemSource`, through a `FileSource` over a temp file (the
//! path behind ledger row H2-01), and through a `FileSource` over the same
//! file that claims to be a 2 TiB disk (`BIG`):
//!
//!   - one bit flipped in each byte read (bit = offset % 8): for the parsers
//!     that recognised the sample, every byte of the first 64 KiB of each
//!     range they read and every 512th byte past it; for the rest the first
//!     4 KiB of each of their ranges (their magic and header).  A flip runs
//!     only the parsers that read the flipped byte: a parser that never read
//!     it can't see it;
//!   - 0x00 and 0xFF written over each aligned u32 and u64 in the first 4 KiB
//!     of each range read;
//!   - the device truncated at every length up to 64 KiB and up to the end of
//!     the last range read; above 64 KiB, every length within 64 of a range's
//!     ends and every 512th.  A parser that never asked the size and read
//!     nothing past the cut is skipped (it can't tell).
//!
//! That is the full sweep, `BKO_D9_FULL=1`; the default one, in each
//! `cargo test`, takes a deterministic subset of the same mutations (strides
//! in `Mode`), to stay well under two minutes.
//!
//! The oracle: each call under `catch_unwind` (the panic hook silenced for
//! the sweep's threads), timed (over a second is a failure, if it is again
//! in each of two more runs of the call; a watchdog aborts the run, saying
//! what it was reading, past `HANG_ABORT`), every
//! allocation over `ALLOC_CAP` aborting the run (the global allocator of
//! this test binary), and the `MemSource` and `FileSource` results compared
//! (the 2 TiB one is not: its end is elsewhere).
//! A panic is classified:
//!
//!   (a) one a release build has too (bounds, unwrap, division by zero,
//!       capacity overflow...): a bug, fixed in the parser;
//!   (b) a debug build's arithmetic overflow check ("attempt to add with
//!       overflow"): a release build wraps instead, so making it checked
//!       changes release output (ledger H2-03, "changes-output open").
//!       These are listed in `KNOWN`, exactly: a new one fails, and so does
//!       one that is gone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::option_option,
    clippy::match_same_arms
)]

use crate::bytes::{ByteSource, FileSource, MemSource};
use crate::json::Value;
use crate::probe::{self, Content};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::FileExt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// The allocation cap: this test binary's allocator.

/// The most one allocation of a parser under test may ask for.
const ALLOC_CAP: usize = 256 << 20;

thread_local! {
    /// A parser under test is running on this thread.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    /// What it is reading: sample, mutation kind, its parameter, unit.
    static CASE: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
    /// The sweep's thread: its panics are caught and classified, not printed.
    static IN_D9: Cell<bool> = const { Cell::new(false) };
    /// The last caught panic's (file, line, message).
    static LAST_PANIC: RefCell<Option<(String, u32, String)>> = const { RefCell::new(None) };
}

struct Capped;

fn over_cap(size: usize) -> bool {
    size > ALLOC_CAP && ARMED.try_with(Cell::get).unwrap_or(false)
}

#[cold]
fn refuse(size: usize) -> ! {
    let _ = ARMED.try_with(|a| a.set(false));
    let c = CASE.try_with(Cell::get).unwrap_or([0; 4]);
    let _ = writeln!(
        std::io::stderr(),
        "D9: an allocation of {size} bytes, over the cap of {ALLOC_CAP}: sample #{} mutation kind {} at {} unit #{} (see the sample and unit lists printed before)",
        c[0],
        c[1],
        c[2],
        c[3]
    );
    std::process::abort();
}

// SAFETY: every method passes its arguments to `System` unchanged, after a
// size check that never touches the pointers.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if over_cap(l.size()) {
            refuse(l.size());
        }
        // SAFETY: the caller's contract for `alloc`, passed on.
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if over_cap(l.size()) {
            refuse(l.size());
        }
        // SAFETY: the caller's contract for `alloc_zeroed`, passed on.
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if over_cap(new) {
            refuse(new);
        }
        // SAFETY: the caller's contract for `realloc`, passed on.
        unsafe { System.realloc(p, l, new) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: the caller's contract for `dealloc`, passed on.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static GLOBAL: Capped = Capped;

// ---------------------------------------------------------------------------
// Panics: caught on the sweep's threads, passed on elsewhere.

fn install_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if IN_D9.try_with(Cell::get).unwrap_or(false) {
                let (file, line) = info
                    .location()
                    .map_or((String::new(), 0), |l| (l.file().to_string(), l.line()));
                let p = info.payload();
                let msg = p
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "(no message)".into());
                let _ = LAST_PANIC.try_with(|p| *p.borrow_mut() = Some((file, line, msg)));
            } else {
                prev(info);
            }
        }));
    });
}

/// The parser files whose lines name a debug overflow in `KNOWN` (by text,
/// so the list doesn't break when a line moves).
const SOURCES: &[(&str, &str)] = &[
    ("bytes.rs", include_str!("bytes.rs")),
    ("json.rs", include_str!("json.rs")),
    ("lzma.rs", include_str!("lzma.rs")),
    ("fatfs.rs", include_str!("fatfs.rs")),
    ("parttable.rs", include_str!("parttable.rs")),
    ("bootcode.rs", include_str!("bootcode.rs")),
    ("efi.rs", include_str!("efi.rs")),
    ("mdsb.rs", include_str!("mdsb.rs")),
    ("luksheader.rs", include_str!("luksheader.rs")),
    ("load/grubprefix.rs", include_str!("load/grubprefix.rs")),
    ("other/bsdlabel.rs", include_str!("other/bsdlabel.rs")),
    ("probe/mod.rs", include_str!("probe/mod.rs")),
    ("probe/bcachefs.rs", include_str!("probe/bcachefs.rs")),
    ("probe/bfs.rs", include_str!("probe/bfs.rs")),
    ("probe/btrfs.rs", include_str!("probe/btrfs.rs")),
    ("probe/ext.rs", include_str!("probe/ext.rs")),
    ("probe/f2fs.rs", include_str!("probe/f2fs.rs")),
    ("probe/fat.rs", include_str!("probe/fat.rs")),
    ("probe/geli.rs", include_str!("probe/geli.rs")),
    ("probe/hammer2.rs", include_str!("probe/hammer2.rs")),
    ("probe/luks.rs", include_str!("probe/luks.rs")),
    ("probe/lvm.rs", include_str!("probe/lvm.rs")),
    ("probe/md.rs", include_str!("probe/md.rs")),
    ("probe/misc.rs", include_str!("probe/misc.rs")),
    ("probe/nilfs2.rs", include_str!("probe/nilfs2.rs")),
    ("probe/redoxfs.rs", include_str!("probe/redoxfs.rs")),
    ("probe/ufs.rs", include_str!("probe/ufs.rs")),
    ("probe/xfs.rs", include_str!("probe/xfs.rs")),
    ("probe/zfs.rs", include_str!("probe/zfs.rs")),
];

/// A panic's place: "FILE: LINE-TEXT", the file under src/, the line's text
/// trimmed; `FILE:LINE` for a file outside `SOURCES`.
fn place(file: &str, line: u32) -> String {
    let rel = file.rsplit_once("src/").map_or(file, |(_, r)| r);
    SOURCES
        .iter()
        .find(|(f, _)| *f == rel)
        .and_then(|(_, text)| text.lines().nth(line.saturating_sub(1) as usize))
        .map_or_else(
            || format!("{rel}:{line}"),
            |l| format!("{rel}: {}", l.trim()),
        )
}

/// A debug build's overflow check: a release build wraps instead.
fn debug_only(msg: &str) -> bool {
    [
        "attempt to add with overflow",
        "attempt to subtract with overflow",
        "attempt to multiply with overflow",
        "attempt to negate with overflow",
        "attempt to shift left with overflow",
        "attempt to shift right with overflow",
    ]
    .iter()
    .any(|m| msg.starts_with(m))
}

// ---------------------------------------------------------------------------
// The KNOWN debug overflows (class b).

/// (place as `place` gives it, panic message, whether the default sweep
/// reaches it too).  Each is ledger H2-03's: release wraps, a fix changes
/// output, the user decides.
const KNOWN: &[(&str, &str, bool)] = &[
    (
        "probe/bfs.rs: .set(\"size_bytes\", le64(&b, 48) * block)",
        "attempt to multiply with overflow",
        true,
    ),
    (
        "probe/ext.rs: .set(\"size_bytes\", blocks * block_size)",
        "attempt to multiply with overflow",
        true,
    ),
    (
        "probe/f2fs.rs: .set(\"size_bytes\", blocks * block)",
        "attempt to multiply with overflow",
        true,
    ),
    (
        "probe/misc.rs: .set(\"size_bytes\", le64(&b, 8) * u64::from(le32(&b, 24)))",
        "attempt to multiply with overflow",
        true,
    ),
    (
        "probe/xfs.rs: .set(\"size_bytes\", dblocks * block_size)",
        "attempt to multiply with overflow",
        true,
    ),
];

// ---------------------------------------------------------------------------
// Sources.

/// Records what a parser reads and whether it asks the size.
struct Rec<'a> {
    inner: &'a dyn ByteSource,
    reads: RefCell<Vec<(u64, u64)>>,
    sized: Cell<bool>,
}

impl<'a> Rec<'a> {
    fn new(inner: &'a dyn ByteSource) -> Self {
        Self {
            inner,
            reads: RefCell::new(Vec::new()),
            sized: Cell::new(false),
        }
    }
}

impl ByteSource for Rec<'_> {
    fn size(&self) -> u64 {
        self.sized.set(true);
        self.inner.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let b = self.inner.read_at(offset, len);
        if !b.is_empty() {
            self.reads
                .borrow_mut()
                .push((offset, offset + b.len() as u64));
        }
        b
    }
}

/// Sorted, merged ranges.
fn merge(mut v: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    v.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for (s, e) in v {
        match out.last_mut() {
            Some(l) if s <= l.1 => l.1 = l.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

fn touches(ranges: &[(u64, u64)], s: u64, e: u64) -> bool {
    let i = ranges.partition_point(|r| r.1 <= s);
    ranges.get(i).is_some_and(|r| r.0 < e)
}

// ---------------------------------------------------------------------------
// The parsers under test.

/// Per worker: a file for the parsers that take a path (mdsb).
struct Scratch {
    md: PathBuf,
}

type DevUnit = fn(&dyn ByteSource, &Scratch) -> Option<String>;

fn content(c: Option<Content>) -> Option<String> {
    c.map(|c| {
        let extra = c.extra.as_ref().map(Value::compact);
        let j = probe::content_json(std::slice::from_ref(&c));
        format!("{} {extra:?}", j.compact())
    })
}

fn luks(s: &dyn ByteSource) -> Option<String> {
    probe::luks::probe(s).map(|c| {
        let j = c.to_json();
        format!("{} {:?}", j.compact(), crate::luksheader::hdr_and_areas(&j))
    })
}

fn geli_read(s: &dyn ByteSource) -> Option<String> {
    probe::geli::read(s).map(|m| {
        format!(
            "{} {:?} {:?} {}",
            m.details().build().compact(),
            m.flag_names(),
            m.slots(),
            m.auth()
        )
    })
}

/// A disk's table as dump reports it: the table, each partition, the boot
/// code with the gap after the MBR.
fn table(s: &dyn ByteSource, ss: u64) -> Option<String> {
    let t = crate::parttable::read_table(s, ss)?;
    let total = s.size() / ss;
    let mut out = t.header_json(ss, total).compact();
    let ext = t.extents();
    for (n, _, _) in &ext {
        if let Some(o) = t.partition_json(*n, ss) {
            out.push_str(&o.build().compact());
        }
    }
    let first = ext.iter().map(|e| e.1).filter(|&l| l > 0).min();
    let bc = crate::bootcode::identify(&s.read_at(0, 512));
    out.push_str(&bc.to_json(Some(s), ss, first).compact());
    Some(out)
}

/// A FAT volume as stick and load read one: its ids, a walk of its tree,
/// the files' first 64 KiB.
fn fat_walk(s: &dyn ByteSource) -> Option<String> {
    let ids = crate::fatfs::boot_ids(&s.read_at(0, 512));
    let v = crate::fatfs::Volume::open(s).ok()?;
    let mut out = format!("{ids:?} {:?} {:?}", v.serial_text(), v.dir_label());
    let mut stack: Vec<(Option<crate::fatfs::Entry>, u32)> = vec![(None, 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        match v.read_dir(dir.as_ref()) {
            Ok(es) => {
                for e in es {
                    seen += 1;
                    if seen > 256 {
                        break;
                    }
                    let _ = write!(out, " {}:{}", e.name, e.size);
                    if e.dir {
                        if depth < 4 {
                            stack.push((Some(e), depth + 1));
                        }
                    } else {
                        match v.read_file(&e, 1 << 16) {
                            Ok(b) => {
                                let _ = write!(out, "={}", b.len());
                            }
                            Err(x) => out.push_str(&x),
                        }
                    }
                }
            }
            Err(x) => out.push_str(&x),
        }
    }
    let _ = write!(out, " {:?}", v.find("EFI/BOOT/BOOTX64.EFI"));
    Some(out)
}

/// `bko-holt md-lbs`: an md v1 superblock where md's probe looks, copied to
/// a file of its own, its logical block size set.
fn mdsb(s: &dyn ByteSource, sc: &Scratch) -> Option<String> {
    let size = s.size();
    let end = size.checked_sub(8 << 10).map(|o| o & !4095);
    for off in [Some(0), Some(4096), end].into_iter().flatten() {
        let b = s.read_at(off, 4096);
        if crate::bytes::le32(&b, 0) != 0xa92b_4efc {
            continue;
        }
        std::fs::write(&sc.md, &b).unwrap();
        let path = sc.md.to_str().unwrap();
        return Some(format!(
            "{off} {:?}",
            crate::mdsb::set_logical_block_size(path, 0, 4096)
        ));
    }
    None
}

/// How many of `DEV_UNITS` are `probe_all`'s probes (the rest are other readers).
const PROBES: usize = 21;
/// `probe_all`'s unit number in a case.
const PROBE_ALL: usize = 998;

/// Every parser that reads a device, as dump calls it: first `probe_all`'s
/// probes in its order, each alone, so a mutation runs only those that read it.
const DEV_UNITS: &[(&str, DevUnit)] = &[
    ("md", |s, _| content(probe::md::probe(s))),
    ("luks", |s, _| luks(s)),
    ("geli", |s, _| content(probe::geli::probe(s))),
    ("lvm", |s, _| content(probe::lvm::probe(s))),
    ("zfs", |s, _| content(probe::zfs::probe(s))),
    ("xfs", |s, _| content(probe::xfs::probe(s))),
    ("ext", |s, _| content(probe::ext::probe(s))),
    ("btrfs", |s, _| content(probe::btrfs::probe(s))),
    ("bcache", |s, _| content(probe::bcachefs::bcache(s))),
    ("bcachefs", |s, _| content(probe::bcachefs::probe(s))),
    ("f2fs", |s, _| content(probe::f2fs::probe(s))),
    ("nilfs2", |s, _| content(probe::nilfs2::probe(s))),
    ("jfs", |s, _| content(probe::misc::jfs(s))),
    ("ufs", |s, _| content(probe::ufs::probe(s))),
    ("hammer2", |s, _| content(probe::hammer2::probe(s))),
    ("bfs", |s, _| content(probe::bfs::probe(s))),
    ("redoxfs", |s, _| content(probe::redoxfs::probe(s))),
    ("fat", |s, _| content(probe::fat::probe(s))),
    ("iso9660", |s, _| content(probe::misc::iso9660(s))),
    ("swap", |s, _| content(probe::misc::swap(s))),
    ("xfs::external_log", |s, _| {
        content(probe::xfs::external_log(s))
    }),
    ("geli::read", |s, _| geli_read(s)),
    ("parttable@512", |s, _| table(s, 512)),
    ("parttable@4096", |s, _| table(s, 4096)),
    ("bootcode::partition_boot_code", |s, _| {
        crate::bootcode::partition_boot_code(s).map(str::to_string)
    }),
    ("fatfs", |s, _| fat_walk(s)),
    ("mdsb", mdsb),
    ("md::state", |s, _| {
        probe::md::state(s).map(|x| format!("{x:?}"))
    }),
    ("f2fs::checkpoints", |s, _| {
        probe::f2fs::checkpoints(s).map(|x| format!("{x:?}"))
    }),
];

/// What a byte-string sample is, and so which parser reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Dev,
    Lzma(u32, u32, u32, usize),
    Core,
    Efi,
    Nvlist,
    Json,
    LvmText,
    BsdLabel,
    LoadOpt,
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "dev" => Self::Dev,
            "core" => Self::Core,
            "efi" => Self::Efi,
            "nvlist" => Self::Nvlist,
            "json" => Self::Json,
            "lvmtext" => Self::LvmText,
            "bsdlabel" => Self::BsdLabel,
            "loadopt" => Self::LoadOpt,
            _ => {
                let p: Vec<usize> = s
                    .strip_prefix("lzma:")
                    .unwrap_or_else(|| panic!("unknown sample kind {s}"))
                    .split(',')
                    .map(|x| x.parse().unwrap())
                    .collect();
                Self::Lzma(p[0] as u32, p[1] as u32, p[2] as u32, p[3])
            }
        }
    }
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| {
        (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3)
    })
}

fn slice_unit(k: Kind, b: &[u8]) -> Option<String> {
    use crate::load::grubprefix;
    match k {
        Kind::Dev => unreachable!(),
        Kind::Lzma(lc, lp, pb, size) => crate::lzma::decode(b, lc, lp, pb, size)
            .ok()
            .map(|v| format!("{} {:x}", v.len(), fnv(&v))),
        Kind::Core => grubprefix::core_prefix(b).ok().map(|p| {
            format!(
                "{p:?} {:?}",
                p.as_deref().and_then(grubprefix::numbered_partition)
            )
        }),
        Kind::Efi => {
            let p = grubprefix::efi_prefix(b).ok().flatten()?;
            Some(format!("{p:?} {:?}", grubprefix::plan(b, "gpt2")))
        }
        Kind::Nvlist => probe::zfs::unpack(b).ok().map(|v| v.compact()),
        Kind::Json => crate::json::parse(&String::from_utf8_lossy(b))
            .ok()
            .map(|v| v.compact()),
        Kind::LvmText => {
            let v = probe::lvm::parse_config(&String::from_utf8_lossy(b)).ok()?;
            Some(format!(
                "{} {:?}",
                v.compact(),
                probe::lvm::vg_summary(&v).map(|s| s.compact())
            ))
        }
        Kind::BsdLabel => {
            let t = String::from_utf8_lossy(b);
            let m: Vec<_> = t
                .lines()
                .filter_map(crate::other::bsdlabel::parse_mount_line)
                .collect();
            Some(format!("{:?} {m:?}", crate::other::bsdlabel::parse(&t)))
        }
        Kind::LoadOpt => {
            let paths = crate::efi::parse_device_paths(b);
            crate::efi::parse_load_option(b).map(|lo| {
                format!(
                    "{:?} {:?} {:?} {:?} {} {paths:?}",
                    lo.text(),
                    lo.file(),
                    lo.hard_drive(),
                    lo.description,
                    lo.optional_data
                )
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Samples.

struct Sample {
    name: String,
    kind: Kind,
    /// A device's size; a byte string's length.
    size: u64,
    /// (offset, bytes): a device's non-zero pieces; a byte string whole.
    chunks: Vec<(u64, Vec<u8>)>,
}

const MAGIC: &[u8; 8] = b"BKOD9v1\n";

fn write_fixture(path: &Path, size: u64, chunks: &[(u64, Vec<u8>)]) {
    let mut b = MAGIC.to_vec();
    b.extend(size.to_le_bytes());
    b.extend((chunks.len() as u32).to_le_bytes());
    for (off, d) in chunks {
        b.extend(off.to_le_bytes());
        b.extend((d.len() as u32).to_le_bytes());
        b.extend(d);
    }
    std::fs::write(path, b).unwrap();
}

fn read_fixture(path: &Path) -> (u64, Vec<(u64, Vec<u8>)>) {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&b[..8], MAGIC, "{}: not a D9 sample", path.display());
    let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
    let size = u64_at(8);
    let n = u32_at(16);
    let mut at = 20;
    let mut chunks = Vec::new();
    for _ in 0..n {
        let off = u64_at(at);
        let len = u32_at(at + 8);
        chunks.push((off, b[at + 12..at + 12 + len].to_vec()));
        at += 12 + len;
    }
    assert_eq!(at, b.len(), "{}: trailing bytes", path.display());
    (size, chunks)
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// The disklabel(8) text of openbsd8's disk, as other/bsdlabel.rs's test has it.
const DISKLABEL: &str = "# /dev/rsd0c:\ntype: SCSI\ndisk: SCSI disk\nlabel: QEMU HARDDISK\nduid: 1a4a1728e6a303a2\nflags:\nbytes/sector: 512\nsectors/track: 63\ntracks/cylinder: 255\nsectors/cylinder: 16065\ncylinders: 2088\ntotal sectors: 33554432\nboundstart: 64\nboundend: 33554432\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         29360064               64  4.2BSD   2048 16384 12960 # /\n  b:          4194304         29360128    swap                    # none\n  c:         33554432                0  unused                    \n/dev/sd0a on / type ffs (local, wxallowed)\n";

fn samples() -> Vec<Sample> {
    let mut out = Vec::new();
    let dir = fixtures();
    let manifest = std::fs::read_to_string(dir.join("d9/samples.txt")).unwrap();
    for l in manifest.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        assert_eq!(f.len(), 3, "samples.txt: {l}");
        let kind = Kind::parse(f[1]);
        let path = dir.join(f[2]);
        if kind == Kind::Dev {
            let (size, chunks) = read_fixture(&path);
            out.push(Sample {
                name: f[0].into(),
                kind,
                size,
                chunks,
            });
        } else {
            let b = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            out.push(Sample {
                name: f[0].into(),
                kind,
                size: b.len() as u64,
                chunks: vec![(0, b)],
            });
        }
    }
    // The probes' own unit-test images: the formats' fields as each probe
    // reads them, for the ones with no real image here.
    let dev = |name: &str, img: Vec<u8>| {
        let size = img.len() as u64;
        Sample {
            name: format!("unit:{name}"),
            kind: Kind::Dev,
            size,
            chunks: sparse(&img),
        }
    };
    out.push(dev(
        "ext4",
        probe::ext::sample::image(0x4, 0x2c2, 0x46b, "r"),
    ));
    out.push(dev("xfs", probe::xfs::sample::image("x")));
    out.push(dev("xfs-log", probe::xfs::sample::log_record(7)));
    out.push(dev("btrfs", probe::btrfs::sample::image("b", 0x371)));
    out.push(dev("f2fs", probe::f2fs::sample::image("f", 0x1)));
    out.push(dev("bcachefs", probe::bcachefs::sample::image("c", 1)));
    out.push(dev("bcache", probe::bcachefs::sample::bcache(1)));
    out.push(dev("ufs", probe::ufs::sample::image("u")));
    out.push(dev("hammer2", probe::hammer2::sample::image()));
    out.push(dev("bfs", probe::bfs::sample::image("Haiku")));
    out.push(dev("redoxfs", probe::redoxfs::sample::image()));
    out.push(dev("nilfs2", probe::nilfs2::sample::image("n", 0)));
    out.push(dev("fat32", probe::fat::sample::fat32(1 << 16, 1, "EFI")));
    out.push(dev("fat16", probe::fat::sample::fat16(8192, 2, "BOOT")));
    out.push(dev("swap", probe::misc::sample::swap(64, "sw")));
    out.push(dev("jfs", probe::misc::sample::jfs(2, "j")));
    out.push(dev("luks2", probe::luks::sample::luks2("u", "l")));
    out.push(dev("geli", probe::geli::sample::guest(1 << 20)));
    out.push(dev("lvm", probe::lvm::sample::pv(512, 1 << 20)));
    // At the start, so the cuts end inside the superblock too.
    out.push(dev(
        "md1.1",
        probe::md::sample::v1(1 << 20, 0, "h:0", 1, 0, 0),
    ));
    out.push(dev(
        "md1.2",
        probe::md::sample::v1(1 << 20, 4096, "h:0", 1, 0, 0),
    ));
    let text = |name: &str, kind: Kind, b: &[u8]| Sample {
        name: format!("unit:{name}"),
        kind,
        size: b.len() as u64,
        chunks: vec![(0, b.to_vec())],
    };
    out.push(text(
        "lvm-metadata",
        Kind::LvmText,
        probe::lvm::sample::METADATA.as_bytes(),
    ));
    out.push(text(
        "lvm-thin",
        Kind::LvmText,
        probe::lvm::sample::THIN.as_bytes(),
    ));
    out.push(text("disklabel", Kind::BsdLabel, DISKLABEL.as_bytes()));
    for (n, h) in [
        ("boot0000-windows", crate::efi::real::BOOT0000_WINDOWS),
        ("boot0001-shim", crate::efi::real::BOOT0001_SHIM),
        ("boot0003-bbs", crate::efi::real::BOOT0003_BBS),
    ] {
        out.push(text(n, Kind::LoadOpt, &crate::efi::real::unhex(h)[4..]));
    }
    out
}

/// IMG's non-zero 512-byte pieces, adjacent ones joined.
fn sparse(img: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let mut out: Vec<(u64, Vec<u8>)> = Vec::new();
    for (i, c) in img.chunks(512).enumerate() {
        if c.iter().all(|&x| x == 0) {
            continue;
        }
        let off = i as u64 * 512;
        match out.last_mut() {
            Some((o, d)) if *o + d.len() as u64 == off => d.extend_from_slice(c),
            _ => out.push((off, c.to_vec())),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The sweep.

/// The size the third source claims: the sample's file read as a 2 TiB
/// disk, whose bytes past the file read as nothing (as after read errors).
/// An offset from disk data near this size, or past it, is where an
/// unchecked sum made ledger row H2-01's allocation the size of the disk;
/// here that is over `ALLOC_CAP`.
const BIG: u64 = 2 << 40;

/// Over this a call is a failure (in each of `SLOW_TRIES` runs of it); at
/// `HANG_ABORT` the watchdog stops the run.
const SLOW: Duration = Duration::from_secs(1);
const SLOW_TRIES: usize = 3;
const HANG_ABORT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
struct Mode {
    full: bool,
}

impl Mode {
    /// Truncation: every length up to this.
    fn all_lengths(self) -> u64 {
        if self.full { 64 << 10 } else { 2048 }
    }
    /// ... then every length this near a range's end ...
    fn near(self) -> u64 {
        if self.full { 64 } else { 2 }
    }
    /// ... and every this many.
    fn length_step(self) -> u64 {
        if self.full { 512 } else { 64 << 10 }
    }
    /// Flips in the ranges a recognising parser read: every byte of the
    /// first this many, every `flip_step`th past it.
    fn flip_all(self) -> u64 {
        if self.full { 64 << 10 } else { 1024 }
    }
    fn flip_step(self) -> u64 {
        if self.full { 512 } else { 8 << 10 }
    }
    /// Flips in the ranges the other parsers read: every byte of the first
    /// this many, every `other_flip_step`th of them.
    fn other_flip(self) -> u64 {
        if self.full { 4096 } else { 512 }
    }
    fn other_flip_step(self) -> u64 {
        if self.full { 1 } else { 13 }
    }
    /// Overwrites: every this-many-th aligned word of a range's first 4 KiB.
    fn word_step(self) -> u64 {
        if self.full { 1 } else { 7 }
    }
    /// The default sweep's most flips, words and cuts of a sample, SCALE of
    /// them (0.1 to 1): a partition table's reader reads a MiB (the gap
    /// after the MBR) on each call, an LZMA decoder a core.img's 57 KiB,
    /// slow in a debug build.
    fn cap(self, what: &str, scale: f64) -> usize {
        let base: f64 = match what {
            "flips" => 1500.0,
            "words" => 400.0,
            _ => 1500.0,
        };
        if self.full {
            usize::MAX
        } else {
            (base * scale.clamp(0.1, 1.0)) as usize
        }
    }
}

/// At most MAX of V, evenly spread (each k-th), keeping those under KEEP.
fn thin(v: impl IntoIterator<Item = u64>, max: usize, keep: u64) -> Vec<u64> {
    let v: Vec<u64> = v.into_iter().collect();
    let (low, rest): (Vec<u64>, Vec<u64>) = v.into_iter().partition(|&x| x < keep);
    let room = max.saturating_sub(low.len()).max(1);
    let k = rest.len().div_ceil(room).max(1);
    let mut out = low;
    out.extend(rest.into_iter().step_by(k));
    out
}

#[derive(Clone, Copy, Debug)]
enum Mutation {
    Flip(u64),
    Word(u64, u8, u8),
    Cut(u64),
}

impl Mutation {
    fn code(self) -> [u64; 2] {
        match self {
            Self::Flip(o) => [1, o],
            Self::Word(o, w, v) => [2 + u64::from(w == 8) * 2 + u64::from(v == 0xff), o],
            Self::Cut(l) => [6, l],
        }
    }
}

impl std::fmt::Display for Mutation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flip(o) => write!(f, "bit {} of byte {o} flipped", o % 8),
            Self::Word(o, w, v) => write!(f, "u{} at {o} set to 0x{v:02x}s", u32::from(*w) * 8),
            Self::Cut(l) => write!(f, "cut at {l} bytes"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// (a): panics in release too.
    Panic,
    /// (b): a debug build's overflow check.
    Overflow,
    Slow,
    /// `MemSource` and `FileSource` disagree.
    Differs,
}

#[derive(Default)]
struct Tally {
    /// (class, what) -> (how many, the first case).
    fails: BTreeMap<(Class, String), (u64, String)>,
    calls: u64,
    mutations: u64,
    lines: Vec<String>,
}

impl Tally {
    fn fail(&mut self, class: Class, what: String, case: impl FnOnce() -> String) {
        self.fails
            .entry((class, what))
            .and_modify(|e| e.0 += 1)
            .or_insert_with(|| (1, case()));
    }
    fn absorb(&mut self, o: Self) {
        for (k, (n, c)) in o.fails {
            self.fails
                .entry(k)
                .and_modify(|e| e.0 += n)
                .or_insert((n, c));
        }
        self.calls += o.calls;
        self.mutations += o.mutations;
        self.lines.extend(o.lines);
    }
}

/// What each worker is doing, for the watchdog: start (ns since `t0`, 0
/// idle) and the case.
struct Slot {
    since: AtomicU64,
    case: [AtomicU64; 4],
}

struct Worker<'a> {
    slot: &'a Slot,
    t0: Instant,
    tally: Tally,
    sample: usize,
}

impl Worker<'_> {
    /// One parser call, guarded.  Its result, or None after a failure.
    fn call(
        &mut self,
        unit: usize,
        m: Option<Mutation>,
        f: impl Fn() -> Option<String>,
        case: impl Fn() -> String,
    ) -> Option<Option<String>> {
        let code = m.map_or([0, 0], Mutation::code);
        let c = [self.sample as u64, code[0], code[1], unit as u64];
        CASE.set(c);
        for (a, v) in self.slot.case.iter().zip(c) {
            a.store(v, Ordering::Relaxed);
        }
        let timed = |f: &dyn Fn() -> Option<String>| {
            let start = Instant::now();
            self.slot.since.store(
                (start - self.t0).as_nanos().max(1) as u64,
                Ordering::Release,
            );
            ARMED.set(true);
            let r = catch_unwind(AssertUnwindSafe(f));
            ARMED.set(false);
            let took = start.elapsed();
            self.slot.since.store(0, Ordering::Release);
            (r, took)
        };
        let (r, mut took) = timed(&f);
        // The first run's panic, not a re-run's.
        let first_panic = LAST_PANIC.take();
        // A slow call is timed again (`SLOW_TRIES` in all), its quickest
        // run kept: a parser that is slow on these bytes is slow every
        // time, while a loaded guest's descheduled thread or a step of its
        // clock (holt-e2's illumos guests: a trivial cut sample's call at
        // exactly 1000 ms, a different one each run) is not.
        for _ in 1..SLOW_TRIES {
            if took <= SLOW {
                break;
            }
            took = took.min(timed(&f).1);
        }
        LAST_PANIC.set(first_panic);
        self.tally.calls += 1;
        if took > SLOW {
            self.tally
                .fail(Class::Slow, case(), || format!("{} ms", took.as_millis()));
        }
        if let Ok(v) = r {
            Some(v)
        } else {
            let (file, line, msg) = LAST_PANIC
                .take()
                .unwrap_or_else(|| (String::new(), 0, "(not recorded)".into()));
            let class = if debug_only(&msg) {
                Class::Overflow
            } else {
                Class::Panic
            };
            self.tally
                .fail(class, format!("{} [{msg}]", place(&file, line)), case);
            None
        }
    }
}

/// Sets its flag when it goes, a panic too: what waits for the flag ends.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Ctx<'a> {
    mode: Mode,
    samples: &'a [Sample],
    scratch: PathBuf,
}

/// A device sample: observed, then flipped, overwritten and cut.
fn sweep_dev(w: &mut Worker<'_>, ctx: &Ctx<'_>, si: usize) {
    let s = &ctx.samples[si];
    let mode = ctx.mode;
    let t = Instant::now();
    let sc = Scratch {
        md: ctx.scratch.join(format!("md-{si}")),
    };
    let size = usize::try_from(s.size).unwrap();
    assert!(s.size <= 1 << 30, "{}: over 1 GiB", s.name);
    let mut mem = MemSource(vec![0u8; size]);
    let path = ctx.scratch.join(format!("dev-{si}"));
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(s.size).unwrap();
    for (off, d) in &s.chunks {
        let o = *off as usize;
        mem.0[o..o + d.len()].copy_from_slice(d);
        file.write_all_at(d, *off).unwrap();
    }
    // What each parser reads of the sample, and whether it recognises it.
    let mut info = Vec::new();
    let fsrc = FileSource::open(&path).unwrap();
    for (ui, (uname, u)) in DEV_UNITS.iter().enumerate() {
        let rec = Rec::new(&mem);
        let a = w.call(
            ui,
            None,
            || u(&rec, &sc),
            || format!("{} original {uname} mem", s.name),
        );
        let b = w.call(
            ui,
            None,
            || u(&fsrc, &sc),
            || format!("{} original {uname} file", s.name),
        );
        let big = FileSource::open_sized(&path, BIG).unwrap();
        w.call(
            ui,
            None,
            || u(&big, &sc),
            || format!("{} original {uname} big", s.name),
        );
        if a.is_some() && b.is_some() && a != b {
            w.tally
                .fail(Class::Differs, format!("{uname} on the original"), || {
                    format!("{}: {a:?} / {b:?}", s.name)
                });
        }
        let reads = merge(rec.reads.take());
        info.push((reads, rec.sized.get(), a.flatten().is_some()));
    }
    // probe_all, dump's entry point, finds what the probes did one by one.
    for (src, how) in [(&mem as &dyn ByteSource, "mem"), (&fsrc, "file")] {
        let all = w.call(
            PROBE_ALL,
            None,
            || {
                Some(
                    probe::probe_all(src)
                        .iter()
                        .map(|c| c.kind.clone())
                        .collect::<Vec<_>>()
                        .join(","),
                )
            },
            || format!("{} original probe_all {how}", s.name),
        );
        let one: Vec<String> = DEV_UNITS[..PROBES]
            .iter()
            .zip(&info)
            .filter(|(_, i)| i.2)
            .map(|(u, _)| u.0.to_string())
            .collect();
        if let Some(Some(all)) = all {
            let n = if all.is_empty() {
                0
            } else {
                all.split(',').count()
            };
            if n != one.len() {
                w.tally.fail(
                    Class::Differs,
                    format!("probe_all on the original ({how})"),
                    || format!("{}: probe_all {all:?}, one by one {one:?}", s.name),
                );
            }
        }
    }
    drop(fsrc);
    let known: Vec<&str> = DEV_UNITS
        .iter()
        .zip(&info)
        .filter(|(_, i)| i.2)
        .map(|(u, _)| u.0)
        .collect();

    let run = |w: &mut Worker<'_>, mem: &MemSource, units: &[usize], m: Mutation| {
        w.tally.mutations += 1;
        let fsrc = FileSource::open(&path).unwrap();
        let big = FileSource::open_sized(&path, BIG).unwrap();
        for &ui in units {
            let (uname, u) = DEV_UNITS[ui];
            let a = w.call(
                ui,
                Some(m),
                || u(mem, &sc),
                || format!("{}: {m}: {uname} mem", s.name),
            );
            let b = w.call(
                ui,
                Some(m),
                || u(&fsrc, &sc),
                || format!("{}: {m}: {uname} file", s.name),
            );
            w.call(
                ui,
                Some(m),
                || u(&big, &sc),
                || format!("{}: {m}: {uname} big", s.name),
            );
            if let (Some(a), Some(b)) = (&a, &b) {
                if a != b {
                    w.tally.fail(Class::Differs, uname.to_string(), || {
                        format!("{}: {m}: {a:?} / {b:?}", s.name)
                    });
                }
            }
        }
    };
    let readers = |s0: u64, e0: u64| -> Vec<usize> {
        (0..DEV_UNITS.len())
            .filter(|&ui| touches(&info[ui].0, s0, e0))
            .collect()
    };

    // Flips.
    let mut flips = BTreeSet::new();
    for (reads, _, recognised) in &info {
        for &(rs, re) in reads {
            if *recognised {
                let mut o = rs;
                while o < re {
                    flips.insert(o);
                    o += if o - rs < mode.flip_all() {
                        1
                    } else {
                        mode.flip_step()
                    };
                }
            } else {
                let mut o = rs;
                while o < re.min(rs + mode.other_flip()) {
                    flips.insert(o);
                    o += mode.other_flip_step();
                }
            }
        }
    }
    // What a call reads, the recognising parsers' together: the default
    // sweep's caps shrink with it.
    let heavy: u64 = info
        .iter()
        .filter(|i| i.2)
        .flat_map(|i| i.0.iter().map(|r| r.1 - r.0))
        .sum();
    let scale = (256u64 << 10) as f64 / heavy.max(1) as f64;
    let flips = thin(flips, mode.cap("flips", scale), 0);
    let nflips = flips.len();
    for &o in &flips {
        let units = readers(o, o + 1);
        let bit = 1u8 << (o % 8);
        let i = o as usize;
        mem.0[i] ^= bit;
        file.write_all_at(&[mem.0[i]], o).unwrap();
        run(w, &mem, &units, Mutation::Flip(o));
        mem.0[i] ^= bit;
        file.write_all_at(&[mem.0[i]], o).unwrap();
    }

    // Words of 0x00 and 0xFF.
    let all: Vec<(u64, u64)> = merge(info.iter().flat_map(|i| i.0.iter().copied()).collect());
    let mut words = Vec::new();
    for &(rs, re) in &all {
        let stop = re.min(rs + 4096);
        for width in [4u64, 8] {
            let mut o = rs.div_ceil(width) * width;
            let mut k = 0u64;
            while o + width <= stop {
                k += 1;
                if k % mode.word_step() == 0 {
                    words.push(o * 16 + width);
                }
                o += width;
            }
        }
    }
    let words = thin(words, mode.cap("words", scale), 0);
    let mut nwords = 0;
    for &ow in &words {
        let (o, width) = (ow / 16, ow % 16);
        let i = o as usize;
        let n = width as usize;
        let saved = mem.0[i..i + n].to_vec();
        for v in [0u8, 0xff] {
            if saved.iter().all(|&x| x == v) {
                continue;
            }
            nwords += 1;
            mem.0[i..i + n].fill(v);
            file.write_all_at(&mem.0[i..i + n], o).unwrap();
            run(
                w,
                &mem,
                &readers(o, o + width),
                Mutation::Word(o, width as u8, v),
            );
        }
        mem.0[i..i + n].copy_from_slice(&saved);
        file.write_all_at(&saved, o).unwrap();
    }

    // Cuts, longest first: each one only shortens the last.
    let end = all.last().map_or(0, |r| r.1);
    let mut cuts = BTreeSet::new();
    for l in 0..=end.min(mode.all_lengths()) {
        cuts.insert(l);
    }
    for &(rs, re) in &all {
        for b in [rs, re] {
            for l in b.saturating_sub(mode.near())..=b.saturating_add(mode.near()) {
                if l <= end {
                    cuts.insert(l);
                }
            }
        }
    }
    let mut l = 0;
    while l <= end {
        cuts.insert(l);
        l += mode.length_step();
    }
    cuts.remove(&s.size);
    let cuts = thin(cuts, mode.cap("cuts", scale), 600);
    let ncuts = cuts.len();
    for &l in cuts.iter().rev() {
        mem.0.truncate(l as usize);
        file.set_len(l).unwrap();
        let units: Vec<usize> = (0..DEV_UNITS.len())
            .filter(|&ui| info[ui].1 || info[ui].0.last().is_some_and(|r| r.1 > l))
            .collect();
        run(w, &mem, &units, Mutation::Cut(l));
    }
    drop(file);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&sc.md);
    w.tally.lines.push(format!(
        "{:<28} dev   size {:>11} read {:>8} kept {:>6}  flips {nflips:>7} words {nwords:>6} cuts {ncuts:>6}  {:>6.1}s  recognised by {}",
        s.name,
        s.size,
        all.iter().map(|r| r.1 - r.0).sum::<u64>(),
        s.chunks.iter().map(|c| c.1.len()).sum::<usize>(),
        t.elapsed().as_secs_f64(),
        known.join(",")
    ));
}

/// The unit number a byte string's parser has in a case.
const SLICE_UNIT: usize = 999;

/// A byte string: flipped, overwritten and cut, read by its parser.
fn sweep_slice(w: &mut Worker<'_>, ctx: &Ctx<'_>, si: usize) {
    let s = &ctx.samples[si];
    let mode = ctx.mode;
    let t = Instant::now();
    let mut b = s.chunks[0].1.clone();
    let len = b.len() as u64;
    let k = s.kind;
    let orig = w
        .call(
            SLICE_UNIT,
            None,
            || slice_unit(k, &b),
            || format!("{} original", s.name),
        )
        .flatten();
    let one = |w: &mut Worker<'_>, b: &[u8], m: Mutation| {
        w.tally.mutations += 1;
        w.call(
            SLICE_UNIT,
            Some(m),
            || slice_unit(k, b),
            || format!("{}: {m}", s.name),
        );
    };
    let scale = (8u64 << 10) as f64 / len.max(1) as f64;
    let mut flips = Vec::new();
    let mut o = 0;
    while o < len {
        flips.push(o);
        o += if mode.full || o < mode.flip_all() {
            1
        } else {
            127
        };
    }
    let flips = thin(flips, mode.cap("flips", scale), 0);
    let nflips = flips.len();
    for &o in &flips {
        let i = o as usize;
        let bit = 1u8 << (o % 8);
        b[i] ^= bit;
        one(w, &b, Mutation::Flip(o));
        b[i] ^= bit;
    }
    let mut words = Vec::new();
    for width in [4u64, 8] {
        let mut k = 0u64;
        let mut i = 0;
        while i + width <= len.min(4096) {
            k += 1;
            if k % mode.word_step() == 0 {
                words.push(i * 16 + width);
            }
            i += width;
        }
    }
    let words = thin(words, mode.cap("words", scale), 0);
    let mut nwords = 0;
    for &iw in &words {
        let (i, n) = ((iw / 16) as usize, (iw % 16) as usize);
        let saved = b[i..i + n].to_vec();
        for v in [0u8, 0xff] {
            if saved.iter().all(|&x| x == v) {
                continue;
            }
            nwords += 1;
            b[i..i + n].fill(v);
            one(w, &b, Mutation::Word(i as u64, n as u8, v));
        }
        b[i..i + n].copy_from_slice(&saved);
    }
    let mut cuts = BTreeSet::new();
    for l in 0..=len.min(mode.all_lengths()) {
        cuts.insert(l);
    }
    for l in len.saturating_sub(mode.near())..len {
        cuts.insert(l);
    }
    let mut l = 0;
    while l < len {
        cuts.insert(l);
        l += if mode.full { 1 } else { 61 };
    }
    cuts.remove(&len);
    let cuts = thin(cuts, mode.cap("cuts", scale), 600);
    let ncuts = cuts.len();
    for &l in &cuts {
        one(w, &b[..l as usize], Mutation::Cut(l));
    }
    w.tally.lines.push(format!(
        "{:<28} {:<5} size {len:>11}                        flips {nflips:>7} words {nwords:>6} cuts {ncuts:>6}  {:>6.1}s  {}",
        s.name,
        format!("{k:?}").split('(').next().unwrap_or("").to_lowercase(),
        t.elapsed().as_secs_f64(),
        if orig.is_some() { "read" } else { "NOT READ" }
    ));
}

fn sweep(mode: Mode) -> Tally {
    // Removed when the sweep fails, too: what is in it may fill the disk.
    let scratch = crate::testutil::TempDir::new("d9");
    sweep_in(mode, scratch.path().to_path_buf())
}

/// The sweep, its temp files in the directory SCRATCH.
fn sweep_in(mode: Mode, scratch: PathBuf) -> Tally {
    install_hook();
    let samples = samples();
    let ctx = Ctx {
        mode,
        samples: &samples,
        scratch,
    };
    // The costliest first: the big devices.
    let mut order: Vec<usize> = (0..samples.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((samples[i].kind == Kind::Dev, samples[i].size)));
    let threads = std::env::var("BKO_D9_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, std::num::NonZero::get))
        .clamp(1, 32);
    let slots: Vec<Slot> = (0..threads)
        .map(|_| Slot {
            since: AtomicU64::new(0),
            case: Default::default(),
        })
        .collect();
    let next = AtomicUsize::new(0);
    let done = AtomicBool::new(false);
    let t0 = Instant::now();
    let total = Mutex::new(Tally::default());
    let names: Vec<String> = samples.iter().map(|s| s.name.clone()).collect();
    std::thread::scope(|sc| {
        // The scope waits for the watchdog, however this closure ends.
        let _done = SetOnDrop(&done);
        // The watchdog: a call past HANG_ABORT is a hang; say what and stop.
        sc.spawn(|| {
            while !done.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(500));
                let now = t0.elapsed().as_nanos() as u64;
                for s in &slots {
                    let since = s.since.load(Ordering::Acquire);
                    if since != 0 && now.saturating_sub(since) > HANG_ABORT.as_nanos() as u64 {
                        let c: Vec<u64> = s.case.iter().map(|a| a.load(Ordering::Relaxed)).collect();
                        eprintln!(
                            "D9: a call has run for over {HANG_ABORT:?}: sample {} mutation kind {} at {} unit #{} ({})",
                            names.get(c[0] as usize).map_or("?", String::as_str),
                            c[1],
                            c[2],
                            c[3],
                            DEV_UNITS.get(c[3] as usize).map_or("?", |u| u.0)
                        );
                        std::process::abort();
                    }
                }
            }
        });
        let workers: Vec<_> = slots
            .iter()
            .map(|slot| {
                let (ctx, order, next, total) = (&ctx, &order, &next, &total);
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(sc, move || {
                        IN_D9.set(true);
                        let mut w = Worker {
                            slot,
                            t0,
                            tally: Tally::default(),
                            sample: 0,
                        };
                        let swept = catch_unwind(AssertUnwindSafe(|| {
                            loop {
                                let n = next.fetch_add(1, Ordering::Relaxed);
                                let Some(&si) = order.get(n) else { break };
                                w.sample = si;
                                if ctx.samples[si].kind == Kind::Dev {
                                    sweep_dev(&mut w, ctx, si);
                                } else {
                                    sweep_slice(&mut w, ctx, si);
                                }
                            }
                        }));
                        // A panic of the sweep's own (a temp file that can't
                        // be written): the hook kept it, so it is said here.
                        IN_D9.set(false);
                        if swept.is_err() {
                            let (file, line, msg) = LAST_PANIC
                                .take()
                                .unwrap_or_else(|| (String::new(), 0, "(not recorded)".into()));
                            panic!(
                                "D9: the sweep of sample {} failed at {file}:{line}: {msg}",
                                ctx.samples[w.sample].name
                            );
                        }
                        total.lock().unwrap().absorb(w.tally);
                    })
                    .unwrap()
            })
            .collect();
        // All of them first: the watchdog is there for those still running.
        let ended: Vec<_> = workers.into_iter().map(|h| h.join()).collect();
        for e in ended.into_iter().filter_map(Result::err) {
            resume_unwind(e);
        }
    });
    let mut t = total.into_inner().unwrap();
    t.lines.sort();
    t.lines.push(format!(
        "{} samples, {} mutations, {} parser calls, {:.1}s on {threads} threads ({} sweep, {} build)",
        samples.len(),
        t.mutations,
        t.calls,
        t0.elapsed().as_secs_f64(),
        if mode.full { "full" } else { "default" },
        if cfg!(debug_assertions) { "debug" } else { "release" }
    ));
    t
}

fn report(t: &Tally) -> String {
    let mut out = t.lines.join("\n");
    out.push('\n');
    for ((class, what), (n, case)) in &t.fails {
        let _ = writeln!(out, "{class:?} x{n}: {what}\n    first: {case}");
    }
    out
}

#[test]
fn parsers_survive_damaged_samples() {
    let mode = Mode {
        full: std::env::var("BKO_D9_FULL").is_ok_and(|v| v == "1"),
    };
    let t = sweep(mode);
    let text = report(&t);
    println!("{text}");
    if let Ok(p) = std::env::var("BKO_D9_LOG") {
        std::fs::write(p, &text).unwrap();
    }
    let bad: Vec<String> = t
        .fails
        .iter()
        .filter(|((c, _), _)| *c != Class::Overflow)
        .map(|((c, w), (n, case))| format!("{c:?} x{n}: {w}\n    first: {case}"))
        .collect();
    // (b): exactly the known ones, in a debug build; none in release.
    let found: BTreeSet<String> = t
        .fails
        .keys()
        .filter(|(c, _)| *c == Class::Overflow)
        .map(|(_, w)| w.clone())
        .collect();
    let want: BTreeSet<String> = KNOWN
        .iter()
        .filter(|k| cfg!(debug_assertions) && (mode.full || k.2))
        .map(|k| format!("{} [{}]", k.0, k.1))
        .collect();
    let new: Vec<&String> = found.difference(&want).collect();
    let gone: Vec<&String> = want.difference(&found).collect();
    assert!(
        bad.is_empty() && new.is_empty() && gone.is_empty(),
        "D9 failures:\n{}\nnew debug overflows (H2-03's kind: add to KNOWN): {new:#?}\nKNOWN ones not seen: {gone:#?}",
        bad.join("\n")
    );
}

/// A temp file that can't be written ends the sweep and says why: it doesn't
/// hang, and the cause isn't lost.
#[test]
fn a_failed_write_ends_the_sweep() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let none = std::env::temp_dir().join(format!("bko-d9-none-{}", std::process::id()));
        let r = catch_unwind(|| sweep_in(Mode { full: false }, none));
        tx.send(r.map(drop)).unwrap();
    });
    let ended = rx.recv_timeout(Duration::from_secs(60));
    let why = ended.expect("the sweep hangs").expect_err("it passed");
    let why = why.downcast_ref::<String>().expect("no message");
    assert!(
        why.contains("d9.rs:") && why.contains("No such file or directory"),
        "{why}"
    );
}

// ---------------------------------------------------------------------------
// Recording samples (testvm/audit/rust/d9-samples.sh runs this on a host).

/// `BKO_D9_RECORD=SPEC BKO_D9_OUT=DIR cargo test --lib d9::record --
/// --ignored`: SPEC's lines are "NAME IMAGE", a raw image each; writes
/// DIR/NAME.d9, the bytes the device parsers read of it (those of the
/// parsers that recognise it; what the others read only when they need it
/// to come to the same answer), checked to give every parser the same
/// answer as the image did.
#[test]
#[ignore = "run by testvm/audit/rust/d9-samples.sh"]
fn record() {
    let spec = std::env::var("BKO_D9_RECORD").expect("BKO_D9_RECORD");
    let out = PathBuf::from(std::env::var("BKO_D9_OUT").expect("BKO_D9_OUT"));
    let scratch = std::env::temp_dir().join(format!("bko-d9-rec-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let sc = Scratch {
        md: scratch.join("md"),
    };
    let mut failed = Vec::new();
    for l in std::fs::read_to_string(spec).unwrap().lines() {
        let Some((name, img)) = l.trim().split_once(' ') else {
            continue;
        };
        let src = FileSource::open(Path::new(img.trim())).unwrap();
        let mut obs = Vec::new();
        for (_, u) in DEV_UNITS {
            let rec = Rec::new(&src);
            let r = u(&rec, &sc);
            obs.push((merge(rec.reads.take()), r));
        }
        let mut keep: Vec<bool> = obs.iter().map(|o| o.1.is_some()).collect();
        let (chunks, ok) = loop {
            let ranges = merge(
                obs.iter()
                    .zip(&keep)
                    .filter(|(_, k)| **k)
                    .flat_map(|(o, _)| o.0.iter().copied())
                    .collect(),
            );
            let mut chunks = Vec::new();
            for (s, e) in ranges {
                let b = src.read_at(s, (e - s) as usize);
                let base = s - s % 512;
                let mut padded = vec![0u8; (s - base) as usize];
                padded.extend(&b);
                for (o, d) in sparse(&padded) {
                    chunks.push((base + o, d));
                }
            }
            chunks.sort();
            // Re-join pieces split at a range's edge.
            let mut joined: Vec<(u64, Vec<u8>)> = Vec::new();
            for (o, d) in chunks {
                match joined.last_mut() {
                    Some((lo, ld)) if *lo + ld.len() as u64 >= o => {
                        let at = (o - *lo) as usize;
                        if ld.len() < at + d.len() {
                            ld.resize(at + d.len(), 0);
                        }
                        ld[at..at + d.len()].copy_from_slice(&d);
                    }
                    _ => joined.push((o, d)),
                }
            }
            let mut mem = vec![0u8; usize::try_from(src.size()).unwrap()];
            for (o, d) in &joined {
                mem[*o as usize..*o as usize + d.len()].copy_from_slice(d);
            }
            let mem = MemSource(mem);
            let mut grew = false;
            for (i, (_, u)) in DEV_UNITS.iter().enumerate() {
                if u(&mem, &sc) != obs[i].1 && !keep[i] {
                    keep[i] = true;
                    grew = true;
                }
            }
            if !grew {
                let same = DEV_UNITS
                    .iter()
                    .enumerate()
                    .all(|(i, (_, u))| u(&mem, &sc) == obs[i].1);
                break (joined, same);
            }
        };
        let kept: usize = chunks.iter().map(|c| c.1.len()).sum();
        let who: Vec<&str> = DEV_UNITS
            .iter()
            .zip(&obs)
            .filter(|(_, o)| o.1.is_some())
            .map(|(u, _)| u.0)
            .collect();
        println!(
            "{name}: size {} kept {kept} bytes in {} pieces; recognised by {}{}",
            src.size(),
            chunks.len(),
            who.join(","),
            if ok { "" } else { "; NOT THE SAME ANSWERS" }
        );
        if !ok || kept > 64 << 10 || who.is_empty() {
            failed.push(name.to_string());
        }
        write_fixture(&out.join(format!("{name}.d9")), src.size(), &chunks);
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(failed.is_empty(), "samples to look at: {failed:?}");
}

/// The fixtures stay within their budget: 64 KiB a sample, 2 MiB in all
/// (the bytes not zero: a device's pieces, a byte string's; grub-gpt2.efi's
/// sections other than mods are zeroed, as `efi_prefix` never reads them).
#[test]
fn samples_are_small() {
    let mut total = 0;
    for s in samples() {
        if s.name.starts_with("unit:") {
            continue;
        }
        let n: usize = s
            .chunks
            .iter()
            .map(|c| c.1.iter().filter(|&&x| x != 0).count())
            .sum();
        assert!(n <= 64 << 10, "{}: {n} bytes", s.name);
        total += n;
    }
    assert!(total <= 2 << 20, "{total} bytes");
}
