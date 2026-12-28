//! The snapshot's root directory's own metadata (stick-backup.md, "The root
//! directory's own metadata"; approved 2026-12-09 by the user): the
//! layout's `snapshot_root`, and `bko-holt root-meta TARGET ...` (not in
//! the usage: run by load's restore stage, right after the archiver).
//!
//! A snapshot of `/` taken with `--as-path /` (the stick's one layout,
//! backup-store.md) has no node for its root: rustic-bko's archiver gives
//! the backed-up directory none where `--as-path` makes it the snapshot's
//! root, and `restore --target-metadata` then leaves the target's root as
//! mkfs and the restore made it (a 0751 root came back 0775, with the
//! restore's time).  So bko-stick-backup keeps the root's own metadata in
//! the snapshot's `/.bko-holt/system.json`, inside its layout, as
//! `snapshot_root` (bko-store's `root_meta`): mode, owner, atime and mtime
//! (in nanoseconds; the ctime too, which nothing can set), every extended
//! attribute (the `SELinux` label and POSIX ACLs among them, hex), the inode
//! flags rustic-bko keeps (`INODE_FLAGS`) and the project ID, each `null`
//! where the source's file system has none.  Load's restore stage puts them
//! back once the archiver has run, before it lists the atimes for the boot
//! stage to put back (so a boot stage's read of `/` moves its atime back
//! too).  Only for a snapshot named by its ID alone, or as `ID:/` (its
//! root has no node either; approved 2026-12-10): one named `ID:PATH` (the
//! old layout's `ID:/mnt/bko-src`) has its root's node, which
//! `--target-metadata` restores (`whole_snapshot`).
//!
//! What `root-meta` does, in this order, to TARGET (a directory, not
//! followed if a symlink: then it fails):
//!   1. a restricting flag the target has (immutable, append-only) taken
//!      off for the moment (each later step would fail on it);
//!   2. owner and group (lchown);
//!   3. each extended attribute set to the source's value; one the target
//!      has that the source hadn't removed, in the namespaces a restore
//!      writes (`user.`, `trusted.`, `security.`, the POSIX ACLs), never a
//!      file system's own (`system.data`, ...);
//!   4. the permission bits, after the ACLs (a POSIX access ACL's mask is
//!      the group bits: the source's mode has its own ACL's);
//!   5. the project ID, where the source had one and the target's differs;
//!   6. atime and mtime (utimensat, nanoseconds);
//!   7. the inode flags last, as rustic-bko sets them: the source's
//!      `INODE_FLAGS` but casefolding, the target's file-system-owned ones
//!      kept; casefolding only warns where it differs (ext4 and f2fs change
//!      it only on an empty directory).  In three steps (stick-backup.md,
//!      "Review answers", approved 2026-12-10), since on btrfs the
//!      compression flags and the `btrfs.compression` property are one
//!      setting, which `FS_IOC_SETFLAGS` sets from the flags word (its
//!      compression flag gives the mount's default algorithm, none removes
//!      the property):
//!      a. the flags but the restricting ones (`FS_IOC_SETFLAGS`);
//!      b. `btrfs.compression` set again to the source's value, where step
//!         3 set it and step a ran;
//!      c. immutable and append-only last, through `FS_IOC_FSSETXATTR`
//!         (`FS_XFLAG_IMMUTABLE`, `FS_XFLAG_APPEND`), which leaves the
//!         other flags and btrfs's property as they are; where the file
//!         system refuses that as unsupported, `FS_IOC_SETFLAGS`.
//!
//! A project ID or inode flag the target's file system can't hold (none
//! there, or EINVAL, ENOTTY, EOPNOTSUPP) only warns, as rustic-bko's
//! restore of every other node does; a flag set refused that way is tried
//! one flag at a time.
//!
//! `snapshot_root` is taken from the layout load is given: the snapshot's
//! own (its system.json, as bko-stick-restore and bko-rescue use) is the
//! one that fits.  `load --layout` with another run's layout puts that
//! run's root metadata back; no bko tool does that (the stick's copy of a
//! machine's layout carries no `snapshot_root`).
//!
//! Each change is a line on stdout; anything that fails is an error on
//! stderr (`bko-holt root-meta: ...`), the rest still done, exit status 1;
//! 2 for bad arguments.  Linux on a 64-bit architecture; elsewhere every
//! set fails.  A FreeBSD system's `snapshot_root` has a `freebsd` member and
//! is other/rootmeta.rs's: `root-meta TARGET --unlock` and `--layout FILE`.

use crate::json::{Obj, Value};
use std::io;
use std::path::Path;

/// btrfs's compression property, an xattr that `FS_IOC_SETFLAGS` on btrfs
/// rewrites (step 7b).
pub const BTRFS_COMPRESSION: &str = "btrfs.compression";

/// Whether SNAPSHOT names a whole snapshot, whose root has no node: an ID
/// alone (or `latest`), or `ID:/` (approved 2026-12-10, stick-backup.md
/// "Review answers"); not `ID:PATH`, a snapshot of a path, whose node in
/// the backup gives the root its metadata.
#[must_use]
pub fn whole_snapshot(snapshot: &str) -> bool {
    snapshot.split_once(':').is_none_or(|(_, p)| p == "/")
}

/// The layout's key (bko-store's `system-json --root`).
pub const KEY: &str = "snapshot_root";

/// The schema of `snapshot_root` this reads.
pub const SCHEMA: u64 = 1;

/// rustic-bko's `INODE_FLAGS` (`rustic_core` osattrs/linux.rs): what
/// chattr(1) sets, s u c S i a d A m j t D T C P F.
pub const INODE_FLAGS: u32 = 0x0000_0001
    | 0x0000_0002
    | 0x0000_0004
    | 0x0000_0008
    | 0x0000_0010
    | 0x0000_0020
    | 0x0000_0040
    | 0x0000_0080
    | 0x0000_0400
    | 0x0000_4000
    | 0x0000_8000
    | 0x0001_0000
    | 0x0002_0000
    | 0x0080_0000
    | 0x2000_0000
    | CASEFOLD;

/// `FS_CASEFOLD_FL`: set only while a directory is empty.
pub const CASEFOLD: u32 = 0x4000_0000;

/// The flags set last (rustic-bko's `KEPT_LATE`).
pub const KEPT_LATE: u32 = INODE_FLAGS & !CASEFOLD;

/// A time as utimensat takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ts {
    pub sec: i64,
    pub nsec: u32,
}

impl Ts {
    /// NS nanoseconds since the epoch (before it: negative).
    pub fn from_ns(ns: i64) -> Self {
        Self {
            sec: ns.div_euclid(1_000_000_000),
            // In 0..1e9.
            nsec: u32::try_from(ns.rem_euclid(1_000_000_000)).unwrap_or(0),
        }
    }

    /// `SEC.NNNNNNNNN`, the seconds signed.
    pub fn text(self) -> String {
        format!("{}.{:09}", self.sec, self.nsec)
    }

    /// `text`'s form back: seconds, a dot, nine digits.
    pub fn parse(s: &str) -> Option<Self> {
        let (sec, frac) = s.split_once('.')?;
        let digits = sec.strip_prefix('-').unwrap_or(sec);
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || frac.len() != 9
            || !frac.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Some(Self {
            sec: sec.parse().ok()?,
            nsec: frac.parse().ok()?,
        })
    }
}

/// The source's root as `snapshot_root` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootMeta {
    /// The permission bits (`S_IMODE`, up to 07777).
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub atime: Ts,
    pub mtime: Ts,
    /// Each extended attribute's name and value, in the source's order.
    pub xattrs: Vec<(String, Vec<u8>)>,
    /// Its `INODE_FLAGS`; None where its file system keeps none.
    pub flags: Option<u32>,
    /// Its project ID; None where its file system has none.
    pub projid: Option<u32>,
}

pub(crate) fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

pub(crate) fn hex_encode(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter()
        .fold(String::with_capacity(b.len() * 2), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
}

fn u32_of(v: &Value, k: &str) -> Result<u32, String> {
    v.get(k)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("its {k} isn't a number from 0 to 4294967295"))
}

fn opt_u32_of(v: &Value, k: &str) -> Result<Option<u32>, String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => u32_of(v, k).map(Some),
    }
}

fn ts_of(v: &Value, k: &str) -> Result<Ts, String> {
    v.get(k)
        .and_then(Value::as_i64)
        .map(Ts::from_ns)
        .ok_or_else(|| format!("its {k} isn't a time in nanoseconds"))
}

/// A name `root-meta`'s `--xattr NAME=HEX` can carry: a namespace's
/// prefix and more, no NUL, at most `XATTR_NAME_MAX` (255) bytes.
fn xattr_name_ok(n: &str) -> bool {
    n.contains('.') && !n.starts_with('.') && n.len() <= 255 && !n.contains('\0')
}

impl RootMeta {
    /// The layout's `snapshot_root`: None when it has none; an error when
    /// it has one this bko-holt can't read (a newer schema, a bad value).
    ///
    /// # Errors
    ///
    /// What is wrong with it, as a problem's text.
    pub fn of_layout(layout: &Value) -> Result<Option<Self>, String> {
        let Some(v) = layout.get(KEY).filter(|v| !matches!(v, Value::Null)) else {
            return Ok(None);
        };
        let why = |e: String| {
            format!(
                "the layout's {KEY} (the root directory's own metadata, which the backup kept): {e}"
            )
        };
        if v.as_object().is_none() {
            return Err(why("it isn't an object".into()));
        }
        match v.get_u64("schema") {
            Some(SCHEMA) => {}
            other => {
                return Err(why(format!(
                    "its schema is {}, and this bko-holt reads {SCHEMA}: use a newer bko-holt",
                    other.map_or_else(|| "missing".into(), |n| n.to_string())
                )));
            }
        }
        let mode = u32_of(v, "mode").map_err(why)?;
        if mode > 0o7777 {
            return Err(why(format!(
                "its mode {mode:o} has more than permission bits"
            )));
        }
        let mut xattrs = Vec::new();
        for x in v
            .get("xattrs")
            .and_then(Value::as_array)
            .ok_or_else(|| why("its xattrs isn't a list".into()))?
        {
            let name = x
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| xattr_name_ok(n))
                .ok_or_else(|| why("an xattr's name isn't one".into()))?;
            let val = x
                .get("hex")
                .and_then(Value::as_str)
                .and_then(hex_decode)
                .ok_or_else(|| why(format!("xattr {name}'s value isn't hex")))?;
            if xattrs.iter().any(|(n, _): &(String, Vec<u8>)| n == name) {
                return Err(why(format!("xattr {name} is there twice")));
            }
            xattrs.push((name.to_string(), val));
        }
        Ok(Some(Self {
            mode,
            uid: u32_of(v, "uid").map_err(why)?,
            gid: u32_of(v, "gid").map_err(why)?,
            atime: ts_of(v, "atime_ns").map_err(why)?,
            mtime: ts_of(v, "mtime_ns").map_err(why)?,
            xattrs,
            flags: opt_u32_of(v, "flags")
                .map_err(why)?
                .map(|f| f & INODE_FLAGS),
            projid: opt_u32_of(v, "projid").map_err(why)?,
        }))
    }

    /// `root-meta`'s arguments after TARGET.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            "--mode".into(),
            format!("{:04o}", self.mode),
            "--owner".into(),
            format!("{}:{}", self.uid, self.gid),
            "--atime".into(),
            self.atime.text(),
            "--mtime".into(),
            self.mtime.text(),
        ];
        for (n, v) in &self.xattrs {
            a.extend(["--xattr".into(), format!("{n}={}", hex_encode(v))]);
        }
        if let Some(f) = self.flags {
            a.extend(["--flags".into(), format!("0x{f:08x}")]);
        }
        if let Some(p) = self.projid {
            a.extend(["--projid".into(), p.to_string()]);
        }
        a
    }

    /// `args` read back.
    ///
    /// # Errors
    ///
    /// The bad argument.
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        let mut m = Self {
            mode: u32::MAX,
            uid: 0,
            gid: 0,
            atime: Ts { sec: 0, nsec: 0 },
            mtime: Ts { sec: 0, nsec: 0 },
            xattrs: Vec::new(),
            flags: None,
            projid: None,
        };
        let (mut owner, mut at, mut mt) = (false, false, false);
        let mut it = args.iter();
        while let Some(k) = it.next() {
            let v = it.next().ok_or_else(|| format!("{k} needs a value"))?;
            let bad = || format!("{k} {v}: not one");
            match k.as_str() {
                "--mode" => {
                    m.mode = u32::from_str_radix(v, 8)
                        .ok()
                        .filter(|n| *n <= 0o7777)
                        .ok_or_else(bad)?;
                }
                "--owner" => {
                    let (u, g) = v.split_once(':').ok_or_else(bad)?;
                    m.uid = u.parse().map_err(|_| bad())?;
                    m.gid = g.parse().map_err(|_| bad())?;
                    owner = true;
                }
                "--atime" => {
                    m.atime = Ts::parse(v).ok_or_else(bad)?;
                    at = true;
                }
                "--mtime" => {
                    m.mtime = Ts::parse(v).ok_or_else(bad)?;
                    mt = true;
                }
                "--xattr" => {
                    let (n, h) = v.rsplit_once('=').ok_or_else(bad)?;
                    if !xattr_name_ok(n) || m.xattrs.iter().any(|(x, _)| x == n) {
                        return Err(bad());
                    }
                    m.xattrs
                        .push((n.to_string(), hex_decode(h).ok_or_else(bad)?));
                }
                "--flags" => {
                    let h = v.strip_prefix("0x").ok_or_else(bad)?;
                    m.flags = Some(u32::from_str_radix(h, 16).map_err(|_| bad())? & INODE_FLAGS);
                }
                "--projid" => m.projid = Some(v.parse().map_err(|_| bad())?),
                _ => return Err(format!("{k}: no such option")),
            }
        }
        if m.mode == u32::MAX || !owner || !at || !mt {
            return Err("--mode, --owner, --atime and --mtime are all needed".into());
        }
        Ok(m)
    }

    /// What the layout's `snapshot_root` is for M (bko-store's form, for
    /// tests).
    pub fn to_value(&self) -> Value {
        let ns = |t: Ts| t.sec * 1_000_000_000 + i64::from(t.nsec);
        let xs: Vec<Value> = self
            .xattrs
            .iter()
            .map(|(n, v)| {
                Obj::new()
                    .set("name", n.as_str())
                    .set("hex", hex_encode(v))
                    .build()
            })
            .collect();
        Obj::new()
            .set("schema", SCHEMA)
            .set("mode", u64::from(self.mode))
            .set("uid", u64::from(self.uid))
            .set("gid", u64::from(self.gid))
            .set("atime_ns", Value::Int(ns(self.atime)))
            .set("mtime_ns", Value::Int(ns(self.mtime)))
            .set("xattrs", Value::Arr(xs))
            .set(
                "flags",
                self.flags
                    .map_or(Value::Null, |f| Value::UInt(u64::from(f))),
            )
            .set(
                "projid",
                self.projid
                    .map_or(Value::Null, |p| Value::UInt(u64::from(p))),
            )
            .build()
    }
}

/// The xattr namespaces a restore writes, which `root-meta` makes the
/// source's exactly; any other (a file system's own, as ext4's
/// `system.data`) it leaves alone.
pub fn managed(name: &str) -> bool {
    ["user.", "trusted.", "security."]
        .iter()
        .any(|p| name.starts_with(p))
        || name == "system.posix_acl_access"
        || name == "system.posix_acl_default"
}

/// What `apply` reads of the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// `st_mode`, the type bits too.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

/// The kernel's calls `apply` makes, on one path, never following it.
/// Each fails as the system call it stands for.
#[allow(clippy::missing_errors_doc, reason = "each fails as its system call")]
pub trait Sys {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat>;
    fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>>;
    fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()>;
    fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()>;
    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()>;
    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()>;
    fn set_times(&mut self, p: &Path, atime: Ts, mtime: Ts) -> io::Result<()>;
    /// Its inode flags; None where its file system keeps none.
    fn flags(&mut self, p: &Path) -> io::Result<Option<u32>>;
    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()>;
    /// Its immutable and append-only flags made FLAGS's (`FS_IMMUTABLE_FL`,
    /// `FS_APPEND_FL`; its other bits ignored), through
    /// `FS_IOC_FSGETXATTR` and `FS_IOC_FSSETXATTR`: the kernel keeps every
    /// other flag, and btrfs its compression property.
    fn set_restricting(&mut self, p: &Path, flags: u32) -> io::Result<()>;
    /// Its project ID; None where its file system has none.
    fn projid(&mut self, p: &Path) -> io::Result<Option<u32>>;
    fn set_projid(&mut self, p: &Path, id: u32) -> io::Result<()>;
}

/// What `apply` did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub done: Vec<String>,
    pub warnings: Vec<String>,
    pub failed: Vec<String>,
}

/// `FS_IMMUTABLE_FL | FS_APPEND_FL`.
const RESTRICTING: u32 = super::unflag::RESTRICTING;

/// An error that says the file system hasn't the thing (EINVAL, ENOTTY,
/// EOPNOTSUPP), as rustic-bko tells Unsupported from a failure.
fn unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(22 | 25 | 95))
}

/// Step 7a when the file system refused WANT as a whole as unsupported:
/// each flag that differs from C alone (the restricting ones last), as
/// rustic-bko's `set_flags_best_effort`; those it refuses as unsupported
/// warn, any other refusal fails.  The flags it leaves.
fn flags_one_by_one(t: &Path, c: u32, want: u32, sys: &mut impl Sys, r: &mut Report) -> u32 {
    let mut cur = c;
    let mut refused = 0;
    let bits = (0..32).map(|i| 1u32 << i).filter(|b| (want ^ c) & b != 0);
    let (late, first): (Vec<u32>, Vec<u32>) = bits.partition(|b| b & RESTRICTING != 0);
    for bit in first.into_iter().chain(late) {
        let next = cur ^ bit;
        match sys.set_flags(t, next) {
            Ok(()) => cur = next,
            Err(e) if unsupported(&e) => refused |= bit,
            Err(e) => r.failed.push(format!("inode flag 0x{bit:08x}: {e}")),
        }
    }
    if cur != c {
        r.done
            .push(format!("inode flags 0x{cur:08x} (were 0x{c:08x})"));
    }
    if refused != 0 {
        r.warnings.push(format!(
            "inode flags 0x{refused:08x}: the target's file system doesn't take them, so they stay as the restore left them"
        ));
    }
    cur
}

/// `struct fsxattr`'s xflags XF with `FS_XFLAG_IMMUTABLE` (0x8) and
/// `FS_XFLAG_APPEND` (0x10) as FLAGS's `FS_IMMUTABLE_FL` and
/// `FS_APPEND_FL` have them, the rest of XF kept.
#[must_use]
pub fn fsx_restricting(xf: u32, flags: u32) -> u32 {
    const XFLAG_IMMUTABLE: u32 = 0x8;
    const XFLAG_APPEND: u32 = 0x10;
    let mut x = xf & !(XFLAG_IMMUTABLE | XFLAG_APPEND);
    if flags & super::unflag::IMMUTABLE != 0 {
        x |= XFLAG_IMMUTABLE;
    }
    if flags & super::unflag::APPEND != 0 {
        x |= XFLAG_APPEND;
    }
    x
}

/// M onto the directory T, through SYS (the module's steps 1-7).
#[allow(
    clippy::many_single_char_names,
    reason = "t, m, r: the target, its metadata, the report"
)]
pub fn apply(t: &Path, m: &RootMeta, sys: &mut impl Sys) -> Report {
    let mut r = Report::default();
    let st = match sys.lstat(t) {
        Ok(st) if st.mode & 0o170_000 == 0o040_000 => st,
        Ok(_) => {
            r.failed.push(format!("{}: not a directory", t.display()));
            return r;
        }
        Err(e) => {
            r.failed.push(format!("{}: {e}", t.display()));
            return r;
        }
    };
    let fail = |r: &mut Report, what: &str, e: io::Error| r.failed.push(format!("{what}: {e}"));
    // 1. A restricting flag refuses every later step.
    let mut cur_flags = match sys.flags(t) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut r, "reading its inode flags", e);
            None
        }
    };
    if let Some(f) = cur_flags.filter(|f| f & RESTRICTING != 0) {
        match sys.set_flags(t, f & !RESTRICTING) {
            Ok(()) => cur_flags = Some(f & !RESTRICTING),
            Err(e) => fail(&mut r, "taking its immutable or append-only flag off", e),
        }
    }
    // 2.
    if (st.uid, st.gid) != (m.uid, m.gid) {
        match sys.chown(t, m.uid, m.gid) {
            Ok(()) => r.done.push(format!(
                "owner {}:{} (was {}:{})",
                m.uid, m.gid, st.uid, st.gid
            )),
            Err(e) => fail(&mut r, &format!("owner {}:{}", m.uid, m.gid), e),
        }
    }
    // 3.
    let had = match sys.xattr_names(t) {
        Ok(n) => n,
        Err(e) => {
            fail(&mut r, "listing its extended attributes", e);
            Vec::new()
        }
    };
    // btrfs's compression property, once set here: step 7b sets it again.
    let mut compression: Option<&[u8]> = None;
    for (n, v) in &m.xattrs {
        match sys.set_xattr(t, n, v) {
            Ok(()) => {
                r.done.push(format!("xattr {n} ({} bytes)", v.len()));
                if n == BTRFS_COMPRESSION {
                    compression = Some(v);
                }
            }
            // btrfs's own properties (`btrfs.compression`) on a root that
            // isn't btrfs now (--reformat /=ext4): ext4, XFS and F2FS refuse
            // the namespace as unsupported (EOPNOTSUPP only), which warns,
            // as rustic-bko's restore of every other node does, and as
            // docs/design/reformat.md says (audit meta-2).
            Err(e) if n.starts_with("btrfs.") && e.raw_os_error() == Some(95) => {
                r.warnings.push(format!(
                    "xattr {n}: the target's file system doesn't take btrfs's properties ({e}), so it isn't set"
                ));
            }
            Err(e) => fail(&mut r, &format!("xattr {n}"), e),
        }
    }
    for n in had
        .iter()
        .filter(|n| managed(n) && !m.xattrs.iter().any(|(x, _)| x == *n))
    {
        match sys.remove_xattr(t, n) {
            Ok(()) => r
                .done
                .push(format!("xattr {n} removed (the source had none)")),
            Err(e) => fail(&mut r, &format!("removing xattr {n}"), e),
        }
    }
    // 4. After the ACLs, whatever the mode was.
    match sys.chmod(t, m.mode) {
        Ok(()) => r.done.push(format!(
            "mode {:04o} (was {:04o})",
            m.mode,
            st.mode & 0o7777
        )),
        Err(e) => fail(&mut r, &format!("mode {:04o}", m.mode), e),
    }
    // 5.
    if let Some(want) = m.projid {
        match sys.projid(t) {
            Ok(Some(c)) if c == want => {}
            Ok(None) if want == 0 => {}
            Ok(Some(c)) => match sys.set_projid(t, want) {
                Ok(()) => r.done.push(format!("project ID {want} (was {c})")),
                Err(e) if unsupported(&e) => r.warnings.push(format!(
                    "project ID {want}: the target's file system doesn't take it ({e}), so it stays {c}"
                )),
                Err(e) => fail(&mut r, &format!("project ID {want}"), e),
            },
            // What the file system can't hold warns, as rustic-bko's
            // restore of every other node does (Unsupported).
            Ok(None) => r.warnings.push(format!(
                "project ID {want}: the target's file system has no project IDs"
            )),
            Err(e) => fail(&mut r, "reading its project ID", e),
        }
    }
    // 6.
    match sys.set_times(t, m.atime, m.mtime) {
        Ok(()) => r
            .done
            .push(format!("atime {} mtime {}", m.atime.text(), m.mtime.text())),
        Err(e) => fail(&mut r, "atime and mtime", e),
    }
    // 7. Last: an immutable flag refuses any change after it.
    let src = m.flags.unwrap_or(0);
    match cur_flags {
        Some(c) => {
            if (src ^ c) & CASEFOLD != 0 {
                r.warnings.push(format!(
                    "casefolding is {} on the source's root and {} here: a file system changes it only on an empty directory, so it stays",
                    if src & CASEFOLD != 0 { "on" } else { "off" },
                    if c & CASEFOLD != 0 { "on" } else { "off" }
                ));
            }
            let want = (c & !KEPT_LATE) | (src & KEPT_LATE);
            // 7a. All but immutable and append-only.
            let open = want & !RESTRICTING;
            let mut now = c;
            let set = open != c;
            if set {
                match sys.set_flags(t, open) {
                    Ok(()) => {
                        now = open;
                        r.done
                            .push(format!("inode flags 0x{open:08x} (were 0x{c:08x})"));
                    }
                    Err(e) if unsupported(&e) => now = flags_one_by_one(t, c, open, sys, &mut r),
                    Err(e) => fail(&mut r, &format!("inode flags 0x{open:08x}"), e),
                }
            }
            // 7b. On btrfs, 7a's FS_IOC_SETFLAGS rewrote the property
            // step 3 set.
            if let Some(v) = compression.filter(|_| set) {
                match sys.set_xattr(t, BTRFS_COMPRESSION, v) {
                    Ok(()) => r.done.push(format!(
                        "xattr {BTRFS_COMPRESSION} ({} bytes) again, after the inode flags",
                        v.len()
                    )),
                    Err(e) => fail(
                        &mut r,
                        &format!("xattr {BTRFS_COMPRESSION} again, after the inode flags"),
                        e,
                    ),
                }
            }
            // 7c. Immutable and append-only last, through
            // FS_IOC_FSSETXATTR, which keeps 7a's flags and 7b's property.
            let lock = want & RESTRICTING;
            let had = now & RESTRICTING;
            if lock != had {
                match sys.set_restricting(t, lock) {
                    Ok(()) => r.done.push(format!(
                        "inode flags 0x{lock:08x} (immutable, append-only; were 0x{had:08x}), through FS_IOC_FSSETXATTR"
                    )),
                    Err(e) if unsupported(&e) => {
                        let next = (now & !RESTRICTING) | lock;
                        match sys.set_flags(t, next) {
                            Ok(()) => r
                                .done
                                .push(format!("inode flags 0x{next:08x} (were 0x{now:08x})")),
                            Err(e) if unsupported(&e) => r.warnings.push(format!(
                                "inode flags 0x{:08x}: the target's file system doesn't take them, so they stay as the restore left them",
                                lock ^ had
                            )),
                            Err(e) => fail(&mut r, &format!("inode flags 0x{next:08x}"), e),
                        }
                    }
                    Err(e) => fail(
                        &mut r,
                        &format!("inode flags 0x{lock:08x} (immutable, append-only)"),
                        e,
                    ),
                }
            }
        }
        None if src & KEPT_LATE != 0 => r.warnings.push(format!(
            "inode flags 0x{:08x}: the target's file system keeps none",
            src & KEPT_LATE
        )),
        None => {}
    }
    r
}

impl super::commands::Builder<'_> {
    /// Without --repo: the root's own metadata to put back by hand once
    /// the backup is restored, where the layout keeps it.
    pub(crate) fn root_meta_by_hand_note(&mut self) -> Vec<super::commands::Cmd> {
        if let Some(note) = self.freebsd_root_by_hand() {
            return vec![note];
        }
        if let Some(note) = self.other_systems_root() {
            return vec![note];
        }
        match RootMeta::of_layout(&self.layout.v) {
            Ok(Some(m)) if whole_snapshot(&self.opts.snapshot) => {
                let mut argv = vec![
                    "bko-holt".to_string(),
                    "root-meta".into(),
                    self.opts.target.clone(),
                ];
                argv.extend(m.args());
                vec![super::commands::Cmd::note(format!(
                    "then give the restored root its own metadata, which a snapshot of / has no node for: {}",
                    argv.iter()
                        .map(|a| super::shell_quote(a))
                        .collect::<Vec<_>>()
                        .join(" ")
                ))]
            }
            Ok(_) => Vec::new(),
            Err(e) => {
                self.problems.push(e);
                Vec::new()
            }
        }
    }

    /// A FreeBSD document that this load isn't to put back (another
    /// system's layout): a note, whatever the way of the restore.
    fn other_systems_root(&self) -> Option<super::commands::Cmd> {
        self.layout
            .v
            .get(KEY)
            .filter(|v| crate::other::rootmeta::is_freebsds(v) && whole_snapshot(&self.opts.snapshot))
            .map(|_| {
                super::commands::Cmd::note(format!(
                    "the layout's root directory metadata ({KEY}) is a FreeBSD system's, so the root keeps what the restore gave it"
                ))
            })
    }

    /// The restore stage's step after the archiver (and the shared
    /// snapshots, thin volumes and raw partitions): the layout's
    /// `snapshot_root` put back on the target's root by `bko-holt
    /// root-meta`.  None without one; a note for a snapshot named
    /// `ID:PATH` (its root has its node; `ID:/` is a whole snapshot) or a
    /// system that isn't Linux; a problem for one this can't read.
    pub(crate) fn root_meta_cmds(&mut self) -> Vec<super::commands::Cmd> {
        use super::commands::Cmd;
        let m = match RootMeta::of_layout(&self.layout.v) {
            Ok(Some(m)) => m,
            Ok(None) => return Vec::new(),
            Err(e) => {
                self.problems.push(e);
                return Vec::new();
            }
        };
        if !whole_snapshot(&self.opts.snapshot) {
            return vec![Cmd::note(format!(
                "the layout keeps the root directory's own metadata ({KEY}) for a snapshot of / alone; snapshot {} is of a path, whose node in the backup gave the root its metadata (--target-metadata)",
                self.opts.snapshot
            ))];
        }
        // FreeBSD's, on FreeBSD (other/rootmeta.rs).
        if let Some(cmds) = self.freebsd_root_cmds(crate::other::rootmeta::AFTER_ARCHIVER) {
            return cmds;
        }
        if self.fam.is_some() {
            return vec![Cmd::note(format!(
                "the layout keeps the root directory's own metadata ({KEY}); `bko-holt root-meta` puts it back on Linux only, so here the root keeps what the restore gave it"
            ))];
        }
        if let Some(note) = self.other_systems_root() {
            return vec![note];
        }
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let mut argv = vec![exe, "root-meta".into(), self.opts.target.clone()];
        argv.extend(m.args());
        vec![Cmd { argv, ..Cmd::default() }.warns().why(
            "the root directory's own metadata (owner, mode, times, extended attributes and SELinux label, ACLs, flags, project ID) as the backup kept it in the snapshot's system.json: a snapshot of / (--as-path /) has no node for its root, so the restore leaves it as mkfs made it",
        )]
    }
}

/// The kernel's calls.
pub struct Real;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod sys {
    use std::os::raw::{c_char, c_int, c_long, c_void};

    #[repr(C)]
    pub(super) struct Timespec {
        pub(super) tv_sec: i64,
        pub(super) tv_nsec: c_long,
    }

    /// `struct fsxattr` (linux/fs.h): 28 bytes.
    #[repr(C)]
    #[derive(Default)]
    pub(super) struct FsXattr {
        pub(super) xflags: u32,
        pub(super) extsize: u32,
        pub(super) nextents: u32,
        pub(super) projid: u32,
        pub(super) cowextsize: u32,
        pub(super) pad: [u8; 8],
    }

    pub(super) const AT_FDCWD: c_int = -100;
    pub(super) const AT_SYMLINK_NOFOLLOW: c_int = 0x100;

    /// ioctl's request as the libc declares it: an int in musl's, an
    /// unsigned long in glibc's.
    #[cfg(target_env = "musl")]
    pub(super) type IoctlReq = c_int;
    #[cfg(not(target_env = "musl"))]
    pub(super) type IoctlReq = std::os::raw::c_ulong;

    /// `FS_IOC_FSGETXATTR`, _IOR('X', 31, struct fsxattr), and
    /// `FS_IOC_FSSETXATTR`, _IOW('X', 32, struct fsxattr), in the generic
    /// encoding (x86, arm, riscv, loongarch).
    #[allow(
        clippy::cast_possible_wrap,
        reason = "musl's request is the same 32 bits as an int"
    )]
    pub(super) const FSGETXATTR: IoctlReq = 0x801C_581F_u32 as IoctlReq;
    #[allow(
        clippy::cast_possible_wrap,
        reason = "musl's request is the same 32 bits as an int"
    )]
    pub(super) const FSSETXATTR: IoctlReq = 0x401C_5820_u32 as IoctlReq;

    // SAFETY: each libc's prototypes on Linux (glibc, musl): utimensat(2),
    // ioctl(2) (variadic, the request as IoctlReq), llistxattr(2),
    // lgetxattr(2), lsetxattr(2), lremovexattr(2) and syscall(2); on a 64-bit
    // architecture timespec is Timespec's layout.
    unsafe extern "C" {
        pub(super) fn utimensat(
            dirfd: c_int,
            path: *const c_char,
            times: *const Timespec,
            flags: c_int,
        ) -> c_int;
        pub(super) fn ioctl(fd: c_int, request: IoctlReq, ...) -> c_int;
        pub(super) fn llistxattr(path: *const c_char, list: *mut c_char, size: usize) -> isize;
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
        pub(super) fn lremovexattr(path: *const c_char, name: *const c_char) -> c_int;
        pub(super) fn syscall(number: c_long, ...) -> c_long;
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn cpath(p: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| io::Error::from_raw_os_error(22))
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn rc(r: std::os::raw::c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// P opened (read-only, a directory, not followed) for its ioctls.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn open_dir(p: &Path) -> io::Result<std::fs::File> {
    open_unfollowed(p, true)
}

/// P opened read-only, not followed; with DIR, only a directory.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn open_unfollowed(p: &Path, dir: bool) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK, the same on every Linux
    // architecture holt builds for but arm's and aarch64's O_DIRECTORY and
    // O_NOFOLLOW (0o40000, 0o100000 there).
    let (directory, nofollow) = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
        (0o40_000, 0o100_000)
    } else {
        (0o200_000, 0o400_000)
    };
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(if dir { directory } else { 0 } | nofollow | 0o4000)
        .open(p)
}

/// The regular file P's mode set, P not followed (`grub-meta`,
/// load/grubmeta.rs).
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(super) fn chmod_file(p: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let f = open_unfollowed(p, false)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    f.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// When P, not followed, was made (statx(2)'s birth time: seconds and
/// nanoseconds), where the file system says it (`grub-meta`).  By syscall(2):
/// std's `Metadata::created` has none on musl.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(super) fn born(p: &Path) -> Option<(i64, i64)> {
    use std::os::raw::{c_int, c_long, c_uint};
    const STATX: c_long = if cfg!(target_arch = "x86_64") { 332 } else { 291 };
    const AT_FDCWD: c_int = -100;
    const AT_SYMLINK_NOFOLLOW: c_int = 0x100;
    const STATX_BTIME: c_uint = 0x800;
    let c = cpath(p).ok()?;
    // struct statx: 256 bytes, u64s at most, stx_mask first, stx_btime at 80
    // (an i64, then a u32).
    let mut buf = [0u64; 32];
    // SAFETY: the kernel's statx(dirfd, path, flags, mask, buf): c is
    // NUL-ended, and buf is as long and as aligned as a struct statx.
    let r = unsafe {
        sys::syscall(
            STATX,
            AT_FDCWD,
            c.as_ptr(),
            AT_SYMLINK_NOFOLLOW,
            STATX_BTIME,
            buf.as_mut_ptr(),
        )
    };
    // Little-endian, as both architectures are here.
    let mask = c_uint::try_from(buf[0] & 0xffff_ffff).ok()?;
    let nsec = i64::try_from(buf[11] & 0xffff_ffff).ok()?;
    (r == 0 && mask & STATX_BTIME != 0).then_some((i64::from_ne_bytes(buf[10].to_ne_bytes()), nsec))
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub(super) fn born(_p: &Path) -> Option<(i64, i64)> {
    None
}

/// The value of P's extended attribute NAME, P not followed (`grub-meta`).
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(super) fn get_xattr(p: &Path, name: &str) -> io::Result<Vec<u8>> {
    let c = cpath(p)?;
    let n = std::ffi::CString::new(name).map_err(|_| io::Error::from_raw_os_error(22))?;
    // XATTR_SIZE_MAX, the most a value holds.
    let mut buf = vec![0u8; 65536];
    // SAFETY: c and n are NUL-ended; buf is writable for its length, which
    // is passed.
    let got =
        unsafe { sys::lgetxattr(c.as_ptr(), n.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    let got = usize::try_from(got).map_err(|_| io::Error::last_os_error())?;
    buf.truncate(got);
    Ok(buf)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub(super) fn chmod_file(_p: &Path, _mode: u32) -> io::Result<()> {
    Err(io::Error::other("not on this system"))
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub(super) fn get_xattr(_p: &Path, _name: &str) -> io::Result<Vec<u8>> {
    Err(io::Error::other("not on this system"))
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
impl Sys for Real {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(p)?;
        Ok(Stat {
            mode: m.mode(),
            uid: m.uid(),
            gid: m.gid(),
        })
    }

    fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
        let c = cpath(p)?;
        loop {
            // SAFETY: c is NUL-ended; a null list with size 0 asks the size.
            let n = unsafe { sys::llistxattr(c.as_ptr(), std::ptr::null_mut(), 0) };
            let Ok(n) = usize::try_from(n) else {
                return Err(io::Error::last_os_error());
            };
            let mut buf = vec![0u8; n];
            // SAFETY: buf is writable for its length, which is passed.
            let got = unsafe { sys::llistxattr(c.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
            match usize::try_from(got) {
                Ok(g) => {
                    buf.truncate(g);
                    return Ok(buf
                        .split(|&b| b == 0)
                        .filter(|s| !s.is_empty())
                        .map(|s| String::from_utf8_lossy(s).into_owned())
                        .collect());
                }
                // ERANGE: it grew in between; ask again.
                Err(_) if io::Error::last_os_error().raw_os_error() == Some(34) => {}
                Err(_) => return Err(io::Error::last_os_error()),
            }
        }
    }

    fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()> {
        let c = cpath(p)?;
        let n = std::ffi::CString::new(name).map_err(|_| io::Error::from_raw_os_error(22))?;
        // SAFETY: c and n are NUL-ended; value is readable for its length.
        rc(unsafe {
            sys::lsetxattr(
                c.as_ptr(),
                n.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        })
    }

    fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()> {
        let c = cpath(p)?;
        let n = std::ffi::CString::new(name).map_err(|_| io::Error::from_raw_os_error(22))?;
        // SAFETY: c and n are NUL-ended.
        rc(unsafe { sys::lremovexattr(c.as_ptr(), n.as_ptr()) })
    }

    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
        std::os::unix::fs::lchown(p, Some(uid), Some(gid))
    }

    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // Through the directory opened unfollowed: a symlink put there
        // since isn't chmodded through.
        open_dir(p)?.set_permissions(std::fs::Permissions::from_mode(mode))
    }

    fn set_times(&mut self, p: &Path, atime: Ts, mtime: Ts) -> io::Result<()> {
        let c = cpath(p)?;
        let ts = |t: Ts| sys::Timespec {
            tv_sec: t.sec,
            tv_nsec: std::os::raw::c_long::from(t.nsec),
        };
        let times = [ts(atime), ts(mtime)];
        // SAFETY: c is NUL-ended and times two timespecs, both living for
        // the call, which only reads them.
        rc(unsafe {
            sys::utimensat(
                sys::AT_FDCWD,
                c.as_ptr(),
                times.as_ptr(),
                sys::AT_SYMLINK_NOFOLLOW,
            )
        })
    }

    fn flags(&mut self, p: &Path) -> io::Result<Option<u32>> {
        use super::unflag::{Flags, Kernel};
        Kernel.get(&open_dir(p)?)
    }

    fn set_flags(&mut self, p: &Path, flags: u32) -> io::Result<()> {
        use super::unflag::{Flags, Kernel};
        Kernel.set(&open_dir(p)?, flags)
    }

    fn projid(&mut self, p: &Path) -> io::Result<Option<u32>> {
        use std::os::fd::AsRawFd;
        let f = open_dir(p)?;
        let mut x = sys::FsXattr::default();
        // SAFETY: f is open for the call; FS_IOC_FSGETXATTR writes one
        // struct fsxattr through the pointer, to x, which outlives it.
        if unsafe { sys::ioctl(f.as_raw_fd(), sys::FSGETXATTR, &raw mut x) } == 0 {
            return Ok(Some(x.projid));
        }
        let err = io::Error::last_os_error();
        // ENOTTY, EINVAL, EOPNOTSUPP: no project IDs here.
        match err.raw_os_error() {
            Some(25 | 22 | 95) => Ok(None),
            _ => Err(err),
        }
    }

    fn set_projid(&mut self, p: &Path, id: u32) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let f = open_dir(p)?;
        let mut x = sys::FsXattr::default();
        // SAFETY: as in projid: the kernel fills x.
        rc(unsafe { sys::ioctl(f.as_raw_fd(), sys::FSGETXATTR, &raw mut x) })?;
        x.projid = id;
        // SAFETY: f is open; FS_IOC_FSSETXATTR reads one struct fsxattr
        // through the pointer, from x, which outlives the call.
        rc(unsafe { sys::ioctl(f.as_raw_fd(), sys::FSSETXATTR, &raw const x) })
    }

    fn set_restricting(&mut self, p: &Path, flags: u32) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let f = open_dir(p)?;
        let mut x = sys::FsXattr::default();
        // SAFETY: as in projid: the kernel fills x.
        rc(unsafe { sys::ioctl(f.as_raw_fd(), sys::FSGETXATTR, &raw mut x) })?;
        x.xflags = fsx_restricting(x.xflags, flags);
        // SAFETY: f is open; FS_IOC_FSSETXATTR reads one struct fsxattr
        // through the pointer, from x, which outlives the call.
        rc(unsafe { sys::ioctl(f.as_raw_fd(), sys::FSSETXATTR, &raw const x) })
    }
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
impl Sys for Real {
    fn lstat(&mut self, _p: &Path) -> io::Result<Stat> {
        Err(io::Error::other(
            "root-meta works only on Linux, on a 64-bit architecture",
        ))
    }
    fn xattr_names(&mut self, _p: &Path) -> io::Result<Vec<String>> {
        Err(io::Error::other("not on this system"))
    }
    fn set_xattr(&mut self, _p: &Path, _n: &str, _v: &[u8]) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn remove_xattr(&mut self, _p: &Path, _n: &str) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn chown(&mut self, _p: &Path, _u: u32, _g: u32) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn chmod(&mut self, _p: &Path, _m: u32) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn set_times(&mut self, _p: &Path, _a: Ts, _m: Ts) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn flags(&mut self, _p: &Path) -> io::Result<Option<u32>> {
        Ok(None)
    }
    fn set_flags(&mut self, _p: &Path, _f: u32) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn projid(&mut self, _p: &Path) -> io::Result<Option<u32>> {
        Ok(None)
    }
    fn set_projid(&mut self, _p: &Path, _i: u32) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
    fn set_restricting(&mut self, _p: &Path, _f: u32) -> io::Result<()> {
        Err(io::Error::other("not on this system"))
    }
}

pub const USAGE: &str = "usage: bko-holt root-meta TARGET --mode OCTAL --owner UID:GID --atime SEC.NSEC --mtime SEC.NSEC [--xattr NAME=HEX]... [--flags 0xHEX] [--projid N]
       bko-holt root-meta TARGET {--unlock | --layout FILE | --read}    (FreeBSD)";

/// `bko-holt root-meta TARGET ...`.
pub fn main(args: &[String]) -> u8 {
    let Some((t, rest)) = args.split_first().filter(|(t, _)| !t.starts_with('-')) else {
        eprintln!("{USAGE}");
        return 2;
    };
    if let Some(status) = crate::other::rootmeta::main(t, rest) {
        return status;
    }
    let m = match RootMeta::from_args(rest) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("bko-holt root-meta: {e}\n{USAGE}");
            return 2;
        }
    };
    report(t, &apply(Path::new(t), &m, &mut Real))
}

/// R, what was done to T, printed; the exit status.
pub(crate) fn report(t: &str, r: &Report) -> u8 {
    for d in &r.done {
        println!("root-meta: {t}: {d}");
    }
    for w in &r.warnings {
        eprintln!("warning: bko-holt root-meta: {t}: {w}");
    }
    for f in &r.failed {
        eprintln!("bko-holt root-meta: {t}: {f}");
    }
    u8::from(!r.failed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn meta() -> RootMeta {
        RootMeta {
            mode: 0o751,
            uid: 0,
            gid: 0,
            atime: Ts {
                sec: 1_700_000_000,
                nsec: 123_456_789,
            },
            mtime: Ts {
                sec: -2,
                nsec: 500_000_000,
            },
            xattrs: vec![
                (
                    "security.selinux".into(),
                    b"system_u:object_r:root_t:s0\0".to_vec(),
                ),
                (
                    "system.posix_acl_default".into(),
                    vec![2, 0, 0, 0, 1, 0, 7, 0],
                ),
                ("user.a=b".into(), vec![]),
            ],
            flags: Some(0x10 | 0x80),
            projid: Some(0),
        }
    }

    #[test]
    fn times_in_nanoseconds_and_as_text() {
        assert_eq!(
            Ts::from_ns(1_500_000_000),
            Ts {
                sec: 1,
                nsec: 500_000_000
            }
        );
        assert_eq!(
            Ts::from_ns(-1_500_000_000),
            Ts {
                sec: -2,
                nsec: 500_000_000
            }
        );
        assert_eq!(Ts::from_ns(0), Ts { sec: 0, nsec: 0 });
        assert_eq!(Ts { sec: -2, nsec: 5 }.text(), "-2.000000005");
        for t in [
            Ts { sec: -2, nsec: 5 },
            Ts {
                sec: 1_733_580_000,
                nsec: 999_999_999,
            },
        ] {
            assert_eq!(Ts::parse(&t.text()), Some(t));
        }
        for bad in [
            "",
            "1",
            "1.5",
            "1.0000000000",
            "-.000000000",
            "x.000000000",
            "1.00000000x",
        ] {
            assert_eq!(Ts::parse(bad), None, "{bad}");
        }
    }

    /// The layout's form and the command line's both give the same back.
    #[test]
    fn the_layouts_form_and_the_arguments_round_trip() {
        let m = meta();
        let lay = Obj::new()
            .set("format", "bko-holt")
            .set(KEY, m.to_value())
            .build();
        let text = lay.pretty();
        let back = RootMeta::of_layout(&crate::json::parse(&text).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(back, m);
        let args = m.args();
        assert_eq!(
            &args[..8],
            [
                "--mode",
                "0751",
                "--owner",
                "0:0",
                "--atime",
                "1700000000.123456789",
                "--mtime",
                "-2.500000000"
            ]
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--xattr" && w[1] == "user.a=b="),
            "{args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--flags" && w[1] == "0x00000090"),
            "{args:?}"
        );
        assert_eq!(RootMeta::from_args(&args).unwrap(), m);
        // None, null, and the flags rustic-bko doesn't keep dropped.
        let none = Obj::new().set("format", "bko-holt").build();
        assert_eq!(RootMeta::of_layout(&none).unwrap(), None);
        let null = Obj::new().set(KEY, Value::Null).build();
        assert_eq!(RootMeta::of_layout(&null).unwrap(), None);
        let mut v = m.to_value();
        if let Value::Obj(o) = &mut v {
            for (k, x) in o.iter_mut() {
                if k == "flags" {
                    *x = Value::UInt(0x0008_1010);
                }
            }
        }
        let got = RootMeta::of_layout(&Obj::new().set(KEY, v).build())
            .unwrap()
            .unwrap();
        assert_eq!(got.flags, Some(0x10));
    }

    /// A `snapshot_root` this can't read is refused, never half-read.
    #[test]
    fn a_bad_snapshot_root_is_refused() {
        let with = |k: &str, x: Value| {
            let mut v = meta().to_value();
            if let Value::Obj(o) = &mut v {
                o.retain(|(n, _)| n != k);
                o.push((k.to_string(), x));
            }
            RootMeta::of_layout(&Obj::new().set(KEY, v).build())
        };
        assert!(
            with("schema", Value::UInt(2))
                .unwrap_err()
                .contains("schema is 2")
        );
        assert!(
            with("mode", Value::UInt(0o10_751))
                .unwrap_err()
                .contains("more than permission bits")
        );
        assert!(with("uid", Value::Int(-1)).is_err());
        assert!(with("atime_ns", Value::Str("x".into())).is_err());
        assert!(with("xattrs", Value::Null).is_err());
        let bad_hex = Value::Arr(vec![
            Obj::new().set("name", "user.x").set("hex", "zz").build(),
        ]);
        assert!(with("xattrs", bad_hex).unwrap_err().contains("isn't hex"));
        let twice = Value::Arr(vec![
            Obj::new().set("name", "user.x").set("hex", "").build(),
            Obj::new().set("name", "user.x").set("hex", "00").build(),
        ]);
        assert!(with("xattrs", twice).unwrap_err().contains("twice"));
        let noname = Value::Arr(vec![Obj::new().set("name", "nodot").set("hex", "").build()]);
        assert!(with("xattrs", noname).is_err());
        assert!(RootMeta::of_layout(&Obj::new().set(KEY, "x").build()).is_err());
        for bad in [
            vec!["--mode", "751"],
            vec![
                "--mode",
                "17777",
                "--owner",
                "0:0",
                "--atime",
                "0.000000000",
                "--mtime",
                "0.000000000",
            ],
            vec![
                "--mode",
                "751",
                "--owner",
                "0",
                "--atime",
                "0.000000000",
                "--mtime",
                "0.000000000",
            ],
            vec![
                "--mode",
                "751",
                "--owner",
                "0:0",
                "--atime",
                "0.000000000",
                "--mtime",
                "0.000000000",
                "--flags",
                "16",
            ],
            vec![
                "--mode",
                "751",
                "--owner",
                "0:0",
                "--atime",
                "0.000000000",
                "--mtime",
                "0.000000000",
                "--xattr",
                "user.x",
            ],
            vec![
                "--mode",
                "751",
                "--owner",
                "0:0",
                "--atime",
                "0.000000000",
                "--mtime",
                "0.000000000",
                "--nope",
                "1",
            ],
        ] {
            let a: Vec<String> = bad.iter().map(|s| (*s).to_string()).collect();
            assert!(RootMeta::from_args(&a).is_err(), "{bad:?}");
        }
    }

    /// A directory in memory: what each call did, in order.
    #[derive(Default)]
    struct Fake {
        stat: Option<Stat>,
        xattrs: BTreeMap<String, Vec<u8>>,
        flags: Option<u32>,
        projid: Option<u32>,
        times: Option<(Ts, Ts)>,
        calls: Vec<String>,
        refuse: Vec<&'static str>,
        /// Flags the file system refuses as unsupported (EOPNOTSUPP).
        no_flags: u32,
        /// Project IDs refused as unsupported (ENOTTY).
        no_projid: bool,
        /// FS_IOC_FSSETXATTR refused as unsupported (ENOTTY).
        no_fsx: bool,
        /// btrfs: FS_IOC_SETFLAGS rewrites `btrfs.compression` (its
        /// compression flag gives the mount's default, zlib here; none
        /// removes it), and setting the property sets the flag.
        btrfs: bool,
        /// ext4 or XFS: every `btrfs.` xattr refused (EOPNOTSUPP).
        no_btrfs_xattrs: bool,
        /// xattrs whose names start so refused as unsupported (EOPNOTSUPP).
        no_xattrs: Vec<&'static str>,
    }

    impl Fake {
        fn call(&mut self, c: &str) -> io::Result<()> {
            self.calls.push(c.to_string());
            if self.refuse.iter().any(|r| c.starts_with(r)) {
                return Err(io::Error::from_raw_os_error(1));
            }
            // An immutable directory refuses every change but its flags.
            if self.flags.is_some_and(|f| f & RESTRICTING != 0)
                && !c.starts_with("set_flags")
                && !c.starts_with("set_fsx")
            {
                return Err(io::Error::from_raw_os_error(1));
            }
            Ok(())
        }
    }

    impl Sys for Fake {
        fn lstat(&mut self, _p: &Path) -> io::Result<Stat> {
            self.stat.ok_or_else(|| io::Error::from_raw_os_error(2))
        }
        fn xattr_names(&mut self, _p: &Path) -> io::Result<Vec<String>> {
            Ok(self.xattrs.keys().cloned().collect())
        }
        fn set_xattr(&mut self, _p: &Path, n: &str, v: &[u8]) -> io::Result<()> {
            self.call(&format!("set_xattr {n}"))?;
            if (self.no_btrfs_xattrs && n.starts_with("btrfs."))
                || self.no_xattrs.iter().any(|x| n.starts_with(x))
            {
                return Err(io::Error::from_raw_os_error(95));
            }
            self.xattrs.insert(n.into(), v.to_vec());
            if self.btrfs && n == BTRFS_COMPRESSION {
                self.flags = self.flags.map(|f| f | 0x4);
            }
            Ok(())
        }
        fn remove_xattr(&mut self, _p: &Path, n: &str) -> io::Result<()> {
            self.call(&format!("remove_xattr {n}"))?;
            self.xattrs.remove(n);
            Ok(())
        }
        fn chown(&mut self, _p: &Path, u: u32, g: u32) -> io::Result<()> {
            self.call(&format!("chown {u}:{g}"))?;
            let s = self.stat.as_mut().unwrap();
            (s.uid, s.gid) = (u, g);
            Ok(())
        }
        fn chmod(&mut self, _p: &Path, m: u32) -> io::Result<()> {
            self.call(&format!("chmod {m:o}"))?;
            let s = self.stat.as_mut().unwrap();
            s.mode = (s.mode & !0o7777) | m;
            Ok(())
        }
        fn set_times(&mut self, _p: &Path, a: Ts, m: Ts) -> io::Result<()> {
            self.call("set_times")?;
            self.times = Some((a, m));
            Ok(())
        }
        fn flags(&mut self, _p: &Path) -> io::Result<Option<u32>> {
            Ok(self.flags)
        }
        fn set_flags(&mut self, _p: &Path, f: u32) -> io::Result<()> {
            self.call(&format!("set_flags {f:x}"))?;
            if (f ^ self.flags.unwrap_or(0)) & self.no_flags != 0 {
                return Err(io::Error::from_raw_os_error(95));
            }
            self.flags = Some(f);
            if self.btrfs {
                if f & 0x4 != 0 {
                    self.xattrs.insert(BTRFS_COMPRESSION.into(), b"zlib".to_vec());
                } else {
                    self.xattrs.remove(BTRFS_COMPRESSION);
                }
            }
            Ok(())
        }
        fn set_restricting(&mut self, _p: &Path, f: u32) -> io::Result<()> {
            self.call(&format!("set_fsx {f:x}"))?;
            if self.no_fsx {
                return Err(io::Error::from_raw_os_error(25));
            }
            self.flags = Some((self.flags.unwrap_or(0) & !RESTRICTING) | (f & RESTRICTING));
            Ok(())
        }
        fn projid(&mut self, _p: &Path) -> io::Result<Option<u32>> {
            Ok(self.projid)
        }
        fn set_projid(&mut self, _p: &Path, i: u32) -> io::Result<()> {
            self.call(&format!("set_projid {i}"))?;
            if self.no_projid {
                return Err(io::Error::from_raw_os_error(25));
            }
            self.projid = Some(i);
            Ok(())
        }
    }

    fn restored() -> Fake {
        // As mkfs and the restore left it: 0775, root's, the restore's time,
        // a label the stick's kernel gave it and an ext4 inline-data xattr.
        let mut f = Fake {
            stat: Some(Stat {
                mode: 0o040_775,
                uid: 0,
                gid: 0,
            }),
            flags: Some(0x0008_0000),
            projid: Some(0),
            ..Fake::default()
        };
        f.xattrs
            .insert("security.selinux".into(), b"unlabeled\0".to_vec());
        f.xattrs.insert("user.stale".into(), b"x".to_vec());
        f.xattrs.insert("system.data".into(), Vec::new());
        f
    }

    #[test]
    fn the_root_gets_the_sources_metadata_in_order() {
        let m = meta();
        let mut f = restored();
        f.stat.as_mut().unwrap().uid = 1000;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty() && r.warnings.is_empty(), "{r:?}");
        assert_eq!(
            f.calls,
            [
                "chown 0:0",
                "set_xattr security.selinux",
                "set_xattr system.posix_acl_default",
                "set_xattr user.a=b",
                "remove_xattr user.stale",
                "chmod 751",
                "set_times",
                "set_flags 80080",
                "set_fsx 10",
            ]
        );
        assert_eq!(f.stat.unwrap().mode, 0o040_751);
        assert_eq!(f.times, Some((m.atime, m.mtime)));
        // The file system's own xattr and flag stay.
        assert!(f.xattrs.contains_key("system.data"));
        assert_eq!(f.flags, Some(0x0008_0090));
        assert_eq!(
            f.xattrs["security.selinux"],
            b"system_u:object_r:root_t:s0\0"
        );
        assert!(
            r.done.iter().any(|d| d == "owner 0:0 (was 1000:0)"),
            "{r:?}"
        );
        assert!(r.done.iter().any(|d| d == "mode 0751 (was 0775)"), "{r:?}");
        // Run again (Go on, Try again): the same end, nothing to remove;
        // the immutable flag it set taken off first and put back last.
        f.calls.clear();
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert!(
            !f.calls
                .iter()
                .any(|c| c.starts_with("chown") || c.starts_with("remove")),
            "{:?}",
            f.calls
        );
        assert_eq!(f.calls.first().map(String::as_str), Some("set_flags 80080"));
        assert_eq!(f.calls.last().map(String::as_str), Some("set_fsx 10"));
        assert_eq!(f.flags, Some(0x0008_0090));
    }

    /// An immutable source root: set last, after the times.  An immutable
    /// target root: taken off first, the source's put on at the end.
    #[test]
    fn immutable_roots() {
        let mut f = restored();
        f.flags = Some(0x10);
        let mut m = meta();
        m.flags = Some(0x40);
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.calls.first().map(String::as_str), Some("set_flags 0"));
        assert_eq!(f.calls.last().map(String::as_str), Some("set_flags 40"));
        assert_eq!(f.flags, Some(0x40));
    }

    #[test]
    fn what_fails_is_said_and_the_rest_done() {
        let mut f = restored();
        f.refuse = vec!["set_xattr security.selinux", "chmod"];
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert_eq!(r.failed.len(), 2, "{r:?}");
        assert!(r.failed[0].starts_with("xattr security.selinux: "), "{r:?}");
        assert!(r.failed[1].starts_with("mode 0751: "), "{r:?}");
        assert!(f.calls.contains(&"set_times".to_string()));
        // Not a directory, or not there: nothing is done.
        let mut f = restored();
        f.stat = Some(Stat {
            mode: 0o120_777,
            uid: 0,
            gid: 0,
        });
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert_eq!(r.failed, ["/t: not a directory"]);
        assert!(f.calls.is_empty());
        f.stat = None;
        assert_eq!(apply(Path::new("/t"), &meta(), &mut f).failed.len(), 1);
    }

    #[test]
    fn flags_and_project_ids_a_file_system_hasnt() {
        // No inode flags here: fine where the source had none to keep.
        let mut f = restored();
        f.flags = None;
        let mut m = meta();
        m.flags = Some(0);
        assert!(apply(Path::new("/t"), &m, &mut f).failed.is_empty());
        m.flags = Some(0x10);
        let mut f = restored();
        f.flags = None;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "a warning, as rustic-bko's: {r:?}");
        assert_eq!(
            r.warnings,
            ["inode flags 0x00000010: the target's file system keeps none"]
        );
        // Casefolding differs: a warning, never a set.
        let mut f = restored();
        m.flags = Some(CASEFOLD);
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty() && r.warnings.len() == 1, "{r:?}");
        assert!(
            !f.calls.iter().any(|c| c.starts_with("set_flags")),
            "{:?}",
            f.calls
        );
        // A project ID: set where it differs; refused where there are none.
        let mut f = restored();
        m.flags = None;
        m.projid = Some(7);
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.projid, Some(7));
        let mut f = restored();
        f.projid = None;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "a warning, as rustic-bko's: {r:?}");
        assert_eq!(
            r.warnings,
            ["project ID 7: the target's file system has no project IDs"]
        );
        // One it refuses as unsupported: a warning; another refusal fails.
        let mut f = restored();
        f.no_projid = true;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty() && r.warnings.len() == 1, "{r:?}");
        let mut f = restored();
        f.refuse = vec!["set_projid"];
        assert_eq!(apply(Path::new("/t"), &m, &mut f).failed.len(), 1);
        m.projid = Some(0);
        let mut f = restored();
        f.projid = None;
        assert!(apply(Path::new("/t"), &m, &mut f).failed.is_empty());
    }

    #[test]
    fn flags_the_target_refuses_as_unsupported_warn_and_the_rest_are_set() {
        // A btrfs root's No_COW (C, 0x800000) and noatime (A, 0x80) onto
        // ext4, which hasn't C: A set alone, C warned about.
        let mut m = meta();
        m.flags = Some(0x0080_0080);
        let mut f = restored();
        f.flags = Some(0);
        f.no_flags = 0x0080_0000;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.flags, Some(0x80));
        assert_eq!(
            r.warnings,
            ["inode flags 0x00800000: the target's file system doesn't take them, so they stay as the restore left them"]
        );
        // Immutable last: set once the others are, through
        // FS_IOC_FSSETXATTR.
        m.flags = Some(0x0080_0090);
        let mut f = restored();
        f.flags = Some(0);
        f.no_flags = 0x0080_0000;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert_eq!(f.flags, Some(0x90), "{r:?}");
        assert_eq!(
            f.calls[f.calls.len() - 4..],
            ["set_flags 800080", "set_flags 80", "set_flags 800080", "set_fsx 10"],
            "{:?}",
            f.calls
        );
        // Any other refusal still fails.
        let mut f = restored();
        f.flags = Some(0);
        f.refuse = vec!["set_flags"];
        assert_eq!(apply(Path::new("/t"), &m, &mut f).failed.len(), 1);
    }

    /// A btrfs root compressed with zstd and immutable (stick-backup.md,
    /// "Review answers"): the property put back with the other xattrs,
    /// the flags but immutable after the times (FS_IOC_SETFLAGS, which on
    /// btrfs makes the property the mount's default), the property again,
    /// then immutable alone through FS_IOC_FSSETXATTR, which leaves it.
    #[test]
    fn btrfs_compression_is_set_again_between_the_flags_and_immutable() {
        let mut m = meta();
        m.xattrs.push((BTRFS_COMPRESSION.into(), b"zstd".to_vec()));
        m.flags = Some(0x4 | 0x10 | 0x80);
        let mut f = restored();
        f.btrfs = true;
        f.flags = Some(0);
        f.xattrs.remove("system.data");
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty() && r.warnings.is_empty(), "{r:?}");
        assert_eq!(
            f.calls,
            [
                "set_xattr security.selinux",
                "set_xattr system.posix_acl_default",
                "set_xattr user.a=b",
                "set_xattr btrfs.compression",
                "remove_xattr user.stale",
                "chmod 751",
                "set_times",
                "set_flags 84",
                "set_xattr btrfs.compression",
                "set_fsx 10",
            ]
        );
        assert_eq!(f.xattrs[BTRFS_COMPRESSION], b"zstd");
        assert_eq!(f.flags, Some(0x94));
        assert!(
            r.done
                .iter()
                .any(|d| d == "xattr btrfs.compression (4 bytes) again, after the inode flags"),
            "{r:?}"
        );
        assert!(
            r.done.iter().any(|d| d
                == "inode flags 0x00000010 (immutable, append-only; were 0x00000000), through FS_IOC_FSSETXATTR"),
            "{r:?}"
        );
        // Run again: immutable off first (FS_IOC_SETFLAGS, as every
        // restricting flag a target has), the property back in step 3;
        // nothing else to set but immutable, and the property stays.
        f.calls.clear();
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.calls.first().map(String::as_str), Some("set_flags 84"));
        assert_eq!(f.calls.last().map(String::as_str), Some("set_fsx 10"));
        assert_eq!(f.xattrs[BTRFS_COMPRESSION], b"zstd");
        assert_eq!(f.flags, Some(0x94));
        // Without the third step the property would be the default's.
        // Where step 3 couldn't set it (a target that isn't btrfs), it
        // isn't tried again.
        let mut f = restored();
        f.flags = Some(0);
        f.refuse = vec!["set_xattr btrfs.compression"];
        let r = apply(Path::new("/t"), &m, &mut f);
        assert_eq!(r.failed.len(), 1, "{r:?}");
        assert_eq!(
            f.calls
                .iter()
                .filter(|c| *c == "set_xattr btrfs.compression")
                .count(),
            1,
            "{:?}",
            f.calls
        );
        // No flag to change before immutable: no FS_IOC_SETFLAGS, so the
        // property isn't set again.
        let mut f = restored();
        f.btrfs = true;
        f.flags = Some(0x84);
        f.xattrs.insert(BTRFS_COMPRESSION.into(), b"zstd".to_vec());
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(
            f.calls[f.calls.len() - 2..],
            ["set_times", "set_fsx 10"],
            "{:?}",
            f.calls
        );
        assert_eq!(f.xattrs[BTRFS_COMPRESSION], b"zstd");
    }

    /// FS_IOC_FSSETXATTR refused as unsupported: immutable through
    /// FS_IOC_SETFLAGS, as before; that refused too, a warning.
    #[test]
    fn immutable_without_fssetxattr() {
        let mut f = restored();
        f.flags = Some(0);
        f.no_fsx = true;
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert!(r.failed.is_empty() && r.warnings.is_empty(), "{r:?}");
        assert_eq!(
            f.calls[f.calls.len() - 3..],
            ["set_flags 80", "set_fsx 10", "set_flags 90"],
            "{:?}",
            f.calls
        );
        assert_eq!(f.flags, Some(0x90));
        let mut f = restored();
        f.flags = Some(0);
        f.no_fsx = true;
        f.no_flags = 0x10;
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(
            r.warnings,
            ["inode flags 0x00000010: the target's file system doesn't take them, so they stay as the restore left them"]
        );
        assert_eq!(f.flags, Some(0x80));
    }

    /// The fsxattr bits step 7c sets: FS_XFLAG_IMMUTABLE (0x8) and
    /// FS_XFLAG_APPEND (0x10) from FS_IMMUTABLE_FL (0x10) and
    /// FS_APPEND_FL (0x20), every other xflag as the kernel gave it.
    #[test]
    fn fsx_restricting_sets_only_immutable_and_append() {
        assert_eq!(fsx_restricting(0, 0x10), 0x8);
        assert_eq!(fsx_restricting(0, 0x20), 0x10);
        assert_eq!(fsx_restricting(0x0000_0200, 0x10 | 0x20 | 0x80), 0x0000_0218);
        assert_eq!(fsx_restricting(0x0000_0218, 0), 0x0000_0200);
        assert_eq!(fsx_restricting(0x8000_0018, 0x20), 0x8000_0010);
    }

    /// `ID:/` names the whole snapshot as a bare ID does; a path doesn't.
    #[test]
    fn whole_snapshots() {
        for s in ["1a2b3c4d", "latest", "1a2b3c4d:/", "latest:/"] {
            assert!(whole_snapshot(s), "{s}");
        }
        for s in ["1a2b3c4d:/mnt/bko-src", "1a2b3c4d:", "1a2b3c4d://", "1a2b3c4d:/etc"] {
            assert!(!whole_snapshot(s), "{s}");
        }
    }

    /// The namespaces it makes exact, and those it leaves alone.
    #[test]
    fn managed_namespaces() {
        for n in [
            "user.x",
            "trusted.overlay.opaque",
            "security.selinux",
            "security.capability",
            "system.posix_acl_access",
            "system.posix_acl_default",
        ] {
            assert!(managed(n), "{n}");
        }
        for n in [
            "system.data",
            "system.nfs4_acl",
            "btrfs.compression",
            "bcachefs.x",
        ] {
            assert!(!managed(n), "{n}");
        }
    }

    /// load's plan for `sample::bios_mbr` with ROOT as its `snapshot_root`
    /// (none: None) and EXTRA arguments.
    fn plan(root: Option<Value>, extra: &[&str]) -> super::super::commands::Built {
        use crate::load::{Parsed, commands, layout::Layout, layout::sample, target::Mapping};
        let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
        if let (Some(r), Value::Obj(o)) = (root, &mut v) {
            o.push((KEY.into(), r));
        }
        let l = Layout::from_json(v).unwrap();
        let mut a = vec!["l.json".to_string(), "--map".into(), "vda=vdb".into()];
        a.extend(extra.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        )
    }

    fn restore_stage(b: &super::super::commands::Built) -> Vec<super::super::commands::Cmd> {
        b.stages
            .iter()
            .find(|(s, _)| *s == crate::load::Stage::Restore)
            .map(|(_, c)| c.clone())
            .unwrap()
    }

    /// The restore stage puts the root's metadata back right after the
    /// archiver, before the atimes are listed; not without `snapshot_root`,
    /// nor for a snapshot of a path (the old layout's `ID:/mnt/bko-src`).
    #[test]
    fn loads_restore_stage_puts_the_root_back() {
        let m = meta();
        let b = plan(
            Some(m.to_value()),
            &["--repo", "/srv/r", "--snapshot", "1a2b3c4d"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let cmds = restore_stage(&b);
        let at = |f: &dyn Fn(&super::super::commands::Cmd) -> bool| cmds.iter().position(|c| f(c));
        let arch = at(&|c| c.archiver).unwrap();
        let root = at(&|c| c.argv.get(1).map(String::as_str) == Some("root-meta")).unwrap();
        let atimes = at(&|c| c.argv.last().is_some_and(|a| a.contains("atimes.before"))).unwrap();
        assert!(arch < root && root < atimes, "{cmds:?}");
        let mut want = vec!["root-meta".to_string(), crate::load::DEFAULT_TARGET.into()];
        want.extend(m.args());
        assert_eq!(cmds[root].argv[1..], want[..]);
        assert!(cmds[root].warns);
        // The archiver's own --target-metadata stays (the old layout's root
        // node, a rerun's root).
        assert!(cmds[arch].argv.contains(&"--target-metadata".to_string()));
        // None in the layout: no step.
        let none = restore_stage(&plan(None, &["--repo", "/srv/r", "--snapshot", "1a2b3c4d"]));
        assert!(
            !none
                .iter()
                .any(|c| c.argv.get(1).map(String::as_str) == Some("root-meta"))
        );
        assert_eq!(none.len(), cmds.len() - 1);
        // `ID:/` is the whole snapshot: the same step.
        let slash = restore_stage(&plan(
            Some(m.to_value()),
            &["--repo", "/srv/r", "--snapshot", "1a2b3c4d:/"],
        ));
        let sr = slash
            .iter()
            .find(|c| c.argv.get(1).map(String::as_str) == Some("root-meta"))
            .expect("root-meta for ID:/");
        assert_eq!(sr.argv[1..], want[..]);
        assert!(!slash.iter().any(|c| c.is_note() && c.why.as_deref().is_some_and(|w| w.contains("is of a path"))));
        // A snapshot of a path keeps its root's node: a note, no step.
        let old = plan(
            Some(m.to_value()),
            &["--repo", "/srv/r", "--snapshot", "1a2b3c4d:/mnt/bko-src"],
        );
        assert!(old.problems.is_empty(), "{:?}", old.problems);
        let oc = restore_stage(&old);
        assert!(
            !oc.iter()
                .any(|c| c.argv.get(1).map(String::as_str) == Some("root-meta"))
        );
        assert!(
            oc.iter().any(|c| c.is_note()
                && c.why
                    .as_deref()
                    .is_some_and(|w| w.contains("snapshot 1a2b3c4d:/mnt/bko-src is of a path"))),
            "{oc:?}"
        );
        // No --repo: the command to run by hand, after the restore.
        let hand = restore_stage(&plan(Some(m.to_value()), &[]));
        assert!(
            hand.iter().any(|c| c.why.as_deref().is_some_and(|w| w
                .contains("then give the restored root its own metadata")
                && w.contains("bko-holt root-meta /mnt/bko-target --mode 0751"))),
            "{hand:?}"
        );
        // One this bko-holt can't read: the plan is refused.
        let mut v = m.to_value();
        if let Value::Obj(o) = &mut v {
            o.retain(|(k, _)| k != "schema");
            o.push(("schema".into(), Value::UInt(2)));
        }
        let bad = plan(Some(v), &["--repo", "/srv/r"]);
        assert!(
            bad.problems
                .iter()
                .any(|p| p.contains("snapshot_root") && p.contains("schema is 2")),
            "{:?}",
            bad.problems
        );
    }

    /// `--reformat /=ext4` (or xfs) of a btrfs / whose root directory has
    /// the compression property (`btrfs property set / compression zstd`,
    /// chattr +c): the new file system refuses every `btrfs.` xattr, which
    /// only warns (docs/design/reformat.md: `btrfs.*` xattrs don't come
    /// along).  The root-meta step load plans, run on such a root.
    #[test]
    fn a_reformatted_roots_btrfs_compression_does_not_fail_the_restore() {
        use crate::load::{
            Parsed, commands, layout::Layout, layout::sample, reformat, target::Mapping,
        };
        let mut m = meta();
        m.flags = Some(0x4);
        m.xattrs.push((BTRFS_COMPRESSION.into(), b"zstd".to_vec()));
        let mut broken = Vec::new();
        for to in ["ext4", "xfs"] {
            let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
            if let Value::Obj(o) = &mut v {
                o.push((KEY.into(), m.to_value()));
            }
            let a: Vec<String> = [
                "l.json",
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--snapshot",
                "1a2b3c4d",
                "--reformat",
                &format!("/={to}"),
            ]
            .iter()
            .map(ToString::to_string)
            .collect();
            let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
                unreachable!()
            };
            // As load::run does before building (load/mod.rs).
            let v = reformat::apply(v.clone(), &reformat::work_out(&v, &o.reformats));
            let b = commands::build(
                &Layout::from_json(v).unwrap(),
                &o,
                &Mapping {
                    pairs: vec![("vda".into(), "vdb".into())],
                    ..Mapping::default()
                },
            );
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let step = restore_stage(&b)
                .into_iter()
                .find(|c| c.argv.get(1).map(String::as_str) == Some("root-meta"))
                .expect("a root-meta step");
            // bko-holt root-meta TARGET ARGS...
            let given = RootMeta::from_args(&step.argv[3..]).unwrap();
            let mut f = restored();
            f.no_btrfs_xattrs = true;
            let r = apply(Path::new("/t"), &given, &mut f);
            // `main` exits 1 on any of these, which fails the stage.
            if !r.failed.is_empty() {
                broken.push(format!(
                    "--reformat /={to}: root-meta fails: {:?}",
                    r.failed
                ));
            }
            assert_eq!(f.times, Some((m.atime, m.mtime)), "{r:?}");
        }
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }

    /// Only a `btrfs.` xattr refused as unsupported (EOPNOTSUPP) warns: one
    /// refused otherwise, or another namespace's refused as unsupported,
    /// still fails (audit meta-2).
    #[test]
    fn only_btrfs_properties_refused_as_unsupported_warn() {
        let mut m = meta();
        m.xattrs.push((BTRFS_COMPRESSION.into(), b"zstd".to_vec()));
        let mut f = restored();
        f.no_btrfs_xattrs = true;
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(
            r.warnings,
            ["xattr btrfs.compression: the target's file system doesn't take btrfs's properties (Operation not supported (os error 95)), so it isn't set"],
            "{r:?}"
        );
        assert!(!f.xattrs.contains_key(BTRFS_COMPRESSION));
        // EPERM for it: a failure, as before.
        let mut f = restored();
        f.refuse = vec!["set_xattr btrfs.compression"];
        let r = apply(Path::new("/t"), &m, &mut f);
        assert_eq!(r.failed.len(), 1, "{r:?}");
        // EOPNOTSUPP for a user. xattr: a failure too.
        let mut m = meta();
        m.xattrs.push(("user.mark".into(), b"x".to_vec()));
        let mut f = restored();
        f.no_xattrs = vec!["user.mark"];
        let r = apply(Path::new("/t"), &m, &mut f);
        assert_eq!(r.failed.len(), 1, "{r:?}");
        assert!(r.failed[0].starts_with("xattr user.mark: "), "{r:?}");
    }

    /// A fake archiver restores a tree into a real directory, leaving its
    /// root as `--as-path /`'s restore does (the mode and times the restore
    /// gave it); root-meta then gives it the source's, as load's restore
    /// stage runs them.  Linux only (user.* xattrs, utimensat).
    ///
    /// The tree is `Tree::hidden`: another reader of the target meanwhile
    /// (the du -sk that HoltTest2's gate:holt runs over its RAM directory
    /// every 0.2 s) moved its atime between root-meta and the check
    /// (relatime: the 1600000000 set is older than its ctime).
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn after_a_fake_archivers_restore_the_root_is_the_sources() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let t = crate::testutil::Tree::hidden("rootmeta");
        let base = t.root();
        let tgt = base.join("target");
        std::fs::create_dir(&tgt).unwrap();
        std::fs::set_permissions(&tgt, std::fs::Permissions::from_mode(0o775)).unwrap();
        let fake = base.join("fake-rustic");
        std::fs::write(
            &fake,
            "#!/bin/sh\n# restore SNAP TARGET: the tree, its root as the restore leaves it\nt=$3\nmkdir -p \"$t/etc\" && echo x > \"$t/etc/hostname\" && chmod 0775 \"$t\"\n",
        )
        .unwrap();
        // Read by sh, not executed: another test's fork can hold the file
        // open for writing for a moment, and execve then says ETXTBSY.
        let st = std::process::Command::new("/bin/sh")
            .arg(&fake)
            .args(["restore", "1a2b3c4d", tgt.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success());
        // A user.* xattr where the file system takes them (tmpfs since 6.6,
        // ext4, xfs, btrfs), and the stale one root-meta must remove.
        let mut user_xattrs = true;
        if Real.set_xattr(&tgt, "user.stale", b"x").is_err() {
            user_xattrs = false;
        }
        let me = std::fs::metadata(&tgt).unwrap();
        let mut m = RootMeta {
            mode: 0o751,
            uid: me.uid(),
            gid: me.gid(),
            atime: Ts {
                sec: 1_600_000_000,
                nsec: 111,
            },
            mtime: Ts {
                sec: 1_500_000_000,
                nsec: 222_333_444,
            },
            xattrs: Vec::new(),
            flags: None,
            projid: None,
        };
        if user_xattrs {
            m.xattrs
                .push(("user.bko.test".into(), b"\x00\x01kept".to_vec()));
        }
        let args: Vec<String> = std::iter::once(tgt.to_string_lossy().into_owned())
            .chain(m.args())
            .collect();
        assert_eq!(main(&args), 0);
        let after = std::fs::symlink_metadata(&tgt).unwrap();
        assert_eq!(after.mode() & 0o7777, 0o751);
        assert_eq!(
            (after.mtime(), after.mtime_nsec()),
            (1_500_000_000, 222_333_444)
        );
        assert_eq!((after.atime(), after.atime_nsec()), (1_600_000_000, 111));
        if user_xattrs {
            let names = Real.xattr_names(&tgt).unwrap();
            assert!(
                names.contains(&"user.bko.test".to_string())
                    && !names.contains(&"user.stale".to_string()),
                "{names:?}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(tgt.join("etc/hostname")).unwrap(),
            "x\n"
        );
        // Bad arguments: 2.
        assert_eq!(main(&[tgt.to_string_lossy().into_owned()]), 2);
        assert_eq!(main(&[]), 2);
    }

    #[test]
    fn mutation_a_group_alone_is_put_back() {
        let mut f = restored();
        f.stat.as_mut().unwrap().gid = 1000;
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.stat.unwrap().gid, 0);
    }

    /// Append-only alone refuses the later steps as immutable does.
    #[test]
    fn mutation_an_append_only_target_is_unlocked_first() {
        let mut f = restored();
        f.flags = Some(0x0008_0020);
        let m = meta();
        let r = apply(Path::new("/t"), &m, &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.stat.unwrap().mode, 0o040_751);
        assert_eq!(f.times, Some((m.atime, m.mtime)));
        assert_eq!(f.flags, Some(0x0008_0090));
    }

    /// A flag the source's root hadn't (nodump, here) goes.
    #[test]
    fn mutation_a_flag_the_source_hadnt_is_cleared() {
        let mut f = restored();
        f.flags = Some(0x0008_0040);
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.flags, Some(0x0008_0090));
    }

    /// The source's project ID 0 takes a target's other one off.
    #[test]
    fn mutation_a_project_id_goes_back_to_0() {
        let mut f = restored();
        f.projid = Some(42);
        let r = apply(Path::new("/t"), &meta(), &mut f);
        assert!(r.failed.is_empty(), "{r:?}");
        assert_eq!(f.projid, Some(0));
    }

    /// Casefolding is kept from the layout, so that a root which differs is
    /// warned about rather than silently left.
    #[test]
    fn mutation_casefolding_is_kept_and_warned_about() {
        let mut m = meta();
        m.flags = Some(CASEFOLD | 0x80);
        let lay = Obj::new().set(KEY, m.to_value()).build();
        let back = RootMeta::of_layout(&lay).unwrap().unwrap();
        assert_eq!(back.flags, Some(CASEFOLD | 0x80));
        let r = apply(Path::new("/t"), &back, &mut restored());
        assert!(
            r.warnings
                .iter()
                .any(|w| w.starts_with("casefolding is on on the source's root and off here")),
            "{r:?}"
        );
    }
}
