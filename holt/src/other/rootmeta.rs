//! The root directory's own metadata on FreeBSD (and `GhostBSD`,
//! `HardenedBSD` and `MidnightBSD`, which are FreeBSD underneath), kept in a
//! backup and put back by load (docs/design/freebsd-stick-backup.md, D5,
//! "The top folder's own metadata").  Linux's is load/rootmeta.rs, whose
//! header says why it is needed: a snapshot of `/` taken with `--as-path /`
//! has no node for its root.
//!
//! `snapshot_root(DIR)` reads it, for the program that makes a backup.  It
//! gives the layout's `snapshot_root` in the shape Linux's has (`schema` 1;
//! `mode`, `uid`, `gid`, the times; `xattrs` empty, `flags` and `projid`
//! null, for those are Linux's own), with one more member, `freebsd`, which
//! holds what only FreeBSD has:
//!   - `schema` 1;
//!   - `btime_ns`: the birth time;
//!   - `flags`: chflags(1)'s (`st_flags`, but for `SF_SNAPSHOT`);
//!   - `acls`: each ACL that says more than the mode, `{"type", "entries"}`,
//!     the type `access` or `default` (POSIX.1e) or `nfs4`, an entry
//!     `{"tag", "id", "perm", "type", "flags"}` with the numbers of
//!     `<sys/acl.h>`, as rustic-bko keeps them for every other node;
//!   - `xattrs`: `{"namespace", "name", "hex"}`, the namespace `user` or
//!     `system`; `name_hex` instead of `name` for one that isn't UTF-8.  The
//!     system attributes UFS stores ACLs in are left out: the ACLs are kept;
//!   - `project`: ZFS's project, `{"id", "inherit"}`; null for none;
//!   - `unread`: what couldn't be read, `{"what", "why"}` each.
//!
//! A bko-holt from before this reads such a document as schema 1 and says
//! that it puts the root's metadata back on Linux only, as it always did.
//!
//! `bko-holt root-meta TARGET --layout FILE` puts it back, in this order:
//!   1. the flags that refuse a change (`RESTRICTING`) taken off;
//!   2. owner and group;
//!   3. the ZFS project;
//!   4. the extended attributes of both namespaces, made the source's;
//!   5. any ACL of the target's that says more than a mode taken off, then
//!      the mode, then the source's ACLs.  (Setting an ACL sets the mode's
//!      permission bits, and on ZFS chmod(2) can discard an ACL's entries or
//!      be refused, by the dataset's aclmode: so never a chmod after one.);
//!   6. the times.  No call sets a birth time, but UFS2 and ZFS lower it to
//!      an mtime set earlier than it: so first the birth time as the mtime,
//!      then the mtime.  One that is later than the mtime can't be had;
//!   7. the flags, last.
//!
//! Then it reads the directory back, and whatever still differs is said by
//! name.  What the target's file system can't hold warns, as rustic-bko's
//! restore of every other node does; anything else fails, the rest still
//! done.  A second run changes nothing.
//!
//! An access ACL the backup couldn't read leaves only the mode, whose group
//! bits are the ACL's mask then: they are cleared, as when an ACL is refused,
//! and a warning says how to put them right.
//!
//! Load runs it twice: in the restore stage after the archiver, and as the
//! boot stage's last change to the root directory, since that stage changes it
//! too (UFS's `/.snap`); only a second copy of the log follows, which writes
//! in /var/log/bko-holt alone.  Before the archiver, and first in the boot stage,
//! `bko-holt root-meta TARGET --unlock` takes off what an earlier attempt put
//! there and would refuse or change what follows: the flags, the inheritance
//! of the ZFS project, and an ACL that new files inherit (`make_way`).

use super::Family;
use crate::json::{Obj, Value};
use crate::load::commands::{Builder, Cmd};
use crate::load::rootmeta::{KEY, Report, SCHEMA, Ts, hex_decode, hex_encode, whole_snapshot};
use std::fmt::Write as _;
use std::io;
use std::path::Path;

/// `snapshot_root`'s member with what only FreeBSD has.
pub const MEMBER: &str = "freebsd";

/// The schema of that member.
pub const MEMBER_SCHEMA: u64 = 1;

/// The flags kept: all but `SF_SNAPSHOT`, the kernel's own (rustic-bko's
/// `FREEBSD_KEPT_FLAGS`).
pub const KEPT_FLAGS: u32 = !0x0020_0000;

/// chflags(1)'s names, for messages (FreeBSD's sys/sys/stat.h).
const FLAG_NAMES: [(u32, &str); 17] = [
    (0x0000_0001, "nodump"),
    (0x0000_0002, "uchg"),
    (0x0000_0004, "uappnd"),
    (0x0000_0008, "opaque"),
    (0x0000_0010, "uunlnk"),
    (0x0000_0080, "usystem"),
    (0x0000_0100, "usparse"),
    (0x0000_0200, "uoffline"),
    (0x0000_0400, "ureparse"),
    (0x0000_0800, "uarch"),
    (0x0000_1000, "urdonly"),
    (0x0000_8000, "uhidden"),
    (0x0001_0000, "arch"),
    (0x0002_0000, "schg"),
    (0x0004_0000, "sappnd"),
    (0x0010_0000, "sunlnk"),
    (0x0020_0000, "snapshot"),
];

/// The flags that refuse a change to a directory or in it: uchg, uappnd,
/// uunlnk, urdonly, schg, sappnd, sunlnk (rustic-bko's
/// `FREEBSD_RESTRICTING_FLAGS`).
pub const RESTRICTING: u32 = 0x0016_1016;

/// FLAGS as chflags(1) writes them; `none` for none.
fn flags_text(flags: u32) -> String {
    let mut v = Vec::new();
    let mut left = flags;
    for (bit, name) in FLAG_NAMES {
        if left & bit != 0 {
            v.push(name.to_string());
            left &= !bit;
        }
    }
    if left != 0 {
        v.push(format!("0x{left:08x}"));
    }
    if v.is_empty() {
        "none".into()
    } else {
        v.join(",")
    }
}

/// An ACL's type (`acl_type_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AclType {
    Access = 2,
    Default = 3,
    Nfs4 = 4,
}

impl AclType {
    fn name(self) -> &'static str {
        match self {
            Self::Access => "access",
            Self::Default => "default",
            Self::Nfs4 => "nfs4",
        }
    }

    fn of_name(n: &str) -> Option<Self> {
        [Self::Access, Self::Default, Self::Nfs4]
            .into_iter()
            .find(|t| t.name() == n)
    }

    /// As messages say it.
    fn text(self) -> &'static str {
        match self {
            Self::Access => "POSIX.1e access ACL",
            Self::Default => "POSIX.1e default ACL",
            Self::Nfs4 => "NFSv4 ACL",
        }
    }
}

/// The ACLs a file system keeps as it is mounted (`pathconf(2)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AclKind {
    #[default]
    None,
    Posix,
    Nfs4,
}

impl AclKind {
    fn has(self, t: AclType) -> bool {
        match self {
            Self::None => false,
            Self::Posix => t != AclType::Nfs4,
            Self::Nfs4 => t == AclType::Nfs4,
        }
    }
}

/// `struct acl_entry` (`<sys/acl.h>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AclEntry {
    pub tag: u32,
    pub id: u32,
    pub perm: u32,
    pub entry_type: u16,
    pub flags: u16,
}

/// `ACL_MAX_ENTRIES`.
pub const ACL_MAX: usize = 254;

const UNDEFINED_ID: u32 = 0xffff_ffff;
const USER_OBJ: u32 = 0x01;
const GROUP_OBJ: u32 = 0x04;
const MASK: u32 = 0x10;
const OTHER: u32 = 0x20;
const EVERYONE: u32 = 0x40;

/// The POSIX.1e access ACL that says no more than MODE.
fn posix_trivial(mode: u32) -> Vec<AclEntry> {
    [(USER_OBJ, 6), (GROUP_OBJ, 3), (OTHER, 0)]
        .into_iter()
        .map(|(tag, shift)| AclEntry {
            tag,
            id: UNDEFINED_ID,
            perm: mode >> shift & 7,
            ..AclEntry::default()
        })
        .collect()
}

/// What a POSIX.1e access ACL gives the owning group: its own entry,
/// limited by the mask (with an ACL, the mode's group bits are the mask).
fn owning_group(acl: &[AclEntry]) -> Option<u32> {
    let perm = |tag| acl.iter().find(|e| e.tag == tag).map(|e| e.perm & 7);
    perm(GROUP_OBJ).map(|g| g & perm(MASK).unwrap_or(7))
}

/// The `NFSv4` ACL FreeBSD gives a file with MODE
/// (`acl_nfs4_trivial_from_mode`, `sys/kern/subr_acl_nfs4.c`).
fn nfs4_trivial(mode: u32) -> Vec<AclEntry> {
    const EXECUTE: u32 = 0x1;
    const READ_DATA: u32 = 0x8;
    const WRITE_APPEND: u32 = 0x10 | 0x20;
    // read_acl, read_attributes, read_xattr, synchronize
    const ALL_READ: u32 = 0x1000 | 0x200 | 0x40 | 0x8000;
    // write_acl, write_owner, write_attributes, write_xattr
    const OWNER_WRITE: u32 = 0x2000 | 0x4000 | 0x400 | 0x80;
    const ALLOW: u16 = 0x100;
    const DENY: u16 = 0x200;
    let rwx = |bits: u32| {
        (if bits & 4 != 0 { READ_DATA } else { 0 })
            | (if bits & 2 != 0 { WRITE_APPEND } else { 0 })
            | (if bits & 1 != 0 { EXECUTE } else { 0 })
    };
    let user = ALL_READ | OWNER_WRITE | rwx(mode >> 6);
    let group = ALL_READ | rwx(mode >> 3);
    let everyone = ALL_READ | rwx(mode);
    let user_deny = (group | everyone) & !user;
    let group_deny = everyone & !group;
    let user_first = group_deny & !user_deny;
    [
        (USER_OBJ, user_first, ALLOW, false),
        (USER_OBJ, user_deny, DENY, false),
        (GROUP_OBJ, group_deny, DENY, false),
        (USER_OBJ, user, ALLOW, true),
        (GROUP_OBJ, group, ALLOW, true),
        (EVERYONE, everyone, ALLOW, true),
    ]
    .into_iter()
    .filter(|(_, perm, _, always)| *always || *perm != 0)
    .map(|(tag, perm, entry_type, _)| AclEntry {
        tag,
        id: UNDEFINED_ID,
        perm,
        entry_type,
        flags: 0,
    })
    .collect()
}

/// An `NFSv4` ACL with the ids its owner@, group@ and everyone@ entries
/// don't use as `ACL_UNDEFINED_ID`, whatever a file system gives there.
fn nfs4_normal(acl: &[AclEntry]) -> Vec<AclEntry> {
    acl.iter()
        .map(|e| AclEntry {
            id: if matches!(e.tag, USER_OBJ | GROUP_OBJ | EVERYONE) {
                UNDEFINED_ID
            } else {
                e.id
            },
            ..*e
        })
        .collect()
}

/// Whether an ACL of type T says no more than MODE, its file's.
fn says_no_more(t: AclType, acl: &[AclEntry], mode: u32) -> bool {
    match t {
        AclType::Access => acl.len() <= 3,
        AclType::Default => acl.is_empty(),
        AclType::Nfs4 => acl.is_empty() || nfs4_normal(acl) == nfs4_trivial(mode),
    }
}

/// An extended attribute's namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    User = 1,
    System = 2,
}

impl Space {
    const ALL: [Self; 2] = [Self::User, Self::System];

    fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
        }
    }
}

/// The system attributes UFS stores its ACLs in, and the kind each is of.
const ACL_XATTRS: [(&[u8], AclKind); 3] = [
    (b"posix1e.acl_access", AclKind::Posix),
    (b"posix1e.acl_default", AclKind::Posix),
    (b"nfs4.acl", AclKind::Nfs4),
];

/// An extended attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Xattr {
    pub space: Space,
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

/// SPACE.NAME for a message.
fn xattr_text(space: Space, name: &[u8]) -> String {
    format!("{}.{}", space.name(), crate::load::unflag::show(name))
}

/// A ZFS project: `zfs project`'s ID, and whether new files inherit it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub id: u32,
    pub inherit: bool,
}

impl Project {
    fn text(self) -> String {
        format!(
            "{}{}",
            self.id,
            if self.inherit { ", inherited" } else { "" }
        )
    }
}

/// What lstat(2) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// `st_mode`, the type bits too.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub atime: Ts,
    pub mtime: Ts,
    pub ctime: Ts,
    pub btime: Ts,
    pub flags: u32,
}

/// The kernel's calls, on one path, never following it.  Each fails as the
/// system call it stands for.
#[allow(clippy::missing_errors_doc, reason = "each fails as its system call")]
pub trait Sys {
    fn stat(&mut self, p: &Path) -> io::Result<Stat>;
    fn acl_kind(&mut self, p: &Path) -> io::Result<AclKind>;
    fn acl(&mut self, p: &Path, t: AclType) -> io::Result<Vec<AclEntry>>;
    fn set_acl(&mut self, p: &Path, t: AclType, acl: &[AclEntry]) -> io::Result<()>;
    fn remove_default_acl(&mut self, p: &Path) -> io::Result<()>;
    fn xattr_names(&mut self, p: &Path, s: Space) -> io::Result<Vec<Vec<u8>>>;
    fn xattr(&mut self, p: &Path, s: Space, name: &[u8]) -> io::Result<Vec<u8>>;
    fn set_xattr(&mut self, p: &Path, s: Space, name: &[u8], value: &[u8]) -> io::Result<()>;
    fn remove_xattr(&mut self, p: &Path, s: Space, name: &[u8]) -> io::Result<()>;
    /// Its ZFS project; fails as unsupported off ZFS.
    fn project(&mut self, p: &Path) -> io::Result<Project>;
    fn set_project(&mut self, p: &Path, project: Project) -> io::Result<()>;
    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()>;
    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()>;
    fn set_times(&mut self, p: &Path, atime: Ts, mtime: Ts) -> io::Result<()>;
    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()>;
}

/// An error that says the file system hasn't the thing: FreeBSD's EINVAL,
/// ENOTTY and EOPNOTSUPP.
fn unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(22 | 25 | 45))
}

/// `ENOATTR`: gone since it was listed.
fn no_attribute(e: &io::Error) -> bool {
    e.raw_os_error() == Some(87)
}

/// A directory's own metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootMeta {
    /// The permission bits (up to 07777).
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub atime: Ts,
    pub mtime: Ts,
    /// Recorded only: nothing sets it.
    pub ctime: Ts,
    pub btime: Option<Ts>,
    /// Its `KEPT_FLAGS`.
    pub flags: u32,
    /// Its ACLs that say more than the mode.
    pub acls: Vec<(AclType, Vec<AclEntry>)>,
    pub xattrs: Vec<Xattr>,
    /// None: none, or a file system without projects.
    pub project: Option<Project>,
    /// What couldn't be read, and why.
    pub unread: Vec<(String, String)>,
}

const PROJECT: &str = "the ZFS project";

/// `unread`'s name for the ACLs, when it can't be told whether there are any.
const ACLS: &str = "the ACLs";

/// `unread`'s name for the ACL in UFS's system attribute NAME.
fn acl_xattr_unread(name: &[u8]) -> String {
    format!("the ACL in {}", xattr_text(Space::System, name))
}

/// Whether UNREAD says so of the ACLs as a whole.
fn unread_acls(unread: &[(String, String)]) -> bool {
    unread.iter().any(|(w, _)| w == ACLS)
}

/// `unread`'s name for the attributes of S as a whole.
fn space_unread(s: Space) -> String {
    format!("the {} extended attributes", s.name())
}

/// The directory P's own metadata, through SYS.  What can't be read is in
/// `unread`.
///
/// # Errors
///
/// P can't be looked at, or isn't a directory.
pub fn read(p: &Path, sys: &mut impl Sys) -> Result<RootMeta, String> {
    let st = sys.stat(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if st.mode & 0o170_000 != 0o040_000 {
        return Err(format!("{}: not a directory", p.display()));
    }
    let mode = st.mode & 0o7777;
    let mut unread: Vec<(String, String)> = Vec::new();
    let kind = sys.acl_kind(p).unwrap_or_else(|e| {
        unread.push((ACLS.into(), e.to_string()));
        AclKind::None
    });
    let mut acls = Vec::new();
    for t in [AclType::Access, AclType::Default, AclType::Nfs4] {
        if !kind.has(t) {
            continue;
        }
        match sys.acl(p, t) {
            Ok(a) if says_no_more(t, &a, mode) => {}
            Ok(a) if t == AclType::Nfs4 => acls.push((t, nfs4_normal(&a))),
            Ok(a) => acls.push((t, a)),
            Err(e) => unread.push((format!("the {}", t.text()), e.to_string())),
        }
    }
    let mut xattrs = Vec::new();
    for space in Space::ALL {
        let names = match sys.xattr_names(p, space) {
            Ok(n) => n,
            // A file system that keeps none.
            Err(e) if unsupported(&e) => continue,
            Err(e) => {
                unread.push((space_unread(space), e.to_string()));
                if space == Space::System && kind == AclKind::None && !unread_acls(&unread) {
                    unread.push((
                        ACLS.into(),
                        "its file system is mounted without any, and the attributes that would show one can't be listed".into(),
                    ));
                }
                continue;
            }
        };
        for name in names {
            let of_acl = ACL_XATTRS.iter().find(|(n, _)| *n == name.as_slice());
            if let Some((_, k)) = of_acl.filter(|_| space == Space::System) {
                // One the kernel doesn't use here: the file system is
                // mounted without ACLs of its kind.
                if *k != kind {
                    unread.push((
                        acl_xattr_unread(&name),
                        format!(
                            "its file system keeps {0} ACLs and is mounted without them, so the backup has none of its other files' either: mount it with -o {1}, as its own system does",
                            if *k == AclKind::Posix { "POSIX.1e" } else { "NFSv4" },
                            if *k == AclKind::Posix { "acls" } else { "nfsv4acls" },
                        ),
                    ));
                }
                continue;
            }
            match sys.xattr(p, space, &name) {
                Ok(value) => xattrs.push(Xattr { space, name, value }),
                Err(e) if no_attribute(&e) => {}
                Err(e) => unread.push((
                    format!("extended attribute {}", xattr_text(space, &name)),
                    e.to_string(),
                )),
            }
        }
    }
    let project = match sys.project(p) {
        Ok(j) => Some(j).filter(|j| *j != Project::default()),
        Err(e) if unsupported(&e) => None,
        Err(e) => {
            unread.push((PROJECT.into(), e.to_string()));
            None
        }
    };
    Ok(RootMeta {
        mode,
        uid: st.uid,
        gid: st.gid,
        atime: st.atime,
        mtime: st.mtime,
        ctime: st.ctime,
        // -1: the file system keeps none (UFS1).
        btime: Some(st.btime).filter(|t| t.sec != -1),
        flags: st.flags & KEPT_FLAGS,
        acls,
        xattrs,
        project,
        unread,
    })
}

/// The layout's `snapshot_root` for a backup of the tree at ROOT, whose
/// top directory it is: what a FreeBSD backup program puts in system.json.
/// Reads only, and moves none of the directory's times.  As root: only root
/// can list the system extended attributes.
///
/// # Errors
///
/// ROOT can't be looked at, or isn't a directory; on another system than
/// FreeBSD, always.  (Anything else that can't be read is in the document,
/// `freebsd.unread`: `unread` lists it for a screen or a log.)
pub fn snapshot_root(root: &Path) -> Result<Value, String> {
    read(root, &mut Real).map(|m| m.to_value())
}

/// What a `snapshot_root` says its backup couldn't read, a line each.
#[must_use]
pub fn unread(snapshot_root: &Value) -> Vec<String> {
    snapshot_root
        .arr_at(&[MEMBER, "unread"])
        .iter()
        .filter_map(|u| Some(format!("{}: {}", u.get_str("what")?, u.get_str("why")?)))
        .collect()
}

fn ns(t: Ts) -> Value {
    Value::Int(
        t.sec
            .saturating_mul(1_000_000_000)
            .saturating_add(i64::from(t.nsec)),
    )
}

fn u32_of(v: &Value, k: &str) -> Result<u32, String> {
    v.get_u64(k)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("its {k} isn't a number from 0 to 4294967295"))
}

fn u16_of(v: &Value, k: &str) -> Result<u16, String> {
    v.get_u64(k)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| format!("its {k} isn't a number from 0 to 65535"))
}

fn ts_of(v: &Value, k: &str) -> Result<Ts, String> {
    v.get(k)
        .and_then(Value::as_i64)
        .map(Ts::from_ns)
        .ok_or_else(|| format!("its {k} isn't a time in nanoseconds"))
}

fn list<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, String> {
    v.get_arr(k).ok_or_else(|| format!("its {k} isn't a list"))
}

fn acl_of(v: &Value) -> Result<(AclType, Vec<AclEntry>), String> {
    let t = v
        .get_str("type")
        .and_then(AclType::of_name)
        .ok_or("an ACL's type isn't access, default or nfs4")?;
    let bad = |e: String| format!("its {}: {e}", t.text());
    let entries = list(v, "entries")
        .map_err(bad)?
        .iter()
        .map(|e| {
            Ok(AclEntry {
                tag: u32_of(e, "tag")?,
                id: u32_of(e, "id")?,
                perm: u32_of(e, "perm")?,
                entry_type: u16_of(e, "type")?,
                flags: u16_of(e, "flags")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(bad)?;
    if entries.is_empty() || entries.len() > ACL_MAX {
        return Err(bad(format!("{} entries", entries.len())));
    }
    Ok((t, entries))
}

fn xattr_of(v: &Value) -> Result<Xattr, String> {
    let space = Space::ALL
        .into_iter()
        .find(|s| v.get_str("namespace") == Some(s.name()))
        .ok_or("an extended attribute's namespace isn't user or system")?;
    let name = match (v.get_str("name"), v.get_str("name_hex")) {
        (Some(n), None) => Some(n.as_bytes().to_vec()),
        (None, Some(h)) => hex_decode(h),
        _ => None,
    }
    .filter(|n: &Vec<u8>| (1..=255).contains(&n.len()) && !n.contains(&0))
    .ok_or("an extended attribute's name isn't one")?;
    // Raw bytes there would be an ACL that nothing checked.
    if space == Space::System && ACL_XATTRS.iter().any(|(n, _)| *n == name.as_slice()) {
        return Err(format!(
            "{} is where UFS stores an ACL, never an extended attribute of its own",
            xattr_text(space, &name)
        ));
    }
    let value = v
        .get_str("hex")
        .and_then(hex_decode)
        .ok_or_else(|| format!("{}'s value isn't hex", xattr_text(space, &name)))?;
    Ok(Xattr { space, name, value })
}

impl RootMeta {
    /// As the layout's `snapshot_root`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let acls: Vec<Value> = self
            .acls
            .iter()
            .map(|(t, a)| {
                let entries: Vec<Value> = a
                    .iter()
                    .map(|e| {
                        Obj::new()
                            .set("tag", e.tag)
                            .set("id", e.id)
                            .set("perm", e.perm)
                            .set("type", e.entry_type)
                            .set("flags", e.flags)
                            .build()
                    })
                    .collect();
                Obj::new()
                    .set("type", t.name())
                    .set("entries", entries)
                    .build()
            })
            .collect();
        let xattrs: Vec<Value> = self
            .xattrs
            .iter()
            .map(|x| {
                let o = Obj::new().set("namespace", x.space.name());
                match std::str::from_utf8(&x.name) {
                    Ok(n) => o.set("name", n),
                    Err(_) => o.set("name_hex", hex_encode(&x.name)),
                }
                .set("hex", hex_encode(&x.value))
                .build()
            })
            .collect();
        let unread: Vec<Value> = self
            .unread
            .iter()
            .map(|(what, why)| Obj::new().set("what", what).set("why", why).build())
            .collect();
        let own = Obj::new()
            .set("schema", MEMBER_SCHEMA)
            .set("btime_ns", self.btime.map_or(Value::Null, ns))
            .set("flags", self.flags)
            .set("acls", acls)
            .set("xattrs", xattrs)
            .set(
                "project",
                self.project.map_or(Value::Null, |j| {
                    Obj::new().set("id", j.id).set("inherit", j.inherit).build()
                }),
            )
            .set("unread", unread);
        Obj::new()
            .set("schema", SCHEMA)
            .set("mode", self.mode)
            .set("uid", self.uid)
            .set("gid", self.gid)
            .set("atime_ns", ns(self.atime))
            .set("mtime_ns", ns(self.mtime))
            .set("ctime_ns", ns(self.ctime))
            .set("xattrs", Vec::<Value>::new())
            .set("flags", Value::Null)
            .set("projid", Value::Null)
            .set(MEMBER, own)
            .build()
    }

    /// LAYOUT's `snapshot_root`, where it is a FreeBSD system's: None when
    /// it has none or it has no `freebsd` member.
    ///
    /// # Errors
    ///
    /// What this bko-holt can't read in it, as a problem's text.
    pub fn of_layout(layout: &Value) -> Result<Option<Self>, String> {
        let Some(v) = layout.get(KEY).filter(|v| is_freebsds(v)) else {
            return Ok(None);
        };
        Self::of_value(v).map(Some).map_err(|e| {
            format!(
                "the layout's {KEY} (the root directory's own metadata, which the backup kept): {e}"
            )
        })
    }

    fn of_value(v: &Value) -> Result<Self, String> {
        let own = v.get(MEMBER).unwrap_or(&Value::Null);
        for (what, v, reads) in [
            ("schema", v, SCHEMA),
            ("freebsd schema", own, MEMBER_SCHEMA),
        ] {
            let n = v.get_u64("schema");
            if n != Some(reads) {
                return Err(format!(
                    "its {what} is {}, and this bko-holt reads {reads}: use a newer bko-holt",
                    n.map_or_else(|| "missing".into(), |n| n.to_string())
                ));
            }
        }
        let mode = u32_of(v, "mode")?;
        if mode > 0o7777 {
            return Err(format!("its mode {mode:o} has more than permission bits"));
        }
        let mut acls: Vec<(AclType, Vec<AclEntry>)> = Vec::new();
        for a in list(own, "acls")? {
            let (t, a) = acl_of(a)?;
            if acls.iter().any(|(x, _)| *x == t) {
                return Err(format!("its {} is there twice", t.text()));
            }
            acls.push((t, a));
        }
        let mut xattrs: Vec<Xattr> = Vec::new();
        for x in list(own, "xattrs")? {
            let x = xattr_of(x)?;
            if xattrs
                .iter()
                .any(|o| (o.space, &o.name) == (x.space, &x.name))
            {
                return Err(format!(
                    "extended attribute {} is there twice",
                    xattr_text(x.space, &x.name)
                ));
            }
            xattrs.push(x);
        }
        let project = match own.get("project") {
            None | Some(Value::Null) => None,
            Some(j) => Some(Project {
                id: u32_of(j, "id")?,
                inherit: j
                    .get_bool("inherit")
                    .ok_or("its project's inherit isn't true or false")?,
            }),
        };
        let mut unread = Vec::new();
        for u in list(own, "unread")? {
            let (Some(what), Some(why)) = (u.get_str("what"), u.get_str("why")) else {
                return Err("its unread has an entry without what or why".into());
            };
            unread.push((what.to_string(), why.to_string()));
        }
        Ok(Self {
            mode,
            uid: u32_of(v, "uid")?,
            gid: u32_of(v, "gid")?,
            atime: ts_of(v, "atime_ns")?,
            mtime: ts_of(v, "mtime_ns")?,
            ctime: ts_of(v, "ctime_ns")?,
            btime: match own.get("btime_ns") {
                None | Some(Value::Null) => None,
                Some(_) => Some(ts_of(own, "btime_ns")?),
            },
            flags: u32_of(own, "flags")? & KEPT_FLAGS,
            acls,
            xattrs,
            project,
            unread,
        })
    }

    fn acl(&self, t: AclType) -> Option<&Vec<AclEntry>> {
        self.acls.iter().find(|(x, _)| *x == t).map(|(_, a)| a)
    }

    fn xattr(&self, x: &Xattr) -> Option<&Xattr> {
        self.xattrs
            .iter()
            .find(|o| (o.space, &o.name) == (x.space, &x.name))
    }

    /// Whether it had, or can have had, a POSIX.1e access ACL that the
    /// backup couldn't read.  The mode's group bits are that ACL's mask then,
    /// which can be more than the owning group had.
    fn hides_an_access_acl(&self) -> bool {
        self.acl(AclType::Access).is_none()
            && [
                format!("the {}", AclType::Access.text()),
                acl_xattr_unread(ACL_XATTRS[0].0),
                ACLS.into(),
            ]
            .iter()
            .any(|w| self.is_unread(w))
    }

    fn is_unread(&self, what: &str) -> bool {
        self.unread.iter().any(|(w, _)| w == what)
    }
}

/// Whether V, a `snapshot_root`, is a FreeBSD system's.
#[must_use]
pub fn is_freebsds(v: &Value) -> bool {
    v.get(MEMBER).is_some_and(|m| !m.is_null())
}

/// The restricting flags of the directory T taken off, for what comes next.
///
/// # Errors
///
/// T can't be looked at, isn't a directory, or keeps them.
fn unlock(t: &Path, sys: &mut impl Sys) -> Result<Option<String>, String> {
    let st = sys.stat(t).map_err(|e| format!("{}: {e}", t.display()))?;
    if st.mode & 0o170_000 != 0o040_000 {
        return Err(format!("{}: not a directory", t.display()));
    }
    let on = st.flags & RESTRICTING;
    if on == 0 {
        return Ok(None);
    }
    sys.set_flags(t, st.flags & !RESTRICTING)
        .map(|()| Some(format!("flags {} taken off for now", flags_text(on))))
        .map_err(|e| format!("taking its flags {} off: {e}", flags_text(on)))
}

/// What an earlier attempt put on the directory T and would get in the way
/// of, or change, what is made in it: the restricting flags (`unlock`); the
/// ZFS project's inheritance (a hard link into T to a file of another project
/// fails, EXDEV); and an ACL that new files inherit (they would keep it).
/// `apply` puts it all back.  A line for each.
fn make_way(t: &Path, sys: &mut impl Sys) -> Report {
    /// `ACL_ENTRY_FILE_INHERIT` and `ACL_ENTRY_DIRECTORY_INHERIT`.
    const INHERITED: u16 = 0x1 | 0x2;
    let mut r = Report::default();
    match unlock(t, sys) {
        Ok(line) => r.done.extend(line),
        Err(e) => {
            r.failed.push(e);
            return r;
        }
    }
    let mut said = |what: String, did: io::Result<()>| match did {
        Ok(()) => r.done.push(format!("{what} taken off for now")),
        Err(e) => r.failed.push(format!("taking {what} off: {e}")),
    };
    match sys.project(t) {
        Ok(j) if j.inherit => {
            let did = sys.set_project(
                t,
                Project {
                    inherit: false,
                    ..j
                },
            );
            said(format!("the inheritance of ZFS project {}", j.id), did);
        }
        Err(e) if !unsupported(&e) => said("the ZFS project's inheritance".into(), Err(e)),
        _ => {}
    }
    match sys.acl_kind(t) {
        Ok(AclKind::Posix) => match sys.acl(t, AclType::Default) {
            Ok(a) if a.is_empty() => {}
            Ok(_) => {
                let did = sys.remove_default_acl(t);
                said("the POSIX.1e default ACL".into(), did);
            }
            Err(e) => said("the POSIX.1e default ACL".into(), Err(e)),
        },
        Ok(AclKind::Nfs4) => match sys.acl(t, AclType::Nfs4) {
            Ok(a) if a.iter().all(|e| e.flags & INHERITED == 0) => {}
            Ok(_) => {
                let did = sys
                    .stat(t)
                    .and_then(|st| sys.set_acl(t, AclType::Nfs4, &nfs4_trivial(st.mode & 0o7777)));
                said("the NFSv4 ACL, which new files would inherit,".into(), did);
            }
            Err(e) => said("the NFSv4 ACL".into(), Err(e)),
        },
        Ok(AclKind::None) => {}
        Err(e) => said("the ACLs".into(), Err(e)),
    }
    r
}

/// `apply`'s work on one directory.
struct Applying<'a, S: Sys> {
    t: &'a Path,
    m: &'a RootMeta,
    /// The target before.
    was: RootMeta,
    sys: &'a mut S,
    r: Report,
    /// What was said not to be set, which the check at the end says no
    /// second time (`differences`' names).
    said: Vec<String>,
}

impl<S: Sys> Applying<'_, S> {
    fn done(&mut self, what: String) {
        self.r.done.push(what);
    }

    /// WHAT (`differences`' name) couldn't be set: a warning where the
    /// target's file system hasn't the thing, else a failure.
    fn refused(&mut self, what: &str, value: &str, e: &io::Error) {
        self.said.push(what.to_string());
        if unsupported(e) {
            self.r.warnings.push(format!(
                "{what} {value}: the target's file system doesn't take it ({e}), so it isn't put back"
            ));
        } else {
            self.r.failed.push(format!("{what} {value}: {e}"));
        }
    }

    fn owner(&mut self) {
        let (m, w) = (self.m, &self.was);
        if (w.uid, w.gid) == (m.uid, m.gid) {
            return;
        }
        let line = format!(
            "owner {}:{} (was {}:{})",
            m.uid, m.gid, self.was.uid, self.was.gid
        );
        match self.sys.chown(self.t, m.uid, m.gid) {
            Ok(()) => self.done(line),
            Err(e) => {
                self.said.push("owner".into());
                self.r
                    .failed
                    .push(format!("owner {}:{}: {e}", m.uid, m.gid));
            }
        }
    }

    fn project(&mut self) {
        let want = self.m.project.unwrap_or_default();
        let had = self.was.project.unwrap_or_default();
        if want == had || self.m.is_unread(PROJECT) {
            return;
        }
        match self.sys.set_project(self.t, want) {
            Ok(()) => self.done(format!("ZFS project {} (was {})", want.text(), had.text())),
            Err(e) => self.refused("ZFS project", &want.text(), &e),
        }
    }

    fn xattrs(&mut self) {
        let m = self.m;
        for x in &m.xattrs {
            if self.was.xattr(x) == Some(x) {
                continue;
            }
            let what = format!("extended attribute {}", xattr_text(x.space, &x.name));
            let bytes = format!("({} bytes)", x.value.len());
            match self.sys.set_xattr(self.t, x.space, &x.name, &x.value) {
                Ok(()) => self.done(format!("{what} {bytes}")),
                Err(e) => self.refused(&what, &bytes, &e),
            }
        }
        let extra: Vec<Xattr> = self
            .was
            .xattrs
            .iter()
            .filter(|x| m.xattr(x).is_none())
            .cloned()
            .collect();
        for x in extra {
            let what = format!("extended attribute {}", xattr_text(x.space, &x.name));
            // One the backup couldn't read, or couldn't tell of.
            if m.is_unread(&what) || m.is_unread(&space_unread(x.space)) {
                self.said.push(what);
                continue;
            }
            match self.sys.remove_xattr(self.t, x.space, &x.name) {
                Ok(()) => self.done(format!("{what} removed (the source had none)")),
                Err(e) if no_attribute(&e) => {}
                Err(e) => {
                    self.r.failed.push(format!("removing {what}: {e}"));
                    self.said.push(what);
                }
            }
        }
    }

    /// The mode and the ACLs (step 5).
    fn mode_and_acls(&mut self, kind: AclKind) {
        let m = self.m;
        // A POSIX.1e access ACL that can't be had: its mode's group bits are
        // the ACL's mask, which can be more than the owning group had.
        let mut mode = m.mode;
        let narrowed = m
            .acl(AclType::Access)
            .and_then(|a| owning_group(a))
            .map_or(m.mode, |g| m.mode & !0o070 | g << 3);
        if !kind.has(AclType::Access) {
            mode = narrowed;
        }
        // ACLs of the target's own, from an earlier attempt or inherited.
        for (t, plain) in [
            (AclType::Access, posix_trivial(mode)),
            (AclType::Nfs4, nfs4_trivial(mode)),
        ] {
            if self.was.acl(t).is_some() && self.was.acl(t) != m.acl(t) {
                match self.sys.set_acl(self.t, t, &plain) {
                    Ok(()) => self.done(format!("the target's own {} taken off", t.text())),
                    Err(e) => self
                        .r
                        .failed
                        .push(format!("taking the target's own {} off: {e}", t.text())),
                }
            }
        }
        if self.was.acl(AclType::Default).is_some() && m.acl(AclType::Default).is_none() {
            match self.sys.remove_default_acl(self.t) {
                Ok(()) => self.done("the target's own POSIX.1e default ACL taken off".into()),
                Err(e) => self.r.failed.push(format!(
                    "taking the target's own POSIX.1e default ACL off: {e}"
                )),
            }
        }
        let now = match self.sys.stat(self.t) {
            Ok(st) => st.mode & 0o7777,
            Err(e) => {
                self.r.failed.push(format!("reading its mode: {e}"));
                return;
            }
        };
        // (With an NFSv4 ACL that stays, chmod could change it: only for
        // bits an ACL doesn't set.)
        if now != mode {
            match self.sys.chmod(self.t, mode) {
                Ok(()) => self.done(format!("mode {mode:04o} (was {:04o})", self.was.mode)),
                Err(e) => {
                    self.said.push("mode".into());
                    self.r.failed.push(format!("mode {mode:04o}: {e}"));
                }
            }
        }
        for (t, acl) in &m.acls {
            let entries = format!("({} entries)", acl.len());
            if !kind.has(*t) {
                self.said.push(t.text().into());
                self.said.push("mode".into());
                self.r.warnings.push(format!(
                    "{} {entries}: the target's file system isn't mounted with ACLs of that kind, so it isn't put back; mode {mode:04o} stands",
                    t.text()
                ));
                continue;
            }
            if self.was.acl(*t) == Some(acl) && now == mode {
                continue;
            }
            match self.sys.set_acl(self.t, *t, acl) {
                Ok(()) => self.done(format!("{} {entries}", t.text())),
                Err(e) => {
                    // Its file system takes such ACLs: never "unsupported",
                    // whatever the error (EINVAL: a bad ACL).
                    self.said.push(t.text().into());
                    self.r.failed.push(format!("{} {entries}: {e}", t.text()));
                    if *t == AclType::Access && narrowed != mode {
                        self.said.push("mode".into());
                        match self.sys.chmod(self.t, narrowed) {
                            Ok(()) => self.r.warnings.push(format!(
                                "mode {narrowed:04o}, not {mode:04o}: without the ACL its group bits would give the owning group more than it had"
                            )),
                            Err(e) => self.r.failed.push(format!("mode {narrowed:04o}: {e}")),
                        }
                    }
                }
            }
        }
    }

    fn times(&mut self) {
        let m = self.m;
        let st = match self.sys.stat(self.t) {
            Ok(st) => st,
            Err(e) => {
                self.r.failed.push(format!("reading its times: {e}"));
                return;
            }
        };
        let birth = m
            .btime
            .filter(|b| later(st.btime, *b) && later(m.mtime, *b));
        if (st.atime, st.mtime) == (m.atime, m.mtime) && birth.is_none() {
            return;
        }
        if let Some(b) = birth {
            match self.sys.set_times(self.t, m.atime, b) {
                Ok(()) => self.done(format!("birth time {}", b.text())),
                Err(e) => {
                    self.said.push("birth time".into());
                    self.r.failed.push(format!("birth time {}: {e}", b.text()));
                }
            }
        }
        match self.sys.set_times(self.t, m.atime, m.mtime) {
            Ok(()) => self.done(format!("atime {} mtime {}", m.atime.text(), m.mtime.text())),
            Err(e) => {
                self.said.extend(["atime".into(), "mtime".into()]);
                self.r.failed.push(format!("atime and mtime: {e}"));
            }
        }
    }

    /// The flags: all at once, else, where the file system hasn't one of
    /// them, each that differs alone, the restricting ones last.
    fn flags(&mut self) {
        let raw = match self.sys.stat(self.t) {
            Ok(st) => st.flags,
            Err(e) => {
                self.r.failed.push(format!("reading its flags: {e}"));
                return;
            }
        };
        let want = raw & !KEPT_FLAGS | self.m.flags;
        if raw == want {
            return;
        }
        let was = self.was.flags;
        match self.sys.set_flags(self.t, want) {
            Ok(()) => {
                self.done(format!(
                    "flags {} (were {})",
                    flags_text(want),
                    flags_text(was)
                ));
                return;
            }
            Err(e) if unsupported(&e) => {}
            Err(e) => {
                self.said.push("flags".into());
                self.r
                    .failed
                    .push(format!("flags {}: {e}", flags_text(want)));
                return;
            }
        }
        let (mut cur, mut refused) = (raw, 0);
        let bits = (0..32).map(|i| 1u32 << i).filter(|b| (raw ^ want) & b != 0);
        let (late, first): (Vec<u32>, Vec<u32>) = bits.partition(|b| b & RESTRICTING != 0);
        for bit in first.into_iter().chain(late) {
            let next = cur ^ bit;
            match self.sys.set_flags(self.t, next) {
                Ok(()) => cur = next,
                Err(e) if unsupported(&e) => refused |= bit,
                Err(e) => self.r.failed.push(format!("flag {}: {e}", flags_text(bit))),
            }
        }
        self.said.push("flags".into());
        if cur != raw {
            self.done(format!(
                "flags {} (were {})",
                flags_text(cur),
                flags_text(was)
            ));
        }
        if refused != 0 {
            self.r.warnings.push(format!(
                "flags {}: the target's file system doesn't take them, so they aren't put back",
                flags_text(refused)
            ));
        }
    }

    /// The directory read back: what still differs, and wasn't said, fails;
    /// a birth time warns, for there is no call that sets one.
    fn check(&mut self) {
        let now = match read(self.t, self.sys) {
            Ok(n) => n,
            Err(e) => {
                self.r.failed.push(format!("reading it back: {e}"));
                return;
            }
        };
        for (what, why) in &now.unread {
            self.r
                .failed
                .push(format!("reading it back: {what}: {why}"));
        }
        for (what, line) in differences(self.m, &now) {
            if self.said.contains(&what) {
                continue;
            }
            if what == "birth time" {
                self.r.warnings.push(format!(
                    "{line}: FreeBSD can only make it earlier, down to an mtime"
                ));
            } else {
                self.r.failed.push(line);
            }
        }
    }
}

/// Whether A is later than B.
fn later(a: Ts, b: Ts) -> bool {
    (a.sec, a.nsec) > (b.sec, b.nsec)
}

/// Where NOW isn't WANT (the ctime aside): each thing's name, and a line.
#[must_use]
pub fn differences(want: &RootMeta, now: &RootMeta) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut diff = |what: &str, is: String, not: String| {
        if is != not {
            out.push((what.to_string(), format!("{what} is {is}, not {not}")));
        }
    };
    diff(
        "owner",
        format!("{}:{}", now.uid, now.gid),
        format!("{}:{}", want.uid, want.gid),
    );
    diff(
        "mode",
        format!("{:04o}", now.mode),
        format!("{:04o}", want.mode),
    );
    diff("atime", now.atime.text(), want.atime.text());
    diff("mtime", now.mtime.text(), want.mtime.text());
    if let Some(b) = want.btime {
        diff(
            "birth time",
            now.btime.map_or_else(|| "none".into(), Ts::text),
            b.text(),
        );
    }
    diff("flags", flags_text(now.flags), flags_text(want.flags));
    if !want.is_unread(PROJECT) {
        diff(
            "ZFS project",
            now.project.unwrap_or_default().text(),
            want.project.unwrap_or_default().text(),
        );
    }
    for t in [AclType::Access, AclType::Default, AclType::Nfs4] {
        let text = |m: &RootMeta| {
            m.acl(t).map_or_else(
                || "none".to_string(),
                |a| {
                    a.iter().fold(String::new(), |mut s, e| {
                        let _ = write!(
                            s,
                            "[{:x} {} {:x} {:x} {:x}]",
                            e.tag,
                            // -1, for one that uses none.
                            if e.id == UNDEFINED_ID {
                                -1
                            } else {
                                i64::from(e.id)
                            },
                            e.perm,
                            e.entry_type,
                            e.flags
                        );
                        s
                    })
                },
            )
        };
        if !want.is_unread(&format!("the {}", t.text())) {
            diff(t.text(), text(now), text(want));
        }
    }
    let mut xattr = |x: &Xattr| {
        let what = format!("extended attribute {}", xattr_text(x.space, &x.name));
        if want.is_unread(&what) || want.is_unread(&space_unread(x.space)) {
            return;
        }
        let line = match (now.xattr(x), want.xattr(x)) {
            (a, b) if a == b => return,
            (Some(_), Some(_)) => format!("{what} has another value"),
            (None, _) => format!("{what} is missing"),
            (_, None) => format!("{what} is there, and the source had none"),
        };
        out.push((what, line));
    };
    for x in &want.xattrs {
        xattr(x);
    }
    for x in now.xattrs.iter().filter(|x| want.xattr(x).is_none()) {
        xattr(x);
    }
    out
}

/// M onto the directory T, through SYS (the module's steps 1-7), and read
/// back.
pub fn apply(t: &Path, m: &RootMeta, sys: &mut impl Sys) -> Report {
    let mut r = Report::default();
    let was = match read(t, sys) {
        Ok(w) => w,
        Err(e) => {
            r.failed.push(e);
            return r;
        }
    };
    for (what, why) in &m.unread {
        r.warnings.push(format!(
            "{what}: the backup couldn't read it ({why}), so it isn't put back"
        ));
    }
    let mut m = m.clone();
    if m.hides_an_access_acl() && m.mode & 0o070 != 0 {
        let had = m.mode;
        m.mode &= !0o070;
        r.warnings.push(format!(
            "mode {:04o}, not {had:04o}: the group bits are cleared, since with an ACL they are its mask, which can be more than the owning group had.  To put them right by hand on the restored system: setfacl(1), with the entries the source had, or {}chmod {had:04o} / if the owning group really had all of them",
            m.mode,
            if m.flags & RESTRICTING == 0 { "" } else { "(once chflags(1) has taken the flags off for it) " },
        ));
    }
    let m = &m;
    if differences(m, &was).is_empty() {
        return r;
    }
    match unlock(t, sys) {
        Ok(None) => {}
        Ok(Some(line)) => r.done.push(line),
        Err(e) => r.failed.push(e),
    }
    let kind = sys.acl_kind(t).unwrap_or_default();
    let mut a = Applying {
        t,
        m,
        was,
        sys,
        r,
        said: Vec::new(),
    };
    a.owner();
    a.project();
    a.xattrs();
    a.mode_and_acls(kind);
    a.times();
    a.flags();
    a.check();
    a.r
}

/// Why the restore stage puts it back.
pub(crate) const AFTER_ARCHIVER: &str = "the root directory's own metadata (owner, mode, times, flags, ACLs, extended attributes) as the backup kept it in the snapshot's system.json: a snapshot of / (--as-path /) has no node for its root, so the restore leaves it as newfs or zfs create made it";

/// Why the boot stage does so again, at its end.
pub(crate) const AFTER_BOOT: &str =
    "the root directory's own metadata again, now that nothing changes it any more";

/// The file load gives `--layout`: the layout's `snapshot_root` alone.
fn layout_file() -> String {
    format!("{}/root-meta.json", crate::load::RUN_DIR)
}

impl Builder<'_> {
    /// The layout's `snapshot_root` where this load is to put it back on
    /// FreeBSD: a whole snapshot's, whose root has no node.
    fn freebsd_root(&self) -> Option<&Value> {
        (self.fam == Some(Family::FreeBsd) && whole_snapshot(&self.opts.snapshot))
            .then(|| self.layout.v.get(KEY))
            .flatten()
            .filter(|v| is_freebsds(v))
    }

    /// Without --repo: the boot stage does it.
    pub(crate) fn freebsd_root_by_hand(&self) -> Option<Cmd> {
        self.freebsd_root()?;
        Some(Cmd::note(format!(
            "a snapshot of / has no node for its root, whose own metadata the layout keeps ({KEY}): the boot stage puts it back"
        )))
    }

    fn root_meta_argv(&self, args: &[&str]) -> Cmd {
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let mut argv = vec![exe.as_str(), "root-meta", &self.opts.target];
        argv.extend(args);
        Cmd::new(&argv)
    }

    /// Before the archiver, and first in the boot stage: `make_way`.
    pub(crate) fn freebsd_root_unlock(&self) -> Option<Cmd> {
        self.freebsd_root()?;
        Some(self.root_meta_argv(&["--unlock"]).why(
            "what an earlier attempt put back on the root directory and would get in this stage's way: flags (schg and the like), an inherited ZFS project, an inherited ACL (none on a first run); put back at its end",
        ))
    }

    /// The root directory's own metadata put back: after the archiver, and
    /// last in the boot stage.  None: not such a root.
    pub(crate) fn freebsd_root_cmds(&mut self, why: &str) -> Option<Vec<Cmd>> {
        let v = self.freebsd_root()?;
        let doc = Obj::new().set(KEY, v.clone()).build();
        if let Err(e) = RootMeta::of_layout(&doc) {
            if !self.problems.contains(&e) {
                self.problems.push(e);
            }
            return Some(Vec::new());
        }
        let file = layout_file();
        Some(vec![
            Cmd::new(&["mkdir", "-p", "-m", "700", crate::load::RUN_DIR]),
            Cmd::write_file(&file, doc.pretty()).why(format!("the layout's {KEY}")),
            self.root_meta_argv(&["--layout", &file]).warns().why(why),
        ])
    }
}

/// `bko-holt root-meta TARGET --unlock`, `TARGET --layout FILE` and, for
/// tests and a look by hand, `DIR --read` (`snapshot_root(DIR)` on stdout),
/// called by `load::rootmeta::main`; None: not one of these.
pub(crate) fn main(t: &str, rest: &[String]) -> Option<u8> {
    let r = match rest {
        [o] if o == "--read" => {
            return Some(match snapshot_root(Path::new(t)) {
                Ok(v) => {
                    print!("{}", v.pretty());
                    0
                }
                Err(e) => {
                    eprintln!("bko-holt root-meta: {e}");
                    1
                }
            });
        }
        [o] if o == "--unlock" => make_way(Path::new(t), &mut Real),
        [o, file] if o == "--layout" => {
            let m = std::fs::read_to_string(file)
                .map_err(|e| e.to_string())
                .and_then(|s| crate::json::parse(&s).map_err(|e| format!("not JSON: {e}")))
                .and_then(|v| RootMeta::of_layout(&v))
                .and_then(|m| m.ok_or_else(|| format!("it has no {KEY} of a FreeBSD system")));
            match m {
                Ok(m) => apply(Path::new(t), &m, &mut Real),
                Err(e) => {
                    eprintln!("bko-holt root-meta: {file}: {e}");
                    return Some(2);
                }
            }
        }
        _ => return None,
    };
    Some(crate::load::rootmeta::report(t, &r))
}

/// The names in an `extattr_list_link(2)` LIST: each after a byte that holds
/// its length.  None for one cut short.
#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
fn list_names(list: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut names = Vec::new();
    let mut rest = list;
    while let Some((&n, tail)) = rest.split_first() {
        let (name, more) = tail.split_at_checked(usize::from(n))?;
        names.push(name.to_vec());
        rest = more;
    }
    Some(names)
}

/// The kernel's calls.
pub struct Real;

#[cfg(all(target_os = "freebsd", target_pointer_width = "64"))]
mod real;

#[cfg(not(all(target_os = "freebsd", target_pointer_width = "64")))]
mod real {
    use super::{AclEntry, AclKind, AclType, Project, Real, Space, Stat, Sys, Ts, io};
    use std::path::Path;

    fn no<T>() -> io::Result<T> {
        Err(io::Error::other(
            "only on FreeBSD, on a 64-bit architecture",
        ))
    }

    impl Sys for Real {
        fn stat(&mut self, _p: &Path) -> io::Result<Stat> {
            no()
        }
        fn acl_kind(&mut self, _p: &Path) -> io::Result<AclKind> {
            no()
        }
        fn acl(&mut self, _p: &Path, _t: AclType) -> io::Result<Vec<AclEntry>> {
            no()
        }
        fn set_acl(&mut self, _p: &Path, _t: AclType, _a: &[AclEntry]) -> io::Result<()> {
            no()
        }
        fn remove_default_acl(&mut self, _p: &Path) -> io::Result<()> {
            no()
        }
        fn xattr_names(&mut self, _p: &Path, _s: Space) -> io::Result<Vec<Vec<u8>>> {
            no()
        }
        fn xattr(&mut self, _p: &Path, _s: Space, _n: &[u8]) -> io::Result<Vec<u8>> {
            no()
        }
        fn set_xattr(&mut self, _p: &Path, _s: Space, _n: &[u8], _v: &[u8]) -> io::Result<()> {
            no()
        }
        fn remove_xattr(&mut self, _p: &Path, _s: Space, _n: &[u8]) -> io::Result<()> {
            no()
        }
        fn project(&mut self, _p: &Path) -> io::Result<Project> {
            no()
        }
        fn set_project(&mut self, _p: &Path, _j: Project) -> io::Result<()> {
            no()
        }
        fn chown(&mut self, _p: &Path, _u: u32, _g: u32) -> io::Result<()> {
            no()
        }
        fn chmod(&mut self, _p: &Path, _m: u32) -> io::Result<()> {
            no()
        }
        fn set_times(&mut self, _p: &Path, _a: Ts, _m: Ts) -> io::Result<()> {
            no()
        }
        fn set_flags(&mut self, _p: &Path, _f: u32) -> io::Result<()> {
            no()
        }
    }
}

#[cfg(test)]
mod tests;
