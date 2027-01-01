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
    use crate::fatfs::testimg::{Node, dir, fat16, file};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use crate::xfslog::Log;
    use std::cell::RefCell;

    /// The mkfs time of 1.0.8's root.sfs (2026-11-25 21:58:18 UTC, 22:58:18
    /// CET as unsquashfs -s printed it on Chopin;
    /// docs/design/tinyhat.md, "What TH1 found").
    pub(crate) const MKFS_TIME: u32 = 0x6b07_59fa;

    /// A squashfs 4.0 superblock as 1.0.8's root.sfs starts (xz, 65 346
    /// inodes, 128 KiB blocks), padded to LEN bytes.
    pub(crate) fn squashfs(len: usize) -> Vec<u8> {
        // autoreviewed: original kept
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

    // ---- the system the tests look at ----

    /// The root on THDATA that `squashfs`'s time names.
    const ROOT: &str = "root-1795643898";
    /// Where dump mounts TINYHAT and THDATA itself.
    const OWN_BOOT: &str = "/run/bko-holt/tinyhat-boot";
    const OWN_DATA: &str = "/run/bko-holt/tinyhat-data";
    const CLEAN: &str = "log tail: 26 head: 26 state: <CLEAN>\n";
    const DIRTY: &str = "log tail: 26 head: 58 state: <DIRTY>\n";

    /// JSON, written with ' for ".
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    /// V with X at PATH ("partitions/1/type").
    fn with(mut v: Value, path: &str, x: impl Into<Value>) -> Value {
        let mut keys: Vec<&str> = path.split('/').collect();
        let last = keys.pop().unwrap();
        v.at_mut(&keys).unwrap().put(last, x);
        v
    }

    /// What V has at each of PATHS, `-` for nothing.
    fn at(v: &Value, paths: &str) -> String {
        let one = |path: &str| {
            let keys: Vec<&str> = path.split('/').collect();
            v.at(&keys).map_or("-".into(), Value::compact)
        };
        paths.split(' ').map(one).collect::<Vec<_>>().join(" ")
    }

    /// The disk NAME as a Tiny Hat image makes it, nothing of it mounted.
    fn disk(name: &str) -> Value {
        // autorewritten
        let text = r"{'name': 'DISK',
            'partition_table': {'type': 'dos', 'disk_signature': '7417a700'},
            'partitions': [
              {'name': 'DISK1', 'number': 1, 'uuid': '7417a700-01', 'type': '0xef',
               'bootable': false, 'start_lba': 2048, 'start_bytes': 1048576, 'size_bytes': 10240000,
               'content': {'type': 'vfat', 'uuid': '1234-ABCD', 'label': 'HATESP'}},
              {'name': 'DISK2', 'number': 2, 'uuid': '7417a700-02', 'type': '0x83',
               'bootable': true, 'start_lba': 34816, 'start_bytes': 17825792, 'size_bytes': 131072,
               'content': {'type': 'xfs', 'uuid': 'B00T', 'label': 'TINYHAT'}},
              {'name': 'DISK3', 'number': 3, 'type': '0x83', 'start_lba': 35072,
               'content': {'type': 'xfs', 'uuid': 'DA7A', 'label': 'THDATA'}}]}";
        json(&text.replace("DISK", name))
    }

    /// DISK's partition N, from 1.
    fn part(disk: &Value, n: usize) -> &Value {
        &disk.get_arr("partitions").unwrap()[n - 1]
    }

    /// DISK with its partition N mounted at PLACES.
    fn mounted(disk: Value, n: usize, places: &[&str]) -> Value {
        let path = format!("partitions/{}/mounted_at", n - 1);
        with(disk, &path, places.to_vec())
    }

    /// DISK without its partition N.
    fn without(mut disk: Value, n: usize) -> Value {
        let parts = disk.get_mut("partitions").unwrap().as_array_mut().unwrap();
        parts.remove(n - 1);
        disk
    }

    fn esp_image(nodes: &[Node]) -> Vec<u8> {
        fat16(20_000, 0x1234_abcd, "HATESP", nodes)
    }

    fn loader(name: &str) -> Node {
        dir("EFI", vec![dir("BOOT", vec![file(name, "x")])])
    }

    fn grubenv(text: impl AsRef<[u8]>) -> Node {
        dir("tinyhat", vec![file("grubenv", text)])
    }

    /// The first sectors of a disk: boot code (not GRUB's), an id and a table
    /// that no dump keeps, and GAP from sector 1.
    fn disk_start(gap: &[u8]) -> Vec<u8> {
        let mut b = vec![0x11u8; 512];
        b[440..].fill(0x77);
        b.extend(gap);
        b.resize(2048 * 512, 0);
        b
    }

    /// TINYHAT's files at BASE.
    fn boot_files(t: &Tree, base: &str) {
        t.file(&join(base, ROOT_SFS), squashfs(200))
            .file(&join(base, ARCH_CFG), "set tinyhat_arch=x86_64\n")
            .file(&join(base, KERNEL), bzimage("7.3.5-tinyhat64 #1"))
            .file(&join(base, INITRAMFS), "i")
            .file(&join(base, GRUB_CFG), "g");
    }

    /// A machine with Tiny Hat's disk vda, whose TINYHAT is at BOOT and whose
    /// THDATA is at DATA.
    fn machine(boot: &str, data: &str) -> Tree {
        // autorewritten
        let t = Tree::new("tinyhat");
        let env = "th_mode=stick\nth_cmdline=quiet a=b\n";
        let esp = esp_image(&[loader("BOOTX64.EFI"), grubenv(env)]);
        t.file("/dev/vda", disk_start(&[0x22; 700]))
            .file("/dev/vda1", esp)
            .dir(&format!("{data}/{ROOT}/upper"))
            .dir(&format!("{data}/{ROOT}/work"));
        boot_files(&t, boot);
        t
    }

    fn own_mount(dev: &str, at: &str) -> String {
        format!("mount -t xfs -o ro,norecovery,nouuid,nodev,nosuid,noexec /dev/{dev} {at}")
    }

    /// Answers for dump's own mounts of vda2 and vda3, both logs clean, and
    /// for unsquashfs.
    fn answers() -> FakeRunner {
        // autorewritten
        let mut r = FakeRunner::default();
        for (dev, at) in [("vda2", OWN_BOOT), ("vda3", OWN_DATA)] {
            r = r
                .with(&format!("xfs_logprint -t /dev/{dev}"), CLEAN)
                .with(&own_mount(dev, at), "")
                .with(&format!("umount {at}"), "");
        }
        let bash = "squashfs-root/var/lib/pacman/local/bash-5.3-1/desc\n";
        for base in [BOOT_AT, OWN_BOOT] {
            let sfs = format!("{base}/tinyhat/root.sfs");
            let os = crate::osrel::tests::TINYHAT;
            r = r
                .with(&format!("unsquashfs -cat {sfs} etc/os-release"), os)
                .with(&format!("unsquashfs -l {sfs} var/lib/pacman/local"), bash);
        }
        r
    }

    /// The name of the snapshot dump makes of vda3.
    fn snapshot() -> String {
        format!("bko-holt-{}-tinyhat-data", std::process::id())
    }

    fn replay_mount() -> String {
        let x = snapshot();
        format!("mount -t xfs -o ro,nouuid,nodev,nosuid,noexec /dev/mapper/{x} {OWN_DATA}")
    }

    /// `answers` with vda3's log dirty, and all that a snapshot of it takes.
    fn dirty_answers() -> FakeRunner {
        // autorewritten
        let x = snapshot();
        let create = format!("dmsetup create {x} --table 0 16 snapshot /dev/vda3 /dev/loop7 N 8");
        let losetup = format!("losetup --find --show /run/bko-holt/{x}.cow");
        answers()
            .with("xfs_logprint -t /dev/vda3", DIRTY)
            .with("blockdev --getsz /dev/vda3", "16\n")
            .with(&losetup, "/dev/loop7\n")
            .with(&create, "")
            .with("losetup -d /dev/loop7", "")
            .with(&replay_mount(), "")
            .with(&format!("dmsetup remove --deferred {x}"), "")
    }

    /// T with R's commands, as root.
    fn system(t: &Tree, r: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(r), true)
    }

    fn quiet(t: &Tree) -> Sys {
        system(t, FakeRunner::default())
    }

    // ---- constants and parsers ----

    /// What load reads of the image's layout, and the code no test here can
    /// have a dump say (it takes a file system nearly full).
    #[test]
    fn constants_and_low_free() {
        assert_eq!(P1_START, 2048);
        assert_eq!(ARCHES, ["x86_64", "i686"]);
        assert_eq!(code::PERSIST_LOW_FREE, "persist_low_free");
        // Under 5 %.
        assert!(low_free(10_000, 499) && low_free(1, 0) && low_free(u64::MAX, 0));
        assert!(!low_free(10_000, 500) && !low_free(0, 0) && !low_free(u64::MAX, u64::MAX));
    }

    #[test]
    fn arch_cfg() {
        // autorewritten
        for (text, want) in [
            ("set tinyhat_arch=x86_64\n", Some("x86_64")),
            ("# x\nset tinyhat_arch=\"i686\"\n", Some("i686")),
            ("tinyhat_arch=aarch64", Some("aarch64")),
            ("  set   tinyhat_arch= 'rpi4' \r\n", Some("rpi4")),
            // The first that names one.
            ("tinyhat_arch=''\ntinyhat_arch=a\ntinyhat_arch=b", Some("a")),
            ("set tinyhat_arch=\n", None),
            ("set other=1\n", None),
            ("setx tinyhat_arch=a\n", None),
            ("set xtinyhat_arch=a\n", None),
            ("", None),
        ] {
            assert_eq!(parse_arch_cfg(text).as_deref(), want, "{text:?}");
        }
    }

    #[test]
    fn squashfs_superblock() {
        // autorewritten
        let mut b = squashfs(96);
        b[30] = 1;
        let x = parse_squashfs_super(&b).unwrap();
        assert_eq!((x.inodes, x.block_size), (65_346, 131_072));
        assert_eq!((x.compression, x.version), (4, (4, 1)));
        assert_eq!((x.mkfs_time, x.bytes_used), (MKFS_TIME, 682_455_147));
        assert_eq!(root_dir_name(MKFS_TIME), ROOT);
        // Cut short, and not a squashfs ("sqsh": a big-endian one).
        assert_eq!(parse_squashfs_super(&b[..95]), None);
        assert_eq!(parse_squashfs_super(b"hsqs"), None);
        b[..4].copy_from_slice(b"sqsh");
        assert_eq!(parse_squashfs_super(&b), None);
        let names = [0, 1, 2, 3, 4, 5, 6, 7].map(compression_name).join(" ");
        assert_eq!(names, "unknown gzip lzma lzo xz lz4 zstd unknown");
    }

    #[test]
    fn kernel_version() {
        // autorewritten
        let of = |b: &[u8]| bzimage_version(b);
        let b = bzimage("7.3.5-tinyhat64 (tinyhat@tinyhat) #1 SMP PREEMPT @1795256159\0");
        assert_eq!(of(&b).as_deref(), Some("7.3.5-tinyhat64"));
        // No more than its NUL, 256 bytes, or the end of the file.
        assert_eq!(of(&bzimage("7.3\0.5 x")).as_deref(), Some("7.3"));
        assert_eq!(of(&bzimage(&"7".repeat(300))), Some("7".repeat(256)));
        assert_eq!(of(&bzimage("7.3.5")[..0x403]).as_deref(), Some("7.3"));
        assert_eq!(of(&bzimage("  ")), None);
        assert_eq!(of(&bzimage("")[..0x400]), None);
        // No header, one cut short, and an offset past the end.
        assert_eq!(of(&[0u8; 0x600]), None);
        for len in [0, 0x205, 0x206, 0x20e, 0x20f, 0x210] {
            assert_eq!(of(&b[..len]), None, "{len:#x}");
        }
        for (offset, want) in [(0x3fd_u16, Some("xyz")), (0x400, None), (0xfff0, None)] {
            let mut b = bzimage("x");
            b[0x5fd..].copy_from_slice(b"xyz");
            b[0x20e..0x210].copy_from_slice(&offset.to_le_bytes());
            assert_eq!(of(&b).as_deref(), want, "{offset:#x}");
        }
    }

    #[test]
    fn modes() {
        // autorewritten
        for (cmdline, want) in [
            ("", "stick"),
            ("quiet tinyhat.label=TINYHAT", "stick"),
            ("quiet tinyhat.persist=machine x", "machine"),
            ("tinyhat.persist= x", "stick"),
            ("tinyhat.persist=none tinyhat.persist=", "none"),
            ("tinyhat.nopersist", "none"),
            ("tinyhat.persist=none\n", "none"),
            ("tinyhat.nopersist=1 xtinyhat.persist=none", "stick"),
            // The last word wins, as persist's loop has it.
            ("tinyhat.persist=stick tinyhat.nopersist", "none"),
            ("tinyhat.nopersist tinyhat.persist=stick", "stick"),
        ] {
            assert_eq!(cmdline_mode(cmdline), want, "{cmdline:?}");
        }
    }

    #[test]
    fn pacman_names() {
        let of = |dir: &str| pacman_dir(dir).map_or("-".into(), |(n, v)| format!("{n} {v}"));
        assert_eq!(of("7zip-26.04-2"), "7zip 26.04-2");
        assert_eq!(of("lib32-glibc-2.42+r3-1"), "lib32-glibc 2.42+r3-1");
        assert_eq!(of("python-1:3.14.1-1"), "python 1:3.14.1-1");
        for none in ["ALPM_DB_VERSION", "a-1", "-1-2", "a--2", "a-1-"] {
            assert_eq!(of(none), "-", "{none}");
        }
    }

    #[test]
    fn pacman_dirs_of_the_squashfs_and_the_upper() {
        // autorewritten
        let at = "squashfs-root/var/lib/pacman/local";
        let listing = format!(
            "squashfs-root\n{at}\n{at}/\n{at}/zstd-1.5.7-5/desc\n {at}/7zip-26.04-2 \n\
             {at}/zstd-1.5.7-5/files\n{at}x/no-1-1\n/var/lib/pacman/local/no-1-1\n\
             {at}/ALPM_DB_VERSION\n"
        );
        let dirs = squashfs_pacman_dirs(&listing);
        assert_eq!(dirs, ["7zip-26.04-2", "ALPM_DB_VERSION", "zstd-1.5.7-5"]);
        // The upper: an update's new directory and its old one's whiteout,
        // one that both have, and a whiteout of nothing.
        let entries = [
            ("zstd-1.5.7-5", true),
            ("zstd-1.5.8-1", false),
            ("htop-3.4.1-1", false),
            ("7zip-26.04-2", false),
            ("gone-1-1", true),
        ];
        let merged = merge_upper(dirs, &entries.map(|(d, gone)| (d.to_string(), gone)));
        let want = "7zip-26.04-2 ALPM_DB_VERSION htop-3.4.1-1 zstd-1.5.8-1";
        assert_eq!(merged.join(" "), want);
    }

    // ---- finding the disk ----

    #[test]
    fn a_partition_in_the_dump_and_paths() {
        let p = json("{'name': 'vda9', 'mounted_at': ['/b', 1, '/a']}");
        assert_eq!((name(&p), node(&p)), ("vda9".into(), "/dev/vda9".into()));
        assert_eq!(mounted_at(&p), ["/b", "/a"]);
        let p = json("{'path': '/dev/mapper/x'}");
        assert_eq!([name(&p), node(&p)], ["", "/dev/mapper/x"]);
        assert_eq!((mounted_at(&p).len(), parts(&p).count()), (0, 0));
        let joined = [join("/a", "b/c"), join("/a//", "b"), join("/", "b")];
        assert_eq!(joined, ["/a/b/c", "/a/b", "/b"]);
    }

    /// LIST as lines "CODE: TEXT".
    fn lines(list: &[(&'static str, String)]) -> Vec<String> {
        list.iter().map(|(c, m)| format!("{c}: {m}")).collect()
    }

    /// The LINES are those wanted: each a whole line, or its code and
    /// fragments of its text ("CODE|FRAGMENT|...").
    fn check(lines: &[String], want: &[&str]) {
        // autorewritten
        let fits = |(line, want): (&String, &&str)| match want.split_once('|') {
            None => line == want,
            Some((code, rest)) => {
                line.starts_with(&format!("{code}: Tiny Hat: "))
                    && rest.split('|').all(|x| line.contains(x))
            }
        };
        let all = lines.len() == want.len() && lines.iter().zip(want).all(fits);
        assert!(all, "{lines:#?}\naren't\n{want:#?}");
    }

    /// The same words are kept once, whatever their code, and a warning goes
    /// to the dump's own too.
    #[test]
    fn said_once() {
        // autorewritten
        let t = Tree::new("tinyhat-said");
        let sys = quiet(&t);
        let mut said = Said::default();
        for (code, msg) in [("a", "x"), ("b", "x"), ("a", "y")] {
            said.refuse(code, msg);
            said.warn(&sys, code, format!("w{msg}"));
        }
        assert_eq!(lines(&said.refusals), ["a: x", "a: y"]);
        assert_eq!(lines(&said.warnings), ["a: wx", "a: wy"]);
        assert_eq!(sys.warnings(), ["wx", "wy"]);
    }

    /// `find` finds NAMES (disk, TINYHAT, ESP, THDATA; "" for nothing) on
    /// DISKS, and refuses them so.
    fn finds(disks: &[Value], names: &str, refused: &[&str]) {
        let mut said = Said::default();
        let found = find(disks, &mut said).map(|f| {
            let of = |p: Option<Value>| p.map_or("-".into(), |p| name(&p));
            [Some(f.disk), Some(f.boot), f.esp, f.data].map(of)
        });
        assert_eq!(found.map(|f| f.join(" ")).unwrap_or_default(), names);
        assert!(said.warnings.is_empty());
        check(&lines(&said.refusals), refused);
    }

    /// The whole disk sdc, an XFS labelled LABEL.
    fn whole(label: &str) -> Value {
        let sdc = json("{'name': 'sdc', 'content': {'type': 'xfs'}}");
        with(sdc, "content/label", label)
    }

    #[test]
    fn the_disk_is_found() {
        // autorewritten
        let vda = disk("vda");
        let other = with(whole("TINYHAT"), "content/type", "ext4");
        finds(&[other, vda.clone()], "vda vda2 vda1 vda3", &[]);
        // The other type of a FAT ESP.
        let fat = with(vda.clone(), "partitions/0/type", "0x0c");
        finds(&[fat], "vda vda2 vda1 vda3", &[]);
        // Never booted: no THDATA.
        finds(&[without(vda.clone(), 3)], "vda vda2 vda1 -", &[]);
        // No TINYHAT to go by.
        finds(&[without(vda, 2)], "", &[]);
        finds(&[], "", &[]);
    }

    #[test]
    fn two_of_a_label_are_refused() {
        // autorewritten
        let (vda, vdb) = (disk("vda"), disk("vdb"));
        let boots = "duplicate|2 XFS file systems are labelled TINYHAT (vda2, vdb2)|--only-disk";
        let datas = "duplicate|2 XFS file systems are labelled THDATA (vda3, vdb3)";
        finds(&[vda.clone(), vdb.clone()], "", &[boots, datas]);
        finds(&[vda.clone(), without(vdb, 3)], "", &[boots]);
        // One on a whole disk counts, in the order of the disks.
        let datas = "duplicate|labelled THDATA (sdc, vda3)";
        finds(&[whole("THDATA"), vda.clone()], "", &[datas]);
        // THDATAs alone too.
        let datas = "duplicate|labelled THDATA (vda3, sdc)";
        finds(&[without(vda, 2), whole("THDATA")], "", &[datas]);
    }

    #[test]
    fn another_layout_is_refused() {
        // autorewritten
        let vda = || disk("vda");
        let not_p2 = "layout|vda2 is labelled TINYHAT, but isn't partition 2|0x7417a700";
        let no_esp = "layout|partition 1 of vda isn't a FAT ESP";
        for (path, x, names, why) in [
            ("partition_table/type", "gpt".into(), "vda1", not_p2),
            ("partition_table/disk_signature", "1".into(), "vda1", not_p2),
            ("partitions/1/number", Value::from(4u64), "vda1", not_p2),
            ("partitions/0/number", 5u64.into(), "-", no_esp),
            ("partitions/0/type", "0x83".into(), "vda1", no_esp),
            ("partitions/0/content/type", "ext4".into(), "vda1", no_esp),
        ] {
            let d = with(vda(), path, x);
            assert_eq!(is_tinyhat_disk(&d), why == no_esp, "{path}");
            finds(&[d], &format!("vda vda2 {names} vda3"), &[why]);
        }
        assert!(is_tinyhat_disk(&vda()));
        for path in ["partitions/1/content/type", "partitions/1/content/label"] {
            assert!(!is_tinyhat_disk(&with(vda(), path, "x")), "{path}");
        }
        // A whole disk, though it has the table and a TINYHAT's label.
        let d = with(vda(), "content", whole("TINYHAT").get("content").cloned());
        let d = with(d, "partitions/1/content/label", "x");
        finds(&[d], "vda vda vda1 vda3", &["layout|vda is labelled"]);
        // THDATA on another disk isn't this system's.
        let elsewhere = without(without(disk("vdb"), 2), 1);
        let why = "layout|THDATA is vdb3, not on the Tiny Hat disk vda:";
        finds(&[without(vda(), 3), elsewhere], "vda vda2 vda1 -", &[why]);
    }

    // ---- reading the partitions ----

    /// Where `with_read` has THDATA, P, readable (`-`: nowhere) in T with R's
    /// commands, as root when PRIVILEGED; the commands run, `true` where F is
    /// called; the warnings; and OFFLINE's logs.
    fn look(
        (t, p): (&Tree, &Value),
        r: FakeRunner,
        privileged: bool,
        offline: bool,
    ) -> (String, Vec<String>, String, Logs) {
        // autorewritten
        let calls = r.calls.clone();
        let sys = Sys::new(t.root(), Box::new(r), privileged);
        let logs = RefCell::new(Logs::default());
        let at = with_read(&sys, p, DATA_AT, "data", offline.then_some(&logs), |base| {
            sys.run("true", &[]);
            base.unwrap_or("-").to_string()
        });
        let warnings = sys.warnings().join("\n");
        // Its place goes with it.
        assert!(!t.p(OWN_DATA).exists() || warnings.contains(" is still mounted "));
        (at, calls.take(), warnings, logs.into_inner())
    }

    #[test]
    fn a_partition_that_cant_be_mounted_is_not_read() {
        // autorewritten
        let t = Tree::new("tinyhat-read");
        // Not root; a name that is no path component.
        for (privileged, name) in [(false, "vda"), (true, "../v")] {
            let p = part(&disk(name), 3).clone();
            let (at, calls, warnings, _) = look((&t, &p), answers(), privileged, true);
            assert!(at == "-" && calls.concat().replace("true", "").is_empty());
            assert!(warnings.is_empty() && !t.p("/run").exists());
        }
        // No directory to mount it on, of a file system with no label.
        t.file("/run/bko-holt", "");
        let p = json("{'name': 'vda3'}");
        let (at, calls, warnings, _) = look((&t, &p), answers(), true, false);
        assert_eq!((at.as_str(), calls.concat()), ("-", "true".into()));
        let why = format!("can't make {OWN_DATA} to read ? (/dev/vda3): ");
        assert!(warnings.contains(&why), "{warnings}");
    }

    #[test]
    fn a_dirty_log_is_replayed_into_a_snapshot() {
        // autorewritten
        let t = Tree::new("tinyhat-read");
        let (vda, x) = (disk("vda"), snapshot());
        let (umount, run) = (format!("umount {OWN_DATA}"), "true".to_string());
        let release = format!("dmsetup remove --deferred {x}");
        let without = |commands: &[&String]| {
            let mut r = dirty_answers();
            r.answers.retain(|c, _| !commands.contains(&c));
            look((&t, part(&vda, 3)), r, true, true)
        };
        // It isn't set to go with its mount, which stays too.
        let (at, calls, warnings, logs) = without(&[&release, &umount]);
        assert_eq!(at, OWN_DATA);
        let mounted = calls.iter().position(|c| *c == replay_mount()).unwrap();
        let then = [release, run.clone(), umount];
        assert_eq!(calls[mounted + 1..mounted + 4], then);
        assert_eq!(logs.seen, [("/dev/vda3".to_string(), Log::Dirty)]);
        assert!(logs.refusals.is_empty());
        let stays = format!(
            "Tiny Hat: /dev/mapper/{x} (a throwaway snapshot of /dev/vda3) isn't set to go when \
             unmounted: `dmsetup remove {x}` after this dump\n\
             Tiny Hat: /dev/mapper/{x} is still mounted read-only at {OWN_DATA}; `umount \
             {OWN_DATA}` when this dump is done"
        );
        assert_eq!(warnings, stays);
        // Its mount fails: it is removed before anything else is done.
        let (at, calls, warnings, _) = without(&[&replay_mount()]);
        let remove = format!("dmsetup remove --retry {x}");
        assert_eq!(calls[calls.len() - 3..], [replay_mount(), remove, run]);
        let why = format!("THDATA (/dev/vda3) (through /dev/mapper/{x}, a throwaway snapshot");
        assert!(at == "-" && warnings.contains(&why), "{warnings}");
    }

    /// `esp_json` of P on vda, and the warnings.
    fn esp_of(t: &Tree, p: &Value) -> (String, Env, String) {
        let sys = quiet(t);
        let (v, env) = esp_json(&sys, "/dev/vda", p);
        (v.compact(), env, sys.warnings().concat())
    }

    #[test]
    fn the_esp_is_read_off_its_partition() {
        // autorewritten
        let vda = disk("vda");
        let read = |t: &Tree, x64: bool, ia32: bool, env: Option<&str>| {
            let json = format!(
                r#"{{"device":"vda1","fstype":"vfat","volume_id":"1234-ABCD","label":"HATESP","read":true,"bootx64":{x64},"bootia32":{ia32},"grubenv":{}}}"#,
                env.is_some()
            );
            let env = parse_grubenv(env.unwrap_or_default().as_bytes());
            assert_eq!(esp_of(t, part(&vda, 1)), (json, env, String::new()));
        };
        let t = Tree::new("tinyhat-esp");
        let image = esp_image(&[loader("BOOTX64.EFI"), grubenv("th_mode=a\n")]);
        t.file("/dev/vda1", &image);
        read(&t, true, false, Some("th_mode=a"));
        // Without a node of its own, off the disk, where it starts.
        let u = Tree::new("tinyhat-esp");
        u.file("/dev/vda", [vec![0u8; 1 << 20], image.clone()].concat());
        read(&u, true, false, Some("th_mode=a"));
        // At its start, where the dump doesn't say.
        u.file("/dev/vda", image);
        let p = json("{'name': 'vda1', 'size_bytes': 10240000}");
        assert!(esp_of(&u, &p).0.contains(r#""read":true"#));
        // A grubenv of 64 KiB is read, a bigger one isn't.
        for (len, env) in [(64 << 10, Some("th_mode=b")), ((64 << 10) + 1, None)] {
            let mut text = b"th_mode=b\n".to_vec();
            text.resize(len, b'#');
            let nodes = [loader("BOOTIA32.EFI"), grubenv(text)];
            t.file("/dev/vda1", esp_image(&nodes));
            read(&t, false, true, env);
        }
        // Directories by those names are none of them.
        let dirs = ["BOOTX64.EFI", "BOOTIA32.EFI"].map(|n| dir(n, vec![]));
        let nodes = [
            dir("EFI", vec![dir("BOOT", dirs.into())]),
            dir("tinyhat", vec![dir("grubenv", vec![])]),
        ];
        t.file("/dev/vda1", esp_image(&nodes));
        read(&t, false, false, None);
    }

    #[test]
    fn an_esp_that_cant_be_read() {
        // autorewritten
        let t = Tree::new("tinyhat-esp");
        let vda = disk("vda");
        let unread = |why: &str| {
            let (json, env, warned) = esp_of(&t, part(&vda, 1));
            assert!(json.ends_with(r#""HATESP","read":false}"#), "{json}");
            assert_eq!(env, Env::default());
            assert!(warned.starts_with(why), "{warned}");
        };
        t.file("/dev/vda1", vec![1u8; 4096]);
        unread("Tiny Hat: the ESP vda1 can't be read (");
        // Neither the partition nor the disk.
        std::fs::remove_file(t.p("/dev/vda1")).unwrap();
        unread("/dev/vda: ");
    }

    #[test]
    fn boot_areas() {
        // autorewritten
        use crate::bytes::{base64, sha256_hex};
        let t = Tree::new("tinyhat-areas");
        // Of a disk that starts with B, its partitions at STARTS.
        let areas = |b: &[u8], starts: &[u64]| {
            t.file("/dev/vda", b);
            let part = |&n: &u64| Obj::new().set("start_lba", n).build();
            let parts: Vec<Value> = starts.iter().map(part).collect();
            let vda = with(json("{'name': 'vda'}"), "partitions", parts);
            boot_areas_of(&quiet(&t), &vda).unwrap()
        };
        // 440 bytes of code, never the id and the table; the gap to its last
        // sector that isn't zero, from the first partition's back.
        let start = disk_start(&[0x22; 700]);
        let [code, gap] = [&start[..440], &start[512..1536]].map(|b| (sha256_hex(b), base64(b)));
        let want = format!(
            "{{'disk': 'vda', 'first_partition_lba': 9, 'mbr_code_kind': 'unknown',
              'grub_core_lba': null, 'mbr_code_sha256': '{}', 'mbr_code_b64': '{}',
              'gap': {{'first_sector': 1, 'sectors': 2, 'last_sector': 2, 'bytes': 1024,
                       'sha256': '{}', 'image_b64': '{}'}}}}",
            code.0, code.1, gap.0, gap.1
        );
        assert_eq!(areas(&start, &[20, 9, 30]).compact(), json(&want).compact());
        assert_eq!(at(&areas(&start, &[2]), "gap/bytes"), "512");
        // No gap, or none known; a disk may end with its MBR.
        let gap = |b: &[u8], starts: &[u64]| at(&areas(b, starts), "first_partition_lba gap");
        assert_eq!(gap(&start, &[1]), "1 null");
        assert_eq!(gap(&start, &[0]), "0 null");
        assert_eq!(gap(&start[..512], &[]), "null null");
        // No code, and nothing in the gap.
        let mut blank = disk_start(&[]);
        blank[..440].fill(0);
        let keys = "mbr_code_kind mbr_code_sha256 mbr_code_b64 gap/bytes";
        assert_eq!(at(&areas(&blank, &[9]), keys), r#""none" null null 0"#);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let no = Err("/dev/vda couldn't be opened".to_string());
        assert_eq!(boot_areas_of(&sys, &disk("vda")), no);
    }

    // ---- what is told of them ----

    /// The backup's sources of DISK: a line for each.
    fn sources(disk: &Value, live: bool, logs: &Logs) -> Vec<String> {
        // autorewritten
        let f = find(std::slice::from_ref(disk), &mut Said::default()).unwrap();
        let line = |x: &BackupSource| {
            let dev = format!("/dev/{}", x.device.as_deref().unwrap());
            assert_eq!((&x.source, &x.subvol), (&dev, &None));
            let note = match x.path.as_str() {
                DATA_AT => "Tiny Hat: THDATA (p3)",
                BOOT_AT => "Tiny Hat: TINYHAT (p2",
                _ => "Tiny Hat: the ESP (p1",
            };
            assert!(x.note.as_ref().unwrap().starts_with(note), "{x:?}");
            let how = match (&x.from, &x.mount) {
                (Some(from), None) => format!("from {from}"),
                (None, Some(m)) => {
                    assert_eq!((&m.fstype, &m.device), (&x.fstype, &dev));
                    let command = m.command.as_ref().map(|c| format!(": {}", c.join(" ")));
                    format!("{}{}", m.options, command.unwrap_or_default())
                }
                other => panic!("{other:?}"),
            };
            format!("{dev} {} {} {how}", x.path, x.fstype)
        };
        sources_of(&f, live, logs).iter().map(line).collect()
    }

    #[test]
    fn sources_of_a_running_system() {
        // autorewritten
        let logs = Logs::default();
        let places = [("vda3", DATA_AT), ("vda2", BOOT_AT), ("vda1", ESP_AT)];
        let own = places.map(|(dev, at)| match dev {
            "vda1" => format!("/dev/vda1 {at} vfat ro,nodev,nosuid,noexec"),
            _ => format!("/dev/{dev} {at} xfs ro,nouuid,nodev,nosuid,noexec"),
        });
        assert_eq!(sources(&disk("vda"), true, &logs), own);
        // Mounted elsewhere, only the ESP is read there.
        let vda = (1..4).fold(disk("vda"), |d, n| mounted(d, n, &["/media/a", "/media/b"]));
        let got = sources(&vda, true, &logs);
        assert_eq!(got[..2], own[..2]);
        assert_eq!(got[2..], [format!("/dev/vda1 {ESP_AT} vfat from /media/a")]);
        // In place, each is.
        let vda = mounted(vda, 1, &["/media/a", ESP_AT]);
        let vda = mounted(vda, 2, &["/media/a", BOOT_AT]);
        let vda = mounted(vda, 3, &["/home", DATA_AT]);
        let from = sources(&vda, true, &logs);
        let from = from.iter().map(|x| x.split_once(" from ").unwrap().1);
        assert!(from.eq(places.map(|(_, at)| at)));
    }

    /// Offline, an XFS is mounted as its log was found: not clean, or not
    /// looked at, by `bko-holt xfs-mount`.
    #[test]
    fn sources_of_an_offline_disk() {
        // autorewritten
        let unknown = Log::Unknown("x".into());
        for (vda2, vda3, replayed) in [
            (Some(Log::Clean), Some(Log::Active), ""),
            (Some(Log::Clean), Some(Log::Dirty), "vda3"),
            (Some(unknown), Some(Log::Clean), "vda2"),
            (None, None, "vda2 vda3"),
        ] {
            let seen = [("/dev/vda2", vda2), ("/dev/vda3", vda3)].into_iter();
            let logs = Logs {
                seen: seen.filter_map(|(d, l)| Some((d.into(), l?))).collect(),
                refusals: vec![],
            };
            let xfs = |dev: &str, at: &str| {
                let mount = format!("/dev/{dev} {at} xfs ro,norecovery,nouuid,nodev,nosuid,noexec");
                let command = format!(": bko-holt xfs-mount /dev/{dev} {at}");
                mount + if replayed.contains(dev) { &command } else { "" }
            };
            let esp = "/dev/vda1 /run/tinyhat/esp vfat ro,nodev,nosuid,noexec".to_string();
            let want = [xfs("vda3", DATA_AT), xfs("vda2", BOOT_AT), esp];
            assert_eq!(sources(&disk("vda"), false, &logs), want);
        }
    }

    #[test]
    fn tinyhat_as_read() {
        // autorewritten
        let t = Tree::new("tinyhat-boot");
        boot_files(&t, "/b");
        let r = FakeRunner::default();
        let calls = r.calls.clone();
        let sys = system(&t, r);
        let r = read_boot(&sys, "/b", false, Some("/d"), Some(ROOT));
        let want = r#"{"read":true,"squashfs":{"path":"tinyhat/root.sfs","size_bytes":200,"sha256":"SHA","superblock":true,"mkfs_time":1795643898,"created":"2026-11-25T21:58:18Z","inodes":65346,"block_size":131072,"compression":"xz","bytes_used":682455147,"root_dir":"root-1795643898"},"arch_cfg":{"present":true,"text":"set tinyhat_arch=x86_64","arch":"x86_64"},"kernel":{"path":"boot/vmlinuz","present":true,"version":"7.3.5-tinyhat64"},"files":{"initramfs":true,"grub_cfg":true}}"#;
        let sha = crate::bytes::sha256_hex(&squashfs(200));
        assert_eq!(r.json.compact(), want.replace("SHA", &sha));
        assert_eq!((r.arch.as_deref(), r.os_release), (Some("x86_64"), None));
        assert_eq!(r.sfs, parse_squashfs_super(&squashfs(96)));
        assert_eq!(r.sfs_path, "/b/tinyhat/root.sfs");
        // Live, nothing is asked of unsquashfs.
        assert!(calls.borrow().is_empty());
        // Nothing there, and each of three files alone.
        let want = r#"{"read":true,"squashfs":{"path":"tinyhat/root.sfs","size_bytes":null,"sha256":null,"superblock":false,"mkfs_time":null,"created":null,"inodes":null,"block_size":null,"compression":null,"bytes_used":null,"root_dir":null},"arch_cfg":{"present":false,"text":null,"arch":null},"kernel":{"path":"boot/vmlinuz","present":false,"version":null},"files":{"initramfs":false,"grub_cfg":false}}"#;
        for (path, file, key) in [
            ("/none", "x", "none"),
            ("/k", KERNEL, r#""path":"boot/vmlinuz","present""#),
            ("/i", INITRAMFS, r#""initramfs""#),
            ("/g", "boot/grub/grub.cfg", r#""grub_cfg""#),
        ] {
            t.file(&join(path, file), "");
            let r = read_boot(&sys, path, false, None, None);
            let there = |x: &str| format!("{key}:{x}");
            let want = want.replace(&there("false"), &there("true"));
            assert_eq!(r.json.compact(), want, "{path}");
            assert!(r.arch.is_none() && r.sfs.is_none());
        }
    }

    /// The current root's upper goes before the squashfs, its etc before its
    /// usr/lib; what unsquashfs says without an ID isn't an os-release.
    #[test]
    fn os_release_offline() {
        // autorewritten
        let t = Tree::new("tinyhat-osrel");
        let upper = format!("/d/{ROOT}/upper/etc/os-release");
        t.file(&upper, "ID=u\nPRETTY_NAME=U\n");
        let cat = |file: &str| format!("unsquashfs -cat /b/tinyhat/root.sfs {file}");
        let e = "ID=e\nVERSION_ID=1.0.8\n";
        let upper = r#"{"source":"THDATA root-1795643898/upper","id":"u","version_id":null,"pretty_name":"U"}"#;
        let etc = r#"{"source":"tinyhat/root.sfs etc/os-release","id":"e","version_id":"1.0.8","pretty_name":null}"#;
        let lib = r#"{"source":"tinyhat/root.sfs usr/lib/os-release","id":"l","version_id":null,"pretty_name":null}"#;
        for (etc_text, lib_text, data, current, want, asked) in [
            (e, "ID=l\n", Some("/d"), Some(ROOT), upper, 0),
            (e, "ID=l\n", Some("/d"), Some("root-1"), etc, 1),
            (e, "ID=l\n", Some("/d"), None, etc, 1),
            (e, "ID=l\n", None, Some(ROOT), etc, 1),
            ("", "ID=l\n", None, None, lib, 2),
            ("NAME=e\n", "ID=l\n", None, None, lib, 2),
            ("", "", None, None, "-", 2),
        ] {
            let r = FakeRunner::default()
                .with(&cat("etc/os-release"), etc_text)
                .with(&cat("usr/lib/os-release"), lib_text);
            let calls = r.calls.clone();
            let r = read_boot(&system(&t, r), "/b", true, data, current);
            assert_eq!(at(&r.json, "os_release"), want);
            assert_eq!(calls.borrow().len(), asked, "{want}");
            let id = r.os_release.and_then(|o| o.get("ID").map(str::to_string));
            assert_eq!(id.is_some(), want != "-");
        }
    }

    #[test]
    fn roots_of_thdata() {
        // autorewritten
        let t = Tree::new("tinyhat-roots");
        t.dir("/d/root-10/upper")
            .dir("/d/root-9/work")
            .dir("/d/home/upper")
            .file("/d/root-7", "")
            .file("/d/root-8/upper", "");
        let roots = Value::from(roots_json(&quiet(&t), "/d", Some("root-10")));
        let want = r"[{'name':'root-8','current':false,'upper':false,'work':false},
            {'name':'root-9','current':false,'upper':false,'work':true},
            {'name':'root-10','current':true,'upper':true,'work':false}]";
        assert_eq!(roots.compact(), json(want).compact());
        assert!(roots_json(&quiet(&t), "/none", None).is_empty());
    }

    #[test]
    fn packages_offline() {
        // autorewritten
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let t = Tree::new("tinyhat-packages");
        let dirs = "@b-2-1/desc\n@ALPM_DB_VERSION\n@a++-1-1\n@a-1-1\n";
        let listing = dirs.replace('@', "squashfs-root/var/lib/pacman/local/");
        let list = "unsquashfs -l /b/root.sfs var/lib/pacman/local";
        let sys = system(&t, FakeRunner::default().with(list, &listing));
        let of = |sys: &Sys, upper: Option<&str>| {
            let list = offline_packages(sys, "/b/root.sfs", upper)?;
            let list = list.iter().map(|(n, v)| format!("{n} {v}, "));
            Some(list.collect::<Vec<_>>().concat())
        };
        assert_eq!(of(&sys, None).unwrap(), "a 1-1, a++ 1-1, b 2-1, ");
        // The upper adds its directories, not its files; and takes away what
        // it has a whiteout of, where the test can make one.
        let local = t.p("/u/var/lib/pacman/local");
        std::fs::create_dir_all(local.join("c-1-1")).unwrap();
        std::fs::write(local.join("d-1-1"), "").unwrap();
        let gone = local.join("b-2-1");
        let mut mknod = std::process::Command::new("mknod");
        let _ = mknod.arg(&gone).args(["c", "0", "0"]).output();
        // (fakeroot's mknod makes a plain file, and says that all is well.)
        let made = std::fs::symlink_metadata(&gone);
        let made = made.is_ok_and(|m| m.file_type().is_char_device() && m.rdev() == 0);
        if !made {
            eprintln!("NOT TESTED: a package's whiteout (none can be made here)");
        }
        let b = if made { "" } else { "b 2-1, " };
        let want = format!("a 1-1, a++ 1-1, {b}c 1-1, ");
        assert_eq!(of(&sys, Some("/u")), Some(want));
        // Another character device is none.
        let host = Sys::new("/", Box::new(FakeRunner::default()), false);
        assert!(!whiteout(&host, "/dev/null"));
        // Without a listing nothing is known, whatever the upper has.
        assert_eq!(of(&quiet(&t), Some("/u")), None);
    }

    // ---- the dump ----

    /// The dump D by SYS has these refusals and warnings, as `check` has
    /// them; `-` is the code of a warning that only SYS has.  (Of the space
    /// free where the tests run, nothing is looked at.)
    fn check_dump(sys: &Sys, d: &Dump, refused: &[&str], warned: &[&str]) {
        // autorewritten
        let list = |key: &str| -> Vec<&str> {
            let list = d.json.get_arr(key).unwrap().iter();
            list.map(|x| x.as_str().unwrap()).collect()
        };
        assert_eq!(list("refusals"), d.refusals);
        let coded = |codes: &[&str], texts: &[String]| -> Vec<String> {
            assert_eq!(codes.len(), texts.len(), "{codes:?} {texts:#?}");
            let lines = codes.iter().zip(texts);
            lines.map(|(c, x)| format!("{c}: {x}")).collect()
        };
        check(&coded(&list("refusal_codes"), &d.refusals), refused);
        let mut texts = sys.warnings();
        texts.retain(|w| !w.starts_with("Tiny Hat: THDATA has under 5 % free ("));
        let codes = warned.iter().map(|w| w.split(['|', ':']).next().unwrap());
        let mut codes: Vec<&str> = codes.collect();
        check(&coded(&codes, &texts), warned);
        codes.retain(|c| *c != "-");
        let mut told = list("warning_codes");
        told.retain(|c| *c != "persist_low_free");
        assert_eq!(told, codes);
    }

    /// An offline dump to be made: of DISK, with R's commands, in T.
    struct Offline {
        t: Tree,
        r: FakeRunner,
        disk: Value,
    }

    impl Offline {
        /// Of vda, with TINYHAT's files at BOOT and THDATA's at DATA; and
        /// pacman's lock where it says nothing: on the rescue system, and in
        /// another root.
        fn new(boot: &str, data: &str) -> Self {
            // autorewritten
            let t = machine(boot, data);
            t.file("/var/lib/pacman/db.lck", "")
                .file(&format!("{data}/root-1/upper/{PACMAN_LOCK}"), "")
                .dir(&format!("{data}/{ROOT}/upper/{PACMAN_LOCAL}/htop-3.4-1"));
            Self {
                t,
                r: answers(),
                disk: disk("vda"),
            }
        }

        /// unsquashfs finds the os-release TEXT.
        fn release(&mut self, text: &str) {
            let cat = format!("unsquashfs -cat {OWN_BOOT}/tinyhat/root.sfs etc/os-release");
            self.r.answers.insert(cat, text.into());
        }

        /// TINYHAT's file at PATH is TEXT.
        fn boot(&self, path: &str, text: impl AsRef<[u8]>) {
            self.t.file(&join(OWN_BOOT, path), text);
        }

        /// GRUB's mode is MODE.
        fn mode(&self, mode: &str) {
            let env = grubenv(format!("th_mode={mode}\n"));
            self.t.file("/dev/vda1", esp_image(&[env]));
        }

        /// The disk has no partition N.
        fn lose(&mut self, n: usize) {
            self.disk = without(self.disk.clone(), n);
        }

        /// THDATA has no ROOT.
        fn lose_root(&self, root: &str) {
            std::fs::remove_dir_all(self.t.p(&format!("{OWN_DATA}/{root}"))).unwrap();
        }

        /// The dump, `check_dump`ed, and the commands it ran.
        fn dump(self, refused: &[&str], warned: &[&str]) -> (Dump, Vec<String>) {
            let calls = self.r.calls.clone();
            let sys = system(&self.t, self.r);
            let d = offline(&sys, &[self.disk]).unwrap();
            check_dump(&sys, &d, refused, warned);
            (d, calls.take())
        }
    }

    #[test]
    fn an_offline_dump() {
        // autorewritten
        let mut o = Offline::new(OWN_BOOT, OWN_DATA);
        // Mounted elsewhere; THDATA's may be a bind of a directory of it, so
        // that dump mounts it itself.
        o.disk = mounted(mounted(o.disk, 1, &["/media/a"]), 3, &["/home"]);
        let (mut d, calls) = o.dump(&[], &[]);
        let keys = "boot/os_release/id esp/bootx64 boot_areas/gap/sectors";
        assert_eq!(at(&d.json, keys), r#""tinyhat" true 2"#);
        // The tests above have these whole; the sizes are the host's.
        for key in ["esp", "boot", "boot_areas", "warning_codes"] {
            d.json.put(key, 0u64);
        }
        for key in ["size_bytes", "available_bytes"] {
            *d.json.at_mut(&["data", key]).unwrap() = 0u64.into();
        }
        // What the dump's partition doesn't have is null.
        let want = r"{'live': false, 'disk': 'vda', 'disk_id': '7417a700', 'partitions': [
              {'role': 'esp', 'device': 'vda1', 'disk': 'vda', 'number': 1, 'partuuid':
              '7417a700-01', 'type': '0xef', 'bootable': false, 'start_bytes': 1048576,
              'size_bytes': 10240000, 'fstype': 'vfat', 'fs_label': 'HATESP', 'fs_uuid':
              '1234-ABCD', 'at': '/run/tinyhat/esp', 'mounted_there': false}, {'role': 'boot',
              'device': 'vda2', 'disk': 'vda', 'number': 2, 'partuuid': '7417a700-02', 'type':
              '0x83', 'bootable': true, 'start_bytes': 17825792, 'size_bytes': 131072, 'fstype':
              'xfs', 'fs_label': 'TINYHAT', 'fs_uuid': 'B00T', 'at': '/run/tinyhat/boot',
              'mounted_there': false}, {'role': 'data', 'device': 'vda3', 'disk': 'vda', 'number':
              3, 'partuuid': null, 'type': '0x83', 'bootable': null, 'start_bytes': null,
              'size_bytes': null, 'fstype': 'xfs', 'fs_label': 'THDATA', 'fs_uuid': 'DA7A', 'at':
              '/persist', 'mounted_there': false}],
            'mode': 'stick', 'grubenv': {'th_mode': 'stick', 'th_cmdline': 'quiet a=b'},
            'esp': 0, 'boot': 0,
            'data': {'read': true, 'current_root': 'root-1795643898',
              'expected_root': 'root-1795643898', 'persistroot': null,
              'roots': [{'name': 'root-1', 'current': false, 'upper': true, 'work': false},
                {'name': 'root-1795643898', 'current': true, 'upper': true, 'work': true}],
              'pacman_locked': false, 'size_bytes': 0, 'available_bytes': 0},
            'lower': null,
            'packages': {'source': 'squashfs and upper', 'count': 2,
              'list': ['bash 5.3-1', 'htop 3.4-1']},
            'boot_areas': 0, 'refusals': [], 'refusal_codes': [], 'warning_codes': 0}";
        assert_eq!(d.json.compact(), json(want).compact());
        assert_eq!(d.devices, ["vda3", "vda2", "vda1"]);
        // Both logs were clean, and known to be.
        let mut hints = d.sources.iter().filter_map(|x| x.mount.as_ref());
        assert!(hints.all(|m| m.command.is_none()));
        assert_eq!(d.arch.as_deref(), Some("x86_64"));
        assert_eq!(d.os.unwrap().get("VERSION_ID"), Some("1.0.8"));
        // THDATA is mounted while TINYHAT is.
        let ran = calls.iter().map(|c| c.split(' ').next().unwrap());
        let want = "xfs_logprint mount xfs_logprint mount unsquashfs unsquashfs umount umount";
        assert_eq!(ran.collect::<Vec<_>>().join(" "), want);
        assert!(calls[1].ends_with(OWN_BOOT) && calls[6].ends_with(OWN_DATA));
    }

    /// Where the rescue system has both mounted in place, they're read there.
    #[test]
    fn an_offline_dump_of_mounted_partitions() {
        let mut o = Offline::new(BOOT_AT, DATA_AT);
        o.disk = mounted(mounted(o.disk, 2, &["/x", BOOT_AT]), 3, &["/home", DATA_AT]);
        let (d, calls) = o.dump(&[], &[]);
        let mut calls = calls.iter();
        assert!(calls.all(|c| c.starts_with("unsquashfs ")));
        let told = at(&d.json, "data/current_root partitions/1/mounted_there");
        assert_eq!(told, format!("{ROOT:?} true"));
    }

    /// All that an offline dump is refused for or warns of, and what it tells
    /// then: each case's refusals, warnings and change to the whole one.
    #[test]
    fn offline_refusals_and_warnings() {
        // autorewritten
        let case = |refused: &[&str], warned: &[&str], change: &dyn Fn(&mut Offline)| {
            let mut o = Offline::new(OWN_BOOT, OWN_DATA);
            change(&mut o);
            let (d, _) = o.dump(refused, warned);
            assert_eq!(d.devices.len(), d.json.arr_at(&["partitions"]).len());
            let read = at(&d.json, "boot/read") == "true";
            assert!(read || d.os.is_none() && d.arch.is_none());
            d.json
        };
        // The release.
        for (text, why) in [
            ("ID=arch32\n", "ID=arch32, not tinyhat|1.0.6"),
            ("ID=tinyhat\nVERSION_ID=2.0\n", "VERSION_ID=2.0 isn't one"),
            ("ID=tinyhat\n", "VERSION_ID= isn't one"),
        ] {
            let why = format!("os_release|{why}");
            case(&[&why], &[], &|o| o.release(text));
        }
        // The current root's own goes before the squashfs's.
        let own = format!("{OWN_DATA}/{ROOT}/upper/etc/os-release");
        let why = "os_release|ID=arch32, not tinyhat";
        case(&[why], &[], &|o| _ = o.t.file(&own, "ID=arch32\n"));
        let why = "os_release|couldn't be read (`unsquashfs -cat tinyhat/root.sfs etc/";
        let d = case(&[why], &[], &|o| o.r.missing.push("unsquashfs".into()));
        assert_eq!(at(&d, "packages"), "null");
        // The architecture.
        let why = "i686_offline|(i686)|BIOS only";
        case(&[], &[why], &|o| o.boot(ARCH_CFG, "tinyhat_arch=i686"));
        let why = "arch|tinyhat_arch=rpi4:";
        case(&[why], &[], &|o| o.boot(ARCH_CFG, "tinyhat_arch=rpi4"));
        // The squashfs: one cut short, and none.
        let (why, no_root) = ("layout|isn't a squashfs 4.0", "no_current_root|(?)");
        let short = &squashfs(96)[..95];
        case(&[why], &[no_root], &|o| o.boot(ROOT_SFS, short));
        let why = "layout|TINYHAT (vda2) has no tinyhat/root.sfs";
        let d = case(&[why, "arch|no boot/grub/arch.cfg"], &[no_root], &|o| {
            std::fs::remove_file(o.t.p(&join(OWN_BOOT, ROOT_SFS))).unwrap();
            o.boot(ARCH_CFG, "");
        });
        let told = at(&d, "boot/arch_cfg");
        assert_eq!(told, r#"{"present":true,"text":"","arch":null}"#);
        // THDATA unread, then TINYHAT.
        let log = "xfs_log: Tiny Hat: THDATA (/dev/vda3): its log is dirty (not cleanly \
                   unmounted), and no throwaway snapshot to replay it into could be made here (no \
                   losetup; device-mapper's snapshot target, dmsetup and losetup are needed): it \
                   isn't read, as a read without the log would miss its last changes and one with \
                   it would write the source disk";
        let d = case(&["data_unread|THDATA (vda3)", log], &[], &|o| {
            o.r = dirty_answers().without("losetup");
        });
        assert_eq!(at(&d, "data"), "null");
        let why = "-|read-only mount of TINYHAT (/dev/vda2) at /run/bko-holt/tinyhat-boot failed";
        let d = case(&["boot_unread|(vda2)|/run/tinyhat/boot"], &[why], &|o| {
            o.r.answers.remove(&own_mount("vda2", OWN_BOOT));
        });
        let told = at(&d, "boot data packages boot_areas/gap/sectors");
        assert_eq!(told, r#"{"read":false} null null 2"#);
        // The squashfs's time names the current root, whose upper has the lock.
        let why = "pacman_locked|/var/lib/pacman/db.lck";
        let lock = format!("{OWN_DATA}/{ROOT}/upper/{PACMAN_LOCK}");
        let d = case(&[], &[why], &|o| _ = o.t.file(&lock, ""));
        assert_eq!(at(&d, "data/pacman_locked"), "true");
        // Another release's roots only: nothing of theirs is this system's.
        let why = "no_current_root|(root-1795643898)";
        let d = case(&[], &[why], &|o| o.lose_root(ROOT));
        let told = at(&d, "data/current_root data/expected_root packages/list");
        assert_eq!(told, r#"null "root-1795643898" ["bash 5.3-1"]"#);
        // No root at all: as after THDATA was made.
        case(&[], &[], &|o| {
            o.lose_root("root-1");
            o.lose_root(ROOT);
        });
        // GRUB's mode: machine's files are elsewhere, none's stay out of
        // THDATA only while it runs.
        let why = "machine_mode|th_mode is machine";
        let d = case(&[], &[why], &|o| o.mode("machine"));
        assert_eq!(at(&d, "mode grubenv/th_cmdline"), r#""machine" null"#);
        for mode in ["none", "other"] {
            let d = case(&[], &[], &|o| o.mode(mode));
            assert_eq!(at(&d, "mode"), format!("{mode:?}"));
        }
        // Without THDATA; no mode set is stick, though grubenv is told as it is.
        let save_file = "machine_save_file|no THDATA on vda|XFS THCONFIG";
        let none = "no_thdata|no THDATA partition (mode none, or";
        let other = "no_thdata|no THDATA partition (mode other, or";
        let stick = "no_thdata|no THDATA partition (mode stick, or";
        for (mode, why, told) in [
            ("machine", save_file, r#""machine" null -"#),
            ("none", none, r#""none" null -"#),
            ("other", other, r#""other" null -"#),
            ("", stick, "null null -"),
        ] {
            let d = case(&[why], &[], &|o| {
                o.mode(mode);
                o.lose(3);
            });
            assert_eq!(at(&d, "grubenv/th_mode data partitions/2"), told);
        }
        // Without an ESP there is no grubenv.
        let d = case(&["layout|partition 1 of vda"], &[], &|o| o.lose(1));
        let told = at(&d, "mode esp partitions/0/role");
        assert_eq!(told, r#""stick" null "boot""#);
    }

    /// What `live` is asked of a running Tiny Hat: vda's partitions in their
    /// places, but where a test says otherwise.
    struct Live {
        t: Tree,
        disks: Vec<Value>,
        loops: Vec<Value>,
        /// As /proc/self/mountinfo has them.
        mounts: String,
        /// The generic sources: a path and a device.
        sources: Vec<(&'static str, Option<&'static str>)>,
    }

    impl Live {
        fn new() -> Self {
            // autorewritten
            let t = machine(BOOT_AT, DATA_AT);
            let bash = "%NAME%\nbash\n\n%VERSION%\n5.3-1\n";
            t.file("/proc/cmdline", "quiet tinyhat.persist=stick\n")
                .file("/run/tinyhat/persistroot", "root-1795643898\n")
                .file("/run/tinyhat/bootdev", "/dev/vda2\n")
                // (Of the running system, the lock is looked at through /.)
                .file(&format!("/persist/{ROOT}/upper/{PACMAN_LOCK}"), "")
                .file("/var/lib/pacman/local/bash-5.3-1/desc", bash);
            let vda = mounted(disk("vda"), 2, &[BOOT_AT]);
            let loops = r"[{'name': 'loop0'}, {'backing_file': '/x/root.sfs.old'}, {'backing_file': '/z/x.sfs'},
                {'backing_file': '/a/root.sfs (deleted)'}, {'backing_file': '/y/root.sfs'}]";
            let loops = json(loops);
            Self {
                t,
                disks: vec![mounted(vda, 3, &["/home", DATA_AT])],
                loops: loops.as_array().unwrap().clone(),
                mounts: "30 1 254:3 / /persist rw - xfs /dev/vda3 rw\n".into(),
                sources: vec![],
            }
        }

        /// The dump, `check_dump`ed.
        fn dump(&self, refused: &[&str], warned: &[&str]) -> Dump {
            // autorewritten
            let r = answers();
            let calls = r.calls.clone();
            let sys = system(&self.t, r);
            let mounts = crate::mounts::parse_mountinfo(&self.mounts);
            let device = |m: &Mount| m.source.strip_prefix("/dev/").map(str::to_string);
            let label = |_: &str| None;
            let source = |&(path, device): &(&str, Option<&str>)| BackupSource {
                path: path.into(),
                from: None,
                device: device.map(str::to_string),
                fstype: "x".into(),
                source: "srv:/x".into(),
                subvol: None,
                mount: None,
                note: None,
            };
            let input = LiveInput {
                os_id: Some("tinyhat"),
                disks: &self.disks,
                loops: &self.loops,
                mounts: &mounts,
                sources: &self.sources.iter().map(source).collect::<Vec<_>>(),
                own: &crate::covered::OwnPlaces::new(&sys, &mounts, &device, &label),
            };
            let d = live(&sys, &input).unwrap();
            check_dump(&sys, &d, refused, warned);
            for os_id in [Some("arch"), Some("tinyhat64"), None] {
                assert!(live(&sys, &LiveInput { os_id, ..input }).is_none());
            }
            // The running system's own files say it all.
            assert!(d.os.is_none());
            assert!(!calls.borrow().iter().any(|c| c.starts_with("unsquashfs")));
            d
        }

        fn remove(&self, path: &str) {
            std::fs::remove_file(self.t.p(path)).unwrap();
        }
    }

    /// The .iso is told by TINYHAT's mount (the first there), or by the
    /// initramfs's note of the boot partition.
    #[test]
    fn booted_from_the_iso() {
        // autorewritten
        let mut l = Live::new();
        l.sources = vec![("/x", None)];
        l.disks.push(json(
            "{'name': 'sdb', 'content': {'type': 'iso9660'},
              'partitions': [{'name': 'sdb1', 'content': {'type': 'iso9660'}},
                             {'name': 'sdb2', 'content': {'type': 'vfat'}}]}",
        ));
        let iso = "31 1 11:0 / /run/tinyhat/boot ro - iso9660 /dev/sr0 ro\n";
        let elsewhere = "31 1 11:0 / /mnt ro - iso9660 /dev/sr0 ro\n";
        let second = format!("29 1 254:2 / /run/tinyhat/boot ro - xfs /dev/vda2 ro\n{iso}");
        for (bootdev, mounts, is_iso) in [
            ("/dev/vda2", iso, true),
            ("/dev/vda2", elsewhere, false),
            ("/dev/vda2", &second, false),
            ("/dev/sdb\n", "", true),
            ("sdb1", "", true),
            ("/dev/sdb2", "", false),
        ] {
            l.t.file("/run/tinyhat/bootdev", bootdev);
            l.mounts = mounts.into();
            if !is_iso {
                l.dump(&[], &["other_mount|/x"]);
                continue;
            }
            let mut d = l.dump(&["iso|booted from the .iso"], &[]);
            d.json.put("refusals", 0u64);
            let want = r#"{"live":true,"refusals":0,"refusal_codes":["iso"],"warning_codes":[]}"#;
            assert_eq!(d.json.compact(), want, "{bootdev} {mounts}");
            assert!(d.sources.is_empty() && d.devices.is_empty());
        }
        l.remove("/run/tinyhat/bootdev");
        l.dump(&[], &["other_mount|/x"]);
    }

    #[test]
    fn modes_live() {
        // autorewritten
        let mut l = Live::new();
        let in_ram = "no_thdata|running in mode none";
        let save_file = "machine_save_file|mode machine, and /persist isn't THDATA|XFS THCONFIG";
        let not_mounted = "persist_not_thdata|THDATA (vda3) isn't mounted at /persist";
        let dump = |l: &Live, cmdline: &str, refused: &[&str]| {
            l.t.file("/proc/cmdline", cmdline);
            l.dump(refused, &[]).json
        };
        dump(&l, "tinyhat.nopersist", &[in_ram]);
        // On a disk that isn't removable, mode machine uses THDATA.
        let d = dump(&l, "tinyhat.persist=machine", &[]);
        let want = r#"true "machine" "/a/root.sfs (deleted)""#;
        assert_eq!(at(&d, "live mode lower"), want);
        // THDATA not where tinyhat-persist.service has it: it isn't read.
        l.disks = vec![mounted(l.disks.remove(0), 3, &["/mnt"])];
        dump(&l, "tinyhat.persist=machine", &[save_file]);
        dump(&l, "tinyhat.persist=none", &[in_ram]);
        dump(&l, "tinyhat.persist=other", &[not_mounted]);
        assert_eq!(at(&dump(&l, "", &[not_mounted]), "data"), "null");
        // No THDATA at all, nor a word of where it is mounted.
        l.disks = vec![without(l.disks.remove(0), 3)];
        dump(&l, "", &["no_thdata|has no THDATA partition (mode stick,"]);
        // No Tiny Hat disk to go by.
        l.disks.clear();
        let d = l.dump(&["no_thdata|no XFS file system labelled TINYHAT"], &[]);
        assert!(at(&d.json, "live") == "-" && d.sources.is_empty());
        // Two of them: that is why, not that there is none.
        l.disks = vec![without(disk("vda"), 3), without(disk("vdb"), 3)];
        l.dump(&["duplicate|TINYHAT (vda2, vdb2)"], &[]);
    }

    #[test]
    fn live_warnings() {
        // autorewritten
        let l = Live::new();
        l.t.file("/var/lib/pacman/db.lck", "");
        l.dump(&[], &["pacman_locked|/var/lib/pacman/db.lck"]);
        l.remove("/var/lib/pacman/db.lck");
        // THDATA's size and free space are the host's, which may move: of many
        // dumps one has both between what they were before and after it.
        let usage = || {
            let usage = quiet(&l.t).statvfs(DATA_AT);
            usage.map_or([0, 0], |(size, _, free)| [size, free])
        };
        assert!((0..50).any(|_| {
            let (before, d, after) = (usage(), l.dump(&[], &[]).json, usage());
            let told = ["data/size_bytes", "data/available_bytes"].map(|k| at(&d, k).parse());
            let told = told.map(|x| x.unwrap_or(0));
            (0..2)
                .all(|i| told[i].clamp(before[i].min(after[i]), before[i].max(after[i])) == told[i])
        }));
        // The initramfs's note is of a root that isn't on THDATA.
        let no_root = "no_current_root|(root-1795643898)";
        l.t.file("/run/tinyhat/persistroot", "root-9\n");
        let d = l.dump(&[], &[no_root]);
        let told = at(&d.json, "data/persistroot data/current_root");
        assert_eq!(told, r#""root-9" null"#);
        // Without it no root is the running one, whatever the squashfs's time
        // says.
        l.remove("/run/tinyhat/persistroot");
        l.dump(&[], &[no_root, "upper_in_ram|/run/tinyhat/persistroot"]);
        l.t.file("/run/tinyhat/persistroot", ROOT);
        l.t.file(&join(BOOT_AT, ARCH_CFG), "tinyhat_arch=i686\n");
        l.dump(&["arch|(i686)|can't be dumped live|dump --disk"], &[]);
        // Every other file system in the generic sources is said, with one
        // code for all.
        let mut l = Live::new();
        l.sources = vec![("/persist", Some("vda3")), ("/media/a", Some("vda1"))];
        l.sources.push(("/mnt/usb", Some("sdb1")));
        l.sources.push(("/mnt/nfs", None));
        let usb = "other_mount|/mnt/usb (sdb1) is not in the backup tree";
        l.dump(&[], &[usb, "-|/mnt/nfs (srv:/x) is not in"]);
    }

    /// Mounted over /persist: another disk's file system is refused before it
    /// is read there; a tmpfs is what `covered` says, not one more file
    /// system out of the tree.
    #[test]
    fn another_file_system_over_persist() {
        // autorewritten
        let mut l = Live::new();
        let img = vec![0u8; 64 * 512];
        l.t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda3", "254:3", 3, 8, 8, &img)
            .disk("sdb", "8:16", &img, 512)
            .partition("sdb", "sdb1", "8:17", 1, 8, 8, &img);
        l.sources = vec![("/persist", Some("sdb1"))];
        let thdata = l.mounts.clone();
        l.mounts = format!("{thdata}31 30 0:9 / /persist rw - tmpfs tmpfs rw\n");
        l.dump(&[], &[]);
        l.mounts = format!("{thdata}31 30 8:17 / /persist rw - ext4 /dev/sdb1 rw\n");
        l.disks = vec![mounted(disk("vda"), 3, &[DATA_AT])];
        let d = l.dump(&["covered|vda3 holds xfs"], &[]);
        assert_eq!(at(&d.json, "live boot"), "true -");
        // The tree is still its three partitions, as a live backup mounts them.
        assert_eq!((d.sources.len(), d.devices.len()), (3, 0));
        let boot = d.sources[1].mount.as_ref().unwrap();
        assert_eq!(boot.options, "ro,nouuid,nodev,nosuid,noexec");
    }

    // ---- the rest of the dump ----

    #[test]
    fn the_section_and_its_refusals() {
        // autorewritten
        let t = Tree::new("tinyhat-refusal");
        let none = with(disk("vda"), "partition_table/type", "gpt");
        let disks = [none, disk("vda"), disk("vdb")];
        assert!(offline(&quiet(&t), &disks[..1]).is_none());
        let d = offline(&quiet(&t), &disks).unwrap();
        let v = json("{'boot': {'kind': 'x'}}");
        let boot = add_to_boot(v.get("boot").unwrap().clone(), Some(&d));
        assert_eq!(at(&boot, "kind"), "\"x\"");
        assert_eq!(boot.get("tinyhat"), Some(&d.json));
        let v = with(v, "boot", boot);
        assert_eq!(refusal(&v), Some(d.refusals.join("; ")));
        assert_eq!(refusal(&with(v, "boot/tinyhat/refusals", json("[]"))), None);
        assert_eq!(refusal(&json("{}")), None);
        assert_eq!(add_to_boot(json("{}"), None), json("{}"));
    }

    #[test]
    fn tinyhat_by_its_marks() {
        let persist = "/usr/lib/tinyhat/persist";
        for (mark, want) in [(persist, true), (BOOTDEV, true), (PERSISTROOT, false)] {
            let t = Tree::new("tinyhat-marks");
            t.file(mark, "");
            assert_eq!(looks_like_tinyhat(&quiet(&t)), want, "{mark}");
        }
    }
}
