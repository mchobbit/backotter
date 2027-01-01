//! LUKS2 headers kept byte for byte (docs/design/ubuntu-core.md, Decision
//! 2, option A).  load otherwise makes every LUKS container anew with
//! luksFormat, which makes a new volume key: keys sealed to a TPM (Ubuntu
//! Core's FDE) and a recovery key would then open nothing.  So dump saves
//! the header with `cryptsetup luksHeaderBackup` (no key needed) into a
//! file beside the layout, its SHA-256 in `storage.luks_headers`, and load
//! writes it back with luksHeaderRestore and opens it with a key it already
//! has: the volume key, every keyslot and token come back.
//!
//! On by default for an Ubuntu Core's encrypted partitions; elsewhere asked
//! for with `bko-holt dump --keep-luks-header DEV`.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// Where dump writes the header files unless --luks-header-dir says: in
/// RAM, never in a backup's tree.
pub const DEFAULT_DIR: &str = "/run/bko-holt/luks-headers";

/// The largest header backup dump keeps and load reads back.  A LUKS2
/// header is two metadata copies of at most 4 MiB each and a keyslots area
/// of at most 128 MiB (cryptsetup's --luks2-metadata-size and
/// --luks2-keyslots-size), 136 MiB in all; the rest is room.
pub const HEADER_MAX: u64 = 256 << 20;

/// `--keep-luks-header all`: every LUKS2 container's header.
pub const ALL: &str = "all";

/// dump's options for the headers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    /// --keep-luks-header DEV: devices (kernel names, or /dev paths), or
    /// `ALL` (every LUKS2 container in the dump; a stick backup's,
    /// docs/design/stick-stacks.md D4).
    pub keep: Vec<String>,
    /// --luks-header-dir DIR.
    pub dir: Option<String>,
}

/// A header file's name: by the LUKS UUID, else by the device.
pub fn file_name(uuid: Option<&str>, dev: &str) -> String {
    format!("{}.img", file_stem(uuid, dev))
}

/// `file_name` without its `.img`.  A UUID is what the disk says it is: one
/// with anything in it that a file's name shouldn't have isn't used.
fn file_stem(uuid: Option<&str>, dev: &str) -> String {
    let fits = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    match uuid.filter(|u| !u.is_empty() && u.bytes().all(fits)) {
        Some(u) => format!("luks2-header-{u}"),
        None => format!("luks2-header-{}", plain(dev)),
    }
}

/// DEV with a `_` for each character but ASCII letters, digits, `-` and `_`.
fn plain(dev: &str) -> String {
    let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    dev.replace(|c| !fits(c), "_")
}

/// `file_name`, with the device's name after it when one of USED, this
/// dump's other header files, has that name (a cloned disk's container has
/// the same UUID), and a number after that when one has that name too.
fn unused_name(uuid: Option<&str>, dev: &str, used: &[String]) -> String {
    // autorewritten
    let stem = file_stem(uuid, dev);
    let with_dev = format!("{stem}-{}", plain(dev));
    // With these there is one name more than USED has, so one is free.
    let numbered = (2..=used.len()).map(|n| format!("{with_dev}-{n}"));
    [stem, with_dev.clone()]
        .into_iter()
        .chain(numbered)
        .map(|stem| format!("{stem}.img"))
        .find(|file| !used.contains(file))
        .unwrap_or_else(|| file_name(uuid, dev))
}

/// Saves the headers of WANT (device names; and those --keep-luks-header
/// names) as files, and returns `storage.luks_headers`.  SECTIONS are the
/// dump's disks, md and dm devices.
pub fn capture(sys: &Sys, sections: &[&[Value]], want: &[String], opts: &Options) -> Vec<Value> {
    // autorewritten
    let devices = luks_devices(sections);
    let names = names_to_keep(sys, &devices, want, &opts.keep);
    if names.is_empty() {
        return vec![];
    }
    let Some(dir) = dir_to_save_in(sys, opts, &names) else {
        return vec![];
    };
    let mut entries = Vec::new();
    let mut files = Vec::new();
    for name in names {
        let Some(device) = devices.iter().find(|d| d.name == name) else {
            // One of WANT that isn't LUKS in this dump.
            continue;
        };
        match save_header(sys, device, dir, &mut files) {
            Ok(entry) => entries.push(entry),
            Err(why) => sys.warn(format!("{name}: {why}")),
        }
    }
    entries
}

/// The names of SECTIONS' devices (`capture`'s) that hold LUKS2.
pub(crate) fn luks2_names(sections: &[&[Value]]) -> Vec<String> {
    let mut names = Vec::new();
    add_every_luks2(&mut names, &luks_devices(sections));
    names.into_iter().map(str::to_string).collect()
}

/// The minimum size of a LUKS2 header backup, C being the container's
/// content in the dump: both binary headers with their JSON areas, and the
/// keyslots area (cryptsetup's `LUKS2_hdr_and_areas_size`).  None when C
/// doesn't say, or a damaged header's sizes overflow.
pub(crate) fn hdr_and_areas(c: &Value) -> Option<u64> {
    let size = |key: &str| {
        let v = c.get(key)?;
        v.as_u64().or_else(|| v.as_str()?.parse().ok())
    };
    size("header_size")?
        .checked_mul(2)?
        .checked_add(size("keyslots_size")?)
}

/// A device in the dump that holds LUKS, of either version.
struct LuksDevice<'a> {
    name: &'a str,
    node: String,
    /// Its other paths: udev's links, /dev/mapper's, an LV's /dev/VG/LV.
    aliases: Vec<String>,
    content: &'a Value,
}

impl<'a> LuksDevice<'a> {
    /// D, an entry of the dump's disks, partitions, md or dm devices, when
    /// it holds LUKS.
    fn of(d: &'a Value) -> Option<Self> {
        // autorewritten
        let content = d.get("content")?;
        if content.get_str("type") != Some("crypto_LUKS") {
            return None;
        }
        let name = d.get_str("name").unwrap_or("");
        let node = d
            .get_str("path")
            .map_or_else(|| format!("/dev/{name}"), str::to_string);
        let links = d.arr_at(&["links"]).iter().filter_map(Value::as_str);
        let mapper = d.str_at(&["dm", "mapper_path"]);
        let mut aliases: Vec<String> = links.chain(mapper).map(str::to_string).collect();
        if let (Some(vg), Some(lv)) = (d.str_at(&["dm", "vg"]), d.str_at(&["dm", "lv"])) {
            aliases.push(format!("/dev/{vg}/{lv}"));
        }
        Some(Self {
            name,
            node,
            aliases,
            content,
        })
    }

    fn version(&self) -> Option<&'a str> {
        self.content.get_str("version")
    }

    /// Whether ARG is its node, or its name or an alias (with /dev/ or not).
    fn is_called(&self, arg: &str) -> bool {
        let bare = without_dev(arg);
        self.name == bare
            || self.node == arg
            || self.aliases.iter().any(|alias| without_dev(alias) == bare)
    }
}

/// Every device of SECTIONS that holds LUKS, a disk before its partitions.
fn luks_devices<'a>(sections: &[&'a [Value]]) -> Vec<LuksDevice<'a>> {
    sections
        .iter()
        .copied()
        .flatten()
        .flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"])))
        .filter_map(LuksDevice::of)
        .collect()
}

/// The devices whose headers are kept: WANT, then those of DEVICES that
/// KEEP (--keep-luks-header) names.
fn names_to_keep<'a>(
    sys: &Sys,
    devices: &[LuksDevice<'a>],
    want: &'a [String],
    keep: &[String],
) -> Vec<&'a str> {
    // autorewritten
    let mut names: Vec<&str> = want.iter().map(String::as_str).collect();
    if keep.iter().any(|arg| arg == ALL) {
        add_every_luks2(&mut names, devices);
    }
    for arg in keep.iter().filter(|arg| *arg != ALL) {
        match find_device(sys, devices, arg) {
            Some(device) => add_name(&mut names, device.name),
            None => sys.warn(format!(
                "--keep-luks-header {arg}: no LUKS container is on {} in this dump",
                without_dev(arg)
            )),
        }
    }
    names
}

/// `--keep-luks-header all`: each LUKS2 container of DEVICES joins NAMES.
/// (LUKS1 has no kept header in load: it makes a new one with the dumped
/// UUID, which needs no word here.)
fn add_every_luks2<'a>(names: &mut Vec<&'a str>, devices: &[LuksDevice<'a>]) {
    for device in devices.iter().filter(|d| d.version() == Some("2")) {
        add_name(names, device.name);
    }
}

fn add_name<'a>(names: &mut Vec<&'a str>, name: &'a str) {
    if !names.contains(&name) {
        names.push(name);
    }
}

/// The device of DEVICES that ARG of --keep-luks-header names: as it
/// `is_called`, else by any other link to its node.
fn find_device<'d, 'a>(
    sys: &Sys,
    devices: &'d [LuksDevice<'a>],
    arg: &str,
) -> Option<&'d LuksDevice<'a>> {
    // autorewritten
    if let Some(device) = devices.iter().find(|d| d.is_called(arg)) {
        return Some(device);
    }
    let path = if arg.starts_with('/') {
        arg.to_string()
    } else {
        format!("/dev/{arg}")
    };
    let real = |path: &str| std::fs::canonicalize(sys.p(path)).ok();
    let target = real(&path)?;
    devices
        .iter()
        .find(|d| real(&d.node).as_ref() == Some(&target))
}

fn without_dev(path: &str) -> &str {
    path.trim_start_matches("/dev/")
}

/// Where the header files go: --luks-header-dir, else `DEFAULT_DIR`.  None,
/// and said why NAMES' headers aren't saved, on a running system whose /run
/// isn't a tmpfs: the default directory would be saved with the system there,
/// and backed up with it.
fn dir_to_save_in<'a>(sys: &Sys, opts: &'a Options, names: &[&str]) -> Option<&'a str> {
    // autorewritten
    if let Some(dir) = &opts.dir {
        return Some(dir);
    }
    // EasyOS first: it has Puppy's PUPSTATE too.
    let (system, place) = if crate::easyos::is_easyos(sys) {
        ("EasyOS", "session")
    } else if sys.is_file(crate::puppy::PUPSTATE) {
        ("Puppy Linux", "save layer")
    } else {
        return Some(DEFAULT_DIR);
    };
    sys.warn(format!(
        "--keep-luks-header: the LUKS2 headers of {} aren't saved: this is a running {system}, whose /run is a directory of its {place}, not a tmpfs, so {DEFAULT_DIR} would keep them in the system and its backups; give --luks-header-dir DIR (yours, off the {place}); load can't keep them otherwise",
        names.join(", ")
    ));
    None
}

/// What a dump without a container's header means, for the warnings.
const HEADER_LOST: &str = "a restore can't bring back its volume key, keyslots and tokens \
    (load makes a new container, or refuses where the system opens it by them: \
    Ubuntu Core, GNOME OS)";

/// Saves DEVICE's header as a file in DIR, under a name that none of FILES
/// has, and returns its entry of `storage.luks_headers`; else why it isn't
/// kept.
fn save_header(
    sys: &Sys,
    device: &LuksDevice<'_>,
    dir: &str,
    files: &mut Vec<String>,
) -> Result<Value, String> {
    // autorewritten
    if device.version() != Some("2") {
        return Err(format!(
            "its LUKS header is LUKS{}, not LUKS2: not kept (load keeps LUKS2 headers only)",
            device.version().unwrap_or("?")
        ));
    }
    if !sys.privileged {
        return Err(format!(
            "not running as root, so its LUKS2 header wasn't saved: {HEADER_LOST}"
        ));
    }
    if !sys.runs_commands() {
        // dump's --sysroot: cryptsetup isn't run, so nothing is made or
        // removed in the tree it describes; said as a failure of it is.
        return Err(backup_failed(&device.node));
    }
    let uuid = device.content.get_str("uuid");
    let file = unused_name(uuid, device.name, files);
    // Taken, even if this header then can't be saved.
    files.push(file.clone());
    make_header_dir(sys, dir)
        .map_err(|e| format!("can't make {dir} for its LUKS2 header ({e}): load can't keep it"))?;
    let path = format!("{}/{file}", dir.trim_end_matches('/'));
    let (bytes, sha256) = back_up_header(sys, device, &path)?;
    Ok(Obj::new()
        .set("device", device.name)
        .set("luks_uuid", uuid)
        .set("label", device.content.get("label").cloned())
        .set("file", file)
        .set("written_to", path)
        .set("bytes", bytes)
        .set("sha256", sha256)
        .build())
}

/// Has cryptsetup write DEVICE's header to the file PATH, and returns the
/// file's size and SHA-256; else why the header isn't kept.  A file found
/// not to be a whole header is removed.
fn back_up_header(sys: &Sys, device: &LuksDevice<'_>, path: &str) -> Result<(u64, String), String> {
    // autorewritten
    let ran = run_header_backup(sys, &device.node, path);
    // Looked up only now: where /etc is read through an overlay, the removal
    // of an old file may have changed where PATH leads (`Sys::p`).
    let file = sys.p(path);
    let discard = || {
        let _ = std::fs::remove_file(&file);
    };
    let ran = ran.map_err(|why| {
        discard();
        format!("its LUKS2 header isn't kept, so {HEADER_LOST}: {why}")
    })?;
    let refuse = |wrote: &str| {
        discard();
        format!("`cryptsetup luksHeaderBackup` wrote {wrote}: not kept, so {HEADER_LOST}")
    };
    let size = std::fs::metadata(&file).ok().map(|m| m.len());
    if size.is_some_and(|n| n > HEADER_MAX) {
        return Err(refuse(&format!(
            "more than {HEADER_MAX} bytes, more than a LUKS2 header can be"
        )));
    }
    // Hashed a MiB at a time, never held whole (ext-audit 015).
    let facts = size.and_then(|n| {
        let sha256 = crate::bytes::sha256_file(&file).ok()?;
        Some((n, sha256, luks_magic(&file)))
    });
    let (Some(_), Some((size, sha256, magic))) = (ran, facts) else {
        // What a failed cryptsetup wrote, if anything, stays there.
        return Err(backup_failed(&device.node));
    };
    if !magic || hdr_and_areas(device.content).is_some_and(|need| size < need) {
        return Err(refuse(&format!(
            "{size} bytes that aren't a whole LUKS2 header"
        )));
    }
    Ok((size, sha256))
}

/// `cryptsetup luksHeaderBackup` of the container at NODE into the file
/// PATH: its output, None when it failed.  Err: why there is no backup, when
/// the private copy was no use and cryptsetup couldn't be run on NODE itself
/// (or, after a read error there, failed on it too).
///
/// It runs on a private copy of the header (`crate::lukscopy`), and on NODE
/// itself only when neither of the header's two copies there is damaged: it
/// would repair that one.  The file has the repaired header, not the
/// source's bytes: luksHeaderRestore refuses one whose first copy lost its
/// magic, and a key test of the file (the stick's) would repair it there, so
/// its SHA-256 would no longer be the dump's.
fn run_header_backup(sys: &Sys, node: &str, path: &str) -> Result<Option<String>, String> {
    // autorewritten
    let back_up = |from: &str| {
        // cryptsetup won't write over a file.
        let _ = std::fs::remove_file(sys.p(path));
        sys.run(
            "cryptsetup",
            &["luksHeaderBackup", from, "--header-backup-file", path],
        )
    };
    crate::lukscopy::Header::new(sys, node).run(back_up, Option::is_none)
}

fn backup_failed(node: &str) -> String {
    format!(
        "`cryptsetup luksHeaderBackup {node}` failed: its LUKS2 header isn't kept, so {HEADER_LOST}"
    )
}

/// DIR (--luks-header-dir, absolute) made, or there already, as the header
/// files' directory: its last part a directory's name, the directories on
/// the way to it safe (`safe_ancestors`) before anything is made under them
/// and again once it is, and DIR itself `own_private_dir`'s.
fn make_header_dir(sys: &Sys, dir: &str) -> std::io::Result<()> {
    // autorewritten
    use std::os::unix::fs::DirBuilderExt;
    // Without its trailing '/': "DIR/" would have the lstat follow a link
    // at DIR.
    let dir = dir.trim_end_matches('/');
    if matches!(dir.rsplit('/').next(), None | Some("" | "." | "..")) {
        return Err(std::io::Error::other(
            "its last part isn't a directory's name (/, . or ..)",
        ));
    }
    let p = sys.p(dir);
    let stop = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    safe_ancestors(&p, &stop)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p)?;
    own_private_dir(&p)?;
    safe_ancestors(&p, &stop)
}

/// Makes the directory P 0700, so that no header lands where another user
/// can read it (ext-audit 004).  It must be a real directory (not a link)
/// of bko-holt's effective user.
fn own_private_dir(p: &std::path::Path) -> std::io::Result<()> {
    // autorewritten
    use std::io::Error;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let seen = std::fs::symlink_metadata(p)?;
    if !seen.is_dir() {
        return Err(Error::other("not a directory (a symbolic link is refused)"));
    }
    let (uid, me) = (seen.uid(), crate::sys::euid());
    if uid != me {
        return Err(Error::other(format!(
            "owned by uid {uid}, not bko-holt's {me}"
        )));
    }
    // Its mode is set through a descriptor that must be the lstat's
    // directory: nothing is chmodded through a link.
    let dir = std::fs::File::open(p)?;
    let opened = dir.metadata()?;
    if (opened.dev(), opened.ino()) != (seen.dev(), seen.ino()) {
        return Err(Error::other("it changed while being checked"));
    }
    dir.set_permissions(std::fs::Permissions::from_mode(0o700))
}

/// Whether the directories above P (the header files' directory, itself
/// `own_private_dir`'s) are safe to keep key material under, as sshd's
/// `StrictModes` asks of a key file's (the user's decision, 2026-12-06).
///
/// Every directory a lookup of P passes through is checked, a part at a time
/// as the kernel does: a link's own directory, then its target's; `..` from
/// where a link led.  Those above STOP aren't: it is Sys's root, canonical
/// (/ on a running system; with --sysroot DIR, DIR), and is checked itself.
/// A P not made yet is judged up to the first part that isn't there, which
/// bko-holt makes.  The error names the first directory that isn't safe
/// (`ancestor_fault`).
fn safe_ancestors(p: &std::path::Path, stop: &std::path::Path) -> std::io::Result<()> {
    // autorewritten
    use std::io::{Error, ErrorKind};
    use std::path::{Component, PathBuf};
    // Where the walk is: always a real directory reached without a link, so
    // canonical, as STOP is.
    let mut cur = PathBuf::from("/");
    let mut todo = p.to_path_buf();
    // As the kernel's limit on links in one lookup (Linux's 40).
    let mut links_left = 40_u8;
    loop {
        let mut parts = todo.components();
        let Some(part) = parts.next() else {
            return Ok(());
        };
        let rest = parts.as_path().to_path_buf();
        match part {
            Component::RootDir => cur = PathBuf::from("/"),
            Component::ParentDir => {
                cur.pop();
            }
            Component::CurDir | Component::Prefix(_) => {}
            Component::Normal(name) => {
                // Anyone who may change CUR may swap NAME in it.
                let above_stop = cur != stop && stop.starts_with(&cur);
                if !above_stop {
                    check_ancestor(&cur)?;
                }
                let next = cur.join(name);
                let kind = match std::fs::symlink_metadata(&next) {
                    Ok(m) => m.file_type(),
                    // The rest is made by bko-holt, under CUR.
                    Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e),
                };
                if kind.is_symlink() {
                    links_left = links_left
                        .checked_sub(1)
                        .ok_or_else(|| Error::other("too many symbolic links on its way"))?;
                    // A relative target goes on from CUR, an absolute one
                    // from /.
                    todo = std::fs::read_link(&next)?.join(rest);
                    continue;
                }
                if !kind.is_dir() {
                    // Making it, or anything under it, fails.
                    return Ok(());
                }
                cur = next;
            }
        }
        todo = rest;
    }
}

/// An error that names DIR when it isn't safe (`ancestor_fault`).
fn check_ancestor(dir: &std::path::Path) -> std::io::Result<()> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(dir)?;
    match ancestor_fault(m.uid(), m.mode(), crate::sys::euid()) {
        None => Ok(()),
        Some(why) => Err(std::io::Error::other(format!(
            "a directory above it, {}, is {why}: the headers go only under directories \
             no other user can change (/run or /root, say)",
            dir.display()
        ))),
    }
}

/// Why a directory above the header files' (owned by UID, its MODE) isn't
/// safe for them, bko-holt's effective user being ME: None when it is root's
/// or ME's, writable by neither its group nor others, and not sticky.  Even
/// /tmp is refused: anyone may make a name there, or a link that a later
/// lookup follows.
fn ancestor_fault(uid: u32, mode: u32, me: u32) -> Option<String> {
    // autoreviewed: original kept
    let perm = mode & 0o7777;
    if perm & 0o1000 != 0 {
        Some(format!(
            "sticky (mode {perm:04o}: anyone may make a name there, as in /tmp)"
        ))
    } else if uid != 0 && uid != me {
        Some(format!(
            "owned by uid {uid}, neither root nor bko-holt's {me}"
        ))
    } else if perm & 0o022 != 0 {
        Some(format!("writable by its group or others (mode {perm:04o})"))
    } else {
        None
    }
}

/// `storage.luks_headers`' entry for the device DEV, when its header is kept.
pub fn kept<'a>(layout: &'a Value, dev: &str) -> Option<&'a Value> {
    layout
        .arr_at(&["storage", "luks_headers"])
        .iter()
        .find(|entry| entry.get_str("device") == Some(dev))
}

/// Where load finds a kept header's FILE: in DIR (load's
/// --luks-header-dir), else beside the layout.
pub fn path_at_load(dir: Option<&str>, layout_path: &str, file: &str) -> String {
    // autorewritten
    let beside_layout = || {
        std::path::Path::new(layout_path)
            .parent()
            .and_then(std::path::Path::to_str)
            .filter(|parent| !parent.is_empty())
            .unwrap_or(".")
    };
    let base = dir.map_or_else(beside_layout, |d| d.trim_end_matches('/'));
    format!("{base}/{file}")
}

/// Whether the file at PATH is the header the dump kept, H its entry of
/// `storage.luks_headers` (its SHA-256): None when it is, else why not.
pub fn check_file(path: &str, h: &Value) -> Option<String> {
    let want = h.get_str("sha256").unwrap_or("");
    match regular_file_sha256(path) {
        Err(e) => Some(format!("{path}: {e}")),
        Ok(sha256) if sha256 != want => Some(format!(
            "{path} isn't the header the dump kept (its SHA-256 differs)"
        )),
        Ok(_) => None,
    }
}

/// The SHA-256 of the file at PATH, a link followed, as ever; hashed a MiB
/// at a time, never held whole (ext-audit 015).  Only a regular file's: PATH
/// comes from the dump's `file`, and a device or FIFO (`../../dev/zero`, a
/// link to a disk) reports no size and never ends, so it is refused before
/// it is opened.
fn regular_file_sha256(path: &str) -> std::io::Result<String> {
    // autorewritten
    use std::io::{Error, Read};
    let check_type_and_size = |m: &std::fs::Metadata| {
        if !m.is_file() {
            Err("not a regular file".to_string())
        } else if m.len() > HEADER_MAX {
            Err(format!("more than {HEADER_MAX} bytes"))
        } else {
            Ok(())
        }
    };
    check_type_and_size(&std::fs::metadata(path)?).map_err(Error::other)?;
    let f = std::fs::File::open(path)?;
    // PATH may be another file by now, or a growing one: what was opened is
    // checked too (its message has PATH twice), and no more than
    // `HEADER_MAX` bytes are read whatever happens to it.
    check_type_and_size(&f.metadata()?).map_err(|why| Error::other(format!("{path}: {why}")))?;
    crate::bytes::sha256_read(&mut f.take(HEADER_MAX))
}

/// What a LUKS header starts with, either version's.
const FIRST_MAGIC: &[u8] = b"LUKS\xba\xbe";
/// What the second copy of a LUKS2 header starts with.
const SECOND_MAGIC: &[u8] = b"SKUL\xba\xbe";

/// Whether the file at P starts with LUKS's magic (either version's).
fn luks_magic(p: &std::path::Path) -> bool {
    use std::io::Read;
    let mut start = [0u8; 6];
    std::fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut start))
        .is_ok()
        && start == FIRST_MAGIC
}

/// The content (as the dump's, probe/luks.rs) of the LUKS2 header in the
/// backup file at PATH, for a dump that couldn't read the device's own: of
/// the copy luksHeaderRestore takes (`copy_taken`).  UUID is the one the
/// dump has.  PATH is `check_file`'s, already found to be the header the
/// dump kept.
///
/// # Errors
///
/// Why it can't be read.
pub(crate) fn read_kept(path: &str, uuid: Option<&str>) -> Result<Value, String> {
    // autorewritten
    use std::io::Read;
    let mut b = Vec::new();
    // Both copies, of 4 MiB at most each.
    std::fs::File::open(path)
        .and_then(|f| f.take(8 << 20).read_to_end(&mut b))
        .map_err(|e| format!("{path}: {e}"))?;
    // Without the first copy's magic it is no backup file to cryptsetup.
    if !b.starts_with(FIRST_MAGIC) {
        return Err("its file doesn't start as a LUKS header does".into());
    }
    let content = copy_taken(&b)?;
    if uuid.is_none() || content.get_str("uuid") != uuid {
        return Err("the header in its file has another UUID".into());
    }
    // Where every segment starts is what this is read for.
    let whole_sectors = |offset: Option<&str>| {
        offset
            .and_then(|o| o.parse::<u64>().ok())
            .is_some_and(|o| o % 512 == 0)
    };
    if !data_offsets(&content).into_iter().all(whole_sectors) {
        return Err("the header in its file doesn't say where its data starts".into());
    }
    Ok(content)
}

/// The content of the copy luksHeaderRestore takes of the two in B, a header
/// backup (libcryptsetup's `LUKS2_disk_hdr_read`, tried on 2.7.5 case by
/// case, 2026-12-22): the newer of those that are whole and have every
/// section; on a tie the first.
fn copy_taken(b: &[u8]) -> Result<Value, String> {
    // autorewritten
    let first = header_copy(b, 0);
    // The second is looked for only where a whole first one ends, else at
    // each size a header can have (16 KiB to 4 MiB), the first found.
    let second = match first {
        Some(copy) => header_copy(b, copy.len()),
        None => (14..=22).find_map(|n| header_copy(b, 1_usize << n)),
    };
    let sequence = |c: &Value| c.get_u64("sequence_id");
    match (first.and_then(copy_content), second.and_then(copy_content)) {
        // cryptsetup would take one, load neither: what is cleared before
        // the header goes on depends on where its data is.
        (Some(x), Some(y)) if data_offsets(&x) != data_offsets(&y) => {
            Err("the two copies of the header in its file put its data at different places".into())
        }
        (Some(x), Some(y)) => Ok(if sequence(&y) > sequence(&x) { y } else { x }),
        (Some(c), None) | (None, Some(c)) => Ok(c),
        (None, None) => Err("neither copy of the header in its file can be read".into()),
    }
}

/// Where each segment of a header's content C starts, as it says.
fn data_offsets(c: &Value) -> Vec<Option<&str>> {
    c.arr_at(&["segments"])
        .iter()
        .map(|segment| segment.get_str("offset"))
        .collect()
}

/// The content of the whole COPY of a header (`header_copy`), None when
/// cryptsetup wouldn't take its metadata: not JSON, or a section missing (or
/// no segment, or no digest).
pub(crate) fn copy_content(copy: &[u8]) -> Option<Value> {
    // autorewritten
    let json = crate::json::parse(&crate::bytes::cstr(copy.get(4096..)?)).ok()?;
    let entries = |section: &str| json.get(section)?.as_object().map(Vec::len);
    for section in ["keyslots", "tokens", "config"] {
        entries(section)?;
    }
    if entries("segments")? == 0 || entries("digests")? == 0 {
        return None;
    }
    // The probe reads a first copy, and looks for a second one's magic after
    // it: COPY, whichever it is, is shown as such.
    let shown = [FIRST_MAGIC, copy.get(6..)?, SECOND_MAGIC].concat();
    let content = crate::probe::luks::probe(&crate::bytes::MemSource(shown))?.to_json();
    content.get("json_error").is_none().then_some(content)
}

/// The copy of a LUKS2 header at AT of B, its binary header and JSON area,
/// when it is whole: its magic, version, size and own offset, and its
/// SHA-256 (cryptsetup's only choice unless told another) right.
pub(crate) fn header_copy(b: &[u8], at: usize) -> Option<&[u8]> {
    // autorewritten
    use crate::bytes::{be16, be64, cstr, sha256, sub};
    let h = b.get(at..)?;
    let magic = if at == 0 { FIRST_MAGIC } else { SECOND_MAGIC };
    let size = usize::try_from(be64(h, 8)).ok()?;
    let own_offset = usize::try_from(be64(h, 256)).ok()?;
    let plausible = sub(h, 0, 6) == magic
        && be16(h, 6) == 2
        && (16 << 10..=4 << 20).contains(&size)
        // The second copy is as far in as the first is long.
        && (at == 0 || size == at)
        && own_offset == at
        && cstr(sub(h, 72, 32)) == "sha256";
    if !plausible {
        return None;
    }
    let copy = h.get(..size)?;
    // The checksum is of the copy with its own field zero.
    let mut summed = copy.to_vec();
    summed.get_mut(448..512)?.fill(0);
    (sha256(&summed).as_slice() == sub(copy, 448, 32)).then_some(copy)
}

#[cfg(test)]
pub(crate) mod sample {
    /// A metadata one keyslot, segment and digest make, its data at OFFSET.
    pub(crate) fn json(offset: u64, keyslots_size: u64) -> String {
        format!(
            r#"{{"keyslots":{{"0":{{"type":"luks2","key_size":64,"area":{{"type":"raw","offset":"32768","size":"258048","encryption":"aes-xts-plain64","key_size":64}},"kdf":{{"type":"argon2id","time":4,"memory":1048576,"cpus":4,"salt":""}}}}}},"tokens":{{}},"segments":{{"0":{{"type":"crypt","offset":"{offset}","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":512}}}},"digests":{{"0":{{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"","digest":""}}}},"config":{{"json_size":"12288","keyslots_size":"{keyslots_size}"}}}}"#
        )
    }

    /// A copy of SIZE bytes for the offset AT, its checksum right.
    pub(crate) fn copy(uuid: &str, at: u64, size: usize, seq: u64, json: &str) -> Vec<u8> {
        // autoreviewed: original kept
        let mut h = vec![0u8; size];
        h[..6].copy_from_slice(if at == 0 { b"LUKS\xba\xbe" } else { b"SKUL\xba\xbe" });
        h[7] = 2;
        h[8..16].copy_from_slice(&(size as u64).to_be_bytes());
        h[16..24].copy_from_slice(&seq.to_be_bytes());
        h[72..78].copy_from_slice(b"sha256");
        h[168..168 + uuid.len()].copy_from_slice(uuid.as_bytes());
        h[256..264].copy_from_slice(&at.to_be_bytes());
        h[4096..4096 + json.len()].copy_from_slice(json.as_bytes());
        let sum = crate::bytes::sha256(&h);
        h[448..480].copy_from_slice(&sum);
        h
    }

    /// The start of what luksHeaderBackup writes for a header of 16 KiB
    /// copies with JSON as their metadata, both checksums right; without
    /// `FIRST_WHOLE`, the first copy's JSON area is damaged after.
    pub(crate) fn backup(uuid: &str, json: &str, first_whole: bool) -> Vec<u8> {
        let mut b = copy(uuid, 0, 16384, 3, json);
        if !first_whole {
            b[4096..4296].fill(0);
        }
        b.extend(copy(uuid, 16384, 16384, 3, json));
        b.resize(1 << 20, 0);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{backup, copy, json};
    use super::*;
    use crate::sys::euid;
    use crate::testutil::{TempDir, Tree};
    use std::cell::RefCell;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, chown, symlink};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    // ---- What the tests share ----

    /// The UUID of every sample container.
    const U: &str = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";

    /// How long `container`'s image is, and a header backup of it.
    const IMAGE: u64 = 1 << 20;

    const LOST: &str = "a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)";

    const STICKY: &str = "sticky (mode 1777: anyone may make a name there, as in /tmp)";

    const GROUP: &str = "writable by its group or others (mode 0775)";

    /// Another user than any that runs the tests.
    const NOBODY: u32 = 65534;

    /// A cryptsetup whose `luksHeaderBackup` is DOES: given the device's
    /// path and bytes and the file to write, whether it succeeds.
    struct Cryptsetup<F> {
        root: PathBuf,
        does: F,
    }

    impl<F: Fn(&str, &[u8], &Path) -> bool> crate::sys::Runner for Cryptsetup<F> {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            let &["luksHeaderBackup", from, "--header-backup-file", to] = args else {
                panic!("{prog} {args:?}");
            };
            assert_eq!(prog, "cryptsetup");
            let to = self.root.join(to.trim_start_matches('/'));
            assert!(!to.exists(), "cryptsetup won't write over {to:?}");
            let device = fs::read(crate::lukscopy::given(&self.root, from)).ok()?;
            (self.does)(from, &device, &to).then(String::new)
        }
    }

    /// The system in T, as root, its cryptsetup DOES.
    fn system(t: &Tree, does: impl Fn(&str, &[u8], &Path) -> bool + 'static) -> Sys {
        let root = t.root().to_path_buf();
        Sys::new(t.root(), Box::new(Cryptsetup { root, does }), true)
    }

    /// `Cryptsetup`'s DOES when all is well: the backup is the whole device.
    fn saves(from: &str, device: &[u8], to: &Path) -> bool {
        // Never on the source where there can be a copy (crate::lukscopy).
        assert!(
            !cfg!(target_os = "linux") || from.starts_with("/proc/"),
            "{from}"
        );
        fs::write(to, device).unwrap();
        true
    }

    /// A LUKS2 container in T's /dev/NAME, and its entry in the dump, which
    /// says that a header backup is just as long as the container is.
    fn container(t: &Tree, name: &str) -> Value {
        // autorewritten
        let image = crate::probe::luks::sample::luks2(U, "data");
        t.file(&format!("/dev/{name}"), &image);
        let content = crate::probe::luks::probe(&crate::bytes::MemSource(image)).unwrap();
        let device = Obj::new()
            .set("name", name)
            .set("path", format!("/dev/{name}"))
            .set("content", content.to_json())
            .build();
        with_content(device, "keyslots_size", (IMAGE - 2 * 16384).to_string())
    }

    /// DEVICE with KEY of its content set to V.
    fn with_content(mut device: Value, key: &str, v: impl Into<Value>) -> Value {
        device.get_mut("content").unwrap().put(key, v);
        device
    }

    fn options(keep: &[&str], dir: &str) -> Options {
        Options {
            keep: keep.iter().map(|k| (*k).to_string()).collect(),
            dir: Some(dir.into()),
        }
    }

    /// `capture` of vda5, one of DEVICES, into /hdr.
    fn keep_vda5(sys: &Sys, devices: &[Value]) -> Vec<Value> {
        capture(sys, &[devices], &["vda5".into()], &options(&[], "/hdr"))
    }

    /// The warning when vda5's header couldn't be saved by cryptsetup.
    fn vda5_failed() -> String {
        format!(
            "vda5: `cryptsetup luksHeaderBackup /dev/vda5` failed: its LUKS2 header isn't kept, so {LOST}"
        )
    }

    /// WHY, said of vda5, and the same said of vda6.
    fn of_both(why: &str) -> [String; 2] {
        [why.to_string(), why.replace("vda5", "vda6")]
    }

    /// KEY of each of ENTRIES.
    fn each<'a>(entries: &'a [Value], key: &str) -> Vec<&'a str> {
        entries.iter().map(|e| e.get_str(key).unwrap()).collect()
    }

    /// The directory D of T, made with MODE whatever the umask.
    fn dir(t: &Tree, d: &str, mode: u32) {
        t.dir(d);
        fs::set_permissions(t.p(d), fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(t: &Tree, d: &str) -> u32 {
        fs::symlink_metadata(t.p(d)).unwrap().permissions().mode() & 0o7777
    }

    /// Whether anything, a dangling link too, is at P of T.
    fn is_there(t: &Tree, p: &str) -> bool {
        fs::symlink_metadata(t.p(p)).is_ok()
    }

    /// P of T as text.
    fn text(t: &Tree, p: &str) -> String {
        t.p(p).to_str().unwrap().to_string()
    }

    /// D of T given to another user, but not another group than root's; false,
    /// and said, when not root.
    fn give_away(t: &Tree, d: &str) -> bool {
        if euid() != 0 {
            eprintln!("not root: another user's directory not tried");
            return false;
        }
        chown(t.p(d), Some(NOBODY), Some(0)).unwrap();
        true
    }

    /// A file at PATH as long as a header may be, which its user may not read:
    /// so its length is seen without 256 MiB being hashed.  False, and said,
    /// as root, who may read it.
    fn longest(path: &Path) -> bool {
        if euid() == 0 {
            eprintln!("root: a file of HEADER_MAX bytes not tried");
            return false;
        }
        let file = fs::File::create(path).unwrap();
        file.set_len(HEADER_MAX).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        true
    }

    /// What a directory AT of T above the header files' is refused with.
    fn above(t: &Tree, at: &str, why: &str) -> String {
        let at = fs::canonicalize(t.p(at)).unwrap();
        format!(
            "a directory above it, {}, is {why}: the headers go only under directories no other user can change (/run or /root, say)",
            at.display()
        )
    }

    // ---- A header file's name ----

    #[test]
    fn a_header_file_is_named_by_uuid_else_by_device() {
        // autorewritten
        for (uuid, dev, want) in [
            (Some(U), "vda5", format!("luks2-header-{U}.img")),
            (Some("A.b_c-1"), "vda5", "luks2-header-A.b_c-1.img".into()),
            (None, "vda5", "luks2-header-vda5.img".into()),
            (Some(""), "vda5", "luks2-header-vda5.img".into()),
            (Some("../x"), "md/x", "luks2-header-md_x.img".into()),
            (Some("a b"), "a.b-c é", "luks2-header-a_b-c__.img".into()),
        ] {
            assert_eq!(file_name(uuid, dev), want);
            assert!(crate::luksfetch::file_ok(&want), "{want}");
        }
    }

    /// Another container's of the same UUID, or named as if it were.
    #[test]
    fn no_two_header_files_have_one_name() {
        // autorewritten
        let mut used = Vec::new();
        for (uuid, dev, want) in [
            (Some("aa"), "sda3", "luks2-header-aa.img"),
            (Some("aa-sdc3"), "sdb3", "luks2-header-aa-sdc3.img"),
            (Some("aa"), "sdc3", "luks2-header-aa-sdc3-2.img"),
            (Some("aa"), "sdc3", "luks2-header-aa-sdc3-3.img"),
            (Some("aa"), "md/x", "luks2-header-aa-md_x.img"),
            (Some("bb"), "sdd3", "luks2-header-bb.img"),
            (None, "sdd3", "luks2-header-sdd3.img"),
            (None, "sdd3", "luks2-header-sdd3-sdd3.img"),
            (Some("a.img"), "sde3", "luks2-header-a.img.img"),
            (Some("a.img"), "sde3", "luks2-header-a.img-sde3.img"),
        ] {
            used.push(unused_name(uuid, dev, &used));
            assert_eq!(used.last().unwrap(), want);
            assert!(crate::luksfetch::file_ok(want), "{want}");
        }
    }

    // ---- dump: which headers ----

    #[test]
    fn luks2_names_are_every_containers_once() {
        // autorewritten
        let of = |name: &str, kind: &str, version: &str| {
            let content = Obj::new().set("type", kind).set("version", version);
            Obj::new().set("name", name).set("content", content)
        };
        let luks2 = |name| of(name, "crypto_LUKS", "2");
        let partitions = vec![
            luks2("vda2"),
            of("vda1", "crypto_LUKS", "1"),
            of("vda3", "ext4", "2"),
        ];
        let vda = Obj::new().set("name", "vda").set("partitions", partitions);
        let vdc = luks2("vdc").set("partitions", vec![luks2("vdc1")]);
        let content = Obj::new().set("type", "crypto_LUKS").set("version", "2");
        let nameless = Obj::new().set("content", content);
        let disks = [luks2("vdb"), vda, vdc, nameless].map(Obj::build);
        let dm = ["vda2", "dm-0"].map(|name| luks2(name).build());
        let names = luks2_names(&[&disks, &[], &dm]);
        assert_eq!(names, ["vdb", "vda2", "vdc", "vdc1", "", "dm-0"]);
    }

    /// WANT's come first, then `all`'s, then those named, each once; a
    /// device of WANT that holds no LUKS here is passed over.
    #[test]
    fn headers_are_kept_in_order() {
        // autorewritten
        let t = Tree::new("luksheader-order");
        let devices = ["vda1", "vda2", "vda3", "vda4"].map(|name| container(&t, name));
        let vda4 = with_content(devices[3].clone(), "version", "1");
        let vda = Obj::new().set("partitions", devices[..3].to_vec()).build();
        let disks = [vda, vda4];
        let want = ["vda3".to_string(), "sr0".to_string()];
        let kept_with = |keep: &[&str]| {
            let sys = system(&t, saves);
            let entries = capture(&sys, &[&disks], &want, &options(keep, "/hdr"));
            (each(&entries, "device").join(" "), sys.warnings())
        };
        let quiet = |devices: &str| (devices.to_string(), vec![]);
        assert_eq!(kept_with(&[]), quiet("vda3"));
        let named = ["vda2", "vda3", "/dev/vda2"];
        assert_eq!(kept_with(&named), quiet("vda3 vda2"));
        // `all` leaves a LUKS1 container to load without a word; one that
        // is named is said.
        assert_eq!(kept_with(&["all"]), quiet("vda3 vda1 vda2"));
        assert_eq!(kept_with(&["vda2", "all"]), quiet("vda3 vda1 vda2"));
        // What comes after `all`, or after one that isn't there, counts too.
        let (devices, said) = kept_with(&["all", "/dev/vdz", "vda4"]);
        assert_eq!(devices, "vda3 vda1 vda2");
        assert_eq!(
            said,
            [
                "--keep-luks-header /dev/vdz: no LUKS container is on vdz in this dump",
                "vda4: its LUKS header is LUKS1, not LUKS2: not kept (load keeps LUKS2 headers only)",
            ]
        );
    }

    /// Where two have the path, the first in the dump is meant.
    #[test]
    fn a_device_is_named_by_any_of_its_paths() {
        // autorewritten
        let t = Tree::new("luksheader-paths");
        let mut lv = container(&t, "dm-0");
        lv.put("links", vec!["/dev/disk/by-id/dm-name-vg-lv"]);
        lv.put(
            "dm",
            Obj::new()
                .set("mapper_path", "/dev/mapper/vg-lv")
                .set("vg", "vg")
                .set("lv", "lv"),
        );
        t.symlink("/dev/elsewhere/lv", "../dm-0");
        t.symlink("/srv/lv", "../dev/dm-0");
        t.file("/dev/other", "");
        let mut twin = lv.clone();
        twin.put("name", "dm-9");
        let devices = [container(&t, "vda5"), lv, twin];
        for arg in [
            "dm-0",
            "/dev/dm-0",
            "/dev/disk/by-id/dm-name-vg-lv",
            "disk/by-id/dm-name-vg-lv",
            "/dev/mapper/vg-lv",
            "mapper/vg-lv",
            "/dev/vg/lv",
            "vg/lv",
            // Links the dump doesn't have.
            "/dev/elsewhere/lv",
            "elsewhere/lv",
            "/srv/lv",
        ] {
            let sys = system(&t, saves);
            let entries = capture(&sys, &[&devices], &[], &options(&[arg], "/hdr"));
            assert_eq!(each(&entries, "device"), ["dm-0"], "{arg}");
        }
        for arg in ["other", "none", "/srv/none"] {
            let sys = system(&t, saves);
            assert!(capture(&sys, &[&devices], &[], &options(&[arg], "/none")).is_empty());
            let why = "no LUKS container is on";
            assert_eq!(
                sys.warnings(),
                [format!(
                    "--keep-luks-header {arg}: {why} {arg} in this dump"
                )]
            );
            assert!(!is_there(&t, "/none"));
        }
        // By its node or its name alone: the node isn't there to be looked at.
        let mut gone = container(&t, "dm-1");
        gone.put("path", "/dev/mapper/gone");
        for arg in ["/dev/mapper/gone", "/dev/dm-1"] {
            let sys = system(&t, saves);
            let named = options(&[arg], "/hdr");
            assert!(capture(&sys, &[&[gone.clone()]], &[], &named).is_empty());
            let said = sys.warnings();
            assert!(
                said[0].starts_with("dm-1: its LUKS2 header isn't kept"),
                "{arg}: {said:?}"
            );
        }
    }

    // ---- dump: where they go ----

    #[test]
    fn the_default_directory_is_in_run() {
        let t = Tree::new("luksheader-default");
        let devices = [container(&t, "vda5")];
        let sys = system(&t, saves);
        let entries = capture(&sys, &[&devices], &["vda5".into()], &Options::default());
        let file = format!("/run/bko-holt/luks-headers/luks2-header-{U}.img");
        assert_eq!(each(&entries, "written_to"), [&file]);
        assert!(is_there(&t, &file));
        assert_eq!(mode(&t, DEFAULT_DIR), 0o700);
    }

    /// A running Puppy or `EasyOS` keeps /run on its disk: nothing is
    /// written to the default directory there, only to one given.
    #[test]
    fn no_default_directory_where_run_is_on_the_disk() {
        // autorewritten
        let t = Tree::new("luksheader-puppy");
        let devices = [container(&t, "vda5"), container(&t, "vda6")];
        t.file(crate::puppy::PUPSTATE, "PUPMODE=12\n");
        let refused = |name: &str, place: &str| {
            let sys = system(&t, |_, _, _| panic!("cryptsetup ran"));
            // With nothing to keep there is nothing to say.
            assert!(capture(&sys, &[&devices], &[], &Options::default()).is_empty());
            assert!(sys.warnings().is_empty());
            let want = ["vda6".to_string(), "vda5".to_string()];
            assert!(capture(&sys, &[&devices], &want, &Options::default()).is_empty());
            assert_eq!(
                sys.warnings(),
                [format!(
                    "--keep-luks-header: the LUKS2 headers of vda6, vda5 aren't saved: this is a running {name}, whose /run is a directory of its {place}, not a tmpfs, so /run/bko-holt/luks-headers would keep them in the system and its backups; give --luks-header-dir DIR (yours, off the {place}); load can't keep them otherwise"
                )]
            );
            assert!(!is_there(&t, "/run"));
            let sys = system(&t, saves);
            let entries = capture(&sys, &[&devices], &want, &options(&[], "/hdr"));
            assert_eq!(each(&entries, "device"), want);
            assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        };
        refused("Puppy Linux", "save layer");
        // EasyOS (its easy.sfs has a PUPSTATE too) is said as itself.
        t.file(crate::easyos::DISTRO_SPECS, crate::easyos::tests::SPECS);
        refused("EasyOS", "session");
    }

    // ---- dump: a header saved ----

    /// A whole entry, of a header past `sha256_file`'s MiB reads
    /// (ext-audit 015) and longer than the dump says it must be, which
    /// load's check then takes.  Of two devices of one name it is the first's.
    #[test]
    fn a_kept_header_has_its_entry() {
        // autorewritten
        let t = Tree::new("luksheader-entry");
        let mut image = crate::probe::luks::sample::luks2(U, "data");
        image.resize((3 << 20) + 7, 0x5a);
        let device = container(&t, "vda5");
        let again = with_content(device.clone(), "label", "again");
        t.file("/dev/vda5", &image);
        // A file left there by an earlier dump is replaced.
        dir(&t, "/hdr", 0o755);
        t.file(&format!("/hdr/luks2-header-{U}.img"), "old");
        let sys = system(&t, saves);
        let entries = capture(
            &sys,
            &[&[device, again]],
            &["vda5".into()],
            &options(&[], "/hdr//"),
        );
        assert_eq!(sys.warnings(), [""; 0]);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        let file = format!("luks2-header-{U}.img");
        assert_eq!(
            entry.compact(),
            format!(
                r#"{{"device":"vda5","luks_uuid":"{U}","label":"data","file":"{file}","written_to":"/hdr/{file}","bytes":3145735,"sha256":"{}"}}"#,
                crate::bytes::sha256_hex(&image)
            )
        );
        assert!(fs::read(t.p(&format!("/hdr/{file}"))).unwrap() == image);
        assert_eq!(check_file(&text(&t, &format!("/hdr/{file}")), entry), None);
        assert_eq!(mode(&t, "/hdr"), 0o700);
        // The source is as it was.
        assert!(fs::read(t.p("/dev/vda5")).unwrap() == image);
    }

    /// Where /etc is read through an overlay (`SourceChroot::etc_upper`), an
    /// old file in its upper directory hides the lower one's: once it is
    /// removed the same path leads to the lower one, where cryptsetup writes.
    #[test]
    fn a_header_is_found_where_its_path_leads_after_cryptsetup() {
        // autorewritten
        let t = Tree::new("luksheader-overlay");
        let devices = [container(&t, "vda5")];
        let file = format!("luks2-header-{U}.img");
        for d in ["/etc", "/etc/hdr", "/upper", "/upper/hdr"] {
            dir(&t, d, 0o755);
        }
        t.file(&format!("/upper/hdr/{file}"), "old");
        let source = crate::sys::SourceChroot {
            etc_upper: Some("upper".into()),
            ..Default::default()
        };
        let sys = system(&t, saves).with_source(Some(source));
        let to = options(&[], "/etc/hdr");
        let entries = capture(&sys, &[&devices], &["vda5".into()], &to);
        assert_eq!(sys.warnings(), [""; 0]);
        assert_eq!(each(&entries, "written_to"), [format!("/etc/hdr/{file}")]);
        let kept = text(&t, &format!("/etc/hdr/{file}"));
        assert_eq!(check_file(&kept, &entries[0]), None);
        assert!(!is_there(&t, &format!("/upper/hdr/{file}")));
    }

    /// Without a UUID and a label the entry has nulls, the file the
    /// device's name; without a size to compare any is taken.
    #[test]
    fn an_entry_has_nulls_for_what_the_dump_lacks() {
        // autorewritten
        let t = Tree::new("luksheader-nulls");
        let content = Obj::new().set("type", "crypto_LUKS").set("version", "2");
        container(&t, "vda5");
        // Its node is /dev/NAME when the dump has no path.
        let device = Obj::new().set("name", "vda5").set("content", content);
        let sys = system(&t, saves);
        let entries = keep_vda5(&sys, &[device.build()]);
        assert_eq!(sys.warnings(), [""; 0]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].get("luks_uuid"), Some(&Value::Null));
        assert_eq!(entries[0].get("label"), Some(&Value::Null));
        assert_eq!(entries[0].get_str("file"), Some("luks2-header-vda5.img"));
        assert_eq!(entries[0].get_u64("bytes"), Some(IMAGE));
    }

    /// Cloned disks' containers have one UUID: each header has a file of its
    /// own.  One that can't be saved takes its name all the same; a
    /// container that isn't tried takes none.
    #[test]
    fn clones_headers_have_files_of_their_own() {
        // autorewritten
        let [plain, b, c] = ["", "-sdb3", "-sdc3"].map(|dev| format!("luks2-header-{U}{dev}.img"));
        let (plain, b, c) = (plain.as_str(), b.as_str(), c.as_str());
        let names = ["sda3", "sdb3", "sdc3"];
        for (lost, luks1, want) in [
            ("", "", [plain, b, c]),
            ("sdb3", "", [plain, "", c]),
            ("sda3", "", ["", b, c]),
            ("", "sda3", ["", plain, c]),
        ] {
            let case = format!("lost: {lost:?}, LUKS1: {luks1:?}");
            let t = Tree::new("luksheader-clones");
            let devices = names.map(|name| {
                let version = if name == luks1 { "1" } else { "2" };
                with_content(container(&t, name), "version", version)
            });
            if !lost.is_empty() {
                fs::remove_file(t.p(&format!("/dev/{lost}"))).unwrap();
            }
            let sys = system(&t, saves);
            let entries = capture(
                &sys,
                &[&devices],
                &names.map(String::from),
                &options(&[], "/hdr"),
            );
            let said = sys.warnings();
            assert_eq!(said.len(), 3 - entries.len(), "{case}: {said:?}");
            for entry in &entries {
                let file = text(&t, entry.get_str("written_to").unwrap());
                assert_eq!(check_file(&file, entry), None, "{case}");
            }
            // As load reads them.
            let layout = Obj::new().set("storage", Obj::new().set("luks_headers", entries));
            let got = crate::luksfetch::entries(&layout.build()).unwrap();
            let file = |name| {
                got.iter()
                    .find(|e| e.device == name)
                    .map_or("", |e| e.file.as_str())
            };
            assert_eq!(names.map(file), want, "{case}");
        }
    }

    // ---- dump: a header not saved ----

    /// Said of each, and nothing made, removed or run: a dump not as root,
    /// one of a --sysroot, containers of another version.
    #[test]
    fn what_isnt_tried_leaves_the_disk_alone() {
        // autorewritten
        let t = Tree::new("luksheader-untried");
        let both = ["vda5", "vda6"];
        let luks2 = both.map(|name| container(&t, name));
        let old = format!("/old/luks2-header-{U}.img");
        dir(&t, "/old", 0o755);
        t.file(&old, "old");
        let root = || system(&t, |_, _, _| panic!("cryptsetup ran"));
        let user = || {
            let mut sys = root();
            sys.privileged = false;
            sys
        };
        let not_root =
            format!("vda5: not running as root, so its LUKS2 header wasn't saved: {LOST}");
        let other = |v| {
            format!(
                "vda5: its LUKS header is LUKS{v}, not LUKS2: not kept (load keeps LUKS2 headers only)"
            )
        };
        for (sys, version, why) in [
            (user(), Some("2"), not_root.clone()),
            (Sys::sysroot(t.root(), true), Some("2"), vda5_failed()),
            (Sys::sysroot(t.root(), false), Some("2"), not_root),
            (root(), Some("1"), other("1")),
            (root(), None, other("?")),
            // Its version is what is asked first.
            (user(), Some("1"), other("1")),
        ] {
            let devices = luks2.clone().map(|d| with_content(d, "version", version));
            for d in ["/new", "/old"] {
                let entries = capture(&sys, &[&devices], &both.map(String::from), &options(&[], d));
                assert!(entries.is_empty(), "{why}");
            }
            // (Each is said once: the same warning again isn't.)
            assert_eq!(sys.warnings(), of_both(&why));
            assert!(!is_there(&t, "/new"), "{why}");
            assert_eq!(fs::read(t.p(&old)).unwrap(), b"old", "{why}");
            assert_eq!(mode(&t, "/old"), 0o755, "{why}");
        }
    }

    /// What cryptsetup may write that isn't a header: said of each, and the
    /// file removed.  (`container`'s own is just long enough.)
    #[test]
    fn a_file_that_isnt_a_whole_header_goes() {
        // autorewritten
        let t = Tree::new("luksheader-refused");
        let devices = [container(&t, "vda5"), container(&t, "vda6")];
        let cut = |_: &str, device: &[u8], to: &Path| {
            fs::write(to, device.split_last().unwrap().1).is_ok()
        };
        let empty = |_: &str, _: &[u8], to: &Path| fs::write(to, b"").is_ok();
        let no_magic = |_: &str, device: &[u8], to: &Path| {
            fs::write(to, [b"SKUL", &device[4..]].concat()).is_ok()
        };
        // A hole: not read, so nothing to wait for.
        let huge = |_: &str, _: &[u8], to: &Path| {
            fs::File::create(to)
                .and_then(|f| f.set_len(HEADER_MAX + 1))
                .is_ok()
        };
        // Seen before cryptsetup's failure is.
        let huge_and_fails = move |from: &str, device: &[u8], to: &Path| {
            huge(from, device, to);
            false
        };
        let part = |len: u64| format!("{len} bytes that aren't a whole LUKS2 header");
        let too_long = "more than 268435456 bytes, more than a LUKS2 header can be";
        for (sys, wrote) in [
            (system(&t, cut), part(IMAGE - 1)),
            (system(&t, empty), part(0)),
            (system(&t, no_magic), part(IMAGE)),
            (system(&t, huge), too_long.into()),
            (system(&t, huge_and_fails), too_long.into()),
        ] {
            let entries = capture(&sys, &[&devices], &[], &options(&[ALL], "/hdr"));
            assert!(entries.is_empty(), "{wrote}");
            let why =
                format!("vda5: `cryptsetup luksHeaderBackup` wrote {wrote}: not kept, so {LOST}");
            assert_eq!(sys.warnings(), of_both(&why));
            assert_eq!(fs::read_dir(t.p("/hdr")).unwrap().count(), 0, "{wrote}");
        }
    }

    /// cryptsetup fails on the private copy and then on the source, both of
    /// whose copies are whole: what it left stays.  One that says it did
    /// well and wrote nothing failed too.
    #[test]
    fn a_failed_cryptsetup_is_said() {
        // autorewritten
        let t = Tree::new("luksheader-failed");
        let devices = [container(&t, "vda5")];
        let runs = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&runs);
        let sys = system(&t, move |from, device, to| {
            log.borrow_mut().push(from.to_string());
            fs::write(to, device).unwrap();
            false
        });
        assert!(keep_vda5(&sys, &devices).is_empty());
        assert_eq!(sys.warnings(), [vda5_failed()]);
        let runs = runs.borrow();
        assert_eq!(runs.last().unwrap(), "/dev/vda5");
        assert_eq!(runs.len() == 2, cfg!(target_os = "linux"), "{runs:?}");
        let file = format!("/hdr/luks2-header-{U}.img");
        assert_eq!(fs::metadata(t.p(&file)).unwrap().len(), IMAGE);

        let sys = system(&t, |_, _, _| true);
        assert!(keep_vda5(&sys, &devices).is_empty());
        assert_eq!(sys.warnings(), [vda5_failed()]);
        assert!(!is_there(&t, &file));

        // As long as a header may be isn't too long, only not to be read.
        let sys = system(&t, |_, _, to| longest(to));
        assert!(keep_vda5(&sys, &devices).is_empty());
        assert_eq!(sys.warnings(), [vda5_failed()]);
    }

    /// With a damaged copy cryptsetup isn't run on the source, which it
    /// would write to: why is said, and what it left of the private copy goes.
    #[test]
    fn a_header_cryptsetup_may_not_read_is_said() {
        // autorewritten
        let t = Tree::new("luksheader-damaged");
        let devices = [container(&t, "vda5")];
        let mut image = fs::read(t.p("/dev/vda5")).unwrap();
        image[5000] ^= 1;
        t.file("/dev/vda5", &image);
        let sys = system(&t, |from, device, to| {
            assert_ne!(from, "/dev/vda5");
            fs::write(to, device).unwrap();
            false
        });
        assert!(keep_vda5(&sys, &devices).is_empty());
        let said = sys.warnings();
        assert_eq!(said.len(), 1, "{said:?}");
        let why = said[0].strip_prefix(&format!("vda5: its LUKS2 header isn't kept, so {LOST}: "));
        assert!(
            why.unwrap().ends_with("the header's first copy is damaged"),
            "{said:?}"
        );
        assert_eq!(fs::read_dir(t.p("/hdr")).unwrap().count(), 0);
        assert!(fs::read(t.p("/dev/vda5")).unwrap() == image);
    }

    /// Of a directory that is refused, each container says so, and
    /// cryptsetup isn't run.
    #[test]
    fn a_refused_directory_is_said() {
        // autorewritten
        let t = Tree::new("luksheader-refused-dir");
        let devices = [container(&t, "vda5"), container(&t, "vda6")];
        dir(&t, "/sticky", 0o1777);
        let sys = system(&t, |_, _, _| panic!("cryptsetup ran"));
        assert!(capture(&sys, &[&devices], &[], &options(&[ALL], "/sticky/hdr")).is_empty());
        let why = above(&t, "/sticky", STICKY);
        assert_eq!(
            sys.warnings(),
            ["vda5", "vda6"].map(|n| format!(
                "{n}: can't make /sticky/hdr for its LUKS2 header ({why}): load can't keep it"
            ))
        );
        assert!(!is_there(&t, "/sticky/hdr"));
    }

    #[test]
    fn the_size_a_backup_must_have() {
        // autorewritten
        let max = u64::MAX;
        for (header, keyslots, want) in [
            (Value::from(16384_u64), Value::from("4096"), Some(36864)),
            (Value::from("16384"), Value::from(4096_u64), Some(36864)),
            (Value::from(max / 2), Value::from(1_u64), Some(max)),
            (Value::from(max / 2), Value::from(2_u64), None),
            (Value::from(max / 2 + 1), Value::from(0_u64), None),
            (Value::from("0x10"), Value::from(0_u64), None),
            (Value::from(16384_u64), Value::from("0x10"), None),
            (Value::from(16384_u64), Value::Null, None),
            (Value::Null, Value::from(4096_u64), None),
            (Value::from(-1_i64), Value::from(4096_u64), None),
        ] {
            let content = Obj::new()
                .set("header_size", header)
                .set("keyslots_size", keyslots)
                .build();
            assert_eq!(hdr_and_areas(&content), want, "{}", content.compact());
        }
        assert_eq!(hdr_and_areas(&Value::Null), None);
    }

    // ---- The header files' directory ----

    /// D of T made as the header files' directory, or why not.
    fn make(t: &Tree, d: &str) -> Result<(), String> {
        let sys = Sys::sysroot(t.root(), true);
        make_header_dir(&sys, d).map_err(|e| e.to_string())
    }

    #[test]
    fn the_header_directory_is_made_private() {
        // autorewritten
        let t = Tree::new("luksheader-made");
        assert_eq!(make(&t, "/a/b/hdr/"), Ok(()));
        for d in ["/a", "/a/b", "/a/b/hdr"] {
            assert_eq!(mode(&t, d), 0o700, "{d}");
        }
        // One that is there is made so, whatever its mode, and keeps its
        // files.
        dir(&t, "/there", 0o1777);
        t.file("/there/x", "x");
        assert_eq!(make(&t, "/there"), Ok(()));
        assert_eq!(mode(&t, "/there"), 0o700);
        assert!(is_there(&t, "/there/x"));
    }

    /// A link, or another user's directory: refused, and nothing chmodded
    /// (ext-audit 004).
    #[test]
    fn the_header_directory_must_be_our_own() {
        // autorewritten
        let t = Tree::new("luksheader-own");
        dir(&t, "/real", 0o755);
        symlink(t.p("/real"), t.p("/link")).unwrap();
        let link = "not a directory (a symbolic link is refused)";
        let name = "its last part isn't a directory's name (/, . or ..)";
        let mut refused = vec![
            ("/link", link.to_string()),
            // A trailing '/' doesn't get a link past the lstat.
            ("/link/", link.into()),
            ("/link//", link.into()),
            ("/link/.", name.into()),
            ("/real/..", name.into()),
            ("/real/./", name.into()),
            ("/", name.into()),
            ("", name.into()),
        ];
        dir(&t, "/other", 0o755);
        if give_away(&t, "/other") {
            refused.push(("/other", format!("owned by uid {NOBODY}, not bko-holt's 0")));
        }
        for (d, why) in refused {
            assert_eq!(make(&t, d), Err(why), "{d}");
        }
        for d in ["/real", "/other", "/"] {
            assert_eq!(mode(&t, d), 0o755, "{d}");
        }
        // A file, there or on the way.
        t.file("/file", "x");
        assert!(make(&t, "/file").is_err());
        assert!(make(&t, "/file/hdr").is_err());
        assert_eq!(fs::read(t.p("/file")).unwrap(), b"x");
    }

    /// As sshd's `StrictModes` (the user's decision, 2026-12-06).
    #[test]
    fn what_is_wrong_with_a_directory_above() {
        // autorewritten
        let root = |mode| ancestor_fault(0, mode, 1000);
        assert_eq!(root(0o40755), None);
        assert_eq!(ancestor_fault(1000, 0o40700, 1000), None);
        assert_eq!(ancestor_fault(0, 0o40755, 0), None);
        assert_eq!(root(0o41777).as_deref(), Some(STICKY));
        let sticky = "sticky (mode 1755: anyone may make a name there, as in /tmp)";
        assert_eq!(ancestor_fault(0, 0o41755, 0).as_deref(), Some(sticky));
        for (mode, shown) in [(0o40775, "0775"), (0o40757, "0757"), (0o46720, "6720")] {
            let why = format!("writable by its group or others (mode {shown})");
            assert_eq!(root(mode), Some(why));
        }
        for (me, mode) in [(1000, 0o40755), (0, 0o40777)] {
            let why = format!("owned by uid 65534, neither root nor bko-holt's {me}");
            assert_eq!(ancestor_fault(65534, mode, me), Some(why));
        }
        // Sticky is said before its owner.
        assert_eq!(ancestor_fault(65534, 0o41777, 0).as_deref(), Some(STICKY));
    }

    /// A directory on the way that others may change, a link's target's
    /// too, is named and refused before anything is made under it.
    #[test]
    fn nothing_is_made_under_an_unsafe_directory() {
        // autorewritten
        let t = Tree::new("luksheader-above");
        let others = "writable by its group or others (mode 0757)";
        dir(&t, "/sticky", 0o1777);
        dir(&t, "/group", 0o775);
        dir(&t, "/others", 0o757);
        dir(&t, "/others/deep", 0o700);
        symlink(t.p("/sticky"), t.p("/via")).unwrap();
        let mut refused = vec![
            ("/sticky/hdr", "/sticky", STICKY.to_string()),
            ("/sticky/a/b/hdr", "/sticky", STICKY.into()),
            ("/via/hdr", "/sticky", STICKY.into()),
            ("/group/hdr", "/group", GROUP.into()),
            ("/others/deep/hdr", "/others", others.into()),
        ];
        dir(&t, "/other", 0o755);
        if give_away(&t, "/other") {
            let why = format!("owned by uid {NOBODY}, neither root nor bko-holt's 0");
            refused.push(("/other/hdr", "/other", why));
        }
        for (d, at, why) in refused {
            assert_eq!(make(&t, d), Err(above(&t, at, &why)), "{d}");
            assert!(!is_there(&t, d), "{d}");
        }
        assert!(!is_there(&t, "/sticky/a"));
        // Made safe, it will do.
        dir(&t, "/group", 0o755);
        assert_eq!(make(&t, "/group/hdr"), Ok(()));
    }

    /// The walk goes down from /, but those above Sys's root (its real path)
    /// aren't asked: that root is the first that is.  One that a link leads to
    /// outside of it is asked too.
    #[test]
    fn the_first_directory_asked_is_the_systems_root() {
        // autorewritten
        let t = Tree::new("luksheader-root");
        dir(&t, "/sticky", 0o1777);
        dir(&t, "/sticky/root", 0o755);
        dir(&t, "/group", 0o775);
        t.symlink("/link", "sticky/root");
        t.symlink("/sticky/root/out", "../../group");
        let under = |root: &str, d: &str| {
            let sys = Sys::sysroot(t.p(root), true);
            make_header_dir(&sys, d).map_err(|e| e.to_string())
        };
        for root in ["/sticky/root", "/link"] {
            assert_eq!(under(root, "/hdr"), Ok(()), "{root}");
            let out = Err(above(&t, "/group", GROUP));
            assert_eq!(under(root, "/out/hdr"), out, "{root}");
        }
        let sticky = Err(above(&t, "/sticky", STICKY));
        assert_eq!(under("/", "/sticky/root/hdr"), sticky);
        dir(&t, "/sticky/root", 0o775);
        let root = Err(above(&t, "/sticky/root", GROUP));
        assert_eq!(under("/sticky/root", "/hdr"), root);
    }

    /// `safe_ancestors` of D in T, whose root is the first directory asked.
    fn ancestors(t: &Tree, d: &str) -> Result<(), String> {
        let stop = fs::canonicalize(t.root()).unwrap();
        safe_ancestors(&t.p(d), &stop).map_err(|e| e.to_string())
    }

    /// A link is judged where it sits too, not only by its target's
    /// directories: one in a sticky directory (anyone's, swappable after the
    /// check) is refused though it points to a safe one, and `..` after a
    /// link goes up from its target (ext-audit 004).
    #[test]
    fn a_link_is_judged_where_it_sits() {
        // autorewritten
        let t = Tree::new("luksheader-links");
        dir(&t, "/safe", 0o755);
        dir(&t, "/safe/in", 0o700);
        dir(&t, "/sticky", 0o1777);
        t.file("/safe/file", "");
        symlink(t.p("/safe"), t.p("/sticky/x")).unwrap();
        for (link, to) in [
            ("up", "../sticky"),
            ("round", "in/../../sticky/x"),
            ("ok", "in"),
            ("nowhere", "none/x"),
        ] {
            t.symlink(&format!("/safe/{link}"), to);
        }
        for d in [
            "/sticky/x/hdr",
            "/sticky/x/in/hdr",
            "/safe/up/hdr",
            "/safe/round/hdr",
            "/safe/ok/../../sticky/hdr",
        ] {
            assert_eq!(ancestors(&t, d), Err(above(&t, "/sticky", STICKY)), "{d}");
            assert!(make(&t, d).is_err(), "{d}");
        }
        assert!(!is_there(&t, "/safe/hdr"), "made at the link's target");
        for d in [
            "/safe/ok/hdr",
            "/safe/ok/a/b/hdr",
            "/safe/in/../in/hdr",
            "/safe/ok",
            // The directory itself isn't above itself.
            "/sticky",
            // Not to be made: not there, or a file.
            "/safe/nowhere/hdr",
            "/safe/file/hdr",
            "/safe/file/../sticky/hdr",
        ] {
            assert_eq!(ancestors(&t, d), Ok(()), "{d}");
        }
        // One that can't be looked at may be there: no name is this long.
        let long = format!("/safe/{}", "x".repeat(300));
        let why = fs::symlink_metadata(t.p(&long)).unwrap_err().to_string();
        assert_eq!(ancestors(&t, &format!("{long}/hdr")), Err(why));
    }

    /// As many links as the kernel follows, and no more; from T's canonical
    /// root, as a link on the way to it would count too.
    #[test]
    fn links_are_followed_forty_times() {
        // autorewritten
        let t = Tree::new("luksheader-loop");
        dir(&t, "/l0", 0o755);
        for n in 1..=41 {
            t.symlink(&format!("/l{n}"), &format!("l{}", n - 1));
        }
        t.symlink("/loop", "loop");
        let root = fs::canonicalize(t.root()).unwrap();
        let walk = |d: &str| safe_ancestors(&root.join(d), &root).map_err(|e| e.to_string());
        assert_eq!(walk("l40/hdr"), Ok(()));
        let too_many = Err("too many symbolic links on its way".to_string());
        assert_eq!(walk("l41/hdr"), too_many);
        assert_eq!(walk("loop/hdr"), too_many);
    }

    // ---- load: the file ----

    #[test]
    fn a_devices_entry_is_found() {
        // autorewritten
        let layout = |headers: &str| {
            crate::json::parse(&format!(r#"{{"storage":{{"luks_headers":{headers}}}}}"#)).unwrap()
        };
        let some = layout(
            r#"[{"device":"vda5","file":"1"},{"file":"2"},{"device":"vda6","file":"3"},{"device":"vda5","file":"4"}]"#,
        );
        let file = |dev| kept(&some, dev).map(|h| h.get_str("file").unwrap());
        assert_eq!(file("vda5"), Some("1"));
        assert_eq!(file("vda6"), Some("3"));
        assert_eq!(file("vda"), None);
        for none in [layout("null"), layout("[]"), layout("{}"), Value::Null] {
            assert_eq!(kept(&none, "vda5"), None);
        }
    }

    #[test]
    fn a_header_file_is_beside_the_layout() {
        // autorewritten
        for (dir, layout, want) in [
            (None, "/run/x/layout.json", "/run/x/h.img"),
            (None, "x/layout.json", "x/h.img"),
            (None, "layout.json", "./h.img"),
            (None, "/layout.json", "//h.img"),
            (Some("/h/"), "/run/x/layout.json", "/h/h.img"),
            (Some("h"), "/run/x/layout.json", "h/h.img"),
            (Some("/"), "/run/x/layout.json", "/h.img"),
            (Some(""), "/run/x/layout.json", "/h.img"),
        ] {
            let got = path_at_load(dir, layout, "h.img");
            assert_eq!(got, want, "{dir:?}, {layout}");
        }
    }

    #[test]
    fn a_header_file_is_checked_by_its_sha256() {
        // autorewritten
        let t = Tree::new("luksheader-check");
        // Past `sha256_read`'s MiB reads.
        let header = vec![0x5a; (2 << 20) + 7];
        let sha256 = crate::bytes::sha256_hex(&header);
        let entry = Obj::new().set("sha256", sha256).build();
        t.file("/h.img", &header);
        t.symlink("/link.img", "h.img");
        for f in ["/h.img", "/link.img"] {
            assert_eq!(check_file(&text(&t, f), &entry), None, "{f}");
        }
        t.file("/short.img", &header[1..]);
        t.file("/empty.img", "");
        let why = "isn't the header the dump kept (its SHA-256 differs)";
        let differs = |path: &str| Some(format!("{path} {why}"));
        for f in ["/short.img", "/empty.img"] {
            let path = text(&t, f);
            assert_eq!(check_file(&path, &entry), differs(&path));
        }
        // An entry without one takes no file; one in capitals isn't the dump's.
        let path = text(&t, "/empty.img");
        let capitals = crate::bytes::sha256_hex(b"").to_uppercase();
        for entry in [Obj::new(), Obj::new().set("sha256", capitals)] {
            let entry = entry.build();
            let got = check_file(&path, &entry);
            assert_eq!(got, differs(&path), "{}", entry.compact());
        }
        // Why a file can't be read is said as the system does.
        t.symlink("/dangling.img", "none");
        for f in ["/none.img", "/dangling.img"] {
            let path = text(&t, f);
            let why = fs::metadata(&path).unwrap_err();
            assert_eq!(check_file(&path, &entry), Some(format!("{path}: {why}")));
        }
    }

    /// A device or FIFO (the dump's `file` as `../../dev/zero`, or a link
    /// to one), a directory, or a file longer than any header: refused
    /// before it is read, so plan building never hangs on it or reads a disk
    /// (ext-audit 015).
    #[test]
    fn only_a_regular_file_of_a_headers_size_is_read() {
        // autorewritten
        let t = Tree::new("luksheader-notfile");
        let entry = Obj::new().set("sha256", "00").build();
        let fifo = text(&t, "/fifo.img");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        t.symlink("/zero.img", "/dev/zero");
        t.dir("/hdr");
        let (link, dir) = (text(&t, "/zero.img"), text(&t, "/hdr"));
        for path in [fifo, link, "/dev/zero".into(), dir] {
            let why = format!("{path}: not a regular file");
            assert_eq!(check_file(&path, &entry), Some(why));
        }
        let path = text(&t, "/long.img");
        let long = fs::File::create(&path).unwrap();
        long.set_len(HEADER_MAX + 1).unwrap();
        let why = format!("{path}: more than 268435456 bytes");
        assert_eq!(check_file(&path, &entry), Some(why));
        // One as long as a header may be is opened.
        if longest(Path::new(&path)) {
            let why = fs::File::open(&path).unwrap_err();
            assert_eq!(check_file(&path, &entry), Some(format!("{path}: {why}")));
        }
    }

    // ---- A header's bytes ----

    #[test]
    fn luks_magic_is_the_files_first_six_bytes() {
        // autorewritten
        let t = TempDir::new("luksheader-magic");
        let file = t.path().join("h");
        for (bytes, want) in [
            (&b"LUKS\xba\xbe"[..], true),
            (b"LUKS\xba\xbe\0\x02 and more", true),
            (b"LUKS\xba", false),
            (b"LUKS\xba\xbf", false),
            (b"LUKS\0\0", false),
            (b"SKUL\xba\xbe\0\x02", false),
            (b" LUKS\xba\xbe", false),
            (b"", false),
        ] {
            fs::write(&file, bytes).unwrap();
            assert_eq!(luks_magic(&file), want, "{bytes:?}");
        }
        assert!(!luks_magic(t.path()) && !luks_magic(&t.path().join("none")));
    }

    /// The least and the most a copy may be long.
    const SIZES: [usize; 2] = [16 << 10, 4 << 20];

    #[test]
    fn a_whole_copy_is_taken_and_nothing_else() {
        // autorewritten
        let json = json(4 << 20, 1);
        for size in SIZES {
            let first = copy(U, 0, size, 3, &json);
            assert_eq!(header_copy(&first, 0), Some(&first[..]));
            // What follows isn't of it; without its last byte it isn't whole.
            let more = [&first[..], b"more"].concat();
            assert_eq!(header_copy(&more, 0), Some(&first[..]));
            assert_eq!(header_copy(&first[..size - 1], 0), None);
            let second = copy(U, size as u64, size, 3, &json);
            let both = [&first[..], &second].concat();
            assert_eq!(header_copy(&both, size), Some(&second[..]));
            // A second copy isn't a first one, nor the other way round.
            assert_eq!(header_copy(&second, 0), None);
            assert_eq!(header_copy(&[&first[..], &first].concat(), size), None);
        }
        for size in [SIZES[0] - 1, SIZES[1] + 1] {
            assert_eq!(header_copy(&copy(U, 0, size, 3, &json), 0), None, "{size}");
        }
        // Longer or shorter than it is far in.
        for size in [16384, 65536] {
            let b = [vec![0; 32768], copy(U, 32768, size, 3, &json)].concat();
            assert_eq!(header_copy(&b, 32768), None, "{size}");
        }
        for at in [0, 1, usize::MAX] {
            assert_eq!(header_copy(b"", at), None);
        }

        // One field changed, the checksum right again or not.
        let good = copy(U, 0, 16384, 3, &json);
        let changed = |at: usize, to: &[u8], sealed: bool| {
            let mut b = good.clone();
            b[at..at + to.len()].copy_from_slice(to);
            if sealed {
                b[448..512].fill(0);
                let sum = crate::bytes::sha256(&b);
                b[448..480].copy_from_slice(&sum);
            }
            header_copy(&b, 0).is_some()
        };
        assert!(changed(24, b"label", true));
        assert!(!changed(24, b"label", false), "the checksum is wrong");
        assert!(!changed(16383, b"x", false), "the checksum is of all of it");
        assert!(
            !changed(479, &[good[479] ^ 1], false),
            "its last byte counts"
        );
        assert!(changed(480, &[0xff; 32], false), "the field's rest doesn't");
        for at in [447, 512] {
            assert!(changed(at, b"x", true), "{at} isn't in the field");
        }
        assert!(!changed(0, b"X", true), "magic");
        assert!(!changed(6, &[0, 1], true), "version 1");
        assert!(!changed(6, &[1, 2], true), "version 258");
        assert!(!changed(262, &[0x40, 0], true), "another copy's offset");
        assert!(!changed(72, b"sha512", true), "another checksum");
        assert!(!changed(78, b"x", true), "another checksum");
    }

    /// GOOD, a header's JSON, spoilt in every way cryptsetup wouldn't take:
    /// not JSON, or a section missing, of another type, or empty.
    fn unusable(good: &str) -> Vec<String> {
        // autorewritten
        let with = |section: &str, to: &str| good.replacen(&format!("\"{section}\":{{"), to, 1);
        let mut bad = vec![r#"{"keyslots":"#.to_string()];
        for section in ["keyslots", "tokens", "segments", "digests", "config"] {
            bad.push(with(section, "\"x\":{"));
            bad.push(with(section, &format!("\"{section}\":[],\"x\":{{")));
        }
        for section in ["segments", "digests"] {
            bad.push(with(section, &format!("\"{section}\":{{}},\"x\":{{")));
        }
        bad
    }

    #[test]
    fn a_copys_content_is_the_dumps() {
        // autorewritten
        let good = json(4 << 20, 1);
        let first = copy(U, 0, 16384, 3, &good);
        let content = copy_content(&first).unwrap();
        assert_eq!(content.get_str("type"), Some("crypto_LUKS"));
        assert_eq!(content.get_str("uuid"), Some(U));
        assert_eq!(content.get_u64("sequence_id"), Some(3));
        assert_eq!(content.get("secondary_header"), Some(&Value::Bool(true)));
        // The second copy's the same.
        let second = copy(U, 16384, 16384, 3, &good);
        assert_eq!(copy_content(&second), Some(content));
        // No keyslot and no token will do.
        let start = good.find(r#""0":{"type":"luks2""#).unwrap();
        let end = good.find(r#"},"tokens""#).unwrap();
        let no_keyslot = [&good[..start], &good[end..]].concat();
        assert!(copy_content(&copy(U, 0, 16384, 3, &no_keyslot)).is_some());
        for bad in unusable(&good) {
            assert_eq!(copy_content(&copy(U, 0, 16384, 3, &bad)), None, "{bad}");
        }
        // No JSON area, or a size the probe doesn't take.
        assert_eq!(copy_content(&first[..4096]), None);
        assert_eq!(copy_content(&first[..100]), None);
        assert_eq!(copy_content(&copy(U, 0, 8192, 3, &good)), None);
    }

    /// Header backups in a file of their own, for `read_kept`.
    struct Backup(TempDir);

    impl Backup {
        fn new(tag: &str) -> Self {
            Self(TempDir::new(tag))
        }

        /// What load reads of B, a header backup.
        fn read(&self, b: &[u8]) -> Result<Value, String> {
            let file = self.0.path().join("h.img");
            fs::write(&file, b).unwrap();
            read_kept(file.to_str().unwrap(), Some(U))
        }

        /// Which copy that is: its `keyslots_size`, by which the tests tell the
        /// two apart.
        fn taken(&self, b: &[u8]) -> Result<String, String> {
            self.read(b)
                .map(|c| c.get_str("keyslots_size").unwrap().to_string())
        }
    }

    /// A backup of two copies of 16 KiB, each a sequence id and its JSON.
    fn pair(first: (u64, &str), second: (u64, &str)) -> Vec<u8> {
        let mut b = copy(U, 0, 16384, first.0, first.1);
        b.extend(copy(U, 16384, 16384, second.0, second.1));
        b.resize(1 << 20, 0);
        b
    }

    const ELSEWHERE: &str =
        "the two copies of the header in its file put its data at different places";

    const NEITHER: &str = "neither copy of the header in its file can be read";

    /// The copy load reads is the one luksHeaderRestore writes back: each
    /// case as cryptsetup 2.7.5 took it (files made and restored,
    /// 2026-12-22), but for two that put the data elsewhere, which load
    /// refuses.
    #[test]
    fn load_reads_the_copy_cryptsetup_takes() {
        // autorewritten
        let file = Backup::new("luksheader-taken");
        let (one, two) = (&json(4 << 20, 1), &json(4 << 20, 2));
        let taken = |b: &[u8]| file.taken(b);
        let ok = |which: &str| Ok(which.to_string());
        assert_eq!(taken(&pair((3, one), (3, two))), ok("1"));
        assert_eq!(taken(&pair((3, one), (4, two))), ok("2"));
        assert_eq!(taken(&pair((4, one), (3, two))), ok("1"));
        // Damaged: the other one, whichever is newer.
        let mut b = pair((9, one), (3, two));
        b[5000] ^= 1;
        assert_eq!(taken(&b), ok("2"));
        b[16384 + 5000] ^= 1;
        assert_eq!(taken(&b), Err(NEITHER.into()));
        b[5000] ^= 1;
        assert_eq!(taken(&b), ok("1"));
        let mut b = pair((3, one), (9, two));
        b[16384 + 5000] ^= 1;
        assert_eq!(taken(&b), ok("1"));
        // Its checksum right, its metadata none cryptsetup takes.
        for bad in &unusable(one) {
            assert_eq!(taken(&pair((9, bad), (3, two))), ok("2"), "{bad}");
            assert_eq!(taken(&pair((3, two), (9, bad))), ok("2"), "{bad}");
            let neither = Err(NEITHER.into());
            assert_eq!(taken(&pair((3, bad), (3, bad))), neither, "{bad}");
        }
        // Two that put the data elsewhere, whichever is newer.
        let elsewhere = &json(8 << 20, 2);
        for (x, y) in [(3, 3), (3, 4), (4, 3)] {
            let b = pair((x, one), (y, elsewhere));
            assert_eq!(taken(&b), Err(ELSEWHERE.into()), "{x}, {y}");
        }
    }

    /// A whole first copy says where the second is: an older, bigger
    /// header's left further on isn't it, not even when the first one's
    /// metadata can't be used.  Without a whole first one the second is
    /// looked for at each size a header can have.
    #[test]
    fn a_second_copy_is_looked_for() {
        // autorewritten
        let file = Backup::new("luksheader-second");
        let (one, two) = (&json(4 << 20, 1), &json(4 << 20, 2));
        let mut b = pair((3, one), (3, one));
        b[16384..32768].fill(0);
        b[32768..65536].copy_from_slice(&copy(U, 32768, 32768, 99, two));
        assert_eq!(file.taken(&b), Ok("1".into()));
        b[5000] ^= 1;
        assert_eq!(file.taken(&b), Ok("2".into()));
        b[..16384].copy_from_slice(&copy(U, 0, 16384, 3, "{}"));
        assert_eq!(file.taken(&b), Err(NEITHER.into()));
        let (first, second) = (copy(U, 0, 32768, 3, one), copy(U, 32768, 32768, 4, two));
        assert_eq!(file.taken(&[first, second].concat()), Ok("2".into()));
        for size in (14..=22).map(|n| 1_usize << n) {
            // Two of the largest are the 8 MiB that are read.
            let mut b = copy(U, 0, size, 3, one);
            b[5000] ^= 1;
            b.extend(copy(U, size as u64, size, 3, two));
            assert_eq!(file.taken(&b), Ok("2".into()), "{size}");
        }
        // The nearest of two is taken.
        let mut b = pair((3, one), (3, one));
        b[5000] ^= 1;
        b[32768..65536].copy_from_slice(&copy(U, 32768, 32768, 99, two));
        assert_eq!(file.taken(&b), Ok("1".into()));
    }

    #[test]
    fn load_says_why_it_cant_use_a_header() {
        // autorewritten
        let t = Backup::new("luksheader-unusable");
        let good = json(4 << 20, 1);
        for whole in [true, false] {
            let content = t.read(&backup(U, &good, whole)).unwrap();
            assert_eq!(content.get_str("uuid"), Some(U));
        }
        // No magic at its start: cryptsetup restores nothing from it.
        let mut b = backup(U, &good, true);
        b[0] = 0;
        let no_magic = Err("its file doesn't start as a LUKS header does".into());
        for b in [&b[..], b"", b"LUKS\xba"] {
            assert_eq!(t.read(b), no_magic, "{} bytes", b.len());
        }
        assert_eq!(t.read(b"LUKS\xba\xbe"), Err(NEITHER.into()));
        // Another container's.
        let other = Err("the header in its file has another UUID".into());
        let another = "0b0b0b0b-0000-4000-8000-000000000009";
        assert_eq!(t.read(&backup(another, &good, true)), other);
        let file = t.0.path().join("good.img");
        // A dump without a UUID takes no header, one without a UUID neither.
        for uuid in [U, ""] {
            fs::write(&file, backup(uuid, &good, true)).unwrap();
            assert_eq!(read_kept(file.to_str().unwrap(), None), other, "{uuid:?}");
        }
        // Its data nowhere, or not at a sector's start.
        let changed = |from: &str, to: &str| {
            assert!(good.contains(from), "{from}");
            let json = good.replace(from, to);
            t.read(&backup(U, &json, true)).map(|_| ())
        };
        let at = |offset: &str| changed(r#""offset":"4194304""#, offset);
        assert_eq!(at(r#""offset":"512""#), Ok(()));
        assert_eq!(at(r#""offset":"0""#), Ok(()));
        let unknown = "the header in its file doesn't say where its data starts";
        for offset in ["\"4194305\"", "\"4194303\"", "\"-512\"", "\"x\"", "null"] {
            let got = at(&format!(r#""offset":{offset}"#));
            assert_eq!(got, Err(unknown.into()), "{offset}");
        }
        // Nor may a second segment's place be unknown.
        let and = |segment: &str| {
            let two = format!(r#"}},"1":{segment}}},"digests""#);
            changed(r#"}},"digests""#, &two)
        };
        assert_eq!(and(r#"{"offset":"8388608"}"#), Ok(()));
        for segment in [r#"{"type":"crypt"}"#, r#"{"offset":"8388609"}"#] {
            assert_eq!(and(segment), Err(unknown.into()), "{segment}");
        }
        let none = t.0.path().join("none.img");
        let none = none.to_str().unwrap();
        let why = fs::File::open(none).unwrap_err();
        assert_eq!(read_kept(none, Some(U)), Err(format!("{none}: {why}")));
    }
}
