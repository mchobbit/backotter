//! `bko-holt stick --boot-default ID [--boot-timeout N]` and `bko-holt
//! stick --boot-default none` (docs/design/boot-menu.md, "Headless boxes"
//! item 2, step B4): the stick's own boot default, for a box reached only
//! over the network.
//!
//! The Linux image's GRUB menu waits for a key; before it, GRUB loads
//! `bko_default` and `bko_timeout` from `backotter/boot.env` on the config
//! partition, and takes the default only when it is one of the harmless
//! entries (`BOOT_DEFAULTS`, the same list as make-img.sh's `regexp`), or
//! one of their paths in the older menus, which the menu takes as the same
//! entries: `BOOT_ALIASES`, the menu before Other Options (boot-menu.md's
//! "Other Options and the low-RAM entries"), and `LR3_PATHS`, the one with
//! Advanced inside Other Options ("Automatic low-RAM mode").
//!
//! This writes that file, as GRUB's 1024-byte environment block, or removes
//! it.  Only those two names ever go in the file, and only an id of the
//! lists (`parse_choice` sees to it), so the file can make a stick boot
//! nothing that writes a disk.  What else it held, a `bko_menu` set by hand
//! (boot-menu.md), is lost.
//!
//! The partition is found as `stick --json` finds it (the disk this system
//! was started from, held to the two-stick guard) and checked to be the
//! image's own (its size, FAT serial and label, and `backotter/` on it)
//! off its device before it is mounted.  The copy in RAM never stands in:
//! a stick that isn't there can't be written.
//!
//! It is mounted as the backup tool mounts it to write system.json
//! (stick-config.md, "How it writes": `flush,nosuid,nodev,noexec`) under
//! `RUN_DIR`; the file is written as `boot.env.new`, synced, renamed into
//! place and the directory synced; then the partition is unmounted,
//! mounted again read-only, and the file read back (gone, for `none`).
//!
//! A default is refused on a stick whose image doesn't read the file
//! (`image_reads_boot_env`): an image from before the boot menu has a menu
//! that never looks at it, and the stick would wait for a key after this
//! said it boots by itself.  The id is written as given: a `BOOT_ALIASES`
//! path boots on every menu that reads the file, an `LR3_PATHS` one on a
//! menu from Other Options on, a `BOOT_DEFAULTS` one only on the newest;
//! so a path is refused on a stick whose menu, on /cdrom, is older than it
//! (the refusal names the `BOOT_ALIASES` path to give instead).  `none` is
//! never refused for its menu: removing a file no menu reads harms nothing.
//!
//! Linux only: the other platforms' images have their own loaders and
//! menus.

use super::{
    DIR, Located, Marker, NotOk, check_identity, locate_linux, not_ok, read_marker,
    two_sticks_linux,
};
use crate::bytes::OffsetSource;
use crate::fatfs::Volume;
use crate::json::{Obj, Value};
use crate::load::jsonout::{self, ErrorCode};
use crate::sys::{RUN_DIR, RoMountWords, Sys};

/// The entries a stick may boot by itself, by their GRUB id paths
/// (boot-menu.md, "Headless boxes" item 2, and "Automatic low-RAM mode"):
/// the menu that writes nothing without a person, on the screen, with safe
/// graphics, on the serial line, and from RAM with or without it, in Other
/// Options (since the user removed the low-RAM entries, 2026-12-15, it
/// holds Advanced's entries itself).  make-img.sh's grub.cfg checks
/// `bko_default` against the same five.
pub const BOOT_DEFAULTS: &[&str] = &[
    "other>bko-rescue",
    "other>bko-rescue-nomodeset",
    "other>bko-rescue-serial",
    "other>bko-rescue-toram",
    "other>bko-rescue-toram-serial",
];

/// The same five entries' paths in the menu before Other Options (B2's,
/// Advanced at the top and Something else in it), in `BOOT_DEFAULTS`'s
/// order: taken too, as aliases.  make-img.sh's grub.cfg makes each the
/// entry's new path, and the menus from before Other Options take only
/// these, so a stick given one boots it whichever menu its image has.
pub const BOOT_ALIASES: &[&str] = &[
    "advanced>bko-rescue",
    "advanced>bko-rescue-nomodeset",
    "advanced>more>bko-rescue-serial",
    "advanced>more>bko-rescue-toram",
    "advanced>more>bko-rescue-toram-serial",
];

/// The same five entries' paths in the menu from Other Options (LR3) to
/// the automatic low-RAM mode, Advanced inside Other Options, in
/// `BOOT_DEFAULTS`'s order: taken too, as aliases.  That menu takes these
/// and `BOOT_ALIASES`; the newest takes all three lists.
pub const LR3_PATHS: &[&str] = &[
    "other>advanced>bko-rescue",
    "other>advanced>bko-rescue-nomodeset",
    "other>advanced>bko-rescue-serial",
    "other>advanced>bko-rescue-toram",
    "other>advanced>bko-rescue-toram-serial",
];

/// The `BOOT_ALIASES` path of ID, a path of `BOOT_DEFAULTS` or
/// `LR3_PATHS` (the one every menu that reads the file takes), or None
/// for an id that isn't one of them.
pub fn alias_of(id: &str) -> Option<&'static str> {
    let place_in = |paths: &[&str]| paths.iter().position(|p| *p == id);
    let i = place_in(BOOT_DEFAULTS).or_else(|| place_in(LR3_PATHS))?;
    BOOT_ALIASES.get(i).copied()
}

/// `--boot-default`'s word for "remove the file".
pub const NONE: &str = "none";

/// The menu's wait before the default boots when `--boot-timeout` isn't
/// given: today's 10 s.  Always written, so the default boots whatever
/// the image's own timeout is (a release image's waits for a key).
pub const TIMEOUT_DEFAULT: u32 = 10;

/// The longest wait taken, in seconds (an hour).  The shortest is 1: the
/// menu always shows, so a person at the screen can still pick another.
pub const TIMEOUT_MAX: u32 = 3600;

/// What to do with `BOOT_ENV`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootChoice {
    /// Write it: boot ID after TIMEOUT seconds.
    Default { id: String, timeout: u32 },
    /// Remove it: the menu waits for a key again.
    None,
}

/// `--boot-default ID` and `--boot-timeout N` (when given) as a choice.
///
/// # Errors
///
/// The `bad_args` line: an id not in `BOOT_DEFAULTS`, `BOOT_ALIASES` nor
/// `LR3_PATHS` (nor `none`), a timeout that isn't a whole number from 1 to
/// `TIMEOUT_MAX`, or a timeout with `none`.
pub fn parse_choice(id: &str, timeout: Option<&str>) -> Result<BootChoice, String> {
    // autorewritten
    if id == NONE {
        if timeout.is_some() {
            return Err("bko-holt stick: --boot-timeout goes with an entry to boot, not with --boot-default none".into());
        }
        return Ok(BootChoice::None);
    }
    let known = [BOOT_DEFAULTS, BOOT_ALIASES, LR3_PATHS]
        .iter()
        .any(|paths| paths.contains(&id));
    if !known {
        return Err(format!(
            "bko-holt stick: --boot-default {id:?} isn't an entry a stick may boot by itself: one of {} (or their paths in the older menus, {}, or {}), or none",
            BOOT_DEFAULTS.join(", "),
            BOOT_ALIASES.join(", "),
            LR3_PATHS.join(", ")
        ));
    }
    let timeout = match timeout {
        None => TIMEOUT_DEFAULT,
        Some(t) => seconds(t).ok_or_else(|| {
            format!("bko-holt stick: --boot-timeout {t:?} isn't a whole number of seconds from 1 to {TIMEOUT_MAX}")
        })?,
    };
    Ok(BootChoice::Default {
        id: id.to_string(),
        timeout,
    })
}

/// T as a wait the menu may have: digits only (`str::parse` would take
/// "+5" too), from 1 to `TIMEOUT_MAX`.
fn seconds(t: &str) -> Option<u32> {
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().filter(|n| (1..=TIMEOUT_MAX).contains(n))
}

/// The file, on the config partition.
pub const BOOT_ENV: &str = "backotter/boot.env";

/// GRUB's environment block: its size and first line (grub-editenv's).
pub const ENV_BLOCK_BYTES: usize = 1024;
pub const ENV_HEADER: &str = "# GRUB Environment Block\n";

/// The file for ID and TIMEOUT: GRUB's environment block, its header,
/// `bko_default=ID` and `bko_timeout=TIMEOUT` lines, padded with `#` to
/// exactly `ENV_BLOCK_BYTES`.  No value needs GRUB's escapes (`\` and a
/// newline): an id of `BOOT_DEFAULTS`, `BOOT_ALIASES` or `LR3_PATHS`, and digits.
pub fn env_block(id: &str, timeout: u32) -> Vec<u8> {
    let mut block = format!("{ENV_HEADER}bko_default={id}\nbko_timeout={timeout}\n").into_bytes();
    debug_assert!(block.len() <= ENV_BLOCK_BYTES && !id.contains(['\\', '\n']));
    block.resize(ENV_BLOCK_BYTES, b'#');
    block
}

/// What `write_at` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Written,
    Removed,
    NotThere,
}

/// CHOICE carried out in the partition mounted at the real directory AT:
/// what was done, and whether a boot.env was there before.
fn write_at(at: &std::path::Path, choice: &BootChoice) -> Result<(Done, bool), String> {
    // autorewritten
    let dir = at.join(DIR);
    if !dir.is_dir() {
        return Err(format!("{DIR}/ isn't on the mounted partition"));
    }
    let path = at.join(BOOT_ENV);
    let tmp = dir.join("boot.env.new");
    // Not `exists`, which follows a link: one that leads nowhere is there too.
    let was_there = std::fs::symlink_metadata(&path).is_ok();
    // A .new left by a write that stopped part way is never taken.
    let _ = std::fs::remove_file(&tmp);
    let done = match choice {
        BootChoice::Default { id, timeout } => {
            crate::recoverycmd::write_new(&tmp, &env_block(id, *timeout))
                .and_then(|()| std::fs::rename(&tmp, &path))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("{BOOT_ENV} can't be written: {e}")
                })?;
            Done::Written
        }
        BootChoice::None => match std::fs::remove_file(&path) {
            Ok(()) => Done::Removed,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Done::NotThere,
            Err(e) => return Err(format!("{BOOT_ENV} can't be removed: {e}")),
        },
    };
    std::fs::File::open(&dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| format!("{DIR}/ can't be synced: {e}"))?;
    Ok((done, was_there))
}

/// Whether the partition mounted at AT holds what CHOICE wrote: the same
/// bytes, or no file for `none`.
fn read_back(at: &std::path::Path, choice: &BootChoice) -> Result<(), String> {
    // autorewritten
    let found = std::fs::read(at.join(BOOT_ENV));
    match choice {
        BootChoice::Default { id, timeout } => match found {
            Ok(b) if b == env_block(id, *timeout) => Ok(()),
            Ok(_) => Err(format!(
                "{BOOT_ENV} read back isn't what was written: the stick may be failing"
            )),
            Err(e) => Err(format!("{BOOT_ENV} can't be read back: {e}")),
        },
        // Only "not found" says it is gone: a file that can't be read is there.
        BootChoice::None => match found {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(format!(
                "{BOOT_ENV} is still there after it was removed: the stick may be failing"
            )),
        },
    }
}

/// The start of make-img.sh's `regexp` of the harmless ids, in the newest
/// menu: a menu with it takes `BOOT_DEFAULTS`' paths (and the older ones).
pub const NEW_PATHS_REGEXP: &str = "if regexp '^other>(bko-rescue|";

/// The same in a menu from Other Options (LR3) to the automatic low-RAM
/// mode: a menu with it takes `LR3_PATHS` (and `BOOT_ALIASES`).
pub const LR3_PATHS_REGEXP: &str = "if regexp '^other>advanced>(";

/// The api feature an image's marker lists in `holt_features` when its
/// bko-holt has `stick --boot-default` (boot-menu.md's B4).
pub const BOOT_FEATURE: &str = "stick_boot_default";

/// The stick's own GRUB menu, on the ISO 9660 casper mounted at /cdrom:
/// the one GRUB shows under BIOS and, through the EFI partition's grub.cfg
/// that sources it, under UEFI (make-img.sh).
pub const GRUB_CFG: &str = "/cdrom/boot/grub/grub.cfg";

/// The Linux stick's partition LOC is the image's config partition: the
/// marker M's size, FAT serial and label, and `backotter/` on it, read off
/// its device as `stick --json` reads it.
fn check_partition(sys: &Sys, m: &Marker, loc: &Located) -> Result<(), NotOk> {
    // autorewritten
    let (src, start) = loc.open(sys, None).ok_or_else(|| {
        not_ok(
            "unreadable",
            format!("{} can't be opened for reading", loc.disk.path),
        )
    })?;
    let damaged = |why: String| not_ok("damaged", why);
    let name = format!("partition {} of {}", m.number, loc.node);

    let want = m.sectors.saturating_mul(512);
    if loc.size != want {
        return Err(damaged(format!(
            "{name} is {} bytes, and the image made it {want}: the stick was repartitioned after it was written",
            loc.size
        )));
    }
    let part = OffsetSource {
        inner: &src,
        start,
        len: loc.size,
    };
    let vol = Volume::open(&part).map_err(|e| {
        damaged(format!(
            "{name} isn't a FAT file system this can read ({e}): reformatted, or damaged"
        ))
    })?;
    check_identity(&vol, m).map_err(|e| {
        damaged(format!(
            "{name}: {e}: it was reformatted after the stick was written"
        ))
    })?;
    match vol.find(DIR) {
        Ok(Some(e)) if e.dir => Ok(()),
        Ok(_) => Err(damaged(format!("{name} has no {DIR}/"))),
        Err(e) => Err(damaged(format!("{DIR}/ can't be read: {e}"))),
    }
}

/// Whether the image of the stick whose marker is M has a boot menu that
/// reads `BOOT_ENV` and takes ID there, or why not (the refusal's words).
///
/// The menu itself says, when /cdrom has it (`menu_takes`).  This is the
/// proof: it is what GRUB runs, whatever bko-holt the image carries; the
/// marker only says which bko-holt that is, so it is the second-best word
/// (`marker_says_menu_reads`), for when /cdrom has no menu: run from RAM
/// (toram), casper's copy in RAM holds only `casper/*.squashfs` and
/// `.disk/` (rescue-ram.md, R3b), and bko-holt has no ISO 9660 reader to
/// look on the stick itself.
///
/// The marker doesn't say which menu the image has, so run from RAM a path
/// of `BOOT_DEFAULTS` or `LR3_PATHS` is taken on the feature alone: on an
/// image whose menu is older than the path, it would be ignored at boot
/// (its `BOOT_ALIASES` path would not).
fn image_reads_boot_env(sys: &Sys, m: &Marker, id: &str) -> Result<(), String> {
    match sys.read(GRUB_CFG) {
        Some(menu) => menu_takes(&menu, id),
        None => marker_says_menu_reads(m),
    }
}

/// What to do about each refusal below.
const NEWER_IMAGE: &str = "write a newer image to the stick (docs/design/boot-menu.md)";

/// Whether MENU, the text of `GRUB_CFG`, reads `BOOT_ENV` and takes ID.
///
/// It reads the file when a line runs `load_env` on `backotter/boot.env`
/// (make-img.sh's `BOOT_ENV_CFG`, since f8bba166).  It takes a
/// `BOOT_ALIASES` path whenever it reads the file, an `LR3_PATHS` one only
/// with a regexp naming them or the newest (`LR3_PATHS_REGEXP`,
/// `NEW_PATHS_REGEXP`), and a path of `BOOT_DEFAULTS` only with the newest;
/// for an older menu the refusal names the `BOOT_ALIASES` path to give
/// instead.
fn menu_takes(menu: &str, id: &str) -> Result<(), String> {
    // autorewritten
    let mut lines = menu.lines().map(str::trim_start);
    if !lines.any(|l| l.starts_with("load_env ") && l.contains("/backotter/boot.env")) {
        return Err(format!(
            "this stick's boot menu ({GRUB_CFG}) doesn't read {BOOT_ENV}: its image is from before the boot menu could start an entry by itself, so the stick would still wait for a key; {NEWER_IMAGE}"
        ));
    }
    // None: ID is a `BOOT_ALIASES` path itself (`parse_choice` lets no other
    // id in), which every menu that reads the file takes.
    let Some(alias) = alias_of(id) else {
        return Ok(());
    };
    let has_line = |start: &str| menu.lines().any(|l| l.trim_start().starts_with(start));
    if has_line(NEW_PATHS_REGEXP) {
        return Ok(());
    }
    if !has_line(LR3_PATHS_REGEXP) {
        return Err(format!(
            "this stick's boot menu ({GRUB_CFG}) is from before Other Options and doesn't know {id}, so the stick would still wait for a key; give its path in that menu, {alias}, or {NEWER_IMAGE}"
        ));
    }
    if LR3_PATHS.contains(&id) {
        return Ok(());
    }
    Err(format!(
        "this stick's boot menu ({GRUB_CFG}) has Advanced inside Other Options and doesn't know {id}, so the stick would still wait for a key; give {alias}, which every menu that reads {BOOT_ENV} takes, or {NEWER_IMAGE}"
    ))
}

/// Whether M, the image's marker (which `.disk/` keeps in RAM too), says
/// that its boot menu reads `BOOT_ENV`: `holt_features` lists
/// `BOOT_FEATURE`.
///
/// The marker and the menu come from the same image build, and the feature
/// landed (b02dd483) minutes after the menu began to read the file, so an
/// image whose bko-holt lists it has a menu that reads it.  A marker that
/// names no features is from before both.  Neither the image's version nor
/// its build date says it as well: a version or date says when, not what
/// the menu holds.
fn marker_says_menu_reads(m: &Marker) -> Result<(), String> {
    // autorewritten
    match &m.holt_features {
        Some(features) if features.iter().any(|f| f == BOOT_FEATURE) => Ok(()),
        Some(_) => Err(format!(
            "this stick's image doesn't list {BOOT_FEATURE} among its bko-holt's features (its marker), so its boot menu is from before it read {BOOT_ENV} and the stick would still wait for a key; {NEWER_IMAGE}"
        )),
        None => Err(format!(
            "this stick's image is from before images named their bko-holt's features (its marker names none), and so from before its boot menu read {BOOT_ENV}: the stick would still wait for a key; {NEWER_IMAGE}"
        )),
    }
}

/// A refusal: its code, exit status and line.
pub type Refusal = (ErrorCode, u8, String);

/// The refusal CODE, exit status 1, its line saying WHY.
fn refusal(code: ErrorCode, why: &str) -> Refusal {
    (code, 1, format!("bko-holt stick --boot-default: {why}"))
}

/// The directory the partition is mounted at, under `RUN_DIR`.
pub fn mount_dir() -> String {
    format!("{RUN_DIR}/stick-boot-{}", std::process::id())
}

/// The options of the writing mount (stick-config.md, "How it writes"),
/// and of the read-back's.
pub const RW_OPTIONS: &str = "flush,nosuid,nodev,noexec";
pub const RO_OPTIONS: &str = "ro,nosuid,nodev,noexec";

/// CHOICE carried out on the stick this Linux system was started from:
/// the `bko-holt-stick-boot` document.
///
/// # Errors
///
/// The refusal: not root (`not_root`, exit 2); the config partition not
/// found, or not the image's (`config_not_ok`, exit 1); a default for a
/// stick whose image doesn't read boot.env (`boot_env_unread`, exit 1,
/// nothing mounted); the mount, the write or the read-back failed
/// (`boot_write_failed`, exit 1).
pub fn set(sys: &Sys, choice: &BootChoice) -> Result<Value, Refusal> {
    // autorewritten
    if !sys.privileged {
        return Err((
            ErrorCode::NotRoot,
            2,
            "bko-holt stick --boot-default: it mounts the stick's config partition to write it: run it as root".into(),
        ));
    }
    let (m, loc, dev) = config_partition(sys).map_err(|n| {
        let why = format!(
            "the stick's config partition is {}: {}; nothing was written",
            n.state, n.why
        );
        refusal(ErrorCode::ConfigNotOk, &why)
    })?;
    if let BootChoice::Default { id, .. } = choice {
        image_reads_boot_env(sys, &m, id).map_err(|why| {
            refusal(
                ErrorCode::BootEnvUnread,
                &format!("{why}; nothing was written"),
            )
        })?;
    }
    // The document has the warnings of the write and the read-back only.
    let warned = sys.warnings().len();
    let (done, was) = write_and_check(sys, &dev, choice)
        .map_err(|why| refusal(ErrorCode::BootWriteFailed, &why))?;
    let (id, timeout) = match choice {
        BootChoice::Default { id, timeout } => (Some(id.as_str()), Some(*timeout)),
        BootChoice::None => (None, None),
    };
    let done = match done {
        Done::Written => "written",
        Done::Removed => "removed",
        Done::NotThere => "not_there",
    };
    let boot_disk = Obj::new()
        .set("node", loc.node)
        .set("found_by", loc.found_by)
        .build();
    Ok(jsonout::header("bko-holt-stick-boot")
        .set("boot_disk", boot_disk)
        .set("partition", m.number)
        .set("dev", dev)
        .set("path", BOOT_ENV)
        .set("boot_default", id)
        .set("boot_timeout", timeout)
        .set("done", done)
        .set("replaced", was)
        .set("warnings", warnings_since(sys, warned))
        .build())
}

/// The config partition of the stick this system was started from, checked
/// to be the image's: the image's marker, where the partition is, and its
/// own device.
fn config_partition(sys: &Sys) -> Result<(Marker, Located, String), NotOk> {
    // autorewritten
    let m = read_marker(sys, None)?;
    let loc = locate_linux(sys, &m)?;
    if let Some(two) = two_sticks_linux(sys, &loc) {
        return Err(two);
    }
    check_partition(sys, &m, &loc)?;
    // `locate_linux` always names one.
    let Some(dev) = loc.dev.clone() else {
        return Err(not_ok(
            "unreadable",
            format!(
                "partition {} of {} has no device of its own",
                m.number, loc.node
            ),
        ));
    };
    Ok((m, loc, dev))
}

/// CHOICE carried out on the partition DEV, then looked at through a second,
/// read-only mount: `write_at`'s answer, or what failed.
fn write_and_check(sys: &Sys, dev: &str, choice: &BootChoice) -> Result<(Done, bool), String> {
    // autorewritten
    let at = mount_dir();
    let words = |what: &str| RoMountWords {
        cant_make: format!("{at} can't be made for the {what} mount of {dev}"),
        mount_failed: format!("`mount -t vfat` of {dev} at {at} for the {what} failed"),
        still_mounted: format!("{dev} is still mounted at {at}: `umount {at}`"),
    };
    let warned = sys.warnings().len();
    // A mount that fails says why as a warning, but not where no command
    // runs (`Sys::sysroot`), nor a second time in the same words.
    let mount_error = || {
        warnings_since(sys, warned)
            .pop()
            .unwrap_or_else(|| "the mount failed".into())
    };
    let done = sys
        .with_mount("vfat", RW_OPTIONS, dev, &at, &words("write"), |a| {
            write_at(&sys.p(a), choice)
        })
        .ok_or_else(|| format!("{}; nothing was written", mount_error()))?
        .map_err(|e| format!("{dev}: {e}"))?;
    sys.with_ro_mount("vfat", RO_OPTIONS, dev, &at, &words("read-back"), |a| {
        read_back(&sys.p(a), choice)
    })
    .ok_or_else(|| format!("{}, so what was written wasn't checked", mount_error()))?
    .map_err(|e| format!("{dev}: {e}"))?;
    Ok(done)
}

/// What SYS warned of after its first BEFORE warnings.
fn warnings_since(sys: &Sys, before: usize) -> Vec<String> {
    sys.warnings().into_iter().skip(before).collect()
}

/// The line text mode prints on standard output for DOC, `set`'s.
pub fn text(doc: &Value) -> String {
    // autorewritten
    let dev = doc.get_str("dev").unwrap_or("?");
    match doc.get_str("done") {
        Some("written") => format!(
            "bko-holt stick: the stick now boots {} by itself, {} s after its menu shows ({BOOT_ENV} on {dev}); --boot-default none undoes it",
            doc.get_str("boot_default").unwrap_or("?"),
            doc.get_u64("boot_timeout").unwrap_or(0)
        ),
        Some("removed") => format!(
            "bko-holt stick: {BOOT_ENV} removed from {dev}: the stick's menu waits for a key again"
        ),
        _ => format!(
            "bko-holt stick: {dev} has no {BOOT_ENV}: the stick's menu waits for a key already"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::sample::*;
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    fn default(id: &str, timeout: u32) -> BootChoice {
        BootChoice::Default {
            id: id.into(),
            timeout,
        }
    }

    #[test]
    fn choices() {
        // autoreviewed: original kept
        assert_eq!(
            parse_choice("other>bko-rescue", None),
            Ok(default("other>bko-rescue", TIMEOUT_DEFAULT))
        );
        assert_eq!(
            parse_choice("other>bko-rescue-toram-serial", Some("30")),
            Ok(default("other>bko-rescue-toram-serial", 30))
        );
        // The older menus' paths, aliases: taken, as given.
        assert_eq!(
            parse_choice("advanced>more>bko-rescue-toram-serial", Some("30")),
            Ok(default("advanced>more>bko-rescue-toram-serial", 30))
        );
        assert_eq!(
            parse_choice("other>advanced>bko-rescue-toram-serial", Some("30")),
            Ok(default("other>advanced>bko-rescue-toram-serial", 30))
        );
        assert_eq!(parse_choice("none", None), Ok(BootChoice::None));
        for id in BOOT_DEFAULTS.iter().chain(BOOT_ALIASES).chain(LR3_PATHS) {
            assert!(parse_choice(id, Some("1")).is_ok(), "{id}");
            assert!(parse_choice(id, Some("3600")).is_ok(), "{id}");
        }
        // Anything that writes a disk, a top-level path, a near miss.
        for id in [
            "bko-restore-ram",
            "bko-backup-ram",
            "other>bko-backup",
            "other>bko-restore",
            "other>bko-backup-serial",
            "other>bko-restore-serial",
            "other>bko-reboot",
            "other>bko-fwsetup",
            "other>more>bko-rescue-serial",
            "other>advanced>bko-backup-serial",
            "other>advanced>bko-restore-serial",
            "other>advanced>bko-reboot",
            "other>advanced>bko-fwsetup",
            "other>advanced>more>bko-rescue-serial",
            "advanced>bko-backup",
            "advanced>bko-restore",
            "advanced>bko-reboot",
            "advanced>more>bko-fwsetup",
            "advanced>bko-rescue-serial",
            "bko-rescue",
            "other>bko-rescue ",
            "other>advanced>bko-rescue ",
            "advanced>bko-rescue ",
            "Advanced>bko-rescue",
            "Other>bko-rescue",
            "other>bko-rescue\nevil=1",
            "other>advanced>bko-rescue\nevil=1",
            "",
            "0",
            "NONE",
        ] {
            let e = parse_choice(id, None).unwrap_err();
            assert!(
                e.contains("isn't an entry a stick may boot by itself"),
                "{e}"
            );
        }
        for t in ["0", "3601", "-1", "+5", " 5", "5s", "", "99999999999"] {
            let e = parse_choice("other>bko-rescue", Some(t)).unwrap_err();
            assert!(e.contains("from 1 to 3600"), "{t}: {e}");
        }
        assert!(
            parse_choice("none", Some("5"))
                .unwrap_err()
                .contains("not with --boot-default none")
        );
    }

    #[test]
    fn aliases_pair_with_the_new_paths() {
        // autoreviewed: original kept
        assert_eq!(BOOT_DEFAULTS.len(), BOOT_ALIASES.len());
        assert_eq!(BOOT_DEFAULTS.len(), LR3_PATHS.len());
        for ((new, old), lr3) in BOOT_DEFAULTS.iter().zip(BOOT_ALIASES).zip(LR3_PATHS) {
            // The same entry: the id after the last '>'.
            assert_eq!(
                new.rsplit('>').next(),
                old.rsplit('>').next(),
                "{new} {old}"
            );
            assert_eq!(
                new.rsplit('>').next(),
                lr3.rsplit('>').next(),
                "{new} {lr3}"
            );
            assert!(
                new.starts_with("other>") && new.matches('>').count() == 1,
                "{new}"
            );
            assert!(lr3.starts_with("other>advanced>"), "{lr3}");
            assert_eq!(alias_of(new), Some(*old));
            assert_eq!(alias_of(lr3), Some(*old));
            assert_eq!(alias_of(old), None);
        }
        assert_eq!(
            alias_of("other>bko-rescue-serial"),
            Some("advanced>more>bko-rescue-serial")
        );
        assert_eq!(alias_of("other>bko-restore"), None);
        assert_eq!(alias_of("other>bko-restore-serial"), None);
    }

    #[test]
    fn the_file_is_grubs_environment_block() {
        // autoreviewed: original kept
        let b = env_block("other>bko-rescue-serial", 15);
        assert_eq!(b.len(), 1024);
        let head =
            "# GRUB Environment Block\nbko_default=other>bko-rescue-serial\nbko_timeout=15\n";
        assert!(b.starts_with(head.as_bytes()));
        assert!(b[head.len()..].iter().all(|&c| c == b'#'));
        // The longest id and timeout fit with room to spare.
        for id in BOOT_DEFAULTS.iter().chain(BOOT_ALIASES).chain(LR3_PATHS) {
            assert_eq!(env_block(id, TIMEOUT_MAX).len(), ENV_BLOCK_BYTES);
        }
    }

    /// A Sys on stick tree T whose sdc3 mounts (in name only) at the mount
    /// directory, for the write when RW and for the read-back when RO, and
    /// the runner's call log.
    fn mounting(
        t: &Tree,
        rw: bool,
        ro: bool,
    ) -> (Sys, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        // autoreviewed: original kept
        let at = mount_dir();
        let mut r = FakeRunner::default().with(&format!("umount {at}"), "");
        if rw {
            r = r.with(&format!("mount -t vfat -o {RW_OPTIONS} /dev/sdc3 {at}"), "");
        }
        if ro {
            r = r.with(&format!("mount -t vfat -o {RO_OPTIONS} /dev/sdc3 {at}"), "");
        }
        let calls = r.calls.clone();
        (Sys::new(t.root(), Box::new(r), true), calls)
    }

    /// `three`'s stick, its partition's `backotter/` where it mounts.
    fn stick() -> Tree {
        let t = linux_tree(&config(three()), None);
        std::fs::create_dir_all(t.p(&format!("{}/backotter", mount_dir()))).unwrap();
        t
    }

    fn on_stick(t: &Tree) -> std::path::PathBuf {
        t.p(&format!("{}/{BOOT_ENV}", mount_dir()))
    }

    #[test]
    fn writes_then_reads_back_then_removes() {
        // autoreviewed: original kept
        let t = stick();
        let (sys, calls) = mounting(&t, true, true);
        let c = default("other>bko-rescue-serial", 20);
        let v = set(&sys, &c).unwrap();
        assert_eq!(v.get_str("format"), Some("bko-holt-stick-boot"));
        assert_eq!(v.get_str("done"), Some("written"));
        assert_eq!(v.get_bool("replaced"), Some(false));
        assert_eq!(v.get_str("dev"), Some("/dev/sdc3"));
        assert_eq!(v.get_u64("partition"), Some(3));
        assert_eq!(v.get_str("path"), Some("backotter/boot.env"));
        assert_eq!(v.get_str("boot_default"), Some("other>bko-rescue-serial"));
        assert_eq!(v.get_u64("boot_timeout"), Some(20));
        assert_eq!(v.str_at(&["boot_disk", "node"]), Some("sdc"));
        assert!(v.get_arr("warnings").unwrap().is_empty());
        assert_eq!(
            std::fs::read(on_stick(&t)).unwrap(),
            env_block("other>bko-rescue-serial", 20)
        );
        assert!(!on_stick(&t).with_extension("env.new").exists());
        let at = mount_dir();
        // Mounted to write, unmounted, mounted read-only to check, unmounted.
        let c2: Vec<String> = calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("mount") || c.starts_with("umount"))
            .cloned()
            .collect();
        assert_eq!(
            c2,
            [
                format!("mount -t vfat -o {RW_OPTIONS} /dev/sdc3 {at}"),
                format!("umount {at}"),
                format!("mount -t vfat -o {RO_OPTIONS} /dev/sdc3 {at}"),
                format!("umount {at}"),
            ]
        );
        assert!(text(&v).contains("boots other>bko-rescue-serial by itself, 20 s"));
        // Again: replaced, and a .new left behind isn't taken; an alias is
        // written as given.
        std::fs::write(on_stick(&t).with_extension("env.new"), "junk").unwrap();
        let v = set(&sys, &default("advanced>bko-rescue", 10)).unwrap();
        assert_eq!(v.get_bool("replaced"), Some(true));
        assert_eq!(
            std::fs::read(on_stick(&t)).unwrap(),
            env_block("advanced>bko-rescue", 10)
        );
        assert!(!on_stick(&t).with_extension("env.new").exists());
        // none removes it, and says so; a second none finds none.
        let v = set(&sys, &BootChoice::None).unwrap();
        assert_eq!(v.get_str("done"), Some("removed"));
        assert!(v.get("boot_default").is_some_and(Value::is_null));
        assert!(v.get("boot_timeout").is_some_and(Value::is_null));
        assert!(!on_stick(&t).exists());
        assert!(text(&v).contains("waits for a key again"));
        let v = set(&sys, &BootChoice::None).unwrap();
        assert_eq!(v.get_str("done"), Some("not_there"));
        assert_eq!(v.get_bool("replaced"), Some(false));
        assert!(text(&v).contains("waits for a key already"));
    }

    /// The partition is checked through its own node, as it is now, not
    /// through the whole disk's, whose cache (sdc here) /cdrom has kept.
    #[test]
    fn checks_the_partition_as_it_is_now() {
        let t = stick();
        t.file("/dev/sdc", vec![0u8; 4096]);
        let (sys, _) = mounting(&t, true, true);
        let v = set(&sys, &default("other>bko-rescue", 10)).unwrap();
        assert_eq!(v.get_str("done"), Some("written"));
    }

    #[test]
    fn refusals() {
        // autoreviewed: original kept
        let c = default("other>bko-rescue", 10);
        // Not root.
        let t = stick();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let (code, exit, line) = set(&sys, &c).unwrap_err();
        assert_eq!((code, exit), (ErrorCode::NotRoot, 2), "{line}");
        // Not started from a stick: nothing is mounted.
        let t = Tree::new("stick");
        let (sys, calls) = mounting(&t, true, true);
        let (code, exit, line) = set(&sys, &c).unwrap_err();
        assert_eq!((code, exit), (ErrorCode::ConfigNotOk, 1), "{line}");
        assert!(line.contains("is missing"), "{line}");
        assert!(!calls.borrow().iter().any(|c| c.starts_with("mount")));
        // A partition that isn't the image's: reformatted.
        let other = crate::fatfs::testimg::fat16(32768, 0x1234_5678, "BACKOTTER", &[]);
        let t = linux_tree(&other, None);
        let (sys, calls) = mounting(&t, true, true);
        let (code, _, line) = set(&sys, &c).unwrap_err();
        assert_eq!(code, ErrorCode::ConfigNotOk, "{line}");
        assert!(line.contains("reformatted"), "{line}");
        assert!(!calls.borrow().iter().any(|c| c.starts_with("mount")));
        // No backotter/ on it.
        let bare = crate::fatfs::testimg::fat16(
            32768,
            0x3f2a_9c71,
            "BACKOTTER",
            &[crate::fatfs::testimg::file("README.txt", "x")],
        );
        let t = linux_tree(&bare, None);
        let (sys, _) = mounting(&t, true, true);
        let (code, _, line) = set(&sys, &c).unwrap_err();
        assert_eq!(code, ErrorCode::ConfigNotOk, "{line}");
        assert!(line.contains("has no backotter/"), "{line}");
        // The mount fails: nothing written.
        let t = stick();
        let (sys, _) = mounting(&t, false, true);
        let (code, exit, line) = set(&sys, &c).unwrap_err();
        assert_eq!((code, exit), (ErrorCode::BootWriteFailed, 1), "{line}");
        assert!(line.contains("nothing was written"), "{line}");
        assert!(!on_stick(&t).exists());
        // The read-back mount fails: said, not taken as done.
        let (sys, _) = mounting(&t, true, false);
        let (code, _, line) = set(&sys, &c).unwrap_err();
        assert_eq!(code, ErrorCode::BootWriteFailed, "{line}");
        assert!(line.contains("wasn't checked"), "{line}");
    }

    /// make-img.sh's menu lines that read boot.env, as the stick's
    /// grub.cfg has them (BOOT_ENV_CFG, partition 3), in the menu before
    /// Other Options (B2's: only the old paths) ...
    const MENU_READS: &str = "set bko_default=\nif [ -n \"$bko_pin\" ]; then\n    if [ -f \"($bko_disk,gpt3)/backotter/boot.env\" ]; then\n        load_env --skip-sig --file \"($bko_disk,gpt3)/backotter/boot.env\" bko_default bko_timeout\n    fi\nfi\nif regexp '^(advanced>bko-rescue|advanced>bko-rescue-nomodeset|advanced>more>bko-rescue-serial|advanced>more>bko-rescue-toram|advanced>more>bko-rescue-toram-serial)$' \"$bko_default\"; then\n    set default=\"$bko_default\"\nfi\n";

    /// ... from Other Options (LR3) to the automatic low-RAM mode (the old
    /// paths as aliases, then LR3's) ...
    const MENU_READS_LR3: &str = "set bko_default=\nset bko_leaf=\nif [ -n \"$bko_pin\" ]; then\n    if [ -f \"($bko_disk,gpt3)/backotter/boot.env\" ]; then\n        load_env --skip-sig --file \"($bko_disk,gpt3)/backotter/boot.env\" bko_default bko_timeout\n    fi\nfi\nif regexp --set=1:bko_leaf '^advanced>(bko-rescue|bko-rescue-nomodeset)$' \"$bko_default\"; then\n    set bko_default=\"other>advanced>$bko_leaf\"\nfi\nif regexp '^other>advanced>(bko-rescue|bko-rescue-nomodeset|bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' \"$bko_default\"; then\n    set default=\"$bko_default\"\nfi\n";

    /// ... and the newest (both older lists as aliases, then the new).
    const MENU_READS_NEW: &str = "set bko_default=\nset bko_leaf=\nif [ -n \"$bko_pin\" ]; then\n    if [ -f \"($bko_disk,gpt3)/backotter/boot.env\" ]; then\n        load_env --skip-sig --file \"($bko_disk,gpt3)/backotter/boot.env\" bko_default bko_timeout\n    fi\nfi\nif regexp --set=1:bko_leaf '^advanced>(bko-rescue|bko-rescue-nomodeset)$' \"$bko_default\"; then\n    set bko_default=\"other>$bko_leaf\"\nelif regexp --set=1:bko_leaf '^other>advanced>(bko-rescue|bko-rescue-nomodeset|bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' \"$bko_default\"; then\n    set bko_default=\"other>$bko_leaf\"\nfi\nif regexp '^other>(bko-rescue|bko-rescue-nomodeset|bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' \"$bko_default\"; then\n    set default=\"$bko_default\"\nfi\n";

    /// `marker(3)` with its holt_features line as LINE ("" drops it).
    fn marker_features(line: &str) -> String {
        // autoreviewed: original kept
        marker(3)
            .lines()
            .map(|l| {
                if l.contains("holt_features") {
                    line.to_string()
                } else {
                    format!("{l}\n")
                }
            })
            .collect()
    }

    #[test]
    fn a_stick_whose_menu_doesnt_read_boot_env_is_refused() {
        // autoreviewed: original kept
        let c = default("other>bko-rescue", 10);
        let refused_for = |t: &Tree, c: &BootChoice, why: &str| {
            let (sys, calls) = mounting(t, true, true);
            let (code, exit, line) = set(&sys, c).unwrap_err();
            assert_eq!((code, exit), (ErrorCode::BootEnvUnread, 1), "{line}");
            assert!(line.contains(why), "{line}");
            assert!(
                line.contains("write a newer image") && line.ends_with("nothing was written"),
                "{line}"
            );
            assert!(
                !calls.borrow().iter().any(|c| c.starts_with("mount")),
                "nothing mounted"
            );
            assert!(!on_stick(t).exists());
        };
        let refused = |t: &Tree, why: &str| refused_for(t, &c, why);
        let works_for = |t: &Tree, c: &BootChoice| {
            let (sys, _) = mounting(t, true, true);
            assert_eq!(set(&sys, c).unwrap().get_str("done"), Some("written"));
            if let BootChoice::Default { id, timeout } = c {
                assert_eq!(std::fs::read(on_stick(t)).unwrap(), env_block(id, *timeout));
            }
        };
        let works = |t: &Tree| works_for(t, &c);
        // The menu on /cdrom says, whatever the marker lists: an old menu
        // under a marker naming the feature is refused ...
        let t = stick();
        t.file(
            GRUB_CFG,
            "set timeout=-1\nmenuentry \"BackOtter\" {\n  linux /casper/vmlinuz\n}\n",
        );
        refused(
            &t,
            "(/cdrom/boot/grub/grub.cfg) doesn't read backotter/boot.env",
        );
        // ... and a menu that reads it is taken under a marker naming none.
        let t = stick();
        t.file(GRUB_CFG, MENU_READS_NEW);
        t.file("/cdrom/.disk/backotter.json", marker_features(""));
        works(&t);
        // A menu from before Other Options: a new path, and an LR3 one,
        // are refused, naming the alias, which is taken (and written as
        // given).
        let t = stick();
        t.file(GRUB_CFG, MENU_READS);
        refused(
            &t,
            "is from before Other Options and doesn't know other>bko-rescue, so the stick would still wait for a key; give its path in that menu, advanced>bko-rescue, or write a newer image",
        );
        refused_for(
            &t,
            &default("other>advanced>bko-rescue-serial", 10),
            "is from before Other Options and doesn't know other>advanced>bko-rescue-serial, so the stick would still wait for a key; give its path in that menu, advanced>more>bko-rescue-serial, or write a newer image",
        );
        let old = default("advanced>bko-rescue", 10);
        works_for(&t, &old);
        // A menu with Advanced inside Other Options (LR3): its own paths and
        // the old ones are taken, a new path is refused, naming the alias.
        let t = stick();
        t.file(GRUB_CFG, MENU_READS_LR3);
        refused(
            &t,
            "has Advanced inside Other Options and doesn't know other>bko-rescue, so the stick would still wait for a key; give advanced>bko-rescue, which every menu that reads backotter/boot.env takes, or write a newer image",
        );
        works_for(&t, &default("other>advanced>bko-rescue-toram", 5));
        works_for(&t, &old);
        // Every list on the newest menu.
        let t = stick();
        t.file(GRUB_CFG, MENU_READS_NEW);
        works_for(&t, &default("advanced>more>bko-rescue-toram-serial", 5));
        works_for(&t, &default("other>advanced>bko-rescue-nomodeset", 5));
        works(&t);
        // A menu that doesn't read the file refuses an alias too.
        let t = stick();
        t.file(
            GRUB_CFG,
            "set timeout=-1\nmenuentry \"BackOtter\" {\n  linux /casper/vmlinuz\n}\n",
        );
        refused_for(&t, &old, "doesn't read backotter/boot.env");
        // No menu on /cdrom (run from RAM): the marker's holt_features.
        let t = stick();
        t.file(
            "/cdrom/.disk/backotter.json",
            marker_features("  \"holt_features\": [\"stick\", \"snapshot_layout\"],\n"),
        );
        refused(&t, "doesn't list stick_boot_default");
        let t = stick();
        t.file("/cdrom/.disk/backotter.json", marker_features(""));
        refused(&t, "from before images named their bko-holt's features");
        // none is never refused: no menu reads a file that isn't there.
        let (sys, _) = mounting(&t, true, true);
        assert_eq!(
            set(&sys, &BootChoice::None).unwrap().get_str("done"),
            Some("not_there")
        );
        // The sample marker lists it: taken.
        works(&stick());
    }

    #[test]
    fn read_back_catches_a_difference() {
        // autoreviewed: original kept
        let t = Tree::new("stickboot");
        let d = t.p("/m");
        std::fs::create_dir_all(d.join("backotter")).unwrap();
        let c = default("other>bko-rescue", 10);
        assert!(
            read_back(&d, &c)
                .unwrap_err()
                .contains("can't be read back")
        );
        std::fs::write(d.join(BOOT_ENV), env_block("other>bko-rescue", 11)).unwrap();
        assert!(
            read_back(&d, &c)
                .unwrap_err()
                .contains("isn't what was written")
        );
        assert!(
            read_back(&d, &BootChoice::None)
                .unwrap_err()
                .contains("still there")
        );
        std::fs::write(d.join(BOOT_ENV), env_block("other>bko-rescue", 10)).unwrap();
        assert!(read_back(&d, &c).is_ok());
    }
}
