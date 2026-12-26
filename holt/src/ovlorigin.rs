//! overlayfs's `trusted.overlay.origin` on an upper root, and `bko-holt
//! ovl-origin` (not in the usage: run by load's boot stage on `SteamOS`,
//! docs/design/steamos.md "What S9's first rehearsal found", r8).
//!
//! When overlayfs mounts with its inodes index on (`index=on`, or no
//! `index=` option under a kernel built with `CONFIG_OVERLAY_FS_INDEX=y`, as
//! `SteamOS` 3.8's initramfs hook mounts /etc), it records in the upper
//! root's `trusted.overlay.origin` the file handle of the lower root, and
//! at every later mount it checks that the lower root still has that handle
//! ("failed to verify upper root origin", ESTALE: the mount fails).  A
//! handle names an inode by its number and generation (btrfs: objectid,
//! subvolume, generation), so a restore, which makes every inode anew,
//! leaves the source's value naming a directory the restored filesystem
//! doesn't have.  The restore copies the xattr byte for byte, as it must;
//! this rewrites it, after the restore, to the handle the kernel would
//! record for the restored lower root, and only when the source's value
//! named the source's lower root (the dump recorded that root's handle).
//! Anything else is left as the source had it, with a warning.
//!
//! The value is `struct ovl_fb` (fs/overlayfs/overlayfs.h), packed:
//! version (0), magic (0xfb), len (the whole value's length), flags
//! (`OVL_FH_FLAG_BIG_ENDIAN` 1 on a big-endian CPU, `OVL_FH_FLAG_ANY_ENDIAN`
//! 2, `OVL_FH_FLAG_PATH_UPPER` 4 for an upper handle), type (the handle's
//! `handle_type`, as `exportfs_encode_fh` returns it), the lower
//! filesystem's `s_uuid` (16 bytes; zeros under `uuid=off`), then the
//! handle's bytes.  `ovl_encode_real_fh` writes the flags as the CPU's
//! endianness alone for a lower handle, and the uuid as the lower
//! superblock's unless the mount has `uuid=off` (`ovl_origin_uuid`).  So the
//! rewritten value keeps the source's choice of uuid: zeros stay zeros (the
//! mount had `uuid=off`), and a source value naming the source lower's
//! filesystem keeps that UUID, which load keeps for the restored lower: its
//! `s_uuid` must be the same 16 bytes, or the value is left, with a warning
//! (a btrfs mounted with a temporary fsid has another `s_uuid` now than at
//! boot, and `ovl_verify_fh` compares the whole value).
//!
//! The copied-up entries inside the upper carry origins too (r8: 17 a slot:
//! directories, `machine-id`, metacopy files), naming the source's inodes.
//! The kernel treats a handle it can't decode (ESTALE: no inode with that
//! number and generation) as "origin unknown" (`ovl_check_origin` returns 0),
//! and checks no other origin at mount.  But a non-directory's origin that
//! does decode on the restored lower (btrfs decodes on objectid and
//! generation, and load keeps the fsid) names an unrelated inode: overlayfs
//! takes it as the copy-up origin (its `st_ino`, `trusted.overlay.nlink`'s
//! base), and with the index on a metacopy file's lookup then compares it
//! with the lower file at its path (`ovl_verify_origin`) and fails with
//! ESTALE.  So (the user's approval of 2026-12-09, "Rewrite them too") an
//! entry's origin is rewritten too, to the handle the kernel's copy-up
//! would have written for the restored lower file, but only where dump
//! proved what the source's value named: dump's `slots[].etc_origins`
//! (`pair`) lists each upper entry whose origin was, byte for byte, the
//! source lower's handle of the file at the entry's lower path (its own
//! path, or its `trusted.overlay.redirect`'s, `lower_path`), with the same
//! file type and the lower's UUID or `uuid=off`'s zeros.  Load rewrites
//! (`decide_entry`) when the restored value is still those bytes, the
//! entry's lower path is still the one dump paired, and the restored lower
//! has a file of the same type there; hard links of one upper inode are
//! written once, and only when every paired name wants the same value.
//! Anything else is left, and a non-directory still holding a source value
//! is tried on the restored lower (`open_by_handle_at(2)`): one that decodes
//! to another inode than its own lower file is named in a warning
//! (`entries_step`).  The index dir (whose entries carry
//! `trusted.overlay.upper`) is in the work dir, which `SteamOS`'s hooks
//! wipe at every boot, so no index entry names the old inodes.
//!
//! The restored lower is read beneath anything mounted over it (a detached,
//! non-recursive `open_tree(2)` clone of the mount it is in), as dump reads
//! the source's.

use std::ffi::{CStr, OsStr};
use std::io;
use std::path::{Path, PathBuf};

/// The xattr (a mount with `userxattr` uses `user.overlay.origin`; `SteamOS`
/// doesn't).
pub const XATTR: &str = "trusted.overlay.origin";
const XATTR_C: &CStr = c"trusted.overlay.origin";
/// A metacopy file's mark (its data is still the lower file's).
const METACOPY_C: &CStr = c"trusted.overlay.metacopy";
/// A renamed directory's (or metacopy file's) lower path: absolute from the
/// lower root, or relative, a name in the parent's lower directory.
const REDIRECT_C: &CStr = c"trusted.overlay.redirect";
/// "y" on an opaque directory: nothing below it has a lower.
const OPAQUE_C: &CStr = c"trusted.overlay.opaque";
/// At most this many copied-up entries are named in warnings, one line each.
const NAMED: usize = 100;

const VERSION: u8 = 0;
const MAGIC: u8 = 0xfb;
/// version, magic, len, flags, type, uuid.
const HEADER: usize = 5 + 16;
pub const FLAG_BIG_ENDIAN: u8 = 1;
pub const FLAG_ANY_ENDIAN: u8 = 2;
pub const FLAG_PATH_UPPER: u8 = 4;
const FLAG_ALL: u8 = FLAG_BIG_ENDIAN | FLAG_ANY_ENDIAN | FLAG_PATH_UPPER;
/// `MAX_HANDLE_SZ`.
const MAX_HANDLE: usize = 128;

/// The flags `ovl_encode_real_fh` writes for a lower handle on this CPU.
pub const fn cpu_endian() -> u8 {
    if cfg!(target_endian = "big") {
        FLAG_BIG_ENDIAN
    } else {
        0
    }
}

/// A file handle as `name_to_handle_at(2)` gives it: its type and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handle {
    pub ty: u8,
    pub fid: Vec<u8>,
}

impl Handle {
    /// `TYPE:HEX` (type in decimal), as the dump and load's argument have it.
    pub fn text(&self) -> String {
        format!("{}:{}", self.ty, crate::bytes::hex(&self.fid))
    }

    /// `text`'s form back; None for anything else (an empty handle too).
    pub fn parse_text(s: &str) -> Option<Self> {
        let (t, h) = s.split_once(':')?;
        let ty: u8 = t.parse().ok()?;
        let fid = unhex(h)?;
        (ty != 0xff && !fid.is_empty() && fid.len() <= MAX_HANDLE).then_some(Self { ty, fid })
    }
}

/// HEX's bytes, as `crate::bytes::hex` writes them (the dump's and load's
/// form): pairs of lower-case hex digits and nothing else; None for an odd
/// length or any other character (an upper-case digit, a sign, a space:
/// `from_str_radix` alone would take "+f").
pub fn unhex(h: &str) -> Option<Vec<u8>> {
    let b = h.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    b.chunks_exact(2)
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect()
}

/// A UUID's text (with or without dashes, either case: blkid and sysfs
/// write lower case, a hand-written one may not) as its 16 bytes.
pub fn uuid_bytes(s: &str) -> Option<[u8; 16]> {
    let v = unhex(&s.replace('-', "").to_ascii_lowercase())?;
    v.try_into().ok()
}

/// A parsed `struct ovl_fb`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fb {
    pub flags: u8,
    pub uuid: [u8; 16],
    pub handle: Handle,
}

/// B as an `ovl_fb`, held to what the kernel writes: version 0, the magic,
/// a len that is B's length, known flags, a handle of at least a byte.
///
/// # Errors
/// What of that B isn't, in words.
pub fn parse(b: &[u8]) -> Result<Fb, String> {
    if b.len() <= HEADER {
        return Err(format!("{} bytes, too short for a file handle", b.len()));
    }
    if b[1] != MAGIC {
        return Err(format!("magic {:#04x}, not 0xfb", b[1]));
    }
    if b[0] != VERSION {
        return Err(format!("version {}, not 0", b[0]));
    }
    if usize::from(b[2]) != b.len() {
        return Err(format!(
            "its len field says {}, the value has {}",
            b[2],
            b.len()
        ));
    }
    if b[3] & !FLAG_ALL != 0 {
        return Err(format!("unknown flags {:#04x}", b[3]));
    }
    let mut uuid = [0u8; 16];
    uuid.copy_from_slice(&b[5..HEADER]);
    Ok(Fb {
        flags: b[3],
        uuid,
        handle: Handle {
            ty: b[4],
            fid: b[HEADER..].to_vec(),
        },
    })
}

/// FB as the kernel stores it; None when it can't be (a handle past what
/// the one-byte len holds).
pub fn encode(fb: &Fb) -> Option<Vec<u8>> {
    let len = u8::try_from(HEADER + fb.handle.fid.len()).ok()?;
    let mut v = Vec::with_capacity(usize::from(len));
    v.extend([VERSION, MAGIC, len, fb.flags, fb.handle.ty]);
    v.extend(fb.uuid);
    v.extend(&fb.handle.fid);
    Some(v)
}

/// What is known when deciding.
#[derive(Debug)]
pub struct Facts<'a> {
    /// The restored upper root's origin: the source's bytes (None: it has
    /// none).
    pub origin: Option<&'a [u8]>,
    /// The source lower root's handle, as the dump recorded it (None: an
    /// older dump).
    pub source: Option<&'a Handle>,
    /// The source lower filesystem's UUID (the dump's).
    pub source_uuid: Option<[u8; 16]>,
    /// The restored lower root's handle.
    pub lower: &'a Handle,
    /// The restored lower filesystem's `s_uuid` (None: not read).
    pub lower_uuid: Option<[u8; 16]>,
}

/// What to do with the upper root's origin.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It has none: the kernel writes one at the first mount with the index
    /// on.
    Absent,
    /// It already names the restored lower root as the kernel would.
    Current,
    /// Write these bytes in its place.
    Rewrite(Vec<u8>),
    /// Leave it as the source had it, for this reason.
    Leave(String),
}

/// The decision, from F alone (`bko-holt ovl-origin` gathers F).
pub fn decide(f: &Facts<'_>) -> Verdict {
    let Some(origin) = f.origin else {
        return Verdict::Absent;
    };
    if origin.is_empty() {
        // "Copied up, origin unknown": the kernel treats it as none.
        return Verdict::Absent;
    }
    let fb = match parse(origin) {
        Ok(fb) => fb,
        Err(e) => return Verdict::Leave(format!("it isn't a file handle overlayfs writes ({e})")),
    };
    if fb.flags != cpu_endian() {
        return Verdict::Leave(format!(
            "its flags are {:#04x}, not a lower handle's on this CPU ({:#04x})",
            fb.flags,
            cpu_endian()
        ));
    }
    let null = fb.uuid == [0u8; 16];
    let uuid = if null { Some([0u8; 16]) } else { f.lower_uuid };
    let want = uuid.and_then(|u| {
        encode(&Fb {
            flags: cpu_endian(),
            uuid: u,
            handle: f.lower.clone(),
        })
    });
    if want.as_deref() == Some(origin) {
        return Verdict::Current;
    }
    let want = want.filter(|_| null || f.lower_uuid == Some(fb.uuid));
    let Some(src) = f.source else {
        return Verdict::Leave(
            "the dump doesn't record the handle the source's lower root had (a dump from before bko-holt recorded it), so it can't be told that this names it".into(),
        );
    };
    if fb.handle != *src {
        return Verdict::Leave(format!(
            "it names handle {}, not the source's lower root ({})",
            fb.handle.text(),
            src.text()
        ));
    }
    if !null && Some(fb.uuid) != f.source_uuid {
        return Verdict::Leave(format!(
            "it names the filesystem {}, not the source lower's ({})",
            crate::bytes::uuid(&fb.uuid),
            f.source_uuid
                .map_or_else(|| "not in the dump".into(), |u| crate::bytes::uuid(&u))
        ));
    }
    match (want, uuid) {
        (Some(w), _) => Verdict::Rewrite(w),
        (None, None) => {
            Verdict::Leave("the restored lower filesystem's UUID (s_uuid) couldn't be read".into())
        }
        // load keeps each filesystem's UUID, so the restored lower's is the
        // source's; another one (a btrfs mounted with a temporary fsid, a
        // filesystem made anew) isn't what the kernel will compare at boot.
        (None, Some(u)) if u != fb.uuid => Verdict::Leave(format!(
            "the restored lower filesystem's UUID (s_uuid) is {}, not the source's {} that the origin names (a btrfs mounted with a temporary fsid?)",
            crate::bytes::uuid(&u),
            crate::bytes::uuid(&fb.uuid)
        )),
        (None, Some(_)) => {
            Verdict::Leave("the restored lower root's handle is too long for overlayfs".into())
        }
    }
}

/// What the kernel makes of `open_by_handle_at`'s try of a copied-up entry's
/// origin on the restored lower.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decoded {
    /// It names this inode (`st_dev`, `st_ino`), of this type.
    Inode(u64, u64, Kind),
    /// It names none (ESTALE: no inode with that number and generation; or
    /// ENOENT): overlayfs's "origin unknown".
    Stale,
    /// It couldn't be tried (why).
    Failed(String),
}

/// What a copied-up non-directory's origin means on the restored lower.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryVerdict {
    /// overlayfs doesn't try it on this lower: not a handle it reads, another
    /// CPU's endianness, or another filesystem's UUID.
    NotTried,
    /// It decodes to nothing, or to an inode of another type than the
    /// entry's: "origin unknown", as the kernel takes it.
    Unknown,
    /// It decodes to the lower's own file at the entry's path.
    Own,
    /// It decodes to another inode; `lower_file`: whether the lower has a
    /// file at the entry's path at all.
    Other { lower_file: bool },
    /// It couldn't be told (why).
    Unchecked(String),
}

/// The handle overlayfs would decode on a lower whose `s_uuid` is
/// `LOWER_UUID` (None: not read) from a non-directory's ORIGIN; None when it
/// wouldn't try (`ovl_check_fb_len`; `ovl_decode_real_fh`'s UUID check).
/// The stored UUID must be the lower's `s_uuid`: `ovl_decode_real_fh` wants
/// it whenever `ovl_origin_uuid()` (any `uuid=` but `off`), and SteamOS's
/// `/etc` overlay can't be `uuid=off` (its upper, var, and lower, the
/// rootfs, are two filesystems: "requires a single fs"), so a null UUID is
/// never decoded there: "origin unknown", as bs1-manifest's
/// `ovl_names_nothing` has it.  Any UUID is tried when the lower's isn't
/// known: a warning too many rather than one too few.
pub fn tried_handle(origin: &[u8], lower_uuid: Option<[u8; 16]>) -> Option<Handle> {
    let fb = parse(origin).ok()?;
    if fb.flags & FLAG_ANY_ENDIAN == 0 && fb.flags & FLAG_BIG_ENDIAN != cpu_endian() {
        return None;
    }
    if lower_uuid.is_some_and(|u| u != fb.uuid) {
        return None;
    }
    Some(fb.handle)
}

/// The verdict on an entry whose origin the kernel tries (`tried_handle`),
/// from what it decoded to and the (`st_dev`, `st_ino`) of the lower's file
/// at the entry's path, without following a link (None: there is none).
/// UPPER is the entry's own type, None for a whiteout (`Entry::whiteout`):
/// `ovl_check_origin_fh` returns ESTALE, so no origin, for an inode of
/// another type than the upper's (`inode_wrong_type`), and doesn't compare
/// a whiteout's; as bs1-manifest's `ovl_names_nothing` has it.
pub fn judge_entry(d: &Decoded, at_path: Option<(u64, u64)>, upper: Option<Kind>) -> EntryVerdict {
    match d {
        Decoded::Stale => EntryVerdict::Unknown,
        Decoded::Failed(e) => EntryVerdict::Unchecked(e.clone()),
        Decoded::Inode(_, _, k) if upper.is_some_and(|u| u != *k) => EntryVerdict::Unknown,
        Decoded::Inode(dev, ino, _) if at_path == Some((*dev, *ino)) => EntryVerdict::Own,
        Decoded::Inode(..) => EntryVerdict::Other {
            lower_file: at_path.is_some(),
        },
    }
}

/// An xattr reader: PATH's NAME (None: it has none), not following a link.
pub type XattrGet<'a> = dyn Fn(&Path, &CStr) -> io::Result<Option<Vec<u8>>> + 'a;

/// A file's type, as copy-up keeps it (a metacopy file is a regular one):
/// each of `S_IFMT`'s own, as bs1-manifest compares them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Link,
    Fifo,
    Char,
    Block,
    Socket,
    Other,
}

impl Kind {
    pub fn of(ft: std::fs::FileType) -> Self {
        use std::os::unix::fs::FileTypeExt;
        if ft.is_dir() {
            Self::Dir
        } else if ft.is_file() {
            Self::File
        } else if ft.is_symlink() {
            Self::Link
        } else if ft.is_fifo() {
            Self::Fifo
        } else if ft.is_char_device() {
            Self::Char
        } else if ft.is_block_device() {
            Self::Block
        } else if ft.is_socket() {
            Self::Socket
        } else {
            Self::Other
        }
    }

    pub const fn word(self) -> &'static str {
        match self {
            Self::Dir => "a directory",
            Self::File => "a regular file",
            Self::Link => "a symbolic link",
            Self::Fifo => "a named pipe",
            Self::Char => "a character device",
            Self::Block => "a block device",
            Self::Socket => "a socket",
            Self::Other => "a special file",
        }
    }
}

/// An entry in an upper dir with an origin of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its path below the upper root.
    pub rel: PathBuf,
    pub origin: Vec<u8>,
    /// Whether it is a metacopy file (`trusted.overlay.metacopy`).
    pub metacopy: bool,
    pub kind: Kind,
    /// Whether it is a whiteout (a character device 0/0, `ovl_is_whiteout`).
    pub whiteout: bool,
    /// The path below the lower root overlayfs looks it up at
    /// (`lower_path`); None: it has none (an opaque directory on the way, or
    /// a redirect the kernel refuses).
    pub lower: Option<PathBuf>,
    /// (`st_dev`, `st_ino`) of the upper inode: hard links share it.
    pub id: (u64, u64),
}

/// Whether C is a name the kernel looks up in a redirect: not empty, not
/// `.` or `..`, no `/` or NUL.
fn valid_name(c: &[u8]) -> bool {
    !c.is_empty() && c != b"." && c != b".." && !c.contains(&b'/') && !c.contains(&0)
}

/// The path below the lower root that overlayfs looks an upper entry named
/// NAME up at (`ovl_lookup`), in a directory whose own is PARENT (None: it
/// has none), the entry's `trusted.overlay.redirect` being REDIRECT (None:
/// none): an absolute redirect is a path from the lower root (whatever the
/// parent's), a relative one a name in the parent's lower directory, and
/// one the kernel refuses (`ovl_get_redirect_xattr`: an empty component, a
/// `/` in a relative one) gives none.
pub fn lower_path(parent: Option<&Path>, name: &OsStr, redirect: Option<&[u8]>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let Some(r) = redirect else {
        return parent.map(|p| p.join(name));
    };
    if let Some(abs) = r.strip_prefix(b"/") {
        let parts: Vec<&[u8]> = abs.split(|b| *b == b'/').collect();
        if parts.iter().any(|c| !valid_name(c)) {
            return None;
        }
        return Some(parts.iter().map(|c| OsStr::from_bytes(c)).collect());
    }
    if !valid_name(r) {
        return None;
    }
    parent.map(|p| p.join(OsStr::from_bytes(r)))
}

/// The entries below UPPER that have a non-empty origin, directories too
/// (read by GET, PATH and NAME), sorted, each with its lower path
/// (`lower_path`, from the redirects and opaque marks on the way), with the
/// walk's errors: links aren't followed, and an entry on another filesystem
/// than UPPER's (a mount point below it, which `lstat` and `lgetxattr` see
/// as the mounted filesystem's root) is neither read nor entered, so it
/// never becomes an entry that load would write to.  dump walks a live
/// upper: an entry that vanished since its directory was read (ENOENT on
/// its `lstat`, an xattr or its own `read_dir`) is no entry and no error.
/// ENOENT on UPPER itself is one, whenever it comes.
fn upper_entries(upper: &Path, get: &XattrGet<'_>) -> (Vec<Entry>, Vec<String>) {
    use std::os::unix::fs::MetadataExt;
    let (mut out, mut errs) = (Vec::new(), Vec::new());
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    let mut vanished = false;
    let dev = match std::fs::symlink_metadata(upper) {
        Ok(m) => m.dev(),
        Err(e) => return (out, vec![format!("{}: {e}", upper.display())]),
    };
    // Each directory still to read, with its lower path.
    let mut todo = vec![(PathBuf::new(), Some(PathBuf::new()))];
    while let Some((rel, lower)) = todo.pop() {
        let dir = upper.join(&rel);
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if gone(&e) && !rel.as_os_str().is_empty() => {
                vanished = true;
                continue;
            }
            Err(e) => {
                errs.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        for de in rd {
            let de = match de {
                Ok(de) => de,
                Err(e) => {
                    errs.push(format!("{}: {e}", dir.display()));
                    continue;
                }
            };
            let (p, r) = (de.path(), rel.join(de.file_name()));
            let md = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) if gone(&e) => {
                    vanished = true;
                    continue;
                }
                Err(e) => {
                    errs.push(format!("{}: {e}", p.display()));
                    continue;
                }
            };
            // Also skips a btrfs subvolume inside the upper (its own
            // st_dev, though the same filesystem): SteamOS's upper is on
            // var, ext4, which has none, and bs1-manifest skips the same
            // (ovl_entry_mark, ovl_links), so the two agree.
            if md.dev() != dev {
                continue;
            }
            let kind = Kind::of(md.file_type());
            let enter = kind == Kind::Dir;
            let origin = match get(&p, XATTR_C) {
                Ok(v) => v.filter(|v| !v.is_empty()),
                Err(e) if gone(&e) => {
                    vanished = true;
                    continue;
                }
                Err(e) => {
                    errs.push(format!("{}: {XATTR}: {e}", p.display()));
                    None
                }
            };
            if origin.is_none() && !enter {
                continue;
            }
            let mut own = match get(&p, REDIRECT_C) {
                Ok(rd) => lower_path(lower.as_deref(), &de.file_name(), rd.as_deref()),
                Err(e) if gone(&e) => {
                    vanished = true;
                    continue;
                }
                Err(e) => {
                    errs.push(format!("{}: trusted.overlay.redirect: {e}", p.display()));
                    None
                }
            };
            if kind == Kind::Dir {
                match get(&p, OPAQUE_C) {
                    Ok(Some(v)) if v == b"y" => own = None,
                    Ok(_) => {}
                    Err(e) if gone(&e) => {
                        vanished = true;
                        continue;
                    }
                    Err(e) => {
                        errs.push(format!("{}: trusted.overlay.opaque: {e}", p.display()));
                        own = None;
                    }
                }
            }
            if let Some(v) = origin {
                out.push(Entry {
                    rel: r.clone(),
                    origin: v,
                    metacopy: kind != Kind::Dir && matches!(get(&p, METACOPY_C), Ok(Some(_))),
                    kind,
                    whiteout: kind == Kind::Char && md.rdev() == 0,
                    lower: own.clone(),
                    id: (md.dev(), md.ino()),
                });
            }
            if enter {
                todo.push((r, own));
            }
        }
    }
    // The entries may have vanished with UPPER itself.
    if vanished {
        if let Err(e) = std::fs::symlink_metadata(upper) {
            errs.push(format!("{}: {e}", upper.display()));
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    (out, errs)
}

/// What dump records of an upper entry whose origin it paired with the
/// source lower (`pair`): `slots[].etc_origins`' items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    /// The entry's path below the upper root.
    pub path: PathBuf,
    /// Its lower path (`lower_path`), whose file's handle the origin was.
    pub lower: PathBuf,
    /// The origin's bytes, as the source had them.
    pub origin: Vec<u8>,
}

/// A path's JSON field: KEY with the path as a string when it is UTF-8,
/// else `KEY_hex` with its bytes in hex (a file name is any bytes but `/`
/// and NUL; JSON's strings are Unicode).  Either form is plain ASCII or
/// JSON-escaped text on one line, so load's plan carries it in a heredoc.
fn path_field(o: crate::json::Obj, key: &str, p: &Path) -> crate::json::Obj {
    use std::os::unix::ffi::OsStrExt;
    match p.to_str() {
        Some(s) => o.set(key, s),
        None => o.set(
            &format!("{key}_hex"),
            crate::bytes::hex(p.as_os_str().as_bytes()),
        ),
    }
}

/// `path_field`'s form back from V: exactly one of KEY and `KEY_hex`, a
/// plain relative path (no empty, `.` or `..` component, no NUL); None
/// otherwise.
fn path_from(v: &crate::json::Value, key: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let s = v.get(key).map(crate::json::Value::as_str);
    let h = v.get(&format!("{key}_hex")).map(crate::json::Value::as_str);
    let b: Vec<u8> = match (s, h) {
        (Some(Some(s)), None) => s.as_bytes().to_vec(),
        (None, Some(Some(h))) => unhex(h)?,
        _ => return None,
    };
    let plain = !b.is_empty()
        && !b.contains(&0)
        && b.split(|c| *c == b'/')
            .all(|c| !c.is_empty() && c != b"." && c != b"..");
    plain.then(|| PathBuf::from(OsStr::from_bytes(&b)))
}

impl Paired {
    /// `{"path", "lower", "origin"}`; a path that isn't UTF-8 as
    /// `path_hex` or `lower_hex` instead (`path_field`), the origin in hex.
    pub fn json(&self) -> crate::json::Value {
        let o = path_field(crate::json::Obj::new(), "path", &self.path);
        path_field(o, "lower", &self.lower)
            .set("origin", crate::bytes::hex(&self.origin))
            .build()
    }

    /// `json`'s form back; None for anything else (a path that isn't plain
    /// and relative too, or an origin that isn't an `ovl_fb`).
    pub fn from_json(v: &crate::json::Value) -> Option<Self> {
        let (path, lower) = (path_from(v, "path")?, path_from(v, "lower")?);
        let origin = unhex(v.get("origin").and_then(crate::json::Value::as_str)?)?;
        parse(&origin).is_ok().then_some(Self {
            path,
            lower,
            origin,
        })
    }
}

/// Why dump left an upper entry with an origin unpaired (`pair`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It has no lower path (`lower_path`: an opaque directory on the way,
    /// or a redirect the kernel refuses).
    NoLowerPath,
    /// Its value isn't an `ovl_fb` as the kernel writes it (`parse`).
    NotOvlFb,
    /// Its flags aren't a lower handle's on this CPU.
    OtherFlags,
    /// Its UUID is neither the lower's nor `uuid=off`'s zeros.
    OtherUuid,
    /// The source lower has no file at its lower path.
    NoLowerFile,
    /// The lower file there has another handle.
    OtherFile,
    /// The lower file there has its handle but is of another type.
    OtherKind,
    /// The lower file couldn't be looked up (an error, in the dump's
    /// warning).
    LookupFailed,
}

impl Why {
    /// The reason code in `etc_origins_seen_unpaired`.
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoLowerPath => "no-lower-path",
            Self::NotOvlFb => "not-ovl-fb",
            Self::OtherFlags => "other-flags",
            Self::OtherUuid => "other-uuid",
            Self::NoLowerFile => "no-lower-file",
            Self::OtherFile => "other-file",
            Self::OtherKind => "other-type",
            Self::LookupFailed => "lookup-failed",
        }
    }
}

/// An upper entry with an origin that dump saw and didn't pair (`pair`):
/// `slots[].etc_origins_seen_unpaired`' items.  bs1-manifest tells these
/// (the dump saw them, so load is right to leave them) from entries the
/// dump never saw (copied up after it read the upper).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpaired {
    /// The entry's path below the upper root.
    pub path: PathBuf,
    pub why: Why,
}

impl Unpaired {
    /// `{"path", "why"}`; a path that isn't UTF-8 as `path_hex` instead
    /// (`path_field`), as in `Paired::json`.
    pub fn json(&self) -> crate::json::Value {
        path_field(crate::json::Obj::new(), "path", &self.path)
            .set("why", self.why.code())
            .build()
    }
}

/// A lower file looked up at a path (`lower_lookup`): its handle, type and
/// (`st_dev`, `st_ino`); None: there is none.
pub type Found = Option<(Handle, Kind, (u64, u64))>;

/// dump's pairing: of ENTRIES (`upper_entries`), those whose origin is, as
/// overlayfs writes it (`ovl_encode_real_fh`: a lower handle's flags on this
/// CPU, the lower's UUID, one of UUIDS, or `uuid=off`'s zeros), the handle
/// of the source lower's file at the entry's lower path (LOOKUP), of the
/// entry's own type: what load may rewrite (`decide_entry`).  With every
/// other entry, and why it was left (`Unpaired`), and the lookups' errors.
/// A path that isn't UTF-8 is paired too (`Paired::json` writes it in hex).
pub fn pair(
    entries: &[Entry],
    lookup: &dyn Fn(&Path) -> io::Result<Found>,
    uuids: &[[u8; 16]],
) -> (Vec<Paired>, Vec<Unpaired>, Vec<String>) {
    let (mut out, mut left, mut errs) = (Vec::new(), Vec::new(), Vec::new());
    for e in entries {
        let mut leave = |why| {
            left.push(Unpaired {
                path: e.rel.clone(),
                why,
            });
        };
        let Some(lp) = &e.lower else {
            leave(Why::NoLowerPath);
            continue;
        };
        let Ok(fb) = parse(&e.origin) else {
            leave(Why::NotOvlFb);
            continue;
        };
        if fb.flags != cpu_endian() {
            leave(Why::OtherFlags);
            continue;
        }
        if !(fb.uuid == [0u8; 16] || uuids.contains(&fb.uuid)) {
            leave(Why::OtherUuid);
            continue;
        }
        match lookup(lp) {
            Ok(Some((h, k, _))) if h == fb.handle && k == e.kind => out.push(Paired {
                path: e.rel.clone(),
                lower: lp.clone(),
                origin: e.origin.clone(),
            }),
            Ok(Some((h, _, _))) if h == fb.handle => leave(Why::OtherKind),
            Ok(Some(_)) => leave(Why::OtherFile),
            Ok(None) => leave(Why::NoLowerFile),
            Err(err) => {
                errs.push(format!("{}: {err}", lp.display()));
                leave(Why::LookupFailed);
            }
        }
    }
    (out, left, errs)
}

/// load's decision on an upper entry E that dump paired (REC), FOUND being
/// the restored lower's file at REC's lower path and `LOWER_UUID` the
/// restored lower's `s_uuid` (None: not read).  `Rewrite` gives the bytes
/// the kernel's copy-up from that file writes (`ovl_encode_real_fh`): this
/// CPU's flags, the source value's choice of UUID (zeros stay zeros, else
/// the restored `s_uuid`, which must be the source's), the restored file's
/// handle.  `Absent` isn't given (E has an origin).
pub fn decide_entry(
    e: &Entry,
    rec: &Paired,
    found: &Found,
    lower_uuid: Option<[u8; 16]>,
) -> Verdict {
    let fb = match parse(&rec.origin) {
        Ok(fb) if fb.flags == cpu_endian() => fb,
        _ => {
            return Verdict::Leave(
                "the dump's value for it isn't a lower handle overlayfs writes on this CPU".into(),
            );
        }
    };
    if e.lower.as_deref() != Some(rec.lower.as_path()) {
        return Verdict::Leave(format!(
            "its lower path is {} as restored, not {} as the dump paired it (its trusted.overlay.redirect or an opaque directory on the way differs)",
            e.lower
                .as_ref()
                .map_or_else(|| "none".into(), |p| p.display().to_string()),
            rec.lower.display()
        ));
    }
    let Some((h, k, _)) = found else {
        return Verdict::Leave(format!(
            "the restored lower has no {} (reached without a symbolic link), the file the source's value named",
            rec.lower.display()
        ));
    };
    if *k != e.kind {
        return Verdict::Leave(format!(
            "the restored lower's {} is {}, the entry {}",
            rec.lower.display(),
            k.word(),
            e.kind.word()
        ));
    }
    let null = fb.uuid == [0u8; 16];
    let uuid = if null {
        [0u8; 16]
    } else {
        match lower_uuid {
            Some(u) if u == fb.uuid => u,
            Some(u) => {
                return Verdict::Leave(format!(
                    "the restored lower filesystem's UUID (s_uuid) is {}, not the source's {} that the origin names",
                    crate::bytes::uuid(&u),
                    crate::bytes::uuid(&fb.uuid)
                ));
            }
            None => {
                return Verdict::Leave(
                    "the restored lower filesystem's UUID (s_uuid) couldn't be read".into(),
                );
            }
        }
    };
    let Some(want) = encode(&Fb {
        flags: cpu_endian(),
        uuid,
        handle: h.clone(),
    }) else {
        return Verdict::Leave("the restored lower file's handle is too long for overlayfs".into());
    };
    if e.origin == want {
        return Verdict::Current;
    }
    if e.origin != rec.origin {
        return Verdict::Leave(
            "its value isn't the one the dump paired (it changed after the dump)".into(),
        );
    }
    Verdict::Rewrite(want)
}

/// `bko-holt ovl-origin`'s arguments.
#[derive(Debug, Default, PartialEq)]
struct Args {
    source: Option<Handle>,
    source_uuid: Option<[u8; 16]>,
    what: Option<String>,
    /// --entries: the dump's `slots[].etc_origins` (a JSON array of
    /// `Paired::json`) in this file, `-` for stdin.
    entries: Option<String>,
    /// --upper-absent: the dump saw that there was no UPPER
    /// (`slots[].etc_origins_upper_absent`).
    upper_absent: bool,
    upper: String,
    lower: String,
}

const USAGE: &str = "usage: bko-holt ovl-origin [--source TYPE:HEX] [--source-uuid UUID] [--entries FILE|-] [--upper-absent] [--what TEXT] UPPER LOWER";

/// ARGS read, or what is wrong with them.
fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut pos = Vec::new();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        if x == "--upper-absent" {
            a.upper_absent = true;
            continue;
        }
        if !matches!(
            x.as_str(),
            "--source" | "--source-uuid" | "--what" | "--entries"
        ) {
            pos.push(x.clone());
            continue;
        }
        let v = it.next().ok_or_else(|| USAGE.to_string())?;
        match x.as_str() {
            "--source" => {
                a.source = Some(
                    Handle::parse_text(v)
                        .ok_or_else(|| format!("--source {v:?} isn't TYPE:HEX"))?,
                );
            }
            "--source-uuid" => {
                a.source_uuid =
                    Some(uuid_bytes(v).ok_or_else(|| format!("--source-uuid {v:?} isn't a UUID"))?);
            }
            "--entries" => a.entries = Some(v.clone()),
            _ => a.what = Some(v.clone()),
        }
    }
    let [upper, lower] = <[String; 2]>::try_from(pos).map_err(|_| USAGE.to_string())?;
    a.upper = upper;
    a.lower = lower;
    Ok(a)
}

/// The dump's pairs (`Paired`) in TEXT, a JSON array, by upper path, with
/// what of it couldn't be read (those items are left out: their entries are
/// left as they are).
fn read_pairs(text: &str) -> (std::collections::BTreeMap<PathBuf, Paired>, Vec<String>) {
    let (mut out, mut bad) = (std::collections::BTreeMap::new(), Vec::new());
    match crate::json::parse(text) {
        Ok(v) => match v.as_array() {
            Some(items) => {
                for it in items {
                    match Paired::from_json(it) {
                        Some(p) => {
                            out.insert(p.path.clone(), p);
                        }
                        None => bad.push(it.compact()),
                    }
                }
            }
            None => bad.push("not a JSON array".into()),
        },
        Err(e) => bad.push(format!("not JSON: {e:?}")),
    }
    (out, bad)
}

/// `bko-holt ovl-origin [--source TYPE:HEX] [--source-uuid UUID] [--entries
/// FILE|-] [--upper-absent] [--what TEXT] UPPER LOWER`: UPPER's origin decided (`decide`)
/// and, if so, rewritten to name LOWER, with `lsetxattr(2)`
/// (`XATTR_REPLACE`); then the copied-up entries below UPPER that the dump
/// paired (--entries, its `slots[].etc_origins`) rewritten as
/// `decide_entry` says, and the other non-directories whose origins decode
/// on LOWER to another inode than their own lower file named in warnings,
/// and left as they are (`entries_step`).  Nothing else of UPPER changes
/// but the ctimes of what is rewritten.  UPPER and LOWER must be
/// directories with no symbolic link on their way (the restored tree's
/// links are never followed out of it); a missing UPPER is nothing to do
/// when the dump saw none either (--upper-absent: a slot that never booted),
/// and a warning otherwise (`no_upper`); LOWER is read beneath anything
/// mounted over it (`open_lower`).  Prints what it did; a value left as it
/// was, or a write that failed, is a warning (stderr, exit status 0: the
/// boot stage's other steps still run).  Exit status 2 for bad arguments.
pub fn main(args: &[String]) -> u8 {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("bko-holt ovl-origin: {e}");
            return 2;
        }
    };
    let what = a.what.as_deref().unwrap_or("the overlay");
    let pairs = a.entries.as_deref().and_then(|f| {
        let text = if f == "-" {
            let mut s = String::new();
            io::Read::read_to_string(&mut io::stdin(), &mut s).map(|_| s)
        } else {
            std::fs::read_to_string(f)
        };
        match text {
            Ok(t) => {
                let (p, bad) = read_pairs(&t);
                if let Some(first) = bad.first() {
                    eprintln!(
                        "bko-holt ovl-origin: warning: {what}: {} of the dump's paired entries (--entries {f}) couldn't be read (first: {first}); their {XATTR} are left as they are",
                        bad.len()
                    );
                }
                Some(p)
            }
            Err(e) => {
                eprintln!(
                    "bko-holt ovl-origin: warning: {what}: --entries {f}: {e}: no copied-up entry's {XATTR} is rewritten, they are only checked"
                );
                None
            }
        }
    });
    run(&a, pairs.as_ref())
}

/// `main`'s work, the dump's pairs being PAIRS (None: none given).
fn run(a: &Args, pairs: Option<&std::collections::BTreeMap<PathBuf, Paired>>) -> u8 {
    let (upper, lower) = (a.upper.as_str(), a.lower.as_str());
    let what = a.what.as_deref().unwrap_or("the overlay");
    let leave = |why: &str| {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: {XATTR} on {upper} left as the source had it: {why}; with the inodes index on (index=on, or no index= option and a kernel with CONFIG_OVERLAY_FS_INDEX=y) the mount then fails with ESTALE (\"failed to verify upper root origin\"): remove the xattr (setfattr -x {XATTR} {upper}) and the kernel writes the right one"
        );
    };
    if std::fs::symlink_metadata(upper).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        match no_upper(what, upper, a.upper_absent, pairs) {
            Ok(said) => println!("{said}"),
            Err(warning) => eprintln!("{warning}"),
        }
        return 0;
    }
    for p in [upper, lower] {
        match plain_dir(Path::new(p)) {
            Ok(true) => {}
            Ok(false) => {
                leave(&format!(
                    "{p} isn't a directory reached without a symbolic link"
                ));
                return 0;
            }
            Err(e) => {
                leave(&format!("{p}: {e}"));
                return 0;
            }
        }
    }
    let root = get_xattr(Path::new(upper));
    let (entries, errs) = upper_entries(Path::new(upper), &get_xattr_named);
    if let Some(first) = errs.first() {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: {} entries below {upper} couldn't be read for their {XATTR} or lower path (first: {first}); those aren't rewritten or checked",
            errs.len()
        );
    }
    if let Some(m) = pairs {
        missing_pairs(what, upper, &entries, m);
    }
    let origin = match root {
        Ok(None) => {
            println!(
                "ovl-origin: {what}: {upper} has no {XATTR}: nothing to do (the kernel writes it)"
            );
            None
        }
        Ok(Some(v)) => Some(v),
        Err(e) => {
            leave(&format!("it couldn't be read: {e}"));
            None
        }
    };
    if origin.is_none() && entries.is_empty() {
        return 0;
    }
    let lfd = match open_lower(Path::new(lower)) {
        Ok(fd) => fd,
        Err(e) => {
            let why = format!(
                "the restored lower {lower} couldn't be opened beneath what is mounted over it: {e}"
            );
            if origin.is_some() {
                leave(&why);
            }
            if !entries.is_empty() {
                eprintln!(
                    "bko-holt ovl-origin: warning: {what}: the {XATTR} of {} copied-up entries below {upper} are left as they are, unchecked: {why}",
                    entries.len()
                );
            }
            return 0;
        }
    };
    let lower_uuid = fs_uuid_fd(&lfd).ok();
    if let Some(origin) = origin {
        root_origin(a, what, &origin, &lfd, lower_uuid, &leave);
    }
    entries_step(
        &Place {
            what,
            upper,
            lower,
            lfd: &lfd,
            lower_uuid,
        },
        &entries,
        pairs,
    );
    0
}

/// What to say of an UPPER that isn't there: nothing to do (Ok) when the
/// dump saw none either (ABSENT, and no PAIRS), as for a slot that never
/// booted, whose first mount makes the upper and its origin; otherwise that
/// it is missing as restored (Err, a warning), with what the dump paired in
/// it (PAIRS).
fn no_upper(
    what: &str,
    upper: &str,
    absent: bool,
    pairs: Option<&std::collections::BTreeMap<PathBuf, Paired>>,
) -> Result<String, String> {
    let why = match pairs.and_then(|m| Some((m.len(), m.keys().next()?))) {
        None if absent => {
            return Ok(format!(
                "ovl-origin: {what}: there is no {upper}, as when the dump was made: nothing to do (the kernel writes its {XATTR} once there is one)"
            ));
        }
        None => "the dump doesn't say that there was none".to_string(),
        Some((n, first)) => format!(
            "the dump paired {n} copied-up entries in it (first: {})",
            first.display()
        ),
    };
    Err(format!(
        "bko-holt ovl-origin: warning: {what}: there is no {upper} as restored, and {why}: the upper was lost, or its var isn't mounted there; nothing is rewritten, and if it was lost, what it changed in /etc isn't in the restored tree"
    ))
}

/// The dump's pairs (PAIRS) whose upper entry isn't among ENTRIES as
/// restored (gone, no origin, or unreadable): one warning line, with the
/// count and the first few paths (`missing_of`).
fn missing_pairs(
    what: &str,
    upper: &str,
    entries: &[Entry],
    pairs: &std::collections::BTreeMap<PathBuf, Paired>,
) {
    let missing = missing_of(entries, pairs);
    if let Some(first) = missing.first() {
        let more = if missing.len() > 1 {
            format!(
                ", {}",
                missing[1..]
                    .iter()
                    .take(4)
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: {} of the dump's {} paired entries aren't below {upper} with a {XATTR} as restored, so nothing is rewritten there: {}{more}{}",
            missing.len(),
            pairs.len(),
            first.display(),
            if missing.len() > 5 { ", ..." } else { "" }
        );
    }
}

/// The paths of PAIRS that no entry of ENTRIES has, in order.
fn missing_of<'a>(
    entries: &[Entry],
    pairs: &'a std::collections::BTreeMap<PathBuf, Paired>,
) -> Vec<&'a PathBuf> {
    let have: std::collections::BTreeSet<&Path> = entries.iter().map(|e| e.rel.as_path()).collect();
    pairs
        .keys()
        .filter(|k| !have.contains(k.as_path()))
        .collect()
}

/// `main`'s step for UPPER's own ORIGIN, the restored lower open as LFD.
fn root_origin(
    a: &Args,
    what: &str,
    origin: &[u8],
    lfd: &std::os::fd::OwnedFd,
    lower_uuid: Option<[u8; 16]>,
    leave: &dyn Fn(&str),
) {
    let (upper, lower) = (a.upper.as_str(), a.lower.as_str());
    let lower_h = match fd_handle(lfd) {
        Ok(h) => h,
        Err(e) => {
            leave(&format!(
                "the restored lower root's handle couldn't be read: {e}"
            ));
            return;
        }
    };
    match decide(&Facts {
        origin: Some(origin),
        source: a.source.as_ref(),
        source_uuid: a.source_uuid,
        lower: &lower_h,
        lower_uuid,
    }) {
        Verdict::Absent => println!(
            "ovl-origin: {what}: {upper}'s {XATTR} is empty: nothing to do (the kernel writes it)"
        ),
        Verdict::Current => println!(
            "ovl-origin: {what}: {XATTR} on {upper} already names {lower} (handle {})",
            lower_h.text()
        ),
        Verdict::Leave(why) => leave(&why),
        Verdict::Rewrite(b) => match set_xattr(Path::new(upper), &b) {
            Err(e) => leave(&format!(
                "writing the restored lower's handle ({}) failed: {e}",
                crate::bytes::hex(&b)
            )),
            Ok(()) => println!(
                "ovl-origin: {what}: {XATTR} on {upper} rewritten to name {lower} as restored (handle {}, the source's {}): {} -> {}",
                lower_h.text(),
                a.source.as_ref().map_or_else(String::new, Handle::text),
                crate::bytes::hex(origin),
                crate::bytes::hex(&b)
            ),
        },
    }
}

/// Where `entries_step` works: the overlay's words, the upper and lower
/// roots, the restored lower open beneath mounts and its `s_uuid`.
struct Place<'a> {
    what: &'a str,
    upper: &'a str,
    lower: &'a str,
    lfd: &'a std::os::fd::OwnedFd,
    lower_uuid: Option<[u8; 16]>,
}

/// The verdicts on the entries the dump paired (VERDICTS, by index into
/// ENTRIES; None: not paired), made to agree on each upper inode: an inode
/// is rewritten, through one name, only when every paired name of it says
/// `Rewrite` or `Current` with one value (hard links of a copied-up file,
/// `trusted.overlay.nlink`); otherwise each `Rewrite` among them becomes a
/// `Leave`.  Gives, by index, whether that entry is the one to write.
fn agree_on_inodes(entries: &[Entry], verdicts: &mut [Option<Verdict>]) -> Vec<bool> {
    use std::collections::BTreeMap;
    let mut by_id: BTreeMap<(u64, u64), Vec<usize>> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if verdicts[i].is_some() {
            by_id.entry(e.id).or_default().push(i);
        }
    }
    let mut write = vec![false; entries.len()];
    for idx in by_id.values() {
        let vals: Vec<Option<&[u8]>> = idx
            .iter()
            .map(|i| match &verdicts[*i] {
                Some(Verdict::Rewrite(w)) => Some(w.as_slice()),
                Some(Verdict::Current) => Some(entries[*i].origin.as_slice()),
                _ => None,
            })
            .collect();
        let agree = vals.iter().all(|v| v.is_some() && *v == vals[0]);
        let first = idx
            .iter()
            .copied()
            .find(|i| matches!(verdicts[*i], Some(Verdict::Rewrite(_))));
        if agree {
            if let Some(f) = first {
                write[f] = true;
            }
            continue;
        }
        let names: Vec<String> = idx
            .iter()
            .map(|i| entries[*i].rel.display().to_string())
            .collect();
        for i in idx {
            if matches!(verdicts[*i], Some(Verdict::Rewrite(_))) {
                verdicts[*i] = Some(Verdict::Leave(format!(
                    "it is one inode with {} (hard links), and those don't all name one restored lower file as the dump paired them",
                    names.join(", ")
                )));
            }
        }
    }
    write
}

/// What became of a paired name (`apply`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Applied {
    /// Its inode's value written through this name (the new bytes).
    Rewritten(Vec<u8>),
    /// Already the restored file's handle, or another name of an inode
    /// written through that one.
    Current,
    /// Left as the source had it (why).
    Left(String),
    /// Its inode's write failed (the error; every paired name of it).
    Failed(String),
}

/// The paired names' verdicts (VERDICTS, made to agree by
/// `agree_on_inodes`, WRITE its answer) carried out with SET (a name's path
/// below the upper and the bytes): each inode written once.  Gives, by
/// index, what became of each paired name (None: not paired), and the upper
/// inodes that hold the restored files' handles now (a paired name
/// `Current`, or a write that worked): their other names, paired or not,
/// are those inodes too, so they are neither tried on the restored lower
/// nor warned of.
fn apply(
    entries: &[Entry],
    verdicts: &[Option<Verdict>],
    write: &[bool],
    set: &mut dyn FnMut(&Entry, &[u8]) -> io::Result<()>,
) -> (Vec<Option<Applied>>, std::collections::BTreeSet<(u64, u64)>) {
    use std::collections::{BTreeMap, BTreeSet};
    // Each inode's write, through its one name.
    let mut wrote: BTreeMap<(u64, u64), Result<(), String>> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if let (Some(Verdict::Rewrite(w)), true) = (&verdicts[i], write[i]) {
            wrote.insert(e.id, set(e, w).map_err(|err| err.to_string()));
        }
    }
    let mut done: BTreeSet<(u64, u64)> = wrote
        .iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(id, _)| *id)
        .collect();
    let out = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Some(match verdicts[i].as_ref()? {
                Verdict::Rewrite(w) => match wrote.get(&e.id) {
                    Some(Ok(())) if write[i] => Applied::Rewritten(w.clone()),
                    Some(Ok(())) => Applied::Current,
                    Some(Err(err)) => Applied::Failed(err.clone()),
                    // agree_on_inodes leaves no Rewrite unwritten; were one
                    // left, it would be the source's value still.
                    None => Applied::Left("its inode wasn't written".into()),
                },
                Verdict::Current => {
                    done.insert(e.id);
                    Applied::Current
                }
                Verdict::Leave(why) => Applied::Left(why.clone()),
                Verdict::Absent => return None,
            })
        })
        .collect();
    (out, done)
}

/// The copied-up entries ENTRIES below the upper root, against the restored
/// lower (P): those the dump paired (PAIRS, by upper path; None: an older
/// dump, or none given) rewritten as `decide_entry` says, each upper inode
/// once (`agree_on_inodes`, `apply`), with `lsetxattr(2)` (`XATTR_REPLACE`);
/// every other non-directory still holding the source's value (not a name
/// of an inode that holds the restored file's handle now) tried on the
/// restored lower, one that decodes to another inode than the lower file at
/// its lower path named in a warning (overlayfs would take that inode as
/// its copy-up origin, and a metacopy file's lookup fails with ESTALE with
/// the index on).  A directory's origin isn't decoded at lookup (only with
/// `nfs_export`'s `verify_lower`), so an unpaired one is only counted.  A
/// count of each outcome goes to stdout.
#[allow(clippy::too_many_lines)]
fn entries_step(
    p: &Place<'_>,
    entries: &[Entry],
    pairs: Option<&std::collections::BTreeMap<PathBuf, Paired>>,
) {
    let Place {
        what,
        upper,
        lower,
        lfd,
        lower_uuid,
    } = *p;
    if entries.is_empty() {
        return;
    }
    let mut verdicts: Vec<Option<Verdict>> = entries
        .iter()
        .map(|e| {
            let rec = pairs?.get(&e.rel)?;
            Some(match lower_lookup(lfd, &rec.lower) {
                Ok(f) => decide_entry(e, rec, &f, lower_uuid),
                Err(err) => Verdict::Leave(format!("{lower}/{}: {err}", rec.lower.display())),
            })
        })
        .collect();
    let write = agree_on_inodes(entries, &mut verdicts);
    let (applied, done) = apply(entries, &verdicts, &write, &mut |e, w| {
        set_xattr(&Path::new(upper).join(&e.rel), w)
    });
    let (mut rewritten, mut current, mut left, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let mut lines = 0usize;
    let mut say = |line: String| {
        lines += 1;
        if lines <= NAMED {
            eprintln!("{line}");
        }
    };
    let paired_lower = |e: &Entry| {
        pairs
            .and_then(|m| m.get(&e.rel))
            .map_or_else(|| "?".into(), |r| r.lower.display().to_string())
    };
    for (i, e) in entries.iter().enumerate() {
        let rel = e.rel.display();
        match &applied[i] {
            Some(Applied::Rewritten(w)) => {
                rewritten += 1;
                println!(
                    "ovl-origin: {what}: {XATTR} on {upper}/{rel} rewritten to name {lower}/{} as restored: {} -> {}",
                    paired_lower(e),
                    crate::bytes::hex(&e.origin),
                    crate::bytes::hex(w)
                );
            }
            Some(Applied::Current) => current += 1,
            Some(Applied::Failed(err)) => {
                failed += 1;
                let w = match &verdicts[i] {
                    Some(Verdict::Rewrite(w)) => crate::bytes::hex(w),
                    _ => String::new(),
                };
                say(format!(
                    "bko-holt ovl-origin: warning: {what}: {upper}/{rel}: writing its {XATTR} ({w}) failed: {err}; it is left as the source had it"
                ));
            }
            Some(Applied::Left(why)) => {
                left += 1;
                say(format!(
                    "bko-holt ovl-origin: warning: {what}: {upper}/{rel}: its {XATTR}, which the dump paired with the source lower's {}, is left as the source had it: {why}",
                    paired_lower(e)
                ));
            }
            None => {}
        }
    }
    // What still holds a source value: tried on the restored lower.
    let (mut not_tried, mut unknown, mut own, mut other, mut dirs) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut unchecked: Vec<String> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        // An inode that holds the restored file's handle now, through any
        // of its names; or a paired name already warned of (left, failed).
        if done.contains(&e.id)
            || matches!(
                applied[i],
                Some(Applied::Rewritten(_) | Applied::Current | Applied::Failed(_))
            )
        {
            continue;
        }
        if e.kind == Kind::Dir {
            dirs += 1;
            continue;
        }
        let rel = e.rel.display();
        let Some(h) = tried_handle(&e.origin, lower_uuid) else {
            not_tried += 1;
            continue;
        };
        let d = decode(lfd, &h);
        let at = match &e.lower {
            None => None,
            Some(lp) => match stat_beneath(lfd, lp) {
                Ok(x) => x,
                Err(err) => {
                    unchecked.push(format!("{lower}/{}: {err}", lp.display()));
                    continue;
                }
            },
        };
        let lp = e
            .lower
            .as_ref()
            .map_or_else(|| "(no lower path)".into(), |p| p.display().to_string());
        match judge_entry(&d, at, (!e.whiteout).then_some(e.kind)) {
            EntryVerdict::NotTried => not_tried += 1,
            EntryVerdict::Unknown => unknown += 1,
            EntryVerdict::Own => own += 1,
            EntryVerdict::Unchecked(why) => unchecked.push(format!("{upper}/{rel}: {why}")),
            EntryVerdict::Other { .. } => {
                other += 1;
                let ino = match d {
                    Decoded::Inode(_, i, _) => i,
                    _ => 0,
                };
                let (not_own, then) = match at {
                    Some((_, li)) if e.metacopy => (
                        format!("not {lower}/{lp} (inode {li})"),
                        "a metacopy file: with the inodes index on, its lookup fails with ESTALE (ovl_verify_origin)",
                    ),
                    Some((_, li)) => (
                        format!("not {lower}/{lp} (inode {li})"),
                        "overlayfs takes that unrelated inode as its copy-up origin",
                    ),
                    None => (
                        format!("and {lower}/{lp} doesn't exist"),
                        "overlayfs takes that unrelated inode as its copy-up origin",
                    ),
                };
                say(format!(
                    "bko-holt ovl-origin: warning: {what}: {upper}/{rel}: its {XATTR}, kept as the source had it, names inode {ino} of the restored lower, {not_own}: {then}; the dump didn't pair it with its lower file (or it was left, above), so it is left as it is (setfattr -x {XATTR} on it would make it \"origin unknown\")"
                ));
            }
        }
    }
    if lines > NAMED {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: and {} more warnings like those below {upper}",
            lines - NAMED
        );
    }
    if let Some(first) = unchecked.first() {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: the {XATTR} of {} copied-up entries below {upper} couldn't be checked against the restored lower (first: {first})",
            unchecked.len()
        );
    }
    let paired = verdicts.iter().filter(|v| v.is_some()).count();
    println!(
        "ovl-origin: {what}: {} copied-up entries below {upper} have a {XATTR}; {}: {rewritten} rewritten to name their restored lower file, {current} already did (or share a rewritten inode), {left} left (warned), {failed} failed (warned); of the other non-directories, {unknown} decode to nothing (or to another type of file) on the restored lower (\"origin unknown\" to the kernel), {own} to their own lower file, {other} to another inode (warned), {not_tried} aren't tried on it (another filesystem or encoding), {} not checked; {dirs} other directories left as they are",
        entries.len(),
        if pairs.is_some() {
            format!("the dump paired {paired}")
        } else {
            "the dump paired none (it doesn't record them)".into()
        },
        unchecked.len()
    );
}

/// Whether P is a directory whose path has no symbolic link (its canonical
/// form is itself).
fn plain_dir(p: &Path) -> io::Result<bool> {
    let md = std::fs::symlink_metadata(p)?;
    Ok(md.is_dir() && p.is_absolute() && std::fs::canonicalize(p)? == p)
}

#[cfg(target_os = "linux")]
fn cpath(p: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::os::raw::{c_char, c_int, c_long, c_void};

    /// ioctl's request as the libc declares it (`unflag.rs`).
    #[cfg(target_env = "musl")]
    pub(super) type IoctlReq = c_int;
    #[cfg(not(target_env = "musl"))]
    pub(super) type IoctlReq = std::os::raw::c_ulong;

    /// The syscall numbers, where holt knows them.
    pub(super) const NAME_TO_HANDLE_AT: Option<c_long> = if cfg!(target_arch = "x86_64") {
        Some(303)
    } else if cfg!(any(
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64"
    )) {
        Some(264)
    } else {
        None
    };
    pub(super) const OPEN_BY_HANDLE_AT: Option<c_long> = if cfg!(target_arch = "x86_64") {
        Some(304)
    } else if cfg!(any(
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64"
    )) {
        Some(265)
    } else {
        None
    };
    /// `open_tree(2)`: the same number on every architecture (5.2's new
    /// table).
    pub(super) const OPEN_TREE: Option<c_long> = if cfg!(any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64"
    )) {
        Some(428)
    } else {
        None
    };
    /// `mount_setattr(2)` (5.12), where `OPEN_TREE` is known: of the same table.
    pub(super) const MOUNT_SETATTR: c_long = 442;
    pub(super) const AT_FDCWD: c_int = -100;
    pub(super) const AT_EMPTY_PATH: c_int = 0x1000;
    pub(super) const OPEN_TREE_CLONE: c_int = 1;
    pub(super) const O_CLOEXEC: c_int = 0o2_000_000;
    /// The same on the architectures above.
    pub(super) const O_PATH: c_int = 0o10_000_000;
    /// arm's (and powerpc's) differ from the generic values.
    const ARM_FLAGS: bool = cfg!(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64"
    ));
    pub(super) const O_DIRECTORY: c_int = if ARM_FLAGS { 0o40_000 } else { 0o200_000 };
    pub(super) const O_NOFOLLOW: c_int = if ARM_FLAGS { 0o100_000 } else { 0o400_000 };
    pub(super) const XATTR_REPLACE: c_int = 2;
    pub(super) const ENOENT: i32 = 2;
    pub(super) const ENOTDIR: i32 = 20;
    pub(super) const ELOOP: i32 = 40;
    pub(super) const ERANGE: i32 = 34;
    pub(super) const ENODATA: i32 = 61;
    pub(super) const ESTALE: i32 = 116;

    /// _IOR(dir 2, TYPE, NR, SIZE) in the generic encoding (x86, arm,
    /// riscv, loongarch).
    const fn ior(ty: u32, nr: u32, size: u32) -> u32 {
        (2 << 30) | (size << 16) | (ty << 8) | nr
    }
    /// `FS_IOC_GETFSUUID` (6.5): `struct fsuuid2`, a length byte and 16 bytes.
    pub(super) const GETFSUUID: IoctlReq = ior(0x15, 0, 17) as IoctlReq;
    /// `BTRFS_IOC_FS_INFO`: `struct btrfs_ioctl_fs_info_args`, 1 KiB, fsid at
    /// offset 16.
    pub(super) const BTRFS_FS_INFO: IoctlReq = ior(0x94, 31, 1024) as IoctlReq;

    // SAFETY: these are libc's prototypes on every Linux libc (glibc,
    // musl): syscall(2) variadic returning long, ioctl(2) variadic with
    // the request as IoctlReq, openat(2) variadic (the mode), lgetxattr(2)
    // and lsetxattr(2).
    unsafe extern "C" {
        pub(super) fn syscall(n: c_long, ...) -> c_long;
        pub(super) fn ioctl(fd: c_int, request: IoctlReq, ...) -> c_int;
        pub(super) fn openat(dirfd: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
        pub(super) fn lgetxattr(
            path: *const c_char,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
        ) -> isize;
        pub(super) fn lsetxattr(
            path: *const c_char,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            flags: c_int,
        ) -> c_int;
    }
}

/// `struct file_handle` with room for `MAX_HANDLE_SZ` bytes.
#[cfg(target_os = "linux")]
#[repr(C)]
struct FileHandle {
    handle_bytes: u32,
    handle_type: std::os::raw::c_int,
    f_handle: [u8; MAX_HANDLE],
}

/// P's NAME xattr (None: it has none), not following a link P is: read
/// into 512 bytes first; a longer value (a `trusted.overlay.redirect` may
/// be a whole path) is sized (`lgetxattr` with no buffer) and read again,
/// until it fits (it may grow between the two calls).
#[cfg(target_os = "linux")]
fn get_xattr_named(p: &Path, name: &CStr) -> io::Result<Option<Vec<u8>>> {
    let c = cpath(p)?;
    let mut size = 512usize;
    for _ in 0..8 {
        let mut buf = vec![0u8; size];
        // SAFETY: C and the name are NUL-terminated; BUF is writable for its
        // length, which is passed.
        let n = unsafe {
            linux::lgetxattr(
                c.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if n >= 0 {
            buf.truncate(n.unsigned_abs());
            return Ok(Some(buf));
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(linux::ENODATA) => return Ok(None),
            Some(linux::ERANGE) => {}
            _ => return Err(e),
        }
        // SAFETY: as above; a null value with size 0 asks only for the
        // value's size, and nothing is written.
        let want = unsafe { linux::lgetxattr(c.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if want < 0 {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(linux::ENODATA) {
                Ok(None)
            } else {
                Err(e)
            };
        }
        // At least a byte more than what didn't fit, so a value that keeps
        // changing size still ends the loop.
        size = want.unsigned_abs().max(size + 1);
    }
    Err(io::Error::other(format!(
        "{}: its {} kept changing size while it was read",
        p.display(),
        name.to_string_lossy()
    )))
}

/// UPPER's origin xattr (None: it has none).
fn get_xattr(p: &Path) -> io::Result<Option<Vec<u8>>> {
    get_xattr_named(p, XATTR_C)
}

#[cfg(target_os = "linux")]
fn set_xattr(p: &Path, v: &[u8]) -> io::Result<()> {
    let c = cpath(p)?;
    // SAFETY: C and the name are NUL-terminated; V is readable for its
    // length, which is passed.
    let rc = unsafe {
        linux::lsetxattr(
            c.as_ptr(),
            XATTR_C.as_ptr(),
            v.as_ptr().cast(),
            v.len(),
            linux::XATTR_REPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `openat(DIR, NAME, FLAGS | O_CLOEXEC)`'s descriptor.
#[cfg(target_os = "linux")]
fn openat_fd(
    dir: std::os::raw::c_int,
    name: &CStr,
    flags: std::os::raw::c_int,
) -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: NAME is NUL-terminated and lives for the call; openat returns
    // a new descriptor or -1.
    let fd = unsafe { linux::openat(dir, name.as_ptr(), flags | linux::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: FD is the descriptor openat just returned, owned by nothing
    // else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// `name_to_handle_at(DIRFD or AT_FDCWD, P, ..., FLAGS)`: P's own handle (a
/// last component that is a link isn't followed); with `AT_EMPTY_PATH` and
/// an empty P, DIRFD's.
#[cfg(target_os = "linux")]
fn handle_at(
    dirfd: Option<std::os::raw::c_int>,
    p: &Path,
    flags: std::os::raw::c_int,
) -> io::Result<Handle> {
    // autorewritten
    use std::os::raw::{c_int, c_long};
    let nr = linux::NAME_TO_HANDLE_AT.ok_or_else(|| {
        io::Error::other("name_to_handle_at's number isn't known on this architecture")
    })?;
    let c = cpath(p)?;
    let mut fh = FileHandle {
        handle_bytes: 128,
        handle_type: 0,
        f_handle: [0; MAX_HANDLE],
    };
    let mut mount_id: c_int = 0;
    // SAFETY: name_to_handle_at(dirfd, path, handle, mount_id, flags): the
    // path is NUL-terminated, FH is a struct file_handle whose handle_bytes
    // says how many bytes follow it (MAX_HANDLE_SZ, all writable), and
    // MOUNT_ID an int; all live for the call.
    let rc = unsafe {
        linux::syscall(
            nr,
            c_long::from(dirfd.unwrap_or(linux::AT_FDCWD)),
            c.as_ptr(),
            &raw mut fh,
            &raw mut mount_id,
            c_long::from(flags),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let fid = fh.f_handle[..MAX_HANDLE.min(fh.handle_bytes as usize)].to_vec();
    match u8::try_from(fh.handle_type) {
        Ok(ty) if ty != 0xff => Ok(Handle { ty, fid }),
        _ => Err(io::Error::other(format!(
            "handle type {} doesn't fit overlayfs's byte",
            fh.handle_type
        ))),
    }
}

/// FD's own handle.
#[cfg(target_os = "linux")]
fn fd_handle(fd: &std::os::fd::OwnedFd) -> io::Result<Handle> {
    use std::os::fd::AsRawFd;
    handle_at(Some(fd.as_raw_fd()), Path::new(""), linux::AT_EMPTY_PATH)
}

/// A detached, non-recursive clone of the mount at BASE (`open_tree(2)`'s
/// `OPEN_TREE_CLONE`): what is mounted below BASE on the running system
/// isn't in it.  The clone goes when the last descriptor into it is closed;
/// nothing is mounted or unmounted.  Needs `CAP_SYS_ADMIN`.
#[cfg(target_os = "linux")]
fn open_tree_clone(base: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    let nr = linux::OPEN_TREE
        .ok_or_else(|| io::Error::other("open_tree's number isn't known on this architecture"))?;
    let c = cpath(base)?;
    // SAFETY: open_tree(dfd, path, flags): the path is NUL-terminated and
    // lives for the call; it returns a new descriptor or -1.
    let fd = unsafe {
        linux::syscall(
            nr,
            std::os::raw::c_long::from(linux::AT_FDCWD),
            c.as_ptr(),
            std::os::raw::c_long::from(linux::OPEN_TREE_CLONE | linux::O_CLOEXEC),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = std::os::raw::c_int::try_from(fd).map_err(io::Error::other)?;
    // SAFETY: FD is the descriptor open_tree just returned, owned by
    // nothing else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// A path to the directory DIR beneath anything mounted over it, good while the
/// descriptor is open: in a private clone of the mount its parent is in
/// (`open_tree_clone`), read-only, so that reading it changes no access time.
///
/// # Errors
/// The kernel's (before 5.12 it can't), or that holt doesn't know the calls here.
#[cfg(target_os = "linux")]
pub(crate) fn view_beneath(dir: &Path) -> io::Result<(std::os::fd::OwnedFd, PathBuf)> {
    use std::os::fd::AsRawFd;
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(io::Error::other("not a directory below another"));
    };
    let t = open_tree_clone(parent)?;
    // struct mount_attr: attr_set (MOUNT_ATTR_RDONLY), attr_clr, propagation
    // (MS_PRIVATE), userns_fd.
    let attr = [1_u64, 0, 1 << 18, 0];
    // SAFETY: mount_setattr(dfd, path, flags, attr, size): the path is an empty C
    // string, and ATTR the size given; both live for the call, which only reads them.
    let rc = unsafe {
        linux::syscall(
            linux::MOUNT_SETATTR,
            std::os::raw::c_long::from(t.as_raw_fd()),
            c"".as_ptr(),
            std::os::raw::c_long::from(linux::AT_EMPTY_PATH),
            attr.as_ptr(),
            size_of_val(&attr),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let at = Path::new("/proc/self/fd").join(t.as_raw_fd().to_string());
    Ok((t, at.join(name)))
}

/// The handle of REL (relative) in the filesystem mounted at BASE, as that
/// filesystem alone has it: looked up in a detached, non-recursive clone of
/// BASE's mount (`open_tree_clone`), so what is mounted over REL on the
/// running system (`SteamOS`'s /etc overlay over the booted rootfs's /etc)
/// isn't what is named.  Needs `CAP_SYS_ADMIN`.
///
/// # Errors
/// The kernel's, or that holt doesn't know the calls here.
#[cfg(target_os = "linux")]
pub fn handle_beneath(base: &Path, rel: &str) -> io::Result<Handle> {
    use std::os::fd::AsRawFd;
    let t = open_tree_clone(base)?;
    handle_at(Some(t.as_raw_fd()), Path::new(rel), 0)
}

/// LOWER (absolute, a directory), opened for reading beneath anything
/// mounted over it: its last component looked up in a non-recursive clone
/// of the mount its parent is in (`open_tree_clone`), not following a link.
/// The descriptor keeps the clone, so what is reached from it
/// (`stat_beneath`, `decode`) is that filesystem's alone.
#[cfg(target_os = "linux")]
fn open_lower(lower: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let (Some(parent), Some(name)) = (lower.parent(), lower.file_name()) else {
        return Err(io::Error::other("not a directory below another"));
    };
    let t = open_tree_clone(parent)?;
    let name = std::ffi::CString::new(name.as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    openat_fd(t.as_raw_fd(), &name, linux::O_DIRECTORY | linux::O_NOFOLLOW)
}

/// REL below the directory DIR, opened `O_PATH`, every component looked up
/// from DIR without following a link (a link on the way: there is no such
/// file; a last component that is a link: the link itself); None when
/// there is none.
///
/// # Errors
/// The kernel's, but for a missing file.
#[cfg(target_os = "linux")]
fn open_beneath(
    dir: &std::os::fd::OwnedFd,
    rel: &Path,
) -> io::Result<Option<std::os::fd::OwnedFd>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let parts: Vec<_> = rel.components().collect();
    let mut cur: Option<std::os::fd::OwnedFd> = None;
    for (i, c) in parts.iter().enumerate() {
        let std::path::Component::Normal(n) = c else {
            return Err(io::Error::other(format!(
                "{} isn't a plain relative path",
                rel.display()
            )));
        };
        let n = std::ffi::CString::new(n.as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let last = i + 1 == parts.len();
        let flags = linux::O_PATH | linux::O_NOFOLLOW | if last { 0 } else { linux::O_DIRECTORY };
        let at = cur.as_ref().unwrap_or(dir).as_raw_fd();
        match openat_fd(at, &n, flags) {
            Ok(fd) => cur = Some(fd),
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(linux::ENOENT | linux::ENOTDIR | linux::ELOOP)
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
    }
    cur.map(Some)
        .ok_or_else(|| io::Error::other("an empty path"))
}

/// (`st_dev`, `st_ino`) of REL below the directory DIR (`open_beneath`);
/// None when there is none.
///
/// # Errors
/// The kernel's, but for a missing file.
#[cfg(target_os = "linux")]
pub fn stat_beneath(dir: &std::os::fd::OwnedFd, rel: &Path) -> io::Result<Option<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    let Some(fd) = open_beneath(dir, rel)? else {
        return Ok(None);
    };
    let md = std::fs::File::from(fd).metadata()?;
    Ok(Some((md.dev(), md.ino())))
}

/// The file at REL below the directory DIR (`open_beneath`: no link
/// followed): its handle (`name_to_handle_at(2)` on the `O_PATH`
/// descriptor), type and (`st_dev`, `st_ino`); None when there is none.
///
/// # Errors
/// The kernel's, but for a missing file.
#[cfg(target_os = "linux")]
pub fn lower_lookup(dir: &std::os::fd::OwnedFd, rel: &Path) -> io::Result<Found> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let Some(fd) = open_beneath(dir, rel)? else {
        return Ok(None);
    };
    let h = handle_at(Some(fd.as_raw_fd()), Path::new(""), linux::AT_EMPTY_PATH)?;
    let md = std::fs::File::from(fd).metadata()?;
    Ok(Some((h, Kind::of(md.file_type()), (md.dev(), md.ino()))))
}

/// What dump read of an overlay upper (`read_upper`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpperWalk {
    /// The entries with an origin (`upper_entries`).
    pub entries: Vec<Entry>,
    /// The walk's errors: each may have cost it an entry, or a subtree
    /// (an unreadable directory), which bs1-manifest then can't tell from
    /// one copied up after the walk (`slots[].etc_origins_walk_errors`).
    pub errors: Vec<String>,
    /// When the walk started (`walk_clock`): `SECS.NNNNNNNNN`.  An entry
    /// copied up after it has an upper inode whose `st_ctime` is this or
    /// later (`slots[].etc_origins_walk_started`).
    pub started: String,
    /// UPPER didn't exist (ENOENT): nothing has been copied up, so no
    /// entries, no errors.
    pub absent: bool,
}

/// The time now as the kernel stamps an inode's ctime with it: the coarse
/// realtime clock (`CLOCK_REALTIME_COARSE`; `current_time()`, a tick
/// behind the fine clock at most, and a multigrain ctime is never before
/// it), as `SECS.NNNNNNNNN`.  Read right before a walk, it is at or before
/// the ctime of every upper inode created or renamed into place (copy-up's
/// last step) after it: bs1-manifest's `st_ctime_ns >= started` holds for
/// each of them, and a fine clock read could put the walk a tick after a
/// copy-up that followed it.  Elsewhere (not 64-bit Linux, or the call
/// failed) the fine clock (`SystemTime`): later, so stricter.
pub fn walk_clock() -> String {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        use std::os::raw::{c_int, c_long};
        /// `struct timespec` on 64-bit Linux, glibc's and musl's.
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: c_long,
        }
        const CLOCK_REALTIME_COARSE: c_int = 5;
        // SAFETY: clock_gettime(2)'s prototype in every Linux libc; on a
        // 64-bit architecture its timespec is Timespec's layout.
        unsafe extern "C" {
            fn clock_gettime(clk: c_int, tp: *mut Timespec) -> c_int;
        }
        let mut t = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: T lives for the call, which writes one timespec to it.
        let rc = unsafe { clock_gettime(CLOCK_REALTIME_COARSE, &raw mut t) };
        if rc == 0 && t.tv_sec >= 0 && (0..1_000_000_000).contains(&t.tv_nsec) {
            return format!("{}.{:09}", t.tv_sec, t.tv_nsec);
        }
    }
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:09}", d.as_secs(), d.subsec_nanos())
}

/// `read_upper` with GET as the xattr reader (a test's, or
/// `get_xattr_named`).
///
/// # Errors
/// UPPER can't be read, or isn't a directory (ENOENT: `absent`).
pub fn walk_upper(upper: &Path, get: &XattrGet<'_>) -> io::Result<UpperWalk> {
    match std::fs::symlink_metadata(upper) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(io::Error::other(format!(
                "{} isn't a directory",
                upper.display()
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(UpperWalk {
                entries: Vec::new(),
                errors: Vec::new(),
                started: walk_clock(),
                absent: true,
            });
        }
        Err(e) => return Err(e),
    }
    let started = walk_clock();
    let (entries, errors) = upper_entries(upper, get);
    Ok(UpperWalk {
        entries,
        errors,
        started,
        absent: false,
    })
}

/// dump's side, first: the entries below the overlay upper UPPER with an
/// origin (`upper_entries`, no link followed, one filesystem), the walk's
/// errors and when it started (`UpperWalk`); a missing UPPER is an empty
/// walk (`absent`).  Needs `CAP_SYS_ADMIN` (trusted.* xattrs).
///
/// # Errors
/// UPPER can't be read, or isn't a directory.
pub fn read_upper(upper: &Path) -> io::Result<UpperWalk> {
    walk_upper(upper, &get_xattr_named)
}

/// dump's side, then: ENTRIES (`read_upper`) paired (`pair`) with the lower
/// REL (relative) in the filesystem mounted at BASE, read beneath anything
/// mounted over it (`open_lower`), whose filesystem's UUID is its `s_uuid`
/// or UUID (the partition's, which a btrfs mounted with a temporary fsid
/// doesn't have as `s_uuid`).  With the entries left unpaired (`pair`), and the
/// lookups' errors.  Needs `CAP_SYS_ADMIN` (`open_tree`).
///
/// # Errors
/// The lower couldn't be opened.
#[cfg(target_os = "linux")]
pub fn pair_lower(
    entries: &[Entry],
    base: &Path,
    rel: &str,
    uuid: Option<[u8; 16]>,
) -> io::Result<(Vec<Paired>, Vec<Unpaired>, Vec<String>)> {
    let lfd = open_lower(&base.join(rel))?;
    let uuids: Vec<[u8; 16]> = fs_uuid_fd(&lfd).ok().into_iter().chain(uuid).collect();
    Ok(pair(entries, &|lp| lower_lookup(&lfd, lp), &uuids))
}

/// H tried on the filesystem LOWER is in (`open_by_handle_at(2)`, `O_PATH`:
/// nothing is opened for reading).  Needs `CAP_DAC_READ_SEARCH`.
#[cfg(target_os = "linux")]
pub fn decode(lower: &std::os::fd::OwnedFd, h: &Handle) -> Decoded {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;
    let Some(nr) = linux::OPEN_BY_HANDLE_AT else {
        return Decoded::Failed(
            "open_by_handle_at's number isn't known on this architecture".into(),
        );
    };
    let n = match u32::try_from(h.fid.len()) {
        Ok(n) if h.fid.len() <= MAX_HANDLE => n,
        _ => return Decoded::Failed(format!("a {}-byte handle", h.fid.len())),
    };
    let mut fh = FileHandle {
        handle_bytes: n,
        handle_type: std::os::raw::c_int::from(h.ty),
        f_handle: [0; MAX_HANDLE],
    };
    fh.f_handle[..h.fid.len()].copy_from_slice(&h.fid);
    // SAFETY: open_by_handle_at(mount_fd, handle, flags): LOWER is an open
    // descriptor, FH a struct file_handle whose handle_bytes says how many
    // of its bytes follow; it returns a new descriptor or -1.
    let fd = unsafe {
        linux::syscall(
            nr,
            std::os::raw::c_long::from(lower.as_raw_fd()),
            &raw const fh,
            std::os::raw::c_long::from(linux::O_PATH | linux::O_CLOEXEC),
        )
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(linux::ESTALE | linux::ENOENT) => Decoded::Stale,
            _ => Decoded::Failed(format!("open_by_handle_at: {e}")),
        };
    }
    let Ok(fd) = std::os::raw::c_int::try_from(fd) else {
        return Decoded::Failed("open_by_handle_at: a descriptor past an int".into());
    };
    // SAFETY: FD is the descriptor open_by_handle_at just returned, owned by
    // nothing else.
    let f = std::fs::File::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
    match f.metadata() {
        Ok(md) => Decoded::Inode(md.dev(), md.ino(), Kind::of(md.file_type())),
        Err(e) => Decoded::Failed(format!("fstat: {e}")),
    }
}

/// The `s_uuid` of the filesystem FD is on: `FS_IOC_GETFSUUID` (Linux 6.5
/// on, where the filesystem sets it), else btrfs's own `BTRFS_IOC_FS_INFO`
/// (the fsid, which btrfs makes its `s_uuid`).
///
/// # Errors
/// The second ioctl's (neither answered).
#[cfg(target_os = "linux")]
fn fs_uuid_fd(f: &std::os::fd::OwnedFd) -> io::Result<[u8; 16]> {
    use std::os::fd::AsRawFd;
    let mut a = [0u8; 17];
    // SAFETY: F's descriptor is open for the call; FS_IOC_GETFSUUID writes
    // a struct fsuuid2 (17 bytes) through the pointer, to A, which
    // outlives the call.
    let rc = unsafe { linux::ioctl(f.as_raw_fd(), linux::GETFSUUID, a.as_mut_ptr()) };
    if rc == 0 && a[0] == 16 {
        let mut u = [0u8; 16];
        u.copy_from_slice(&a[1..]);
        return Ok(u);
    }
    let mut b = vec![0u8; 1024];
    // SAFETY: as above; BTRFS_IOC_FS_INFO writes its 1 KiB argument
    // struct through the pointer, to B, 1 KiB long.
    let rc = unsafe { linux::ioctl(f.as_raw_fd(), linux::BTRFS_FS_INFO, b.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut u = [0u8; 16];
    u.copy_from_slice(&b[16..32]);
    Ok(u)
}

/// The `s_uuid` of the filesystem P is on (`fs_uuid_fd`).
///
/// # Errors
/// The open's, or `fs_uuid_fd`'s.
pub fn fs_uuid(p: &Path) -> io::Result<[u8; 16]> {
    fs_uuid_fd(&std::fs::File::open(p)?.into())
}

/// The fsid of the btrfs that P is on, and its `metadata_uuid`
/// (`BTRFS_IOC_FS_INFO`).  They are the same, but where another btrfs with the same
/// fsid was mounted before it (a disk and its copy, Linux 6.7 on): the kernel then
/// gives this one an fsid for the moment (`temp_fsid`), and the second is what its
/// disks have.
///
/// # Errors
/// The open's, or the ioctl's: P isn't on a btrfs.
#[cfg(target_os = "linux")]
pub fn btrfs_uuids(p: &Path) -> io::Result<[[u8; 16]; 2]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(p)?;
    let mut b = vec![0u8; 1024];
    // (`BTRFS_FS_INFO_FLAG_METADATA_UUID` in `flags`, at 48.)
    b[48..56].copy_from_slice(&(1u64 << 2).to_ne_bytes());
    // SAFETY: as in `fs_uuid_fd`.
    let rc = unsafe { linux::ioctl(f.as_raw_fd(), linux::BTRFS_FS_INFO, b.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let at = |n: usize| {
        let mut u = [0u8; 16];
        u.copy_from_slice(&b[n..n + 16]);
        u
    };
    Ok([at(16), at(64)])
}
#[cfg(not(target_os = "linux"))]
pub fn btrfs_uuids(_p: &Path) -> io::Result<[[u8; 16]; 2]> {
    Err(io::Error::other("btrfs is Linux's"))
}

#[cfg(not(target_os = "linux"))]
fn get_xattr_named(_p: &Path, _name: &CStr) -> io::Result<Option<Vec<u8>>> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
fn set_xattr(_p: &Path, _v: &[u8]) -> io::Result<()> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
fn fd_handle(_fd: &std::os::fd::OwnedFd) -> io::Result<Handle> {
    Err(io::Error::other("file handles are read only on Linux"))
}
#[cfg(not(target_os = "linux"))]
pub fn handle_beneath(_base: &Path, _rel: &str) -> io::Result<Handle> {
    Err(io::Error::other("file handles are read only on Linux"))
}
#[cfg(not(target_os = "linux"))]
fn open_lower(_lower: &Path) -> io::Result<std::os::fd::OwnedFd> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
pub fn lower_lookup(_dir: &std::os::fd::OwnedFd, _rel: &Path) -> io::Result<Found> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
pub fn pair_lower(
    _entries: &[Entry],
    _base: &Path,
    _rel: &str,
    _uuid: Option<[u8; 16]>,
) -> io::Result<(Vec<Paired>, Vec<Unpaired>, Vec<String>)> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
pub fn stat_beneath(_dir: &std::os::fd::OwnedFd, _rel: &Path) -> io::Result<Option<(u64, u64)>> {
    Err(io::Error::other("overlayfs is Linux's"))
}
#[cfg(not(target_os = "linux"))]
pub fn decode(_lower: &std::os::fd::OwnedFd, _h: &Handle) -> Decoded {
    Decoded::Failed("file handles are read only on Linux".into())
}
#[cfg(not(target_os = "linux"))]
fn fs_uuid_fd(_f: &std::os::fd::OwnedFd) -> io::Result<[u8; 16]> {
    Err(io::Error::other("s_uuid is read only on Linux"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::hex;

    /// r8's slot A, as the source had it: rootfs-A's fsid, /etc objectid
    /// 263, subvolume 5, generation 9 (`FILEID_BTRFS_WITHOUT_PARENT`, 0x4d).
    const SRC_A: &str =
        "00fb29004d651004c475094853b71ccacc991d8c8d0701000000000000050000000000000009000000";
    /// The restored rootfs-A's /etc: objectid 268, generation 10.
    const RST_A_FID: &str = "0c0100000000000005000000000000000a000000";
    const FSID_A: &str = "651004c4-7509-4853-b71c-cacc991d8c8d";

    fn h(fid: &str) -> Handle {
        Handle {
            ty: 0x4d,
            fid: unhex(fid).unwrap(),
        }
    }

    #[test]
    fn parses_and_encodes_the_kernels_value() {
        let b = unhex(SRC_A).unwrap();
        let fb = parse(&b).unwrap();
        assert_eq!(fb.flags, 0);
        assert_eq!(crate::bytes::uuid(&fb.uuid), FSID_A);
        assert_eq!(fb.handle, h("0701000000000000050000000000000009000000"));
        assert_eq!(encode(&fb).unwrap(), b);
        // r8's slot B and the copied-up entries' share the layout.
        let b = unhex(
            "00fb29004d59e52dc52947408cb57b1428a5f4b2e60501000000000000050000000000000009000000",
        )
        .unwrap();
        assert_eq!(encode(&parse(&b).unwrap()).unwrap(), b);
        // An upper handle (the index dir's trusted.overlay.upper on ext4).
        let up = unhex("00fb1d040176a7352efc3e4f77a04ebe72e3e32c100680000056b41735").unwrap();
        let fb = parse(&up).unwrap();
        assert_eq!(
            (fb.flags, fb.handle.ty, fb.handle.fid.len()),
            (FLAG_PATH_UPPER, 1, 8)
        );
        assert_eq!(encode(&fb).unwrap(), up);
    }

    #[test]
    fn parse_refuses_what_the_kernel_never_writes() {
        let good = unhex(SRC_A).unwrap();
        for (i, v, what) in [
            (1, 0xfa, "magic"),
            (0, 1, "version"),
            (2, 0x28, "len"),
            (3, 8, "flags"),
        ] {
            let mut b = good.clone();
            b[i] = v;
            assert!(parse(&b).unwrap_err().contains(what), "{what}");
        }
        assert!(parse(&good[..21]).is_err());
        assert!(parse(&[0x00]).is_err());
        let mut long = vec![0u8; 300];
        long[1] = MAGIC;
        assert!(parse(&long).is_err());
        assert!(
            encode(&Fb {
                flags: 0,
                uuid: [0; 16],
                handle: Handle {
                    ty: 1,
                    fid: vec![0; 240]
                }
            })
            .is_none()
        );
    }

    #[test]
    fn handle_text_round_trips() {
        let x = h(RST_A_FID);
        assert_eq!(x.text(), format!("77:{RST_A_FID}"));
        assert_eq!(Handle::parse_text(&x.text()), Some(x));
        for bad in ["", "77", "77:", "77:0", "256:00", "255:00", "x:00", "77:zz"] {
            assert_eq!(Handle::parse_text(bad), None, "{bad}");
        }
        assert_eq!(
            uuid_bytes(FSID_A)
                .map(|u| crate::bytes::uuid(&u))
                .as_deref(),
            Some(FSID_A)
        );
        assert_eq!(uuid_bytes("651004c4"), None);
        assert_eq!(uuid_bytes(&FSID_A.to_ascii_uppercase()), uuid_bytes(FSID_A));
    }

    /// unhex takes `crate::bytes::hex`'s form only: lower-case pairs.
    #[test]
    fn unhex_is_strict() {
        assert_eq!(unhex(""), Some(vec![]));
        assert_eq!(unhex("00ff7a"), Some(vec![0, 0xff, 0x7a]));
        assert_eq!(unhex(&hex(&[0xde, 0xad, 1])), Some(vec![0xde, 0xad, 1]));
        for bad in [
            "0", "+f", "-1", " f", "f ", "FF", "0A", "zz", "0x", "\u{e9}",
        ] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
        assert_eq!(Handle::parse_text("77:+f"), None);
        assert_eq!(Handle::parse_text("77:AB"), None);
    }

    fn facts<'a>(
        origin: Option<&'a [u8]>,
        source: Option<&'a Handle>,
        lower: &'a Handle,
    ) -> Facts<'a> {
        Facts {
            origin,
            source,
            source_uuid: uuid_bytes(FSID_A),
            lower,
            lower_uuid: uuid_bytes(FSID_A),
        }
    }

    /// r8: the source's value names the source's /etc; the restored /etc is
    /// another inode: rewritten to the kernel's encoding of the restored
    /// one, the uuid kept, the rest byte for byte the layout.
    #[test]
    fn rewrites_the_source_lowers_origin() {
        let b = unhex(SRC_A).unwrap();
        let src = h("0701000000000000050000000000000009000000");
        let lower = h(RST_A_FID);
        let v = decide(&facts(Some(&b), Some(&src), &lower));
        let want = unhex(&format!(
            "00fb29004d651004c475094853b71ccacc991d8c8d{RST_A_FID}"
        ))
        .unwrap();
        assert_eq!(v, Verdict::Rewrite(want.clone()));
        // Run again on the rewritten value: nothing to do.
        assert_eq!(
            decide(&facts(Some(&want), Some(&src), &lower)),
            Verdict::Current
        );
        // Without the dump's handle too: it is the kernel's value already.
        assert_eq!(decide(&facts(Some(&want), None, &lower)), Verdict::Current);
        // The restored filesystem's UUID must be the source's (load keeps
        // it): another one (a btrfs temporary fsid) is left, said.
        let mut f = facts(Some(&b), Some(&src), &lower);
        f.lower_uuid = Some([0x11; 16]);
        assert!(
            matches!(decide(&f), Verdict::Leave(w) if w.contains("temporary fsid") && w.contains("11111111-1111")),
            "{:?}",
            decide(&f)
        );
        // ... and can't be guessed when it couldn't be read.
        f.lower_uuid = None;
        assert!(matches!(decide(&f), Verdict::Leave(w) if w.contains("couldn't be read")));
    }

    /// uuid=off's zeros stay zeros, the restored fs's UUID not needed.
    #[test]
    fn keeps_a_null_uuid() {
        let mut b = unhex(SRC_A).unwrap();
        b[5..21].fill(0);
        let src = h("0701000000000000050000000000000009000000");
        let lower = h(RST_A_FID);
        let mut f = facts(Some(&b), Some(&src), &lower);
        f.lower_uuid = None;
        f.source_uuid = None;
        let Verdict::Rewrite(w) = decide(&f) else {
            panic!()
        };
        assert_eq!(&w[5..21], &[0u8; 16]);
        assert_eq!(&w[21..], &unhex(RST_A_FID).unwrap()[..]);
    }

    #[test]
    fn leaves_what_it_cant_pair() {
        let b = unhex(SRC_A).unwrap();
        let src = h("0701000000000000050000000000000009000000");
        let lower = h(RST_A_FID);
        let leave = |f: &Facts<'_>, what: &str| match decide(f) {
            Verdict::Leave(w) => assert!(w.contains(what), "{what}: {w}"),
            v => panic!("{what}: {v:?}"),
        };
        // No origin, or an empty one: the kernel's to write.
        assert_eq!(decide(&facts(None, Some(&src), &lower)), Verdict::Absent);
        assert_eq!(
            decide(&facts(Some(&[]), Some(&src), &lower)),
            Verdict::Absent
        );
        // An older dump: not known to name the source's lower.
        leave(&facts(Some(&b), None, &lower), "doesn't record");
        // Another directory (the other slot's /etc, a stale value).
        let other = h("0501000000000000050000000000000009000000");
        leave(
            &facts(Some(&b), Some(&other), &lower),
            "not the source's lower root",
        );
        let mut t = src.clone();
        t.ty = 0x4e;
        leave(
            &facts(Some(&b), Some(&t), &lower),
            "not the source's lower root",
        );
        // Another filesystem (the other slot's fsid).
        let mut f = facts(Some(&b), Some(&src), &lower);
        f.source_uuid = uuid_bytes("59e52dc5-2947-408c-b57b-1428a5f4b2e6");
        leave(&f, "not the source lower's");
        f.source_uuid = None;
        leave(&f, "not in the dump");
        // An upper handle, or another endianness.
        let mut u = b.clone();
        u[3] = FLAG_PATH_UPPER;
        leave(&facts(Some(&u), Some(&src), &lower), "flags");
        u[3] = cpu_endian() ^ FLAG_BIG_ENDIAN;
        leave(&facts(Some(&u), Some(&src), &lower), "flags");
        // Not a handle at all.
        leave(
            &facts(Some(b"y"), Some(&src), &lower),
            "isn't a file handle",
        );
    }

    /// Which copied-up origins overlayfs tries on the restored lower.
    #[test]
    fn tries_what_the_kernel_tries() {
        let b = unhex(SRC_A).unwrap();
        let src = h("0701000000000000050000000000000009000000");
        let fsid = uuid_bytes(FSID_A);
        // r8's: the source's fsid, kept by load: tried.
        assert_eq!(tried_handle(&b, fsid), Some(src.clone()));
        assert_eq!(tried_handle(&b, None), Some(src.clone()));
        // Another filesystem's: not.
        assert_eq!(tried_handle(&b, Some([0x11; 16])), None);
        // uuid=off's zeros: never decoded where the lower's s_uuid is known
        // (two filesystems can't be uuid=off: bs1-manifest's "unknown");
        // tried where it isn't.
        let mut z = b.clone();
        z[5..21].fill(0);
        assert_eq!(tried_handle(&z, Some([0x11; 16])), None);
        assert_eq!(tried_handle(&z, fsid), None);
        assert_eq!(tried_handle(&z, None), Some(src.clone()));
        // Another CPU's endianness: "origin unknown"; any-endian: tried.
        let mut e = b.clone();
        e[3] = cpu_endian() ^ FLAG_BIG_ENDIAN;
        assert_eq!(tried_handle(&e, fsid), None);
        e[3] |= FLAG_ANY_ENDIAN;
        assert_eq!(tried_handle(&e, fsid), Some(src));
        // Not a handle at all.
        assert_eq!(tried_handle(b"y", fsid), None);
        assert_eq!(tried_handle(&b[..30], fsid), None);
    }

    /// A decoded origin against the lower's file at the entry's path.
    #[test]
    fn judges_a_copied_up_entry() {
        let file = Some(Kind::File);
        let own = Decoded::Inode(40, 300, Kind::File);
        assert_eq!(judge_entry(&own, Some((40, 300)), file), EntryVerdict::Own);
        // r8 with overlapping generations: another inode than the path's.
        assert_eq!(
            judge_entry(&own, Some((40, 301)), file),
            EntryVerdict::Other { lower_file: true }
        );
        // The same number on another subvolume (another st_dev).
        assert_eq!(
            judge_entry(&own, Some((41, 300)), file),
            EntryVerdict::Other { lower_file: true }
        );
        // No lower file there.
        assert_eq!(
            judge_entry(&own, None, file),
            EntryVerdict::Other { lower_file: false }
        );
        // r8 as it was: nothing with generation 9, "origin unknown".
        assert_eq!(
            judge_entry(&Decoded::Stale, Some((40, 300)), file),
            EntryVerdict::Unknown
        );
        assert_eq!(
            judge_entry(&Decoded::Stale, None, file),
            EntryVerdict::Unknown
        );
        assert_eq!(
            judge_entry(&Decoded::Failed("EPERM".into()), None, file),
            EntryVerdict::Unchecked("EPERM".into())
        );
        // An inode of another type than the entry's: no origin to the
        // kernel (ovl_check_origin_fh), whatever is at the path.
        for at in [Some((40, 300)), Some((40, 301)), None] {
            for k in [Kind::Link, Kind::Fifo, Kind::Char, Kind::Dir] {
                assert_eq!(judge_entry(&own, at, Some(k)), EntryVerdict::Unknown);
            }
        }
        // But a whiteout's type isn't compared.
        assert_eq!(
            judge_entry(&own, Some((40, 301)), None),
            EntryVerdict::Other { lower_file: true }
        );
        assert_eq!(judge_entry(&own, Some((40, 300)), None), EntryVerdict::Own);
    }

    /// The upper's walk: entries with an origin (directories too), links
    /// not followed, empty origins skipped, metacopy said, each with its
    /// lower path from the redirects and opaque marks on the way.
    #[test]
    fn walks_the_upper() {
        let d = crate::testutil::TempDir::new("ovlorigin-walk");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let (u, out) = (root.join("upper"), root.join("outside"));
        for p in ["ssh", "a/b", "empty", "op", "mv"] {
            std::fs::create_dir_all(u.join(p)).unwrap();
        }
        std::fs::create_dir_all(&out).unwrap();
        for p in [
            "hostname",
            "ssh/sshd_config",
            "a/b/c",
            "a/plain",
            "empty/x",
            "op/f",
            "mv/g",
            "rel",
        ] {
            std::fs::write(u.join(p), "x").unwrap();
        }
        std::fs::write(out.join("f"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/foo", u.join("localtime")).unwrap();
        std::os::unix::fs::symlink(&out, u.join("dirlink")).unwrap();
        let get = |p: &Path, n: &CStr| -> io::Result<Option<Vec<u8>>> {
            let r = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let r = r.as_str();
            Ok(if n == XATTR_C {
                match r {
                    "upper/a/plain" => None,
                    "upper/empty/x" => Some(Vec::new()),
                    _ => Some(r.as_bytes().to_vec()),
                }
            } else if n == METACOPY_C {
                (r == "upper/ssh/sshd_config").then(Vec::new)
            } else if n == REDIRECT_C {
                match r {
                    "upper/mv" => Some(b"/orig/dir".to_vec()),
                    "upper/rel" => Some(b"old".to_vec()),
                    // The kernel refuses a relative redirect with a slash.
                    "upper/a" => Some(b"bad/rel".to_vec()),
                    _ => None,
                }
            } else {
                match r {
                    "upper/op" => Some(b"y".to_vec()),
                    // xwhiteouts' mark, not opaque.
                    "upper/ssh" => Some(b"x".to_vec()),
                    _ => None,
                }
            })
        };
        let (es, errs) = upper_entries(&u, &get);
        assert!(errs.is_empty(), "{errs:?}");
        let got: Vec<(String, Option<String>, Kind)> = es
            .iter()
            .map(|e| {
                (
                    e.rel.to_string_lossy().into_owned(),
                    e.lower.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    e.kind,
                )
            })
            .collect();
        let w = |r: &str, l: Option<&str>, k: Kind| (r.to_string(), l.map(str::to_string), k);
        assert_eq!(
            got,
            [
                w("a", None, Kind::Dir),
                w("a/b", None, Kind::Dir),
                w("a/b/c", None, Kind::File),
                w("dirlink", Some("dirlink"), Kind::Link),
                w("empty", Some("empty"), Kind::Dir),
                w("hostname", Some("hostname"), Kind::File),
                w("localtime", Some("localtime"), Kind::Link),
                w("mv", Some("orig/dir"), Kind::Dir),
                w("mv/g", Some("orig/dir/g"), Kind::File),
                w("op", None, Kind::Dir),
                w("op/f", None, Kind::File),
                w("rel", Some("old"), Kind::File),
                w("ssh", Some("ssh"), Kind::Dir),
                w("ssh/sshd_config", Some("ssh/sshd_config"), Kind::File),
            ]
        );
        let h = es.iter().find(|e| e.rel == Path::new("hostname")).unwrap();
        assert_eq!(h.origin, b"upper/hostname");
        let meta: Vec<_> = es
            .iter()
            .filter(|e| e.metacopy)
            .map(|e| e.rel.clone())
            .collect();
        assert_eq!(meta, [PathBuf::from("ssh/sshd_config")]);
        // An unreadable xattr is the walk's error, not an entry.
        let (es, errs) = upper_entries(&u, &|_, _| Err(io::Error::other("no")));
        assert!(es.is_empty());
        assert!(errs.len() > 9, "{errs:?}");
    }

    /// An entry that vanishes during the walk of a live upper, at each of
    /// its reads, is skipped and isn't an error; any other error is, and so
    /// is the upper root's own ENOENT.
    #[test]
    fn walk_skips_what_vanished() {
        let d = crate::testutil::TempDir::new("ovlorigin-vanish");
        let u = d.path().join("upper");
        let make = || {
            let _ = std::fs::remove_dir_all(&u);
            std::fs::create_dir_all(u.join("sub/in")).unwrap();
            for f in ["a", "b", "keep", "sub/in/x"] {
                std::fs::write(u.join(f), "x").unwrap();
            }
        };
        let enoent = || io::Error::from_raw_os_error(2);
        let names = |es: &[Entry]| -> Vec<String> {
            es.iter()
                .map(|e| e.rel.to_string_lossy().into_owned())
                .collect()
        };
        let origin = |n: &CStr| (n == XATTR_C).then(|| b"o".to_vec());
        // lstat: whichever of a and b is read first takes the other away.
        make();
        let (es, errs) = upper_entries(&u, &|p, n| {
            for (x, y) in [("a", "b"), ("b", "a")] {
                if n == XATTR_C && p.ends_with(x) {
                    std::fs::remove_file(u.join(y)).unwrap();
                }
            }
            Ok(origin(n))
        });
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(es.len(), 5, "{:?}", names(&es));
        // Each xattr read, of a file and of a directory.
        for (x, at) in [
            ("a", XATTR_C),
            ("a", REDIRECT_C),
            ("sub", XATTR_C),
            ("sub", REDIRECT_C),
            ("sub", OPAQUE_C),
        ] {
            make();
            let (es, errs) = upper_entries(&u, &|p, n| {
                if n == at && p == u.join(x) {
                    return Err(enoent());
                }
                Ok(origin(n))
            });
            assert!(errs.is_empty(), "{x} {at:?}: {errs:?}");
            let got = names(&es);
            assert!(!got.iter().any(|g| g.starts_with(x)), "{x}: {got:?}");
            assert!(got.iter().any(|g| g == "keep"), "{x}: {got:?}");
            // The same read failing otherwise is counted.
            let (_, errs) = upper_entries(&u, &|p, n| {
                if n == at && p == u.join(x) {
                    return Err(io::Error::from_raw_os_error(5));
                }
                Ok(origin(n))
            });
            assert_eq!(errs.len(), 1, "{x} {at:?}: {errs:?}");
        }
        // read_dir of a directory below the root: gone, or (counted) no
        // directory any more.
        for file in [false, true] {
            make();
            let (es, errs) = upper_entries(&u, &|p, n| {
                if n == OPAQUE_C && p == u.join("sub") {
                    std::fs::remove_dir_all(p).unwrap();
                    if file {
                        std::fs::write(p, "x").unwrap();
                    }
                }
                Ok(origin(n))
            });
            assert_eq!(errs.len(), usize::from(file), "{errs:?}");
            assert_eq!(names(&es), ["a", "b", "keep", "sub"]);
        }
        // The root: not there, or gone during the walk.
        let (es, errs) = upper_entries(&d.path().join("none"), &|_, n| Ok(origin(n)));
        assert_eq!((es.len(), errs.len()), (0, 1), "{errs:?}");
        make();
        let (_, errs) = upper_entries(&u, &|_, _| {
            let _ = std::fs::remove_dir_all(&u);
            Err(enoent())
        });
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].starts_with(&format!("{}: ", u.display())));
    }

    /// dump's walk (`walk_upper`): its errors kept (the dump's
    /// etc_origins_walk_errors), its start time, and a missing upper an
    /// empty walk; not a directory: an error.
    #[test]
    fn walk_upper_counts_and_times() {
        let d = crate::testutil::TempDir::new("ovlorigin-walk");
        let u = d.path().join("upper");
        std::fs::create_dir_all(u.join("sub")).unwrap();
        std::fs::write(u.join("f"), "x").unwrap();
        let ns = |t: &str| -> u128 {
            let (a, b) = t.split_once('.').unwrap();
            assert_eq!(b.len(), 9, "{t}");
            a.parse::<u128>().unwrap() * 1_000_000_000 + b.parse::<u128>().unwrap()
        };
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        };
        let before = now();
        let get = |p: &Path, n: &CStr| -> io::Result<Option<Vec<u8>>> {
            Ok((n == XATTR_C && p.ends_with("f")).then(|| b"o".to_vec()))
        };
        let w = walk_upper(&u, &get).unwrap();
        assert!(!w.absent);
        assert_eq!(w.errors.len(), 0);
        assert_eq!(w.entries.len(), 1);
        // The coarse clock: a tick before the fine one at most.
        let s = ns(&w.started);
        assert!(s + 50_000_000 >= before && s <= now(), "{}", w.started);
        // Each error counted.
        let w = walk_upper(&u, &|_, _| Err(io::Error::other("no"))).unwrap();
        assert!(w.entries.is_empty());
        assert_eq!(w.errors.len(), 4, "{:?}", w.errors);
        // No upper (ENOENT): an empty walk, nothing missed.
        let w = walk_upper(&d.path().join("none"), &get).unwrap();
        assert!(w.absent && w.entries.is_empty() && w.errors.is_empty());
        assert!(ns(&w.started) <= now());
        // Not a directory, or below a file: an error.
        assert!(walk_upper(&u.join("f"), &get).is_err());
        assert!(walk_upper(&u.join("f/x"), &get).is_err());
    }

    #[test]
    fn lower_paths_as_the_kernel_looks_up() {
        let os = OsStr::new;
        let p = Some(Path::new("a/b"));
        assert_eq!(lower_path(p, os("c"), None), Some("a/b/c".into()));
        assert_eq!(lower_path(None, os("c"), None), None);
        // Relative: a name in the parent's lower directory.
        assert_eq!(lower_path(p, os("c"), Some(b"d")), Some("a/b/d".into()));
        assert_eq!(lower_path(None, os("c"), Some(b"d")), None);
        // Absolute: from the lower root, whatever the parent's.
        assert_eq!(lower_path(None, os("c"), Some(b"/x/y")), Some("x/y".into()));
        assert_eq!(lower_path(p, os("c"), Some(b"/x")), Some("x".into()));
        for bad in [
            &b""[..],
            b"/",
            b"//x",
            b"/x//y",
            b"/x/",
            b"d/e",
            b".",
            b"..",
            b"/x/../y",
            b"a\0b",
        ] {
            assert_eq!(lower_path(p, os("c"), Some(bad)), None, "{bad:?}");
        }
    }

    fn entry(rel: &str, lower: Option<&str>, origin: &[u8], kind: Kind, id: u64) -> Entry {
        Entry {
            rel: rel.into(),
            origin: origin.to_vec(),
            metacopy: false,
            kind,
            whiteout: false,
            lower: lower.map(PathBuf::from),
            id: (1, id),
        }
    }

    /// dump's pairing: only a lower handle on this CPU, of the lower's UUID
    /// or zeros, that is the handle of the lower file at the entry's lower
    /// path, of the same type.
    #[test]
    fn pairs_what_names_its_own_lower_file() {
        let b = unhex(SRC_A).unwrap();
        let fsid = uuid_bytes(FSID_A).unwrap();
        let src = h("0701000000000000050000000000000009000000");
        let other = h("0801000000000000050000000000000009000000");
        let mut z = b.clone();
        z[5..21].fill(0);
        let mut up = b.clone();
        up[3] = FLAG_PATH_UPPER;
        let es = [
            entry("machine-id", Some("machine-id"), &b, Kind::File, 1),
            entry("moved", Some("orig"), &b, Kind::File, 2),
            entry("null", Some("machine-id"), &z, Kind::File, 3),
            entry("dir", Some("machine-id"), &b, Kind::Dir, 4),
            entry("renamed", Some("renamed"), &b, Kind::File, 5),
            entry("gone", Some("gone"), &b, Kind::File, 6),
            entry("opaque/x", None, &b, Kind::File, 7),
            entry("upper", Some("machine-id"), &up, Kind::File, 8),
            entry("junk", Some("machine-id"), b"y", Kind::File, 9),
            entry("err", Some("err"), &b, Kind::File, 10),
        ];
        let look = |p: &Path| -> io::Result<Found> {
            match p.to_str().unwrap() {
                "machine-id" | "orig" => Ok(Some((src.clone(), Kind::File, (2, 1)))),
                "renamed" => Ok(Some((other.clone(), Kind::File, (2, 2)))),
                "err" => Err(io::Error::other("EIO")),
                _ => Ok(None),
            }
        };
        let (ps, n, errs) = pair(&es, &look, &[fsid]);
        let got: Vec<(&str, &str)> = ps
            .iter()
            .map(|p| (p.path.to_str().unwrap(), p.lower.to_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("machine-id", "machine-id"),
                ("moved", "orig"),
                ("null", "machine-id")
            ]
        );
        assert_eq!(ps[0].origin, b);
        // Every other entry is named, with why (the dump's
        // etc_origins_seen_unpaired).
        let left: Vec<(&str, &str)> = n
            .iter()
            .map(|u| (u.path.to_str().unwrap(), u.why.code()))
            .collect();
        assert_eq!(
            left,
            [
                ("dir", "other-type"),
                ("renamed", "other-file"),
                ("gone", "no-lower-file"),
                ("opaque/x", "no-lower-path"),
                ("upper", "other-flags"),
                ("junk", "not-ovl-fb"),
                ("err", "lookup-failed"),
            ]
        );
        assert_eq!(n.len() + ps.len(), es.len());
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(
            n[0].json().compact(),
            r#"{"path":"dir","why":"other-type"}"#
        );
        // Another filesystem's UUID: named too.
        let (_, n, _) = pair(&es[..1], &look, &[[0x11; 16]]);
        assert_eq!(n[0].why, Why::OtherUuid);
        // Another filesystem's UUID: not paired; the partition's: paired.
        let (ps, ..) = pair(&es[..1], &look, &[[0x11; 16]]);
        assert!(ps.is_empty());
        let (ps, ..) = pair(&es[..1], &look, &[[0x11; 16], fsid]);
        assert_eq!(ps.len(), 1);
        // The dump's form and back.
        let j = ps[0].json();
        assert_eq!(
            j.compact(),
            format!(r#"{{"path":"machine-id","lower":"machine-id","origin":"{SRC_A}"}}"#)
        );
        assert_eq!(Paired::from_json(&j), Some(ps[0].clone()));
        for bad in [
            r#"{"path":"/abs","lower":"x","origin":"00"}"#.to_string(),
            format!(r#"{{"path":"a/../b","lower":"x","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path":"a","lower":"","origin":"{SRC_A}"}}"#),
            r#"{"path":"a","lower":"a","origin":"00fb"}"#.to_string(),
            r#"{"path":"a","lower":"a"}"#.to_string(),
        ] {
            assert_eq!(
                Paired::from_json(&crate::json::parse(&bad).unwrap()),
                None,
                "{bad}"
            );
        }
        let (m, bad) = read_pairs(&format!("[{},{{\"path\":1}}]", ps[0].json().compact()));
        assert_eq!(m.len(), 1);
        assert_eq!(bad.len(), 1);
        assert_eq!(read_pairs("{}").1.len(), 1);
        assert_eq!(read_pairs("[").1.len(), 1);
    }

    /// load's decision on a paired entry.
    #[test]
    fn decides_a_paired_entry() {
        let b = unhex(SRC_A).unwrap();
        let fsid = uuid_bytes(FSID_A);
        let rst = h(RST_A_FID);
        let want = unhex(&format!(
            "00fb29004d651004c475094853b71ccacc991d8c8d{RST_A_FID}"
        ))
        .unwrap();
        let rec = Paired {
            path: "cups/printers.conf".into(),
            lower: "cups/printers.conf".into(),
            origin: b.clone(),
        };
        let e = entry(
            "cups/printers.conf",
            Some("cups/printers.conf"),
            &b,
            Kind::File,
            1,
        );
        let found: Found = Some((rst.clone(), Kind::File, (2, 268)));
        assert_eq!(
            decide_entry(&e, &rec, &found, fsid),
            Verdict::Rewrite(want.clone())
        );
        // Once rewritten: nothing to do.
        let mut done = e.clone();
        done.origin = want.clone();
        assert_eq!(decide_entry(&done, &rec, &found, fsid), Verdict::Current);
        // uuid=off's zeros stay zeros, the restored UUID not needed.
        let mut z = b.clone();
        z[5..21].fill(0);
        let (mut ez, mut rz) = (e.clone(), rec.clone());
        ez.origin.clone_from(&z);
        rz.origin = z;
        let Verdict::Rewrite(w) = decide_entry(&ez, &rz, &found, None) else {
            panic!()
        };
        assert_eq!((&w[5..21], &w[21..]), (&[0u8; 16][..], &rst.fid[..]));
        let leave = |e: &Entry, rec: &Paired, f: &Found, u: Option<[u8; 16]>, what: &str| {
            match decide_entry(e, rec, f, u) {
                Verdict::Leave(w) => assert!(w.contains(what), "{what}: {w}"),
                v => panic!("{what}: {v:?}"),
            }
        };
        // Its lower path isn't the one dump paired (another redirect).
        let mut moved = e.clone();
        moved.lower = Some("cups/other".into());
        leave(
            &moved,
            &rec,
            &found,
            fsid,
            "not cups/printers.conf as the dump paired",
        );
        moved.lower = None;
        leave(&moved, &rec, &found, fsid, "is none as restored");
        // No restored lower file there, or another type.
        leave(&e, &rec, &None, fsid, "has no cups/printers.conf");
        leave(
            &e,
            &rec,
            &Some((rst.clone(), Kind::Dir, (2, 268))),
            fsid,
            "is a directory",
        );
        // The restored UUID isn't the source's, or wasn't read.
        leave(&e, &rec, &found, Some([0x11; 16]), "not the source's");
        leave(&e, &rec, &found, None, "couldn't be read");
        // The restored value isn't what the dump paired.
        let mut changed = e.clone();
        changed.origin[30] ^= 1;
        leave(&changed, &rec, &found, fsid, "changed after the dump");
        // A dump value that isn't a lower handle.
        let mut ru = rec.clone();
        ru.origin[3] = FLAG_PATH_UPPER;
        leave(&e, &ru, &found, fsid, "isn't a lower handle");
    }

    /// Hard links of one upper inode: written once, and only when every
    /// paired name agrees.
    #[test]
    fn agrees_on_hard_links() {
        let b = unhex(SRC_A).unwrap();
        let es = [
            entry("h1", Some("h1"), &b, Kind::File, 7),
            entry("h2", Some("h2"), &b, Kind::File, 7),
            entry("solo", Some("solo"), &b, Kind::File, 8),
            entry("unpaired", Some("x"), &b, Kind::File, 9),
        ];
        let rw = |x: u8| Some(Verdict::Rewrite(vec![x]));
        let mut v = vec![rw(1), rw(1), rw(2), None];
        assert_eq!(agree_on_inodes(&es, &mut v), [true, false, true, false]);
        // Two names wanting different files: both left.
        let mut v = vec![rw(1), rw(3), rw(2), None];
        assert_eq!(agree_on_inodes(&es, &mut v), [false, false, true, false]);
        assert!(matches!(&v[0], Some(Verdict::Leave(w)) if w.contains("h1, h2")));
        assert!(matches!(&v[1], Some(Verdict::Leave(_))));
        // One name left: the other isn't written either.
        let mut v = vec![Some(Verdict::Leave("x".into())), rw(1), None, None];
        assert_eq!(agree_on_inodes(&es, &mut v), [false; 4]);
        assert!(matches!(&v[1], Some(Verdict::Leave(_))));
        // Already the value through one name, wanted through the other.
        let mut cur = es.to_vec();
        cur[0].origin = vec![1];
        cur[1].origin = vec![1];
        let mut v = vec![Some(Verdict::Current), rw(1), None, None];
        assert_eq!(agree_on_inodes(&cur, &mut v), [false, true, false, false]);
    }

    /// The verdicts carried out: each inode written once; its other names,
    /// paired or not, hold the restored handle then (not tried, not warned
    /// of), unless the write failed, when every paired name of it failed.
    #[test]
    fn applies_once_an_inode() {
        let b = unhex(SRC_A).unwrap();
        let es = [
            entry("h1", Some("h1"), &b, Kind::File, 7),
            entry("h2", Some("h2"), &b, Kind::File, 7),
            entry("h3", Some("h3"), &b, Kind::File, 7),
            entry("cur", Some("cur"), &b, Kind::File, 8),
            entry("cur-link", Some("x"), &b, Kind::File, 8),
            entry("left", Some("left"), &b, Kind::File, 9),
            entry("left-link", Some("y"), &b, Kind::File, 9),
            entry("solo", Some("solo"), &b, Kind::File, 10),
        ];
        let rw = |x: u8| Some(Verdict::Rewrite(vec![x]));
        let leave = Some(Verdict::Leave("why".into()));
        // h1 and h2 paired, h3 a name made in the upper (unpaired); cur
        // already current, cur-link unpaired; left left, left-link unpaired.
        let mut v = vec![
            rw(1),
            rw(1),
            None,
            Some(Verdict::Current),
            None,
            leave,
            None,
            rw(2),
        ];
        let w = agree_on_inodes(&es, &mut v);
        let mut calls = Vec::new();
        let (got, done) = apply(&es, &v, &w, &mut |e, b| {
            calls.push((e.rel.clone(), b.to_vec()));
            Ok(())
        });
        assert_eq!(
            calls,
            [
                (PathBuf::from("h1"), vec![1]),
                (PathBuf::from("solo"), vec![2])
            ]
        );
        assert_eq!(
            got,
            [
                Some(Applied::Rewritten(vec![1])),
                Some(Applied::Current),
                None,
                Some(Applied::Current),
                None,
                Some(Applied::Left("why".into())),
                None,
                Some(Applied::Rewritten(vec![2])),
            ]
        );
        // h3 and cur-link are inodes holding the restored handle: skipped
        // by the check; left-link isn't.
        assert_eq!(done, [(1, 7), (1, 8), (1, 10)].into_iter().collect());
        // A failed write: every paired name of the inode failed, none done.
        let (got, done) = apply(&es, &v, &w, &mut |e, _| {
            if e.rel == Path::new("h1") {
                Err(io::Error::other("EROFS"))
            } else {
                Ok(())
            }
        });
        assert_eq!(got[0], Some(Applied::Failed("EROFS".into())));
        assert_eq!(got[1], Some(Applied::Failed("EROFS".into())));
        assert_eq!(got[2], None);
        assert!(!done.contains(&(1, 7)));
        assert!(done.contains(&(1, 8)) && done.contains(&(1, 10)));
    }

    /// The dump's pairs that the restored upper hasn't (gone, or no origin
    /// any more).
    #[test]
    fn misses_pairs_not_restored() {
        let b = unhex(SRC_A).unwrap();
        let rec = |p: &str| {
            (
                PathBuf::from(p),
                Paired {
                    path: p.into(),
                    lower: p.into(),
                    origin: b.clone(),
                },
            )
        };
        let pairs: std::collections::BTreeMap<_, _> =
            [rec("a"), rec("b/c"), rec("d")].into_iter().collect();
        let es = [entry("b/c", Some("b/c"), &b, Kind::File, 1)];
        assert_eq!(
            missing_of(&es, &pairs),
            [&PathBuf::from("a"), &PathBuf::from("d")]
        );
        assert!(missing_of(&es, &std::collections::BTreeMap::new()).is_empty());
    }

    /// A path that isn't UTF-8 goes into the dump as hex, and back; a pair
    /// with both forms of a path, or neither, or a bad one, is refused.
    #[test]
    fn pairs_paths_that_arent_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let origin = unhex(SRC_A).unwrap();
        let rec = Paired {
            path: PathBuf::from(OsStr::from_bytes(b"d/caf\xe9")),
            lower: PathBuf::from(OsStr::from_bytes(b"\xff/x")),
            origin: origin.clone(),
        };
        let json = rec.json().compact();
        assert_eq!(
            json,
            format!(r#"{{"path_hex":"642f636166e9","lower_hex":"ff2f78","origin":"{SRC_A}"}}"#)
        );
        assert_eq!(
            Paired::from_json(&crate::json::parse(&json).unwrap()),
            Some(rec.clone())
        );
        let (m, bad) = read_pairs(&format!("[{json}]"));
        assert!(bad.is_empty());
        assert_eq!(m.get(&rec.path), Some(&rec));
        // The pairing writes it (no longer skipped).
        let e = Entry {
            rel: rec.path.clone(),
            origin: origin.clone(),
            metacopy: false,
            kind: Kind::File,
            whiteout: false,
            lower: Some(rec.lower.clone()),
            id: (1, 1),
        };
        let src = h("0701000000000000050000000000000009000000");
        let (ps, n, _) = pair(
            std::slice::from_ref(&e),
            &|_| Ok(Some((src.clone(), Kind::File, (2, 1)))),
            &[uuid_bytes(FSID_A).unwrap()],
        );
        assert_eq!((ps, n), (vec![rec], vec![]));
        // One left unpaired goes as path_hex too.
        let (_, n, _) = pair(&[e], &|_| Ok(None), &[uuid_bytes(FSID_A).unwrap()]);
        assert_eq!(
            n[0].json().compact(),
            r#"{"path_hex":"642f636166e9","why":"no-lower-file"}"#
        );
        for bad in [
            format!(r#"{{"path":"a","path_hex":"61","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path_hex":"6","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path_hex":"2f61","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path_hex":"61002f62","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path_hex":"2e2e","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path":"a/","lower":"a","origin":"{SRC_A}"}}"#),
            format!(r#"{{"path":1,"lower":"a","origin":"{SRC_A}"}}"#),
        ] {
            assert_eq!(
                Paired::from_json(&crate::json::parse(&bad).unwrap()),
                None,
                "{bad}"
            );
        }
    }

    /// A value past the first 512-byte read (a long redirect) is sized and
    /// read whole; a missing one is None.  On a filesystem that takes user.*
    /// attributes (the test's temporary directory; skipped where not).
    #[test]
    #[cfg(target_os = "linux")]
    fn reads_long_xattrs() {
        let d = crate::testutil::TempDir::new("ovlorigin-long");
        let f = d.path().join("f");
        std::fs::write(&f, "x").unwrap();
        let name = c"user.bko-long";
        let v: Vec<u8> = (0..3000u32).map(|i| b'a' + (i % 26) as u8).collect();
        let c = cpath(&f).unwrap();
        // SAFETY: C and NAME are NUL-terminated; V is readable for its
        // length, which is passed.
        let rc =
            unsafe { linux::lsetxattr(c.as_ptr(), name.as_ptr(), v.as_ptr().cast(), v.len(), 0) };
        if rc != 0 {
            crate::skip::skip(&format!("user.* xattrs: {}", io::Error::last_os_error()));
            return;
        }
        assert_eq!(get_xattr_named(&f, name).unwrap(), Some(v));
        assert_eq!(get_xattr_named(&f, c"user.bko-none").unwrap(), None);
        // Exactly 512, and a short one.
        for n in [512usize, 513, 1] {
            let v = vec![b'z'; n];
            // SAFETY: as above.
            let rc = unsafe {
                linux::lsetxattr(c.as_ptr(), name.as_ptr(), v.as_ptr().cast(), v.len(), 0)
            };
            assert_eq!(rc, 0);
            assert_eq!(get_xattr_named(&f, name).unwrap(), Some(v), "{n}");
        }
    }

    /// The walk enters no other filesystem below the upper, nor reads its
    /// root's attributes: walked over /dev, where /dev/pts and /dev/shm are
    /// mounts of their own (skipped where neither is).
    #[test]
    #[cfg(target_os = "linux")]
    fn walks_one_filesystem() {
        use std::os::unix::fs::MetadataExt;
        let dev = Path::new("/dev");
        let Ok(top) = std::fs::symlink_metadata(dev) else {
            crate::skip::skip("no /dev here");
            return;
        };
        let mounts: Vec<PathBuf> = ["pts", "shm", "mqueue", "hugepages"]
            .iter()
            .map(|n| dev.join(n))
            .filter(|p| {
                std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.dev() != top.dev())
            })
            .collect();
        if mounts.is_empty() {
            crate::skip::skip("no mount below /dev");
            return;
        }
        let read = std::cell::RefCell::new(Vec::new());
        let get = |p: &Path, _: &CStr| -> io::Result<Option<Vec<u8>>> {
            read.borrow_mut().push(p.to_path_buf());
            Ok(Some(b"x".to_vec()))
        };
        let (es, _) = upper_entries(dev, &get);
        for m in &mounts {
            assert!(
                !read.borrow().iter().any(|p| p.starts_with(m)),
                "{} read",
                m.display()
            );
            let rel = m.strip_prefix(dev).unwrap();
            assert!(
                !es.iter().any(|e| e.rel.starts_with(rel)),
                "{} listed",
                m.display()
            );
        }
        assert!(!es.is_empty());
    }

    /// Each file type is its own kind (bs1-manifest compares `S_IFMT`).
    #[test]
    #[cfg(target_os = "linux")]
    fn kinds_are_exact() {
        let d = crate::testutil::TempDir::new("ovlorigin-kind");
        sh(d.path(), "mkfifo p && : > f && mkdir d && ln -s f l");
        let k = |n: &str| {
            Kind::of(
                std::fs::symlink_metadata(d.path().join(n))
                    .unwrap()
                    .file_type(),
            )
        };
        assert_eq!(
            [k("p"), k("f"), k("d"), k("l")],
            [Kind::Fifo, Kind::File, Kind::Dir, Kind::Link]
        );
        assert_eq!(
            Kind::of(std::fs::symlink_metadata("/dev/null").unwrap().file_type()),
            Kind::Char
        );
        assert_ne!(Kind::Fifo, Kind::Char);
    }

    /// The lower's file at a path, looked up from the lower's descriptor
    /// without following a link on the way.
    #[test]
    #[cfg(target_os = "linux")]
    fn stats_beneath_without_links() {
        use std::os::unix::fs::MetadataExt;
        let d = crate::testutil::TempDir::new("ovlorigin-stat");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let l = root.join("lower");
        std::fs::create_dir_all(l.join("ssh")).unwrap();
        std::fs::write(l.join("ssh/sshd_config"), "x").unwrap();
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::fs::write(root.join("elsewhere/sshd_config"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), l.join("viassh")).unwrap();
        std::os::unix::fs::symlink("ssh/sshd_config", l.join("link")).unwrap();
        let fd: std::os::fd::OwnedFd = std::fs::File::open(&l).unwrap().into();
        let md = std::fs::metadata(l.join("ssh/sshd_config")).unwrap();
        assert_eq!(
            stat_beneath(&fd, Path::new("ssh/sshd_config")).unwrap(),
            Some((md.dev(), md.ino()))
        );
        // The link itself, not what it names.
        let lk = std::fs::symlink_metadata(l.join("link")).unwrap();
        assert_eq!(
            stat_beneath(&fd, Path::new("link")).unwrap(),
            Some((lk.dev(), lk.ino()))
        );
        assert_eq!(
            stat_beneath(&fd, Path::new("viassh/sshd_config")).unwrap(),
            None
        );
        assert_eq!(stat_beneath(&fd, Path::new("ssh/nothing")).unwrap(), None);
        assert_eq!(stat_beneath(&fd, Path::new("link/x")).unwrap(), None);
        assert!(stat_beneath(&fd, Path::new("../lower/ssh")).is_err());
    }

    /// The helper end to end on a tmpfs-less test tree: no origin (an
    /// unprivileged test can't set trusted.*), the lower's handle read, and
    /// its arguments.
    #[test]
    fn helper_arguments() {
        let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(main(&s(&["only-one"])), 2);
        assert_eq!(main(&s(&["--source", "x", "/a", "/b"])), 2);
        assert_eq!(main(&s(&["--source-uuid", "x", "/a", "/b"])), 2);
        assert_eq!(main(&s(&["/a", "/b", "--what"])), 2);
        assert_eq!(main(&s(&["/a", "/b", "--entries"])), 2);
        assert_eq!(
            parse_args(&s(&["--entries", "-", "/a", "/b"]))
                .unwrap()
                .entries
                .as_deref(),
            Some("-")
        );
        let d = crate::testutil::TempDir::new("ovlorigin");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let (u, l) = (root.join("upper"), root.join("lower"));
        std::fs::create_dir_all(&u).unwrap();
        std::fs::create_dir_all(&l).unwrap();
        let (us, ls) = (
            u.to_string_lossy().into_owned(),
            l.to_string_lossy().into_owned(),
        );
        // Nothing to do, whatever the handle: no xattr.
        assert_eq!(main(&s(&["--source", "77:00", &us, &ls])), 0);
        // A link on the way: left (a warning), never followed.
        let link = root.join("link");
        std::os::unix::fs::symlink(&u, &link).unwrap();
        assert_eq!(main(&s(&[&link.to_string_lossy(), &ls])), 0);
        assert!(!plain_dir(&link).unwrap());
        assert!(plain_dir(&u).unwrap());
        assert!(!plain_dir(Path::new("relative")).unwrap_or(false));
    }

    /// As root (`cargo test -- --ignored decodes_on_the_lower`): a file's
    /// handle decodes, beneath a tmpfs over the lower, to the file at its
    /// path; with another generation, to nothing.
    #[test]
    #[ignore = "root only: mounts a tmpfs, open_by_handle_at"]
    #[cfg(target_os = "linux")]
    fn decodes_on_the_lower() {
        let d = crate::testutil::TempDir::new("ovlorigin-decode");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let etc = root.join("etc");
        std::fs::create_dir_all(etc.join("ssh")).unwrap();
        std::fs::write(etc.join("ssh/x"), "x").unwrap();
        let h = handle_at(None, &etc.join("ssh/x"), 0).unwrap();
        let ok = std::process::Command::new("mount")
            .args(["-t", "tmpfs", "bko-test", etc.to_str().unwrap()])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let fd = open_lower(&etc);
        let _ = std::process::Command::new("umount").arg(&etc).status();
        let fd = fd.unwrap();
        let at = stat_beneath(&fd, Path::new("ssh/x")).unwrap();
        assert!(at.is_some());
        let dd = decode(&fd, &h);
        assert_eq!(
            judge_entry(&dd, at, Some(Kind::File)),
            EntryVerdict::Own,
            "{dd:?}"
        );
        assert_eq!(
            judge_entry(&dd, at, Some(Kind::Link)),
            EntryVerdict::Unknown
        );
        assert_eq!(fd_handle(&fd).unwrap(), handle_at(None, &etc, 0).unwrap());
        let mut g = h.clone();
        let n = g.fid.len();
        g.fid[n - 4] ^= 0x5a;
        eprintln!(
            "{} -> {:?}; {} -> {:?}",
            h.text(),
            dd,
            g.text(),
            decode(&fd, &g)
        );
    }

    /// As root (`cargo test -- --ignored open_tree_sees_beneath`): with a
    /// tmpfs mounted over D/etc, `handle_beneath(D, "etc")` still names the
    /// directory under it, as dump needs for the booted rootfs's /etc under
    /// its overlay; the fs's s_uuid read where the kernel says.
    #[test]
    #[ignore = "root only: mounts a tmpfs"]
    #[cfg(target_os = "linux")]
    fn open_tree_sees_beneath() {
        let d = crate::testutil::TempDir::new("ovlorigin-beneath");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let etc = root.join("etc");
        std::fs::create_dir_all(&etc).unwrap();
        let before = handle_at(None, &etc, 0).unwrap();
        assert_eq!(handle_beneath(&root, "etc").unwrap(), before);
        let ok = std::process::Command::new("mount")
            .args(["-t", "tmpfs", "bko-test", etc.to_str().unwrap()])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let over = handle_at(None, &etc, 0);
        let beneath = handle_beneath(&root, "etc");
        let _ = std::process::Command::new("umount").arg(&etc).status();
        assert_ne!(over.ok(), Some(before.clone()));
        assert_eq!(beneath.unwrap(), before);
        eprintln!(
            "{}: {}; s_uuid {:?}",
            etc.display(),
            before.text(),
            fs_uuid(&root).map(|u| crate::bytes::uuid(&u))
        );
    }

    /// `view_beneath` shows what is under a mount, and lets nothing be written: no
    /// mount of the system's comes or goes by it.  As root of a user namespace.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_view_beneath_a_mount() {
        const INSIDE: &str = "BKO_VIEW_BENEATH";
        let d = crate::testutil::TempDir::new("ovlorigin-view");
        if std::env::var_os(INSIDE).is_none() {
            let unshare = || std::process::Command::new("unshare");
            if !unshare()
                .args(["-rm", "true"])
                .status()
                .is_ok_and(|s| s.success())
            {
                crate::skip::skip("no user namespace (unshare -rm)");
                return;
            }
            let test = "ovlorigin::tests::a_view_beneath_a_mount";
            let mut c = unshare();
            c.arg("-rm").arg(std::env::current_exe().unwrap());
            c.args(["--exact", test]).env(INSIDE, "1");
            let o = c.output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
            return;
        }
        let at = std::fs::canonicalize(d.path()).unwrap().join("photos");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("own"), "").unwrap();
        let mut mounts = Mounts(Vec::new());
        mounts.mount(&["-t", "tmpfs", "bko-test"], &at);
        std::fs::write(at.join("over"), "").unwrap();
        let table = || std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        let before = table();
        let (view, seen) = view_beneath(&at).unwrap();
        assert!(seen.join("own").exists() && !seen.join("over").exists());
        // (ENOSYS and EPERM would be no proof that it is read-only.)
        let e = std::fs::write(seen.join("new"), "").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::ReadOnlyFilesystem);
        assert_eq!(table(), before);
        drop(view);
        assert!(!seen.exists() && at.join("over").exists());
        assert_eq!(table(), before);
        assert!(view_beneath(Path::new("/")).is_err());
    }

    /// Mounts made by `restored_btrfs_end_to_end`, unmounted when dropped
    /// (last first): loop devices made by `mount -o loop` go with them.
    #[cfg(target_os = "linux")]
    struct Mounts(Vec<PathBuf>);

    #[cfg(target_os = "linux")]
    impl Mounts {
        fn mount(&mut self, args: &[&str], at: &Path) {
            std::fs::create_dir_all(at).unwrap();
            let ok = std::process::Command::new("mount")
                .args(args)
                .arg(at)
                .status()
                .unwrap()
                .success();
            assert!(ok, "mount {args:?} {}", at.display());
            self.0.push(at.to_path_buf());
        }

        /// A mount that may fail: whether it did.
        fn try_mount(&mut self, args: &[&str], at: &Path) -> bool {
            std::fs::create_dir_all(at).unwrap();
            let ok = std::process::Command::new("mount")
                .args(args)
                .arg(at)
                .status()
                .unwrap()
                .success();
            if ok {
                self.0.push(at.to_path_buf());
            }
            ok
        }

        fn umount(&mut self, at: &Path) {
            let ok = std::process::Command::new("umount")
                .arg(at)
                .status()
                .unwrap()
                .success();
            assert!(ok, "umount {}", at.display());
            self.0.retain(|p| p != at);
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Mounts {
        fn drop(&mut self) {
            for p in self.0.iter().rev() {
                let ok = std::process::Command::new("umount")
                    .arg(p)
                    .status()
                    .is_ok_and(|s| s.success());
                if !ok {
                    let _ = std::process::Command::new("umount")
                        .arg("-l")
                        .arg(p)
                        .status();
                }
            }
        }
    }

    /// `sh -c SCRIPT` in DIR, which must succeed.
    #[cfg(target_os = "linux")]
    fn sh(dir: &Path, script: &str) {
        let ok = std::process::Command::new("sh")
            .arg("-ec")
            .arg(script)
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "in {}: {script}", dir.display());
    }

    /// The lower tree both "filesystems" get: (path, contents), directories
    /// ending in `/`, links as `->TARGET`.  Hard links: `hl2` is `hl1`.
    #[cfg(target_os = "linux")]
    const LOWER: &[(&str, &str)] = &[
        ("machine-id", "src-machine-id\n"),
        ("hostname", "steamdeck\n"),
        ("os-release", "ID=steamos\n"),
        ("brlapi.key", "key\n"),
        ("mvme", "moved metacopy\n"),
        ("af", "renamed after a data copy-up\n"),
        ("gone", "deleted from the lower\n"),
        ("hl1", "hard linked\n"),
        ("lk", "->machine-id"),
        ("lkabs", "->/etc/machine-id"),
        ("lkup", "->../etc/hostname"),
        ("cups/", ""),
        ("cups/printers.conf", "printers\n"),
        ("cups/classes.conf", "classes\n"),
        ("ssh/", ""),
        ("ssh/sshd_config", "PermitRootLogin no\n"),
        ("dirmv/", ""),
        ("dirmv/f", "in a renamed dir\n"),
        ("dirmv/keep", "untouched in a renamed dir\n"),
        ("deep/", ""),
        ("deep/dd/", ""),
        ("deep/dd/x", "moved across dirs\n"),
    ];

    /// A lower file's name that isn't UTF-8 (Latin-1 "café").
    #[cfg(target_os = "linux")]
    const NON_UTF8: &[u8] = b"caf\xe9";

    /// A lower directory below three 200-byte names: an absolute redirect
    /// to it is past 512 bytes (the kernel itself writes none past its
    /// `redirect_max`, 256 by default, but reads any).
    #[cfg(target_os = "linux")]
    fn long_dir() -> String {
        format!(
            "long/{}/{}/{}/deep",
            "a".repeat(200),
            "b".repeat(200),
            "c".repeat(200)
        )
    }

    /// NAME set to V on P, created or replaced, not following a link (a
    /// test's; `set_xattr` only replaces the origin).
    #[cfg(target_os = "linux")]
    fn put_xattr(p: &Path, name: &CStr, v: &[u8]) {
        let c = cpath(p).unwrap();
        // SAFETY: C and NAME are NUL-terminated; V is readable for its
        // length, which is passed.
        let rc =
            unsafe { linux::lsetxattr(c.as_ptr(), name.as_ptr(), v.as_ptr().cast(), v.len(), 0) };
        assert_eq!(rc, 0, "{}: {}", p.display(), io::Error::last_os_error());
    }

    /// LOWER made below DIR, in ORDER (its indexes; then the hard link, a
    /// named pipe, a name that isn't UTF-8 and the long directory).
    #[cfg(target_os = "linux")]
    fn make_lower(dir: &Path, order: &[usize]) {
        std::fs::create_dir_all(dir).unwrap();
        for i in order {
            let (p, c) = LOWER[*i];
            let path = dir.join(p.trim_end_matches('/'));
            if p.ends_with('/') {
                std::fs::create_dir_all(&path).unwrap();
            } else if let Some(t) = c.strip_prefix("->") {
                std::os::unix::fs::symlink(t, &path).unwrap();
            } else {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, c).unwrap();
            }
        }
        std::fs::hard_link(dir.join("hl1"), dir.join("hl2")).unwrap();
        sh(dir, "mkfifo fifo");
        {
            use std::os::unix::ffi::OsStrExt;
            std::fs::write(dir.join(OsStr::from_bytes(NON_UTF8)), "latin-1 name\n").unwrap();
        }
        let deep = dir.join(long_dir());
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("x"), "deep below long names\n").unwrap();
    }

    /// What `read_all` read: each file's bytes and `st_ino`, by path.
    #[cfg(target_os = "linux")]
    type Reads = std::collections::BTreeMap<String, (Vec<u8>, u64)>;

    /// Every file below DIR read (regular files' bytes, links' targets),
    /// with its (`st_ino`) and the errors, by path.
    #[cfg(target_os = "linux")]
    fn read_all(dir: &Path) -> (Reads, Vec<String>) {
        use std::os::unix::fs::MetadataExt;
        let (mut out, mut errs) = (std::collections::BTreeMap::new(), Vec::new());
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            let rd = match std::fs::read_dir(&d) {
                Ok(rd) => rd,
                Err(e) => {
                    errs.push(format!("{}: {e}", d.display()));
                    continue;
                }
            };
            for de in rd {
                let p = de.unwrap().path();
                let rel = p.strip_prefix(dir).unwrap().to_string_lossy().into_owned();
                let md = match std::fs::symlink_metadata(&p) {
                    Ok(m) => m,
                    Err(e) => {
                        errs.push(format!("{rel}: stat: {e}"));
                        continue;
                    }
                };
                let body = if md.is_dir() {
                    todo.push(p.clone());
                    Ok(Vec::new())
                } else if std::os::unix::fs::FileTypeExt::is_fifo(&md.file_type()) {
                    // Never opened: a read would wait for a writer.
                    Ok(b"(fifo)".to_vec())
                } else if md.file_type().is_symlink() {
                    std::fs::read_link(&p).map(|t| t.to_string_lossy().as_bytes().to_vec())
                } else {
                    std::fs::read(&p)
                };
                match body {
                    Ok(b) => {
                        out.insert(rel, (b, md.ino()));
                    }
                    Err(e) => errs.push(format!("{rel}: {e}")),
                }
            }
        }
        (out, errs)
    }

    /// As root, the main proof (`BKO_OVL_BTRFS=BLANK.img cargo test --
    /// --ignored --nocapture restored_btrfs_end_to_end`; BLANK.img a freshly
    /// made btrfs image, else `mkfs.btrfs` makes one): a btrfs "rootfs" with
    /// /etc and an ext4 "var" with the upper, overlaid as `SteamOS` 3.8
    /// does (`index=on,redirect_dir=on,metacopy=on`), entries copied up
    /// every way (data, metacopy, a renamed metacopy file and directories,
    /// relative and absolute redirects, hard links through the index, a
    /// symlink, a file renamed after a data copy-up, one whose lower file
    /// went); dump's pairing; then the "restore": the same filesystem made
    /// anew (same fsid) with other files first, so every inode is another
    /// (and the old handles may decode to unrelated ones), the upper copied
    /// with its xattrs.  ovl-origin with the dump's pairs; each rewritten
    /// value is the kernel's own (a fresh copy-up of the same files on the
    /// restored lower), and the overlay then mounts with the index on and
    /// every file reads.
    #[test]
    #[ignore = "root only: loop devices, btrfs, overlayfs"]
    #[cfg(target_os = "linux")]
    #[allow(clippy::too_many_lines)]
    fn restored_btrfs_end_to_end() {
        use std::collections::BTreeMap;
        use std::os::unix::fs::MetadataExt;
        let d = crate::testutil::TempDir::new("ovlorigin-e2e");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let mut m = Mounts(Vec::new());
        let (src_img, rst_img, var_img) = (
            root.join("src.img"),
            root.join("rst.img"),
            root.join("var.img"),
        );
        if let Some(b) = std::env::var_os("BKO_OVL_BTRFS") {
            std::fs::copy(&b, &src_img).unwrap();
        } else {
            std::fs::File::create(&src_img)
                .unwrap()
                .set_len(160 << 20)
                .unwrap();
            let ok = std::process::Command::new("mkfs.btrfs")
                .args(["-q", "-f"])
                .arg(&src_img)
                .status()
                .is_ok_and(|s| s.success());
            assert!(
                ok,
                "mkfs.btrfs failed or isn't there: give a blank btrfs image as BKO_OVL_BTRFS"
            );
        }
        std::fs::copy(&src_img, &rst_img).unwrap();
        std::fs::File::create(&var_img)
            .unwrap()
            .set_len(64 << 20)
            .unwrap();
        sh(&root, "mkfs.ext4 -q -F var.img");
        let (rootfs, var, ovl) = (root.join("rootfs"), root.join("var"), root.join("ovl"));
        let s = |p: &Path| p.to_str().unwrap().to_string();
        m.mount(&["-o", "loop", &s(&src_img)], &rootfs);
        m.mount(&["-o", "loop", &s(&var_img)], &var);
        let lower = rootfs.join("etc");
        let n = LOWER.len();
        make_lower(&lower, &(0..n).collect::<Vec<_>>());
        sh(&root, "sync");
        let (upper, work) = (var.join("upper"), var.join("work"));
        std::fs::create_dir_all(&upper).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let opts = |u: &Path, w: &Path, l: &Path| {
            format!(
                "lowerdir={},upperdir={},workdir={},index=on,redirect_dir=on,metacopy=on",
                l.display(),
                u.display(),
                w.display()
            )
        };
        m.mount(
            &[
                "-t",
                "overlay",
                "overlay",
                "-o",
                &opts(&upper, &work, &lower),
            ],
            &ovl,
        );
        sh(
            &ovl,
            "echo changed > machine-id
             chmod 600 cups/printers.conf brlapi.key
             echo 'PermitRootLogin yes' > ssh/sshd_config
             chmod 600 mvme && mv mvme mvme2
             echo changed > dirmv/f && mv dirmv dirmv2
             mv deep/dd ddtop
             echo more >> af && mv af af2
             echo more >> gone
             echo more >> hl1 && touch hl2
             ln hl1 hl3
             chown -h 1:1 lk lkabs lkup fifo
             chmod 600 \"$(printf 'caf\\351')\"
             echo new > brand-new",
        );
        m.umount(&ovl);
        // The source's lower file `gone` goes (an update would replace it).
        std::fs::remove_file(lower.join("gone")).unwrap();
        sh(&root, "sync");
        let fsid = fs_uuid(&lower).unwrap();
        let root_h = handle_beneath(&rootfs, "etc").unwrap();
        // A directory renamed across directories from below long names, as
        // the kernel would copy it up with a larger redirect_max: its
        // absolute redirect is past 512 bytes.
        let long = long_dir();
        let long_v = encode(&Fb {
            flags: cpu_endian(),
            uuid: fsid,
            handle: handle_beneath(&rootfs, &format!("etc/{long}")).unwrap(),
        })
        .unwrap();
        std::fs::create_dir(upper.join("longtop")).unwrap();
        // Its old place whited out, as the kernel's rename leaves it (else
        // one lower directory would show at two paths: ESTALE).
        let old = upper.join(&long);
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        sh(old.parent().unwrap(), "mknod deep c 0 0");
        put_xattr(&upper.join("longtop"), XATTR_C, &long_v);
        put_xattr(
            &upper.join("longtop"),
            REDIRECT_C,
            format!("/{long}").as_bytes(),
        );
        assert!(long.len() > 512);
        // Another filesystem mounted below the upper, its root and a file
        // with origins: neither read nor listed.
        let mnt = upper.join("mnt");
        m.mount(&["-t", "tmpfs", "tmpfs"], &mnt);
        put_xattr(&mnt, XATTR_C, &long_v);
        std::fs::write(mnt.join("f"), "x").unwrap();
        put_xattr(&mnt.join("f"), XATTR_C, &long_v);
        // dump.
        let walk = read_upper(&upper).unwrap();
        let (entries, errs) = (walk.entries.clone(), &walk.errors);
        // The dump's etc_origins_walk_errors: none.
        assert!(!walk.absent);
        assert_eq!(errs.len(), 0, "{errs:?}");
        // Its etc_origins_walk_started: SECS.NNNNNNNNN, the coarse clock,
        // so not after the fine one now, and at or before the ctime of an
        // inode a copy-up renames into the upper after the walk (made in
        // the workdir, its xattr set, stat'ed so a multigrain kernel gives
        // the rename a fine ctime, then renamed in): bs1-manifest's race
        // rule holds for it.
        let ns = |t: &str| -> i128 {
            let (a, b) = t.split_once('.').unwrap();
            assert_eq!(b.len(), 9, "{t}");
            a.parse::<i128>().unwrap() * 1_000_000_000 + b.parse::<i128>().unwrap()
        };
        let started = ns(&walk.started);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i128;
        assert!(
            started <= now && now - started < 60_000_000_000,
            "{}",
            walk.started
        );
        let late = work.join("late");
        std::fs::write(&late, "x").unwrap();
        put_xattr(&late, XATTR_C, &long_v);
        let _ = std::fs::symlink_metadata(&late).unwrap().ctime_nsec();
        std::fs::rename(&late, upper.join("late")).unwrap();
        let md = std::fs::symlink_metadata(upper.join("late")).unwrap();
        let ctime = i128::from(md.ctime()) * 1_000_000_000 + i128::from(md.ctime_nsec());
        eprintln!(
            "walk started {}; late copy-up's ctime {}.{:09}",
            walk.started,
            md.ctime(),
            md.ctime_nsec()
        );
        assert!(
            ctime >= started,
            "late ctime {ctime} before the walk's start {started}"
        );
        std::fs::remove_file(upper.join("late")).unwrap();
        assert!(
            !entries.iter().any(|e| e.rel.starts_with("mnt")),
            "another filesystem's entries listed"
        );
        m.umount(&mnt);
        std::fs::remove_dir(&mnt).unwrap();
        let (pairs, unpaired, errs) = pair_lower(&entries, &rootfs, "etc", Some(fsid)).unwrap();
        assert!(errs.is_empty(), "{errs:?}");
        for e in &entries {
            eprintln!(
                "source upper: {} ({:?}{}, lower {:?}): {}",
                e.rel.display(),
                e.kind,
                if e.metacopy { ", metacopy" } else { "" },
                e.lower,
                hex(&e.origin)
            );
        }
        let lossy = |p: &Path| p.to_string_lossy().into_owned();
        let paired: Vec<(String, String)> = pairs
            .iter()
            .map(|p| (lossy(&p.path), lossy(&p.lower)))
            .collect();
        let left: Vec<(String, &str)> = unpaired
            .iter()
            .map(|u| (lossy(&u.path), u.why.code()))
            .collect();
        eprintln!("paired: {paired:?}; unpaired: {left:?}");
        // Each entry is paired or named as seen and left, never both
        // (bs1-manifest's etc_origins_seen_unpaired).
        assert_eq!(pairs.len() + unpaired.len(), entries.len());
        for e in &entries {
            let (is_paired, is_left) = (
                pairs.iter().any(|x| x.path == e.rel),
                unpaired.iter().any(|x| x.path == e.rel),
            );
            assert!(
                is_paired != is_left,
                "{}: paired {is_paired}, seen unpaired {is_left}",
                e.rel.display()
            );
        }
        let non_utf8 = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(OsStr::from_bytes(NON_UTF8))
        };
        for want in [
            ("longtop".to_string(), long.clone()),
            (lossy(&non_utf8), lossy(&non_utf8)),
        ] {
            assert!(paired.contains(&want), "{want:?} not in {paired:?}");
        }
        for want in [
            ("machine-id", "machine-id"),
            ("cups", "cups"),
            ("cups/printers.conf", "cups/printers.conf"),
            ("brlapi.key", "brlapi.key"),
            ("ssh", "ssh"),
            ("ssh/sshd_config", "ssh/sshd_config"),
            ("mvme2", "mvme"),
            ("dirmv2", "dirmv"),
            ("dirmv2/f", "dirmv/f"),
            ("deep", "deep"),
            ("ddtop", "deep/dd"),
            ("hl1", "hl1"),
            ("hl2", "hl2"),
            ("lk", "lk"),
            ("lkabs", "lkabs"),
            ("lkup", "lkup"),
            ("fifo", "fifo"),
        ] {
            let want = (want.0.to_string(), want.1.to_string());
            assert!(paired.contains(&want), "{want:?} not in {paired:?}");
        }
        // Renamed after a data copy-up (no redirect: its origin names af),
        // one whose lower file went, and a hard link made in the upper (no
        // lower file at its path; its inode is hl1's): not paired.
        for p in ["af2", "gone", "hl3"] {
            assert!(entries.iter().any(|e| e.rel == Path::new(p)), "{p}");
            assert!(!paired.iter().any(|(x, _)| *x == p), "{p}");
        }
        for want in [
            ("af2", "no-lower-file"),
            ("gone", "no-lower-file"),
            ("hl3", "no-lower-file"),
        ] {
            assert!(
                left.contains(&(want.0.to_string(), want.1)),
                "{want:?} not in {left:?}"
            );
        }
        let source_reads = {
            m.mount(
                &[
                    "-t",
                    "overlay",
                    "overlay",
                    "-o",
                    &format!("{},ro", opts(&upper, &work, &lower)),
                ],
                &ovl,
            );
            let r = read_all(&ovl);
            m.umount(&ovl);
            assert!(r.1.is_empty(), "{:?}", r.1);
            r.0
        };
        m.umount(&rootfs);

        // The restore: the rootfs made anew, other files first (every
        // inode another); the upper copied with its xattrs and hard links,
        // the work dir wiped (as SteamOS's hooks do at every boot).
        m.mount(&["-o", "loop", &s(&rst_img)], &rootfs);
        for i in 0..40 {
            std::fs::write(rootfs.join(format!("fill{i:02}")), "f").unwrap();
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.reverse();
        // Directories before what is in them.
        order.sort_by_key(|i| LOWER[*i].0.matches('/').count());
        make_lower(&lower, &order);
        std::fs::remove_file(lower.join("gone")).unwrap();
        sh(&root, "sync");
        assert_eq!(fs_uuid(&lower).unwrap(), fsid);
        sh(
            &var,
            "cp -a upper upper.new && rm -rf upper work && mv upper.new upper && mkdir work && cp -a upper upper.rootonly && mkdir work.rootonly",
        );
        let lfd = open_lower(&lower).unwrap();
        let mut stale_other = Vec::new();
        for e in entries.iter().filter(|e| e.kind != Kind::Dir) {
            let d = decode(&lfd, &tried_handle(&e.origin, Some(fsid)).unwrap());
            if let Decoded::Inode(..) = d {
                stale_other.push(e.rel.display().to_string());
            }
        }
        eprintln!("source origins that decode to some restored inode: {stale_other:?}");
        // With the index on, the restored overlay doesn't mount as it is.
        assert!(!m.try_mount(
            &[
                "-t",
                "overlay",
                "overlay",
                "-o",
                &opts(&upper, &work, &lower)
            ],
            &ovl
        ));

        // The root alone (what ovl-origin did before): what reads.
        let args = |u: &Path| Args {
            source: Some(root_h.clone()),
            source_uuid: Some(fsid),
            what: Some("test".into()),
            entries: None,
            upper_absent: false,
            upper: s(u),
            lower: s(&lower),
        };
        assert_eq!(run(&args(&var.join("upper.rootonly")), None), 0);
        m.mount(
            &[
                "-t",
                "overlay",
                "overlay",
                "-o",
                &opts(
                    &var.join("upper.rootonly"),
                    &var.join("work.rootonly"),
                    &lower,
                ),
            ],
            &ovl,
        );
        let (_, errs) = read_all(&ovl);
        m.umount(&ovl);
        eprintln!("with the root's origin alone rewritten, reads that fail: {errs:?}");

        // ovl-origin with the dump's pairs, the JSON way (the name that
        // isn't UTF-8 in hex).
        let json = crate::json::Value::Arr(pairs.iter().map(Paired::json).collect()).compact();
        assert!(
            json.contains(&format!(
                r#""path_hex":"{}","lower_hex":"{}""#,
                hex(NON_UTF8),
                hex(NON_UTF8)
            )),
            "{json}"
        );
        let (map, bad) = read_pairs(&json);
        assert!(bad.is_empty());
        assert_eq!(run(&args(&upper), Some(&map)), 0);
        let get = |p: &Path| get_xattr(p).unwrap();
        for p in &pairs {
            let (h, ..) = lower_lookup(&lfd, &p.lower).unwrap().unwrap();
            let want = encode(&Fb {
                flags: cpu_endian(),
                uuid: fsid,
                handle: h,
            })
            .unwrap();
            assert_eq!(
                get(&upper.join(&p.path)),
                Some(want),
                "{}",
                p.path.display()
            );
        }
        for p in ["af2", "gone"] {
            let e = entries.iter().find(|e| e.rel == Path::new(p)).unwrap();
            assert_eq!(get(&upper.join(p)), Some(e.origin.clone()), "{p} left");
        }
        // The upper-only hard link is hl1's inode: rewritten with it.
        assert_eq!(get(&upper.join("hl3")), get(&upper.join("hl1")));
        // A second run: everything current, nothing written.
        let before: BTreeMap<PathBuf, Option<Vec<u8>>> = pairs
            .iter()
            .map(|p| (p.path.clone(), get(&upper.join(&p.path))))
            .collect();
        assert_eq!(run(&args(&upper), Some(&map)), 0);
        for (p, v) in &before {
            assert_eq!(&get(&upper.join(p)), v, "{}", p.display());
        }

        // The kernel's own values: the same files copied up afresh on the
        // restored lower.
        let (ku, kw) = (var.join("kupper"), var.join("kwork"));
        std::fs::create_dir_all(&ku).unwrap();
        std::fs::create_dir_all(&kw).unwrap();
        m.mount(
            &["-t", "overlay", "overlay", "-o", &opts(&ku, &kw, &lower)],
            &ovl,
        );
        sh(
            &ovl,
            "echo changed > machine-id
             chmod 600 cups/printers.conf brlapi.key
             echo 'PermitRootLogin yes' > ssh/sshd_config
             chmod 600 mvme
             echo changed > dirmv/f
             chmod 700 deep/dd
             echo more >> hl1 && touch hl2
             chown -h 1:1 lk lkabs lkup fifo
             chmod 600 \"$(printf 'caf\\351')\"
             chmod 700 long/*/*/*/deep",
        );
        m.umount(&ovl);
        let kpath = |p: &Path| -> (PathBuf, PathBuf) { (p.to_path_buf(), p.to_path_buf()) };
        for (ours, kernels) in [
            kpath(&non_utf8),
            (PathBuf::from("longtop"), PathBuf::from(&long)),
        ] {
            let k = get(&ku.join(&kernels));
            assert!(
                k.is_some(),
                "the kernel wrote no origin on {}",
                kernels.display()
            );
            assert_eq!(
                get(&upper.join(&ours)),
                k,
                "{} vs the kernel's",
                ours.display()
            );
        }
        for (ours, kernels) in [
            ("machine-id", "machine-id"),
            ("cups", "cups"),
            ("cups/printers.conf", "cups/printers.conf"),
            ("brlapi.key", "brlapi.key"),
            ("ssh", "ssh"),
            ("ssh/sshd_config", "ssh/sshd_config"),
            ("mvme2", "mvme"),
            ("dirmv2", "dirmv"),
            ("dirmv2/f", "dirmv/f"),
            ("deep", "deep"),
            ("ddtop", "deep/dd"),
            ("hl1", "hl1"),
            ("hl2", "hl2"),
            ("lk", "lk"),
            ("lkabs", "lkabs"),
            ("lkup", "lkup"),
            ("fifo", "fifo"),
        ] {
            let k = get(&ku.join(kernels));
            assert!(k.is_some(), "the kernel wrote no origin on {kernels}");
            assert_eq!(
                get(&upper.join(ours)),
                k,
                "{ours} vs the kernel's {kernels}"
            );
        }

        // The restored overlay, as SteamOS 3.8 mounts it: every file reads,
        // with the source's contents.
        m.mount(
            &[
                "-t",
                "overlay",
                "overlay",
                "-o",
                &opts(&upper, &work, &lower),
            ],
            &ovl,
        );
        let (got, errs) = read_all(&ovl);
        assert!(errs.is_empty(), "{errs:?}");
        let strip = |m: &Reads| -> BTreeMap<String, Vec<u8>> {
            m.iter().map(|(k, v)| (k.clone(), v.0.clone())).collect()
        };
        assert_eq!(strip(&got), strip(&source_reads));
        assert_eq!(got["cups/printers.conf"].0, b"printers\n");
        assert_eq!(got["mvme2"].0, b"moved metacopy\n");
        assert_eq!(got["ddtop/x"].0, b"moved across dirs\n");
        assert_eq!(got["dirmv2/keep"].0, b"untouched in a renamed dir\n");
        assert_eq!(got["hl1"].1, got["hl2"].1, "hard links: one inode");
        assert_eq!(got["hl1"].1, got["hl3"].1, "hard links: one inode");
        assert_eq!(got["longtop/x"].0, b"deep below long names\n");
        assert_eq!(got["caf\u{fffd}"].0, b"latin-1 name\n");
        // A copied-up file now has its restored lower file's inode number
        // (as after a fresh copy-up), when overlayfs maps it so.
        let lo = std::fs::metadata(lower.join("machine-id")).unwrap().ino();
        eprintln!(
            "machine-id: st_ino {} through the overlay, {lo} on the restored lower",
            got["machine-id"].1
        );
        m.umount(&ovl);
    }
}
