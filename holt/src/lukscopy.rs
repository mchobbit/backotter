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

use crate::bytes::{ByteSource, FileSource, be16, be32};
use crate::json::Value;
use crate::luksheader::{copy_content, header_copy};
use crate::sys::Sys;
use std::fs::File;

/// The most a LUKS2 header has: two metadata copies of 4 MiB and a keyslots
/// area of 128 MiB (cryptsetup's own limits).
const AREA_MAX: u64 = 136 << 20;

/// The two copies of a LUKS2 header's metadata, the better state first.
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
    /// How far the header goes by the larger of the whole copies (cryptsetup
    /// may take either).
    far: Option<u64>,
    /// The LUKS UUID a whole LUKS2 copy has.
    uuid: Option<String>,
}

/// The two copies in B, the first 8 MiB of the container, or all of it.
fn seen(b: &[u8]) -> Seen {
    if version(b) == Some(1) {
        return Seen { copies: Copies::Whole, far: Some(luks1_area(b)), uuid: None };
    }
    let whole = |at: usize| {
        let c = header_copy(b, at)?;
        Some((c.len(), copy_content(c)?))
    };
    // A whole first copy says where the second is.
    let first = whole(0);
    let second = match &first {
        Some((len, _)) => whole(*len),
        None => (14..=22).find_map(|n| whole(1_usize << n)),
    };
    let seq = |c: &Value| c.get("sequence_id").and_then(Value::as_u64);
    let far = [&first, &second]
        .into_iter()
        .flatten()
        .filter_map(|(_, c)| crate::luksheader::hdr_and_areas(c))
        .max();
    let uuid = first.as_ref().or(second.as_ref()).and_then(|(_, c)| c.get_str("uuid")).map(str::to_string);
    let copies = match (first, second) {
        (Some((_, x)), Some((_, y))) => {
            match seq(&x).cmp(&seq(&y)) {
                std::cmp::Ordering::Equal => Copies::Whole,
                std::cmp::Ordering::Less => Copies::Bad("first", "older than the second"),
                std::cmp::Ordering::Greater => Copies::Bad("second", "older than the first"),
            }
        }
        (Some(_), None) => Copies::Bad("second", "damaged"),
        (None, Some(_)) => Copies::Bad("first", "damaged"),
        (None, None) => Copies::Unknown,
    };
    Seen { copies, far, uuid }
}

/// The LUKS version B, a container's start, says at its first copy.
fn version(b: &[u8]) -> Option<u16> {
    (b.get(..6)? == b"LUKS\xba\xbe").then(|| be16(b, 6))
}

/// The start of the container SRC that has both metadata copies in it, or
/// for LUKS1 its header, and whether all of it could be read.  A block that
/// can't be is 0xff bytes, which no block of a whole copy is (zeros, the end
/// of its JSON area may be): a bad sector damages the copy it is in, and
/// doesn't hide the other.  After `BAD_BLOCKS` of them no more is read (a dying disk takes
/// seconds for each).
fn start(src: &dyn ByteSource) -> (Vec<u8>, bool) {
    const BAD_BLOCKS: usize = 16;
    let b = src.read_at(0, 4096);
    if version(&b) == Some(1) {
        return (b, true);
    }
    let end = usize::try_from(src.size()).unwrap_or(usize::MAX).min(8 << 20);
    let mut b = src.read_at(0, end);
    let mut bad = 0_usize;
    while b.len() < end && bad < BAD_BLOCKS {
        // (A read ends where a block can't be read, or in the middle of one.)
        b.truncate(b.len().saturating_sub(b.len().checked_rem(4096).unwrap_or(0)));
        let at = b.len();
        let block = end.saturating_sub(at).min(4096);
        let mut got = src.read_at(at as u64, block);
        if got.len() < block {
            bad = bad.saturating_add(1);
            got = vec![0xff; block];
        }
        b.append(&mut got);
        let at = b.len();
        b.append(&mut src.read_at(at as u64, end.saturating_sub(at)));
    }
    let all = bad == 0 && b.len() == end;
    (b, all)
}

/// How far the LUKS1 header B goes: the end of the last of its eight
/// keyslots' key material, each at its offset (in sectors), the volume key's
/// bytes times its stripes.
fn luks1_area(b: &[u8]) -> u64 {
    let key = u64::from(be32(b, 108));
    (0..8_usize)
        .map(|i| {
            let at = i.saturating_mul(48).saturating_add(208);
            let n = |o: usize| u64::from(be32(b, at.saturating_add(o)));
            n(40).saturating_mul(512).saturating_add(n(44).saturating_mul(key))
        })
        .max()
        .unwrap_or(0)
        .max(4096)
}

/// A LUKS container dump runs cryptsetup for.
pub(crate) struct Header<'a> {
    node: &'a str,
    copies: Copies,
    /// The private copy, or why there is none.
    copy: Result<File, String>,
}

impl<'a> Header<'a> {
    pub(crate) fn new(sys: &Sys, node: &'a str) -> Self {
        let p = sys.p(node);
        let (copies, copy) = take_either(&|| FileSource::open_direct(&p), &|| FileSource::open(&p));
        Self { node, copies, copy }
    }

    /// RUN's answer (cryptsetup, on the path it is given) for the copy.
    /// Where there is none, or cryptsetup FAILED on it, for the source
    /// itself, if cryptsetup writes nothing there; else why it wasn't run.
    pub(crate) fn run<T>(&self, run: impl Fn(&str) -> T, failed: impl Fn(&T) -> bool) -> Result<T, String> {
        let why = match &self.copy {
            Ok(f) => {
                let r = run(&path(f));
                // (Neither copy whole: the source would only say the same.)
                if !failed(&r) || self.copies == Copies::Unknown {
                    return Ok(r);
                }
                "cryptsetup failed on a private copy of its header".to_string()
            }
            Err(e) => format!("no private copy of its header could be made for cryptsetup ({e})"),
        };
        let node = self.node;
        match self.copies {
            Copies::Whole => Ok(run(node)),
            Copies::Unknown => Err(format!(
                "{why}, and it isn't run on {node} itself, which it might write to: neither copy of the header could be read whole from the disk"
            )),
            Copies::Bad(which, what) => Err(format!(
                "{why}, and it isn't run on {node} itself, which it would write to: the header's {which} copy is {what}"
            )),
        }
    }
}

/// `take` as cryptsetup reads, past the page cache (DIRECT), or through it
/// (CACHED) where that fails or finds neither copy whole.  The cache may
/// have what the disk has no more, so the header is then like the worse of
/// the two.
fn take_either(
    direct: &dyn Fn() -> std::io::Result<FileSource>,
    cached: &dyn Fn() -> std::io::Result<FileSource>,
) -> (Copies, Result<File, String>) {
    let (disk, copy) = take(direct);
    if disk != Copies::Unknown && copy.is_ok() {
        return (disk, copy);
    }
    let (cache, copy) = take(cached);
    (disk.max(cache), copy)
}

/// What the header OPEN gives is like, and a private copy of it: one that a
/// second read finds the same, so not half of a header that a cryptsetup on
/// the source was writing meanwhile.
fn take(open: &dyn Fn() -> std::io::Result<FileSource>) -> (Copies, Result<File, String>) {
    let mut state = Copies::Unknown;
    let mut once = || -> std::io::Result<Option<File>> {
        let src = open()?;
        let (b, _) = start(&src);
        let s = seen(&b);
        state = s.copies;
        let far = s.far.unwrap_or(AREA_MAX).min(AREA_MAX);
        // luksHeaderBackup reads whole pages.
        let n = far.checked_next_multiple_of(64 << 10).unwrap_or(far).min(src.size());
        let f = private_copy(&src, n)?;
        let head = usize::try_from(n).unwrap_or(usize::MAX).min(b.len());
        let same = crate::bytes::sub(&b, 0, head) == read_back(&f, 0, head)? && holds(&f, &open()?, n)?;
        Ok(same.then_some(f))
    };
    for _ in 0..5 {
        match once() {
            Ok(Some(f)) => {
                let ours = same_file(&f, &path(&f));
                return (state, if ours { Ok(f) } else { Err("/proc doesn't show this process".into()) });
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
            Err(e) => return (state, Err(e.to_string())),
        }
    }
    (state, Err("the header kept changing while it was read".into()))
}

/// N bytes of F at AT.
fn read_back(f: &File, at: u64, n: usize) -> std::io::Result<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let mut b = vec![0; n];
    f.read_exact_at(&mut b, at)?;
    Ok(b)
}

/// Whether the first N bytes of SRC are F's.
fn holds(f: &File, src: &dyn ByteSource, n: u64) -> std::io::Result<bool> {
    let mut at = 0_u64;
    while at < n {
        let want = usize::try_from(n.saturating_sub(at).min(1 << 20)).unwrap_or(1 << 20);
        if src.read_at(at, want) != read_back(f, at, want)? {
            return Ok(false);
        }
        at = at.saturating_add(want as u64);
    }
    Ok(true)
}

/// The path cryptsetup opens F by, a process of its own: bko-holt's
/// descriptor, which it doesn't inherit.
fn path(f: &File) -> String {
    use std::os::fd::AsRawFd;
    format!("/proc/{}/fd/{}", std::process::id(), f.as_raw_fd())
}

/// Whether PATH is F, as cryptsetup will see it (a /proc of another pid
/// namespace, or none, isn't).
fn same_file(f: &File, path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (f.metadata(), std::fs::metadata(path)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// The first N bytes of SRC, in an anonymous file as long as SRC.
fn private_copy(src: &dyn ByteSource, n: u64) -> std::io::Result<File> {
    use std::io::Write;
    let mut f = anonymous()?;
    let mut at = 0_u64;
    while at < n {
        let want = usize::try_from(n.saturating_sub(at).min(1 << 20)).unwrap_or(1 << 20);
        let b = src.read_at(at, want);
        if b.len() != want {
            return Err(std::io::Error::other(format!("{want} bytes at {at} can't be read")));
        }
        f.write_all(&b)?;
        at = at.saturating_add(want as u64);
    }
    // The rest a hole; a length the file can't have changes nothing that
    // cryptsetup reads.
    let _ = f.set_len(src.size());
    Ok(f)
}

/// A new empty file in RAM with no name, mode 0600, not inherited.
#[cfg(target_os = "linux")]
fn anonymous() -> std::io::Result<File> {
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
    let mut fd = -1;
    for flags in [CLOEXEC | NOEXEC_SEAL, CLOEXEC] {
        // SAFETY: a valid NUL-terminated name.
        fd = unsafe { memfd_create(c"bko-luks-header".as_ptr(), flags) };
        if fd >= 0 {
            break;
        }
    }
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a descriptor just made, owned by nothing else.
    let f = unsafe { File::from_raw_fd(fd) };
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(f)
}

#[cfg(not(target_os = "linux"))]
fn anonymous() -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// What the header at P is like for a warning: as the disk has it, or, where
/// that can't be read whole and shows no copy, as the page cache does.
fn look(p: &std::path::Path) -> Option<Seen> {
    let read = |src: std::io::Result<FileSource>| {
        let (b, all) = start(&src.ok()?);
        Some((seen(&b), all))
    };
    match read(FileSource::open_direct(p)) {
        Some((s, all)) if all || s.copies != Copies::Unknown => Some(s),
        _ => read(FileSource::open(p)).map(|(s, _)| s),
    }
}

/// Whether E, an entry of the dump's `storage.crypttab`, opens its device
/// otherwise than as LUKS: plain (a random key at every boot, say) or
/// another format.
pub(crate) fn opens_otherwise(e: &Value) -> bool {
    let has = |w: &[&str]| {
        e.get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|o| w.contains(&o.split('=').next().unwrap_or(o)))
    };
    !has(&["luks"])
        && (has(&["plain", "swap", "tmp", "bitlk", "fvault2"])
            || has(&["tcrypt", "tcrypt-system", "tcrypt-hidden", "tcrypt-veracrypt"])
            || matches!(e.get_str("key_file"), Some("/dev/urandom" | "/dev/random")))
}

/// A warning for each LUKS2 container of SECTIONS (the dump's disks, md and
/// dm devices) with one copy of its header damaged or out of date: nothing
/// else says so while cryptsetup reads the other, and the next damage may
/// be to that one.
///
/// A device nothing is recognised on is looked at too: a first copy without
/// its magic is a LUKS container only by the second.  But there a second
/// copy is as likely a leftover, of a container the device held before, and
/// what is on it now (plain dm-crypt, say) lost under the first copy a
/// cryptsetup command writes there: so no word of a repair, and none at all
/// when something holds the device or it is one of IN_USE (kernel names:
/// mounted, swapped on, or fstab's or crypttab's for something else).  Only
/// an open LUKS2 mapping on it with that copy's UUID proves the container.
pub(crate) fn warn_bad_copies(sys: &Sys, sections: &[&[Value]], in_use: &[&str]) {
    if !sys.privileged {
        return;
    }
    // The open LUKS2 mappings: kernel name, UUID.
    let open: Vec<(&str, &str)> = sections
        .iter()
        .copied()
        .flatten()
        .filter(|d| d.str_at(&["dm", "crypt_type"]) == Some("LUKS2"))
        .filter_map(|d| Some((d.get_str("name")?, d.str_at(&["dm", "luks_uuid"])?)))
        .collect();
    let one = |d: &Value| {
        let name = d.get_str("name").unwrap_or_default();
        let known = match d.str_at(&["content", "type"]) {
            Some("crypto_LUKS") => true,
            None if d.get("partition_table").is_none_or(Value::is_null) => false,
            _ => return,
        };
        let holders: Vec<&str> = d
            .get("holders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mapped: Vec<&str> = open.iter().filter(|(n, _)| holders.contains(n)).map(|(_, u)| *u).collect();
        if !known && mapped.is_empty() && (!holders.is_empty() || in_use.contains(&name)) {
            return;
        }
        let node = d.get_str("path").map_or_else(|| format!("/dev/{name}"), str::to_string);
        let Some(Seen { copies: Copies::Bad(which, what), uuid, .. }) = look(&sys.p(&node)) else {
            return;
        };
        let n = crate::load::unrecognised::called(d, name);
        if !known {
            let proven = uuid.is_some_and(|u| mapped.iter().any(|m| m.eq_ignore_ascii_case(&u)));
            if proven {
                sys.warn(format!(
                    "{n}: the first copy of its LUKS2 header is gone (cryptsetup uses the second one; its mapping is open, with that copy's UUID, so {node} is that container): the disk may be failing, or something wrote there. This dump doesn't know {n} for a LUKS container, so bko-holt load can't restore it: repair the header (`cryptsetup luksDump {node}` as root writes the first copy anew from the second), then dump and back up again"
                ));
            } else if holders.is_empty() {
                sys.warn(format!(
                    "{n}: nothing is recognised on it, but an old LUKS2 header copy (the second of a header's two) is there: it may be a leftover of a container the device held before, or the device may be a LUKS2 container whose first copy is gone. Don't run cryptsetup commands on it to find out, luksDump included: they can overwrite the start of the device"
                ));
            }
            return;
        }
        let then = if which == "first" {
            ", and dump and back up again after that, as this dump's record of the container is from the first copy"
        } else {
            ""
        };
        sys.warn(format!(
            "{n}: the {which} copy of its LUKS2 header is {what} (cryptsetup uses the other one): the disk may be failing, or something wrote there. bko-holt leaves it as it is. First be sure that {node} is still that container and not something else now: its open mapping proves it (`lsblk {node}` shows it). Then a cryptsetup command that reads the header as root, such as `cryptsetup luksDump {node}`, writes that copy anew from the other one{then}"
        ));
    };
    for d in sections.iter().copied().flatten() {
        one(d);
        for p in d.get("partitions").and_then(Value::as_array).into_iter().flatten() {
            one(p);
        }
    }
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
        let state = |b: &[u8]| seen(&start(&crate::bytes::MemSource(b.to_vec())).0).copies;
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
        let of = |b: &[u8]| seen(&start(&crate::bytes::MemSource(b.to_vec())).0).far;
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
        // Gone with it.
        drop(h);
        assert!(std::fs::metadata(&at).is_err());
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
            eprintln!("a_real_cryptsetup_answers_from_the_copy: no cryptsetup here, not tried");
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
            assert_eq!(seen(&kept).copies, Copies::Whole, "{at:?}");
        }
    }

    /// No copy: the source where cryptsetup writes nothing, else not run.
    #[test]
    fn without_a_copy_the_source_only_when_whole() {
        let h = |copies| Header { node: "/dev/vda5", copies, copy: Err("no memfd".into()) };
        assert_eq!(h(Copies::Whole).run(str::to_string, |_| false).unwrap(), "/dev/vda5");
        let never = |n: &str| -> () { panic!("run on {n}") };
        let why = h(Copies::Bad("second", "damaged")).run(never, |()| false).unwrap_err();
        for want in ["no memfd", "isn't run on /dev/vda5 itself", "second copy is damaged"] {
            assert!(why.contains(want), "{want}: {why}");
        }
        assert!(h(Copies::Unknown).run(never, |()| false).is_err());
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
            let (state, f) = take_either(&|| FileSource::open(&disk), &|| FileSource::open(&cache));
            (state, f.is_ok())
        };
        let first = Copies::Bad("first", "damaged");
        assert_eq!(of("/good", "/both"), (Copies::Whole, true));
        assert_eq!(of("/first", "/good"), (first, true));
        assert_eq!(of("/both", "/good"), (Copies::Unknown, true));
        assert_eq!(of("/none", "/good"), (Copies::Unknown, true));
        assert_eq!(of("/none", "/first"), (Copies::Unknown, true));
    }

    /// Reads up to a bad block, as a disk does.
    struct BadAt(Vec<u8>, Vec<usize>, std::cell::Cell<usize>);
    impl ByteSource for BadAt {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.2.set(self.2.get() + 1);
            let at = usize::try_from(offset).unwrap();
            let end = (at + len).min(self.0.len());
            let stop = self.1.iter().map(|b| b * 4096).filter(|&b| b + 4096 > at && b < end).min();
            let stop = stop.map_or(end, |b| b.max(at));
            self.0[at..stop].to_vec()
        }
    }

    #[test]
    fn a_bad_sector_hides_no_copy() {
        let of = |bad: &[usize]| {
            let src = BadAt(container(3, 3), bad.to_vec(), std::cell::Cell::new(0));
            let (b, all) = start(&src);
            (seen(&b).copies, all, b.len(), src.2.get())
        };
        let len = 2 << 20;
        assert_eq!(of(&[]), (Copies::Whole, true, len, 2));
        for bad in [0, 1, 3] {
            let (c, all, n, _) = of(&[bad]);
            assert_eq!((c, all, n), (Copies::Bad("first", "damaged"), false, len), "{bad}");
        }
        assert_eq!(of(&[5]).0, Copies::Bad("second", "damaged"));
        // Past the header: both are whole.
        assert_eq!((of(&[100, 200]).0, of(&[100, 200]).2), (Copies::Whole, len));
        // A dead disk isn't read block by block to the end.
        let (c, all, _, reads) = of(&(0..512).collect::<Vec<_>>());
        assert!(c == Copies::Unknown && !all && reads < 50, "{reads}");
    }

    /// An open LUKS2 mapping with the second copy's UUID proves the
    /// container whose first copy is gone; no other holder does.
    #[test]
    fn an_open_container_without_its_first_copy_is_said() {
        let t = Tree::new("lukscopy-open");
        t.file("/dev/vda3", hurt(container(3, 3), 0));
        let warned = |kind: &str, uuid: &str| {
            let v = crate::json::parse(&format!(
                r#"[{{"name":"vda","partition_table":{{"type":"gpt"}},"partitions":[{{"name":"vda3","content":null,"holders":["dm-0"]}}]}},
                    {{"name":"dm-0","content":{{"type":"ext4"}},"dm":{{"target":"crypt","crypt_type":"{kind}","luks_uuid":"{uuid}"}}}}]"#
            ))
            .unwrap();
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            warn_bad_copies(&sys, &[v.as_array().unwrap()], &[]);
            sys.warnings()
        };
        let w = warned("LUKS2", U);
        assert_eq!(w.len(), 1, "{w:?}");
        for want in ["vda3: the first copy of its LUKS2 header is gone", "load can't restore it", "`cryptsetup luksDump /dev/vda3`", "then dump and back up again"] {
            assert!(w[0].contains(want), "{want}: {}", w[0]);
        }
        assert!(warned("LUKS2", "00000000-cf55-40e1-9972-c5b49656a810").is_empty());
        assert!(warned("PLAIN", U).is_empty());
        assert!(warned("LUKS1", U).is_empty());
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
        let (state, f) = take_with(2);
        assert_eq!((state, opened.get()), (Copies::Whole, 4));
        assert!(read_back(&f.unwrap(), 0, 32768).unwrap() == container(5, 5)[..32768]);
        let (_, f) = take_with(u64::MAX);
        assert!(f.unwrap_err().contains("kept changing"));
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
        warn_bad_copies(&sys, &[v.as_array().unwrap()], &["vda8"]);
        let w = sys.warnings();
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w[0].starts_with("vda2: the first copy of its LUKS2 header is damaged") && w[0].contains("dump and back up again after"), "{}", w[0]);
        assert!(w[1].starts_with("vda3: the second copy of its LUKS2 header is damaged") && !w[1].contains("dump and back up"), "{}", w[1]);
        for w in &w[..2] {
            assert!(w.find("First be sure").unwrap() < w.find("cryptsetup luksDump /dev/vda").unwrap(), "{w}");
            assert!(w.contains("its open mapping proves it") && !w.contains("passphrase"), "{w}");
        }
        // Perhaps not a container at all: never a repair.
        assert!(w[2].starts_with("vda4: nothing is recognised on it, but an old LUKS2 header copy"), "{}", w[2]);
        assert!(w[2].contains("may be a leftover") && w[2].contains("Don't run cryptsetup") && w[2].contains("overwrite the start"), "{}", w[2]);
        assert!(!w[2].contains("repair") && !w[2].contains("writes that copy"), "{}", w[2]);
        // The dump only looked.
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == hurt(container(3, 3), 5000));
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        warn_bad_copies(&sys, &[v.as_array().unwrap()], &["vda8"]);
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
