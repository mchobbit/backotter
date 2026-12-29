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

/// Every device in the dump that holds LUKS: (name, node, aliases, content).
fn luks_devices(sections: &[&[Value]]) -> Vec<(String, String, Vec<String>, Value)> {
    let mut out = Vec::new();
    let mut add = |x: &Value| {
        if x.at(&["content", "type"]).and_then(Value::as_str) == Some("crypto_LUKS") {
            let name = x
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let node = x
                .get("path")
                .and_then(Value::as_str)
                .map_or_else(|| format!("/dev/{name}"), str::to_string);
            let mut aliases: Vec<String> = x
                .get("links")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(str::to_string))
                .collect();
            if let Some(mp) = x.at(&["dm", "mapper_path"]).and_then(Value::as_str) {
                aliases.push(mp.to_string());
            }
            if let (Some(vg), Some(lv)) = (
                x.at(&["dm", "vg"]).and_then(Value::as_str),
                x.at(&["dm", "lv"]).and_then(Value::as_str),
            ) {
                aliases.push(format!("/dev/{vg}/{lv}"));
            }
            out.push((
                name,
                node,
                aliases,
                x.get("content").cloned().unwrap_or(Value::Null),
            ));
        }
    };
    for sect in sections {
        for d in *sect {
            add(d);
            for p in d
                .get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                add(p);
            }
        }
    }
    out
}

/// The minimum size of a LUKS2 header backup: both binary headers with
/// their JSON areas, and the keyslots area (cryptsetup's
/// `LUKS2_hdr_and_areas_size`).
pub(crate) fn hdr_and_areas(c: &Value) -> Option<u64> {
    // Checked arithmetic guards against corrupt on-disk header_size or
    // keyslots_size values overflowing u64.
    let n = |k: &str| {
        c.get(k).and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
    };
    n("header_size")?
        .checked_mul(2)?
        .checked_add(n("keyslots_size")?)
}

fn resolve_luks_arg<'a>(
    sys: &Sys,
    all: &'a [(String, String, Vec<String>, Value)],
    k: &str,
) -> Option<&'a str> {
    let bare = k.trim_start_matches("/dev/");
    if let Some((name, _, _, _)) = all.iter().find(|(name, node, aliases, _)| {
        name == bare
            || node == k
            || aliases
                .iter()
                .any(|a| a == k || a.trim_start_matches("/dev/") == bare)
    }) {
        return Some(name.as_str());
    }
    let kp = if k.starts_with('/') {
        sys.p(k)
    } else {
        sys.p(&format!("/dev/{k}"))
    };
    let canon = std::fs::canonicalize(kp).ok()?;
    all.iter()
        .find(|(_, node, _, _)| std::fs::canonicalize(sys.p(node)).ok().as_ref() == Some(&canon))
        .map(|(name, _, _, _)| name.as_str())
}

/// `--keep-luks-header all`: each LUKS2 container of ALL joins NAMES.
/// (LUKS1 has no kept header in load: it makes a new one with the dumped
/// UUID, which needs no word here.)
fn every_luks2(all: &[(String, String, Vec<String>, Value)], names: &mut Vec<String>) {
    for (n, _, _, c) in all {
        if c.get("version").and_then(Value::as_str) == Some("2") && !names.contains(n) {
            names.push(n.clone());
        }
    }
}

/// The names of SECTIONS' devices (`capture`'s) that hold LUKS2.
pub(crate) fn luks2_names(sections: &[&[Value]]) -> Vec<String> {
    let mut names = Vec::new();
    every_luks2(&luks_devices(sections), &mut names);
    names
}

/// Saves the headers of WANT (device names; and those --keep-luks-header
/// names) as files, and returns `storage.luks_headers`.  SECTIONS are the
/// dump's disks, md and dm devices.
pub fn capture(sys: &Sys, sections: &[&[Value]], want: &[String], opts: &Options) -> Vec<Value> {
    let all = luks_devices(sections);
    let mut names: Vec<String> = want.to_vec();
    if opts.keep.iter().any(|k| k == ALL) {
        every_luks2(&all, &mut names);
    }
    for k in opts.keep.iter().filter(|k| *k != ALL) {
        let Some(n) = resolve_luks_arg(sys, &all, k).map(str::to_string) else {
            sys.warn(format!(
                "--keep-luks-header {k}: no LUKS container is on {} in this dump",
                k.trim_start_matches("/dev/")
            ));
            continue;
        };
        if !names.contains(&n) {
            names.push(n);
        }
    }
    if names.is_empty() {
        return vec![];
    }
    // A running Puppy (crate::puppy) keeps /run in its save layer, not on
    // a tmpfs: the default directory would be saved with the system and
    // backed up with it.
    // EasyOS (crate::easyos) likewise: /run is a directory of its session.
    if opts.dir.is_none() && crate::easyos::is_easyos(sys) {
        sys.warn(format!("--keep-luks-header: the LUKS2 headers of {} aren't saved: this is a running EasyOS, whose /run is a directory of its session, not a tmpfs, so {DEFAULT_DIR} would keep them in the system and its backups; give --luks-header-dir DIR (yours, off the session); load can't keep them otherwise", names.join(", ")));
        return vec![];
    }
    if opts.dir.is_none() && sys.is_file(crate::puppy::PUPSTATE) {
        sys.warn(format!("--keep-luks-header: the LUKS2 headers of {} aren't saved: this is a running Puppy Linux, whose /run is a directory of its save layer, not a tmpfs, so {DEFAULT_DIR} would keep them in the system and its backups; give --luks-header-dir DIR (yours, off the save layer); load can't keep them otherwise", names.join(", ")));
        return vec![];
    }
    let dir = opts.dir.clone().unwrap_or_else(|| DEFAULT_DIR.to_string());
    let mut out = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for n in names {
        let Some((_, node, _, c)) = all.iter().find(|(x, _, _, _)| *x == n) else {
            continue;
        };
        let uuid = c.get("uuid").and_then(Value::as_str);
        if c.get("version").and_then(Value::as_str) != Some("2") {
            sys.warn(format!("{n}: its LUKS header is LUKS{}, not LUKS2: not kept (load keeps LUKS2 headers only)", c.get("version").and_then(Value::as_str).unwrap_or("?")));
            continue;
        }
        if !sys.privileged {
            sys.warn(format!("{n}: not running as root, so its LUKS2 header wasn't saved: a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)"));
            continue;
        }
        if !sys.runs_commands() {
            // dump's --sysroot: cryptsetup isn't run, so nothing is made
            // (or removed) in the tree it describes for its file; said as
            // the command's failure is.
            sys.warn(format!("{n}: `cryptsetup luksHeaderBackup {node}` failed: its LUKS2 header isn't kept, so a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)"));
            continue;
        }
        let file = unused_name(uuid, &n, &files);
        files.push(file.clone());
        let path = format!("{}/{file}", dir.trim_end_matches('/'));
        let made = make_header_dir(sys, &dir);
        if let Err(e) = made {
            sys.warn(format!(
                "{n}: can't make {dir} for its LUKS2 header ({e}): load can't keep it"
            ));
            continue;
        }
        // On a private copy of the header (crate::lukscopy): on the source
        // cryptsetup would repair a damaged copy of the two.  The file has
        // the repaired header, as it always had, not the source's bytes:
        // luksHeaderRestore refuses one whose first copy lost its magic,
        // and a key test of the file (the stick's) would repair it there,
        // so its SHA-256 would no longer be the dump's.
        let ran = crate::lukscopy::Header::new(sys, node).run(
            |from| {
                // cryptsetup won't write over a file.
                let _ = std::fs::remove_file(sys.p(&path));
                sys.run(
                    "cryptsetup",
                    &["luksHeaderBackup", from, "--header-backup-file", &path],
                )
            },
            Option::is_none,
        );
        let ran = match ran {
            Ok(r) => r,
            Err(why) => {
                let _ = std::fs::remove_file(sys.p(&path));
                sys.warn(format!("{n}: its LUKS2 header isn't kept, so a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS): {why}"));
                continue;
            }
        };
        // What cryptsetup wrote, read a MiB at a time and never held whole
        // (ext-audit 015): its size, LUKS's magic at its start, its SHA-256.
        let dst = sys.p(&path);
        let facts = match std::fs::metadata(&dst) {
            Ok(m) if m.len() > HEADER_MAX => {
                let _ = std::fs::remove_file(&dst);
                sys.warn(format!("{n}: `cryptsetup luksHeaderBackup` wrote more than {HEADER_MAX} bytes, more than a LUKS2 header can be: not kept, so a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)"));
                continue;
            }
            Ok(m) => crate::bytes::sha256_file(&dst)
                .ok()
                .map(|sha| (m.len(), luks_magic(&dst), sha)),
            Err(_) => None,
        };
        match (ran, facts) {
            (Some(_), Some((len, true, sha)))
                if hdr_and_areas(c).is_none_or(|need| len >= need) =>
            {
                out.push(
                    Obj::new()
                        .set("device", n.as_str())
                        .set("luks_uuid", uuid.map(str::to_string))
                        .set("label", c.get("label").cloned().unwrap_or(Value::Null))
                        .set("file", file.as_str())
                        .set("written_to", path.as_str())
                        .set("bytes", len)
                        .set("sha256", sha)
                        .build(),
                );
            }
            (Some(_), Some((len, _, _))) => {
                let _ = std::fs::remove_file(&dst);
                sys.warn(format!("{n}: `cryptsetup luksHeaderBackup` wrote {len} bytes that aren't a whole LUKS2 header: not kept, so a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)"));
            }
            _ => sys.warn(format!("{n}: `cryptsetup luksHeaderBackup {node}` failed: its LUKS2 header isn't kept, so a restore can't bring back its volume key, keyslots and tokens (load makes a new container, or refuses where the system opens it by them: Ubuntu Core, GNOME OS)")),
        }
    }
    out
}

/// DIR (--luks-header-dir, absolute) made, or there already, as the
/// header files' directory: its last part a directory's name, the
/// directories on the way to it safe (`safe_ancestors`) before anything
/// is made under them and again once it is, and DIR itself
/// `own_private_dir`'s.
fn make_header_dir(sys: &Sys, dir: &str) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    // Without its trailing '/': "DIR/" would have the lstat follow a link
    // at DIR.
    let d = dir.trim_end_matches('/');
    let p = sys.p(d);
    if matches!(d.rsplit('/').next(), Some("" | "." | "..") | None) {
        return Err(std::io::Error::other(
            "its last part isn't a directory's name (/, . or ..)",
        ));
    }
    let stop = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    safe_ancestors(&p, &stop)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p)?;
    own_private_dir(&p)?;
    safe_ancestors(&p, &stop)
}

/// P, made or there already, as the header files' directory: a real
/// directory (not a link) of bko-holt's effective user, made 0700 through
/// its own descriptor, which must be the lstat's (dev, ino): nothing is
/// chmodded through a link, and no header lands where another user can
/// read it (ext-audit 004).
fn own_private_dir(p: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let l = std::fs::symlink_metadata(p)?;
    if !l.file_type().is_dir() {
        return Err(std::io::Error::other(
            "not a directory (a symbolic link is refused)",
        ));
    }
    let me = crate::sys::euid();
    if l.uid() != me {
        return Err(std::io::Error::other(format!(
            "owned by uid {}, not bko-holt's {me}",
            l.uid()
        )));
    }
    let f = std::fs::File::open(p)?;
    let m = f.metadata()?;
    if (m.dev(), m.ino()) != (l.dev(), l.ino()) {
        return Err(std::io::Error::other("it changed while being checked"));
    }
    f.set_permissions(std::fs::Permissions::from_mode(0o700))
}

/// Whether the directories above P (the header files' directory, itself
/// `own_private_dir`'s) are safe to keep key material under, as sshd's
/// `StrictModes` asks of a key file's (the user's decision, 2026-12-06):
/// every directory a lookup of P passes through, walked a part at a time
/// as the kernel does (a link's own directory, then its target's; `..`
/// from where a link led), down to STOP (Sys's root, canonical: / on a
/// running system; with --sysroot DIR, DIR, whose own parents aren't
/// asked) and STOP included, is owned by root or bko-holt's effective
/// user, writable by neither its group nor others, and not sticky (even
/// /tmp: anyone may make a name there, or a link that a later lookup of
/// P follows).  A P not made yet is judged up to the first part that
/// isn't there, which bko-holt makes.  The error names the first
/// directory that isn't.
fn safe_ancestors(p: &std::path::Path, stop: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    use std::path::{Component, PathBuf};
    enum Step {
        Root,
        Up,
        Name(std::ffi::OsString),
    }
    fn steps(p: &std::path::Path) -> Vec<Step> {
        p.components()
            .filter_map(|c| match c {
                Component::RootDir => Some(Step::Root),
                Component::ParentDir => Some(Step::Up),
                Component::Normal(n) => Some(Step::Name(n.to_owned())),
                Component::CurDir | Component::Prefix(_) => None,
            })
            .collect()
    }
    let me = crate::sys::euid();
    let mut todo: std::collections::VecDeque<Step> = steps(p).into();
    // Where the walk is: always a real directory reached without a link,
    // so canonical, as STOP is.
    let mut cur = PathBuf::from("/");
    // As the kernel's limit on links in one lookup (Linux's 40).
    let mut links_left = 40_u8;
    while let Some(s) = todo.pop_front() {
        let n = match s {
            Step::Root => {
                cur = PathBuf::from("/");
                continue;
            }
            Step::Up => {
                cur.pop();
                continue;
            }
            Step::Name(n) => n,
        };
        // N is looked up in CUR: anyone who may change CUR may swap N.
        if !(stop.starts_with(&cur) && cur != stop) {
            let m = std::fs::symlink_metadata(&cur)?;
            if let Some(why) = ancestor_fault(m.uid(), m.mode(), me) {
                return Err(std::io::Error::other(format!(
                    "a directory above it, {}, is {why}: the headers go only under directories no other user can change (/run or /root, say)",
                    cur.display()
                )));
            }
        }
        let next = cur.join(&n);
        let m = match std::fs::symlink_metadata(&next) {
            Ok(m) => m,
            // The rest is made by bko-holt, under CUR.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if m.file_type().is_symlink() {
            links_left = links_left
                .checked_sub(1)
                .ok_or_else(|| std::io::Error::other("too many symbolic links on its way"))?;
            // A relative target goes on from CUR, an absolute one from /.
            for s in steps(&std::fs::read_link(&next)?).into_iter().rev() {
                todo.push_front(s);
            }
        } else if m.is_dir() {
            cur = next;
        } else {
            // Not a directory: making it, or under it, fails.
            return Ok(());
        }
    }
    Ok(())
}

/// Why a directory above the header files' (owned by UID, its MODE) isn't
/// safe for them, bko-holt's effective user being ME: None when it is.
fn ancestor_fault(uid: u32, mode: u32, me: u32) -> Option<String> {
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
        .at(&["storage", "luks_headers"])
        .and_then(Value::as_array)?
        .iter()
        .find(|h| h.get("device").and_then(Value::as_str) == Some(dev))
}

/// Where load finds a kept header's FILE: in DIR (load's
/// --luks-header-dir), else beside the layout.
pub fn path_at_load(dir: Option<&str>, layout_path: &str, file: &str) -> String {
    let base = match dir {
        Some(d) => d.trim_end_matches('/').to_string(),
        None => match std::path::Path::new(layout_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
        {
            Some(p) if !p.is_empty() => p,
            _ => ".".to_string(),
        },
    };
    format!("{base}/{file}")
}

/// Whether the file at P starts with LUKS's magic (`LUKS\xba\xbe`, either
/// version's).
fn luks_magic(p: &std::path::Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 6];
    std::fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == *b"LUKS\xba\xbe"
}

/// The content (as the dump's, probe/luks.rs) of the LUKS2 header in the
/// backup file at PATH, for a dump that couldn't read the device's own: of
/// the copy luksHeaderRestore takes (libcryptsetup's `LUKS2_disk_hdr_read`,
/// tried on 2.7.5 case by case, 2026-12-22).  That is the newer of the two
/// that are whole and have every section; on a tie the first.  A second
/// copy is looked for only where a whole first one ends, else at each size
/// a header can have, the first found.  Should two such copies put the data
/// elsewhere, neither is taken: what is cleared before the header goes on
/// depends on it.  UUID is the one the dump has.  Err: why it can't be
/// read.  PATH is `check_file`'s, already found to be the header the dump
/// kept.
pub(crate) fn read_kept(path: &str, uuid: Option<&str>) -> Result<Value, String> {
    use std::io::Read;
    let mut b = Vec::new();
    // Both copies, of 4 MiB at most each.
    std::fs::File::open(path)
        .and_then(|f| f.take(8 << 20).read_to_end(&mut b))
        .map_err(|e| format!("{path}: {e}"))?;
    // Without the first copy's magic it is no backup file to cryptsetup.
    if !b.starts_with(b"LUKS\xba\xbe") {
        return Err("its file doesn't start as a LUKS header does".into());
    }
    let first = header_copy(&b, 0);
    let second = match first {
        Some(c) => header_copy(&b, c.len()),
        None => (14..=22).find_map(|n| header_copy(&b, 1_usize << n)),
    };
    let offsets = |c: &Value| -> Vec<Option<String>> {
        c.get("segments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|g| g.get_str("offset").map(str::to_string))
            .collect()
    };
    let c = match (first.and_then(copy_content), second.and_then(copy_content)) {
        (Some(x), Some(y)) => {
            if offsets(&x) != offsets(&y) {
                return Err("the two copies of the header in its file put its data at different places".into());
            }
            let seq = |c: &Value| c.get("sequence_id").and_then(Value::as_u64);
            if seq(&y) > seq(&x) { y } else { x }
        }
        (Some(c), None) | (None, Some(c)) => c,
        (None, None) => {
            return Err("neither copy of the header in its file can be read".into());
        }
    };
    if uuid.is_none() || c.get_str("uuid") != uuid {
        return Err("the header in its file has another UUID".into());
    }
    // Where every segment starts is what this is read for.
    let known = |o: &Option<String>| {
        o.as_ref()
            .and_then(|o| o.parse::<u64>().ok())
            .is_some_and(|o| o % 512 == 0)
    };
    if !offsets(&c).iter().all(known) {
        return Err("the header in its file doesn't say where its data starts".into());
    }
    Ok(c)
}

/// The content of the whole COPY of a header (`header_copy`), None when
/// cryptsetup wouldn't take its metadata: not JSON, or a section missing (or
/// no segment, or no digest).
pub(crate) fn copy_content(copy: &[u8]) -> Option<Value> {
    let json = crate::json::parse(&crate::bytes::cstr(copy.get(4096..)?)).ok()?;
    let entries = |k: &str| match json.get(k) {
        Some(Value::Obj(kv)) => Some(kv.len()),
        _ => None,
    };
    for k in ["keyslots", "tokens", "config"] {
        entries(k)?;
    }
    if entries("segments")? == 0 || entries("digests")? == 0 {
        return None;
    }
    let mut img = b"LUKS\xba\xbe".to_vec();
    img.extend_from_slice(copy.get(6..)?);
    img.extend_from_slice(b"SKUL\xba\xbe");
    let c = crate::probe::luks::probe(&crate::bytes::MemSource(img))?.to_json();
    c.get("json_error").is_none().then_some(c)
}

/// The copy of a LUKS2 header at AT of B, its binary header and JSON area,
/// when it is whole: its magic, version, size and own offset, and its
/// SHA-256 (cryptsetup's only choice unless told another) right.
pub(crate) fn header_copy(b: &[u8], at: usize) -> Option<&[u8]> {
    use crate::bytes::{be16, be64, sub};
    let h = b.get(at..)?;
    let magic: &[u8] = if at == 0 { b"LUKS\xba\xbe" } else { b"SKUL\xba\xbe" };
    let size = usize::try_from(be64(h, 8)).ok()?;
    if sub(h, 0, 6) != magic
        || be16(h, 6) != 2
        || !(16 << 10..=4 << 20).contains(&size)
        || (at != 0 && size != at)
        || usize::try_from(be64(h, 256)).ok()? != at
        || crate::bytes::cstr(sub(h, 72, 32)) != "sha256"
    {
        return None;
    }
    let copy = h.get(..size)?;
    // The checksum is of the copy with its own field zero.
    let mut sum = copy.to_vec();
    sum.get_mut(448..512)?.fill(0);
    (crate::bytes::sha256(&sum).as_slice() == sub(copy, 448, 32)).then_some(copy)
}

/// Whether the file at PATH is the header the dump kept (its SHA-256):
/// None when it is, else why not.  Hashed a MiB at a time, never held
/// whole (ext-audit 015); a link at PATH is followed, as ever.  Only a
/// regular file: PATH comes from the dump's `file`, and a device or FIFO
/// (`../../dev/zero`, a link to a disk) reports no size and never ends,
/// so it is refused before it is opened; and no more than `HEADER_MAX`
/// bytes are read whatever happens to the file meanwhile.
pub fn check_file(path: &str, h: &Value) -> Option<String> {
    use std::io::Read;
    let want = h.get("sha256").and_then(Value::as_str).unwrap_or("");
    let p = std::path::Path::new(path);
    let size = |m: &std::fs::Metadata| {
        if !m.is_file() {
            Some(format!("{path}: not a regular file"))
        } else if m.len() > HEADER_MAX {
            Some(format!("{path}: more than {HEADER_MAX} bytes"))
        } else {
            None
        }
    };
    let sha = match std::fs::metadata(p) {
        Err(e) => return Some(format!("{path}: {e}")),
        Ok(m) => {
            if let Some(why) = size(&m) {
                return Some(why);
            }
            std::fs::File::open(p).and_then(|f| {
                let m = f.metadata()?;
                if let Some(why) = size(&m) {
                    return Err(std::io::Error::other(why));
                }
                crate::bytes::sha256_read(&mut f.take(HEADER_MAX))
            })
        }
    };
    match sha {
        Err(e) => Some(format!("{path}: {e}")),
        Ok(s) if s != want => Some(format!(
            "{path} isn't the header the dump kept (its SHA-256 differs)"
        )),
        Ok(_) => None,
    }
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
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The copy load reads is the one luksHeaderRestore writes back: each
    /// case as cryptsetup 2.7.5 took it (files made and restored, 2026-12-22),
    /// but for two that put the data elsewhere, which load refuses.
    #[test]
    fn read_kept_takes_the_copy_cryptsetup_takes() {
        use sample::{copy, json};
        const U: &str = "b93c93b3-cf55-40e1-9972-c5b49656a810";
        let t = crate::testutil::TempDir::new("read-kept");
        let p = t.path().join("h.img");
        // The copies are told apart by their keyslots_size.
        let (one, two) = (json(4 << 20, 1), json(4 << 20, 2));
        let read = |b: &[u8]| {
            std::fs::write(&p, b).unwrap();
            read_kept(p.to_str().unwrap(), Some(U)).map(|c| c.get_str("keyslots_size").unwrap().to_string())
        };
        let pair = |s1: u64, j1: &str, s2: u64, j2: &str| {
            let mut b = copy(U, 0, 16384, s1, j1);
            b.extend(copy(U, 16384, 16384, s2, j2));
            b.resize(1 << 20, 0);
            b
        };
        let ok = |n: &str| Ok(n.to_string());
        assert_eq!(read(&pair(3, &one, 3, &two)), ok("1"));
        assert_eq!(read(&pair(3, &one, 4, &two)), ok("2"));
        assert_eq!(read(&pair(4, &one, 3, &two)), ok("1"));
        // Damaged: the other one, whichever is newer.
        let mut b = pair(9, &one, 3, &two);
        b[5000] ^= 1;
        assert_eq!(read(&b), ok("2"));
        let mut b = pair(3, &one, 9, &two);
        b[16384 + 5000] ^= 1;
        assert_eq!(read(&b), ok("1"));
        // Its checksum right, its metadata none cryptsetup takes.
        let mut unusable = vec![r#"{"keyslots":"#.to_string()];
        for k in ["keyslots", "tokens", "segments", "digests", "config"] {
            unusable.push(one.replacen(&format!("\"{k}\":{{"), &format!("\"x{k}\":{{"), 1));
        }
        for k in ["segments", "digests"] {
            unusable.push(one.replacen(&format!("\"{k}\":{{"), &format!("\"{k}\":{{}},\"x{k}\":{{"), 1));
        }
        for bad in &unusable {
            assert_eq!(read(&pair(9, bad, 3, &two)), ok("2"), "{bad}");
            assert_eq!(read(&pair(3, &two, 9, bad)), ok("2"), "{bad}");
            assert!(read(&pair(3, bad, 3, bad)).unwrap_err().contains("neither copy"));
        }
        // A whole first copy says where the second is: an older, bigger
        // header's left further on isn't it.  Without it, that one is found.
        let mut b = pair(3, &one, 3, &one);
        b[16384..32768].fill(0);
        b[32768..65536].copy_from_slice(&copy(U, 32768, 32768, 99, &two));
        assert_eq!(read(&b), ok("1"));
        b[5000] ^= 1;
        assert_eq!(read(&b), ok("2"));
        // No magic at its start: cryptsetup restores nothing from it.
        let mut b = pair(3, &one, 3, &two);
        b[..6].fill(0);
        assert!(read(&b).unwrap_err().contains("doesn't start as"));
        // Two that put the data elsewhere.
        assert!(read(&pair(3, &one, 4, &json(8 << 20, 2))).unwrap_err().contains("different places"));
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(
            file_name(Some("b93c93b3-cf55-40e1-9972-c5b49656a810"), "vda5"),
            "luks2-header-b93c93b3-cf55-40e1-9972-c5b49656a810.img"
        );
        assert_eq!(file_name(None, "vda5"), "luks2-header-vda5.img");
        assert_eq!(file_name(Some("../x"), "md/x"), "luks2-header-md_x.img");
        // Another container's of the same UUID, or named as if it were.
        let mut used = Vec::new();
        for (uuid, dev, want) in [
            ("aa", "sda3", "luks2-header-aa.img"),
            ("aa-sdc3", "sdb3", "luks2-header-aa-sdc3.img"),
            ("aa", "sdc3", "luks2-header-aa-sdc3-2.img"),
            ("aa", "md/x", "luks2-header-aa-md_x.img"),
            ("bb", "sdd3", "luks2-header-bb.img"),
        ] {
            used.push(unused_name(Some(uuid), dev, &used));
            assert_eq!(used.last().unwrap(), want);
            assert!(crate::luksfetch::file_ok(want));
        }
        assert_eq!(
            path_at_load(None, "/run/x/layout.json", "h.img"),
            "/run/x/h.img"
        );
        assert_eq!(path_at_load(None, "layout.json", "h.img"), "./h.img");
        assert_eq!(
            path_at_load(Some("/h/"), "/run/x/layout.json", "h.img"),
            "/h/h.img"
        );
    }

    /// A runner that writes what `cryptsetup luksHeaderBackup` would: the
    /// device's first BYTES bytes.
    struct Backup {
        root: std::path::PathBuf,
    }
    impl crate::sys::Runner for Backup {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            if prog != "cryptsetup" || args.first() != Some(&"luksHeaderBackup") {
                return None;
            }
            // Never on the source (crate::lukscopy).
            assert!(!cfg!(target_os = "linux") || args[1].starts_with("/proc/"), "{args:?}");
            let dev = std::fs::read(crate::lukscopy::given(&self.root, args[1])).ok()?;
            std::fs::write(
                self.root.join(args[3].trim_start_matches('/')),
                &dev[..dev.len().min(2 * 16384 + 16_744_448).min(dev.len())],
            )
            .ok()?;
            Some(String::new())
        }
        fn installed(&self, _: &str) -> bool {
            true
        }
    }

    #[test]
    fn captures_luks2_only() {
        let t = Tree::new("luksheader");
        let img = crate::probe::luks::sample::luks2(
            "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a",
            "ubuntu-data-enc",
        );
        t.file("/dev/vda5", &img);
        let c = crate::probe::probe_all(&crate::bytes::MemSource(img.clone()))[0].to_json();
        let disks = vec![
            Obj::new()
                .set("name", "vda")
                .set(
                    "partitions",
                    vec![
                        Obj::new()
                            .set("name", "vda5")
                            .set("path", "/dev/vda5")
                            .set("content", c.clone())
                            .build(),
                    ],
                )
                .build(),
        ];
        // The sample is 1 MiB, short of its keyslots area: refused as not whole.
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        assert!(capture(&sys, &[&disks], &["vda5".into()], &Options::default()).is_empty());
        assert!(
            sys.warnings()[0].contains("aren't a whole LUKS2 header"),
            "{:?}",
            sys.warnings()
        );
        // A header whose keyslots area fits.
        let mut c2 = c.clone();
        if let Value::Obj(o) = &mut c2 {
            for (k, v) in o.iter_mut() {
                if k == "keyslots_size" {
                    *v = Value::from("4096");
                }
            }
        }
        let disks = vec![
            Obj::new()
                .set("name", "vda")
                .set(
                    "partitions",
                    vec![
                        Obj::new()
                            .set("name", "vda5")
                            .set("path", "/dev/vda5")
                            .set("content", c2)
                            .build(),
                    ],
                )
                .build(),
        ];
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        let h = capture(
            &sys,
            &[&disks],
            &[],
            &Options {
                keep: vec!["/dev/vda5".into(), "vdb1".into()],
                dir: Some("/hdr".into()),
            },
        );
        assert_eq!(h.len(), 1, "{:?}", sys.warnings());
        assert_eq!(
            h[0].get("file").and_then(Value::as_str),
            Some("luks2-header-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a.img")
        );
        assert_eq!(
            h[0].get("written_to").and_then(Value::as_str),
            Some("/hdr/luks2-header-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a.img")
        );
        let b = std::fs::read(t.p("/hdr/luks2-header-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a.img"))
            .unwrap();
        assert_eq!(
            h[0].get("sha256").and_then(Value::as_str),
            Some(crate::bytes::sha256_hex(&b).as_str())
        );
        assert!(
            sys.warnings()
                .iter()
                .any(|w| w.contains("--keep-luks-header vdb1: no LUKS container")),
            "{:?}",
            sys.warnings()
        );
        let path = t
            .p("/hdr/luks2-header-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a.img")
            .to_string_lossy()
            .into_owned();
        assert_eq!(check_file(&path, &h[0]), None);
        std::fs::write(&path, b"x").unwrap();
        assert!(
            check_file(&path, &h[0])
                .unwrap()
                .contains("SHA-256 differs")
        );
        // Unprivileged, or a failing cryptsetup: said, nothing kept.
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(capture(&sys, &[&disks], &["vda5".into()], &Options::default()).is_empty());
        assert!(
            sys.warnings()[0].contains("luksHeaderBackup /dev/vda5` failed"),
            "{:?}",
            sys.warnings()
        );
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        assert!(capture(&sys, &[&disks], &["vda5".into()], &Options::default()).is_empty());
        assert!(
            sys.warnings()[0].contains("not running as root"),
            "{:?}",
            sys.warnings()
        );
        // A running Puppy keeps /run in its save layer: nothing is written
        // to the default directory there, only to one given.
        t.file(crate::puppy::PUPSTATE, "PUPMODE=12\n");
        let _ = std::fs::remove_dir_all(t.p("/run"));
        let backup = || {
            Sys::new(
                t.root(),
                Box::new(Backup {
                    root: t.root().to_path_buf(),
                }),
                true,
            )
        };
        let sys = backup();
        assert!(capture(&sys, &[&disks], &["vda5".into()], &Options::default()).is_empty());
        assert!(
            sys.warnings()[0].contains("running Puppy Linux") && sys.warnings()[0].contains("--luks-header-dir"),
            "{:?}",
            sys.warnings()
        );
        assert!(!t.p(DEFAULT_DIR).exists());
        let sys = backup();
        let opts = Options {
            keep: vec![],
            dir: Some("/hdr-puppy".into()),
        };
        assert_eq!(capture(&sys, &[&disks], &["vda5".into()], &opts).len(), 1, "{:?}", sys.warnings());
        // EasyOS (its easy.sfs has a PUPSTATE too) is said as itself.
        t.file(crate::easyos::DISTRO_SPECS, crate::easyos::tests::SPECS);
        let sys = backup();
        assert!(capture(&sys, &[&disks], &["vda5".into()], &Options::default()).is_empty());
        assert!(
            sys.warnings()[0].contains("running EasyOS") && sys.warnings()[0].contains("--luks-header-dir"),
            "{:?}",
            sys.warnings()
        );
    }

    /// `--keep-luks-header all`: every LUKS2 container's header, a LUKS1
    /// one left to load without a word (a stick backup's, D4).
    #[test]
    fn keep_all_takes_every_luks2_header() {
        let t = Tree::new("luksheader-all");
        let img = crate::probe::luks::sample::luks2(
            "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a",
            "ubuntu-data-enc",
        );
        t.file("/dev/vda5", &img);
        let mut c2 = crate::probe::probe_all(&crate::bytes::MemSource(img.clone()))[0].to_json();
        if let Value::Obj(o) = &mut c2 {
            for (k, v) in o.iter_mut() {
                if k == "keyslots_size" {
                    *v = Value::from("4096");
                }
            }
        }
        let mut c1 = c2.clone();
        if let Value::Obj(o) = &mut c1 {
            for (k, v) in o.iter_mut() {
                if k == "version" {
                    *v = Value::from("1");
                }
                if k == "uuid" {
                    *v = Value::from("11111111-2222-4333-8444-555555555555");
                }
            }
        }
        let part = |name: &str, c: &Value| {
            Obj::new()
                .set("name", name)
                .set("path", format!("/dev/{name}"))
                .set("content", c.clone())
                .build()
        };
        let disks = vec![
            Obj::new()
                .set("name", "vda")
                .set("partitions", vec![part("vda5", &c2), part("vda6", &c1)])
                .build(),
        ];
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        let h = capture(
            &sys,
            &[&disks],
            &[],
            &Options {
                keep: vec![ALL.into()],
                dir: Some("/hdr".into()),
            },
        );
        assert_eq!(h.len(), 1, "{:?}", sys.warnings());
        assert_eq!(h[0].get("device").and_then(Value::as_str), Some("vda5"));
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
        // Named, a LUKS1 container is said.
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        let h = capture(
            &sys,
            &[&disks],
            &[],
            &Options {
                keep: vec![ALL.into(), "vda6".into()],
                dir: Some("/hdr".into()),
            },
        );
        assert_eq!(h.len(), 1);
        assert!(sys.warnings().iter().any(|w| w.contains("vda6: its LUKS header is LUKS1")));
    }

    /// `--keep-luks-header all` with a cloned disk attached, its container
    /// of the same UUID: each header has a file of its own, the first one's
    /// name as ever, and one that can't be saved leaves the others' alone.
    #[test]
    fn keep_all_gives_a_clones_header_its_own_file() {
        const U: &str = "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
        let t = Tree::new("luksheader-clones");
        let disk = |name: &str| {
            let part = format!("{name}3");
            let img = crate::probe::luks::sample::luks2(U, name);
            t.file(&format!("/dev/{part}"), &img);
            let mut c = crate::probe::probe_all(&crate::bytes::MemSource(img))[0].to_json();
            *c.get_mut("keyslots_size").unwrap() = Value::from("4096");
            let p = Obj::new()
                .set("name", part.as_str())
                .set("path", format!("/dev/{part}"))
                .set("content", c);
            Obj::new()
                .set("name", name)
                .set("partitions", vec![p.build()])
                .build()
        };
        let disks = [disk("sda"), disk("sdb"), disk("sdc")];
        let opts = Options {
            keep: vec![ALL.into()],
            dir: Some("/hdr".into()),
        };
        let mut want = vec![
            format!("sda3 luks2-header-{U}.img"),
            format!("sdb3 luks2-header-{U}-sdb3.img"),
            format!("sdc3 luks2-header-{U}-sdc3.img"),
        ];
        for lost in [false, true] {
            if lost {
                std::fs::remove_file(t.p("/dev/sdb3")).unwrap();
                want.remove(1);
            }
            let root = t.root().to_path_buf();
            let sys = Sys::new(t.root(), Box::new(Backup { root }), true);
            let kept = capture(&sys, &[&disks], &[], &opts);
            let said = sys.warnings();
            assert_eq!(said.len(), usize::from(lost), "{said:?}");
            assert!(said.iter().all(|w| w.starts_with("sdb3: ")), "{said:?}");
            for h in &kept {
                let file = t.p(h.get_str("written_to").unwrap());
                assert_eq!(check_file(file.to_str().unwrap(), h), None);
            }
            let l = Obj::new().set("storage", Obj::new().set("luks_headers", kept));
            let got: Vec<String> = crate::luksfetch::entries(&l.build())
                .unwrap()
                .iter()
                .map(|e| format!("{} {}", e.device, e.file))
                .collect();
            assert_eq!(got, want);
        }
    }

    /// A --luks-header-dir that is a link, or another user's directory:
    /// said, nothing chmodded, no header (ext-audit 004).
    #[test]
    fn header_dir_must_be_our_own() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("luksheader-dir");
        let img = crate::probe::luks::sample::luks2(
            "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a",
            "ubuntu-data-enc",
        );
        t.file("/dev/vda5", &img);
        let c = crate::probe::probe_all(&crate::bytes::MemSource(img.clone()))[0].to_json();
        let disks = vec![
            Obj::new()
                .set("name", "vda")
                .set(
                    "partitions",
                    vec![
                        Obj::new()
                            .set("name", "vda5")
                            .set("path", "/dev/vda5")
                            .set("content", c)
                            .build(),
                    ],
                )
                .build(),
        ];
        let real = t.p("/real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&real, t.p("/hdrlink")).unwrap();
        let link = "not a directory (a symbolic link is refused)".to_string();
        let name = "its last part isn't a directory's name (/, . or ..)".to_string();
        let mut dirs = vec![
            ("/hdrlink", link.clone()),
            // A trailing '/' doesn't get a link past the lstat.
            ("/hdrlink/", link.clone()),
            ("/hdrlink//", link),
            ("/hdrlink/.", name),
        ];
        if crate::sys::euid() == 0 {
            let other = t.p("/other");
            std::fs::create_dir(&other).unwrap();
            std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::os::unix::fs::chown(&other, Some(65534), Some(65534)).unwrap();
            dirs.push(("/other", "owned by uid 65534, not bko-holt's 0".to_string()));
        } else {
            eprintln!("header_dir_must_be_our_own: not root, another user's directory not tried");
        }
        for (d, why) in dirs {
            let sys = Sys::new(
                t.root(),
                Box::new(Backup {
                    root: t.root().to_path_buf(),
                }),
                true,
            );
            let opts = Options {
                keep: vec!["vda5".into()],
                dir: Some(d.into()),
            };
            assert!(capture(&sys, &[&disks], &[], &opts).is_empty(), "{d}");
            assert_eq!(
                sys.warnings(),
                [format!(
                    "vda5: can't make {d} for its LUKS2 header ({why}): load can't keep it"
                )],
                "{d}"
            );
            let target = std::fs::canonicalize(t.p(d)).unwrap();
            assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "{d}");
            assert_eq!(
                std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o755,
                "{d}"
            );
        }
    }

    /// A disk vda whose vda5 is the 1 MiB LUKS2 sample, in T's /dev.
    fn vda5_disks(t: &Tree) -> Vec<Value> {
        let img = crate::probe::luks::sample::luks2(
            "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a",
            "ubuntu-data-enc",
        );
        t.file("/dev/vda5", &img);
        let c = crate::probe::probe_all(&crate::bytes::MemSource(img))[0].to_json();
        vec![
            Obj::new()
                .set("name", "vda")
                .set(
                    "partitions",
                    vec![
                        Obj::new()
                            .set("name", "vda5")
                            .set("path", "/dev/vda5")
                            .set("content", c)
                            .build(),
                    ],
                )
                .build(),
        ]
    }

    /// The directories above --luks-header-dir, as sshd's `StrictModes` asks
    /// (the user's decision, 2026-12-06): a sticky one (even /tmp), one
    /// its group or others may write, or (as root) another user's, on the
    /// way to it, a link's target's included, is named and refused
    /// before anything is made; nothing is made under it.
    #[test]
    fn header_dir_ancestors_strict_modes() {
        use std::os::unix::fs::PermissionsExt;
        let sticky = "sticky (mode 1777: anyone may make a name there, as in /tmp)";
        let gw = "writable by its group or others (mode 0775)";
        let ow = "writable by its group or others (mode 0757)";
        let s1755 = "sticky (mode 1755: anyone may make a name there, as in /tmp)";
        let nobody = "owned by uid 65534, neither root nor bko-holt's 1000";
        for (uid, mode, me, why) in [
            (0, 0o40755, 1000, None),
            (1000, 0o40700, 1000, None),
            (0, 0o41777, 1000, Some(sticky)),
            (0, 0o41755, 0, Some(s1755)),
            (65534, 0o40755, 1000, Some(nobody)),
            (1000, 0o40775, 1000, Some(gw)),
            (0, 0o40757, 1000, Some(ow)),
        ] {
            let got = ancestor_fault(uid, mode, me);
            assert_eq!(got.as_deref(), why, "{uid} {mode:o}");
        }
        let t = Tree::new("luksheader-ancestors");
        let disks = vda5_disks(&t);
        let new_sys = || {
            Sys::new(
                t.root(),
                Box::new(Backup {
                    root: t.root().to_path_buf(),
                }),
                true,
            )
        };
        let mode = |d: &str, m: u32| {
            std::fs::create_dir_all(t.p(d)).unwrap();
            std::fs::set_permissions(t.p(d), std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode("/sticky", 0o1777);
        mode("/gw", 0o775);
        mode("/ow", 0o757);
        mode("/ow/deep", 0o700);
        std::os::unix::fs::symlink(t.p("/sticky"), t.p("/via")).unwrap();
        let real = |d: &str| std::fs::canonicalize(t.p(d)).unwrap().display().to_string();
        let mut dirs = vec![
            ("/sticky/hdr", real("/sticky"), sticky.to_string()),
            ("/sticky/a/b/hdr", real("/sticky"), sticky.to_string()),
            // Through a link: its target's directories.
            ("/via/hdr", real("/sticky"), sticky.to_string()),
            ("/gw/hdr", real("/gw"), gw.to_string()),
            ("/ow/deep/hdr", real("/ow"), ow.to_string()),
        ];
        if crate::sys::euid() == 0 {
            mode("/other", 0o755);
            std::os::unix::fs::chown(t.p("/other"), Some(65534), Some(65534)).unwrap();
            dirs.push((
                "/other/hdr",
                real("/other"),
                "owned by uid 65534, neither root nor bko-holt's 0".to_string(),
            ));
        } else {
            eprintln!(
                "header_dir_ancestors_strict_modes: not root, another user's directory not tried"
            );
        }
        for (d, at, why) in dirs {
            let sys = new_sys();
            let opts = Options {
                keep: vec!["vda5".into()],
                dir: Some(d.into()),
            };
            assert!(capture(&sys, &[&disks], &[], &opts).is_empty(), "{d}");
            assert_eq!(
                sys.warnings(),
                [format!(
                    "vda5: can't make {d} for its LUKS2 header (a directory above it, {at}, is {why}: the headers go only under directories no other user can change (/run or /root, say)): load can't keep it"
                )],
                "{d}"
            );
            assert!(std::fs::symlink_metadata(t.p(d)).is_err(), "{d}: made");
        }
        // The same directory made safe: the header directory is made there
        // (the 1 MiB sample is then refused as not whole, as in
        // `captures_luks2_only`).
        mode("/gw", 0o755);
        let sys = new_sys();
        let opts = Options {
            keep: vec!["vda5".into()],
            dir: Some("/gw/hdr".into()),
        };
        assert!(capture(&sys, &[&disks], &[], &opts).is_empty());
        assert!(
            sys.warnings().len() == 1 && sys.warnings()[0].contains("aren't a whole LUKS2 header"),
            "{:?}",
            sys.warnings()
        );
        assert_eq!(
            std::fs::symlink_metadata(t.p("/gw/hdr"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );
    }

    /// A link on the way to --luks-header-dir is judged where it sits too,
    /// not only by its target's directories: a link in a sticky directory
    /// (anyone's, swappable after the check) is refused though it points
    /// to a safe one, `..` after a link goes up from its target, and a
    /// link in a safe directory to a safe one is followed (ext-audit 004,
    /// the user's decision of 2026-12-06).
    #[test]
    fn header_dir_links_judged_where_they_sit() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("luksheader-ancestor-links");
        let mode = |d: &str, m: u32| {
            std::fs::create_dir_all(t.p(d)).unwrap();
            std::fs::set_permissions(t.p(d), std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode("/safe", 0o755);
        mode("/safe/in", 0o700);
        mode("/sticky", 0o1777);
        let real = |d: &str| std::fs::canonicalize(t.p(d)).unwrap().display().to_string();
        let link =
            |to: &std::path::Path, at: &str| std::os::unix::fs::symlink(to, t.p(at)).unwrap();
        link(&t.p("/safe"), "/sticky/x");
        link(std::path::Path::new("../sticky"), "/safe/up");
        link(std::path::Path::new("in/../../sticky/x"), "/safe/round");
        link(std::path::Path::new("in"), "/safe/ok");
        link(std::path::Path::new("loop"), "/safe/loop");
        let stop = std::fs::canonicalize(t.root()).unwrap();
        let sticky = format!(
            "a directory above it, {}, is sticky (mode 1777: anyone may make a name there, as in /tmp): the headers go only under directories no other user can change (/run or /root, say)",
            real("/sticky")
        );
        for d in [
            "/sticky/x/hdr",
            "/sticky/x/in/hdr",
            "/safe/up/hdr",
            "/safe/round/hdr",
        ] {
            let got = safe_ancestors(&t.p(d), &stop).map_err(|e| e.to_string());
            assert_eq!(got, Err(sticky.clone()), "{d}");
        }
        for d in [
            "/safe/ok/hdr",
            "/safe/ok/a/b/hdr",
            "/safe/in/../in/hdr",
            "/safe/ok",
        ] {
            let got = safe_ancestors(&t.p(d), &stop).map_err(|e| e.to_string());
            assert_eq!(got, Ok(()), "{d}");
        }
        assert!(safe_ancestors(&t.p("/safe/loop/hdr"), &stop).is_err());
        // Through capture: refused, and nothing made at the link's target.
        let disks = vda5_disks(&t);
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        let opts = Options {
            keep: vec!["vda5".into()],
            dir: Some("/sticky/x/hdr".into()),
        };
        assert!(capture(&sys, &[&disks], &[], &opts).is_empty());
        assert_eq!(
            sys.warnings(),
            [format!(
                "vda5: can't make /sticky/x/hdr for its LUKS2 header ({sticky}): load can't keep it"
            )]
        );
        assert!(std::fs::symlink_metadata(t.p("/safe/hdr")).is_err());
    }

    /// A header past `sha256_file`'s MiB reads is kept with its size and
    /// SHA-256 as cryptsetup wrote it, never read whole; load's check
    /// hashes it the same way, follows a link to it, and tells it from an
    /// empty, a cut-short or a missing file (ext-audit 015).
    #[test]
    fn big_headers_are_streamed() {
        let t = Tree::new("luksheader-big");
        let mut img = crate::probe::luks::sample::luks2(
            "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a",
            "ubuntu-data-enc",
        );
        img.resize((3 << 20) + 7, 0x5a);
        t.file("/dev/vda5", &img);
        let mut c = crate::probe::probe_all(&crate::bytes::MemSource(img.clone()))[0].to_json();
        let hs = c
            .get("header_size")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .unwrap();
        let keyslots = img.len() as u64 - 2 * hs;
        if let Value::Obj(o) = &mut c {
            for (k, v) in o.iter_mut() {
                if k == "keyslots_size" {
                    *v = Value::from(keyslots.to_string());
                }
            }
        }
        let disks = vec![
            Obj::new()
                .set("name", "vda")
                .set(
                    "partitions",
                    vec![
                        Obj::new()
                            .set("name", "vda5")
                            .set("path", "/dev/vda5")
                            .set("content", c)
                            .build(),
                    ],
                )
                .build(),
        ];
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        let opts = Options {
            keep: vec!["vda5".into()],
            dir: Some("/hdr".into()),
        };
        let h = capture(&sys, &[&disks], &[], &opts);
        assert_eq!(h.len(), 1, "{:?}", sys.warnings());
        assert_eq!(
            h[0].get("bytes").and_then(Value::as_u64),
            Some(img.len() as u64)
        );
        assert_eq!(
            h[0].get("sha256").and_then(Value::as_str),
            Some(crate::bytes::sha256_hex(&img).as_str())
        );
        let path = t
            .p("/hdr/luks2-header-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a.img")
            .to_string_lossy()
            .into_owned();
        assert_eq!(check_file(&path, &h[0]), None);
        let link = t.p("/link.img").to_string_lossy().into_owned();
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(check_file(&link, &h[0]), None);
        let short = t.p("/short.img").to_string_lossy().into_owned();
        std::fs::write(&short, &img[..img.len() - 1]).unwrap();
        let empty = t.p("/empty.img").to_string_lossy().into_owned();
        std::fs::write(&empty, b"").unwrap();
        for f in [&short, &empty] {
            assert!(
                check_file(f, &h[0]).unwrap().contains("SHA-256 differs"),
                "{f}"
            );
        }
        let missing = t.p("/missing.img").to_string_lossy().into_owned();
        assert!(
            check_file(&missing, &h[0])
                .unwrap()
                .starts_with(&format!("{missing}: "))
        );
        // Not LUKS's magic at the start, though long enough: not kept.
        let mut not = img.clone();
        not[0] = b'X';
        t.file("/dev/vda5", &not);
        let sys = Sys::new(
            t.root(),
            Box::new(Backup {
                root: t.root().to_path_buf(),
            }),
            true,
        );
        assert!(capture(&sys, &[&disks], &[], &opts).is_empty());
        assert!(
            sys.warnings()[0].contains(&format!(
                "wrote {} bytes that aren't a whole LUKS2 header",
                img.len()
            )),
            "{:?}",
            sys.warnings()
        );
        assert!(!std::path::Path::new(&path).exists());
    }

    /// A device or FIFO (the dump's `file` as `../../dev/zero`, or a link
    /// to one) or a directory: refused before it is read, so plan building
    /// never hangs on it or reads a disk (ext-audit 015).
    #[test]
    fn check_file_reads_regular_files_only() {
        let t = Tree::new("luksheader-notfile");
        let h = crate::json::parse(r#"{"sha256": "00"}"#).unwrap();
        let fifo = t.p("/fifo.img").to_string_lossy().into_owned();
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let zero = t.p("/zero.img").to_string_lossy().into_owned();
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        let dir = t.p("/hdr").to_string_lossy().into_owned();
        std::fs::create_dir_all(&dir).unwrap();
        for f in [&fifo, &zero, &"/dev/zero".to_string(), &dir] {
            assert_eq!(
                check_file(f, &h),
                Some(format!("{f}: not a regular file")),
                "{f}"
            );
        }
        // A regular file still gets as far as its hash.
        let file = t.p("/h.img").to_string_lossy().into_owned();
        std::fs::write(&file, b"x").unwrap();
        assert!(check_file(&file, &h).unwrap().contains("SHA-256 differs"));
    }
}
