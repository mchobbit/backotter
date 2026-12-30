//! Tiny Hat (docs/design/tinyhat.md): how to tell a disk is one, and what
//! the dump records of it (boot.tinyhat).
//!
//! Tiny Hat is a written image, not an installed system: an MBR disk (its
//! id 0x7417a700, the same on every disk) with a FAT ESP (p1), an XFS
//! labelled TINYHAT (p2: the kernel, the initramfs, GRUB's configuration
//! and `tinyhat/root.sfs`, a squashfs of the whole root) and an XFS
//! labelled THDATA (p3, which the initramfs makes at the first boot, or
//! `/usr/lib/tinyhat/persist` when the initramfs didn't).  `/` is an overlay: the squashfs below,
//! `THDATA/root-<squashfs mkfs time>/upper` above.  The boot sector holds
//! GRUB's boot.img and the gap after it core.img, which exist as no file.
//!
//! The backup's tree is the three partitions, and nothing under `/`:
//! `/run/tinyhat/boot` (p2, the initramfs's own mount point, which it
//! detaches), `/run/tinyhat/esp` (p1, which nothing mounts there: the udev
//! rule automounts it at /media/NAME) and `/persist` (THDATA, where
//! tinyhat-persist.service mounts it).  They replace
//! `storage.backup_sources`, each not mounted there with the read-only
//! mount a backup makes for it (p1 is read at /media/NAME too).  dump reads
//! p2 through a read-only mount of its own, p1 off the partition
//! (`crate::fatfs`).
//!
//! Live (`live`), the running system is told by os-release's ID=tinyhat;
//! offline (`offline`, `dump --disk` from the rescue system), by the disk:
//! the id, a TINYHAT XFS at p2 with `tinyhat/root.sfs` and
//! `boot/grub/arch.cfg` on it, and os-release read out of the squashfs
//! with `unsquashfs -cat`.  1.0.6 and older have no os-release of their
//! own and are refused (decision 4).

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::report::{BackupSource, MountHint};
use crate::snapcore::{Env, parse_grubenv};
use crate::sys::{RUN_DIR, RoMountWords, Sys};

/// os-release's ID (the squashfs's /etc/os-release; its usr/lib/os-release
/// is archlinux32's filesystem package's, ID=arch32).
pub const OS_ID: &str = "tinyhat";
/// The MBR's disk id, as `parttable` writes `disk_signature`.
pub const DISK_ID: &str = "7417a700";
/// Where p1 starts (mkdisk.sh): the gap after the MBR, which holds GRUB's
/// core.img, is sectors 1 to 2047.
pub const P1_START: u64 = 2048;
/// p2's XFS label, THDATA's, and machine mode's save file's.
pub const BOOT_LABEL: &str = "TINYHAT";
pub const DATA_LABEL: &str = "THDATA";
pub const SAVE_FILE_LABEL: &str = "THCONFIG";
/// The backup tree's three roots.
pub const BOOT_AT: &str = "/run/tinyhat/boot";
pub const ESP_AT: &str = "/run/tinyhat/esp";
pub const DATA_AT: &str = "/persist";
/// On p2.
pub const ROOT_SFS: &str = "tinyhat/root.sfs";
pub const ARCH_CFG: &str = "boot/grub/arch.cfg";
pub const KERNEL: &str = "boot/vmlinuz";
pub const INITRAMFS: &str = "boot/initramfs.img";
pub const GRUB_CFG: &str = "boot/grub/grub.cfg";
/// On p1: GRUB's environment (`th_mode`, `th_cmdline`), and the loaders.
pub const GRUBENV: &str = "tinyhat/grubenv";
pub const BOOTX64: &str = "EFI/BOOT/BOOTX64.EFI";
pub const BOOTIA32: &str = "EFI/BOOT/BOOTIA32.EFI";
/// The initramfs's notes for the running system: the THDATA root it put
/// the upper in (only when it found THDATA), and the boot partition.
pub const PERSISTROOT: &str = "/run/tinyhat/persistroot";
pub const BOOTDEV: &str = "/run/tinyhat/bootdev";
/// pacman's lock, held while it changes the database.
pub const PACMAN_LOCK: &str = "var/lib/pacman/db.lck";
pub const PACMAN_LOCAL: &str = "var/lib/pacman/local";
/// The architectures arch.cfg names that this reads: `x86_64`, and i686
/// read offline only (docs/design/tinyhat.md, TH9).
pub const ARCHES: [&str; 2] = ["x86_64", "i686"];
/// Why the 32-bit image is never dumped live (dump's refusal, and load's of
/// a dump that says it was).
pub const I686_LIVE: &str = "Tiny Hat: the 32-bit (i686) image can't be dumped live: bko-holt is a 64-bit program, which its 32-bit kernel can't run; shut it down and dump its disk offline with `bko-holt dump --disk /dev/DISK` from BackOtter's 64-bit rescue image";
/// Under this share of /persist free, the dump warns.
pub const LOW_FREE_PERCENT: u64 = 5;

/// The codes of boot.tinyhat's refusals (`refusal_codes`, beside
/// `refusals`, in the same order) and of its warnings (`warning_codes`).
pub mod code {
    /// Booted from the .iso: no writable disk, nothing to restore.
    pub const ISO: &str = "iso";
    /// Mode `machine` with a save file (its config.img on another system's
    /// partition, which is that system's backup's).
    pub const MACHINE_SAVE_FILE: &str = "machine_save_file";
    /// No THDATA: mode `none`, or never booted (nothing is kept).
    pub const NO_THDATA: &str = "no_thdata";
    /// Live: the THDATA on the Tiny Hat disk isn't mounted at /persist
    /// (something else is, or nothing).
    pub const PERSIST_NOT_THDATA: &str = "persist_not_thdata";
    /// An aarch64 or rpi4 image (or one with no arch.cfg).
    pub const ARCH: &str = "arch";
    /// More than one TINYHAT or THDATA found.
    pub const DUPLICATE: &str = "duplicate";
    /// The disk isn't laid out as a Tiny Hat image is (the id, p1, p2,
    /// root.sfs).
    pub const LAYOUT: &str = "layout";
    /// TINYHAT couldn't be read (not mounted, and not mountable here).
    pub const BOOT_UNREAD: &str = "boot_unread";
    /// THDATA couldn't be read offline.
    pub const DATA_UNREAD: &str = "data_unread";
    /// Offline, an XFS (THDATA, which Tiny Hat never unmounts cleanly, or
    /// TINYHAT) whose log isn't clean, and no throwaway snapshot to replay
    /// it into (`crate::xfslog`): not read, rather than read stale or
    /// written.
    pub const XFS_LOG: &str = "xfs_log";
    /// The squashfs's os-release isn't Tiny Hat's (1.0.6 and older have
    /// none), or couldn't be read.
    pub const OS_RELEASE: &str = "os_release";
    /// Live: another disk is mounted over one of its partitions, where the
    /// backup reads it (`crate::covered`).
    pub const COVERED: &str = "covered";

    /// Warnings.
    pub const PACMAN_LOCKED: &str = "pacman_locked";
    pub const PERSIST_LOW_FREE: &str = "persist_low_free";
    pub const OTHER_MOUNT: &str = "other_mount";
    pub const UPPER_IN_RAM: &str = "upper_in_ram";
    pub const MACHINE_MODE: &str = "machine_mode";
    pub const I686_OFFLINE: &str = "i686_offline";
    pub const NO_CURRENT_ROOT: &str = "no_current_root";
}

// ---- parsers ------------------------------------------------------------

/// arch.cfg's `set tinyhat_arch=VALUE` (quotes dropped).
pub fn parse_arch_cfg(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let assignment = line.strip_prefix("set ").unwrap_or(line).trim();
        let value = assignment.strip_prefix("tinyhat_arch=")?;
        let value = value.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// A squashfs 4.0 superblock's fields the dump records.
#[derive(Debug, Clone, PartialEq)]
pub struct SquashfsSuper {
    pub inodes: u32,
    /// `mkfs_time`: the creation time, which names THDATA's `root-` directory.
    pub mkfs_time: u32,
    pub block_size: u32,
    pub compression: u16,
    pub version: (u16, u16),
    pub bytes_used: u64,
}

/// The superblock at B's start (its first 96 bytes), None for anything
/// but squashfs ("hsqs", little-endian).
pub fn parse_squashfs_super(b: &[u8]) -> Option<SquashfsSuper> {
    // autorewritten
    use crate::bytes::{le16, le32, le64};
    if b.len() < 96 || !b.starts_with(b"hsqs") {
        return None;
    }
    Some(SquashfsSuper {
        inodes: le32(b, 4),
        mkfs_time: le32(b, 8),
        block_size: le32(b, 12),
        compression: le16(b, 20),
        version: (le16(b, 28), le16(b, 30)),
        bytes_used: le64(b, 40),
    })
}

/// squashfs's compressor ids.
pub fn compression_name(id: u16) -> &'static str {
    // autoreviewed: original kept
    match id {
        1 => "gzip",
        2 => "lzma",
        3 => "lzo",
        4 => "xz",
        5 => "lz4",
        6 => "zstd",
        _ => "unknown",
    }
}

/// Whether AVAIL of SIZE bytes is under `LOW_FREE_PERCENT`.
pub fn low_free(size: u64, avail: u64) -> bool {
    size > 0 && avail.saturating_mul(100) < size.saturating_mul(LOW_FREE_PERCENT)
}

/// The THDATA directory the initramfs puts the upper of the squashfs made
/// at `MKFS_TIME` in.
pub fn root_dir_name(mkfs_time: u32) -> String {
    format!("root-{mkfs_time}")
}

/// A bzImage's version string's first word (the setup header's `HdrS` at
/// 0x202, at 0x20e the offset less 0x200 of the string, which ends with a
/// NUL; no more than 256 bytes of it are looked at).
pub fn bzimage_version(b: &[u8]) -> Option<String> {
    // autorewritten
    if b.get(0x202..0x206)? != b"HdrS" {
        return None;
    }
    let offset = crate::bytes::le16(b.get(0x20e..0x210)?, 0);
    let text = b.get(0x200 + usize::from(offset)..)?;
    let text = &text[..text.len().min(256)];
    let version = text.split(|&c| c == 0).next()?;
    String::from_utf8_lossy(version)
        .split_whitespace()
        .next()
        .map(str::to_string)
}

/// The persistence mode the kernel's command line asks for, as
/// `/usr/lib/tinyhat/persist` reads it: `stick` unless `tinyhat.persist=`
/// says otherwise; `tinyhat.nopersist` is `none`.  The last such word wins.
pub fn cmdline_mode(cmdline: &str) -> String {
    let mut words = cmdline.split_whitespace().rev();
    let mode = words.find_map(|word| match word {
        "tinyhat.nopersist" => Some("none"),
        _ => word
            .strip_prefix("tinyhat.persist=")
            .filter(|mode| !mode.is_empty()),
    });
    mode.unwrap_or("stick").to_string()
}

/// A pacman database directory's name, `NAME-PKGVER-PKGREL`, as
/// (name, "PKGVER-PKGREL").
pub fn pacman_dir(d: &str) -> Option<(String, String)> {
    let (rest, rel) = d.rsplit_once('-')?;
    let (name, ver) = rest.rsplit_once('-')?;
    let whole = !name.is_empty() && !ver.is_empty() && !rel.is_empty();
    whole.then(|| (name.to_string(), format!("{ver}-{rel}")))
}

/// The database directories `unsquashfs -l SFS var/lib/pacman/local` lists
/// (`squashfs-root/var/lib/pacman/local/DIR/...`), sorted, each once.
pub fn squashfs_pacman_dirs(listing: &str) -> Vec<String> {
    // autorewritten
    let dir_of = |line: &str| -> Option<String> {
        let path = line.trim().strip_prefix("squashfs-root/")?;
        let entry = path.strip_prefix(PACMAN_LOCAL)?.strip_prefix('/')?;
        let dir = entry.split('/').next()?;
        (!dir.is_empty()).then(|| dir.to_string())
    };
    let mut dirs: Vec<String> = listing.lines().filter_map(dir_of).collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// LOWER's database directories with the upper's ENTRIES over them, sorted:
/// a directory added, a whiteout (true) taking the lower's away.
pub fn merge_upper(mut lower: Vec<String>, entries: &[(String, bool)]) -> Vec<String> {
    // autorewritten
    for (dir, whiteout) in entries {
        if *whiteout {
            lower.retain(|d| d != dir);
        } else if !lower.contains(dir) {
            lower.push(dir.clone());
        }
    }
    lower.sort();
    lower
}

// ---- finding the disk ---------------------------------------------------

/// The text at PATH in V.
fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    v.str_at(path)
}

/// The partitions of the disk D.
fn parts(d: &Value) -> impl Iterator<Item = &Value> {
    d.arr_at(&["partitions"]).iter()
}

/// Whether P (a partition, or a whole disk) holds an XFS labelled LABEL.
fn is_xfs_labelled(p: &Value, label: &str) -> bool {
    s(p, &["content", "type"]) == Some("xfs") && s(p, &["content", "label"]) == Some(label)
}

/// Where the running system has P mounted.
fn mounted_at(p: &Value) -> Vec<String> {
    p.arr_at(&["mounted_at"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// V's kernel name, "" without one.
fn name(v: &Value) -> String {
    s(v, &["name"]).unwrap_or_default().to_string()
}

/// The node a partition is read through.
fn node(p: &Value) -> String {
    s(p, &["path"]).map_or_else(|| format!("/dev/{}", name(p)), str::to_string)
}

/// What `find` found: the Tiny Hat disk and its three partitions.
#[derive(Debug, Clone)]
pub struct Found {
    pub disk: Value,
    pub boot: Value,
    pub esp: Option<Value>,
    pub data: Option<Value>,
}

/// Refusals and warnings, each with its code; a message said again is kept
/// once.
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub refusals: Vec<(&'static str, String)>,
    pub warnings: Vec<(&'static str, String)>,
}

impl Said {
    /// Refuses the dump, for MSG; the same words are kept once.
    fn refuse(&mut self, code: &'static str, msg: impl Into<String>) {
        Self::add(&mut self.refusals, code, msg.into());
    }

    /// Said in the dump's own warnings (SYS's) too.
    fn warn(&mut self, sys: &Sys, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        sys.warn(msg.as_str());
        Self::add(&mut self.warnings, code, msg);
    }

    fn add(list: &mut Vec<(&'static str, String)>, code: &'static str, msg: String) {
        if !list.iter().any(|(_, m)| *m == msg) {
            list.push((code, msg));
        }
    }
}

/// Whether the disk D is laid out as Tiny Hat's image is: an MBR with the
/// id, and a TINYHAT XFS as partition 2.
pub fn is_tinyhat_disk(d: &Value) -> bool {
    s(d, &["partition_table", "type"]) == Some("dos")
        && s(d, &["partition_table", "disk_signature"]) == Some(DISK_ID)
        && parts(d).any(|p| p.get_u64("number") == Some(2) && is_xfs_labelled(p, BOOT_LABEL))
}

/// Every XFS labelled LABEL on DISKS, with its disk.  A whole-disk one too
/// (no table; it is then its own disk): counted, never the system's.
fn labelled<'a>(disks: &'a [Value], label: &str) -> Vec<(&'a Value, &'a Value)> {
    disks
        .iter()
        .flat_map(|d| std::iter::once(d).chain(parts(d)).map(move |p| (d, p)))
        .filter(|(_, p)| is_xfs_labelled(p, label))
        .collect()
}

/// Whether the partition P is the ESP of an x86 image.
fn is_esp(p: &Value) -> bool {
    matches!(s(p, &["type"]), Some("0xef" | "0x0c")) && s(p, &["content", "type"]) == Some("vfat")
}

/// The Tiny Hat disk among DISKS (a dump's storage.disks): its TINYHAT,
/// p1 and THDATA.  More than one TINYHAT or THDATA, or a THDATA off that
/// disk, is said in SAID; None when there's no TINYHAT to go by.
pub fn find(disks: &[Value], said: &mut Said) -> Option<Found> {
    // autorewritten
    let boots = labelled(disks, BOOT_LABEL);
    let datas = labelled(disks, DATA_LABEL);
    for (label, found) in [(BOOT_LABEL, &boots), (DATA_LABEL, &datas)] {
        if found.len() > 1 {
            let names: Vec<String> = found.iter().map(|(_, p)| name(p)).collect();
            said.refuse(
                code::DUPLICATE,
                format!(
                    "Tiny Hat: {} XFS file systems are labelled {label} ({}): \
                     another Tiny Hat disk is attached (every one has the same labels, \
                     XFS UUID and disk id); dump with --only-disk naming the system's own, \
                     or detach the other",
                    found.len(),
                    names.join(", ")
                ),
            );
        }
    }
    if boots.len() > 1 || datas.len() > 1 {
        return None;
    }
    let &(disk, boot) = boots.first()?;
    if !is_tinyhat_disk(disk) || boot == disk {
        said.refuse(
            code::LAYOUT,
            format!(
                "Tiny Hat: {} is labelled {BOOT_LABEL}, but isn't partition 2 of an MBR disk \
                 with the id 0x{DISK_ID} (the layout every Tiny Hat image has)",
                name(boot)
            ),
        );
    }
    let esp = parts(disk).find(|p| p.get_u64("number") == Some(1));
    if !esp.is_some_and(is_esp) {
        said.refuse(
            code::LAYOUT,
            format!(
                "Tiny Hat: partition 1 of {} isn't a FAT ESP (type ef): not the layout of a \
                 Tiny Hat image for x86 (an rpi4 image's p1 is the Pi's firmware)",
                name(disk)
            ),
        );
    }
    let data = match datas.first() {
        Some((d, p)) if name(d) != name(disk) => {
            said.refuse(
                code::LAYOUT,
                format!(
                    "Tiny Hat: {DATA_LABEL} is {}, not on the Tiny Hat disk {}: \
                     Tiny Hat uses only the THDATA of its own disk",
                    name(p),
                    name(disk)
                ),
            );
            None
        }
        own => own.map(|(_, p)| (*p).clone()),
    };
    Some(Found {
        disk: disk.clone(),
        boot: boot.clone(),
        esp: esp.cloned(),
        data,
    })
}

// ---- reading -------------------------------------------------------------

/// REL under the directory BASE.
fn join(base: &str, rel: &str) -> String {
    format!("{}/{rel}", base.trim_end_matches('/'))
}

/// XFS read-only, for dump's own mounts: no log recovery (nothing written
/// to the source), and nouuid (every TINYHAT has the same UUID, and a
/// THDATA restored from this one has its UUID too).  Offline, only for an
/// XFS whose log is clean (`crate::xfslog`): a dirty one is read through a
/// throwaway snapshot where its log is replayed.
pub const OWN_XFS_OPTIONS: &str = crate::xfslog::CLEAN_OPTIONS;
/// The read-only mount a live backup makes for TINYHAT (nouuid, as above),
/// which the running system has (its initramfs detaches the mount, and the
/// squashfs's loop device keeps it in use): a second mount takes the
/// kernel's own and replays nothing.
pub const HINT_XFS_OPTIONS: &str = "ro,nouuid,nodev,nosuid,noexec";
pub const HINT_VFAT_OPTIONS: &str = "ro,nodev,nosuid,noexec";

/// What an offline dump found of each XFS's log as it read it (by device,
/// for the backup's mount hint), and why one couldn't be read.
#[derive(Default)]
struct Logs {
    seen: Vec<(String, crate::xfslog::Log)>,
    refusals: Vec<String>,
}

impl Logs {
    fn of(&self, dev: &str) -> Option<&crate::xfslog::Log> {
        self.seen.iter().find(|(d, _)| d == dev).map(|(_, l)| l)
    }
}

/// F(Some(BASE)) with the partition P readable at BASE: where it is mounted
/// at AT, else a read-only mount of dump's own under `RUN_DIR`, removed
/// after; F(None) when that can't be made.  OFFLINE (`dump --disk`): an XFS
/// whose log isn't clean is mounted from a throwaway snapshot (`way_to_mount`);
/// what the log needed is noted in OFFLINE, and why when it can't be read so.
fn with_read<R: Default>(
    sys: &Sys,
    p: &Value,
    at: &str,
    tag: &str,
    offline: Option<&std::cell::RefCell<Logs>>,
    f: impl FnOnce(Option<&str>) -> R,
) -> R {
    // autorewritten
    if mounted_at(p).iter().any(|m| m == at) {
        return f(Some(at));
    }
    if !sys.privileged || !crate::sys::safe_name(&name(p), b"-_") {
        return f(None);
    }
    let tag = format!("tinyhat-{tag}");
    let Some((from, options, snapshot)) = way_to_mount(sys, p, &tag, offline) else {
        return f(None);
    };
    let own = format!("{RUN_DIR}/{tag}");
    let words = mount_words(p, &from, snapshot.as_ref(), &own);
    let mut f = Some(f);
    let answer = sys
        .with_ro_mount("xfs", options, &from, &own, &words, |base| {
            // Mounted: the snapshot goes with the mount.
            if let Some(x) = &snapshot
                && !crate::xfslog::release_when_unmounted(sys, x)
            {
                sys.warn(format!(
                    "Tiny Hat: {} (a throwaway snapshot of {}) isn't set to go when unmounted: \
                     `dmsetup remove {}` after this dump",
                    x.dev,
                    node(p),
                    x.name
                ));
            }
            f.take().map(|f| f(Some(base)))
        })
        .flatten();
    // F is still here when nothing was mounted.
    let Some(f) = f else {
        return answer.unwrap_or_default();
    };
    if let Some(x) = &snapshot {
        crate::xfslog::remove(sys, x);
    }
    f(None)
}

/// The device, options and snapshot of a read-only mount of the XFS P.
/// OFFLINE, one whose log isn't clean is mounted from a throwaway snapshot
/// (named for TAG), its log replayed there (`crate::xfslog`), never with
/// `norecovery` (stale) nor with recovery on the source (a write); None, and
/// why in OFFLINE, when no snapshot can be made.
fn way_to_mount(
    sys: &Sys,
    p: &Value,
    tag: &str,
    offline: Option<&std::cell::RefCell<Logs>>,
) -> Option<crate::xfslog::How> {
    // autorewritten
    let dev = node(p);
    let Some(logs) = offline else {
        return Some((dev, OWN_XFS_OPTIONS, None));
    };
    let (log, how) = crate::xfslog::ready(sys, &dev, &name(p), tag);
    let mut logs = logs.borrow_mut();
    if let Err(e) = &how {
        logs.refusals.push(format!(
            "Tiny Hat: {}: {}, and no throwaway snapshot to replay it into could be made here \
             ({e}; device-mapper's snapshot target, dmsetup and losetup are needed): it isn't \
             read, as a read without the log would miss its last changes and one with it would \
             write the source disk",
            label_and_node(p),
            crate::xfslog::why_replay(&log)
        ));
    }
    logs.seen.push((dev, log));
    how.ok()
}

/// What the dump warns of when its mount of P at OWN goes wrong; FROM is the
/// device mounted, P's own or its SNAPSHOT's.
fn mount_words(
    p: &Value,
    from: &str,
    snapshot: Option<&crate::xfslog::Snapshot>,
    own: &str,
) -> RoMountWords {
    // autorewritten
    let what = label_and_node(p);
    let through = snapshot
        .map(|x| {
            format!(
                " (through {}, a throwaway snapshot of it where its log is replayed)",
                x.dev
            )
        })
        .unwrap_or_default();
    RoMountWords {
        cant_make: format!("Tiny Hat: can't make {own} to read {what}"),
        mount_failed: format!(
            "Tiny Hat: a read-only mount of {what}{through} at {own} failed, so boot.tinyhat \
             doesn't say what it holds"
        ),
        still_mounted: format!(
            "Tiny Hat: {from} is still mounted read-only at {own}; `umount {own}` when this dump \
             is done"
        ),
    }
}

/// P in a message: "THDATA (/dev/vda3)".
fn label_and_node(p: &Value) -> String {
    let label = s(p, &["content", "label"]).unwrap_or("?");
    format!("{label} ({})", node(p))
}

/// The squashfs superblock of the file at ABS (its first 96 bytes).
fn read_super(sys: &Sys, abs: &str) -> Option<SquashfsSuper> {
    use std::io::Read;
    let mut b = [0u8; 96];
    let mut file = std::fs::File::open(sys.p(abs)).ok()?;
    file.read_exact(&mut b).ok()?;
    parse_squashfs_super(&b)
}

/// The ESP's part of boot.tinyhat, read off the partition P of the disk
/// at `DISK_PATH` (FAT, `crate::fatfs`): its loaders and GRUB's environment.
fn esp_json(sys: &Sys, disk_path: &str, p: &Value) -> (Value, Env) {
    // autorewritten
    let about = Obj::new()
        .set("device", name(p))
        .set("fstype", s(p, &["content", "type"]))
        .set("volume_id", s(p, &["content", "uuid"]))
        .set("label", s(p, &["content", "label"]));
    let unread = |about: Obj| (about.set("read", false).build(), Env::default());

    let start = p.get_u64("start_bytes").unwrap_or(0);
    let Some((src, start)) = sys.open_part(&node(p), disk_path, start) else {
        return unread(about);
    };
    let part = crate::bytes::OffsetSource {
        inner: &src,
        start,
        len: p.get_u64("size_bytes").unwrap_or(0),
    };
    let volume = match crate::fatfs::Volume::open(&part) {
        Ok(v) => v,
        Err(e) => {
            sys.warn(format!(
                "Tiny Hat: the ESP {} can't be read ({e}), so its grubenv isn't in the dump",
                name(p)
            ));
            return unread(about);
        }
    };
    let file = |path: &str| volume.find(path).ok().flatten().filter(|e| !e.dir);
    let grubenv = file(GRUBENV).and_then(|e| volume.read_file(&e, 64 << 10).ok());
    let json = about
        .set("read", true)
        .set("bootx64", file(BOOTX64).is_some())
        .set("bootia32", file(BOOTIA32).is_some())
        .set("grubenv", grubenv.is_some())
        .build();
    (
        json,
        grubenv.as_deref().map(parse_grubenv).unwrap_or_default(),
    )
}

/// The MBR's boot code and the gap after it up to the first partition
/// (GRUB's core.img, which exists as no file), for load to write back:
/// the 440 bytes, and sectors 1 to the last non-zero one, each base64 with
/// its SHA-256.  Bytes 440-511 (the id and the table) are never in it.
/// `EasyOS`'s too (Limine's BIOS stage 1 and 2: `crate::easyos`).  Err: they
/// couldn't be read whole, and why (`boot_areas_error`, which
/// load/bootarea.rs warns of and refuses).
pub(crate) fn boot_areas_of(sys: &Sys, disk: &Value) -> Result<Value, String> {
    // autorewritten
    use crate::bytes::{ByteSource, base64, is_zero, sha256_hex, sub};
    let path = node(disk);
    let src = sys
        .open_dev(&path)
        .ok_or_else(|| format!("{path} couldn't be opened"))?;
    let mbr = src
        .read_exact_at(0, 512)
        .ok_or("the MBR's sector couldn't be read")?;
    let first = parts(disk).filter_map(|p| p.get_u64("start_lba")).min();
    let gap = match first {
        Some(first) if first > 1 => Some(gap_json(&src, first)?),
        _ => None,
    };
    let boot = crate::bootcode::identify(&mbr);
    let code = Some(sub(&mbr, 0, 440)).filter(|c| !is_zero(c));
    Ok(Obj::new()
        .set("disk", name(disk))
        .set("first_partition_lba", first)
        .set("mbr_code_kind", boot.kind)
        .set("grub_core_lba", boot.grub_core_lba)
        .set("mbr_code_sha256", code.map(sha256_hex))
        .set("mbr_code_b64", code.map(base64))
        .set("gap", gap)
        .build())
}

/// The gap of the disk SRC: sector 1 to the last non-zero one before FIRST,
/// the first partition's.
fn gap_json(src: &dyn crate::bytes::ByteSource, first: u64) -> Result<Value, String> {
    // autorewritten
    let image = crate::other::image_b64(&crate::bytes::OffsetSource {
        inner: src,
        start: 512,
        len: (first - 1) * 512,
    })?;
    let bytes = crate::bytes::unbase64(&image).unwrap_or_default();
    // Counted from sector 1, the last one's number is how many there are.
    let sectors = bytes.len() / 512;
    Ok(Obj::new()
        .set("first_sector", 1u64)
        .set("sectors", sectors)
        .set("last_sector", sectors)
        .set("bytes", bytes.len())
        .set("sha256", crate::bytes::sha256_hex(&bytes))
        .set("image_b64", image)
        .build())
}

// ---- what is told of them ------------------------------------------------

/// One of the tree's roots in boot.tinyhat.partitions.
fn part_json(role: &str, disk: &Value, p: &Value, at: &str) -> Value {
    // autorewritten
    let same = |key: &str| p.get(key).cloned();
    Obj::new()
        .set("role", role)
        .set("device", name(p))
        .set("disk", name(disk))
        .set("number", same("number"))
        .set("partuuid", same("uuid"))
        .set("type", same("type"))
        .set("bootable", same("bootable"))
        .set("start_bytes", same("start_bytes"))
        .set("size_bytes", same("size_bytes"))
        .set("fstype", s(p, &["content", "type"]))
        .set("fs_label", s(p, &["content", "label"]))
        .set("fs_uuid", s(p, &["content", "uuid"]))
        .set("at", at)
        .set("mounted_there", mounted_at(p).iter().any(|m| m == at))
        .build()
}

const BOOT_NOTE: &str = "Tiny Hat: TINYHAT (p2: kernel, initramfs, GRUB's configuration, \
    tinyhat/root.sfs), at the initramfs's own mount point, which it detaches; back it up read-only \
    (in a VM it may still be mounted, read-only, behind the squashfs's loop device: mount it ro \
    again here). Its files keep their owner (uid 1014, gid 984), mode and fixed times as they are";
const ESP_NOTE: &str = "Tiny Hat: the ESP (p1: shim, GRUB, tinyhat/grubenv), which the system \
    itself mounts nowhere (its udev rule automounts it read-write at /media/NAME, which is read \
    when there); else back it up read-only here";
const DATA_NOTE: &str = "Tiny Hat: THDATA (p3), where tinyhat-persist.service mounts it: every \
    root-* directory's overlay upper and work, and the state bind-mounted over /home and the rest. \
    The running system's upper is read here, never through /";

/// The source of one root, at AT: read at FROM, where the running system has
/// it mounted, else through the read-only mount, with OPTIONS, that a backup
/// makes for it.
fn source(p: &Value, at: &str, from: Option<String>, options: &str, note: &str) -> BackupSource {
    // autorewritten
    let fstype = s(p, &["content", "type"]).unwrap_or_default();
    let hint = || MountHint {
        device: node(p),
        fstype: fstype.to_string(),
        options: options.to_string(),
        command: None,
    };
    BackupSource {
        path: at.to_string(),
        mount: from.is_none().then(hint),
        from,
        device: Some(name(p)),
        fstype: fstype.to_string(),
        source: node(p),
        subvol: None,
        note: Some(note.to_string()),
    }
}

/// TINYHAT's or THDATA's source.  Only a mount of it at AT is the one read:
/// one elsewhere may be a bind of a directory of it, never the whole.
/// Live, the options are those for an XFS the kernel already has mounted.
/// Offline, they are a clean log's, which never write the source; and, for
/// an XFS whose log wasn't clean as dump read it (LOGS), the hint has the
/// command `bko-holt xfs-mount`, which mounts it from a throwaway snapshot
/// where its log is replayed (`crate::xfslog`).
fn xfs_source(p: &Value, at: &str, live: bool, logs: &Logs, note: &str) -> BackupSource {
    // autorewritten
    let from = mounted_at(p).into_iter().find(|m| m == at);
    if live {
        return source(p, at, from, HINT_XFS_OPTIONS, note);
    }
    let mut source = source(p, at, from, OWN_XFS_OPTIONS, note);
    if let Some(hint) = &mut source.mount {
        if !logs.of(&hint.device).is_some_and(crate::xfslog::Log::plain) {
            let command = ["bko-holt", "xfs-mount", &hint.device, at];
            hint.command = Some(command.map(str::to_string).to_vec());
        }
    }
    source
}

/// The ESP's source.  A mount of it at another place is read there: Tiny
/// Hat's udev rule 90-tinyhat-automount.rules mounts it read-write at
/// /media/NAME, so that a second, read-only mount of it fails.
fn esp_source(p: &Value) -> BackupSource {
    let places = mounted_at(p);
    let here = places.iter().find(|m| *m == ESP_AT);
    let from = here.or(places.first()).cloned();
    source(p, ESP_AT, from, HINT_VFAT_OPTIONS, ESP_NOTE)
}

/// The backup's sources: the three roots, sorted by path.  LOGS: what an
/// offline dump found of each XFS's log.
fn sources_of(f: &Found, live: bool, logs: &Logs) -> Vec<BackupSource> {
    // autorewritten
    let data = f.data.as_ref();
    let mut sources: Vec<BackupSource> = [
        Some(xfs_source(&f.boot, BOOT_AT, live, logs, BOOT_NOTE)),
        f.esp.as_ref().map(esp_source),
        data.map(|p| xfs_source(p, DATA_AT, live, logs, DATA_NOTE)),
    ]
    .into_iter()
    .flatten()
    .collect();
    sources.sort_by(|a, b| a.path.cmp(&b.path));
    sources
}

/// What the dump read off TINYHAT, at BASE.
struct BootRead {
    json: Value,
    arch: Option<String>,
    sfs: Option<SquashfsSuper>,
    os_release: Option<crate::osrel::OsRelease>,
    sfs_path: String,
}

/// TINYHAT read at BASE.  OFFLINE, os-release too, which is the CURRENT
/// root's of the THDATA at DATA first.
fn read_boot(
    sys: &Sys,
    base: &str,
    offline: bool,
    data: Option<&str>,
    current: Option<&str>,
) -> BootRead {
    // autorewritten
    let sfs_path = join(base, ROOT_SFS);
    let size = sys.file_size(&sfs_path);
    let sfs = read_super(sys, &sfs_path);
    let sha256 = size.and_then(|_| crate::bytes::sha256_file(&sys.p(&sfs_path)).ok());
    let arch_cfg = sys.read(&join(base, ARCH_CFG));
    let arch = arch_cfg.as_deref().and_then(parse_arch_cfg);
    let kernel = sys.read_bytes(&join(base, KERNEL));
    let version = kernel.as_deref().and_then(bzimage_version);
    let os_release = offline
        .then(|| offline_os_release(sys, &sfs_path, data.zip(current)))
        .flatten()
        .map(|(source, text)| (source, crate::osrel::parse(&text)));
    let arch_json = Obj::new()
        .set("present", arch_cfg.is_some())
        .set("text", arch_cfg.as_deref().map(str::trim))
        .set("arch", arch.clone());
    let kernel_json = Obj::new()
        .set("path", KERNEL)
        .set("present", sys.is_file(&join(base, KERNEL)))
        .set("version", version);
    let files_json = Obj::new()
        .set("initramfs", sys.is_file(&join(base, INITRAMFS)))
        .set("grub_cfg", sys.is_file(&join(base, GRUB_CFG)));
    let json = Obj::new()
        .set("read", true)
        .set("squashfs", squashfs_json(size, sha256, sfs.as_ref()))
        .set("arch_cfg", arch_json)
        .set("kernel", kernel_json)
        .set("files", files_json)
        .set_some(
            "os_release",
            os_release
                .as_ref()
                .map(|(source, os)| os_release_json(source, os)),
        )
        .build();
    BootRead {
        json,
        arch,
        sfs,
        os_release: os_release.map(|(_, os)| os),
        sfs_path,
    }
}

/// The offline system's os-release, and where it was read: the upper's
/// /etc/os-release (`UPPER_OF`: where THDATA is, and its current root) over
/// the /etc/os-release of the squashfs at SFS, then its usr/lib/os-release.
fn offline_os_release(
    sys: &Sys,
    sfs: &str,
    upper_of: Option<(&str, &str)>,
) -> Option<(String, String)> {
    // autorewritten
    let from_upper = || {
        let (data, root) = upper_of?;
        let text = sys.read(&join(data, &format!("{root}/upper/etc/os-release")))?;
        Some((format!("THDATA {root}/upper"), text))
    };
    let from_sfs = |file: &str| {
        let text = sys.run("unsquashfs", &["-cat", sfs, file])?;
        text.contains("ID=")
            .then(|| (format!("{ROOT_SFS} {file}"), text))
    };
    from_upper()
        .or_else(|| from_sfs("etc/os-release"))
        .or_else(|| from_sfs("usr/lib/os-release"))
}

/// What is told of root.sfs: its SIZE, its SHA256 and its superblock's SB.
fn squashfs_json(size: Option<u64>, sha256: Option<String>, sb: Option<&SquashfsSuper>) -> Obj {
    // autorewritten
    let created = |x: &SquashfsSuper| crate::report::rfc3339(u64::from(x.mkfs_time));
    Obj::new()
        .set("path", ROOT_SFS)
        .set("size_bytes", size)
        .set("sha256", sha256)
        .set("superblock", sb.is_some())
        .set("mkfs_time", sb.map(|x| x.mkfs_time))
        .set("created", sb.map(created))
        .set("inodes", sb.map(|x| x.inodes))
        .set("block_size", sb.map(|x| x.block_size))
        .set("compression", sb.map(|x| compression_name(x.compression)))
        .set("bytes_used", sb.map(|x| x.bytes_used))
        .set("root_dir", sb.map(|x| root_dir_name(x.mkfs_time)))
}

fn os_release_json(source: &str, os: &crate::osrel::OsRelease) -> Obj {
    Obj::new()
        .set("source", source)
        .set("id", os.get("ID"))
        .set("version_id", os.get("VERSION_ID"))
        .set("pretty_name", os.get("PRETTY_NAME"))
}

/// THDATA's `root-*` directories (at DATA), each with whether it has an
/// upper and a work directory and whether it is CURRENT.
fn roots_json(sys: &Sys, data: &str, current: Option<&str>) -> Vec<Value> {
    // autorewritten
    let root_json = |root: String| {
        let has = |dir: &str| sys.is_dir(&join(data, &format!("{root}/{dir}")));
        Obj::new()
            .set("name", root.as_str())
            .set("current", current == Some(root.as_str()))
            .set("upper", has("upper"))
            .set("work", has("work"))
            .build()
    };
    sys.list(data)
        .into_iter()
        .filter(|n| n.starts_with("root-") && sys.is_dir(&join(data, n)))
        .map(root_json)
        .collect()
}

/// Whether ABS is an overlay whiteout (a character device 0:0).
fn whiteout(sys: &Sys, abs: &str) -> bool {
    std::fs::symlink_metadata(sys.p(abs)).is_ok_and(|m| crate::sys::is_whiteout(&m))
}

/// The installed packages offline: the database directories of the squashfs
/// at SFS, with UPPER's over them (a directory added, a whiteout removed).
/// An opaque database directory in the upper isn't told (its
/// `trusted.overlay.opaque` isn't read).
fn offline_packages(sys: &Sys, sfs: &str, upper: Option<&str>) -> Option<Vec<(String, String)>> {
    let listing = sys.run("unsquashfs", &["-l", sfs, PACMAN_LOCAL])?;
    let entries = upper.map(|u| upper_entries(sys, &join(u, PACMAN_LOCAL)));
    let dirs = merge_upper(squashfs_pacman_dirs(&listing), &entries.unwrap_or_default());
    let mut packages: Vec<_> = dirs.iter().filter_map(|d| pacman_dir(d)).collect();
    packages.sort();
    Some(packages)
}

/// The directories and the whiteouts (true) in DIR of an overlay's upper.
fn upper_entries(sys: &Sys, dir: &str) -> Vec<(String, bool)> {
    sys.list(dir)
        .into_iter()
        .filter_map(|entry| {
            let at = join(dir, &entry);
            let gone = whiteout(sys, &at);
            (gone || sys.is_dir(&at)).then_some((entry, gone))
        })
        .collect()
}

/// boot.tinyhat.packages: LIST's names and versions, and the SOURCE they
/// were read from.
fn packages_json(source: &str, list: &[(String, String)]) -> Value {
    let lines: Vec<String> = list.iter().map(|(n, v)| format!("{n} {v}")).collect();
    Obj::new()
        .set("source", source)
        .set("count", list.len())
        .set("list", lines)
        .build()
}

// ---- the dump ------------------------------------------------------------

/// boot.tinyhat and what goes with it in the rest of the dump.
pub struct Dump {
    pub json: Value,
    /// `storage.backup_sources`: the three roots, in place of the mounts'.
    pub sources: Vec<BackupSource>,
    /// The tree's devices (kernel names).
    pub devices: Vec<String>,
    /// For an offline dump: os-release's fields and the architecture.
    pub os: Option<crate::osrel::OsRelease>,
    pub arch: Option<String>,
    pub refusals: Vec<String>,
}

/// What a live dump knows of the running system.
struct Running {
    /// The mode in effect, by the kernel's command line (offline it is
    /// grubenv's `th_mode`).
    mode: String,
    /// /run/tinyhat/persistroot.
    persistroot: Option<String>,
    /// The squashfs's loop device's backing file.
    lower: Option<String>,
}

/// The dump of the Tiny Hat disk FOUND, live when there's a system RUNNING;
/// SAID is what was said so far.
fn build(sys: &Sys, found: Option<&Found>, mut said: Said, running: Option<&Running>) -> Dump {
    // autorewritten
    let Some(f) = found else {
        if said.refusals.is_empty() {
            said.refuse(
                code::NO_THDATA,
                format!(
                    "Tiny Hat: no XFS file system labelled {BOOT_LABEL} was found, \
                     so there is no Tiny Hat disk to back up"
                ),
            );
        }
        return finish(Obj::new(), &said, Vec::new());
    };
    let live = running.is_some();
    // p1: off the partition.
    let (esp, env) = match &f.esp {
        Some(p) => esp_json(sys, &node(&f.disk), p),
        None => (Value::Null, Env::default()),
    };
    let th_mode = env.some("th_mode");
    let mode = match running {
        Some(r) => r.mode.clone(),
        None => th_mode.clone().unwrap_or_else(|| "stick".into()),
    };
    check_mode(sys, f, live, &mode, &mut said);
    let (read, logs) = collect_mounted(sys, f, running, &mut said);
    if live {
        refuse_other_persist(f, &mode, &mut said);
    }
    for why in &logs.refusals {
        said.refuse(code::XFS_LOG, why.as_str());
    }
    let sources = sources_of(f, live, &logs);
    let areas = boot_areas_of(sys, &f.disk);
    let grubenv = Obj::new()
        .set("th_mode", th_mode)
        .set("th_cmdline", env.get("th_cmdline"));
    let json = Obj::new()
        .set("live", live)
        .set("disk", name(&f.disk))
        .set("disk_id", DISK_ID)
        .set("partitions", partitions_json(f))
        .set("mode", mode)
        .set("grubenv", grubenv)
        .set("esp", esp)
        .set("boot", read.boot)
        .set("data", read.data)
        .set("lower", running.and_then(|r| r.lower.clone()))
        .set("packages", read.packages)
        .set("boot_areas", areas.as_ref().ok().cloned())
        .set_some("boot_areas_error", areas.err());
    Dump {
        devices: sources.iter().filter_map(|x| x.device.clone()).collect(),
        os: read.os,
        arch: read.arch,
        ..finish(json, &said, sources)
    }
}

/// JSON with what was SAID, and SOURCES; no devices, os-release or
/// architecture.
fn finish(json: Obj, said: &Said, sources: Vec<BackupSource>) -> Dump {
    // autorewritten
    let codes = |list: &[(&'static str, String)]| list.iter().map(|(c, _)| *c).collect::<Vec<_>>();
    let refusals: Vec<String> = said.refusals.iter().map(|(_, m)| m.clone()).collect();
    Dump {
        json: json
            .set("refusals", refusals.clone())
            .set("refusal_codes", codes(&said.refusals))
            .set("warning_codes", codes(&said.warnings))
            .build(),
        sources,
        devices: Vec::new(),
        os: None,
        arch: None,
        refusals,
    }
}

/// The tree's roots in the disk's order.
fn partitions_json(f: &Found) -> Vec<Value> {
    [
        ("esp", f.esp.as_ref(), ESP_AT),
        ("boot", Some(&f.boot), BOOT_AT),
        ("data", f.data.as_ref(), DATA_AT),
    ]
    .into_iter()
    .filter_map(|(role, p, at)| Some(part_json(role, &f.disk, p?, at)))
    .collect()
}

/// What MODE and the disk's THDATA, or its lack, mean for the backup.
fn check_mode(sys: &Sys, f: &Found, live: bool, mode: &str, said: &mut Said) {
    // autorewritten
    let disk = name(&f.disk);
    match (&f.data, mode) {
        (None, "machine") => said.refuse(
            code::MACHINE_SAVE_FILE,
            format!(
                "Tiny Hat: mode machine and no {DATA_LABEL} on {disk}: its files are in a save \
                 file (tinyhat/config.img, XFS {SAVE_FILE_LABEL}) on another system's partition, \
                 which that system's backup has; back up from a Tiny Hat disk in mode stick \
                 (with {DATA_LABEL})"
            ),
        ),
        (None, mode) => said.refuse(
            code::NO_THDATA,
            format!(
                "Tiny Hat: {disk} has no {DATA_LABEL} partition (mode {mode}, or never booted): \
                 nothing of this system is kept on the disk, so there is nothing a restore would \
                 bring back that a fresh image doesn't"
            ),
        ),
        (Some(_), "none") if live => said.refuse(
            code::NO_THDATA,
            format!(
                "Tiny Hat: running in mode none (tinyhat.persist=none or tinyhat.nopersist): \
                 {DATA_LABEL} isn't in use and the running system is in RAM; boot in mode stick \
                 to dump it, or dump it offline from the rescue system"
            ),
        ),
        (Some(_), "machine") if !live => said.warn(
            sys,
            code::MACHINE_MODE,
            format!(
                "Tiny Hat: GRUB's th_mode is machine: on a removable drive that mode keeps the \
                 files in a save file on another system's partition, not in {DATA_LABEL}, \
                 and that file isn't in this backup"
            ),
        ),
        _ => {}
    }
}

/// Whether P, THDATA, is mounted where tinyhat-persist.service has it.
fn is_at_persist(p: &Value) -> bool {
    mounted_at(p).iter().any(|m| m == DATA_AT)
}

/// The live /persist must be THDATA's own mount (machine mode's save file is
/// a loop device; nothing else is ours to back up).  Without THDATA, or in
/// mode none, `check_mode` has refused.
fn refuse_other_persist(f: &Found, mode: &str, said: &mut Said) {
    // autorewritten
    let Some(p) = f.data.as_ref().filter(|p| !is_at_persist(p)) else {
        return;
    };
    match mode {
        "none" => {}
        "machine" => said.refuse(
            code::MACHINE_SAVE_FILE,
            format!(
                "Tiny Hat: mode machine, and /persist isn't {DATA_LABEL}: its files are in a save \
                 file (tinyhat/config.img, XFS {SAVE_FILE_LABEL}) on another system's partition, \
                 which that system's backup has"
            ),
        ),
        _ => said.refuse(
            code::PERSIST_NOT_THDATA,
            format!(
                "Tiny Hat: {DATA_LABEL} ({}) isn't mounted at {DATA_AT} (tinyhat-persist.service \
                 didn't run, or failed): dump once it has, or offline from the rescue system",
                name(p)
            ),
        ),
    }
}

/// What `collect` read off TINYHAT and THDATA.
#[derive(Default)]
struct Collected {
    boot: Option<Value>,
    data: Option<Value>,
    packages: Option<Value>,
    os: Option<crate::osrel::OsRelease>,
    arch: Option<String>,
}

/// `collect` with TINYHAT and THDATA readable, where they can be; and,
/// offline, what each XFS's log needed as dump read it.
fn collect_mounted(
    sys: &Sys,
    f: &Found,
    running: Option<&Running>,
    said: &mut Said,
) -> (Collected, Logs) {
    // autorewritten
    let logs = std::cell::RefCell::new(Logs::default());
    let offline = running.is_none().then_some(&logs);
    let read = with_read(sys, &f.boot, BOOT_AT, "boot", offline, |boot| {
        let mut both = |data: Option<&str>| collect(sys, f, running, boot, data, said);
        match &f.data {
            Some(p) if offline.is_some() => with_read(sys, p, DATA_AT, "data", offline, both),
            // Live, THDATA is read where tinyhat-persist.service has it.
            Some(p) if is_at_persist(p) => both(Some(DATA_AT)),
            _ => both(None),
        }
    });
    (read, logs.into_inner())
}

/// What the dump tells of TINYHAT, readable at BOOT, and THDATA, at DATA.
fn collect(
    sys: &Sys,
    f: &Found,
    running: Option<&Running>,
    boot: Option<&str>,
    data: Option<&str>,
    said: &mut Said,
) -> Collected {
    // autorewritten
    // The squashfs's superblock names its root on THDATA: read before the
    // rest, as offline the current root's upper has os-release.
    let sb = boot.and_then(|b| read_super(sys, &join(b, ROOT_SFS)));
    let expected = sb.map(|x| root_dir_name(x.mkfs_time));
    let current = match running {
        Some(r) => r.persistroot.clone(),
        None => expected.clone(),
    };
    let current = current.filter(|c| data.is_some_and(|d| sys.is_dir(&join(d, c))));
    let Some(base) = boot else {
        said.refuse(
            code::BOOT_UNREAD,
            format!(
                "Tiny Hat: {BOOT_LABEL} ({}) couldn't be read (not mounted at {BOOT_AT}, and a \
                 read-only mount failed or dump isn't root): the squashfs, arch.cfg and kernel \
                 can't be recorded",
                name(&f.boot)
            ),
        );
        return Collected {
            boot: Some(Obj::new().set("read", false).build()),
            ..Collected::default()
        };
    };
    let live = running.is_some();
    let read = read_boot(sys, base, !live, data, current.as_deref());
    check_squashfs(sys, &f.boot, &read, said);
    check_arch(sys, read.arch.as_deref(), live, said);
    if !live {
        check_os_release(read.os_release.as_ref(), said);
    }
    let data_json = match (data, &f.data) {
        (Some(d), _) => Some(data_json(
            sys,
            d,
            running,
            current.as_deref(),
            expected,
            said,
        )),
        (None, Some(p)) if !live => {
            said.refuse(
                code::DATA_UNREAD,
                format!(
                    "Tiny Hat: {DATA_LABEL} ({}) couldn't be mounted read-only to read it",
                    name(p)
                ),
            );
            None
        }
        _ => None,
    };
    let packages = if live {
        Some(live_packages(sys))
    } else {
        let upper = data
            .zip(current)
            .map(|(d, c)| join(d, &format!("{c}/upper")));
        offline_packages(sys, &read.sfs_path, upper.as_deref())
            .map(|list| packages_json("squashfs and upper", &list))
    };
    Collected {
        boot: Some(read.json),
        data: data_json,
        packages,
        os: read.os_release,
        arch: read.arch,
    }
}

/// Refuses P, TINYHAT, without a squashfs of the root.
fn check_squashfs(sys: &Sys, p: &Value, read: &BootRead, said: &mut Said) {
    // autorewritten
    if !sys.is_file(&read.sfs_path) {
        said.refuse(
            code::LAYOUT,
            format!(
                "Tiny Hat: {BOOT_LABEL} ({}) has no {ROOT_SFS}: not a Tiny Hat boot partition",
                name(p)
            ),
        );
    } else if read.sfs.is_none() {
        said.refuse(
            code::LAYOUT,
            format!("Tiny Hat: {ROOT_SFS} on {BOOT_LABEL} isn't a squashfs 4.0"),
        );
    }
}

/// Refuses every architecture but `x86_64` and, offline, i686 (`ARCHES`).
fn check_arch(sys: &Sys, arch: Option<&str>, live: bool, said: &mut Said) {
    // autorewritten
    match arch {
        Some("x86_64") => {}
        Some("i686") if live => said.refuse(code::ARCH, I686_LIVE),
        Some("i686") => said.warn(
            sys,
            code::I686_OFFLINE,
            "Tiny Hat: the 32-bit (i686) image, read offline: bko-holt load restores it from \
             BackOtter's 64-bit (x86_64) rescue image; it boots by BIOS only (its kernel has no \
             EFI), from the MBR's boot code and GRUB's core.img in the gap",
        ),
        Some(other) => said.refuse(
            code::ARCH,
            format!(
                "Tiny Hat: arch.cfg says tinyhat_arch={other}: only x86_64 is supported \
                 (and i686 offline); not aarch64 or rpi4"
            ),
        ),
        None => said.refuse(
            code::ARCH,
            format!(
                "Tiny Hat: {BOOT_LABEL} has no {ARCH_CFG} naming tinyhat_arch \
                 (aarch64 and rpi4 images aren't supported)"
            ),
        ),
    }
}

/// Refuses an offline system whose os-release isn't a supported Tiny Hat's.
fn check_os_release(os: Option<&crate::osrel::OsRelease>, said: &mut Said) {
    // autorewritten
    let field = |key: &str| os.and_then(|o| o.get(key));
    let why = match field("ID") {
        Some(OS_ID) => {
            let version = field("VERSION_ID").unwrap_or_default();
            if crate::osrel::supported(OS_ID, version) {
                return;
            }
            format!("Tiny Hat: VERSION_ID={version} isn't one bko-holt supports (Tiny Hat 1)")
        }
        Some(id) => format!(
            "Tiny Hat: the squashfs's os-release says ID={id}, not {OS_ID}: Tiny Hat 1.0.6 and \
             older have no os-release of their own, and are refused \
             (docs/design/tinyhat.md, decision 4)"
        ),
        None => format!(
            "Tiny Hat: the squashfs's os-release couldn't be read (`unsquashfs -cat {ROOT_SFS} \
             etc/os-release`: is squashfs-tools installed?), so which release this is isn't known"
        ),
    };
    said.refuse(code::OS_RELEASE, why);
}

/// boot.tinyhat.data, of the THDATA at D: its CURRENT root, the one EXPECTED
/// by the squashfs's name for it, and what may be wrong with it.
fn data_json(
    sys: &Sys,
    d: &str,
    running: Option<&Running>,
    current: Option<&str>,
    expected: Option<String>,
    said: &mut Said,
) -> Value {
    // autorewritten
    let roots = roots_json(sys, d, current);
    if current.is_none() && !roots.is_empty() {
        said.warn(
            sys,
            code::NO_CURRENT_ROOT,
            format!(
                "Tiny Hat: no {DATA_LABEL} root-* directory is this squashfs's ({}): the next boot \
                 makes it and pacman-restore then reinstalls the old upper's packages and \
                 deletes it",
                expected.as_deref().unwrap_or("?")
            ),
        );
    }
    let persistroot = running.and_then(|r| r.persistroot.as_deref());
    if running.is_some() && persistroot.is_none() {
        said.warn(
            sys,
            code::UPPER_IN_RAM,
            format!(
                "Tiny Hat: /run/tinyhat/persistroot is missing: this boot's overlay upper is in \
                 RAM ({DATA_LABEL} was made during this boot, or wasn't found by the initramfs), \
                 so what changed under / since boot isn't in {DATA_LABEL} and isn't backed up"
            ),
        );
    }
    let locked = if running.is_some() {
        sys.exists(&format!("/{PACMAN_LOCK}"))
    } else {
        current.is_some_and(|c| sys.exists(&join(d, &format!("{c}/upper/{PACMAN_LOCK}"))))
    };
    if locked {
        said.warn(
            sys,
            code::PACMAN_LOCKED,
            format!(
                "Tiny Hat: pacman's lock (/{PACMAN_LOCK}) is there: pacman is running (or was \
                 killed), so the package database in the upper may be half-written; \
                 let it finish, then dump again"
            ),
        );
    }
    let usage = sys.statvfs(d);
    if let Some((size, _, avail)) = usage.filter(|&(size, _, avail)| low_free(size, avail)) {
        said.warn(
            sys,
            code::PERSIST_LOW_FREE,
            format!(
                "Tiny Hat: {DATA_LABEL} has under {LOW_FREE_PERCENT} % free ({avail} of {size} \
                 bytes): a restore onto a smaller p3 may not fit, and Tiny Hat itself may fail \
                 to write its state"
            ),
        );
    }
    Obj::new()
        .set("read", true)
        .set("current_root", current)
        .set("expected_root", expected)
        .set("persistroot", persistroot)
        .set("roots", roots)
        .set("pacman_locked", locked)
        .set("size_bytes", usage.map(|(size, _, _)| size))
        .set("available_bytes", usage.map(|(_, _, avail)| avail))
        .build()
}

/// The running system's packages.
fn live_packages(sys: &Sys) -> Value {
    let list: Vec<(String, String)> =
        crate::boot::pacman_packages_in(sys, &format!("/{PACMAN_LOCAL}"))
            .into_iter()
            .map(|p| (p.name, p.version))
            .collect();
    packages_json("pacman database", &list)
}

/// The live input from the report.
pub struct LiveInput<'a> {
    pub os_id: Option<&'a str>,
    pub disks: &'a [Value],
    pub loops: &'a [Value],
    pub mounts: &'a [Mount],
    /// The generic `backup_sources`, for the warning about what isn't in the tree.
    pub sources: &'a [BackupSource],
    pub own: &'a crate::covered::OwnPlaces<'a>,
}

/// boot.tinyhat of a running Tiny Hat (os-release's ID=tinyhat), None
/// for any other system.
pub fn live(sys: &Sys, i: &LiveInput<'_>) -> Option<Dump> {
    // autorewritten
    if i.os_id != Some(OS_ID) {
        return None;
    }
    let mut said = Said::default();
    let refused = Obj::new().set("live", true);
    if booted_from_iso(sys, i) {
        said.refuse(
            code::ISO,
            "Tiny Hat: booted from the .iso (its TINYHAT is iso9660): nothing is kept and there \
             is no disk to restore; write the .img to a disk to have one",
        );
        return Some(finish(refused, &said, Vec::new()));
    }
    let found = find(i.disks, &mut said);
    // Another disk over one of the three: refused before it is read there.
    if let Some(f) = &found {
        let sources = sources_of(f, true, &Logs::default());
        let hidden = i.own.refusals("Tiny Hat", &sources);
        if !hidden.is_empty() {
            for why in hidden {
                said.refuse(code::COVERED, why);
            }
            return Some(finish(refused, &said, sources));
        }
    }
    let running = Running {
        mode: cmdline_mode(&sys.read("/proc/cmdline").unwrap_or_default()),
        persistroot: sys.read_trim(PERSISTROOT),
        lower: squashfs_file(i.loops),
    };
    let mut dump = build(sys, found.as_ref(), said, Some(&running));
    warn_of_others(sys, i, &mut dump);
    Some(dump)
}

/// Whether TINYHAT is the .iso's, an iso9660, by its mount or by the
/// initramfs's note of the boot partition.
fn booted_from_iso(sys: &Sys, i: &LiveInput<'_>) -> bool {
    // autorewritten
    let bootdev = sys.read_trim(BOOTDEV);
    let is_iso_device = |dev: &str| {
        let dev = dev.trim_start_matches("/dev/");
        i.disks
            .iter()
            .flat_map(|d| std::iter::once(d).chain(parts(d)))
            .any(|p| name(p) == dev && s(p, &["content", "type"]) == Some("iso9660"))
    };
    let mount = i.mounts.iter().find(|m| m.target == BOOT_AT);
    mount.is_some_and(|m| m.fstype == "iso9660") || bootdev.as_deref().is_some_and(is_iso_device)
}

/// The backing file, root.sfs, of the squashfs's loop device among LOOPS.
fn squashfs_file(loops: &[Value]) -> Option<String> {
    loops
        .iter()
        .filter_map(|l| s(l, &["backing_file"]))
        .find(|file| file.trim_end_matches(" (deleted)").ends_with("root.sfs"))
        .map(str::to_string)
}

/// Every other file system mounted is not in the tree: warned of now, with
/// one code in DUMP for all.
fn warn_of_others(sys: &Sys, i: &LiveInput<'_>, dump: &mut Dump) {
    // autorewritten
    let in_tree = |x: &BackupSource| x.device.as_ref().is_some_and(|d| dump.devices.contains(d));
    let others: Vec<&BackupSource> = i
        .sources
        .iter()
        .filter(|x| !in_tree(x) && !i.own.hides(&x.path))
        .collect();
    if others.is_empty() {
        return;
    }
    for x in others {
        sys.warn(format!(
            "Tiny Hat: {} ({}) is not in the backup tree, which is the three Tiny Hat partitions \
             only (TINYHAT, the ESP, THDATA; docs/design/tinyhat.md); its files are not backed up",
            x.path,
            x.device.as_deref().unwrap_or(&x.source)
        ));
    }
    let codes = dump.json.get_mut("warning_codes");
    if let Some(codes) = codes.and_then(Value::as_array_mut) {
        codes.push(code::OTHER_MOUNT.into());
    }
}

/// boot.tinyhat of the disks DISKS read offline (`dump --disk`), None when
/// none is a Tiny Hat disk (the id and a TINYHAT at p2).
pub fn offline(sys: &Sys, disks: &[Value]) -> Option<Dump> {
    if !disks.iter().any(is_tinyhat_disk) {
        return None;
    }
    let mut said = Said::default();
    let found = find(disks, &mut said);
    Some(build(sys, found.as_ref(), said, None))
}

/// BOOT (the dump's boot section) with boot.tinyhat in it.
pub fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("tinyhat", d.json.clone());
    }
    boot
}

/// Why a dump can't be used, when it's Tiny Hat's and refused.
pub fn refusal(v: &Value) -> Option<String> {
    let refusals: Vec<&str> = v
        .arr_at(&["boot", "tinyhat", "refusals"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!refusals.is_empty()).then(|| refusals.join("; "))
}

/// Whether the running system looks like Tiny Hat whatever its os-release
/// says (its persist script, or the initramfs's note of the boot
/// partition): 1.0.6 and older have no os-release of their own, and the
/// 64-bit squashfs's usr/lib/os-release is archlinux32's.
pub fn looks_like_tinyhat(sys: &Sys) -> bool {
    sys.exists("/usr/lib/tinyhat/persist") || sys.exists(BOOTDEV)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The mkfs time of 1.0.8's root.sfs (2026-11-25 21:58:18 UTC, 22:58:18
    /// CET as unsquashfs -s printed it on Chopin;
    /// docs/design/tinyhat.md, "What TH1 found").
    pub(crate) const MKFS_TIME: u32 = 0x6b07_59fa;

    /// A squashfs 4.0 superblock as 1.0.8's root.sfs starts (xz, 65 346
    /// inodes, 128 KiB blocks), padded to LEN bytes.
    pub(crate) fn squashfs(len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len.max(96)];
        b[..4].copy_from_slice(b"hsqs");
        b[4..8].copy_from_slice(&65_346u32.to_le_bytes());
        b[8..12].copy_from_slice(&MKFS_TIME.to_le_bytes());
        b[12..16].copy_from_slice(&131_072u32.to_le_bytes());
        b[20..22].copy_from_slice(&4u16.to_le_bytes());
        b[28..30].copy_from_slice(&4u16.to_le_bytes());
        b[40..48].copy_from_slice(&682_455_147u64.to_le_bytes());
        b
    }

    /// A bzImage's setup header naming VERSION.
    pub(crate) fn bzimage(version: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x600];
        b[0x202..0x206].copy_from_slice(b"HdrS");
        b[0x20e..0x210].copy_from_slice(&0x200u16.to_le_bytes());
        b[0x400..0x400 + version.len()].copy_from_slice(version.as_bytes());
        b
    }

    #[test]
    fn arch_cfg() {
        assert_eq!(
            parse_arch_cfg("set tinyhat_arch=x86_64\n").as_deref(),
            Some("x86_64")
        );
        assert_eq!(
            parse_arch_cfg("# x\nset tinyhat_arch=\"i686\"\n").as_deref(),
            Some("i686")
        );
        assert_eq!(
            parse_arch_cfg("tinyhat_arch=aarch64").as_deref(),
            Some("aarch64")
        );
        assert_eq!(parse_arch_cfg("set tinyhat_arch=\n"), None);
        assert_eq!(parse_arch_cfg("set other=1\n"), None);
    }

    #[test]
    fn squashfs_superblock() {
        let sb = parse_squashfs_super(&squashfs(96)).unwrap();
        assert_eq!(sb.mkfs_time, MKFS_TIME);
        assert_eq!(sb.inodes, 65_346);
        assert_eq!(sb.version, (4, 0));
        assert_eq!(compression_name(sb.compression), "xz");
        assert_eq!(sb.bytes_used, 682_455_147);
        assert_eq!(root_dir_name(sb.mkfs_time), "root-1795643898");
        assert_eq!(
            crate::report::rfc3339(u64::from(sb.mkfs_time)),
            "2026-11-25T21:58:18Z"
        );
        assert_eq!(parse_squashfs_super(&[0u8; 96]), None);
        assert_eq!(parse_squashfs_super(b"hsqs"), None);
    }

    #[test]
    fn kernel_version() {
        assert_eq!(
            bzimage_version(&bzimage(
                "7.3.5-tinyhat64 (tinyhat@tinyhat) #1 SMP PREEMPT @1795256159\0"
            ))
            .as_deref(),
            Some("7.3.5-tinyhat64")
        );
        assert_eq!(bzimage_version(&[0u8; 0x600]), None);
        // An offset past the end, a header cut short.
        let mut b = bzimage("x");
        b[0x20e..0x210].copy_from_slice(&0xfff0u16.to_le_bytes());
        assert_eq!(bzimage_version(&b), None);
        assert_eq!(bzimage_version(&b[..0x208]), None);
    }

    #[test]
    fn modes() {
        assert_eq!(cmdline_mode("quiet tinyhat.label=TINYHAT"), "stick");
        assert_eq!(
            cmdline_mode("tinyhat.label=TINYHAT tinyhat.persist=machine quiet"),
            "machine"
        );
        assert_eq!(cmdline_mode("tinyhat.persist= x"), "stick");
        assert_eq!(
            cmdline_mode("tinyhat.persist=stick tinyhat.nopersist"),
            "none"
        );
        // The last word wins, as persist's loop has it.
        assert_eq!(
            cmdline_mode("tinyhat.nopersist tinyhat.persist=stick"),
            "stick"
        );
    }

    #[test]
    fn pacman_names() {
        assert_eq!(
            pacman_dir("7zip-26.04-2"),
            Some(("7zip".into(), "26.04-2".into()))
        );
        assert_eq!(
            pacman_dir("lib32-glibc-2.42+r3-1"),
            Some(("lib32-glibc".into(), "2.42+r3-1".into()))
        );
        assert_eq!(
            pacman_dir("python-1:3.14.1-1"),
            Some(("python".into(), "1:3.14.1-1".into()))
        );
        assert_eq!(pacman_dir("nodash"), None);
        assert_eq!(pacman_dir("-1-2"), None);
        let listing = "squashfs-root\nsquashfs-root/var\nsquashfs-root/var/lib/pacman/local\nsquashfs-root/var/lib/pacman/local/7zip-26.04-2\nsquashfs-root/var/lib/pacman/local/7zip-26.04-2/desc\nsquashfs-root/var/lib/pacman/local/7zip-26.04-2/files\nsquashfs-root/var/lib/pacman/local/ALPM_DB_VERSION\nsquashfs-root/var/lib/pacman/local/zstd-1.5.7-5/desc\n";
        let dirs = squashfs_pacman_dirs(listing);
        assert_eq!(dirs, ["7zip-26.04-2", "ALPM_DB_VERSION", "zstd-1.5.7-5"]);
        // The upper: an update's new directory and its old one's whiteout.
        let merged = merge_upper(
            dirs,
            &[
                ("zstd-1.5.7-5".into(), true),
                ("zstd-1.5.8-1".into(), false),
                ("htop-3.4.1-1".into(), false),
                ("7zip-26.04-2".into(), false),
            ],
        );
        assert_eq!(
            merged,
            [
                "7zip-26.04-2",
                "ALPM_DB_VERSION",
                "htop-3.4.1-1",
                "zstd-1.5.8-1"
            ]
        );
        let pk: Vec<_> = merged.iter().filter_map(|d| pacman_dir(d)).collect();
        assert_eq!(pk.len(), 3, "{pk:?}");
    }

    #[test]
    fn persist_free_space() {
        assert!(low_free(1000, 49));
        assert!(!low_free(1000, 50));
        assert!(!low_free(0, 0));
        assert!(!low_free(u64::MAX, u64::MAX));
    }

    #[test]
    fn refusal_reads_the_section() {
        let v = crate::json::parse(
            r#"{"boot": {"tinyhat": {"refusals": ["a", "b"], "refusal_codes": ["iso", "arch"]}}}"#,
        )
        .unwrap();
        assert_eq!(refusal(&v).as_deref(), Some("a; b"));
        let none = crate::json::parse(r#"{"boot": {"tinyhat": {"refusals": []}}}"#).unwrap();
        assert_eq!(refusal(&none), None);
        assert_eq!(refusal(&crate::json::parse("{}").unwrap()), None);
    }
}
