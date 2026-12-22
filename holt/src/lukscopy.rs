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
//! Where no copy can be made (no memfd: not Linux; no /proc of ours),
//! cryptsetup runs on the source, and with one copy damaged the dump says
//! what that does.  Where it fails on the copy it is tried on the source
//! too, but only with both copies whole, when it writes nothing there.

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

/// The two copies of a LUKS2 header's metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// The two copies in B, the first 8 MiB of the container, or all of it.
fn copies(b: &[u8]) -> (Copies, Option<Value>) {
    if version(b) == Some(1) {
        return (Copies::Whole, None);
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
    match (first, second) {
        (Some((_, x)), Some((_, y))) => {
            let state = match seq(&x).cmp(&seq(&y)) {
                std::cmp::Ordering::Equal => Copies::Whole,
                std::cmp::Ordering::Less => Copies::Bad("first", "older than the second"),
                std::cmp::Ordering::Greater => Copies::Bad("second", "older than the first"),
            };
            (state, Some(x))
        }
        (Some((_, x)), None) => (Copies::Bad("second", "damaged"), Some(x)),
        (None, Some((_, y))) => (Copies::Bad("first", "damaged"), Some(y)),
        (None, None) => (Copies::Unknown, None),
    }
}

/// The LUKS version B, a container's start, says at its first copy.
fn version(b: &[u8]) -> Option<u16> {
    (b.get(..6)? == b"LUKS\xba\xbe").then(|| be16(b, 6))
}

/// The start of the container SRC that has both metadata copies in it, or
/// for LUKS1 its header.
fn start(src: &dyn ByteSource) -> Vec<u8> {
    let b = src.read_at(0, 4096);
    if version(&b) == Some(1) { b } else { src.read_at(0, 8 << 20) }
}

/// How much of the container whose `start` is B the copy holds.
fn area(b: &[u8], known: Option<&Value>) -> u64 {
    if version(b) == Some(1) {
        // Eight keyslots: each one's key material, at its offset (sectors),
        // the volume key's bytes times its stripes.
        let key = u64::from(be32(b, 108));
        return (0..8_usize)
            .map(|i| {
                let at = i.saturating_mul(48).saturating_add(208);
                let n = |o: usize| u64::from(be32(b, at.saturating_add(o)));
                n(40).saturating_mul(512).saturating_add(n(44).saturating_mul(key))
            })
            .max()
            .unwrap_or(0)
            .clamp(4096, AREA_MAX);
    }
    known.and_then(crate::luksheader::hdr_and_areas).unwrap_or(AREA_MAX).min(AREA_MAX)
}

/// A LUKS container dump runs cryptsetup for.
pub(crate) struct Header<'a> {
    sys: &'a Sys,
    /// Its name in messages, and its node.
    name: String,
    node: &'a str,
    copies: Copies,
    copy: Option<File>,
}

impl<'a> Header<'a> {
    pub(crate) fn new(sys: &'a Sys, name: &str, node: &'a str) -> Self {
        // (A device that can't be read has been said by the probe.)
        let src = FileSource::open(&sys.p(node)).ok();
        let (copies, copy) = src.map_or((Copies::Unknown, None), |src| {
            let b = start(&src);
            let (state, known) = copies(&b);
            let copy = private_copy(&src, area(&b, known.as_ref())).ok();
            (state, copy.filter(|f| same_file(f, &path(f))))
        });
        Self { sys, name: name.to_string(), node, copies, copy }
    }

    /// RUN's answer (cryptsetup, on the path it is given) for the copy, or
    /// for the source itself: where there is no copy, or where cryptsetup
    /// FAILED on it and writes nothing to the source.
    pub(crate) fn run<T>(&self, run: impl Fn(&str) -> T, failed: impl Fn(&T) -> bool) -> T {
        if let Some(f) = &self.copy {
            let r = run(&path(f));
            if !failed(&r) || self.copies != Copies::Whole {
                return r;
            }
        }
        let r = run(self.node);
        if let Copies::Bad(which, _) = self.copies {
            self.sys.warn(format!(
                "{}: no private copy of its LUKS2 header could be made, so cryptsetup ran on {} itself, and it repairs the header's {which} copy whenever it can: the source may have been written to",
                self.name, self.node
            ));
        }
        r
    }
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

/// The first N bytes of SRC, up to a multiple of 64 KiB (luksHeaderBackup
/// reads whole pages), in an anonymous file as long as SRC.
fn private_copy(src: &dyn ByteSource, n: u64) -> std::io::Result<File> {
    use std::io::Write;
    let mut f = anonymous()?;
    let n = n.checked_next_multiple_of(64 << 10).unwrap_or(n).min(src.size());
    let mut at = 0_u64;
    while at < n {
        let want = usize::try_from(n.saturating_sub(at).min(1 << 20)).unwrap_or(1 << 20);
        let b = src.read_at(at, want);
        if b.len() != want {
            return Err(std::io::Error::other("a short read"));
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

/// A warning for each LUKS2 container of SECTIONS (the dump's disks, md and
/// dm devices) with one copy of its header damaged or out of date: nothing
/// else says so while cryptsetup reads the other, and the next damage may
/// be to that one.  A device nothing is recognised on is looked at too: a
/// first copy without its magic is a LUKS container only by the second.
pub(crate) fn warn_bad_copies(sys: &Sys, sections: &[&[Value]]) {
    if !sys.privileged {
        return;
    }
    let one = |d: &Value| {
        let known = match d.str_at(&["content", "type"]) {
            Some("crypto_LUKS") => true,
            None if d.get("partition_table").is_none_or(Value::is_null) => false,
            _ => return,
        };
        let name = d.get_str("name").unwrap_or_default();
        let node = d.get_str("path").map_or_else(|| format!("/dev/{name}"), str::to_string);
        let Ok(src) = FileSource::open(&sys.p(&node)) else {
            return;
        };
        let (Copies::Bad(which, what), _) = copies(&start(&src)) else {
            return;
        };
        let n = crate::load::unrecognised::called(d, name);
        let then = match (known, which) {
            (false, _) => "; this dump reads the first copy only, so it doesn't know the device for a LUKS container: repair it, then dump and back up again",
            (true, "first") => "; this dump's record of the container is from the first copy: repair it, then dump and back up again",
            _ => "",
        };
        sys.warn(format!(
            "{n}: the {which} copy of its LUKS2 header is {what} (cryptsetup uses the other one, so its keys still open it): the disk may be failing, or something wrote there; bko-holt leaves it as it is, and cryptsetup repairs it whenever it reads the header as root (`cryptsetup luksDump {node}` does){then}"
        ));
    };
    for d in sections.iter().copied().flatten() {
        one(d);
        for p in d.get("partitions").and_then(Value::as_array).into_iter().flatten() {
            one(p);
        }
    }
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
        let state = |b: &[u8]| copies(&start(&crate::bytes::MemSource(b.to_vec()))).0;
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
        let of = |b: &[u8]| {
            let b = start(&crate::bytes::MemSource(b.to_vec()));
            area(&b, copies(&b).1.as_ref())
        };
        assert_eq!(of(&container(3, 3)), (32 << 10) + (256 << 10));
        assert_eq!(of(&hurt(container(3, 3), 0)), (32 << 10) + (256 << 10));
        assert_eq!(of(&hurt(hurt(container(3, 3), 0), 16384)), AREA_MAX);
        // LUKS1: a 64-byte key, 4000 stripes, the last slot at sector 3584.
        let mut b = vec![0u8; 4096];
        b[..8].copy_from_slice(b"LUKS\xba\xbe\0\x01");
        b[108..112].copy_from_slice(&64_u32.to_be_bytes());
        for i in 0..8 {
            b[208 + 48 * i + 40..][..4].copy_from_slice(&(8 + 512 * u32::try_from(i).unwrap()).to_be_bytes());
            b[208 + 48 * i + 44..][..4].copy_from_slice(&4000_u32.to_be_bytes());
        }
        assert_eq!(of(&b), 3592 * 512 + 4000 * 64);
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
        let h = Header::new(&sys, "vda5", "/dev/vda5");
        assert!(h.run(|n| sys.run("cryptsetup", &[n]), Option::is_none).is_some());
        let (at, got, mode) = seen.borrow()[0].clone();
        assert!(at.starts_with("/proc/"), "{at}");
        assert_eq!(mode, 0o600);
        assert_eq!(got.len(), b.len());
        // Up to a multiple of 64 KiB.
        let n = ((32_usize << 10) + (256 << 10)).next_multiple_of(65536);
        assert!(got[..n] == b[..n] && got[n..].iter().all(|x| *x == 0));
        // It failed there: with a damaged copy, never on the source.
        assert_eq!(h.run(str::to_string, |_| true), at);
        assert!(std::fs::read(t.p("/dev/vda5")).unwrap() == b);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // Gone with it.
        drop(h);
        assert!(std::fs::metadata(&at).is_err());
        // Both whole: the source too, where it writes nothing.
        t.file("/dev/vda6", container(3, 3));
        let h = Header::new(&sys, "vda6", "/dev/vda6");
        assert_eq!(h.run(str::to_string, |_| true), "/dev/vda6");
        assert_ne!(h.run(str::to_string, |_| false), "/dev/vda6");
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
            h.run(run, Option::is_none).expect("luksHeaderBackup");
            std::fs::read(&out).unwrap()
        };
        for at in [None, Some(5000), Some(16384 + 5000)] {
            let b = at.map_or_else(|| good.clone(), |at| hurt(good.clone(), at));
            std::fs::write(&src, &b).unwrap();
            let h = Header::new(&sys, "src", &src);
            let test = |on: &str| {
                assert!(on.starts_with("/proc/"), "{on}");
                sys.run_code("cryptsetup", &["open", "--test-passphrase", "--verbose", &key, on])
            };
            let (said, code) = h.run(test, Option::is_none).unwrap();
            assert_eq!((crate::lukskeys::unlocked_slot(&said), code), (Some(0), 0), "{at:?}");
            let kept = backup(&h);
            assert!(std::fs::read(&src).unwrap() == b, "{at:?}: written to");
            assert_eq!(kept.len(), 16 << 20);
            if at.is_none() {
                assert!(kept == good[..16 << 20]);
            }
            assert_eq!(copies(&kept).0, Copies::Whole, "{at:?}");
        }
    }

    /// No copy: today's way, and said when that writes.
    #[test]
    fn without_a_copy_the_source_and_a_warning() {
        let t = Tree::new("lukscopy-none");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let h = |copies| Header { sys: &sys, name: "vda5".into(), node: "/dev/vda5", copies, copy: None };
        for c in [Copies::Whole, Copies::Unknown] {
            assert_eq!(h(c).run(str::to_string, |_| false), "/dev/vda5");
        }
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        assert_eq!(h(Copies::Bad("first", "damaged")).run(str::to_string, |_| false), "/dev/vda5");
        assert_eq!(sys.warnings().len(), 1);
        assert!(sys.warnings()[0].contains("may have been written to"), "{:?}", sys.warnings());
    }

    #[test]
    fn a_damaged_copy_is_a_warning() {
        let t = Tree::new("lukscopy-warn");
        t.file("/dev/vda1", container(3, 3));
        t.file("/dev/vda2", hurt(container(3, 3), 5000));
        t.file("/dev/vda3", hurt(container(3, 3), 16384 + 5000));
        t.file("/dev/vda4", hurt(container(3, 3), 0));
        t.file("/dev/vda5", hurt(hurt(container(3, 3), 5000), 16384 + 5000));
        t.file("/dev/vdb", hurt(container(3, 3), 0));
        let v = crate::json::parse(
            r#"[{"name":"vda","content":null,"partition_table":{"type":"gpt"},"partitions":[
                {"name":"vda1","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda2","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda3","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda4","content":null},
                {"name":"vda5","content":{"type":"crypto_LUKS","version":"2"}},
                {"name":"vda6","content":null}]},
              {"name":"vdb","content":null,"partition_table":{"type":"gpt"}}]"#,
        )
        .unwrap();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        warn_bad_copies(&sys, &[v.as_array().unwrap()]);
        let w = sys.warnings();
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w[0].starts_with("vda2: the first copy of its LUKS2 header is damaged") && w[0].contains("then dump and back up again"), "{}", w[0]);
        assert!(w[1].starts_with("vda3: the second copy of its LUKS2 header is damaged") && w[1].ends_with("`cryptsetup luksDump /dev/vda3` does)"), "{}", w[1]);
        assert!(w[2].starts_with("vda4: the first copy") && w[2].contains("doesn't know the device for a LUKS container"), "{}", w[2]);
        // The dump only looked.
        assert!(std::fs::read(t.p("/dev/vda2")).unwrap() == hurt(container(3, 3), 5000));
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        warn_bad_copies(&sys, &[v.as_array().unwrap()]);
        assert!(sys.warnings().is_empty());
    }
}
