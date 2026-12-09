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
//! Only the upper root's origin is rewritten (what the user approved).  The
//! copied-up entries inside the upper carry origins too (r8: 17 a slot),
//! naming the source's inodes.  The kernel treats a handle it can't decode
//! (ESTALE: no inode with that number and generation) as "origin unknown"
//! (`ovl_check_origin` returns 0), and checks no other origin at mount.  But
//! a non-directory's origin that does decode on the restored lower (btrfs
//! decodes on objectid and generation, and load keeps the fsid) names an
//! unrelated inode: overlayfs takes it as the copy-up origin, and with the
//! index on a metacopy file's lookup then compares it with the lower file at
//! its path (`ovl_verify_origin`) and fails with ESTALE.  So each such
//! entry is tried on the restored lower (`open_by_handle_at(2)`) and one that
//! decodes to another inode than its own lower file is named in a warning,
//! and left as it was (`check_entries`).  The index dir is in the work dir,
//! which `SteamOS`'s hooks wipe at every boot.
//!
//! The restored lower is read beneath anything mounted over it (a detached,
//! non-recursive `open_tree(2)` clone of the mount it is in), as dump reads
//! the source's.

use std::ffi::CStr;
use std::io;
use std::path::{Path, PathBuf};

/// The xattr (a mount with `userxattr` uses `user.overlay.origin`; `SteamOS`
/// doesn't).
pub const XATTR: &str = "trusted.overlay.origin";
const XATTR_C: &CStr = c"trusted.overlay.origin";
/// A metacopy file's mark (its data is still the lower file's).
const METACOPY_C: &CStr = c"trusted.overlay.metacopy";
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

/// HEX's bytes (lower or upper case); None for an odd length or a
/// non-digit.
pub fn unhex(h: &str) -> Option<Vec<u8>> {
    if h.len() % 2 != 0 {
        return None;
    }
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(h.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A UUID's text (with or without dashes) as its 16 bytes.
pub fn uuid_bytes(s: &str) -> Option<[u8; 16]> {
    let v = unhex(&s.replace('-', ""))?;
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
    /// It names this inode (`st_dev`, `st_ino`).
    Inode(u64, u64),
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
    /// It decodes to nothing: "origin unknown", as the kernel takes it.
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
/// wouldn't try (`ovl_check_fb_len`, `ovl_uuid_match`).  A null UUID is tried
/// (the mount may have `uuid=off`), and so is any UUID when the lower's isn't
/// known: a warning too many rather than one too few.
pub fn tried_handle(origin: &[u8], lower_uuid: Option<[u8; 16]>) -> Option<Handle> {
    let fb = parse(origin).ok()?;
    if fb.flags & FLAG_ANY_ENDIAN == 0 && fb.flags & FLAG_BIG_ENDIAN != cpu_endian() {
        return None;
    }
    if fb.uuid != [0u8; 16] && lower_uuid.is_some_and(|u| u != fb.uuid) {
        return None;
    }
    Some(fb.handle)
}

/// The verdict on an entry whose origin the kernel tries (`tried_handle`),
/// from what it decoded to and the (`st_dev`, `st_ino`) of the lower's file
/// at the entry's path, without following a link (None: there is none).
pub fn judge_entry(d: &Decoded, at_path: Option<(u64, u64)>) -> EntryVerdict {
    match d {
        Decoded::Stale => EntryVerdict::Unknown,
        Decoded::Failed(e) => EntryVerdict::Unchecked(e.clone()),
        Decoded::Inode(dev, ino) if at_path == Some((*dev, *ino)) => EntryVerdict::Own,
        Decoded::Inode(..) => EntryVerdict::Other {
            lower_file: at_path.is_some(),
        },
    }
}

/// An xattr reader: PATH's NAME (None: it has none), not following a link.
type XattrGet<'a> = dyn Fn(&Path, &CStr) -> io::Result<Option<Vec<u8>>> + 'a;

/// A non-directory in an upper dir with an origin of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its path below the upper root.
    pub rel: PathBuf,
    pub origin: Vec<u8>,
    /// Whether it is a metacopy file (`trusted.overlay.metacopy`).
    pub metacopy: bool,
}

/// The non-directories below UPPER that have a non-empty origin (read by
/// GET, PATH and NAME), sorted, with the walk's errors: links aren't
/// followed, and a directory on another filesystem than UPPER's isn't
/// entered.
fn upper_entries(upper: &Path, get: &XattrGet<'_>) -> (Vec<Entry>, Vec<String>) {
    use std::os::unix::fs::MetadataExt;
    let (mut out, mut errs) = (Vec::new(), Vec::new());
    let dev = match std::fs::symlink_metadata(upper) {
        Ok(m) => m.dev(),
        Err(e) => return (out, vec![format!("{}: {e}", upper.display())]),
    };
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        let dir = upper.join(&rel);
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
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
                Err(e) => {
                    errs.push(format!("{}: {e}", p.display()));
                    continue;
                }
            };
            if md.is_dir() {
                if md.dev() == dev {
                    todo.push(r);
                }
                continue;
            }
            match get(&p, XATTR_C) {
                Ok(Some(v)) if !v.is_empty() => out.push(Entry {
                    rel: r,
                    origin: v,
                    metacopy: matches!(get(&p, METACOPY_C), Ok(Some(_))),
                }),
                Ok(_) => {}
                Err(e) => errs.push(format!("{}: {XATTR}: {e}", p.display())),
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    (out, errs)
}

/// `bko-holt ovl-origin`'s arguments.
#[derive(Debug, Default, PartialEq)]
struct Args {
    source: Option<Handle>,
    source_uuid: Option<[u8; 16]>,
    what: Option<String>,
    upper: String,
    lower: String,
}

const USAGE: &str =
    "usage: bko-holt ovl-origin [--source TYPE:HEX] [--source-uuid UUID] [--what TEXT] UPPER LOWER";

/// ARGS read, or what is wrong with them.
fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut pos = Vec::new();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        if !matches!(x.as_str(), "--source" | "--source-uuid" | "--what") {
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
            _ => a.what = Some(v.clone()),
        }
    }
    let [upper, lower] = <[String; 2]>::try_from(pos).map_err(|_| USAGE.to_string())?;
    a.upper = upper;
    a.lower = lower;
    Ok(a)
}

/// `bko-holt ovl-origin [--source TYPE:HEX] [--source-uuid UUID] [--what
/// TEXT] UPPER LOWER`: UPPER's origin decided (`decide`) and, if so,
/// rewritten to name LOWER, with `lsetxattr(2)` (`XATTR_REPLACE`): nothing
/// else of UPPER changes but its ctime.  Then the copied-up non-directories
/// below UPPER whose origins decode on LOWER to another inode than their own
/// lower file are named in warnings, and left as they are (`check_entries`).
/// UPPER and LOWER must be directories with no symbolic link on their way
/// (the restored tree's links are never followed out of it); LOWER is read
/// beneath anything mounted over it (`open_lower`).  Prints what it did; a
/// value left as it was, or a write that failed, is a warning (stderr, exit
/// status 0: the boot stage's other steps still run).  Exit status 2 for bad
/// arguments.
pub fn main(args: &[String]) -> u8 {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("bko-holt ovl-origin: {e}");
            return 2;
        }
    };
    let (upper, lower) = (a.upper.as_str(), a.lower.as_str());
    let what = a.what.as_deref().unwrap_or("the overlay");
    let leave = |why: &str| {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: {XATTR} on {upper} left as the source had it: {why}; with the inodes index on (index=on, or no index= option and a kernel with CONFIG_OVERLAY_FS_INDEX=y) the mount then fails with ESTALE (\"failed to verify upper root origin\"): remove the xattr (setfattr -x {XATTR} {upper}) and the kernel writes the right one"
        );
    };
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
            "bko-holt ovl-origin: warning: {what}: {} entries below {upper} couldn't be read for their {XATTR} (first: {first}); their origins aren't checked",
            errs.len()
        );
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
                    "bko-holt ovl-origin: warning: {what}: the {XATTR} of {} copied-up entries below {upper} aren't checked: {why}",
                    entries.len()
                );
            }
            return 0;
        }
    };
    let lower_uuid = fs_uuid_fd(&lfd).ok();
    if let Some(origin) = origin {
        root_origin(&a, what, &origin, &lfd, lower_uuid, &leave);
    }
    check_entries(what, upper, lower, &lfd, lower_uuid, &entries);
    0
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

/// The copied-up non-directories ENTRIES below UPPER, each origin tried on
/// the restored lower LOWER (open as LFD, its `s_uuid` `LOWER_UUID`): one
/// that decodes to another inode than LOWER's file at its path is named in
/// a warning (overlayfs would take that inode as its copy-up origin, and a
/// metacopy file's lookup fails with ESTALE with the index on).  Nothing is
/// changed: only the upper root's origin is rewritten.  A count of each
/// verdict goes to stdout.
fn check_entries(
    what: &str,
    upper: &str,
    lower: &str,
    lfd: &std::os::fd::OwnedFd,
    lower_uuid: Option<[u8; 16]>,
    entries: &[Entry],
) {
    if entries.is_empty() {
        return;
    }
    let (mut not_tried, mut unknown, mut own, mut other) = (0usize, 0usize, 0usize, 0usize);
    let mut unchecked: Vec<String> = Vec::new();
    for e in entries {
        let rel = e.rel.display();
        let Some(h) = tried_handle(&e.origin, lower_uuid) else {
            not_tried += 1;
            continue;
        };
        let d = decode(lfd, &h);
        let at = match stat_beneath(lfd, &e.rel) {
            Ok(x) => x,
            Err(err) => {
                unchecked.push(format!("{lower}/{rel}: {err}"));
                continue;
            }
        };
        match judge_entry(&d, at) {
            EntryVerdict::NotTried => not_tried += 1,
            EntryVerdict::Unknown => unknown += 1,
            EntryVerdict::Own => own += 1,
            EntryVerdict::Unchecked(why) => unchecked.push(format!("{upper}/{rel}: {why}")),
            EntryVerdict::Other { .. } => {
                other += 1;
                if other > NAMED {
                    continue;
                }
                let ino = match d {
                    Decoded::Inode(_, i) => i,
                    _ => 0,
                };
                let (not_own, then) = match at {
                    Some((_, li)) if e.metacopy => (
                        format!("not {lower}/{rel} (inode {li})"),
                        "a metacopy file: with the inodes index on, its lookup fails with ESTALE (ovl_verify_origin)",
                    ),
                    Some((_, li)) => (
                        format!("not {lower}/{rel} (inode {li})"),
                        "overlayfs takes that unrelated inode as its copy-up origin",
                    ),
                    None => (
                        format!("and {lower}/{rel} doesn't exist"),
                        "overlayfs takes that unrelated inode as its copy-up origin",
                    ),
                };
                eprintln!(
                    "bko-holt ovl-origin: warning: {what}: {upper}/{rel}: its {XATTR}, kept as the source had it, names inode {ino} of the restored lower, {not_own}: {then}; only the upper root's origin is rewritten, so this one is left as it is (setfattr -x {XATTR} on it would make it \"origin unknown\")"
                );
            }
        }
    }
    if other > NAMED {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: and {} more entries below {upper} like those",
            other - NAMED
        );
    }
    if let Some(first) = unchecked.first() {
        eprintln!(
            "bko-holt ovl-origin: warning: {what}: the {XATTR} of {} copied-up entries below {upper} couldn't be checked against the restored lower (first: {first})",
            unchecked.len()
        );
    }
    println!(
        "ovl-origin: {what}: {} copied-up non-directories below {upper} have a {XATTR}: {unknown} decode to nothing on the restored lower (\"origin unknown\" to the kernel), {own} to their own lower file, {other} to another inode (warned), {not_tried} aren't tried on it (another filesystem or encoding), {} not checked",
        entries.len(),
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

/// P's NAME xattr (None: it has none), not following a link P is.
#[cfg(target_os = "linux")]
fn get_xattr_named(p: &Path, name: &CStr) -> io::Result<Option<Vec<u8>>> {
    let c = cpath(p)?;
    let mut buf = vec![0u8; 512];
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
    if n < 0 {
        let e = io::Error::last_os_error();
        return if e.raw_os_error() == Some(linux::ENODATA) {
            Ok(None)
        } else {
            Err(e)
        };
    }
    buf.truncate(n.unsigned_abs());
    Ok(Some(buf))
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
    let nr = linux::NAME_TO_HANDLE_AT.ok_or_else(|| {
        io::Error::other("name_to_handle_at's number isn't known on this architecture")
    })?;
    let c = cpath(p)?;
    let mut fh = FileHandle {
        handle_bytes: 128,
        handle_type: 0,
        f_handle: [0; MAX_HANDLE],
    };
    let mut mount_id: std::os::raw::c_int = 0;
    // SAFETY: name_to_handle_at(dirfd, path, handle, mount_id, flags): the
    // path is NUL-terminated, FH is a struct file_handle whose handle_bytes
    // says how many bytes follow it (MAX_HANDLE_SZ, all writable), and
    // MOUNT_ID an int; all live for the call.
    let rc = unsafe {
        linux::syscall(
            nr,
            std::os::raw::c_long::from(dirfd.unwrap_or(linux::AT_FDCWD)),
            c.as_ptr(),
            &raw mut fh,
            &raw mut mount_id,
            std::os::raw::c_long::from(flags),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let n = (fh.handle_bytes as usize).min(MAX_HANDLE);
    let ty = u8::try_from(fh.handle_type)
        .ok()
        .filter(|t| *t != 0xff)
        .ok_or_else(|| {
            io::Error::other(format!(
                "handle type {} doesn't fit overlayfs's byte",
                fh.handle_type
            ))
        })?;
    Ok(Handle {
        ty,
        fid: fh.f_handle[..n].to_vec(),
    })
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

/// (`st_dev`, `st_ino`) of REL below the directory DIR, every component
/// looked up from DIR without following a link (a link on the way: there
/// is no such file); None when there is none.
///
/// # Errors
/// The kernel's, but for a missing file.
#[cfg(target_os = "linux")]
pub fn stat_beneath(dir: &std::os::fd::OwnedFd, rel: &Path) -> io::Result<Option<(u64, u64)>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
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
    let Some(fd) = cur else {
        return Err(io::Error::other("an empty path"));
    };
    let md = std::fs::File::from(fd).metadata()?;
    Ok(Some((md.dev(), md.ino())))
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
        Ok(md) => Decoded::Inode(md.dev(), md.ino()),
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
        // uuid=off's zeros: tried (the mount's option isn't known here).
        let mut z = b.clone();
        z[5..21].fill(0);
        assert_eq!(tried_handle(&z, Some([0x11; 16])), Some(src.clone()));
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
        let own = Decoded::Inode(40, 300);
        assert_eq!(judge_entry(&own, Some((40, 300))), EntryVerdict::Own);
        // r8 with overlapping generations: another inode than the path's.
        assert_eq!(
            judge_entry(&own, Some((40, 301))),
            EntryVerdict::Other { lower_file: true }
        );
        // The same number on another subvolume (another st_dev).
        assert_eq!(
            judge_entry(&own, Some((41, 300))),
            EntryVerdict::Other { lower_file: true }
        );
        // No lower file there.
        assert_eq!(
            judge_entry(&own, None),
            EntryVerdict::Other { lower_file: false }
        );
        // r8 as it was: nothing with generation 9, "origin unknown".
        assert_eq!(
            judge_entry(&Decoded::Stale, Some((40, 300))),
            EntryVerdict::Unknown
        );
        assert_eq!(judge_entry(&Decoded::Stale, None), EntryVerdict::Unknown);
        assert_eq!(
            judge_entry(&Decoded::Failed("EPERM".into()), None),
            EntryVerdict::Unchecked("EPERM".into())
        );
    }

    /// The upper's walk: non-directories with an origin, links not
    /// followed, empty origins skipped, metacopy said.
    #[test]
    fn walks_the_upper() {
        let d = crate::testutil::TempDir::new("ovlorigin-walk");
        let root = std::fs::canonicalize(d.path()).unwrap();
        let (u, out) = (root.join("upper"), root.join("outside"));
        for p in ["ssh", "a/b", "empty"] {
            std::fs::create_dir_all(u.join(p)).unwrap();
        }
        std::fs::create_dir_all(&out).unwrap();
        for p in ["hostname", "ssh/sshd_config", "a/b/c", "a/plain", "empty/x"] {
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
            Ok(match (r.as_str(), n == XATTR_C) {
                ("upper/empty/x", true) | ("upper/ssh/sshd_config", false) => Some(Vec::new()),
                ("upper/a/plain", _) | (_, false) => None,
                (_, true) => Some(r.into_bytes()),
            })
        };
        let (es, errs) = upper_entries(&u, &get);
        assert!(errs.is_empty(), "{errs:?}");
        let rels: Vec<_> = es
            .iter()
            .map(|e| e.rel.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rels,
            [
                "a/b/c",
                "dirlink",
                "hostname",
                "localtime",
                "ssh/sshd_config"
            ]
        );
        assert_eq!(es[2].origin, b"upper/hostname");
        let meta: Vec<_> = es
            .iter()
            .filter(|e| e.metacopy)
            .map(|e| e.rel.clone())
            .collect();
        assert_eq!(meta, [PathBuf::from("ssh/sshd_config")]);
        // An unreadable xattr is the walk's error, not an entry.
        let (es, errs) = upper_entries(&u, &|_, _| Err(io::Error::other("no")));
        assert!(es.is_empty());
        assert_eq!(errs.len(), 7, "{errs:?}");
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
        assert_eq!(judge_entry(&dd, at), EntryVerdict::Own, "{dd:?}");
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
}
