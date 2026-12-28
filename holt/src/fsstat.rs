//! FreeBSD's mount table from getfsstat(2), for the names that `mount -p`
//! can't show.  It prints a mount point with a space ("/tank/My Files") as
//! two fields, and a letter with an accent as a `?`.  So `mount -p` is asked
//! as before, and only the lines of such names are written again, with
//! fstab(5)'s escapes (`\040`), from the kernel's own table: everybody who
//! reads that text reads the right names, and a system without such names
//! gives the very same text (`mount_p`).

/// One mount, as the kernel has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mounted {
    pub fstype: String,
    /// `f_mntfromname` and `f_mntonname`; a byte that isn't UTF-8 becomes
    /// U+FFFD, as everywhere.
    pub source: String,
    pub target: String,
    /// The file system's ID, as the kernel gives it.  UFS has it in its
    /// superblock and ZFS makes it from the dataset, so the same one mounted
    /// again normally has the same; another one of the same name has another.
    pub fsid: String,
    raw_source: Vec<u8>,
    raw_target: Vec<u8>,
}

/// `struct statfs` (sys/mount.h, `STATFS_VERSION` of FreeBSD 12 and later):
/// its size, and where its fields are.
const SIZE: usize = 2344;
const VERSION: u32 = 0x2014_0518;
const FSID: usize = 192;
const TYPE: std::ops::Range<usize> = 280..296;
const SOURCE: std::ops::Range<usize> = 296..1320;
const TARGET: std::ops::Range<usize> = 1320..SIZE;

/// The mounts in B, getfsstat's structures.
///
/// # Errors
///
/// When they aren't the ones this knows.
pub fn parse(b: &[u8]) -> Result<Vec<Mounted>, String> {
    let known = b.len() % SIZE == 0 && b.chunks(SIZE).all(|s| s[..4] == VERSION.to_ne_bytes());
    if !known {
        return Err("the kernel's mount table is of a form bko-holt doesn't know".into());
    }
    let name = |s: &[u8]| s.split(|c| *c == 0).next().unwrap_or_default().to_vec();
    let text = |s: &[u8]| String::from_utf8_lossy(s).into_owned();
    let list = b.chunks(SIZE).map(|s| {
        let (source, target) = (name(&s[SOURCE]), name(&s[TARGET]));
        let id: Vec<String> = s[FSID..FSID + 8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Mounted {
            fstype: text(&name(&s[TYPE])),
            source: text(&source),
            target: text(&target),
            fsid: id.concat(),
            raw_source: source,
            raw_target: target,
        }
    });
    Ok(list.collect())
}

/// Whether `mount -p` shows NAME so that it can be read back.
fn plain(name: &[u8]) -> bool {
    name.iter().all(|b| b.is_ascii_graphic() && *b != b'\\')
}

/// NAME as a field of fstab(5).
fn escaped(name: &[u8]) -> String {
    let one = |b: &u8| match b {
        b if b.is_ascii_graphic() && *b != b'\\' => char::from(*b).to_string(),
        b => format!("\\{b:03o}"),
    };
    name.iter().map(one).collect()
}

/// `mount -p`'s TEXT with the names of ALL, the kernel's table, that it can't
/// show; TEXT itself when there is none.  None: the two aren't of the same
/// moment.
fn repaired(text: &str, all: &[Mounted]) -> Option<String> {
    let odd = |m: &Mounted| !plain(&m.raw_source) || !plain(&m.raw_target);
    if !all.iter().any(odd) {
        return Some(text.to_string());
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() != all.len() {
        return None;
    }
    let mut out = String::new();
    for (l, m) in lines.iter().zip(all) {
        // (Its last four fields are never odd: type, options, dump, pass.)
        let mut last: Vec<&str> = l.split_whitespace().rev().take(4).collect();
        last.reverse();
        let [fstype, options, dump, pass] = last[..] else {
            return None;
        };
        if fstype != m.fstype {
            return None;
        }
        // (unionfs: `mount -p` leaves out which layer it is.)
        let layers: [&[u8]; 2] = [b"<below>:", b"<above>:"];
        let from = &m.raw_source[..];
        let from = layers
            .iter()
            .find_map(|l| from.strip_prefix(*l))
            .unwrap_or(from);
        if odd(m) {
            let (from, on) = (escaped(from), escaped(&m.raw_target));
            out += &format!("{from}\t{on}\t{fstype}\t{options}\t{dump} {pass}");
        } else {
            let mut w = l.split_whitespace();
            let same = |w: Option<&str>, name: &[u8]| w.is_some_and(|w| w.as_bytes() == name);
            if !same(w.next(), from) || !same(w.next(), &m.raw_target) {
                return None;
            }
            out += l;
        }
        out.push('\n');
    }
    Some(out)
}

/// Whether TEXT has six plain fields in every line.
fn clear(text: &str) -> bool {
    text.lines().all(|l| {
        l.split_whitespace().count() == 6 && l.split_whitespace().all(|w| plain(w.as_bytes()))
    })
}

/// How often the two are asked, while something mounts or unmounts.
const TRIES: u32 = 5;

/// The structures of the mounts ALL (source, place, type, ID), as getfsstat
/// gives them.
#[cfg(test)]
pub(crate) fn raw(all: &[(&str, &str, &str, u64)]) -> Vec<u8> {
    let mut b = vec![0u8; all.len() * SIZE];
    for (s, (source, target, ty, id)) in b.chunks_mut(SIZE).zip(all) {
        s[..4].copy_from_slice(&VERSION.to_ne_bytes());
        s[FSID..FSID + 8].copy_from_slice(&id.to_be_bytes());
        for (at, text) in [(TYPE, ty), (SOURCE, source), (TARGET, target)] {
            s[at.start..at.start + text.len()].copy_from_slice(text.as_bytes());
        }
    }
    b
}

/// What `mount -p` says (ASK runs it), with every name as the kernel has it
/// (TABLE).  None when it fails, or doesn't fit the kernel's table.
pub(crate) fn agreed(
    ask: impl Fn() -> Option<String>,
    table: impl Fn() -> Result<Vec<Mounted>, String>,
) -> Option<String> {
    (0..TRIES).find_map(|n| {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let text = ask()?;
        match table() {
            Ok(all) => repaired(&text, &all),
            // (A kernel whose table this can't read: a text that can be read
            // only one way stays good.)
            Err(_) => clear(&text).then_some(text),
        }
    })
}

/// `agreed` on FreeBSD; elsewhere just what ASK says.
pub fn mount_p(ask: impl Fn() -> Option<String>) -> Option<String> {
    if cfg!(target_os = "freebsd") {
        agreed(ask, table)
    } else {
        ask()
    }
}

/// The kernel's mount table.
///
/// # Errors
///
/// When it can't be had, or isn't in a form this knows; always off FreeBSD.
#[cfg(target_os = "freebsd")]
pub fn table() -> Result<Vec<Mounted>, String> {
    const MNT_NOWAIT: i32 = 2;
    unsafe extern "C" {
        fn getfsstat(buf: *mut u8, size: std::ffi::c_long, mode: i32) -> i32;
    }
    let failed = || format!("getfsstat: {}", std::io::Error::last_os_error());
    let mut room = 16;
    loop {
        // (u64s, for the structure's alignment.)
        let mut buf = vec![0u64; room * SIZE / 8];
        let bytes = std::ffi::c_long::try_from(room * SIZE).map_err(|e| e.to_string())?;
        // SAFETY: the kernel writes at most BYTES into BUF, which has them.
        let n = unsafe { getfsstat(buf.as_mut_ptr().cast(), bytes, MNT_NOWAIT) };
        let n = usize::try_from(n).map_err(|_| failed())?;
        if n < room {
            let b: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).collect();
            return parse(&b[..n * SIZE]);
        }
        room *= 2;
    }
}

#[cfg(not(target_os = "freebsd"))]
pub fn table() -> Result<Vec<Mounted>, String> {
    Err("only FreeBSD's kernel gives its mount table so".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::parse_fstab;

    /// FreeBSD 15.1's own answers (the lab, 2026-12-27) for a pool `my tank`
    /// with such names, and a nullfs mount.
    const REAL: &[u8] = include_bytes!("../tests/fixtures/freebsd15-getfsstat.bin");
    const SAID: &str = "/dev/ufs/BACKOTTER-bcb1496d /                   ufs     ro,noatime      1 1\nmy tank/My Files\t/mnt/my tank/My Files\tzfs\trw,nfsv4acls \t0 0\nmy tank/b\t\t/mnt/B\u{fffd}cher \u{fffd}\t\tzfs\trw,nfsv4acls \t0 0\nmy tank/t\t\t/mnt/tab\there\t\tzfs\trw,nfsv4acls \t0 0\n/tmp/c\t\t\t/tmp/a b\t\tnullfs\trw\t\t0 0\n";

    #[test]
    fn names_with_spaces_and_accents_are_the_kernels() {
        let all = parse(REAL).unwrap();
        assert_eq!(all[1].source, "my tank/My Files");
        assert_eq!(all[2].target, "/mnt/Bücher é");
        // (As `mount -v` shows it.)
        assert_eq!(all[1].fsid, "459a42c7deac5727");
        let text = agreed(|| Some(SAID.into()), || parse(REAL)).unwrap();
        let read: Vec<_> = parse_fstab(&text)
            .into_iter()
            .map(|e| (e.spec, e.file, e.vfstype, e.options))
            .collect();
        let of = |i: usize, o: &str| {
            let m = &all[i];
            (
                m.source.clone(),
                m.target.clone(),
                m.fstype.clone(),
                o.to_string(),
            )
        };
        assert_eq!(
            read,
            [
                of(0, "ro,noatime"),
                of(1, "rw,nfsv4acls"),
                of(2, "rw,nfsv4acls"),
                of(3, "rw,nfsv4acls"),
                of(4, "rw")
            ]
        );
        assert_eq!(read[3].1, "/mnt/tab\there");
    }

    /// unionfs' source says which layer it is, and `mount -p` leaves that out.
    #[test]
    fn a_unionfs_is_shown_without_its_layer() {
        let b = raw(&[
            ("/dev/ada0p2", "/", "ufs", 1),
            ("<above>:/tmp/up", "/usr/src", "unionfs", 2),
            ("<below>:/tmp/My Dir", "/opt", "unionfs", 3),
        ]);
        let said = "/dev/ada0p2\t/\tufs\trw\t1 1\n/tmp/up\t/usr/src\tunionfs\trw\t0 0\n/tmp/My Dir\t/opt\tunionfs\trw\t0 0\n";
        let got = agreed(|| Some(said.into()), || parse(&b)).unwrap();
        assert_eq!(got, said.replace("My Dir", "My\\040Dir"));
    }

    /// A system without such names: not a byte of `mount -p`'s is changed.
    #[test]
    fn a_plain_table_stays_as_it_is() {
        let text = "zroot/ROOT/default      /                       zfs     rw,nfsv4acls    0 0\ndevfs                   /dev                    devfs   rw              0 0\n";
        let b = raw(&[
            ("zroot/ROOT/default", "/", "zfs", 1),
            ("devfs", "/dev", "devfs", 2),
        ]);
        let got = agreed(|| Some(text.into()), || parse(&b));
        assert_eq!(got.as_deref(), Some(text));
    }

    /// Two answers that don't fit are no answer; nor is an unknown structure.
    #[test]
    fn a_table_that_does_not_fit_is_refused() {
        let less: String = SAID.lines().skip(1).map(|l| format!("{l}\n")).collect();
        assert_eq!(agreed(|| Some(less.clone()), || parse(REAL)), None);
        let other = SAID.replace("nullfs", "tmpfs");
        assert_eq!(agreed(|| Some(other.clone()), || parse(REAL)), None);
        assert!(parse(&REAL[..REAL.len() - 8]).is_err());
        let mut b = REAL.to_vec();
        b[0] ^= 1;
        assert!(parse(&b).is_err());
        // Then a text without such names is all there is to go by.
        assert_eq!(agreed(|| Some(SAID.into()), || parse(&b)), None);
        let plain = SAID.lines().next().unwrap();
        assert_eq!(
            agreed(|| Some(plain.into()), || parse(&b)).as_deref(),
            Some(plain)
        );
    }

    /// On FreeBSD itself: the kernel's table fits what `mount -p` says.
    #[cfg(target_os = "freebsd")]
    #[test]
    fn the_kernels_table_fits() {
        let text = crate::sys::Sys::host().run("mount", &["-p"]).unwrap();
        let all = table().unwrap();
        let read = parse_fstab(&text);
        assert_eq!(read.len(), all.len());
        for (e, m) in read.iter().zip(&all) {
            assert_eq!((&e.spec, &e.file), (&m.source, &m.target));
        }
    }
}
