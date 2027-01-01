//! `EasyOS` (docs/design/easyos.md): how to tell a system is `EasyOS`, and what
//! the dump records of it (boot.easyos).
//!
//! `EasyOS` is its author's drive image, `dd`'d to the disk: an MBR disk with
//! a small FAT (p1, type ef, the boot flag, label EASYOS1: Limine, its
//! `limine.conf` and the removable path `EFI/BOOT/BOOTX64.EFI`; Limine's
//! BIOS stage 1 in the MBR's code and its stage 2 in the gap after it) and
//! an ext4, the working partition (p2, label easyos2, the `encrypt`
//! feature), holding the working directory `easyos/`: `vmlinuz`, `initrd`,
//! and `easy.sfs` until the first boot moves it to
//! `sfs/easyos/<compat>/<release>/easy_<version>_<arch>.sfs`
//! (`inc/07new-version`), with `.session/session1` (the overlay's upper)
//! and `.session/tempwork` (its work directory).  Limine's cmdline names
//! the working partition by its file system UUID (`wkg_uuid=`) and the
//! directory (`wkg_dir=`).
//!
//! The running `/` is an overlay of easy.sfs under `.session/session1`;
//! the working partition is at `/mnt/<its kernel name>`; the FAT is
//! mounted nowhere.  easy.sfs carries Puppy's `/etc/rc.d/PUPSTATE` and
//! Devuan 6's os-release (`ID=devuan`, `VERSION_ID=6`): `EasyOS` is told
//! first, by `/etc/DISTRO_SPECS`'s `DISTRO_NAME_NORMAL='EasyOS'`, before
//! `crate::puppy` and os-release are read, and never taken for either;
//! offline by the working directory (`vmlinuz`, `initrd` and easy.sfs,
//! where it is).  Its os-release here is made from `DISTRO_SPECS`
//! (`os_release`: ID=easyos).
//!
//! The backup's tree is the two partitions, never the merged `/`: the
//! ext4 where `EasyOS` has it (`/mnt/<dev>`), and the FAT at
//! `/run/easyos/esp`, which the backup mounts read-only (`crate::puppy`'s
//! pattern).  The upper's whiteouts (0:0 character devices) and
//! `trusted.overlay.*` xattrs are plain files and attributes on the ext4,
//! kept by the archiver as they are.
//!
//! Live, only the mode whose upper is on the disk is dumped: `.zramtl.flg`
//! saying 0 and the overlay's upper `.session/session1` itself.  The
//! build's default (`EOS_TOP_LEVEL_ZRAM=1`) keeps changes in zram until
//! `EasyOS` saves them at shutdown, so the disk isn't the running system:
//! refused live, read offline (`dump --disk`).  An fscrypt policy on the
//! working directory's folders (a boot password) and lockdown are refused
//! everywhere.

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::report::{BackupSource, MountHint};
use crate::sys::{RUN_DIR, RoMountWords, Sys};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The `ID` of the os-release made from `DISTRO_SPECS` (`os_release`).
pub const OS_ID: &str = "easyos";
/// `DISTRO_SPECS`'s `DISTRO_NAME_NORMAL` on `EasyOS`.
pub const NAME_NORMAL: &str = "EasyOS";
/// The release series bko-holt reads, and the release checked.
pub const SERIES: &str = "7.5";
pub const CHECKED: &str = "7.5.3";
/// `EasyOS`'s release file (in easy.sfs; the initrd's copy too).
pub const DISTRO_SPECS: &str = "/etc/DISTRO_SPECS";
/// Live: the initrd's record of the boot (`WKG_DEV`, `WKG_DIR`, `EOSMODE`...).
pub const PUPSTATE: &str = "/etc/rc.d/PUPSTATE";
pub const CMDLINE: &str = "/proc/cmdline";
/// The tree's FAT root (nothing mounts it), and where the working
/// partition is (`/mnt/<kernel name>`).
pub const ESP_AT: &str = "/run/easyos/esp";
pub const WKG_PARENT: &str = "/mnt";
/// In the working directory.
pub const KERNEL: &str = "vmlinuz";
pub const INITRD: &str = "initrd";
pub const IMAGE_SFS: &str = "easy.sfs";
pub const UPPER: &str = ".session/session1";
pub const TEMPWORK: &str = ".session/tempwork";
pub const ZRAMTL: &str = ".zramtl.flg";
pub const LOCKDOWN: &str = ".lockdown.flg";
pub const FSCKME: &str = ".fsckme.flg";
/// The folders the first boot puts an fscrypt policy on, with a password.
pub const FSCRYPT_DIRS: [&str; 4] = ["releases", "files", ".session", "containers"];
/// At most this many paths named in an fscrypt refusal (the count says the
/// rest).
const FSCRYPT_SHOWN: usize = 12;
/// On the FAT.
pub const LIMINE_CONF: &str = "limine.conf";
pub const BOOTX64: &str = "EFI/BOOT/BOOTX64.EFI";
pub const BOOTIA32: &str = "EFI/BOOT/BOOTIA32.EFI";
pub const LIMINE_BIOS: &str = "limine-bios.sys";
/// The read-only mount a backup makes for the FAT.
pub const HINT_VFAT_OPTIONS: &str = "ro,nodev,nosuid,noexec";
/// `FS_ENCRYPT_FL`: the inode flag of a directory with an fscrypt policy.
pub const ENCRYPT_FL: u32 = 0x800;

/// The codes of boot.easyos's refusals (`refusal_codes`) and warnings
/// (`warning_codes`).
pub mod code {
    /// Changes kept in zram (live).
    pub const ZRAM: &str = "zram";
    /// Lockdown (`.lockdown.flg`, or a boot in lockdown).
    pub const LOCKDOWN: &str = "lockdown";
    /// An fscrypt policy on the working directory's folders.
    pub const FSCRYPT: &str = "fscrypt";
    /// No `wkg_uuid=` on the kernel's command line (live).
    pub const CMDLINE: &str = "cmdline";
    /// The disk isn't the image's layout (MBR, the FAT, the ext4).
    pub const LAYOUT: &str = "layout";
    /// No working directory where the cmdline says, or no partition.
    pub const NOT_EASYOS: &str = "not_easyos";
    /// No FAT, or not Limine's.
    pub const FAT: &str = "fat";
    /// The ext4 isn't at /mnt/<dev> live.
    pub const WKG_NOT_MOUNTED: &str = "wkg_not_mounted";
    /// The partition couldn't be read.
    pub const WKG_UNREAD: &str = "wkg_unread";
    /// No session (no `.session/session1`), or the overlay's upper isn't it.
    pub const SESSION: &str = "session";
    /// Two working directories.
    pub const DUPLICATE: &str = "duplicate";
    /// `DISTRO_SPECS` isn't `EasyOS` 7.5's.
    pub const DISTRO: &str = "distro";
    /// Offline, an ext4 whose journal needs replaying and no snapshot.
    pub const FS_LOG: &str = crate::rolog::FS_LOG;
    /// The working partition isn't ext4.
    pub const NOT_EXT4: &str = "not_ext4";
    /// The partition is another system's installed root.
    pub const INSTALLED_ROOT: &str = "installed_root";
    /// Live: another disk is mounted over one of the two partitions, where
    /// the backup reads it (`crate::covered`).
    pub const COVERED: &str = "covered";

    /// Warnings.
    pub const OTHER_MOUNT: &str = "other_mount";
    pub const UUID_MISMATCH: &str = "uuid_mismatch";
    pub const UNCLEAN: &str = "unclean";
    pub const VERSION: &str = "version";
    pub const WKG_DEV: &str = "wkg_dev";
}

// ---- parsers ------------------------------------------------------------

/// What `DISTRO_SPECS` says of the release.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Specs {
    pub name: Option<String>,
    pub name_normal: Option<String>,
    pub version: Option<String>,
    pub binary_compat: Option<String>,
    pub compat_version: Option<String>,
    pub target_arch: Option<String>,
}

/// `DISTRO_SPECS`'s fields; one set to nothing is as one not there.
pub fn parse_specs(text: &str) -> Specs {
    // autorewritten
    let set = crate::osrel::parse(text);
    let field = |k: &str| set.get(k).filter(|v| !v.is_empty()).map(str::to_string);
    Specs {
        name: field("DISTRO_NAME"),
        name_normal: field("DISTRO_NAME_NORMAL"),
        version: field("DISTRO_VERSION"),
        binary_compat: field("DISTRO_BINARY_COMPAT"),
        compat_version: field("DISTRO_COMPAT_VERSION"),
        target_arch: field("DISTRO_TARGETARCH"),
    }
}

impl Specs {
    /// Whether these are `EasyOS`'s (`DISTRO_NAME_NORMAL='EasyOS'`).
    pub fn is_easyos(&self) -> bool {
        self.name_normal.as_deref() == Some(NAME_NORMAL)
    }

    /// Where the first boot moved easy.sfs, from the working directory
    /// (`inc/07new-version`, `inc/09mnt-easy-sfs`):
    /// `sfs/easyos/<compat>/<release>/easy_<version>_<arch>.sfs`.
    pub fn sfs_rel(&self) -> Option<String> {
        let compat = self.binary_compat.as_deref()?;
        let release = self.compat_version.as_deref()?;
        let version = self.version.as_deref()?;
        let arch = self.target_arch.as_deref()?;
        Some(format!(
            "sfs/easyos/{compat}/{release}/easy_{version}_{arch}.sfs"
        ))
    }
}

/// The os-release the dump records for `EasyOS`, from `DISTRO_SPECS`: ID=easyos,
/// `VERSION_ID` the release (7.5.3).  Never easy.sfs's Devuan one.
pub fn os_release(s: &Specs) -> OsRelease {
    // autorewritten
    let in_brackets = s.name.as_ref().map(|n| format!("({n})"));
    let pretty = [
        Some(NAME_NORMAL.to_string()),
        s.version.clone(),
        in_brackets,
    ];
    let pretty: Vec<String> = pretty.into_iter().flatten().collect();
    let fields = [
        ("NAME", Some(NAME_NORMAL.to_string())),
        ("ID", Some(OS_ID.to_string())),
        ("VERSION_ID", s.version.clone()),
        ("VERSION_CODENAME", s.compat_version.clone()),
        ("PRETTY_NAME", Some(pretty.join(" "))),
    ];
    let given = fields
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_string(), value?)));
    OsRelease(given.collect())
}

/// Whether the running system is `EasyOS`: `/etc/DISTRO_SPECS` says so.
pub fn is_easyos(sys: &Sys) -> bool {
    sys.read(DISTRO_SPECS)
        .is_some_and(|t| parse_specs(&t).is_easyos())
}

/// The running system's os-release when it is `EasyOS` (`is_easyos`), made
/// from `/etc/DISTRO_SPECS` (`os_release`); None for any other system.
pub fn live_os(sys: &Sys) -> Option<OsRelease> {
    let specs = parse_specs(&sys.read(DISTRO_SPECS)?);
    specs.is_easyos().then(|| os_release(&specs))
}

/// The working partition and directory a kernel command line (or a
/// Limine `cmdline:` value) names: `wkg_uuid=`, `wkg_dir=`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Wkg {
    pub uuid: Option<String>,
    pub dir: Option<String>,
}

/// What the command line TEXT names, the last word of each kind standing.
pub fn parse_cmdline(text: &str) -> Wkg {
    // autorewritten
    let mut w = Wkg::default();
    for word in cmdline_words(text) {
        if let Some(uuid) = word.strip_prefix("wkg_uuid=") {
            // An empty value names no partition: as if not given (refused
            // as missing), never a match for a UUID-less device.
            w.uuid = Some(uuid.trim().to_ascii_lowercase()).filter(|u| !u.is_empty());
        } else if let Some(dir) = word.strip_prefix("wkg_dir=") {
            w.dir = Some(norm_dir(dir));
        }
    }
    w
}

/// The words of a kernel command line as the kernel splits them
/// (`next_arg`): white space outside double quotes separates, and the
/// quotes themselves go (`wkg_uuid="X"` and `"wkg_uuid=X"` are both
/// `wkg_uuid=X`).
fn cmdline_words(text: &str) -> Vec<String> {
    // autorewritten
    let mut words = Vec::new();
    // The word being read; Some("") after a quote alone: `""` is a word.
    let mut word: Option<String> = None;
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
            word.get_or_insert_default();
        } else if c.is_whitespace() && !quoted {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
    }
    words.extend(word);
    words
}

/// A `wkg_dir` as init has it, without its slashes: `easyos/` is `easyos`.
pub fn norm_dir(d: &str) -> String {
    d.trim_matches(['"', '\'']).trim_matches('/').to_string()
}

/// limine.conf's command lines (`cmdline:`, `kernel_cmdline:`), each's
/// `Wkg`.
pub fn limine_wkgs(conf: &str) -> Vec<Wkg> {
    conf.lines()
        .filter_map(|l| l.trim().split_once(':'))
        .filter(|(key, _)| matches!(key.trim(), "cmdline" | "kernel_cmdline"))
        .map(|(_, cmdline)| parse_cmdline(cmdline))
        .collect()
}

/// What /etc/rc.d/PUPSTATE says on `EasyOS` (`inc/15prepare-switch`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pupstate {
    pub wkg_uuid: Option<String>,
    pub wkg_dev: Option<String>,
    pub wkg_fs: Option<String>,
    pub wkg_dir: Option<String>,
    /// Bit 0: easy.sfs copied to RAM; bit 1: the session in zram.
    pub eosmode: Option<u32>,
    pub top_level_zram: Option<String>,
    pub boot_lock: Option<String>,
}

/// PUPSTATE's fields; one that is blank is as one not there.
pub fn parse_pupstate(text: &str) -> Pupstate {
    // autorewritten
    let set = crate::osrel::parse(text);
    let field = |k: &str| {
        let v = set.get(k)?.trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    Pupstate {
        wkg_uuid: field("WKG_UUID").map(|u| u.to_ascii_lowercase()),
        wkg_dev: field("WKG_DEV").map(|d| d.trim_start_matches("/dev/").to_string()),
        wkg_fs: field("WKG_FS"),
        wkg_dir: field("WKG_DIR").map(|d| norm_dir(&d)),
        eosmode: field("EOSMODE").and_then(|m| m.parse().ok()),
        top_level_zram: field("EOS_TOP_LEVEL_ZRAM"),
        boot_lock: field("BOOT_LOCK"),
    }
}

/// Why a live dump is refused for where the session is, if it is: the
/// flag file's text (`.zramtl.flg`, None absent), PUPSTATE's
/// `EOS_TOP_LEVEL_ZRAM` and `EOSMODE`.  Offline the disk is all there is,
/// and it is read.
pub fn zram_refusal(flag: Option<&str>, ps: &Pupstate) -> Option<String> {
    // autorewritten
    let zram = ps.top_level_zram.as_deref();
    let booted_in_zram =
        zram.is_some_and(|z| z != "0") || ps.eosmode.is_some_and(|mode| mode & 2 != 0);
    let why = match flag.map(str::trim) {
        None => format!("no {ZRAMTL}: the build's default, EOS_TOP_LEVEL_ZRAM=1"),
        Some("0") if !booted_in_zram => return None,
        Some("0") => format!(
            "{ZRAMTL} says 0, but this boot runs with EOS_TOP_LEVEL_ZRAM={} and EOSMODE={}",
            zram.unwrap_or("?"),
            ps.eosmode
                .map_or_else(|| "?".to_string(), |m| m.to_string())
        ),
        Some(other) => format!("{ZRAMTL} says {other:?}"),
    };
    Some(format!(
        "EasyOS: the session is in zram ({why}): what changed since the last save is in RAM, and \
         EasyOS writes it to .session/session1 only when it saves (at shutdown, when asked), so \
         the disk isn't the running system and no moment of it can be trusted live. Write 0 to \
         easyos/{ZRAMTL} (EasyOS's own ask-save-zram1 choice: the session written straight to the \
         disk) and reboot, or dump this one offline (`bko-holt dump --disk` from the rescue \
         system) after EasyOS shut down and saved"
    ))
}

/// The `etc/DISTRO_SPECS` in an initrd that is a plain newc cpio (7.5.3's:
/// "070701"), None otherwise.  Offline it says which release the initrd
/// boots, so which sfs it mounts.
pub fn initrd_specs(b: &[u8]) -> Option<String> {
    // autorewritten
    const HEADER: usize = 110;
    let hex = |field: &[u8]| usize::from_str_radix(std::str::from_utf8(field).ok()?, 16).ok();
    let mut at = 0usize;
    loop {
        let name_at = at.checked_add(HEADER)?;
        let header = b.get(at..name_at)?;
        if !matches!(header.get(..6)?, b"070701" | b"070702") {
            return None;
        }
        let size = hex(header.get(54..62)?)?;
        // The name's length counts the NUL that ends it.
        let name_end = name_at.checked_add(hex(header.get(94..102)?)?)?;
        let name = b.get(name_at..name_end.checked_sub(1)?)?;
        // Names and data are padded to a multiple of 4 from the start.
        let data = name_end.next_multiple_of(4);
        let data_end = data.checked_add(size)?;
        let next = data_end.next_multiple_of(4);
        if name == b"TRAILER!!!" {
            return None;
        }
        if name.strip_prefix(b"./").unwrap_or(name) == b"etc/DISTRO_SPECS" {
            let text = b.get(data..data_end)?;
            return Some(String::from_utf8_lossy(text).into_owned());
        }
        at = next;
    }
}

/// Whether NAMES (a directory's entries) are an `EasyOS` working directory's:
/// the kernel and the initrd, with easy.sfs (never booted) or the `sfs`
/// folder the first boot moves it to.
pub fn is_wkg_dir(names: &[String]) -> bool {
    let has = |n: &str| names.iter().any(|x| x == n);
    has(KERNEL) && has(INITRD) && (has(IMAGE_SFS) || (has("sfs") && has("releases")))
}

/// Why a dump can't be used, when it's `EasyOS`'s and refused.
pub fn refusal(v: &Value) -> Option<String> {
    let refusals = v.arr_at(&["boot", "easyos", "refusals"]);
    let why: Vec<&str> = refusals.iter().filter_map(Value::as_str).collect();
    (!why.is_empty()).then(|| why.join("; "))
}

// ---- finding the disk ---------------------------------------------------

fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    v.str_at(path)
}

fn parts(d: &Value) -> impl Iterator<Item = &Value> {
    d.arr_at(&["partitions"]).iter()
}

fn mounted_at(p: &Value) -> Vec<String> {
    let places = p.arr_at(&["mounted_at"]).iter();
    places
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn name(v: &Value) -> String {
    s(v, &["name"]).unwrap_or_default().to_string()
}

/// The names of ALL, as a message lists them.
fn names<'a>(all: impl Iterator<Item = &'a Value>) -> String {
    all.map(name).collect::<Vec<_>>().join(", ")
}

/// The node a partition is read through.
fn node(p: &Value) -> String {
    s(p, &["path"]).map_or_else(|| format!("/dev/{}", name(p)), str::to_string)
}

fn fstype(p: &Value) -> &str {
    s(p, &["content", "type"]).unwrap_or_default()
}

/// `fstype`, or NONE where there is none known.
fn fstype_or<'a>(p: &'a Value, none: &'a str) -> &'a str {
    Some(fstype(p)).filter(|ty| !ty.is_empty()).unwrap_or(none)
}

fn fs_uuid(p: &Value) -> String {
    s(p, &["content", "uuid"])
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The image's FAT: MBR type ef, holding FAT.
fn is_fat(p: &Value) -> bool {
    s(p, &["type"]).is_some_and(|ty| ty.eq_ignore_ascii_case("0xef")) && fstype(p) == "vfat"
}

/// Where the working partition P is in the tree: /mnt/<its kernel name>,
/// as `EasyOS`'s initrd mounts it (None for a name that isn't one).
pub fn wkg_at(p: &Value) -> Option<String> {
    let kname = name(p);
    crate::sys::safe_name(&kname, b"-_").then(|| format!("{WKG_PARENT}/{kname}"))
}

/// What `find` found: the disk, its FAT and the working partition.
#[derive(Debug, Clone)]
pub struct Found {
    pub disk: Value,
    pub wkg: Value,
    pub esp: Option<Value>,
}

/// Refusals and warnings, each with its code.
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub refusals: Vec<(&'static str, String)>,
    pub warnings: Vec<(&'static str, String)>,
}

impl Said {
    /// Refuses the dump, once for the same MSG.
    fn refuse(&mut self, code: &'static str, msg: impl Into<String>) {
        add_once(&mut self.refusals, code, msg.into());
    }

    /// Warns of MSG here and in the dump's own warnings.
    fn warn(&mut self, sys: &Sys, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        sys.warn(msg.clone());
        add_once(&mut self.warnings, code, msg);
    }
}

/// Adds MSG with its CODE to LIST, unless it is there (with any code).
fn add_once(list: &mut Vec<(&'static str, String)>, code: &'static str, msg: String) {
    if !list.iter().any(|(_, said)| *said == msg) {
        list.push((code, msg));
    }
}

/// The disk among DISKS holding the working partition whose file system
/// UUID is UUID, with its FAT; the layout's faults said in SAID.  None
/// (said) when no partition has it, or more than one, or a whole disk.
pub fn find(disks: &[Value], uuid: &str, said: &mut Said) -> Option<Found> {
    // autorewritten
    let uuid = uuid.to_ascii_lowercase();
    // Each with its disk; a disk with no partition table is its own.
    let hits: Vec<(&Value, &Value)> = disks
        .iter()
        .flat_map(|d| std::iter::once(d).chain(parts(d)).map(move |p| (d, p)))
        .filter(|(_, p)| fs_uuid(p) == uuid)
        .collect();
    let (disk, wkg) = match hits[..] {
        [one] => one,
        [] => {
            said.refuse(
                code::NOT_EASYOS,
                format!(
                    "EasyOS: no partition here has the file system UUID {uuid} the kernel's \
                     command line names (wkg_uuid=): not EasyOS on a disk bko-holt reads"
                ),
            );
            return None;
        }
        _ => {
            said.refuse(
                code::DUPLICATE,
                format!(
                    "EasyOS: {} file systems have the UUID {uuid} ({}): another copy of the \
                     EasyOS image is attached (every one has the same UUID), and EasyOS boots \
                     from the first it finds; detach it",
                    hits.len(),
                    names(hits.iter().map(|(_, p)| *p))
                ),
            );
            return None;
        }
    };
    if std::ptr::eq(disk, wkg) {
        said.refuse(
            code::LAYOUT,
            format!(
                "EasyOS: the working partition {} is a whole disk, not a partition of EasyOS's \
                 MBR image",
                name(wkg)
            ),
        );
        return None;
    }
    check_layout(disk, wkg, said);
    Some(Found {
        disk: disk.clone(),
        wkg: wkg.clone(),
        esp: the_fat(disk, said).cloned(),
    })
}

/// The disk's faults for this module: not MBR, a working partition that
/// isn't ext4, or a partition that is neither the FAT, the working
/// partition nor swap (load would make it again empty).
fn check_layout(disk: &Value, wkg: &Value, said: &mut Said) {
    // autorewritten
    let (disk_name, wkg_name) = (name(disk), name(wkg));
    let table = s(disk, &["partition_table", "type"]).unwrap_or("unknown");
    if table != "dos" {
        said.refuse(
            code::LAYOUT,
            format!(
                "EasyOS: {disk_name}'s partition table is {table}, not MBR: bko-holt restores the \
                 layout of EasyOS's drive image (MBR, the FAT and the ext4) only"
            ),
        );
    }
    if fstype(wkg) != "ext4" {
        said.refuse(
            code::NOT_EXT4,
            format!(
                "EasyOS: the working partition {wkg_name} is {}, not ext4: bko-holt reads the \
                 image's ext4 only",
                fstype_or(wkg, "of no known type")
            ),
        );
    }
    let others: Vec<String> = parts(disk)
        .filter(|p| name(p) != wkg_name && !is_fat(p) && fstype(p) != "swap")
        .map(|p| format!("{} ({})", name(p), fstype_or(p, "no file system")))
        .collect();
    if !others.is_empty() {
        said.refuse(
            code::LAYOUT,
            format!(
                "EasyOS: {disk_name} has other partitions besides the FAT and the working \
                 partition ({}): they wouldn't be in the backup, and a restore would make them \
                 again empty; back them up on their own, or dump with them on another disk",
                others.join(", ")
            ),
        );
    }
}

/// DISK's one FAT; None (said) when it has none, or more.
fn the_fat<'a>(disk: &'a Value, said: &mut Said) -> Option<&'a Value> {
    // autorewritten
    let fats: Vec<&Value> = parts(disk).filter(|p| is_fat(p)).collect();
    match fats[..] {
        [one] => return Some(one),
        [] => said.refuse(
            code::FAT,
            format!(
                "EasyOS: {} has no FAT partition of MBR type ef: bko-holt restores EasyOS's \
                 image (Limine on a small FAT, p1) only",
                name(disk)
            ),
        ),
        _ => said.refuse(
            code::LAYOUT,
            format!(
                "EasyOS: {} has {} FAT partitions of type ef ({}): the image has one",
                name(disk),
                fats.len(),
                names(fats.iter().copied())
            ),
        ),
    }
    None
}

/// Whether a disk read offline may hold `EasyOS`'s image: an MBR table with
/// a FAT of type ef and an ext4.
pub fn may_be_easyos_disk(d: &Value) -> bool {
    s(d, &["partition_table", "type"]) == Some("dos")
        && parts(d).any(is_fat)
        && parts(d).any(|p| fstype(p) == "ext4")
}

// ---- reading the working partition ---------------------------------------

/// BASE and REL as one path, with no slash at its end (so "" for BASE "/"
/// alone).
fn join(base: &str, rel: &str) -> String {
    let base = base.trim_end_matches('/');
    match rel.trim_matches('/') {
        "" => base.to_string(),
        rel => format!("{base}/{rel}"),
    }
}

/// F(Some(BASE)) with the ext4 P readable at BASE: where it is mounted at
/// AT (live), else a read-only mount of dump's own under `RUN_DIR`
/// (`crate::rolog`: a dirty journal replayed into a throwaway snapshot,
/// never into the source), removed after; F(None) when that can't be made,
/// and in LOG why its journal is in the way.
/// Offline only past the first case: a live dump never gets here with the
/// partition elsewhere (`collect_at` refuses it unread), so it makes no
/// mount on a running `EasyOS`, whose /run is a directory of the session.
fn with_read<R: Default>(
    sys: &Sys,
    p: &Value,
    at: &str,
    tag: &str,
    log: &mut Vec<String>,
    f: impl FnOnce(Option<&str>) -> R,
) -> R {
    // autorewritten
    if !at.is_empty() && mounted_at(p).iter().any(|m| m == at) {
        return f(Some(at));
    }
    let kname = name(p);
    if !sys.privileged || !crate::sys::safe_name(&kname, b"-_") {
        return f(None);
    }
    let own = format!("{RUN_DIR}/easyos-{tag}");
    let dev = node(p);
    let words = RoMountWords {
        cant_make: format!("EasyOS: can't make {own} to read {dev}"),
        mount_failed: format!(
            "EasyOS: a read-only mount of {dev} at {own} failed, so boot.easyos doesn't say what \
             it holds"
        ),
        still_mounted: format!(
            "EasyOS: {dev} is still mounted read-only at {own}; `umount {own}` when this dump is \
             done"
        ),
    };
    // F is called once: in the mount, or after it wasn't made.
    let mut f = Some(f);
    let mut call = |base: Option<&str>| f.take().map(|f| f(base));
    let mounted = crate::rolog::with_ro_mount(sys, fstype(p), &dev, &kname, &own, &words, |base| {
        call(Some(base))
    });
    let result = mounted.unwrap_or_else(|why| {
        log.push(format!("EasyOS: {why}"));
        None
    });
    result.flatten().or_else(|| call(None)).unwrap_or_default()
}

/// The inode flags of the directory at DIR (a real path): Ok(None) where its
/// file system keeps none (or it isn't there).
fn dir_flags(dir: &Path) -> Result<Option<u32>, String> {
    use crate::load::unflag::{Flags, Kernel};
    match std::fs::File::open(dir) {
        Ok(dir) => Kernel.get(&dir).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// The directories of the partition mounted at BASE, every one the backup
/// covers, whose flags (`FLAGS_OF`, by real path) say they have an fscrypt
/// policy (`ENCRYPT_FL`), and those whose flags or entries couldn't be read
/// ("unknown" is not "no"); as paths relative to BASE.  `EasyOS` sets its
/// policies on `FSCRYPT_DIRS`, but easy.sfs ships fscryptctl and the ext4
/// has `encrypt`, so one may be on any directory.  The walk keeps to
/// BASE's file system (another mounted there isn't this backup's source)
/// and follows no symlink.  A name need not be UTF-8: it is made text only
/// to be shown.  A live `EasyOS` writes its session here: a directory that
/// was deleted or moved after its parent was listed is passed over (one
/// moved to where the walk has been already isn't seen).  BASE itself going
/// away is told, whenever it happens.
pub fn fscrypt_dirs(
    sys: &Sys,
    base: &str,
    flags_of: &dyn Fn(&Path) -> Result<Option<u32>, String>,
) -> (Vec<String>, Vec<String>) {
    // autorewritten
    use std::{io::ErrorKind::NotFound, os::unix::fs::MetadataExt};
    let (mut enc, mut unread) = (Vec::new(), Vec::new());
    let base = sys.p(base);
    let Ok(top) = std::fs::symlink_metadata(&base) else {
        return (enc, unread);
    };
    // Depth first, in name order: the next one is the last.
    let mut todo = vec![PathBuf::new()];
    let mut vanished = false;
    while let Some(rel) = todo.pop() {
        let dir = base.join(&rel);
        let shown = match rel.to_string_lossy() {
            r if r.is_empty() => "/".into(),
            r => r,
        };
        match flags_of(&dir) {
            // Everything below inherits the policy: named once.
            Ok(Some(flags)) if flags & ENCRYPT_FL != 0 => enc.push(shown.into_owned()),
            Ok(_) => {
                let (mut names, failed) = subdirs(&dir, top.dev());
                match failed {
                    Some(e) if e.kind() == NotFound && !rel.as_os_str().is_empty() => {
                        vanished = true;
                    }
                    Some(e) => unread.push(format!("{shown} ({e})")),
                    None => {}
                }
                names.sort_unstable();
                todo.extend(names.into_iter().rev().map(|n| rel.join(n)));
            }
            Err(e) => unread.push(format!("{shown} ({e})")),
        }
    }
    // They may have vanished with BASE itself.
    if vanished && !std::fs::symlink_metadata(&base).is_ok_and(|m| m.dev() == top.dev()) {
        unread.push("/ (it went away while it was read)".to_string());
    }
    (enc, unread)
}

/// The names of the directories in DIR on the file system DEV (no symlink
/// followed), and the error that ended the reading, if one did.
fn subdirs(dir: &Path, dev: u64) -> (Vec<OsString>, Option<std::io::Error>) {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return (names, Some(e)),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => return (names, Some(e)),
        };
        // One that can't be looked at any more is gone.
        if std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_dir() && m.dev() == dev) {
            names.push(entry.file_name());
        }
    }
    (names, None)
}

/// LIST, at most `FSCRYPT_SHOWN` of it, with how many more.
fn some_of(list: &[String]) -> String {
    let (shown, more) = list.split_at(list.len().min(FSCRYPT_SHOWN));
    let shown = shown.join(", ");
    match more.len() {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// What the live or offline caller knows of the running system.
struct Seen {
    live: bool,
    /// Live: `/etc/DISTRO_SPECS`.
    specs: Option<Specs>,
    pupstate: Option<Pupstate>,
    /// The kernel's command line's (live) or limine.conf's (offline).
    wkg: Wkg,
}

/// What was read off the partition.
struct Collected {
    wkg: Value,
    session: Value,
    distro: Value,
    os: Option<OsRelease>,
    arch: Option<String>,
}

/// Nothing read.
impl Default for Collected {
    fn default() -> Self {
        Self {
            wkg: Value::Null,
            session: Value::Null,
            distro: Value::Null,
            os: None,
            arch: None,
        }
    }
}

/// Reads the working directory DIR on the partition at BASE.
fn collect(sys: &Sys, base: &str, dir: &str, m: &Seen, said: &mut Said) -> Collected {
    // autorewritten
    let at = join(base, dir);
    let shown = match dir {
        "" => "/".to_string(),
        dir => format!("{dir}/"),
    };
    let w = WkgDir {
        sys,
        base,
        dir,
        at,
        shown,
    };
    let (specs, source) = w.release(m, said);
    check_specs(sys, &specs, &source, said);
    let wkg = w.wkg_json(&specs, m, said);
    let session = w.session_json(said);
    Collected {
        wkg,
        session,
        distro: distro_json(&specs, &source),
        os: Some(os_release(&specs)),
        arch: Some("x86_64".into()),
    }
}

/// The release in `DISTRO_SPECS`, read in SOURCE, checked: `EasyOS` 7.5 for
/// amd64, 7.5.3 the one tried.
fn check_specs(sys: &Sys, specs: &Specs, source: &str, said: &mut Said) {
    // autorewritten
    if !specs.is_easyos() {
        said.refuse(
            code::DISTRO,
            format!(
                "EasyOS: {source} has no DISTRO_NAME_NORMAL='EasyOS', so which system this is \
                 isn't known"
            ),
        );
    }
    let in_series = |v: &str| v.strip_prefix(SERIES).is_some_and(|v| v.starts_with('.'));
    match specs.version.as_deref() {
        None => said.refuse(
            code::DISTRO,
            format!("EasyOS: no DISTRO_VERSION in {source}"),
        ),
        Some(v) if !in_series(v) => said.refuse(
            code::DISTRO,
            format!(
                "EasyOS: DISTRO_VERSION is {v}: bko-holt supports EasyOS {SERIES} (Excalibur, \
                 checked on {CHECKED}) only"
            ),
        ),
        Some(CHECKED) => {}
        Some(v) => said.warn(
            sys,
            code::VERSION,
            format!(
                "EasyOS: this is {v}; bko-holt's EasyOS support was checked on {CHECKED} (the \
                 layout, the session and Limine's files are read as 7.5.3 has them)"
            ),
        ),
    }
    if let Some(arch) = specs.target_arch.as_deref().filter(|a| *a != "amd64") {
        said.refuse(
            code::DISTRO,
            format!("EasyOS: DISTRO_TARGETARCH is {arch}: only amd64 is supported"),
        );
    }
}

/// boot.easyos.distro: the release, read in SOURCE.
fn distro_json(specs: &Specs, source: &str) -> Value {
    // autorewritten
    Obj::new()
        .set("source", source)
        .set("name", specs.name.clone())
        .set("name_normal", specs.name_normal.clone())
        .set("version", specs.version.clone())
        .set("binary_compat", specs.binary_compat.clone())
        .set("compat_version", specs.compat_version.clone())
        .set("target_arch", specs.target_arch.clone())
        .build()
}

/// The working directory DIR on the partition at BASE.
struct WkgDir<'a> {
    sys: &'a Sys,
    base: &'a str,
    dir: &'a str,
    /// Its path here.
    at: String,
    /// It in a message, with its slash.
    shown: String,
}

impl WkgDir<'_> {
    /// The path here of its file REL.
    fn path(&self, rel: &str) -> String {
        join(&self.at, rel)
    }

    /// The release, and where that was read: live `/etc/DISTRO_SPECS`;
    /// offline the initrd's (a plain cpio), which says which sfs it mounts.
    fn release(&self, m: &Seen, said: &mut Said) -> (Specs, String) {
        // autorewritten
        if m.live {
            let specs = m.specs.clone().unwrap_or_default();
            return (specs, DISTRO_SPECS.to_string());
        }
        let initrd = format!("{}{INITRD}", self.shown);
        let cpio = self.sys.read_bytes(&self.path(INITRD));
        if let Some(text) = cpio.as_deref().and_then(initrd_specs) {
            return (parse_specs(&text), format!("{initrd} etc/DISTRO_SPECS"));
        }
        said.refuse(
            code::DISTRO,
            format!(
                "EasyOS: {initrd} isn't a plain cpio with etc/DISTRO_SPECS (as 7.5.3's is), so \
                 which release it boots, and so which sfs, isn't known"
            ),
        );
        (Specs::default(), initrd)
    }

    /// boot.easyos.wkg, with what refuses the dump in it: a file the boot
    /// needs missing, lockdown, an fscrypt policy, the session in zram.
    fn wkg_json(&self, specs: &Specs, m: &Seen, said: &mut Said) -> Value {
        // autorewritten
        let (sys, shown) = (self.sys, &self.shown);
        let [kernel, initrd, sfs] = self.boot_files(specs, said);
        if self.has(LOCKDOWN) {
            said.refuse(
                code::LOCKDOWN,
                format!(
                    "EasyOS: {shown}{LOCKDOWN} is there: the next boot runs in lockdown (the \
                     working partition unmounted, everything in RAM), so nothing of it would be \
                     on the disk; remove it (the initrd menu's \"Remove lockdown\") and dump then"
                ),
            );
        }
        let fscrypt = self.check_fscrypt(said);
        let zramtl = sys.read(&self.path(ZRAMTL));
        if m.live {
            let unknown = Pupstate::default();
            let pupstate = m.pupstate.as_ref().unwrap_or(&unknown);
            if let Some(why) = zram_refusal(zramtl.as_deref(), pupstate) {
                said.refuse(code::ZRAM, why);
            }
        }
        let fsckme = self.has(FSCKME);
        if !m.live && fsckme {
            said.warn(
                sys,
                code::UNCLEAN,
                format!(
                    "EasyOS: {shown}{FSCKME} is there: EasyOS wasn't shut down cleanly, so the \
                     session may be as a power cut left it"
                ),
            );
        }
        // A second look, after the walk: what the dump records.
        let lockdown = self.has(LOCKDOWN);
        // Whether the partition's root has lost+found: the image's ext4
        // (made by its author) has none, and load's mke2fs makes one, which
        // load then removes (load/easyos.rs, `lost_found_cmd`).
        let lost_found = self.is_real_dir(&join(self.base, "lost+found"));
        Obj::new()
            .set("read", true)
            .set("kernel", kernel)
            .set("initrd", initrd)
            .set("sfs", sfs)
            .set("zramtl", zramtl.as_deref().map(str::trim))
            .set("lockdown_flg", lockdown)
            .set("fsckme_flg", fsckme)
            .set("root_lost_found", lost_found)
            .set("fscrypt", fscrypt)
            .build()
    }

    /// The kernel, the initrd and the sfs the initrd mounts (SPECS's: where
    /// the first boot moved it, else, never booted, easy.sfs in the
    /// directory).
    fn boot_files(&self, specs: &Specs, said: &mut Said) -> [Value; 3] {
        // autorewritten
        let shown = &self.shown;
        let kernel = self.file_json(KERNEL);
        let initrd = self.file_json(INITRD);
        let moved = specs.sfs_rel();
        let sfs = moved
            .as_deref()
            .map(|rel| self.file_json(rel))
            .filter(|sfs| !sfs.is_null())
            .unwrap_or_else(|| self.file_json(IMAGE_SFS));
        for (file, what) in [(&kernel, KERNEL), (&initrd, INITRD)] {
            if file.is_null() {
                said.refuse(
                    code::NOT_EASYOS,
                    format!("EasyOS: the working directory {shown} has no {what}"),
                );
            }
        }
        if sfs.is_null() {
            let moved = moved.map_or_else(
                || "sfs/easyos/<compat>/<release>/easy_<version>_<arch>.sfs".to_string(),
                |rel| join(self.dir, &rel),
            );
            said.refuse(
                code::NOT_EASYOS,
                format!(
                    "EasyOS: the working directory {shown} has neither {IMAGE_SFS} nor {moved}: \
                     the sfs this initrd mounts isn't there"
                ),
            );
        }
        [kernel, initrd, sfs]
    }

    /// The path in the partition, size and SHA-256 of the directory's file
    /// REL, or null when it isn't one.
    fn file_json(&self, rel: &str) -> Value {
        // autorewritten
        let (sys, abs) = (self.sys, self.path(rel));
        if !sys.is_file(&abs) || sys.readlink(&abs).is_some() {
            return Value::Null;
        }
        Obj::new()
            .set("path", join(self.dir, rel))
            .set("size_bytes", sys.file_size(&abs))
            .set("sha256", crate::bytes::sha256_file(&sys.p(&abs)).ok())
            .build()
    }

    /// The directories with an fscrypt policy, of every one of the
    /// partition: the backup is all of it.
    fn check_fscrypt(&self, said: &mut Said) -> Vec<String> {
        // autorewritten
        let (enc, unread) = fscrypt_dirs(self.sys, self.base, &dir_flags);
        if !enc.is_empty() {
            said.refuse(
                code::FSCRYPT,
                format!(
                    "EasyOS: an fscrypt policy (EasyOS's folder encryption, set with a boot \
                     password, or fscryptctl's) is on the working partition's {}: the files \
                     there are kept encrypted on the disk, under keys of that password, and a \
                     restore can't make the same encrypted names, contents and policies again, \
                     so it wouldn't be the source's; bko-holt supports EasyOS installed with no \
                     password (ENTER at the first boot's password prompt) and no other policy",
                    some_of(&enc)
                ),
            );
        }
        if !unread.is_empty() {
            said.refuse(
                code::FSCRYPT,
                format!(
                    "EasyOS: whether the working partition's {} has an fscrypt policy couldn't be \
                     read (its inode flags or its entries), so whether the backup would be of \
                     encrypted files isn't known",
                    some_of(&unread)
                ),
            );
        }
        enc
    }

    /// boot.easyos.session: the overlay's upper and its work directory.
    fn session_json(&self, said: &mut Said) -> Value {
        // autorewritten
        let (sys, shown) = (self.sys, &self.shown);
        let upper = self.path(UPPER);
        let work = self.path(TEMPWORK);
        if !self.is_real_dir(&upper) {
            said.refuse(
                code::SESSION,
                format!(
                    "EasyOS: the working directory {shown} has no {UPPER}/: EasyOS hasn't booted \
                     from it, or this is an older layout (before 2025's .session/session1)"
                ),
            );
        }
        // overlayfs's own work/ (and whatever a boot left): load restores it
        // empty, as EasyOS's initrd empties it at each boot; said, no warning.
        let work_entries = sys.list(&work);
        let count = if sys.is_dir(&upper) {
            crate::puppy::count_upper(&sys.p(&upper))
        } else {
            None
        };
        let count = count.as_ref();
        Obj::new()
            .set("upper", sys.is_dir(&upper))
            .set("tempwork", sys.is_dir(&work))
            .set("tempwork_entries", work_entries)
            .set("upper_entries", count.map(|c| c.entries))
            .set("whiteouts", count.map(|c| c.whiteouts))
            .set("other_devices", count.map(|c| c.other_devices))
            .build()
    }

    fn has(&self, rel: &str) -> bool {
        self.sys.exists(&self.path(rel))
    }

    /// Whether ABS is a directory, and no link to one.
    fn is_real_dir(&self, abs: &str) -> bool {
        self.sys.is_dir(abs) && self.sys.readlink(abs).is_none()
    }
}

// ---- the FAT and the sources ----------------------------------------------

/// The most read of a file on the FAT; a larger one is as one not there.
const ESP_FILE_MAX: u64 = 64 << 20;

/// The FAT's part of boot.easyos, read off the partition P of the disk at
/// `DISK_PATH` (`crate::fatfs`): Limine's files, each's SHA-256, and what
/// limine.conf's command lines name.
fn esp_json(sys: &Sys, disk_path: &str, p: &Value) -> Value {
    // autorewritten
    let base = Obj::new()
        .set("device", name(p))
        .set("fstype", fstype(p))
        .set("volume_id", s(p, &["content", "uuid"]))
        .set("label", s(p, &["content", "label"]));
    let start = p.get_u64("start_bytes").unwrap_or(0);
    let Some((src, start)) = sys.open_part(&node(p), disk_path, start) else {
        return base.set("read", false).build();
    };
    let part = crate::bytes::OffsetSource {
        inner: &src,
        start,
        len: p.get_u64("size_bytes").unwrap_or(0),
    };
    let vol = match crate::fatfs::Volume::open(&part) {
        Ok(vol) => vol,
        Err(e) => {
            sys.warn(format!(
                "EasyOS: the FAT {} can't be read ({e}), so boot.easyos doesn't say what it holds",
                name(p)
            ));
            return base.set("read", false).build();
        }
    };
    let bytes = |path: &str| {
        let entry = vol.find(path).ok()??;
        vol.read_file(&entry, ESP_FILE_MAX).ok()
    };
    let file = |path: &str| {
        bytes(path).map(|b| {
            Obj::new()
                .set("size_bytes", b.len())
                .set("sha256", crate::bytes::sha256_hex(&b))
                .build()
        })
    };
    let wkgs = bytes(LIMINE_CONF)
        .map(|b| limine_wkgs(&String::from_utf8_lossy(&b)))
        .unwrap_or_default();
    let uuids = distinct(wkgs.iter().filter_map(|w| w.uuid.as_ref()));
    let dirs = distinct(wkgs.iter().filter_map(|w| w.dir.as_ref()));
    base.set("read", true)
        .set("limine_conf", file(LIMINE_CONF))
        .set("limine_wkg_uuids", uuids)
        .set("limine_wkg_dirs", dirs)
        .set("bootx64", file(BOOTX64))
        .set("bootia32", file(BOOTIA32))
        .set("limine_bios_sys", file(LIMINE_BIOS))
        .build()
}

/// ITEMS in their order, each once.
fn distinct<'a>(items: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    let mut out = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// One of the tree's roots in boot.easyos.partitions.
fn part_json(role: &str, disk: &Value, p: &Value, at: &str) -> Value {
    // autorewritten
    let field = |k: &str| p.get(k).cloned();
    Obj::new()
        .set("role", role)
        .set("device", name(p))
        .set("disk", name(disk))
        .set("number", field("number"))
        .set("type", field("type"))
        .set("bootable", field("bootable"))
        .set("start_bytes", field("start_bytes"))
        .set("size_bytes", field("size_bytes"))
        .set("fstype", fstype(p))
        .set("fs_label", s(p, &["content", "label"]))
        .set("fs_uuid", s(p, &["content", "uuid"]))
        .set("at", at)
        .set("mounted_there", mounted_at(p).iter().any(|m| m == at))
        .build()
}

const WKG_NOTE: &str = "EasyOS: the working partition (the ext4 EasyOS has at /mnt/<its name>): \
    the working directory's vmlinuz, initrd, sfs files, releases, containers, files and the \
    session, whose .session/session1 is the running system's overlay upper (its 0:0 \
    character-device whiteouts and trusted.overlay.* xattrs kept as they are; read as root) and \
    whose .session/tempwork load restores empty. Read here, never through the merged /";
const ESP_NOTE: &str = "EasyOS: the FAT (p1: Limine, limine.conf, EFI/BOOT), which EasyOS mounts \
    nowhere: mounted read-only here for the backup and unmounted after (one mounted elsewhere is \
    read there)";

/// The backup's sources: the two roots, sorted by path.  LIVE: the ext4
/// where `EasyOS` has it; else with the mount a backup makes for it.
fn sources_of(f: &Found, at: &str, live: bool) -> Vec<BackupSource> {
    let mut out = vec![wkg_source(&f.wkg, at, live)];
    out.extend(f.esp.as_ref().map(esp_source));
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The working partition P as a source at AT: read there where it is
/// mounted there LIVE, else mounted there read-only by the backup.
fn wkg_source(p: &Value, at: &str, live: bool) -> BackupSource {
    // autorewritten
    let ty = fstype(p);
    let there = live && mounted_at(p).iter().any(|m| m == at);
    BackupSource {
        path: at.to_string(),
        from: there.then(|| at.to_string()),
        mount: (!there).then(|| MountHint {
            device: node(p),
            fstype: ty.to_string(),
            options: crate::rolog::clean_options(ty).to_string(),
            command: crate::rolog::hint_command(ty, &node(p), at),
        }),
        device: Some(name(p)),
        fstype: ty.to_string(),
        source: node(p),
        subvol: None,
        note: Some(WKG_NOTE.to_string()),
    }
}

/// The FAT P as a source: read where it is mounted (at its own place, if
/// it is there too), else mounted at `ESP_AT` by the backup.
fn esp_source(p: &Value) -> BackupSource {
    // autorewritten
    let mounted = mounted_at(p);
    let own = mounted.iter().find(|m| *m == ESP_AT);
    let from = own.or_else(|| mounted.first()).cloned();
    BackupSource {
        path: ESP_AT.to_string(),
        mount: from.is_none().then(|| MountHint {
            device: node(p),
            fstype: fstype(p).to_string(),
            options: HINT_VFAT_OPTIONS.to_string(),
            command: None,
        }),
        from,
        device: Some(name(p)),
        fstype: fstype(p).to_string(),
        source: node(p),
        subvol: None,
        note: Some(ESP_NOTE.to_string()),
    }
}

// ---- the dump --------------------------------------------------------------

/// boot.easyos and what goes with it in the rest of the dump.
pub struct Dump {
    pub json: Value,
    /// `storage.backup_sources`: the two roots, in place of the mounts'.
    pub sources: Vec<BackupSource>,
    /// The tree's devices (kernel names).
    pub devices: Vec<String>,
    /// os-release made from `DISTRO_SPECS`, and the architecture.
    pub os: Option<OsRelease>,
    pub arch: Option<String>,
    pub refusals: Vec<String>,
}

/// The dump of boot.easyos O, with SAID at its end; nothing in the rest.
fn finish(o: Obj, said: &Said) -> Dump {
    // autorewritten
    let codes = |list: &[(&'static str, String)]| list.iter().map(|(c, _)| *c).collect::<Vec<_>>();
    let refusals: Vec<String> = said.refusals.iter().map(|(_, msg)| msg.clone()).collect();
    let json = o
        .set("refusals", refusals.clone())
        .set("refusal_codes", codes(&said.refusals))
        .set("warning_codes", codes(&said.warnings))
        .build();
    Dump {
        json,
        sources: Vec::new(),
        devices: Vec::new(),
        os: None,
        arch: None,
        refusals,
    }
}

/// A dump refused, for what SAID has, with nothing read of the working partition.
fn refused(live: bool, said: &Said) -> Dump {
    finish(Obj::new().set("live", live), said)
}

/// The dump of the partitions F, with what SAID has of them already.
fn build(sys: &Sys, f: &Found, mut said: Said, m: &Seen) -> Dump {
    // autorewritten
    let esp = f.esp.as_ref().map(|p| {
        let esp = esp_json(sys, &node(&f.disk), p);
        check_fat(&esp, &name(p), &mut said);
        esp
    });
    let wkg_name = name(&f.wkg);
    let dir = m.wkg.dir.as_deref().unwrap_or_default();
    if !crate::puppy::safe_rel(dir) {
        // Refused before anything is read under it.
        said.refuse(
            code::NOT_EASYOS,
            format!("EasyOS: wkg_dir {dir:?} has characters load doesn't put in a glob or a path"),
        );
        return refused(m.live, &said);
    }
    let Some(at) = wkg_at(&f.wkg) else {
        said.refuse(
            code::LAYOUT,
            format!(
                "EasyOS: the working partition's name {wkg_name:?} isn't one load puts in a path"
            ),
        );
        return refused(m.live, &said);
    };
    let collected = collect_at(sys, &f.wkg, &at, dir, m, &mut said);
    check_limine_uuids(sys, esp.as_ref(), &fs_uuid(&f.wkg), &mut said);
    let mut partitions = Vec::new();
    if let Some(p) = &f.esp {
        partitions.push(part_json("esp", &f.disk, p, ESP_AT));
    }
    partitions.push(part_json("wkg", &f.disk, &f.wkg, &at));
    let (areas, areas_error) = match crate::tinyhat::boot_areas_of(sys, &f.disk) {
        Ok(areas) => (Some(areas), None),
        Err(why) => (None, Some(why)),
    };
    let json = Obj::new()
        .set("live", m.live)
        .set("disk", name(&f.disk))
        .set("wkg_uuid", m.wkg.uuid.clone())
        .set("wkg_dir", dir)
        .set("wkg_at", at.as_str())
        .set("partitions", partitions)
        .set("pupstate", m.pupstate.as_ref().map(pupstate_json))
        .set("distro", collected.distro)
        .set("wkg", collected.wkg)
        .set("session", collected.session)
        .set("esp", esp)
        .set("boot_areas", areas)
        .set_some("boot_areas_error", areas_error);
    let sources = sources_of(f, &at, m.live);
    Dump {
        devices: sources.iter().filter_map(|x| x.device.clone()).collect(),
        sources,
        os: collected.os,
        arch: collected.arch,
        ..finish(json, &said)
    }
}

/// Refuses the FAT KNAME that couldn't be read, or hasn't what Limine boots
/// by, as ESP (`esp_json`) says.
fn check_fat(esp: &Value, kname: &str, said: &mut Said) {
    // autorewritten
    let has = |key: &str| esp.get(key).is_some_and(|file| !file.is_null());
    if esp.get_bool("read") != Some(true) {
        said.refuse(
            code::FAT,
            format!(
                "EasyOS: the FAT {kname} couldn't be read, so what boots this install isn't known"
            ),
        );
    } else if !has("limine_conf") || !has("bootx64") {
        said.refuse(
            code::FAT,
            format!(
                "EasyOS: the FAT {kname} has no {LIMINE_CONF} or no {BOOTX64}: not the Limine the \
                 EasyOS image boots by"
            ),
        );
    }
}

/// Warns when Limine's command lines (ESP's, `esp_json`) name another UUID
/// than the working partition's, UUID.
fn check_limine_uuids(sys: &Sys, esp: Option<&Value>, uuid: &str, said: &mut Said) {
    // autorewritten
    let named = esp.map_or(&[][..], |esp| esp.arr_at(&["limine_wkg_uuids"]));
    let named = named.iter().filter_map(Value::as_str);
    let other: Vec<&str> = named.filter(|u| *u != uuid).collect();
    if !other.is_empty() {
        said.warn(
            sys,
            code::UUID_MISMATCH,
            format!(
                "EasyOS: limine.conf names wkg_uuid={} where the working partition is {uuid}: \
                 restored as it is, it finds nothing there",
                other.join(", ")
            ),
        );
    }
}

/// Reads the directory DIR of the working partition WKG, whose place is AT;
/// refused where it can't be.
fn collect_at(sys: &Sys, wkg: &Value, at: &str, dir: &str, m: &Seen, said: &mut Said) -> Collected {
    // autorewritten
    if m.live && !mounted_at(wkg).iter().any(|x| x == at) {
        // Refused, and not read: live, a mount of dump's own would be of a
        // device the running system may be writing, and under RUN_DIR,
        // which on EasyOS is a directory of the session (no tmpfs).
        said.refuse(
            code::WKG_NOT_MOUNTED,
            format!(
                "EasyOS: {} isn't mounted at {at}, where EasyOS's initrd mounts the working \
                 partition: not a running EasyOS as this module knows it",
                name(wkg)
            ),
        );
        return Collected::default();
    }
    let mut log = Vec::new();
    let place = if m.live { at } else { "" };
    let collected = with_read(sys, wkg, place, "wkg", &mut log, |base| {
        let base = base?;
        if crate::puppy::is_installed_root(sys, base) {
            said.refuse(
                code::INSTALLED_ROOT,
                format!(
                    "EasyOS: {} holds an EasyOS working directory but is itself another system's \
                     installed root (/etc/fstab and an os-release): bko-holt backs up that \
                     installed system, not EasyOS run from files on it",
                    name(wkg)
                ),
            );
            return Some(Collected::default());
        }
        Some(collect(sys, base, dir, m, said))
    });
    if collected.is_none() && log.is_empty() {
        said.refuse(
            code::WKG_UNREAD,
            format!(
                "EasyOS: {} couldn't be read (not mounted at {at}, and a read-only mount failed or \
                 dump isn't root)",
                name(wkg)
            ),
        );
    }
    for why in log {
        said.refuse(code::FS_LOG, why);
    }
    collected.unwrap_or_default()
}

fn pupstate_json(p: &Pupstate) -> Value {
    // autorewritten
    Obj::new()
        .set("wkg_uuid", p.wkg_uuid.clone())
        .set("wkg_dev", p.wkg_dev.clone())
        .set("wkg_fs", p.wkg_fs.clone())
        .set("wkg_dir", p.wkg_dir.clone())
        .set("eosmode", p.eosmode)
        .set("eos_top_level_zram", p.top_level_zram.clone())
        .set("boot_lock", p.boot_lock.clone())
        .build()
}

/// The live input from the report.
pub struct LiveInput<'a> {
    pub disks: &'a [Value],
    pub mounts: &'a [Mount],
    /// The generic `backup_sources`, for the warning about what isn't in the tree.
    pub sources: &'a [BackupSource],
    pub own: &'a crate::covered::OwnPlaces<'a>,
}

/// boot.easyos of a running `EasyOS` (`is_easyos`), None for any other
/// system.
pub fn live(sys: &Sys, i: &LiveInput<'_>) -> Option<Dump> {
    // autorewritten
    let specs = parse_specs(&sys.read(DISTRO_SPECS)?);
    if !specs.is_easyos() {
        return None;
    }
    let mut said = Said::default();
    let cmdline = parse_cmdline(&sys.read(CMDLINE).unwrap_or_default());
    let pupstate = parse_pupstate(&sys.read(PUPSTATE).unwrap_or_default());
    if let Some(lock) = &pupstate.boot_lock {
        said.refuse(
            code::LOCKDOWN,
            format!(
                "EasyOS: this boot runs in lockdown (PUPSTATE's BOOT_LOCK={lock}): the working \
                 partition is unmounted and everything is in RAM, so nothing of the running \
                 system is on the disk"
            ),
        );
    }
    let wkg = Wkg {
        uuid: cmdline.uuid,
        dir: cmdline.dir.or_else(|| pupstate.wkg_dir.clone()),
    };
    let found = find_live(sys, i.disks, &wkg, &pupstate, &mut said);
    if let Some((f, at)) = found.as_ref().and_then(|f| Some((f, wkg_at(&f.wkg)?))) {
        // Another disk over one of the two: refused before it is read there.
        let sources = sources_of(f, &at, true);
        let hidden = i.own.refusals("EasyOS", &sources);
        if !hidden.is_empty() {
            for why in hidden {
                said.refuse(code::COVERED, why);
            }
            return Some(Dump {
                sources,
                ..refused(true, &said)
            });
        }
        let dir = join(&at, wkg.dir.as_deref().unwrap_or_default());
        check_root_upper(i.mounts, &join(&dir, UPPER), &mut said);
    }
    let seen = Seen {
        live: true,
        specs: Some(specs),
        pupstate: Some(pupstate),
        wkg,
    };
    let mut dump = match &found {
        Some(f) => build(sys, f, said, &seen),
        None => refused(true, &said),
    };
    warn_of_other_mounts(sys, i, &mut dump);
    Some(dump)
}

/// The partitions of the running `EasyOS`, by the kernel's command line
/// (WKG); PUPSTATE's other name for the working partition warned of.
fn find_live(
    sys: &Sys,
    disks: &[Value],
    wkg: &Wkg,
    pupstate: &Pupstate,
    said: &mut Said,
) -> Option<Found> {
    // autorewritten
    let Some(uuid) = &wkg.uuid else {
        said.refuse(
            code::CMDLINE,
            "EasyOS: the kernel's command line has no wkg_uuid= (or an empty one; Limine's \
             limine.conf of the EasyOS image names the working partition by its UUID): bko-holt \
             reads EasyOS booted from its image's working partition only",
        );
        return None;
    };
    let found = find(disks, uuid, said)?;
    let kname = name(&found.wkg);
    if let Some(dev) = pupstate.wkg_dev.as_ref().filter(|dev| **dev != kname) {
        said.warn(
            sys,
            code::WKG_DEV,
            format!(
                "EasyOS: PUPSTATE's WKG_DEV is {dev}, but the partition with wkg_uuid= is {kname}"
            ),
        );
    }
    Some(found)
}

/// The upper of the overlay at / must be WANT, the session on the working
/// partition: in zram mode it is zram's, the session a lower layer.
fn check_root_upper(mounts: &[Mount], want: &str, said: &mut Said) {
    // autorewritten
    match root_upper(mounts) {
        Some(upper) if upper.trim_end_matches('/') == want => {}
        Some(upper) => said.refuse(
            code::SESSION,
            format!(
                "EasyOS: the overlay at / has its upper at {upper}, not {want}: the session isn't \
                 written straight to the disk (zram mode, or a layout bko-holt doesn't know), so \
                 the disk isn't the running system"
            ),
        ),
        None => said.refuse(
            code::SESSION,
            "EasyOS: / isn't an overlay with an upper layer: not EasyOS running from its working \
             partition",
        ),
    }
}

/// The overlay mounted at `/`'s upper directory, from its options.
fn root_upper(mounts: &[Mount]) -> Option<&str> {
    let overlay = |m: &&Mount| m.target == "/" && m.fstype == "overlay";
    let root = mounts.iter().rev().find(overlay)?;
    let mut options = root.super_options.split(',');
    options.find_map(|o| o.strip_prefix("upperdir="))
}

/// Every other file system mounted: not in DUMP's tree, said now.
fn warn_of_other_mounts(sys: &Sys, i: &LiveInput<'_>, dump: &mut Dump) {
    // autorewritten
    let in_tree = |x: &BackupSource| x.device.as_ref().is_some_and(|d| dump.devices.contains(d));
    let others = i.sources.iter().filter(|x| !in_tree(x));
    let others: Vec<_> = others.filter(|x| !i.own.hides(&x.path)).collect();
    for x in &others {
        sys.warn(format!(
            "EasyOS: {} ({}) is not in the backup tree, which is the working partition and the \
             FAT only (docs/design/easyos.md); its files are not backed up",
            x.path,
            x.device.as_deref().unwrap_or(&x.source)
        ));
    }
    if !others.is_empty() {
        let codes = dump.json.get_mut("warning_codes");
        if let Some(codes) = codes.and_then(Value::as_array_mut) {
            codes.push(code::OTHER_MOUNT.into());
        }
    }
}

/// What the FATs' limine.conf name on disks read offline.
#[derive(Default)]
struct Looked {
    /// The working partitions found: the UUID and the directory of each.
    hits: Vec<(String, String)>,
    /// Why others weren't read.
    log: Vec<String>,
    /// Directories load wouldn't make a path of, so not looked in.
    unsafe_dirs: Vec<String>,
}

impl Looked {
    /// Looks at the working partitions that the FAT of disk D names, each
    /// mounted read-only for it.
    fn look(&mut self, sys: &Sys, d: &Value, fat: &Value) {
        // autorewritten
        let esp = esp_json(sys, &node(d), fat);
        let uuids = esp.arr_at(&["limine_wkg_uuids"]).iter();
        let dir = s(&esp, &["limine_wkg_dirs", "0"]).unwrap_or("easyos");
        for uuid in uuids.filter_map(Value::as_str) {
            let Some(p) = parts(d).find(|p| fs_uuid(p) == uuid && fstype(p) == "ext4") else {
                continue;
            };
            if !crate::puppy::safe_rel(dir) {
                // Not listed: a path load wouldn't make isn't read.
                if !self.unsafe_dirs.iter().any(|x| x == dir) {
                    self.unsafe_dirs.push(dir.to_string());
                }
                continue;
            }
            let tag = format!("probe-{}", name(p));
            let is_wkg = with_read(sys, p, "", &tag, &mut self.log, |base| {
                base.is_some_and(|base| is_wkg_dir(&sys.list(&join(base, dir))))
            });
            if is_wkg && !self.hits.iter().any(|(x, _)| x == uuid) {
                self.hits.push((uuid.to_string(), dir.to_string()));
            }
        }
    }
}

/// boot.easyos of the disks DISKS read offline (`dump --disk`), None when no
/// disk holds `EasyOS`'s image.  The FAT's limine.conf says which partition
/// (`wkg_uuid=`) and directory (`wkg_dir=`); the partition is mounted
/// read-only to look (`crate::rolog`).
pub fn offline(sys: &Sys, disks: &[Value]) -> Option<Dump> {
    // autorewritten
    let mut looked = Looked::default();
    for d in disks.iter().filter(|d| may_be_easyos_disk(d)) {
        for fat in parts(d).filter(|p| is_fat(p)) {
            looked.look(sys, d, fat);
        }
    }
    let mut said = Said::default();
    if looked.hits.len() > 1 {
        let uuids: Vec<&str> = looked.hits.iter().map(|(uuid, _)| uuid.as_str()).collect();
        said.refuse(
            code::DUPLICATE,
            format!(
                "EasyOS: {} EasyOS working partitions on the disks ({}): dump --disk the disk of \
                 one",
                uuids.len(),
                uuids.join(", ")
            ),
        );
        return Some(refused(false, &said));
    }
    let Some((uuid, dir)) = looked.hits.pop() else {
        for dir in looked.unsafe_dirs {
            said.refuse(
                code::NOT_EASYOS,
                format!(
                    "EasyOS: limine.conf's wkg_dir {dir:?} has characters load doesn't put in a \
                     glob or a path; the working partition wasn't read"
                ),
            );
        }
        for why in looked.log {
            let why = why.strip_prefix("EasyOS: ").unwrap_or(&why);
            said.refuse(
                code::FS_LOG,
                format!("while looking for EasyOS's working partition: {why}"),
            );
        }
        return (!said.refusals.is_empty()).then(|| refused(false, &said));
    };
    let Some(found) = find(disks, &uuid, &mut said) else {
        return Some(refused(false, &said));
    };
    let seen = Seen {
        live: false,
        specs: None,
        pupstate: None,
        wkg: Wkg {
            uuid: Some(uuid),
            dir: Some(dir),
        },
    };
    Some(build(sys, &found, said, &seen))
}

/// BOOT (the dump's boot section) with boot.easyos in it.
pub fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("easyos", d.json.clone());
    }
    boot
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fatfs::testimg;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// `EasyOS` 7.5.3's `/etc/DISTRO_SPECS` (easy.sfs's and the initrd's), the
    /// fields read.
    pub(crate) const SPECS: &str = "#One or more words that identify this distribution:\nDISTRO_NAME='Easy Excalibur64'\nDISTRO_NAME_LONG='Easy Excalibur64'\nDISTRO_NAME_NORMAL='EasyOS'\nDISTRO_NAME_SHORT='Easy'\n#version number of this distribution:\nDISTRO_VERSION=7.5.3\nDISTRO_BINARY_COMPAT='devuan'\nDISTRO_FILE_PREFIX='excalibur64'\nDISTRO_COMPAT_VERSION='excalibur'\nDISTRO_TARGETARCH='amd64'\nDISTRO_DB_SUBNAME='excalibur'\n";
    /// easy.sfs's /etc/os-release: Devuan's.
    pub(crate) const DEVUAN: &str = "PRETTY_NAME=\"Devuan GNU/Linux 6 (excalibur)\"\nNAME=\"Devuan GNU/Linux\"\nVERSION_ID=\"6\"\nVERSION=\"6 (excalibur)\"\nVERSION_CODENAME=\"excalibur\"\nID=devuan\nID_LIKE=debian\n";
    /// The image's limine.conf.
    pub(crate) fn limine_conf(uuid: &str) -> String {
        format!(
            "timeout: 0\n\n/EasyOS 7.5.3\n    protocol: linux\n    kernel_path: boot(2):/easyos/vmlinuz\n    cmdline: rw intel_iommu=igfx_off wkg_uuid={uuid} wkg_dir=easyos/\n"
        )
    }
    /// PUPSTATE as inc/15prepare-switch writes it, session on the disk.
    pub(crate) fn pupstate(dev: &str, uuid: &str, eosmode: u32, zram: u32) -> String {
        format!(
            "PUPMODE=6\nEOSMODE={eosmode}\nWKG_UUID='{uuid}'\nWKG_DEV='{dev}'\nWKG_FS='ext4'\nWKG_DIR='easyos/'\nQSFS_PATH='/mnt/{dev}/easyos/releases/easy-7.5.3/'\nWKGDRV_SPEED=12\nEXTRASFSLIST=''\nEOS_TOP_LEVEL_ZRAM='{zram}'\nEOS_SUPPORT_CONTAINERS='1'\nEOS_LAYERFS='overlay'\nBOOT_PW_FLG=''\nBOOT_CAPS_DROPPED=''\n"
        )
    }

    /// A newc cpio of FILES (name, bytes), as the initrd is.
    pub(crate) fn cpio(files: &[(&str, &[u8])]) -> Vec<u8> {
        // autorewritten
        let mut out = Vec::new();
        let mut add = |name: &str, data: &[u8], mode: u32| {
            let (size, name_size) = (data.len(), name.len() + 1);
            let head = format!("070701{:08x}{mode:08x}{:016x}{:08x}{:08x}", 1, 0, 1, 0);
            out.extend(format!("{head}{size:08x}{:032x}{name_size:08x}{:08x}", 0, 0).bytes());
            for part in [&[name.as_bytes(), &[0]].concat(), data] {
                out.extend(part);
                out.resize(out.len().next_multiple_of(4), 0);
            }
        };
        add(".", b"", 0o40755);
        for (name, data) in files {
            add(name, data, 0o10_0644);
        }
        add("TRAILER!!!", b"", 0);
        out
    }

    const UUID: &str = "0be90b8b-f199-4087-a35e-8c30e52b6bf4";
    const SFS: &str = "sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs";
    /// The image on vda, live, as the dump's disks have it (' for ").
    const DISK: &str = "{'name': 'vda', 'partition_table': {'type': 'dos'}, 'partitions': [\
        {'name': 'vda1', 'number': 1, 'type': '0xef', 'bootable': true, 'start_lba': 8, 'start_bytes': 4096, \
        'size_bytes': 204800, 'mounted_at': [], 'content': {'type': 'vfat', 'uuid': '7F0F-41C8', \
        'label': 'EASYOS1'}}, {'name': 'vda2', 'number': 2, 'type': '0x83', 'bootable': false, \
        'start_lba': 408, 'start_bytes': 208896, 'size_bytes': 4096, 'mounted_at': ['/mnt', '/mnt/vda2'], \
        'content': {'type': 'ext4', 'uuid': '0BE90B8B-f199-4087-a35e-8c30e52b6bf4', 'label': 'easyos2'}}]}";
    const MOUNTS: &str = "\
        20 1 0:20 / / rw - overlay o rw,upperdir=/mnt/vda2/easyos/.session/session1,workdir=/w\n\
        21 20 254:2 / /mnt/vda2 rw - ext4 /dev/vda2 rw\n\
        22 20 254:1 / /esp rw - vfat /dev/vda1 rw\n";
    /// Where dump's own mounts go offline: vda2's and vda3's to look, and vda2's to read.
    const PROBE: &str = "/run/bko-holt/easyos-probe-vda2";
    const PROBE3: &str = "/run/bko-holt/easyos-probe-vda3";
    const OWN: &str = "/run/bko-holt/easyos-wkg";

    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    fn text(v: &Value) -> String {
        v.compact().replace('"', "'")
    }

    /// TABLE's rows, each of N cells between |, the last ones left out where empty.  A row is a
    /// line, which goes on in the next one after a \ at its end.  In a cell ~ is a newline (A=1~B=2),
    /// @U the image's UUID (`wkg_uuid=@U`), and & between two of a list; a change (`edit`) is one of:
    /// ```text
    /// /proc/cmdline: easyos/ => a;b   the first easyos/ in it made a;b (or gone: nothing after =>)
    /// W/.lockdown.flg = x             its text now x; W is the working directory
    /// W/initrd -> vmlinuz             now a link to vmlinuz
    /// W/sfs -                         gone, with all below it
    /// ```
    fn rows<const N: usize>(table: &str) -> Vec<[String; N]> {
        // autorewritten
        let table: String = table.split("\\\n").map(str::trim_start).collect();
        let lines = table.lines().map(str::trim).filter(|l| !l.is_empty());
        let row = |line: &str| {
            let line = line.replace("@U", UUID).replace('~', "\n");
            let cells = line.split('|').map(|c| c.trim_matches(' ').to_string());
            let mut cells: Vec<String> = cells.collect();
            cells.resize(cells.len().max(N), String::new());
            <[String; N]>::try_from(cells).expect(&line)
        };
        lines.map(row).collect()
    }

    /// What F makes of the first cell of each of TABLE's rows is the second, None being -.
    fn each(table: &str, f: impl Fn(&str) -> Option<String>) {
        for [given, want] in rows(table) {
            assert_eq!(f(&given).unwrap_or("-".into()), want, "{given}");
        }
    }

    /// That the texts SAID are those of WANT, a list of "CODE a part of the text", one for one;
    /// its codes (- is none), to compare with the dump's.
    fn check(case: &str, said: &[String], want: &str) -> String {
        let want = want.split(" & ").filter(|w| !w.is_empty());
        let want: Vec<_> = want.map(|w| w.split_once(' ').expect(w)).collect();
        let mut pairs = said.iter().zip(&want);
        let same = said.len() == want.len() && pairs.all(|(said, (_, part))| said.contains(part));
        assert!(same, "{case}: {said:#?}\nnot {want:#?}");
        let codes = want.iter().map(|(code, _)| *code).filter(|c| *c != "-");
        codes.collect::<Vec<_>>().join(" ")
    }

    /// TEXT with each of CHANGES made, "FROM => TO & FROM => TO".
    fn changed(text: &str, changes: &str) -> String {
        let changes = changes.split(" & ").filter_map(|c| c.split_once("=>"));
        changes.fold(text.to_string(), |text, (from, to)| {
            assert!(text.contains(from.trim()), "no {from}");
            text.replacen(from.trim(), to.trim_matches(' '), 1)
        })
    }

    /// Makes CHANGES (`rows`) in T, whose working directory is DIR.
    fn edit(t: &Tree, dir: &str, changes: &str) {
        // autorewritten
        for change in changes.split(" & ").filter(|c| !c.is_empty()) {
            let change = change.replace("W/", &format!("{dir}/"));
            if let Some(p) = change.strip_suffix(" -").map(|path| t.p(path)) {
                std::fs::remove_file(&p).unwrap_or_else(|_| std::fs::remove_dir_all(&p).unwrap());
            } else if let Some((path, target)) = change.split_once(" -> ") {
                t.symlink(path, target);
            } else if let Some((path, text)) = change.split_once(" = ") {
                t.file(path, text);
            } else {
                let (path, change) = change.split_once(": ").unwrap();
                let was = String::from_utf8(std::fs::read(t.p(path)).unwrap()).unwrap();
                t.file(path, changed(&was, change));
            }
        }
    }

    /// `EasyOS` on vda, the second of the disks, its files at each of DIRS, and a disk vdb; for
    /// `sys_of` the FAT's /conf and /efi, for `dump_of` /disks (a line each) and /mounts.
    fn tree(dirs: &[String]) -> Tree {
        // autorewritten
        let t = Tree::new("easyos-unit");
        for (disk, part, no) in [("vda", "vda2", "254"), ("vdb", "vdb2", "253")] {
            t.disk(disk, &format!("{no}:0"), &[0x5a; 8192], 512);
            t.partition(disk, part, &format!("{no}:2"), 2, 8, 8, &[]);
        }
        t.file("/disks", format!("{{'name': 'x'}}\n{DISK}"));
        t.file("/mounts", MOUNTS).file("/efi", "MZ64");
        t.file("/conf", limine_conf(UUID));
        t.file(CMDLINE, format!("rw wkg_uuid={UUID} wkg_dir=easyos/\n"));
        t.file(PUPSTATE, pupstate("vda2", UUID, 0, 0))
            .file(DISTRO_SPECS, SPECS);
        let initrd = cpio(&[("init", b"x"), ("etc/DISTRO_SPECS", SPECS.as_bytes())]);
        for d in dirs {
            t.file(&format!("{d}/initrd"), &initrd);
            t.file(&format!("{d}/.zramtl.flg"), "0\n");
            let others = ".session/session1/x releases/x .session/tempwork/work/x";
            for file in others.split(' ').chain([KERNEL, SFS, IMAGE_SFS]) {
                t.file(&format!("{d}/{file}"), file);
            }
        }
        t
    }

    /// T, with its FAT on /dev/vda1 unless something is there (its files, each a directory where the
    /// tree has none), and the commands that mount vda2 and vda3 read-only.  KIND: "once", those at
    /// `OWN` fail; "dirty", so are the journals; "dirty later", but until the first mount the
    /// kernel has vda2's file system.
    fn sys_of(t: &Tree, kind: &str) -> Sys {
        // autorewritten
        use crate::rolog::samples::{EXT_CLEAN, EXT_DIRTY};
        let file = |name: &str, path: &str| match std::fs::read(t.p(path)) {
            Ok(data) => testimg::file(name, data),
            Err(_) => testimg::dir(name, vec![]),
        };
        let boot = vec![file("BOOTX64.EFI", "/efi"), file("BOOTIA32.EFI", "/ia32")];
        let efi = testimg::dir("EFI", vec![testimg::dir("BOOT", boot)]);
        let bios = file("limine-bios.sys", "/bios");
        let small = testimg::Geometry {
            kind: crate::fatfs::Kind::Fat12,
            total: 400,
            spc: 1,
            reserved: 1,
            fatsz: 2,
            root_entries: 64,
            first: 2,
        };
        if !t.p("/dev/vda1").exists() {
            let nodes = [file("limine.conf", "/conf"), bios, efi];
            t.file("/dev/vda1", testimg::fat(small, 1, "EASYOS1", &nodes));
        }
        let journal = [EXT_CLEAN, EXT_DIRTY][usize::from(kind.starts_with("dirty"))];
        let mut runner = FakeRunner::default();
        let mounted = [("vda2", OWN), ("vda2", PROBE), ("vda3", PROBE3)];
        for (dev, at) in &mounted[usize::from(kind == "once")..] {
            let mount = format!("mount -t ext4 -o ro,noload,nodev,nosuid,noexec /dev/{dev} {at}");
            runner = runner.with(&format!("dumpe2fs -h /dev/{dev}"), journal);
            runner = runner.with(&mount, "").with(&format!("umount {at}"), "");
        }
        if kind == "dirty later" {
            let active = t.dir("/sys/fs/ext4/vda2").p("/sys/fs/ext4/vda2");
            runner.act = Some(std::rc::Rc::new(move |_: &str, _: &[(&str, &str)]| {
                let _ = std::fs::remove_dir(&active);
            }));
        }
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// The dump of T, "live" or offline with the mounts of `sys_of`'s KIND, and its warnings.
    #[cfg(target_os = "linux")]
    fn dump_of(t: &Tree, kind: &str) -> (Option<Dump>, Vec<String>) {
        // autorewritten
        let sys = sys_of(t, kind);
        let disks: Vec<Value> = sys.read("/disks").unwrap().lines().map(json).collect();
        if !kind.starts_with("live") {
            return (offline(&sys, &disks), sys.warnings());
        }
        let mounts = crate::mounts::parse_mountinfo(&sys.read("/mounts").unwrap());
        let device = |m: &Mount| m.source.strip_prefix("/dev/").map(str::to_string);
        let all: Vec<&Mount> = mounts.iter().filter(|m| m.target != "/").collect();
        let input = LiveInput {
            disks: &disks,
            mounts: &mounts,
            sources: &crate::report::backup_sources(&all, &device, &[], false),
            own: &crate::covered::OwnPlaces::new(&sys, &mounts, &device, &|_| None),
        };
        (live(&sys, &input), sys.warnings())
    }

    /// The end of a file's JSON: its size and SHA-256 (null where it can't be read).
    fn sums(t: &Tree, path: &str) -> String {
        let sum = |b: Vec<u8>| format!("'{}'", crate::bytes::sha256_hex(&b));
        let sha = std::fs::read(t.p(path)).map_or("null".into(), sum);
        let size = t.p(path).metadata().unwrap().len();
        format!("'size_bytes':{size},'sha256':{sha}}}")
    }

    /// The release and the os-release made of it: whole, and with nothing.
    #[test]
    fn specs_and_os_release() {
        // autorewritten
        let specs = parse_specs(&SPECS.replace("LONG='Easy", "LONG='Long"));
        assert_eq!(specs.sfs_rel().as_deref(), Some(SFS));
        let o = os_release(&specs);
        let fields: Vec<String> = o.0.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let want = "NAME=EasyOS ID=easyos VERSION_ID=7.5.3 VERSION_CODENAME=excalibur \
                    PRETTY_NAME=EasyOS 7.5.3 (Easy Excalibur64)";
        assert_eq!(fields.join(" "), want);
        assert!(crate::osrel::check_supported(Some(&o)).is_ok());
        // 8.x isn't claimed by the row.
        let later = os_release(&parse_specs(&SPECS.replace("7.5.3", "8.0")));
        assert!(crate::osrel::check_supported(Some(&later)).is_err());
        // An empty value is none, and the sfs's path needs all four.
        for key in ["BINARY_COMPAT", "COMPAT_VERSION", "VERSION", "TARGETARCH"] {
            let specs = parse_specs(&format!("{SPECS}DISTRO_{key}=''"));
            assert_eq!((specs.is_easyos(), specs.sfs_rel()), (true, None), "{key}");
        }
        let none = os_release(&parse_specs("DISTRO_NAME=''\nDISTRO_NAME_NORMAL=''"));
        assert_eq!((none.0.len(), none.get("PRETTY_NAME")), (3, Some("EasyOS")));
        // The running system's, by that one name, whole; no release is needed.
        let t = Tree::new("easyos-os");
        for (rest, is) in [("EasyOS", true), ("EasyOS2\nDISTRO_NAME=EasyOS", false)] {
            t.file(DISTRO_SPECS, format!("DISTRO_NAME_NORMAL={rest}"));
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            assert_eq!((is_easyos(&sys), live_os(&sys).is_some()), (is, is));
        }
    }

    #[test]
    fn cmdlines() {
        // autorewritten
        let table = r#"
            rw wkg_uuid=AB-1 wkg_dir=easyos/~  | Some("ab-1") Some("easyos")
            quiet xwkg_uuid=1 wkg_uuid         | None None
            wkg_uuid=" a "~wkg_dir="a b/"      | Some("a") Some("a b")
            "wkg_uuid=a" "wkg_dir='/x/y//'"    | Some("a") Some("x/y")
            wkg_uuid=a wkg_dir='b c'           | Some("a") Some("b")
            wkg_uuid=a wkg_uuid=b wkg_dir=c wkg_dir=/ | Some("b") Some("")
            wkg_uuid=a wkg_uuid=""             | None None"#;
        let shown = |w: Wkg| format!("{:?} {:?}", w.uuid, w.dir);
        each(table, |line| Some(shown(parse_cmdline(line))));
        let words = cmdline_words(" a=\"b c\"  d\"\" \"\"\n\"e f");
        assert_eq!(words, ["a=b c", "d", "", "e f"]);
        let conf = "cmdline: wkg_uuid=A:1\n\tkernel_cmdline : quiet\r\ncmdline\nCmdline: x\n\
                    path: wkg_uuid=b\ncomment: wkg_uuid=c\n cmdline:wkg_dir=\"z \n";
        let wkgs = ["wkg_uuid=a:1", "", "wkg_dir=z"].map(parse_cmdline);
        assert_eq!(limine_wkgs(conf), wkgs);
    }

    #[test]
    fn pupstate_and_zram() {
        // autorewritten
        let state = "WKG_UUID=AB\nWKG_DEV=/dev/vda2\nWKG_FS=' ext4 '\nWKG_DIR=/easyos/\nEOSMODE=3\n\
                     EOS_TOP_LEVEL_ZRAM=1\nBOOT_LOCK=true";
        let want = "Pupstate { wkg_uuid: Some('ab'), wkg_dev: Some('vda2'), wkg_fs: Some('ext4'), \
                    wkg_dir: Some('easyos'), eosmode: Some(3), top_level_zram: Some('1'), \
                    boot_lock: Some('true') }";
        let got = format!("{:?}", parse_pupstate(state));
        assert_eq!(got.replace('"', "'"), want);
        let blank = parse_pupstate("EOSMODE=x\nBOOT_LOCK=' '\nWKG_DEV=''");
        assert_eq!(blank, Pupstate::default());
        // The flag file's text, "none" without one, and PUPSTATE's.
        let table = r#"
            0;      | -
            0~;EOSMODE=1~EOS_TOP_LEVEL_ZRAM=0 | -
            0;EOSMODE=3 | .zramtl.flg says 0, but this boot runs with EOS_TOP_LEVEL_ZRAM=? and EOSMODE=3
            0;EOS_TOP_LEVEL_ZRAM=1 | \
                .zramtl.flg says 0, but this boot runs with EOS_TOP_LEVEL_ZRAM=1 and EOSMODE=?
            1~;     | .zramtl.flg says "1"
            ;       | .zramtl.flg says ""
            none;   | no .zramtl.flg: the build's default, EOS_TOP_LEVEL_ZRAM=1"#;
        each(table, |cell| {
            let (flag, state) = cell.split_once(';').unwrap();
            let flag = Some(flag).filter(|f| *f != "none");
            let why = zram_refusal(flag, &parse_pupstate(state))?;
            let parts: Vec<&str> = why.splitn(3, ['(', ')']).collect();
            assert!(parts[0].ends_with("is in zram ") && parts[2].starts_with(": what changed"));
            assert!(parts[2].contains("live. Write 0 to easyos/.zramtl.flg ("));
            Some(parts[1].into())
        });
    }

    /// The initrd's specs: read to their last byte and no further, whatever
    /// is cut off; none after the trailer, or in a faulty cpio.
    #[test]
    fn initrd_cpio_specs() {
        // autorewritten
        let specs = "etc/DISTRO_SPECS";
        let c = cpio(&[("init", b"#!/bin/sh\n"), (specs, b"A=1\xff"), (specs, b"B")]);
        let end = c.windows(4).position(|w| w == b"A=1\xff").unwrap() + 4;
        for n in 0..c.len() {
            let want = (n >= end).then_some("A=1\u{fffd}");
            assert_eq!(initrd_specs(&c[..n]).as_deref(), want, "{n} of {end}");
        }
        let after = cpio(&[("TRAILER!!!", b""), (specs, b"x")]);
        assert_eq!(initrd_specs(&after), None);
        // Written over the second header, which is at 112.
        let table = "
            112 070702   | abc
            112 070707   | -
            166 00000002 | ab
            166 0000000g | -
            166 ffffffff | -
            206 00000000 | -
            206 ffffffff | -
            222 ./etcXDIS | -";
        each(table, |cell| {
            let (at, bytes) = cell.split_once(' ').unwrap();
            let (at, mut c) = (at.parse().unwrap(), cpio(&[("./etc/DISTRO_SPECS", b"abc")]));
            c[at..at + bytes.len()].copy_from_slice(bytes.as_bytes());
            initrd_specs(&c)
        });
    }

    /// A working directory's names; the refusals of a dump, and each message said once.
    #[test]
    fn wkg_dir_names_and_refusals() {
        // autorewritten
        let table = "
            vmlinuz initrd easy.sfs              | true
            releases .session vmlinuz sfs initrd | true
            vmlinuz initrd sfs                   | false
            initrd easy.sfs                      | false
            vmlinuz initrd.gz easy.sfs           | false";
        each(table, |names| {
            let names: Vec<String> = names.split(' ').map(str::to_string).collect();
            Some(is_wkg_dir(&names).to_string())
        });
        let table = "
            {'boot': {'easyos': {'refusals': ['a', 1, 'b']}}} | a; b
            {'boot': {'easyos': {'refusals': []}}}            | -
            {'boot': {'puppy': {'refusals': ['a']}}}          | -";
        each(table, |dump| refusal(&json(dump)));
        let sys = Sys::new("/none", Box::new(FakeRunner::default()), true);
        let mut said = Said::default();
        for (code, msg) in [("a", "x"), ("b", "x"), ("a", "y")] {
            said.refuse(code, msg);
            said.warn(&sys, code, msg);
        }
        assert_eq!(said.refusals, [("a", "x".into()), ("a", "y".into())]);
        assert_eq!(said.warnings, said.refusals);
        assert_eq!(sys.warnings(), ["x", "y"]);
    }

    /// The disk found, with its faults: DISK changed; the FAT and the working partition found, and
    /// whether the disk may be one offline; the refusals.
    #[test]
    fn finding_the_disk() {
        // autorewritten
        let table = "
        | vda1 vda2 true
        0xef => 0xEF | vda1 vda2 true
        }}]} => }}, {'name': 'vda3', 'content': {'type': 'swap'}}]} | vda1 vda2 true
        }}]} => }}, {'name': 'vda3', 'content': {'type': 'xfs'}}, {'name': 'vda4'}]} | vda1 vda2 true | \
            layout besides the FAT and the working partition (vda3 (xfs), vda4 (no file system)): they
        'dos' => 'gpt' | vda1 vda2 false | layout vda's partition table is gpt, not MBR
        'ext4' => 'ext3' | vda1 vda2 false | not_ext4 partition vda2 is ext3, not ext4
        'dos' => null & 'ext4' => null | vda1 vda2 false | \
            layout partition table is unknown, not MBR & not_ext4 vda2 is of no known type, not ext4
        'vfat' => 'swap' | - vda2 false | fat vda has no FAT partition of MBR type ef
        0xef => 0x0c | - vda2 false | layout (vda1 (vfat)) & fat no FAT
        }}]} => }}, {'name': 'vda3', 'type': '0xef', 'content': {'type': 'vfat'}}]} | - vda2 true | \
            layout vda has 2 FAT partitions of type ef (vda1, vda3): the image has one
        6bf4' => 6bf40' | - - true | not_easyos no partition here has the file system UUID @U the
        }}]} => }}, {'name': 'vda3', 'content': {'uuid': '@U'}}]}, \
            {'name': 'vdb', 'content': {'uuid': '@U'}} | - - true | \
            duplicate 3 file systems have the UUID @U (vda2, vda3, vdb): another
        'vda', => 'vda', 'content': {'uuid': '@U'}, & 0BE9 => 9 | - - true | layout vda is a whole disk";
        for [changes, found, refusals] in rows(table) {
            let disks = json(&format!("[{{'name': 'x'}}, {}]", changed(DISK, &changes)));
            let disks = disks.as_array().unwrap();
            let mut said = Said::default();
            let f = find(disks, &UUID.to_uppercase(), &mut said);
            let (codes, texts): (Vec<_>, Vec<_>) = said.refusals.into_iter().unzip();
            assert_eq!(codes.join(" "), check(&changes, &texts, &refusals));
            let (esp, wkg) = f.map_or((None, None), |f| (f.esp, Some(f.wkg)));
            let [esp, wkg] = [esp, wkg].map(|p| p.as_ref().map_or("-".into(), name));
            let may_be = may_be_easyos_disk(&disks[1]);
            assert_eq!(format!("{esp} {wkg} {may_be}"), found, "{changes}");
        }
        let p = json("{'name': 'a-b_1', 'mounted_at': ['/a', 1, '/b']}");
        assert_eq!(wkg_at(&p).as_deref(), Some("/mnt/a-b_1"));
        assert_eq!(mounted_at(&p), ["/a", "/b"]);
    }

    /// An fscrypt policy (`FS_ENCRYPT_FL`, 0x800) on any directory of the partition is named, not
    /// what is under it; what can't be read said, but not one that was
    /// deleted after its parent was listed; no link followed.
    #[test]
    #[cfg(target_os = "linux")]
    fn fscrypt_folders() {
        // autorewritten
        use crate::load::unflag::{Flags, Kernel};
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let t = Tree::new("easyos-fscrypt");
        for d in "b/enc/enc b/x/enc a/bad/enc a-b/enc file gone/enc z".split(' ') {
            t.dir(&format!("/w/{d}"));
        }
        t.symlink("/w/link", "b").file("/w/enc", "a file");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let flags = |p: &Path| match p.file_name().and_then(OsStr::to_str) {
            Some("enc") => Ok(Some(0x80800)),
            Some("bad") => Err("EACCES".to_string()),
            Some("z") => Ok(None),
            Some("gone") => Ok(std::fs::remove_dir_all(p).ok().map(|()| 0)),
            Some("file") => {
                std::fs::remove_dir(p).unwrap();
                Ok(std::fs::write(p, "").ok().map(|()| 0))
            }
            _ => Ok(Some(!0x800)),
        };
        let (enc, unread) = fscrypt_dirs(&sys, "/w/", &flags);
        assert_eq!(enc, ["a-b/enc", "b/enc", "b/x/enc"]);
        assert_eq!(unread.len(), 2, "{unread:?}");
        assert!(
            unread
                .join(", ")
                .starts_with("a/bad (EACCES), file (Not a dir")
        );
        let root = fscrypt_dirs(&sys, "/w", &|p| Ok((p == t.p("/w")).then_some(ENCRYPT_FL)));
        assert_eq!(root, (vec!["/".to_string()], vec![]));
        assert_eq!(fscrypt_dirs(&sys, "/none", &flags), (vec![], vec![]));
        // The top is the partition itself: gone, nothing of it is known.
        let (_, unread) = fscrypt_dirs(&sys, "/w/b/x", &|p| {
            Ok(std::fs::remove_dir_all(p).ok().map(|()| 0))
        });
        assert!(
            unread.len() == 1 && unread[0].starts_with("/ (No"),
            "{unread:?}"
        );
        // Also when it goes while what is in it is looked at.
        t.dir("/w/b/y/z");
        let (_, unread) = fscrypt_dirs(&sys, "/w/b/y", &|p| {
            if p.ends_with("z") {
                std::fs::remove_dir_all(t.p("/w/b/y")).unwrap();
            }
            Ok(Some(0))
        });
        assert_eq!(unread, ["/ (it went away while it was read)"]);
        // Names that aren't UTF-8 are walked too, told apart, and shown as
        // near as text can.
        for d in [&b"l/caf\xe9/enc"[..], b"l/caf\xe8/sub", b"l/caf\xe9/bad"] {
            std::fs::create_dir_all(t.p("/w").join(OsStr::from_bytes(d))).unwrap();
        }
        let (enc, unread) = fscrypt_dirs(&sys, "/w/l", &flags);
        assert_eq!(enc, ["caf\u{fffd}/enc"]);
        assert_eq!(unread, ["caf\u{fffd}/bad (EACCES)"]);
        // Another file system on a directory (/dev/pts) isn't the partition's.
        let host = Sys::new("/", Box::new(FakeRunner::default()), false);
        let below = |p: &Path| Ok((p != Path::new("/dev")).then_some(ENCRYPT_FL));
        let (all, _) = fscrypt_dirs(&host, "/dev", &below);
        assert!(!host.exists("/dev/pts/ptmx") || !all.contains(&"pts".to_string()));
        // The real flags; none where nothing is; an error said.
        let kernels = Kernel.get(&std::fs::File::open(t.p("/w")).unwrap());
        assert_eq!(dir_flags(&t.p("/w")).ok(), kernels.ok());
        assert_eq!(dir_flags(&t.p("/none")), Ok(None));
        assert!(dir_flags(&t.p("/w/enc/x")).is_err());
        let many: Vec<String> = (0..14).map(|i| format!("d{i}")).collect();
        assert!(some_of(&many[..12]).ends_with("d10, d11"));
        assert!(some_of(&many).ends_with("d10, d11 and 2 more"));
    }

    /// Where a partition is read: where it is mounted, else in a mount of
    /// dump's own, else nowhere; F is called once whatever fails.
    #[test]
    fn reading_a_partition() {
        // autorewritten
        for (base, rel, path) in [("/", "", ""), ("/a/", "/b/c/", "/a/b/c"), ("", "b", "/b")] {
            assert_eq!(join(base, rel), path);
        }
        // The user, the partition and its type, AT; BASE, what is warned of.
        let table = "
            user | vda2 ext4  | /mnt/vda2 | /mnt/vda2 |
            root | vda2 ext4  | /mnt/x    | OWN       |
            root | vda2 ext4  |           | OWN       |
            user | vda2 ext4  |           | -         |
            root | vda/2 ext4 |           | -         |
            root | vda2 vfat  |           | -         | \
                - EasyOS: a read-only mount of /dev/vda2 at OWN failed, so";
        for [who, p, at, base, warnings] in rows(&table.replace("OWN", OWN)) {
            let t = tree(&[]);
            let mut sys = sys_of(&t, "live");
            sys.privileged = who == "root";
            let (dev, ty) = p.split_once(' ').unwrap();
            let p = format!("'content': {{'type': '{ty}'}}, 'mounted_at': ['', '/mnt/vda2']");
            let p = json(&format!("{{'name': '{dev}', {p}}}"));
            let mut log = Vec::new();
            let seen = |base: Option<&str>| vec![base.unwrap_or("-").to_string()];
            let got = with_read(&sys, &p, &at, "wkg", &mut log, seen);
            assert_eq!((got, log), (vec![base], vec![]), "{who} {dev} {at}");
            check(&dev.replace("vda", &who), &sys.warnings(), &warnings);
        }
    }

    /// The FAT's part: read off its own node, else at its place on the disk;
    /// each UUID and directory once; none of it where there is no FAT.
    #[test]
    fn the_fat() {
        // autorewritten
        let t = tree(&[]);
        let conf = "cmdline:wkg_uuid=B wkg_dir=x\ncmdline:wkg_uuid=a wkg_dir=x\n\
                    cmdline:wkg_uuid=b wkg_dir=";
        t.file("/conf", conf).file("/ia32", "MZ");
        t.file("/bios", vec![7; 70_000]);
        let mut sys = sys_of(&t, "live");
        let disk = json(DISK);
        let fat = parts(&disk).next().unwrap();
        let none = "{'device':'vda1','fstype':'vfat','volume_id':'7F0F-41C8','label':'EASYOS1',\
                    'read':false}";
        let [conf, efi, ia32, bios] = ["/conf", "/efi", "/ia32", "/bios"].map(|p| sums(&t, p));
        let read = format!(
            "true,'limine_conf':{{{conf},'limine_wkg_uuids':['b','a'],\
             'limine_wkg_dirs':['x',''],'bootx64':{{{efi},'bootia32':{{{ia32},\
             'limine_bios_sys':{{{bios}}}"
        );
        let want = none.replace("false}", &read);
        assert_eq!(text(&esp_json(&sys, "/dev/vda", fat)), want);
        let image = std::fs::read(t.p("/dev/vda1")).unwrap();
        t.file("/dev/img", [vec![0; 4096], image].concat());
        edit(&t, "", "/dev/vda1 -");
        assert_eq!(text(&esp_json(&sys, "/dev/img", fat)), want);
        // No FAT there, and not root: not read.
        assert_eq!(text(&esp_json(&sys, "/dev/vda", fat)), none);
        check("", &sys.warnings(), "- the FAT vda1 can't be read (");
        sys.privileged = false;
        assert_eq!(text(&esp_json(&sys, "/dev/img", fat)), none);
    }

    /// The sources, by path: where each partition is mounted, else with the mount a backup makes.
    #[test]
    fn sources() {
        // autorewritten
        let kinds = "
            vda1 | vfat | ro,nodev,nosuid,noexec' | the FAT (p1:
            vda2 | ext4 | ro,noload,nodev,nosuid,noexec',\
                'command':['bko-holt','ro-mount','/dev/vda2','AT'] | the working partition (";
        let kinds = rows::<4>(kinds);
        // Where the FAT is mounted, AT, LIVE; each source's path and from.
        let table = "
            | /mnt/vda2 | live | /mnt/vda2 '/mnt/vda2', /run/easyos/esp null
            | /mnt/vda2 |      | /mnt/vda2 null, /run/easyos/esp null
            '/boot', '/x' | /z | live | /run/easyos/esp '/boot', /z null
            '/x', '/run/easyos/esp' | /a | live | /a null, /run/easyos/esp '/run/easyos/esp'";
        for [esp_at, at, live, want] in rows(table) {
            let disk = json(&changed(DISK, &format!("[], => [{esp_at}],")));
            let f = find(&[disk], UUID, &mut Said::default()).unwrap();
            let got = sources_of(&f, &at, live == "live").into_iter();
            let got: Vec<String> = got.map(|source| text(&source.to_json())).collect();
            assert_eq!(got.len(), 2);
            for (got, want) in got.iter().zip(want.split(", ")) {
                let (path, from) = want.split_once(' ').unwrap();
                let [dev, ty, options, note] = &kinds[usize::from(path != ESP_AT)];
                let of = format!("'device':'/dev/{dev}','fstype':'{ty}','options':'{options}");
                let mount = format!(",'mount':{{{}}}", of.replace("AT", &at));
                let mount = if from == "null" { &mount } else { "" };
                let want = format!(
                    "{{'path':'{path}','from':{from},'device':'{dev}','fstype':'{ty}',\
                     'source':'/dev/{dev}','subvol':null{mount},'note':'EasyOS: {note}"
                );
                assert!(got.starts_with(&want), "{got}");
            }
        }
    }

    /// All that a running `EasyOS`'s dump says, in order; the FAT mounted, not at its place there.
    #[test]
    #[cfg(target_os = "linux")]
    fn live_whole() {
        // autorewritten
        let t = tree(&["/mnt/vda2/easyos".into()]);
        t.dir("/mnt/vda2/lost+found/x");
        edit(&t, "", "/disks: [] => ['/esp']");
        // An sfs that only root can read, and a whiteout where one can be made.
        let changes = format!("cd \"$0\" && chmod 0 {SFS} && mknod .session/session1/w c 0 0");
        let mut sh = std::process::Command::new("sh");
        let done = sh.args(["-c", &changes]).arg(t.p("/mnt/vda2/easyos"));
        let made = u64::from(done.output().unwrap().status.success());
        let mut d = dump_of(&t, "live").0.unwrap();
        // Those two: `the_fat`, and tinyhat.rs's own tests.
        d.json.put("esp", Value::Null);
        d.json.put("boot_areas", Value::Null);
        let want = "{'live':true,'disk':'vda','wkg_uuid':'@U','wkg_dir':'easyos','wkg_at':'/mnt/vda2',\
        'partitions':[{'role':'esp','device':'vda1','disk':'vda','number':1,'type':'0xef',\
        'bootable':true,'start_bytes':4096,'size_bytes':204800,'fstype':'vfat',\
        'fs_label':'EASYOS1','fs_uuid':'7F0F-41C8','at':'/run/easyos/esp','mounted_there':false},\
        {'role':'wkg','device':'vda2','disk':'vda','number':2,'type':'0x83','bootable':false,\
        'start_bytes':208896,'size_bytes':4096,'fstype':'ext4','fs_label':'easyos2',\
        'fs_uuid':'0BE90B8B-f199-4087-a35e-8c30e52b6bf4','at':'/mnt/vda2','mounted_there':true}],\
        'pupstate':{'wkg_uuid':'@U','wkg_dev':'vda2','wkg_fs':'ext4','wkg_dir':'easyos',\
        'eosmode':0,'eos_top_level_zram':'0','boot_lock':null},\
        'distro':{'source':'/etc/DISTRO_SPECS','name':'Easy Excalibur64','name_normal':'EasyOS',\
        'version':'7.5.3','binary_compat':'devuan','compat_version':'excalibur',\
        'target_arch':'amd64'},'wkg':{'read':true,'kernel':@vmlinuz,'initrd':@initrd,'sfs':@sfs,\
        'zramtl':'0','lockdown_flg':false,'fsckme_flg':false,'root_lost_found':true,'fscrypt':[]},\
        'session':{'upper':true,'tempwork':true,'tempwork_entries':['work'],'upper_entries':@n,\
        'whiteouts':@w,'other_devices':0},'esp':null,'boot_areas':null,'refusals':[],\
        'refusal_codes':[],'warning_codes':[]}";
        let mut want = want.replace("@U", UUID);
        want = want.replace("@w", &made.to_string());
        want = want.replace("@n", &(1 + made).to_string());
        for (mark, rel) in [("@vmlinuz", KERNEL), ("@initrd", INITRD), ("@sfs", SFS)] {
            let sums = sums(&t, &format!("/mnt/vda2/easyos/{rel}"));
            want = want.replace(mark, &format!("{{'path':'easyos/{rel}',{sums}"));
        }
        assert_eq!(text(&d.json), want);
        assert_eq!(d.os, Some(os_release(&parse_specs(SPECS))));
        assert_eq!(d.arch.as_deref(), Some("x86_64"));
        assert_eq!(d.devices, ["vda2", "vda1"]);
    }

    /// Dumps, one for each of TABLE's rows: `dump_of`'s kind ("root": the working directory is the
    /// partition's), changes of the tree (`rows`), the refusals and the warnings (`check`; "none":
    /// no dump), and what else boot.easyos has.
    #[cfg(target_os = "linux")]
    fn dumps(table: &str) {
        // autorewritten
        for [kind, changes, refusals, warnings, has] in rows(table) {
            let live = kind.starts_with("live");
            let dir = if kind.ends_with("root") { "" } else { "easyos" };
            let at = if live { "/mnt/vda2" } else { OWN };
            let dirs = [at, PROBE, PROBE3].map(|at| join(at, dir));
            let t = tree(&dirs);
            edit(&t, &dirs[0], &changes);
            let (dump, warned) = dump_of(&t, &kind);
            let case = format!("{kind} {changes}");
            let warned = check(&case, &warned, &warnings);
            assert_eq!(dump.is_none(), refusals == "none", "{case}");
            let Some(d) = dump else { continue };
            let list = |key| text(d.json.get(key).unwrap()).replace(['[', ']', '\''], "");
            let codes = ["refusal_codes", "warning_codes"].map(|key| list(key).replace(',', " "));
            let refused = check(&case, &d.refusals, &refusals);
            assert_eq!(codes, [refused, warned], "{case}");
            assert_eq!(d.json.get("refusals"), Some(&d.refusals.clone().into()));
            let json = text(&d.json);
            assert!(json.starts_with(&format!("{{'live':{live},")), "{case}");
            let has_all = has.split(" & ").all(|part| json.contains(part));
            assert!(has_all, "{case}: {json}");
            // Offline nothing is read where it is mounted now.
            assert!(live || d.sources.iter().all(|source| source.from.is_none()));
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn dumps_refused_live() {
        // autorewritten
        let table = r#"
        live | /etc/DISTRO_SPECS - | none
        live | /etc/DISTRO_SPECS: ='EasyOS' => ='Easy' | none
        live | /proc/cmdline: @U => | cmdline has no wkg_uuid= | other_mount /esp (vda1) & - /mnt/vda2 (vda2)
        live | /proc/cmdline: easyos/ => a;b | session not /mnt/vda2/a;b/.session/session1: & \
            not_easyos wkg_dir "a;b" has characters load | other_mount /esp & - /mnt/vda2
        live | /etc/rc.d/PUPSTATE = BOOT_LOCK=lock1~EOSMODE=2 & W/.lockdown.flg = x | \
            lockdown BOOT_LOCK=lock1) & lockdown easyos/.lockdown.flg & zram EOSMODE=2 | | 'lockdown_flg':true
        live | /mounts: =/mnt => =/rw | session not /mnt/vda2/easyos/.session/session1: the
        live | /mounts: upperdir= => x= | session / isn't an overlay with an upper layer
        live | /mounts: / / rw => / /x rw | session / isn't an overlay | other_mount /x (o)
        live | /mounts: - overlay => - aufs | session / isn't an overlay
        live | /mounts: 21 20 => 22 20 0:9 / / rw - overlay o rw,upperdir=/late~21 20 | session at /late,
        live | /disks: '/mnt/vda2' => '/mnt/x' & /disks: 'vfat' => 'ntfs' | layout (vda1 (ntfs)) & \
            fat no FAT & wkg_not_mounted vda2 isn't mounted at /mnt/vda2, where | other_mount /esp
        live | /disks: 'vda2' => 'vda 2' | layout name "vda 2" isn't one load puts | \
            wkg_dev is vda2, but the partition with wkg_uuid= is vda 2 & other_mount /esp & - /mnt/vda2
        live | /conf - | fat vda1 has no limine.conf or no EFI/BOOT/BOOTX64.EFI: not | | 'limine_conf':null
        live | /efi - | fat has no limine.conf or no
        live | /dev/vda1 = x | fat the FAT vda1 couldn't be read, so what boots | - vda1 can't be read
        live | /etc/DISTRO_SPECS: 7.5.3 => 7.50.3 & /etc/DISTRO_SPECS: amd64 => arm64 | \
            distro is 7.50.3: bko-holt supports EasyOS 7.5 (Excalibur, checked on 7.5.3) & distro is arm64
        live | /etc/DISTRO_SPECS: 7.5.3 => | distro no DISTRO_VERSION in /etc/DISTRO_SPECS
        live | W/vmlinuz - | not_easyos the working directory easyos/ has no vmlinuz
        live | W/initrd -> vmlinuz | not_easyos easyos/ has no initrd
        live | W/sfs - & W/easy.sfs - | not_easyos has neither easy.sfs nor easyos/sfs/easyos/devuan/
        live | /etc/DISTRO_SPECS: 'devuan' => & W/easy.sfs - | \
            not_easyos nor sfs/easyos/<compat>/<release>/easy_<version>_<arch>.sfs: the
        live | W/.session/session1 - | session easyos/ has no .session/session1/: EasyOS hasn't | | \
            {'upper':false,'tempwork':true,'tempwork_entries':['work'],'upper_entries':null,'whiteouts':null
        live | W/.session/session1 - & W/.session/session1 -> ../releases & W/.session/tempwork - | \
            session has no | | {'upper':true,'tempwork':false,'tempwork_entries':[],'upper_entries':1
        live | W/../etc/fstab = x & W/../etc/os-release = x | installed_root vda2 holds an EasyOS working"#;
        dumps(table);
    }

    /// What is no fault or only warned of, and other mounts: one over the partition isn't read.
    #[test]
    #[cfg(target_os = "linux")]
    fn dumps_live() {
        // autorewritten
        let table = "
        live | /etc/rc.d/PUPSTATE - & W/sfs - & W/.fsckme.flg = x & /mounts: session1, => session1/, \
            & W/../lost+found -> . | | | 'path':'easyos/easy.sfs' & 'fsckme_flg':true,'root_lost_found':false
        live root | /proc/cmdline: wkg_dir=easyos/ => & /etc/rc.d/PUPSTATE - & /mounts: /easyos/ => / | | | \
            'wkg_dir':'' & 'kernel':{'path':'/vmlinuz'
        live | /proc/cmdline: wkg_dir=easyos/ => & /etc/rc.d/PUPSTATE: 'vda2' => 'vda' & \
            /conf: cmdline => cmdline: wkg_uuid=9~cmdline & /etc/DISTRO_SPECS: 7.5.3 => 7.5.2 | | \
            wkg_dev WKG_DEV is vda, but & version this is 7.5.2; bko-holt's EasyOS support was checked \
            on 7.5.3 & uuid_mismatch wkg_uuid=9 where the working partition is @U: restored
        live | /mounts: 22 20 => 23 20 253:1 / /d rw - xfs /dev/vdb1 rw~24 20 0:9 / /net rw - nfs srv:/x rw~\
            22 20 | | other_mount /d (vdb1) is not in the backup tree & - /net (srv:/x) is not
        live | /mounts: 22 20 => 23 21 0:9 / /mnt/vda2 rw - tmpfs tmpfs rw~22 20
        live | /mounts: 22 20 => 23 21 253:2 / /mnt/vda2 rw - ext4 /dev/vdb2 rw~22 20 | \
            covered that is mounted at /mnt/vda2 but hidden there by /dev/vdb2 | | 'live':true,'ref";
        dumps(table);
    }

    /// Disks read offline; one partition that two FATs name is one.
    #[test]
    #[cfg(target_os = "linux")]
    fn dumps_offline() {
        // autorewritten
        let table = r#"
        clean | /disks: 'dos' => 'gpt' | none
        clean | /conf: @U => 9 | none
        clean | /disks: 'ext4' => 'ext3' & /disks: }}]} => }}, {'content': {'type': 'ext4'}}]} | none
        clean | /run/bko-holt/easyos-probe-vda2/easyos/initrd - | none
        clean | /conf: wkg_dir=easyos/ => wkg_dir=easyos/~cmdline: wkg_dir=x & /disks: \
            /mnt/vda2 => /x | | | 'wkg_uuid':'@U','wkg_dir':'easyos' & 'pupstate':null & 'wkg':{'read':true
        clean | W/.zramtl.flg - & /conf: wkg_dir=easyos/ => & W/.fsckme.flg = x | | \
            unclean easyos/.fsckme.flg is there: EasyOS wasn't shut down cleanly | 'zramtl':null
        clean | /conf: wkg_dir=easyos/ => wkg_dir=a*b | not_easyos limine.conf's wkg_dir "a*b" has
        clean | /disks: }}]} => }}]}~{'name': 'vdb', 'content': {'uuid': '@U'}} | duplicate (vda2, vdb)
        clean | /conf: timeout: 0 => cmdline: wkg_uuid=9 & \
            /disks: }}]} => }}, {'name': 'vda3', 'content': {'type': 'ext4', 'uuid': '9'}}]} | \
            duplicate 2 EasyOS working partitions on the disks (9, @U): dump --disk
        clean | /disks: }}]} => }}, {'name': 'vda3', 'path': '/dev/vda1', 'type': '0xef', \
            'size_bytes': 204800, 'content': {'type': 'vfat'}}]} | layout 2 FAT partitions
        clean root | /conf: wkg_dir=easyos/ => wkg_dir=/ & W/sfs - & W/easy.sfs - | \
            not_easyos the working directory / has neither easy.sfs nor /sfs/easyos/devuan/
        clean | W/initrd: 7.5.3 => 7.5.4 & W/initrd: ='EasyOS' => ='Easy__' | \
            distro easyos/initrd etc/DISTRO_SPECS has no DISTRO_NAME_NORMAL='EasyOS', so | version is 7.5.4;
        clean | W/initrd = x | distro easyos/initrd isn't a plain cpio with etc/DISTRO_SPECS & \
            distro easyos/initrd has no DISTRO_NAME & distro no DISTRO_VERSION in easyos/initrd
        clean | W/.session/session1 - | session has no .session/session1/
        clean | W/../etc/fstab = x & W/../etc/os-release = x | installed_root another system's installed root
        once | | wkg_unread vda2 couldn't be read (not mounted at /mnt/vda2, and | - easyos-wkg failed
        dirty | | fs_log while looking for EasyOS's working partition: /dev/vda2: its journal
        dirty later | | fs_log EasyOS: /dev/vda2: its journal"#;
        dumps(table);
    }
}
