//! Puppy Linux (docs/design/puppy.md): how to tell a system is a Puppy
//! frugal install, and what the dump records of it (boot.puppy).
//!
//! A frugal install is files, not an installed root: a GPT disk with a FAT
//! ESP (p1: shim and GRUB in `EFI/Puppy`, the `/grub.cfg` FrugalPup writes)
//! and an ext4 (p2) holding the install's directory (`PSUBDIR`,
//! `/trixiepup64w`): `vmlinuz`, `initrd.gz`, `ucode.cpio`, the `*.sfs`
//! layers, FrugalPup's `AUTOSAVE` and `SAVESPEC`, and the save folder
//! (`dpupt64wsave/{upper,work}`).  The running `/` is an overlay of the sfs
//! files under the save folder's `upper`; the ext4 is at
//! `/initrd/mnt/dev_save`.  /etc/fstab is empty, and os-release says
//! `ID=debian` (bdrv's): Puppy is told by `/etc/rc.d/PUPSTATE` live, by the
//! frugal directory (`vmlinuz`, `initrd.gz` and a `puppy_*.sfs`) offline,
//! never by os-release; its own os-release here is made from
//! `DISTRO_SPECS` (`live_os`, `os_release`).
//!
//! The backup's tree is the two partitions, never the merged `/`: the
//! ext4 at `/initrd/mnt/dev_save` (where Puppy has it) and the ESP at
//! `/run/puppy/esp` (which nothing mounts: the backup mounts it read-only
//! there, as the source's mount hint says, and unmounts it after; one
//! mounted elsewhere is read where it is).  The save folder's `upper` is
//! read as the ext4 has it: its whiteouts (0:0 character devices) and
//! `trusted.overlay.*` xattrs are plain files and attributes there, kept by
//! the archiver as they are.
//!
//! PUPMODE 12 (the save folder is the overlay's upper, written as it goes)
//! is the only mode whose disk is the running system; 13 keeps the changes
//! in RAM until Puppy saves, with no mark of when it last did, and 5 has no
//! save layer at all: both refused live (`pupmode_refusal`).

use crate::json::{Obj, Value};
use crate::osrel::OsRelease;
use crate::report::{BackupSource, MountHint};
use crate::sys::{RUN_DIR, RoMountWords, Sys};

/// The `ID` of the os-release made from `DISTRO_SPECS` (`os_release`).
pub const OS_ID: &str = "puppy";
/// The one Puppy supported: TrixiePup64 Wayland's `DISTRO_FILE_PREFIX`.
pub const VARIANT: &str = "dpupt64w";
/// Live: the initrd's record of the boot (PUPMODE, PDEV1, PSUBDIR...).
pub const PUPSTATE: &str = "/etc/rc.d/PUPSTATE";
/// Puppy's own release file (in the puppy sfs; the initrd's copy too).
pub const DISTRO_SPECS: &str = "/etc/DISTRO_SPECS";
/// The backup tree's two roots: the frugal install's partition where Puppy
/// mounts it, and the ESP, which nothing mounts.
pub const SAVE_AT: &str = "/initrd/mnt/dev_save";
pub const ESP_AT: &str = "/run/puppy/esp";
/// In the install's directory.
pub const KERNEL: &str = "vmlinuz";
pub const INITRD: &str = "initrd.gz";
pub const UCODE: &str = "ucode.cpio";
pub const AUTOSAVE: &str = "AUTOSAVE";
pub const SAVESPEC: &str = "SAVESPEC";
/// On the ESP: FrugalPup's shim (dobootpart, a fixed disk), its GRUB, the
/// removable path, and the configuration GRUB reads.
pub const SHIM: &str = "EFI/Puppy/bootx64.efi";
pub const GRUBX64: &str = "EFI/Puppy/grubx64.efi";
pub const FALLBACK: &str = "EFI/BOOT/BOOTX64.EFI";
pub const GRUB_CFG: &str = "grub.cfg";
/// The NVRAM entry dobootpart makes, and the labels of those it replaces
/// first ("Puppy Linux" and "Puppy Linux ANYTHING").
pub const NVRAM_LABEL: &str = "Puppy Linux - Grub2";
pub const NVRAM_REPLACES: &str = "Puppy Linux";
pub const NVRAM_LOADER: &str = "\\EFI\\Puppy\\bootx64.efi";
/// The read-only mount a backup makes for the ESP.
pub const HINT_VFAT_OPTIONS: &str = "ro,nodev,nosuid,noexec";
/// The save folder's overlay directories.
pub const UPPER: &str = "upper";
pub const WORK: &str = "work";
/// Set at each boot, removed at a clean shutdown.
pub const FSCKME: &str = "fsckme.flg";

/// The codes of boot.puppy's refusals (`refusal_codes`, beside `refusals`,
/// in the same order) and of its warnings (`warning_codes`).
pub mod code {
    /// PUPMODE isn't 12.
    pub const PUPMODE: &str = "pupmode";
    /// The disk isn't laid out as this module reads it (GPT, one ESP, the
    /// ext4, nothing else but swap).
    pub const LAYOUT: &str = "layout";
    /// No frugal install found where PUPSTATE says, or no partition.
    pub const NOT_FRUGAL: &str = "not_frugal";
    /// No ESP, or it can't be read.
    pub const ESP: &str = "esp";
    /// The ext4 isn't mounted at /initrd/mnt/dev_save live.
    pub const SAVE_NOT_MOUNTED: &str = "save_not_mounted";
    /// The partition couldn't be read (offline: not mountable read-only).
    pub const SAVE_UNREAD: &str = "save_unread";
    /// No save folder (no `upper`).
    pub const NO_SAVE: &str = "no_save";
    /// Two frugal installs, or two save folders.
    pub const DUPLICATE: &str = "duplicate";
    /// DISTRO_SPECS isn't TrixiePup64 Wayland's.
    pub const DISTRO: &str = "distro";
    /// Offline, an ext4 whose journal needs replaying and no snapshot to
    /// replay it into (`crate::rolog::FS_LOG`).
    pub const FS_LOG: &str = crate::rolog::FS_LOG;
    /// The partition isn't ext4.
    pub const NOT_EXT4: &str = "not_ext4";
    /// The partition is another system's installed root (`is_installed_root`)
    /// that also holds a frugal Puppy directory.
    pub const INSTALLED_ROOT: &str = "installed_root";
    /// The ESP was read and has no `EFI/Puppy/bootx64.efi` (`SHIM`),
    /// FrugalPup's shim, which the NVRAM entry load makes boots (the
    /// user's decision, 2026-12-12: refused, not warned).
    pub const NO_SHIM: &str = "no_shim";
    /// Live: another disk is mounted over one of the two partitions, where
    /// the backup reads it (`crate::covered`).
    pub const COVERED: &str = "covered";

    /// Warnings.
    pub const OTHER_MOUNT: &str = "other_mount";
    pub const UUID_MISMATCH: &str = "uuid_mismatch";
    pub const WORK_INDEX: &str = "work_index";
    pub const UNCLEAN: &str = "unclean";
    pub const DISTRO_FROM_NAME: &str = "distro_from_name";
}

// ---- parsers ------------------------------------------------------------

/// What `/etc/rc.d/PUPSTATE` says (shell assignments, quoted).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pupstate {
    pub pupmode: Option<u32>,
    /// The partition with the sfs files (a kernel name, no /dev).
    pub pdev1: Option<String>,
    pub dev1fs: Option<String>,
    /// The install's directory on it (`/trixiepup64w`), "" at its root.
    pub psubdir: Option<String>,
    /// `PART,FS,PATH` of the save layer (PATH on PART).
    pub pupsave: Option<String>,
    pub save_layer: Option<String>,
    pub pmedia: Option<String>,
}

impl Pupstate {
    /// PUPSAVE's partition (its first field).
    pub fn save_part(&self) -> Option<String> {
        let p = self.pupsave.as_deref()?.split(',').next()?.trim();
        (!p.is_empty()).then(|| p.trim_start_matches("/dev/").to_string())
    }

    /// PUPSAVE's path on that partition, no leading slash.
    pub fn save_path(&self) -> Option<String> {
        let p = self.pupsave.as_deref()?.splitn(3, ',').nth(2)?.trim();
        let p = p.trim_matches('/');
        (!p.is_empty()).then(|| p.to_string())
    }
}

pub fn parse_pupstate(text: &str) -> Pupstate {
    let o = crate::osrel::parse(text);
    let g = |k: &str| o.get(k).map(str::to_string);
    Pupstate {
        pupmode: o.get("PUPMODE").and_then(|m| m.trim().parse().ok()),
        pdev1: g("PDEV1")
            .filter(|x| !x.is_empty())
            .map(|x| x.trim_start_matches("/dev/").to_string()),
        dev1fs: g("DEV1FS"),
        psubdir: g("PSUBDIR"),
        pupsave: g("PUPSAVE").filter(|x| !x.is_empty()),
        save_layer: g("SAVE_LAYER"),
        pmedia: g("PMEDIA"),
    }
}

/// What `DISTRO_SPECS` says of the release.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DistroSpecs {
    pub name: Option<String>,
    pub version: Option<String>,
    pub file_prefix: Option<String>,
    pub target_arch: Option<String>,
    pub compat_version: Option<String>,
}

pub fn parse_distro_specs(text: &str) -> DistroSpecs {
    let o = crate::osrel::parse(text);
    let g = |k: &str| o.get(k).map(str::to_string).filter(|v| !v.is_empty());
    DistroSpecs {
        name: g("DISTRO_NAME"),
        version: g("DISTRO_VERSION"),
        file_prefix: g("DISTRO_FILE_PREFIX"),
        target_arch: g("DISTRO_TARGETARCH"),
        compat_version: g("DISTRO_COMPAT_VERSION"),
    }
}

/// The release a puppy sfs's name says: `puppy_PREFIX_VERSION.sfs`.
pub fn specs_from_sfs_name(name: &str) -> Option<DistroSpecs> {
    let (prefix, version) = name
        .strip_prefix("puppy_")?
        .strip_suffix(".sfs")?
        .rsplit_once('_')?;
    (!prefix.is_empty() && !version.is_empty()).then(|| DistroSpecs {
        version: Some(version.to_string()),
        file_prefix: Some(prefix.to_string()),
        ..DistroSpecs::default()
    })
}

/// The os-release the dump records for Puppy, from DISTRO_SPECS: ID=puppy,
/// `VERSION_ID` the release (2606), `VARIANT_ID` its file prefix.  Never
/// bdrv's ID=debian.
pub fn os_release(s: &DistroSpecs) -> OsRelease {
    let mut v = vec![
        ("NAME".to_string(), "Puppy Linux".to_string()),
        ("ID".to_string(), OS_ID.to_string()),
    ];
    if let Some(x) = &s.version {
        v.push(("VERSION_ID".into(), x.clone()));
    }
    if let Some(x) = &s.file_prefix {
        v.push(("VARIANT_ID".into(), x.clone()));
    }
    let pretty = ["Puppy Linux", s.name.as_deref().unwrap_or(""), s.version.as_deref().unwrap_or("")]
        .iter()
        .filter(|x| !x.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    v.push(("PRETTY_NAME".into(), pretty));
    OsRelease(v)
}

/// The running system's os-release when it is Puppy (PUPSTATE is there),
/// made from /etc/DISTRO_SPECS (`os_release`); None for any other system,
/// EasyOS's too (its easy.sfs has a PUPSTATE: `crate::easyos`).
pub fn live_os(sys: &Sys) -> Option<OsRelease> {
    if !sys.is_file(PUPSTATE) || crate::easyos::is_easyos(sys) {
        return None;
    }
    let specs = sys
        .read(DISTRO_SPECS)
        .map(|t| parse_distro_specs(&t))
        .unwrap_or_default();
    Some(os_release(&specs))
}

/// Why a live dump of PUPMODE MODE is refused, if it is.
pub fn pupmode_refusal(mode: Option<u32>) -> Option<String> {
    match mode {
        Some(12) => None,
        Some(13) => Some("Puppy: PUPMODE 13: the save folder is written only when Puppy saves (its save button, the periodic save, at shutdown), and what changed since is in RAM, so the disk isn't the running system; nothing on it says when it last was, so there is no moment a live backup could trust. Back up a PUPMODE 12 install (on a fixed disk, pmedia=atahd), or this one offline (`bko-holt dump --disk` from the rescue system) after Puppy shut down and saved".into()),
        Some(5) => Some("Puppy: PUPMODE 5 (the first boot, or pfix=ram): there is no save folder, everything is in RAM, and nothing of the running system is on the disk. Shut down and save to make the save folder, boot with it (PUPMODE 12), and dump then".into()),
        Some(m) => Some(format!("Puppy: PUPMODE {m}: bko-holt dump supports PUPMODE 12 only (a frugal install whose save folder on a fixed disk is the overlay's upper layer, written as it goes)")),
        None => Some(format!("Puppy: {PUPSTATE} has no PUPMODE, so where the running system keeps its changes isn't known")),
    }
}

/// Whether NAMES (a directory's entries) are a frugal install's: the
/// kernel, the initrd and a puppy sfs.
pub fn is_frugal(names: &[String]) -> bool {
    names.iter().any(|n| n == KERNEL)
        && names.iter().any(|n| n == INITRD)
        && names
            .iter()
            .any(|n| n.starts_with("puppy_") && n.ends_with(".sfs"))
}

/// Whether the file system at BASE is an installed system's root: it has
/// /etc/fstab and an os-release (/etc/os-release or /usr/lib/os-release),
/// the test `bko-holt source open` takes a root by.  No link is followed on
/// the way (`etc`, `usr`, `usr/lib`); the last component may be one
/// (/etc/os-release is a link to ../usr/lib/os-release).  A frugal Puppy
/// directory on such a file system is files of that system, not a Puppy
/// install this module backs up (`code::INSTALLED_ROOT`).
pub fn is_installed_root(sys: &Sys, base: &str) -> bool {
    let has = |rel: &str| {
        let mut at = base.trim_end_matches('/').to_string();
        let comps: Vec<&str> = rel.split('/').collect();
        for (i, c) in comps.iter().enumerate() {
            at = format!("{at}/{c}");
            if i + 1 < comps.len() && (sys.readlink(&at).is_some() || !sys.is_dir(&at)) {
                return false;
            }
        }
        sys.exists(&at) || sys.readlink(&at).is_some()
    };
    has("etc/fstab") && (has("etc/os-release") || has("usr/lib/os-release"))
}

/// The refusal of a frugal Puppy directory on DEV, an installed root.
fn installed_root_refusal(dev: &str, dirs: &str) -> String {
    format!("Puppy: {dev} holds a frugal Puppy directory ({dirs}) but is itself another system's installed root (/etc/fstab and an os-release): bko-holt backs up that installed system, not a Puppy run from files on it; boot the installed system and dump it, or `bko-holt source open` it from the rescue system")
}

/// FrugalPup's SAVESPEC: `SS_ID` (the partition's label or UUID) and
/// `SS_DIR` (the install's directory).
pub fn parse_savespec(text: &str) -> (Option<String>, Option<String>) {
    let o = crate::osrel::parse(text);
    (
        o.get("SS_ID").map(str::to_string),
        o.get("SS_DIR").map(str::to_string),
    )
}

/// The file system UUIDs a GRUB configuration names: each `pdrv=` (the
/// kernel's argument Puppy's initrd finds its partition by) and each
/// `search --fs-uuid` (`-u`, `search.fs_uuid`) argument.
pub fn grub_uuids(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |u: &str| {
        let u = u.trim_matches(['"', '\'']);
        if !u.is_empty() && !u.starts_with('$') && !out.iter().any(|x| x == u) {
            out.push(u.to_string());
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        for w in &words {
            if let Some(u) = w.strip_prefix("pdrv=") {
                add(u);
            }
        }
        let by_uuid = match words.first() {
            Some(&"search.fs_uuid") => true,
            Some(&"search") => words
                .iter()
                .any(|w| *w == "--fs-uuid" || *w == "-u" || *w == "--fs_uuid"),
            _ => false,
        };
        if by_uuid {
            if let Some(u) = words.iter().skip(1).find(|w| !w.starts_with('-')) {
                add(u);
            }
        }
    }
    out
}

/// A path relative to the partition's root that load can put in a glob
/// and a mount path: plain components, none `.` or `..`, no glob or shell
/// metacharacters.
pub fn safe_rel(p: &str) -> bool {
    p.split('/').filter(|c| !c.is_empty()).all(|c| {
        c != "."
            && c != ".."
            && c.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+@,=".contains(&b))
    })
}

// ---- finding the disk ---------------------------------------------------

fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    v.at(path).and_then(Value::as_str)
}

fn parts(d: &Value) -> impl Iterator<Item = &Value> {
    d.get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn mounted_at(p: &Value) -> Vec<String> {
    p.get("mounted_at")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn name(v: &Value) -> String {
    s(v, &["name"]).unwrap_or("").to_string()
}

/// The node a partition is read through.
fn node(p: &Value) -> String {
    s(p, &["path"]).map_or_else(|| format!("/dev/{}", name(p)), str::to_string)
}

fn fstype(p: &Value) -> &str {
    s(p, &["content", "type"]).unwrap_or("")
}

fn is_esp(p: &Value) -> bool {
    s(p, &["type"]).is_some_and(|t| t.eq_ignore_ascii_case(crate::parttable::ESP))
}

/// What `find` found: the disk, its ESP and the frugal install's partition.
#[derive(Debug, Clone)]
pub struct Found {
    pub disk: Value,
    pub save: Value,
    pub esp: Option<Value>,
}

/// Refusals and warnings, each with its code.
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub refusals: Vec<(&'static str, String)>,
    pub warnings: Vec<(&'static str, String)>,
}

impl Said {
    fn refuse(&mut self, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.refusals.iter().any(|(_, m)| *m == msg) {
            self.refusals.push((code, msg));
        }
    }

    fn warn(&mut self, sys: &Sys, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        sys.warn(msg.clone());
        if !self.warnings.iter().any(|(_, m)| *m == msg) {
            self.warnings.push((code, msg));
        }
    }
}

/// The disk among DISKS holding the partition PART (a kernel name), with
/// its ESP; the layout's faults said in SAID.  None (said) when no disk
/// has PART.
pub fn find(disks: &[Value], part: &str, said: &mut Said) -> Option<Found> {
    let Some((disk, save)) = disks.iter().find_map(|d| {
        parts(d)
            .find(|p| name(p) == part)
            .map(|p| (d.clone(), p.clone()))
    }) else {
        said.refuse(code::NOT_FRUGAL, format!("Puppy: the frugal install's partition {part} isn't a partition of a disk here (a whole-disk file system, a USB stick left out, or a loop device): bko-holt reads a frugal install on a partitioned disk only"));
        return None;
    };
    check_layout(&disk, &save, said);
    let esps: Vec<&Value> = parts(&disk).filter(|p| is_esp(p)).collect();
    let esp = match esps.as_slice() {
        [] => {
            said.refuse(code::ESP, format!("Puppy: {} has no EFI system partition: bko-holt restores Puppy's UEFI frugal install (FrugalPup's ESP with shim and GRUB in EFI/Puppy) only", name(&disk)));
            None
        }
        [e] => {
            if fstype(e) != "vfat" {
                said.refuse(code::ESP, format!("Puppy: the ESP {} holds {}, not a FAT file system", name(e), if fstype(e).is_empty() { "nothing known" } else { fstype(e) }));
            }
            Some((*e).clone())
        }
        more => {
            said.refuse(code::LAYOUT, format!("Puppy: {} has {} EFI system partitions ({}): FrugalPup's layout has one", name(&disk), more.len(), more.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ")));
            None
        }
    };
    Some(Found { disk, save, esp })
}

/// The disk's faults for this module: not GPT, a frugal partition that
/// isn't ext4, or a partition that is neither the ESP, the frugal
/// install's nor swap (load would make it again empty).
fn check_layout(disk: &Value, save: &Value, said: &mut Said) {
    let dn = name(disk);
    if s(disk, &["partition_table", "type"]) != Some("gpt") {
        said.refuse(code::LAYOUT, format!("Puppy: {dn}'s partition table is {}, not GPT: bko-holt restores FrugalPup's UEFI layout (a GPT disk, the ESP and the ext4) only", s(disk, &["partition_table", "type"]).unwrap_or("unknown")));
    }
    if fstype(save) != "ext4" {
        said.refuse(code::NOT_EXT4, format!("Puppy: the frugal install's partition {} is {}, not ext4: bko-holt reads Puppy's ext4 install only", name(save), if fstype(save).is_empty() { "of no known type" } else { fstype(save) }));
    }
    let others: Vec<String> = parts(disk)
        .filter(|p| name(p) != name(save) && !is_esp(p) && fstype(p) != "swap")
        .map(|p| format!("{} ({})", name(p), if fstype(p).is_empty() { "no file system" } else { fstype(p) }))
        .collect();
    if !others.is_empty() {
        said.refuse(code::LAYOUT, format!("Puppy: {dn} has other partitions besides the ESP and the frugal install's ({}): they wouldn't be in the backup, and a restore would make them again empty; back them up on their own, or dump with them on another disk", others.join(", ")));
    }
}

// ---- reading -------------------------------------------------------------

fn join(base: &str, rel: &str) -> String {
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        base.trim_end_matches('/').to_string()
    } else {
        format!("{}/{rel}", base.trim_end_matches('/'))
    }
}

/// F(Some(BASE)) with the ext4 P readable at BASE: where it is mounted at
/// AT (live), else a read-only mount of dump's own under `RUN_DIR`, made
/// as `crate::rolog` makes it (a dirty journal replayed into a throwaway
/// snapshot, never into the source), removed after; F(None) when that
/// can't be made (a journal no snapshot can take: its refusal in LOG).
/// Offline only past the first case: a live dump never gets here with the
/// partition elsewhere (`build` refuses it unread), so it makes no
/// directory and no mount on a running Puppy, whose /run is in the save
/// layer.
fn with_read<R: Default>(
    sys: &Sys,
    p: &Value,
    at: &str,
    tag: &str,
    log: &mut Vec<String>,
    f: impl FnOnce(Option<&str>) -> R,
) -> R {
    if mounted_at(p).iter().any(|m| m == at) {
        return f(Some(at));
    }
    if !sys.privileged || !crate::sys::safe_name(&name(p), b"-_") {
        return f(None);
    }
    let own = format!("{RUN_DIR}/puppy-{tag}");
    let dev = node(p);
    let words = RoMountWords {
        cant_make: format!("Puppy: can't make {own} to read {dev}"),
        mount_failed: format!("Puppy: a read-only mount of {dev} at {own} failed, so boot.puppy doesn't say what it holds"),
        still_mounted: format!("Puppy: {dev} is still mounted read-only at {own}; `umount {own}` when this dump is done"),
    };
    let mut f = Some(f);
    match crate::rolog::with_ro_mount(sys, fstype(p), &dev, &name(p), &own, &words, |b| {
        f.take().map(|g| g(Some(b)))
    }) {
        Ok(Some(Some(r))) => r,
        Ok(_) => f.map_or_else(R::default, |g| g(None)),
        Err(e) => {
            log.push(format!("Puppy: {e}"));
            f.map_or_else(R::default, |g| g(None))
        }
    }
}

/// The ESP's part of boot.puppy, read off the partition P of the disk at
/// `DISK_PATH` (FAT, `crate::fatfs`): its loaders and FrugalPup's
/// `/grub.cfg`, with the UUIDs that names.
fn esp_json(sys: &Sys, disk_path: &str, p: &Value) -> Value {
    use crate::bytes::OffsetSource;
    let start = p.get("start_bytes").and_then(Value::as_u64).unwrap_or(0);
    let size = p.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
    let base = Obj::new()
        .set("device", name(p))
        .set("fstype", fstype(p))
        .set("volume_id", s(p, &["content", "uuid"]))
        .set("label", s(p, &["content", "label"]));
    let Some((src, start)) = sys.open_part(&node(p), disk_path, start) else {
        return base.set("read", false).build();
    };
    let part = OffsetSource {
        inner: &src,
        start,
        len: size,
    };
    let vol = match crate::fatfs::Volume::open(&part) {
        Ok(v) => v,
        Err(e) => {
            sys.warn(format!(
                "Puppy: the ESP {} can't be read ({e}), so boot.puppy doesn't say what it holds",
                name(p)
            ));
            return base.set("read", false).build();
        }
    };
    let has = |path: &str| matches!(vol.find(path), Ok(Some(e)) if !e.dir);
    let cfg = match vol.find(GRUB_CFG) {
        Ok(Some(e)) if !e.dir => vol
            .read_file(&e, 1 << 20)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned()),
        _ => None,
    };
    base.set("read", true)
        .set("shim", has(SHIM))
        .set("grubx64", has(GRUBX64))
        .set("fallback", has(FALLBACK))
        .set("grub_cfg", cfg.is_some())
        .set(
            "grub_cfg_uuids",
            cfg.as_deref().map(grub_uuids).unwrap_or_default(),
        )
        .build()
}

/// One of the tree's roots in boot.puppy.partitions.
fn part_json(role: &str, disk: &Value, p: &Value, at: &str) -> Value {
    let g = |k: &str| p.get(k).cloned().unwrap_or(Value::Null);
    Obj::new()
        .set("role", role)
        .set("device", name(p))
        .set("disk", name(disk))
        .set("number", g("number"))
        .set("partuuid", g("uuid"))
        .set("type", g("type"))
        .set("start_bytes", g("start_bytes"))
        .set("size_bytes", g("size_bytes"))
        .set("fstype", fstype(p))
        .set("fs_label", s(p, &["content", "label"]))
        .set("fs_uuid", s(p, &["content", "uuid"]))
        .set("at", at)
        .set("mounted_there", mounted_at(p).iter().any(|m| m == at))
        .build()
}

const SAVE_NOTE: &str = "Puppy: the frugal install's partition (the ext4 Puppy has at /initrd/mnt/dev_save): vmlinuz, initrd.gz, the sfs files, SAVESPEC and the save folder, whose upper/ is the running system's overlay upper (its 0:0 character-device whiteouts and trusted.overlay.* xattrs kept as they are; read as root) and whose work/ load restores empty. Read here, never through the merged /";
const ESP_NOTE: &str = "Puppy: the ESP (shim and GRUB in EFI/Puppy, FrugalPup's /grub.cfg), which Puppy mounts nowhere: mounted read-only here for the backup and unmounted after (one mounted elsewhere is read there)";

/// The backup's sources: the two roots, sorted by path.  LIVE: the ext4
/// where Puppy has it; else with the mount a backup makes for it
/// (`bko-holt ro-mount`, which replays a dirty journal into a snapshot).
fn sources_of(f: &Found, live: bool) -> Vec<BackupSource> {
    let mut out = Vec::new();
    let save_there = mounted_at(&f.save).iter().any(|m| m == SAVE_AT);
    let ty = fstype(&f.save).to_string();
    out.push(BackupSource {
        path: SAVE_AT.to_string(),
        from: (live && save_there).then(|| SAVE_AT.to_string()),
        mount: (!(live && save_there)).then(|| MountHint {
            device: node(&f.save),
            fstype: ty.clone(),
            options: crate::rolog::clean_options(&ty).to_string(),
            command: crate::rolog::hint_command(&ty, &node(&f.save), SAVE_AT),
        }),
        device: Some(name(&f.save)),
        fstype: ty,
        source: node(&f.save),
        subvol: None,
        note: Some(SAVE_NOTE.to_string()),
    });
    if let Some(e) = &f.esp {
        let all = mounted_at(e);
        let from = if all.iter().any(|m| m == ESP_AT) {
            Some(ESP_AT.to_string())
        } else {
            all.first().cloned()
        };
        out.push(BackupSource {
            path: ESP_AT.to_string(),
            mount: from.is_none().then(|| MountHint {
                device: node(e),
                fstype: fstype(e).to_string(),
                options: HINT_VFAT_OPTIONS.to_string(),
                command: None,
            }),
            from,
            device: Some(name(e)),
            fstype: fstype(e).to_string(),
            source: node(e),
            subvol: None,
            note: Some(ESP_NOTE.to_string()),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The overlay upper's special files, counted by a walk of UPPER (no link
/// followed): whiteouts (0:0 character devices), other device nodes, and
/// all entries.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UpperCount {
    pub entries: u64,
    pub whiteouts: u64,
    pub other_devices: u64,
}

/// `UpperCount` of the directory at PATH (a real path); None if it can't
/// be read.  Errors below it are skipped (counted as nothing).
pub fn count_upper(path: &std::path::Path) -> Option<UpperCount> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let mut c = UpperCount::default();
    let mut todo = vec![path.to_path_buf()];
    std::fs::read_dir(path).ok()?;
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            c.entries += 1;
            let ft = m.file_type();
            if ft.is_char_device() && m.rdev() == 0 {
                c.whiteouts += 1;
            } else if ft.is_char_device() || ft.is_block_device() {
                c.other_devices += 1;
            } else if ft.is_dir() {
                todo.push(e.path());
            }
        }
    }
    Some(c)
}

/// The frugal directories on a partition mounted at BASE: its root, or a
/// directory one or two levels down, that `is_frugal`; as paths relative
/// to BASE with a leading slash ("" for the root).
pub fn frugal_dirs(sys: &Sys, base: &str) -> Vec<String> {
    let mut out = Vec::new();
    if is_frugal(&sys.list(base)) {
        out.push(String::new());
    }
    for a in sys.list(base) {
        let pa = join(base, &a);
        if a == "lost+found" || !sys.is_dir(&pa) || sys.readlink(&pa).is_some() {
            continue;
        }
        if is_frugal(&sys.list(&pa)) {
            out.push(format!("/{a}"));
        }
        for b in sys.list(&pa) {
            let pb = join(&pa, &b);
            if sys.is_dir(&pb) && sys.readlink(&pb).is_none() && is_frugal(&sys.list(&pb)) {
                out.push(format!("/{a}/{b}"));
            }
        }
    }
    out
}

/// What the live or offline caller knows of the running system.
struct Seen {
    live: bool,
    pupstate: Option<Pupstate>,
    /// Live: /etc/DISTRO_SPECS.
    specs: Option<DistroSpecs>,
    /// Offline: the frugal directory found.
    psubdir: Option<String>,
}

/// What was read off the partition.
struct Collected {
    frugal: Value,
    save: Value,
    distro: Value,
    os: Option<OsRelease>,
    arch: Option<String>,
    savespec_id: Option<String>,
    fsckme: bool,
}

impl Default for Collected {
    fn default() -> Self {
        Self {
            frugal: Value::Null,
            save: Value::Null,
            distro: Value::Null,
            os: None,
            arch: None,
            savespec_id: None,
            fsckme: false,
        }
    }
}

/// boot.puppy and what goes with it in the rest of the dump.
pub struct Dump {
    pub json: Value,
    /// `storage.backup_sources`: the two roots, in place of the mounts'.
    pub sources: Vec<BackupSource>,
    /// The tree's devices (kernel names).
    pub devices: Vec<String>,
    /// os-release made from DISTRO_SPECS, and the architecture.
    pub os: Option<OsRelease>,
    pub arch: Option<String>,
    pub refusals: Vec<String>,
}

fn finish(
    o: Obj,
    said: &Said,
    sources: Vec<BackupSource>,
    devices: Vec<String>,
    os: Option<OsRelease>,
    arch: Option<String>,
) -> Dump {
    let refusals: Vec<String> = said.refusals.iter().map(|(_, m)| m.clone()).collect();
    let json = o
        .set("refusals", refusals.clone())
        .set(
            "refusal_codes",
            said.refusals.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        )
        .set(
            "warning_codes",
            said.warnings.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        )
        .build();
    Dump {
        json,
        sources,
        devices,
        os,
        arch,
        refusals,
    }
}

/// The SHA-256 of the file at ABS, None unreadable.
fn sha(sys: &Sys, abs: &str) -> Option<String> {
    crate::bytes::sha256_file(&sys.p(abs)).ok()
}

/// Reads the frugal install at BASE (the partition's root) + PSUBDIR.
fn collect(sys: &Sys, base: &str, psubdir: &str, m: &Seen, said: &mut Said) -> Collected {
    let mut c = Collected::default();
    let dir = join(base, psubdir);
    let names = sys.list(&dir);
    if !is_frugal(&names) {
        said.refuse(code::NOT_FRUGAL, format!("Puppy: {} on the partition has no frugal install (vmlinuz, initrd.gz and a puppy_*.sfs)", if psubdir.is_empty() { "/" } else { psubdir }));
    }
    let mut sfs: Vec<&String> = names.iter().filter(|n| n.ends_with(".sfs")).collect();
    sfs.sort();
    let sfs_json: Vec<Value> = sfs
        .iter()
        .map(|n| {
            let p = join(&dir, n);
            Obj::new()
                .set("name", n.as_str())
                .set("size_bytes", sys.file_size(&p))
                .set("sha256", sha(sys, &p))
                .build()
        })
        .collect();
    let savespec_text = sys.read(&join(&dir, SAVESPEC));
    let (ss_id, ss_dir) = savespec_text
        .as_deref()
        .map(parse_savespec)
        .unwrap_or_default();
    c.savespec_id.clone_from(&ss_id);
    c.frugal = Obj::new()
        .set("read", true)
        .set("kernel", sys.is_file(&join(&dir, KERNEL)))
        .set("initrd", sys.is_file(&join(&dir, INITRD)))
        .set("ucode", sys.is_file(&join(&dir, UCODE)))
        .set("sfs", sfs_json)
        .set("autosave", sys.is_file(&join(&dir, AUTOSAVE)))
        .set(
            "savespec",
            Obj::new()
                .set("present", savespec_text.is_some())
                .set("ss_id", ss_id)
                .set("ss_dir", ss_dir)
                .build(),
        )
        .build();
    // The release: live /etc/DISTRO_SPECS; offline the puppy sfs's, else
    // what its name says.
    let puppy_sfs = sfs
        .iter()
        .find(|n| n.starts_with("puppy_"))
        .map(|n| (*n).clone());
    let (specs, source) = if m.live {
        (m.specs.clone(), DISTRO_SPECS.to_string())
    } else {
        let from_sfs = puppy_sfs.as_ref().and_then(|n| {
            sys.run("unsquashfs", &["-cat", &join(&dir, n), "etc/DISTRO_SPECS"])
                .filter(|t| t.contains("DISTRO_"))
                .map(|t| (parse_distro_specs(&t), format!("{n} etc/DISTRO_SPECS")))
        });
        match from_sfs {
            Some((sp, src)) => (Some(sp), src),
            None => {
                let by_name = puppy_sfs.as_deref().and_then(specs_from_sfs_name);
                if let Some(n) = &puppy_sfs {
                    said.warn(sys, code::DISTRO_FROM_NAME, format!("Puppy: {n}'s etc/DISTRO_SPECS couldn't be read (`unsquashfs -cat`: is squashfs-tools installed?): the release is taken from the file's name"));
                }
                (by_name, format!("{} (its name)", puppy_sfs.as_deref().unwrap_or("?")))
            }
        }
    };
    let specs = specs.unwrap_or_default();
    match specs.file_prefix.as_deref() {
        Some(VARIANT) => {}
        Some(p) => said.refuse(code::DISTRO, format!("Puppy: DISTRO_FILE_PREFIX is {p}: bko-holt supports TrixiePup64 Wayland ({VARIANT}) only")),
        None => said.refuse(code::DISTRO, format!("Puppy: no DISTRO_FILE_PREFIX in DISTRO_SPECS ({source}), so which Puppy this is isn't known")),
    }
    if let Some(a) = specs.target_arch.as_deref().filter(|a| *a != "x86_64") {
        said.refuse(code::DISTRO, format!("Puppy: DISTRO_TARGETARCH is {a}: only x86_64 is supported"));
    }
    c.arch = Some(specs.target_arch.clone().unwrap_or_else(|| "x86_64".into()));
    c.distro = Obj::new()
        .set("source", source)
        .set("name", specs.name.clone())
        .set("version", specs.version.clone())
        .set("file_prefix", specs.file_prefix.clone())
        .set("target_arch", specs.target_arch.clone())
        .set("compat_version", specs.compat_version.clone())
        .build();
    c.os = Some(os_release(&specs));
    // The save folder: PUPSAVE's live, else the one in the directory named
    // for the prefix (`dpupt64wsave`, or `dpupt64wsave-NAME`).
    let prefix = specs.file_prefix.clone().unwrap_or_else(|| VARIANT.into());
    let save_rel = match m.pupstate.as_ref().and_then(Pupstate::save_path) {
        Some(p) => Some(p),
        None => {
            let mut cands: Vec<String> = names
                .iter()
                .filter(|n| n.starts_with(&format!("{prefix}save")))
                .filter(|n| sys.is_dir(&join(&dir, n)) && sys.is_dir(&join(&dir, &format!("{n}/{UPPER}"))))
                .cloned()
                .collect();
            cands.sort();
            if cands.len() > 1 {
                said.refuse(code::DUPLICATE, format!("Puppy: {} has {} save folders ({}): Puppy asks at boot which to use, so which is the system's isn't known; leave one", if psubdir.is_empty() { "/" } else { psubdir }, cands.len(), cands.join(", ")));
            }
            cands.first()
                .map(|n| join(psubdir, n).trim_start_matches('/').to_string())
        }
    };
    match &save_rel {
        Some(r) if !safe_rel(r) => said.refuse(code::NO_SAVE, format!("Puppy: the save folder's path {r:?} has characters load doesn't put in a glob or a path")),
        Some(_) => {}
        None => said.refuse(code::NO_SAVE, format!("Puppy: no save folder ({prefix}save with an upper/) in {}: nothing of the running system is on the disk (PUPMODE 5); shut down and save, then dump", if psubdir.is_empty() { "/" } else { psubdir })),
    }
    if let Some(r) = &save_rel {
        let at = join(base, r);
        let upper = join(&at, UPPER);
        let work = join(&at, WORK);
        let work_entries = sys.list(&work);
        let index = sys.list(&join(&work, "index"));
        if !index.is_empty() {
            said.warn(sys, code::WORK_INDEX, format!("Puppy: the overlay's inodes index ({r}/work/index, {} entries) is in use: load restores work/ empty, and overlayfs starts a new index at the next mount", index.len()));
        }
        if !sys.is_dir(&upper) {
            said.refuse(code::NO_SAVE, format!("Puppy: the save folder {r} has no {UPPER}/: not a save folder this Puppy makes (a save file, an encrypted one, or a save folder from before overlayfs)"));
        }
        let count = sys.is_dir(&upper).then(|| count_upper(&sys.p(&upper))).flatten();
        c.save = Obj::new()
            .set("path", r.as_str())
            .set("upper", sys.is_dir(&upper))
            .set("work", sys.is_dir(&work))
            .set("work_entries", work_entries)
            .set("upper_entries", count.as_ref().map(|x| x.entries))
            .set("whiteouts", count.as_ref().map(|x| x.whiteouts))
            .set("other_devices", count.as_ref().map(|x| x.other_devices))
            .build();
    }
    c.fsckme = sys.exists(&join(base, FSCKME)) || sys.exists(&join(&dir, FSCKME));
    c
}

fn build(sys: &Sys, f: Option<Found>, mut said: Said, m: &Seen) -> Dump {
    let Some(f) = f else {
        if said.refusals.is_empty() {
            said.refuse(code::NOT_FRUGAL, "Puppy: no frugal install's partition was found");
        }
        return finish(
            Obj::new().set("live", m.live),
            &said,
            Vec::new(),
            Vec::new(),
            None,
            None,
        );
    };
    let disk_name = name(&f.disk);
    let esp = f
        .esp
        .as_ref()
        .map_or(Value::Null, |p| esp_json(sys, &node(&f.disk), p));
    if f.esp.is_some() && esp.get("read") != Some(&Value::Bool(true)) {
        said.refuse(code::ESP, format!("Puppy: the ESP {} couldn't be read, so what boots this install isn't known", f.esp.as_ref().map(name).unwrap_or_default()));
    }
    if esp.get("read") == Some(&Value::Bool(true)) && esp.get("shim") != Some(&Value::Bool(true)) {
        // DECISION(puppy-without-shim): Puppy without FrugalPup's shim on the ESP is refused at the
        // dump. Alternative: back it up with a warning. User, 2026-12-12.
        said.refuse(code::NO_SHIM, format!("Puppy: the ESP {} has no {SHIM} (FrugalPup's shim for a fixed disk), which the NVRAM entry \"{NVRAM_LABEL}\" boots: restored, this install would get no NVRAM entry and boot nothing; put FrugalPup's UEFI boot files back on the ESP, then dump", f.esp.as_ref().map(name).unwrap_or_default()));
    }
    let psubdir = if m.live {
        m.pupstate
            .as_ref()
            .and_then(|p| p.psubdir.clone())
            .unwrap_or_default()
    } else {
        m.psubdir.clone().unwrap_or_default()
    };
    let psubdir = if psubdir.is_empty() || psubdir.starts_with('/') {
        psubdir
    } else {
        format!("/{psubdir}")
    };
    if !safe_rel(&psubdir) {
        said.refuse(code::NOT_FRUGAL, format!("Puppy: PSUBDIR {psubdir:?} has characters load doesn't put in a glob or a path"));
    }
    let save_there = mounted_at(&f.save).iter().any(|x| x == SAVE_AT);
    let mut log = Vec::new();
    let collected = if m.live && !save_there {
        // Refused, and not read: live, a mount of dump's own would be of a
        // device the running system may be writing, and under RUN_DIR,
        // which on Puppy is a directory of the save layer (/run is no
        // tmpfs there).  A live dump makes no directory and no mount.
        said.refuse(code::SAVE_NOT_MOUNTED, format!("Puppy: {} isn't mounted at {SAVE_AT}, where Puppy's initrd mounts the frugal install's partition: not a running frugal install as this module knows it", name(&f.save)));
        Collected::default()
    } else {
        with_read(sys, &f.save, SAVE_AT, "save", &mut log, |b| match b {
            Some(base) if is_installed_root(sys, base) => {
                said.refuse(code::INSTALLED_ROOT, installed_root_refusal(&name(&f.save), if psubdir.is_empty() { "/" } else { &psubdir }));
                Collected::default()
            }
            Some(base) => collect(sys, base, &psubdir, m, &mut said),
            None => Collected::default(),
        })
    };
    for r in log {
        said.refuse(code::FS_LOG, r);
    }
    let said_why = said.refusals.iter().any(|(c, _)| {
        matches!(*c, code::FS_LOG | code::SAVE_NOT_MOUNTED | code::INSTALLED_ROOT)
    });
    if collected.frugal.is_null() && !said_why {
        said.refuse(code::SAVE_UNREAD, format!("Puppy: {} couldn't be read (not mounted at {SAVE_AT}, and a read-only mount failed or dump isn't root)", name(&f.save)));
    }
    // What names the partition's UUID: SAVESPEC and GRUB's configuration.
    let uuid = s(&f.save, &["content", "uuid"]).unwrap_or("").to_ascii_lowercase();
    let grub = esp
        .get("grub_cfg_uuids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut named: Vec<String> = grub
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if let Some(id) = &collected.savespec_id {
        named.push(id.clone());
    }
    let other: Vec<&String> = named
        .iter()
        .filter(|u| !uuid.is_empty() && u.contains('-') && u.to_ascii_lowercase() != uuid)
        .collect();
    if !other.is_empty() {
        said.warn(sys, code::UUID_MISMATCH, format!("Puppy: SAVESPEC or the ESP's grub.cfg names {} where the frugal install's partition is {uuid}: restored as they are, they find nothing there", other.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if !m.live && collected.fsckme {
        said.warn(sys, code::UNCLEAN, format!("Puppy: {FSCKME} is there: Puppy wasn't shut down cleanly, so the save folder may be as a power cut left it"));
    }
    let sources = sources_of(&f, m.live);
    let devices: Vec<String> = sources.iter().filter_map(|x| x.device.clone()).collect();
    let mut partitions = Vec::new();
    if let Some(p) = &f.esp {
        partitions.push(part_json("esp", &f.disk, p, ESP_AT));
    }
    partitions.push(part_json("save", &f.disk, &f.save, SAVE_AT));
    let ps = m.pupstate.as_ref().map(|p| {
        Obj::new()
            .set("pupmode", p.pupmode)
            .set("pdev1", p.pdev1.clone())
            .set("dev1fs", p.dev1fs.clone())
            .set("psubdir", p.psubdir.clone())
            .set("pupsave", p.pupsave.clone())
            .set("save_layer", p.save_layer.clone())
            .set("pmedia", p.pmedia.clone())
            .build()
    });
    let o = Obj::new()
        .set("live", m.live)
        .set("disk", disk_name.as_str())
        .set("partitions", partitions)
        .set("pupmode", m.pupstate.as_ref().and_then(|p| p.pupmode))
        .set("pupstate", ps)
        .set("distro", collected.distro)
        .set("psubdir", psubdir.as_str())
        .set("frugal", collected.frugal)
        .set("save", collected.save)
        .set("esp", esp)
        .set("fsckme_flg", collected.fsckme)
        .set(
            "nvram",
            Obj::new()
                .set("label", NVRAM_LABEL)
                .set("loader", NVRAM_LOADER)
                .set("replaces", NVRAM_REPLACES)
                .build(),
        );
    finish(o, &said, sources, devices, collected.os, collected.arch)
}

/// The live input from the report.
pub struct LiveInput<'a> {
    pub disks: &'a [Value],
    /// The generic `backup_sources`, for the warning about what isn't in the tree.
    pub sources: &'a [BackupSource],
    pub own: &'a crate::covered::OwnPlaces<'a>,
}

/// boot.puppy of a running Puppy (/etc/rc.d/PUPSTATE is there), None for
/// any other system (EasyOS too: `crate::easyos`).
pub fn live(sys: &Sys, i: &LiveInput<'_>) -> Option<Dump> {
    if crate::easyos::is_easyos(sys) {
        return None;
    }
    let text = sys.read(PUPSTATE)?;
    let ps = parse_pupstate(&text);
    let mut said = Said::default();
    if let Some(r) = pupmode_refusal(ps.pupmode) {
        said.refuse(code::PUPMODE, r);
    }
    let save = ps.save_part().or_else(|| ps.pdev1.clone());
    if let (Some(a), Some(b)) = (ps.save_part(), ps.pdev1.as_ref()) {
        if a != *b {
            said.refuse(code::LAYOUT, format!("Puppy: the save layer is on {a}, the sfs files on {b}: bko-holt reads a frugal install with its save folder on the same partition only"));
        }
    }
    let found = match &save {
        Some(p) => find(i.disks, p, &mut said),
        None => {
            said.refuse(code::NOT_FRUGAL, format!("Puppy: {PUPSTATE} names no partition (PDEV1, PUPSAVE): booted from a CD or with no frugal install"));
            None
        }
    };
    // Another disk over one of the two: refused before it is read there.
    if let Some(f) = &found {
        let sources = sources_of(f, true);
        let hidden = i.own.refusals("Puppy", &sources);
        if !hidden.is_empty() {
            for r in hidden {
                said.refuse(code::COVERED, r);
            }
            let o = Obj::new().set("live", true);
            return Some(finish(o, &said, sources, Vec::new(), None, None));
        }
    }
    // The overlay `/` itself is never a source (mounts.rs skips it): what
    // it shows is the partition's sfs files under the save folder's upper.
    let m = Seen {
        live: true,
        pupstate: Some(ps),
        specs: sys.read(DISTRO_SPECS).map(|t| parse_distro_specs(&t)),
        psubdir: None,
    };
    let mut d = build(sys, found, said, &m);
    // Every other file system mounted: not in the tree, said now.
    let others: Vec<&BackupSource> = i
        .sources
        .iter()
        .filter(|x| x.device.as_ref().is_none_or(|dv| !d.devices.contains(dv)))
        .filter(|x| !i.own.hides(&x.path))
        .collect();
    for x in &others {
        sys.warn(format!("Puppy: {} ({}) is not in the backup tree, which is the frugal install's partition and the ESP only (docs/design/puppy.md); its files are not backed up", x.path, x.device.as_deref().unwrap_or(&x.source)));
    }
    if !others.is_empty() {
        add_warning_code(&mut d.json, code::OTHER_MOUNT);
    }
    Some(d)
}

fn add_warning_code(v: &mut Value, c: &str) {
    if let Some(Value::Arr(a)) = v.get_mut("warning_codes") {
        if !a.iter().any(|x| x.as_str() == Some(c)) {
            a.push(Value::from(c));
        }
    }
}

/// Whether a disk read offline may hold a Puppy frugal install: a GPT
/// table with an ESP and an ext4 partition (only those are mounted to look).
pub fn may_be_puppy_disk(d: &Value) -> bool {
    s(d, &["partition_table", "type"]) == Some("gpt")
        && parts(d).any(is_esp)
        && parts(d).any(|p| fstype(p) == "ext4")
}

/// boot.puppy of the disks DISKS read offline (`dump --disk`, `source
/// open`'s chrooted dump), None when no ext4 on them holds a frugal
/// install.  Each ext4 partition of a disk that `may_be_puppy_disk` is
/// mounted read-only to look (`crate::rolog`).
pub fn offline(sys: &Sys, disks: &[Value]) -> Option<Dump> {
    let mut hits: Vec<(Value, String)> = Vec::new();
    let mut roots: Vec<String> = Vec::new();
    let mut log = Vec::new();
    for d in disks.iter().filter(|d| may_be_puppy_disk(d)) {
        for p in parts(d).filter(|p| fstype(p) == "ext4") {
            let (dirs, root) =
                with_read(sys, p, "", &format!("probe-{}", name(p)), &mut log, |b| {
                    b.map(|b| (frugal_dirs(sys, b), is_installed_root(sys, b)))
                        .unwrap_or_default()
                });
            if root && !dirs.is_empty() {
                let dirs: Vec<&str> = dirs.iter().map(|x| if x.is_empty() { "/" } else { x.as_str() }).collect();
                roots.push(installed_root_refusal(&name(p), &dirs.join(", ")));
            } else {
                hits.extend(dirs.into_iter().map(|x| (p.clone(), x)));
            }
        }
    }
    let mut said = Said::default();
    let none = Seen { live: false, pupstate: None, specs: None, psubdir: None };
    if !roots.is_empty() {
        for r in roots {
            said.refuse(code::INSTALLED_ROOT, r);
        }
        return Some(build(sys, None, said, &none));
    }
    let (part, psubdir) = match hits.as_slice() {
        [] => {
            if log.is_empty() {
                return None;
            }
            // An ext4 that couldn't be read: whether it holds a frugal
            // install isn't known (it may well be another system's).
            for r in log {
                let r = r.strip_prefix("Puppy: ").unwrap_or(&r);
                said.refuse(code::FS_LOG, format!("while looking for a Puppy Linux frugal install (no RedoxFS, GENODE partition or Tiny Hat's TINYHAT is on the disks either): {r}"));
            }
            return Some(build(sys, None, said, &none));
        }
        [(p, x)] => (p.clone(), x.clone()),
        more => {
            said.refuse(code::DUPLICATE, format!("Puppy: {} frugal installs on the disks ({}): dump --disk the disk of one, or leave one", more.len(), more.iter().map(|(p, x)| format!("{}:{}", name(p), if x.is_empty() { "/" } else { x })).collect::<Vec<_>>().join(", ")));
            return Some(build(sys, None, said, &none));
        }
    };
    let found = find(disks, &name(&part), &mut said);
    let m = Seen {
        live: false,
        pupstate: None,
        specs: None,
        psubdir: Some(psubdir),
    };
    Some(build(sys, found, said, &m))
}

/// BOOT (the dump's boot section) with boot.puppy in it.
pub fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("puppy", d.json.clone());
    }
    boot
}

/// Why a dump can't be used, when it's Puppy's and refused.
pub fn refusal(v: &Value) -> Option<String> {
    let r: Vec<&str> = v
        .at(&["boot", "puppy", "refusals"])
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!r.is_empty()).then(|| r.join("; "))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// TrixiePup64 Wayland 2606's /etc/DISTRO_SPECS, the fields read.
    pub(crate) const SPECS: &str = "#One or more words that identify this distribution:\nDISTRO_NAME='TrixiePup64 Wayland'\n#version number of this distribution:\nDISTRO_VERSION='2606'\nDISTRO_BINARY_COMPAT='debian'\nDISTRO_FILE_PREFIX='dpupt64w'\nDISTRO_COMPAT_VERSION='trixie'\nDISTRO_TARGETARCH='x86_64'\nDISTRO_DB_SUBNAME='dpupt64w'\nDISTRO_PUPPYSFS='puppy_dpupt64w_2606.sfs'\n";

    /// PUPSTATE of a PUPMODE 12 boot from nvme0n1p2 (FrugalPup's layout).
    pub(crate) fn pupstate(mode: u32) -> String {
        format!("PUPMODE={mode}\nPDEV1='nvme0n1p2'\nDEV1FS='ext4'\nPUPSFS='nvme0n1p2,ext4,/trixiepup64w/puppy_dpupt64w_2606.sfs'\nPUPSAVE='nvme0n1p2,ext4,/trixiepup64w/dpupt64wsave'\nPMEDIA='atahd'\nSAVE_LAYER='/pup_rw'\nPUP_LAYER='/pup_ro2'\n#The partition that has the dpupt64wsave file is mounted here:\nPUP_HOME='/mnt/dev_save'\nPSUBDIR='/trixiepup64w'\n")
    }

    #[test]
    fn reads_pupstate() {
        let p = parse_pupstate(&pupstate(12));
        assert_eq!(p.pupmode, Some(12));
        assert_eq!(p.pdev1.as_deref(), Some("nvme0n1p2"));
        assert_eq!(p.psubdir.as_deref(), Some("/trixiepup64w"));
        assert_eq!(p.save_part().as_deref(), Some("nvme0n1p2"));
        assert_eq!(p.save_path().as_deref(), Some("trixiepup64w/dpupt64wsave"));
        assert_eq!(p.pmedia.as_deref(), Some("atahd"));
        let none = parse_pupstate("PUPMODE=5\nPDEV1=''\nPUPSAVE=''\n");
        assert_eq!((none.pupmode, none.save_part()), (Some(5), None));
        assert_eq!(none.pdev1, None);
    }

    /// PUPMODE 12 only; 13 and 5 refused, each saying why.
    #[test]
    fn pupmode_refusals() {
        assert_eq!(pupmode_refusal(Some(12)), None);
        let r13 = pupmode_refusal(Some(13)).unwrap();
        assert!(r13.contains("PUPMODE 13") && r13.contains("in RAM") && r13.contains("offline"), "{r13}");
        let r5 = pupmode_refusal(Some(5)).unwrap();
        assert!(r5.contains("PUPMODE 5") && r5.contains("no save folder"), "{r5}");
        assert!(pupmode_refusal(Some(6)).unwrap().contains("PUPMODE 12 only"));
        assert!(pupmode_refusal(None).unwrap().contains("no PUPMODE"));
    }

    #[test]
    fn distro_specs_and_os_release() {
        let s = parse_distro_specs(SPECS);
        assert_eq!(s.file_prefix.as_deref(), Some("dpupt64w"));
        assert_eq!(s.version.as_deref(), Some("2606"));
        let o = os_release(&s);
        assert_eq!((o.get("ID"), o.get("VERSION_ID"), o.get("VARIANT_ID")), (Some("puppy"), Some("2606"), Some("dpupt64w")));
        assert_eq!(o.get("PRETTY_NAME"), Some("Puppy Linux TrixiePup64 Wayland 2606"));
        assert!(crate::osrel::check_supported(Some(&o)).is_ok());
        // Another release isn't claimed; bdrv's os-release is never read.
        let mut other = s.clone();
        other.version = Some("2610".into());
        assert!(crate::osrel::check_supported(Some(&os_release(&other))).is_err());
        let n = specs_from_sfs_name("puppy_dpupt64w_2606.sfs").unwrap();
        assert_eq!((n.file_prefix.as_deref(), n.version.as_deref()), (Some("dpupt64w"), Some("2606")));
        assert_eq!(specs_from_sfs_name("zdrv_dpupt64w_2606.sfs"), None);
    }

    #[test]
    fn frugal_names_and_grub() {
        let n = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert!(is_frugal(&n(&["vmlinuz", "initrd.gz", "puppy_dpupt64w_2606.sfs", "SAVESPEC"])));
        assert!(!is_frugal(&n(&["vmlinuz", "initrd.gz", "zdrv_dpupt64w_2606.sfs"])));
        assert!(!is_frugal(&n(&["vmlinuz", "puppy_dpupt64w_2606.sfs"])));
        let cfg = "insmod part_gpt\nsearch --no-floppy --fs-uuid --set=root 0a1b2c3d-1111-4222-8333-444455556666\nmenuentry \"x\" {\n  linux /trixiepup64w/vmlinuz pmedia=atahd pdrv=0a1b2c3d-1111-4222-8333-444455556666 psubdir=/trixiepup64w pfix=fsck,fsckp,trim TZ=GMT0\n}\n# pdrv=commented\nsearch.fs_uuid 9999 root\n";
        assert_eq!(grub_uuids(cfg), ["0a1b2c3d-1111-4222-8333-444455556666", "9999"]);
        let (id, dir) = parse_savespec("# x\nSS_ID='0a1b'\nSS_DIR='/trixiepup64w'\n");
        assert_eq!((id.as_deref(), dir.as_deref()), (Some("0a1b"), Some("/trixiepup64w")));
        assert!(safe_rel("/trixiepup64w") && safe_rel("trixiepup64w/dpupt64wsave") && safe_rel(""));
        assert!(!safe_rel("/a/../b") && !safe_rel("/a*") && !safe_rel("/a b"));
    }

    /// The disk's layout: GPT with one ESP and the ext4; another partition
    /// (but swap), MBR, or another file system refused.
    #[test]
    fn layout_checks() {
        let part = |n: &str, ty: &str, fs: &str| format!(r#"{{"name": "{n}", "number": 1, "type": "{ty}", "content": {{"type": "{fs}"}}}}"#);
        let disk = |table: &str, ps: &[String]| crate::json::parse(&format!(r#"{{"name": "nvme0n1", "partition_table": {{"type": "{table}"}}, "partitions": [{}]}}"#, ps.join(", "))).unwrap();
        let esp = part("nvme0n1p1", crate::parttable::ESP, "vfat");
        let save = part("nvme0n1p2", "0fc63daf-8483-4772-8e79-3d69d8477de4", "ext4");
        let codes = |d: &Value| {
            let mut said = Said::default();
            let f = find(std::slice::from_ref(d), "nvme0n1p2", &mut said);
            (f.map(|f| f.esp.is_some()), said.refusals.iter().map(|(c, _)| *c).collect::<Vec<_>>())
        };
        assert_eq!(codes(&disk("gpt", &[esp.clone(), save.clone()])), (Some(true), vec![]));
        let swap = part("nvme0n1p3", "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f", "swap");
        assert_eq!(codes(&disk("gpt", &[esp.clone(), save.clone(), swap])), (Some(true), vec![]));
        let home = part("nvme0n1p3", "0fc63daf-8483-4772-8e79-3d69d8477de4", "xfs");
        assert_eq!(codes(&disk("gpt", &[esp.clone(), save.clone(), home])), (Some(true), vec![code::LAYOUT]));
        assert_eq!(codes(&disk("dos", &[esp.clone(), save.clone()])).1, vec![code::LAYOUT]);
        assert_eq!(codes(&disk("gpt", &[save.clone()])), (Some(false), vec![code::ESP]));
        let f2 = part("nvme0n1p2", "0fc63daf-8483-4772-8e79-3d69d8477de4", "f2fs");
        assert_eq!(codes(&disk("gpt", &[esp, f2])).1, vec![code::NOT_EXT4]);
        let mut said = Said::default();
        assert!(find(&[disk("gpt", &[])], "sda1", &mut said).is_none());
        assert_eq!(said.refusals[0].0, code::NOT_FRUGAL);
    }

    /// The upper's whiteouts counted (0:0 character devices) where the test
    /// can make one (root, or a user namespace's CAP_MKNOD): else skipped.
    #[test]
    #[cfg(target_os = "linux")]
    fn counts_whiteouts() {
        let t = crate::testutil::Tree::new("puppy-upper");
        t.file("/upper/etc/hostname", "x\n").dir("/upper/var/empty");
        let p = t.p("/upper/etc/gone");
        let made = std::process::Command::new("mknod")
            .arg(&p)
            .args(["c", "0", "0"])
            .output()
            .is_ok_and(|o| o.status.success());
        let c = count_upper(&t.p("/upper")).unwrap();
        if made {
            assert_eq!((c.whiteouts, c.other_devices), (1, 0));
            assert_eq!(c.entries, 5);
        } else {
            eprintln!("SKIP: mknod of a whiteout needs CAP_MKNOD");
            assert_eq!((c.whiteouts, c.entries), (0, 4));
        }
        assert_eq!(count_upper(&t.p("/nothing")), None);
    }

    #[test]
    fn refusal_reads_the_section() {
        let v = crate::json::parse(r#"{"boot": {"puppy": {"refusals": ["a", "b"]}}}"#).unwrap();
        assert_eq!(refusal(&v).as_deref(), Some("a; b"));
        let none = crate::json::parse(r#"{"boot": {"puppy": {"refusals": []}}}"#).unwrap();
        assert_eq!(refusal(&none), None);
    }
}
